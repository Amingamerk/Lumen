//! The one captured Spotify session: the `sp_dc` cookie and what the login page's
//! browser says about itself.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::sources::youtube::Cookie;

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Session {
    /// Empty once the session has expired.
    pub sp_dc: String,
    /// The `navigator.userAgent` of the login page: the one device identity of
    /// every request.
    pub user_agent: String,
    /// The `Accept-Language` header that browser builds from its languages.
    pub accept_language: String,
    /// A random id for the client token, stable for the life of the session.
    pub device_id: String,
    /// Set once Spotify rejects the session. It is never sent again.
    pub expired: bool,
}

/// The cookie value never appears in `Debug` output.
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

/// The origins whose page may describe the login's browser.
const ORIGINS: [&str; 2] = ["https://open.spotify.com", "https://accounts.spotify.com"];
/// Longer than any real User-Agent.
const MAX_HEADER_BYTES: usize = 512;
/// Longer than any real `sp_dc`.
const MAX_COOKIE_BYTES: usize = 1024;
/// More languages than a browser sends.
const MAX_LANGUAGES: usize = 10;

/// The value of Spotify's own `sp_dc` cookie, if the login has set one.
pub fn session_cookie(cookies: &[Cookie]) -> Option<&str> {
    cookies
        .iter()
        .filter(|cookie| cookie.name == "sp_dc")
        .filter(|cookie| {
            let domain = cookie.domain.trim_start_matches('.');
            domain == "spotify.com" || domain.ends_with(".spotify.com")
        })
        .map(|cookie| cookie.value.as_str())
        .find(|value| {
            // One cookie value, safe to put in a header.
            !value.is_empty()
                && value.len() <= MAX_COOKIE_BYTES
                && value
                    .bytes()
                    .all(|b| b.is_ascii_graphic() && !b";,\"\\".contains(&b))
        })
}

impl Session {
    /// The session of a login window, once sign-in is complete.
    pub fn capture(page: PageIdentity, cookies: &[Cookie]) -> Option<Self> {
        let usable_agent = !page.user_agent.trim().is_empty()
            && page.user_agent.len() <= MAX_HEADER_BYTES
            && page.user_agent.bytes().all(|b| (b' '..=b'~').contains(&b));
        if !ORIGINS.contains(&page.origin.as_str()) || !usable_agent {
            return None;
        }
        Some(Self {
            sp_dc: session_cookie(cookies)?.to_owned(),
            accept_language: accept_language(&page.languages),
            user_agent: page.user_agent,
            device_id: Uuid::new_v4().simple().to_string(),
            expired: false,
        })
    }

    /// The session with its cookie gone, kept only to say that it expired.
    pub(super) fn into_expired(self) -> Self {
        Self {
            sp_dc: String::new(),
            expired: true,
            ..self
        }
    }
}

/// The header Chromium builds from its language list.
fn accept_language(languages: &[String]) -> String {
    let is_tag = |tag: &&String| {
        (1..=35).contains(&tag.len()) && tag.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    };
    let weighted: Vec<String> = languages
        .iter()
        .filter(is_tag)
        .take(MAX_LANGUAGES)
        .enumerate()
        .map(|(place, tag)| match place {
            0 => tag.clone(),
            _ => format!("{tag};q=0.{}", MAX_LANGUAGES.saturating_sub(place).max(1)),
        })
        .collect();
    if weighted.is_empty() {
        "en".to_owned()
    } else {
        weighted.join(",")
    }
}

#[cfg(test)]
pub(crate) mod fake {
    use super::*;

    pub fn cookie(name: &str, domain: &str, value: &str) -> Cookie {
        Cookie {
            name: name.to_owned(),
            value: value.to_owned(),
            domain: domain.to_owned(),
            path: "/".to_owned(),
            secure: true,
            http_only: true,
            expires: None,
        }
    }

    pub fn login_page() -> PageIdentity {
        PageIdentity {
            origin: "https://open.spotify.com".to_owned(),
            user_agent: "Mozilla/5.0 FakeAgent".to_owned(),
            languages: ["da-DK", "da", "en-US"].map(str::to_owned).to_vec(),
        }
    }

    pub fn session(sp_dc: &str) -> Session {
        Session::capture(login_page(), &[cookie("sp_dc", "spotify.com", sp_dc)])
            .expect("a complete login")
    }
}

#[cfg(test)]
mod tests {
    use super::fake::*;
    use super::*;

    #[test]
    fn captures_the_cookie_and_the_identity_of_the_login_page() {
        let session = session("fake-sp-dc-value");

        assert_eq!(session.sp_dc, "fake-sp-dc-value");
        assert_eq!(session.user_agent, "Mozilla/5.0 FakeAgent");
        assert_eq!(session.accept_language, "da-DK,da;q=0.9,en-US;q=0.8");
        assert_eq!(session.device_id.len(), 32);
        assert!(session.device_id.bytes().all(|b| b.is_ascii_hexdigit()));
        assert!(!session.expired);
    }

    #[test]
    fn only_spotifys_own_sp_dc_counts() {
        let found = |name: &str, domain: &str, value: &str| {
            session_cookie(&[cookie(name, domain, value)]).is_some()
        };

        assert!(found("sp_dc", ".spotify.com", "fake-sp-dc-value"));
        assert!(found("sp_dc", "open.spotify.com", "fake-sp-dc-value"));
        assert!(!found("sp_dc", ".spotify.com", ""));
        assert!(!found("sp_key", ".spotify.com", "fake-sp-dc-value"));
        assert!(!found("sp_dc", ".evilspotify.com", "fake-sp-dc-value"));
        assert!(!found("sp_dc", "", "fake-sp-dc-value"));
        // It becomes part of a header.
        assert!(!found("sp_dc", ".spotify.com", "bad;value"));
        assert!(!found("sp_dc", ".spotify.com", "bad\r\nvalue"));
    }

    #[test]
    fn captures_nothing_away_from_spotify_or_with_an_unusable_identity() {
        let cookies = [cookie("sp_dc", ".spotify.com", "fake-sp-dc-value")];
        let captured = |page| Session::capture(page, &cookies).is_some();

        for origin in [
            "https://accounts.google.com",
            "http://open.spotify.com",
            "https://open.spotify.com.example.org",
            "null",
        ] {
            let page = PageIdentity {
                origin: origin.to_owned(),
                ..login_page()
            };
            assert!(!captured(page), "{origin}");
        }
        assert!(captured(PageIdentity {
            origin: "https://accounts.spotify.com".to_owned(),
            ..login_page()
        }));
        assert!(!captured(PageIdentity {
            user_agent: "bad\nagent".to_owned(),
            ..login_page()
        }));
        assert!(Session::capture(login_page(), &[]).is_none());
    }

    #[test]
    fn a_session_prints_no_cookie() {
        let printed = format!("{:?}", session("fake-sp-dc-value"));

        assert!(!printed.contains("fake-sp-dc-value"), "{printed}");
    }
}
