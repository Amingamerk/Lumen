//! The one captured SoundCloud session: the `oauth_token` cookie, what the login
//! page's browser says about itself, and what was learned with them.

use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};

use crate::sources::headers::{accept_language, usable_user_agent};
use crate::sources::youtube::Cookie;

/// Longer than any real `oauth_token`: the one measured had 861 characters.
const MAX_TOKEN_BYTES: usize = 4096;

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
}

/// Neither the token nor the id appears in `Debug` output.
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
    cookies
        .iter()
        .filter(|cookie| cookie.name == "oauth_token")
        .filter(|cookie| is_soundcloud(cookie.domain.trim_start_matches('.')))
        .map(|cookie| cookie.value.as_str())
        .find(|value| {
            // The set is narrow, so the value cannot add to a header.
            !value.is_empty()
                && value.len() <= MAX_TOKEN_BYTES
                && value
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        })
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
        Some(Self {
            oauth_token: token_cookie(cookies)?.to_owned(),
            accept_language: accept_language(&page.languages),
            user_agent: page.user_agent,
            client_id: None,
            profile: None,
            expired: false,
        })
    }

    /// A name for this login that survives a restart: a digest of its token, so
    /// nothing of it can be read back. Another login has another one.
    pub(super) fn login_id(&self) -> String {
        Sha1::digest(self.oauth_token.as_bytes())
            .iter()
            .fold(String::new(), |hex, byte| hex + &format!("{byte:02x}"))
    }

    /// The session with its token gone, kept only to say that it expired.
    pub(super) fn into_expired(self) -> Self {
        Self {
            oauth_token: String::new(),
            expired: true,
            ..self
        }
    }
}

#[cfg(test)]
pub(crate) mod fake {
    use super::*;

    pub const TOKEN: &str = "2-000000-0000000-FAKEtokenFAKE";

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
    fn an_expired_session_keeps_no_token() {
        let expired = session(TOKEN).into_expired();

        assert!(expired.expired);
        assert_eq!(expired.oauth_token, "");
    }

    #[test]
    fn a_session_prints_no_token_and_no_client_id() {
        let mut session = session(TOKEN);
        session.client_id = Some("FAKEclientid".to_owned());

        let printed = format!("{session:?}");

        assert!(!printed.contains(TOKEN), "{printed}");
        assert!(!printed.contains("FAKEclientid"), "{printed}");
    }
}
