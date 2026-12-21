//! The one captured SoundCloud session: the `oauth_token` cookie, what the login
//! page's browser says about itself, and what was learned with them.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha1::{Digest, Sha1};

use crate::sources::headers::{accept_language, usable_user_agent};
use crate::sources::youtube::Cookie;

/// Longer than any real `oauth_token`: the one measured had 861 characters.
const MAX_TOKEN_BYTES: usize = 4096;
/// Longer than any real `client_id`, which has 32 characters.
const MAX_CLIENT_ID_BYTES: usize = 128;
/// A token this close to running out is replaced before it is sent.
const REFRESH_MARGIN_S: u64 = 300;

/// What a token says about itself. An opaque one says nothing. The signature is
/// not checked: this only decides when to refresh, and as which client.
#[derive(Default)]
pub(super) struct JwtClaims {
    /// When the token runs out, in seconds since 1970.
    pub(super) exp: Option<u64>,
    /// The web client the token was issued to.
    pub(super) client_id: Option<String>,
}

/// The id does not appear in `Debug` output.
impl std::fmt::Debug for JwtClaims {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JwtClaims")
            .field("exp", &self.exp)
            .finish_non_exhaustive()
    }
}

pub(super) fn jwt_claims(token: &str) -> JwtClaims {
    let parts: Vec<&str> = token.split('.').collect();
    let [header, payload, signature] = parts[..] else {
        return JwtClaims::default();
    };
    if header.is_empty() || payload.is_empty() || signature.is_empty() {
        return JwtClaims::default();
    }
    let Ok(bytes) = URL_SAFE_NO_PAD.decode(payload) else {
        return JwtClaims::default();
    };
    // The serde error is dropped on purpose: it can quote the token.
    let Ok(Value::Object(claims)) = serde_json::from_slice(&bytes) else {
        return JwtClaims::default();
    };
    JwtClaims {
        exp: claims.get("exp").and_then(Value::as_u64),
        client_id: claims
            .get("client_id")
            .and_then(Value::as_str)
            .filter(|id| is_valid_client_id(id))
            .map(str::to_owned),
    }
}

/// It goes into a request, so the set is narrow.
fn is_valid_client_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_CLIENT_ID_BYTES
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
}

/// The signed-in profile, as far as Lumen needs it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    pub id: u64,
    pub name: String,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Session {
    /// Empty once the session has expired.
    pub oauth_token: String,
    /// The `navigator.userAgent` of the login page: the one device identity of
    /// every request.
    pub user_agent: String,
    /// The `Accept-Language` header that browser builds from its languages.
    pub accept_language: String,
    /// The web player's public id, once one has been found.
    pub client_id: Option<String>,
    /// Who is signed in, once SoundCloud has said.
    pub profile: Option<Profile>,
    /// Set once SoundCloud rejects the session. It is never sent again.
    pub expired: bool,
    /// Buys the next `oauth_token`, once. Sessions from before SoundCloud issued
    /// one have none.
    #[serde(default)]
    pub refresh_token: Option<String>,
    /// The name of the login, which stays while its tokens rotate.
    #[serde(default)]
    pub login_id: Option<String>,
}

/// Neither a token nor the id appears in `Debug` output.
impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Session")
            .field("expired", &self.expired)
            .finish_non_exhaustive()
    }
}

/// What the login window's page says about itself, read in one script so the
/// values belong to the origin beside them.
#[derive(Debug, Clone, PartialEq)]
pub struct PageIdentity {
    pub origin: String,
    pub user_agent: String,
    pub languages: Vec<String>,
}

/// The value of SoundCloud's own `oauth_token` cookie, if the login has set one.
pub fn token_cookie(cookies: &[Cookie]) -> Option<&str> {
    named_cookie(cookies, "oauth_token")
}

/// The value of SoundCloud's own `oauth_refresh_token` cookie, if the login has
/// set one.
pub fn refresh_token_cookie(cookies: &[Cookie]) -> Option<&str> {
    named_cookie(cookies, "oauth_refresh_token")
}

fn named_cookie<'a>(cookies: &'a [Cookie], name: &str) -> Option<&'a str> {
    cookies
        .iter()
        .filter(|cookie| cookie.name == name)
        .filter(|cookie| is_soundcloud(cookie.domain.trim_start_matches('.')))
        .map(|cookie| cookie.value.as_str())
        .find(|value| is_valid_token(value))
}

/// Whether `value` can be a token. The set is narrow, so it cannot add to a
/// header.
pub(super) fn is_valid_token(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_TOKEN_BYTES
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.~+/=".contains(&b))
}

fn token_digest(token: &str) -> String {
    Sha1::digest(token.as_bytes())
        .iter()
        .fold(String::new(), |hex, byte| hex + &format!("{byte:02x}"))
}

/// Whether `host` is soundcloud.com or one below it.
fn is_soundcloud(host: &str) -> bool {
    host.strip_suffix("soundcloud.com")
        .is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
}

impl Session {
    /// The session of a login window, once sign-in is complete.
    pub fn capture(page: PageIdentity, cookies: &[Cookie]) -> Option<Self> {
        let host = page.origin.strip_prefix("https://")?;
        if !is_soundcloud(host) || !usable_user_agent(&page.user_agent) {
            return None;
        }
        let oauth_token = token_cookie(cookies)?.to_owned();
        Some(Self {
            login_id: Some(token_digest(&oauth_token)),
            oauth_token,
            refresh_token: refresh_token_cookie(cookies).map(str::to_owned),
            accept_language: accept_language(&page.languages),
            user_agent: page.user_agent,
            client_id: None,
            profile: None,
            expired: false,
        })
    }

    /// A name for this login that survives a restart and a new token: a digest
    /// of its first token, so nothing of it can be read back. Another login has
    /// another one.
    pub(super) fn login_id(&self) -> String {
        self.login_id
            .clone()
            .unwrap_or_else(|| token_digest(&self.oauth_token))
    }

    /// Writes the name down for a login stored without one. To be called before
    /// its token changes.
    pub(super) fn pin_login_id(&mut self) {
        if self.login_id.is_none() {
            self.login_id = Some(token_digest(&self.oauth_token));
        }
    }

    /// What the current token says about itself.
    pub(super) fn jwt_claims(&self) -> JwtClaims {
        jwt_claims(&self.oauth_token)
    }

    /// Whether the token runs out soon, or has, and can be replaced.
    pub(super) fn needs_refresh(&self, now_secs: u64) -> bool {
        self.refresh_token.is_some()
            && self
                .jwt_claims()
                .exp
                .is_some_and(|exp| exp <= now_secs.saturating_add(REFRESH_MARGIN_S))
    }

    /// The session with its tokens gone, kept only to say that it expired.
    pub(super) fn into_expired(self) -> Self {
        Self {
            oauth_token: String::new(),
            refresh_token: None,
            expired: true,
            ..self
        }
    }
}

#[cfg(any(test, feature = "test-support"))]
pub mod fake {
    use super::*;

    pub const TOKEN: &str = "2-000000-0000000-FAKEtokenFAKE";
    pub const REFRESH: &str = "FAKErefreshFAKE0001";

    /// An unsigned token in the form SoundCloud issues now.
    pub fn jwt(payload: &serde_json::Value) -> String {
        let part = |bytes: &[u8]| URL_SAFE_NO_PAD.encode(bytes);
        format!(
            "{}.{}.{}",
            part(br#"{"alg":"none"}"#),
            part(payload.to_string().as_bytes()),
            part(b"FAKEsignature")
        )
    }

    pub fn cookie(name: &str, domain: &str, value: &str) -> Cookie {
        Cookie {
            name: name.to_owned(),
            value: value.to_owned(),
            domain: domain.to_owned(),
            path: "/".to_owned(),
            secure: true,
            http_only: false,
            expires: None,
        }
    }

    pub fn login_page() -> PageIdentity {
        PageIdentity {
            origin: "https://soundcloud.com".to_owned(),
            user_agent: "Mozilla/5.0 FakeAgent".to_owned(),
            languages: ["da-DK", "da", "en-US"].map(str::to_owned).to_vec(),
        }
    }

    pub fn session(token: &str) -> Session {
        Session::capture(
            login_page(),
            &[cookie("oauth_token", "soundcloud.com", token)],
        )
        .expect("a complete login")
    }
}

#[cfg(test)]
mod tests {
    use super::fake::*;
    use super::*;

    #[test]
    fn captures_the_token_and_the_identity_of_the_login_page() {
        let session = session(TOKEN);

        assert_eq!(session.oauth_token, TOKEN);
        assert_eq!(session.user_agent, "Mozilla/5.0 FakeAgent");
        assert_eq!(session.accept_language, "da-DK,da;q=0.9,en-US;q=0.8");
        assert_eq!(session.client_id, None);
        assert_eq!(session.profile, None);
        assert!(!session.expired);
    }

    #[test]
    fn only_soundclouds_own_oauth_token_counts() {
        let found = |name: &str, domain: &str, value: &str| {
            token_cookie(&[cookie(name, domain, value)]).is_some()
        };

        assert!(found("oauth_token", ".soundcloud.com", TOKEN));
        assert!(found("oauth_token", "secure.soundcloud.com", TOKEN));
        assert!(found("oauth_token", "soundcloud.com", &"a".repeat(1024)));
        assert!(!found("oauth_token", ".soundcloud.com", &"a".repeat(4097)));
        assert!(!found("oauth_token", ".soundcloud.com", ""));
        assert!(!found("sc_anonymous_id", ".soundcloud.com", TOKEN));
        assert!(!found("oauth_token", ".evilsoundcloud.com", TOKEN));
        assert!(!found("oauth_token", "", TOKEN));
        // It becomes part of a header.
        assert!(!found("oauth_token", ".soundcloud.com", "two words"));
        assert!(!found("oauth_token", ".soundcloud.com", "bad;value"));
        assert!(!found("oauth_token", ".soundcloud.com", "bad\r\nvalue"));
    }

    #[test]
    fn captures_nothing_away_from_soundcloud_or_with_an_unusable_identity() {
        let cookies = [cookie("oauth_token", ".soundcloud.com", TOKEN)];
        let from = |origin: &str| {
            let page = PageIdentity {
                origin: origin.to_owned(),
                ..login_page()
            };
            Session::capture(page, &cookies).is_some()
        };

        assert!(from("https://soundcloud.com"));
        assert!(from("https://secure.soundcloud.com"));
        for origin in [
            "https://accounts.google.com",
            "http://soundcloud.com",
            "https://soundcloud.com.example.org",
            "https://evilsoundcloud.com",
            "null",
        ] {
            assert!(!from(origin), "{origin}");
        }
        let bad_agent = PageIdentity {
            user_agent: "bad\nagent".to_owned(),
            ..login_page()
        };
        assert!(Session::capture(bad_agent, &cookies).is_none());
        assert!(Session::capture(login_page(), &[]).is_none());
    }

    #[test]
    fn captures_the_refresh_token_beside_the_token() {
        let cookies = [
            cookie("oauth_token", ".soundcloud.com", TOKEN),
            cookie("oauth_refresh_token", "secure.soundcloud.com", REFRESH),
        ];

        let session = Session::capture(login_page(), &cookies).unwrap();

        assert_eq!(session.oauth_token, TOKEN);
        assert_eq!(session.refresh_token.as_deref(), Some(REFRESH));
    }

    #[test]
    fn only_soundclouds_own_refresh_token_counts() {
        let found = |name: &str, domain: &str, value: &str| {
            refresh_token_cookie(&[cookie(name, domain, value)]).is_some()
        };

        assert!(found("oauth_refresh_token", ".soundcloud.com", REFRESH));
        assert!(found("oauth_refresh_token", "soundcloud.com", "Ab1-_.~+/="));
        assert!(!found("oauth_token", ".soundcloud.com", REFRESH));
        assert!(!found(
            "oauth_refresh_token",
            ".evilsoundcloud.com",
            REFRESH
        ));
        assert!(!found("oauth_refresh_token", ".soundcloud.com", ""));
        assert!(!found(
            "oauth_refresh_token",
            ".soundcloud.com",
            "two words"
        ));
        assert!(!found(
            "oauth_refresh_token",
            ".soundcloud.com",
            "bad;value"
        ));
        assert!(!found(
            "oauth_refresh_token",
            ".soundcloud.com",
            &"a".repeat(4097)
        ));
        assert_eq!(session(TOKEN).refresh_token, None);
    }

    #[test]
    fn a_session_stored_by_an_earlier_version_still_reads() {
        let stored = serde_json::json!({
            "oauth_token": TOKEN,
            "user_agent": "Mozilla/5.0 FakeAgent",
            "accept_language": "da",
            "client_id": null,
            "profile": null,
            "expired": false,
        });

        let session: Session = serde_json::from_value(stored).unwrap();

        assert_eq!(session.oauth_token, TOKEN);
        assert_eq!(session.refresh_token, None);
        assert_eq!(session.login_id, None);
    }

    #[test]
    fn the_login_keeps_its_name_when_its_token_rotates() {
        let mut session = session(TOKEN);
        let name = session.login_id();
        assert_eq!(session.login_id.as_ref(), Some(&name));

        session.oauth_token = "2-000000-0000000-FAKErotated".to_owned();

        assert_eq!(session.login_id(), name);
    }

    #[test]
    fn a_login_from_an_earlier_version_is_pinned_to_the_name_it_had() {
        let mut old = Session {
            login_id: None,
            ..session(TOKEN)
        };
        let name = old.login_id();

        old.pin_login_id();
        old.oauth_token = "2-000000-0000000-FAKErotated".to_owned();
        old.pin_login_id();

        assert_eq!(old.login_id(), name);
    }

    #[test]
    fn reads_the_expiry_and_the_client_id_of_a_jwt() {
        let token = jwt(&serde_json::json!({"exp": 1_700_000_000, "client_id": "FAKE_id-1"}));

        let claims = jwt_claims(&token);

        assert_eq!(claims.exp, Some(1_700_000_000));
        assert_eq!(claims.client_id.as_deref(), Some("FAKE_id-1"));
        assert_eq!(session(&token).jwt_claims().exp, Some(1_700_000_000));
    }

    #[test]
    fn a_claim_of_the_wrong_kind_is_not_read() {
        for id in [
            serde_json::json!(""),
            serde_json::json!("a&b=c"),
            serde_json::json!("a".repeat(129)),
            serde_json::json!(7),
        ] {
            let token = jwt(&serde_json::json!({"exp": "soon", "client_id": id}));
            let claims = jwt_claims(&token);
            assert_eq!((claims.exp, claims.client_id), (None, None), "{id}");
        }
    }

    #[test]
    fn what_is_no_jwt_has_no_claims() {
        let good = jwt(&serde_json::json!({"exp": 5}));
        let payload = good.split('.').nth(1).unwrap();
        for token in [
            TOKEN.to_owned(),
            String::new(),
            "a.b".to_owned(),
            "a.b.c.d".to_owned(),
            format!(".{payload}.c"),
            format!("a.{payload}."),
            "a.!!!.c".to_owned(),
            "a.bm90anNvbg.c".to_owned(),
            "a.W10.c".to_owned(),
        ] {
            let claims = jwt_claims(&token);
            assert_eq!((claims.exp, claims.client_id), (None, None), "{token}");
        }
    }

    #[test]
    fn claims_print_no_client_id() {
        let token = jwt(&serde_json::json!({"client_id": "FAKEclientid"}));

        let printed = format!("{:?}", jwt_claims(&token));

        assert!(!printed.contains("FAKEclientid"), "{printed}");
    }

    #[test]
    fn a_token_is_refreshed_from_five_minutes_before_it_runs_out() {
        let mut session = session(&jwt(&serde_json::json!({"exp": 10_000})));
        session.refresh_token = Some(REFRESH.to_owned());

        assert!(!session.needs_refresh(9_699));
        assert!(session.needs_refresh(9_700));
        assert!(session.needs_refresh(10_000));
        assert!(session.needs_refresh(u64::MAX));
    }

    #[test]
    fn nothing_is_refreshed_without_a_refresh_token_or_an_expiry() {
        let without = session(&jwt(&serde_json::json!({"exp": 10_000})));
        assert!(!without.needs_refresh(20_000));

        let mut opaque = session(TOKEN);
        opaque.refresh_token = Some(REFRESH.to_owned());
        assert!(!opaque.needs_refresh(20_000));
    }

    #[test]
    fn an_expired_session_keeps_no_token() {
        let mut session = session(TOKEN);
        session.refresh_token = Some(REFRESH.to_owned());

        let expired = session.into_expired();

        assert!(expired.expired);
        assert_eq!(expired.oauth_token, "");
        assert_eq!(expired.refresh_token, None);
    }

    #[test]
    fn a_session_prints_no_token_and_no_client_id() {
        let mut session = session(TOKEN);
        session.client_id = Some("FAKEclientid".to_owned());
        session.refresh_token = Some(REFRESH.to_owned());

        let printed = format!("{session:?}");

        assert!(!printed.contains(TOKEN), "{printed}");
        assert!(!printed.contains(REFRESH), "{printed}");
        assert!(!printed.contains("FAKEclientid"), "{printed}");
        assert!(!printed.contains(&session.login_id()), "{printed}");
    }
}
