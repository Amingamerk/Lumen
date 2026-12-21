//! OpenSubsonic request authentication against the single local credential.
//! Secrets are never logged and compared in constant time.

use std::sync::Arc;

use lumen_core::secrets::SecretStore;
use md5::{Digest, Md5};
use subtle::ConstantTimeEq;

use crate::envelope::ApiError;

pub const USERNAME_KEY: &str = "opensubsonic.username";
pub const PASSWORD_KEY: &str = "opensubsonic.password";

/// The one local account. `Debug` hides the password.
#[derive(Clone, PartialEq, Eq)]
pub struct Credential {
    pub username: String,
    pub password: String,
}

impl std::fmt::Debug for Credential {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Credential")
            .field("username", &self.username)
            .field("password", &"<redacted>")
            .finish()
    }
}

/// Where the credential comes from. `None` means the server is not set up yet.
pub trait AuthProvider: Send + Sync + 'static {
    fn credential(&self) -> Option<Credential>;

    /// False when only the plaintext form can be checked (an LDAP-style
    /// backend). The local store always has the password.
    fn supports_token_auth(&self) -> bool {
        true
    }
}

/// Reads the credential from a [`SecretStore`] on every request, so a rotated
/// password takes effect without a restart.
pub struct SecretStoreAuth<S: SecretStore> {
    store: Arc<S>,
}

impl<S: SecretStore> SecretStoreAuth<S> {
    pub fn new(store: Arc<S>) -> Self {
        Self { store }
    }

    pub fn save(&self, credential: &Credential) -> Result<(), lumen_core::secrets::SecretError> {
        self.store
            .set(USERNAME_KEY, credential.username.as_bytes())?;
        self.store.set(PASSWORD_KEY, credential.password.as_bytes())
    }
}

impl<S: SecretStore> AuthProvider for SecretStoreAuth<S> {
    fn credential(&self) -> Option<Credential> {
        let read = |key| {
            let bytes = self.store.get(key).ok()??;
            String::from_utf8(bytes)
                .ok()
                .filter(|text| !text.is_empty())
        };
        Some(Credential {
            username: read(USERNAME_KEY)?,
            password: read(PASSWORD_KEY)?,
        })
    }
}

/// The request parameters that matter for authentication.
#[derive(Debug, Default, Clone)]
pub struct AuthParams<'a> {
    pub u: Option<&'a str>,
    pub p: Option<&'a str>,
    pub t: Option<&'a str>,
    pub s: Option<&'a str>,
}

fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    a.ct_eq(b).into()
}

/// `md5(password + salt)` as lowercase hex.
pub fn token(password: &str, salt: &str) -> String {
    let mut hasher = Md5::new();
    hasher.update(password.as_bytes());
    hasher.update(salt.as_bytes());
    hex::encode(hasher.finalize())
}

/// Checks one request against the credential.
pub fn verify(
    params: &AuthParams<'_>,
    credential: Option<&Credential>,
    token_supported: bool,
) -> Result<(), ApiError> {
    let user = params.u.ok_or_else(|| ApiError::missing_parameter("u"))?;
    let has_token = params.t.is_some() || params.s.is_some();
    if has_token && params.p.is_some() {
        return Err(ApiError::new(
            43,
            "Multiple conflicting authentication mechanisms provided",
        ));
    }
    let method = if has_token {
        let t = params.t.ok_or_else(|| ApiError::missing_parameter("t"))?;
        let s = params.s.ok_or_else(|| ApiError::missing_parameter("s"))?;
        if !token_supported {
            return Err(ApiError::token_auth_unsupported());
        }
        Method::Token(t, s)
    } else {
        let p = params.p.ok_or_else(|| ApiError::missing_parameter("p"))?;
        Method::Password(p)
    };
    let Some(credential) = credential else {
        return Err(ApiError::unauthorized());
    };

    // Evaluate every comparison before branching so timing does not tell
    // which part was wrong.
    let user_ok = ct_eq(user.as_bytes(), credential.username.as_bytes());
    let secret_ok = match method {
        Method::Token(t, s) => ct_eq(
            t.to_ascii_lowercase().as_bytes(),
            token(&credential.password, s).as_bytes(),
        ),
        Method::Password(p) => match decode_password(p) {
            Some(plain) => ct_eq(plain.as_bytes(), credential.password.as_bytes()),
            None => false,
        },
    };
    if user_ok & secret_ok {
        Ok(())
    } else {
        Err(ApiError::wrong_credentials())
    }
}

enum Method<'a> {
    Token(&'a str, &'a str),
    Password(&'a str),
}

/// `enc:<hex>` is the hex of the UTF-8 password; anything else is plaintext.
fn decode_password(p: &str) -> Option<String> {
    match p.strip_prefix("enc:") {
        Some(hexed) => String::from_utf8(hex::decode(hexed).ok()?).ok(),
        None => Some(p.to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use lumen_core::secrets::fake::MemoryStore;

    use super::*;

    fn cred() -> Credential {
        Credential {
            username: "amin".into(),
            password: "sesame".into(),
        }
    }

    fn check(params: AuthParams<'_>) -> Result<(), u32> {
        verify(&params, Some(&cred()), true).map_err(|e| e.code)
    }

    #[test]
    fn token_matches_the_spec_example() {
        // From the Subsonic API docs: password "sesame", salt "c19b2d".
        assert_eq!(
            token("sesame", "c19b2d"),
            "26719a1196d2a940705a59634eb18eab"
        );
    }

    #[test]
    fn salted_md5_accepts_right_and_rejects_wrong() {
        let good = token("sesame", "c19b2d");
        let ok = AuthParams {
            u: Some("amin"),
            t: Some(&good),
            s: Some("c19b2d"),
            ..Default::default()
        };
        assert_eq!(check(ok), Ok(()));
        let upper = good.to_uppercase();
        let ok_upper = AuthParams {
            u: Some("amin"),
            t: Some(&upper),
            s: Some("c19b2d"),
            ..Default::default()
        };
        assert_eq!(check(ok_upper), Ok(()));
        let bad = AuthParams {
            u: Some("amin"),
            t: Some(&good),
            s: Some("other"),
            ..Default::default()
        };
        assert_eq!(check(bad), Err(40));
    }

    #[test]
    fn plaintext_and_enc_passwords() {
        let plain = AuthParams {
            u: Some("amin"),
            p: Some("sesame"),
            ..Default::default()
        };
        assert_eq!(check(plain), Ok(()));
        let enc = format!("enc:{}", hex::encode("sesame"));
        let hexed = AuthParams {
            u: Some("amin"),
            p: Some(&enc),
            ..Default::default()
        };
        assert_eq!(check(hexed), Ok(()));
        for bad in ["enc:zz", "enc:", "wrong", "enc:00"] {
            let params = AuthParams {
                u: Some("amin"),
                p: Some(bad),
                ..Default::default()
            };
            assert_eq!(check(params), Err(40), "{bad}");
        }
    }

    #[test]
    fn wrong_user_is_40() {
        let params = AuthParams {
            u: Some("mallory"),
            p: Some("sesame"),
            ..Default::default()
        };
        assert_eq!(check(params), Err(40));
    }

    #[test]
    fn missing_parameters_are_10() {
        assert_eq!(check(AuthParams::default()), Err(10));
        let no_secret = AuthParams {
            u: Some("amin"),
            ..Default::default()
        };
        assert_eq!(check(no_secret), Err(10));
        let no_salt = AuthParams {
            u: Some("amin"),
            t: Some("abc"),
            ..Default::default()
        };
        assert_eq!(check(no_salt), Err(10));
    }

    #[test]
    fn unconfigured_server_is_50() {
        let params = AuthParams {
            u: Some("amin"),
            p: Some("sesame"),
            ..Default::default()
        };
        assert_eq!(verify(&params, None, true).unwrap_err().code, 50);
    }

    #[test]
    fn token_unsupported_is_41() {
        let params = AuthParams {
            u: Some("amin"),
            t: Some("x"),
            s: Some("y"),
            ..Default::default()
        };
        assert_eq!(verify(&params, Some(&cred()), false).unwrap_err().code, 41);
    }

    #[test]
    fn mixing_mechanisms_is_rejected() {
        let params = AuthParams {
            u: Some("amin"),
            p: Some("sesame"),
            t: Some("x"),
            s: Some("y"),
        };
        assert_eq!(check(params), Err(43));
    }

    #[test]
    fn secret_store_provider_round_trip() {
        let store = Arc::new(MemoryStore::default());
        let auth = SecretStoreAuth::new(store);
        assert!(auth.credential().is_none());
        auth.save(&cred()).unwrap();
        assert_eq!(auth.credential(), Some(cred()));
    }

    #[test]
    fn debug_hides_password() {
        assert!(!format!("{:?}", cred()).contains("sesame"));
    }
}
