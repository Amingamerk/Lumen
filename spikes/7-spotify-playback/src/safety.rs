//! What an HTTP response or a navigation means for the account. Only the host,
//! the kind of endpoint and the status code leave this module: URLs can carry
//! tokens, so they are never stored or logged.

use tauri::Url;

use crate::gate::StopReason;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Endpoint {
    Licence,
    Certificate,
    Token,
    Api,
    Other,
}

impl Endpoint {
    pub fn name(self) -> &'static str {
        match self {
            Self::Licence => "licence",
            Self::Certificate => "licence-certificate",
            Self::Token => "token",
            Self::Api => "api",
            Self::Other => "other",
        }
    }
}

/// One Spotify response, reduced to what may be kept.
#[derive(Debug, Clone, PartialEq)]
pub struct Seen {
    pub endpoint: Endpoint,
    pub status: u16,
    /// True for a licence request, the thing Spotify rate limits.
    pub licence_request: bool,
    pub stop: Option<StopReason>,
}

pub fn is_spotify_host(host: &str) -> bool {
    ["spotify.com", "spotify.net", "spotifycdn.com", "scdn.co"]
        .iter()
        .any(|domain| {
            host.strip_suffix(domain)
                .is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
        })
}

fn endpoint(host: &str, path: &str) -> Endpoint {
    if path.contains("application-certificate") {
        Endpoint::Certificate
    } else if path.contains("license") {
        Endpoint::Licence
    } else if host == "open.spotify.com" && path.starts_with("/api/token") {
        Endpoint::Token
    } else if host.contains("spclient")
        || host == "api.spotify.com"
        || host == "api-partner.spotify.com"
    {
        Endpoint::Api
    } else {
        Endpoint::Other
    }
}

/// `None` for anything that is not a Spotify response (ads from other hosts
/// included: they are left alone).
pub fn classify(method: &str, url: &str, status: u16, retry_after: Option<&str>) -> Option<Seen> {
    if method.eq_ignore_ascii_case("OPTIONS") {
        return None;
    }
    let url = Url::parse(url).ok()?;
    let host = url.host_str()?;
    if !is_spotify_host(host) {
        return None;
    }
    let endpoint = endpoint(host, url.path());
    let stop = match (status, endpoint) {
        (429, _) => Some(StopReason::RateLimited {
            retry_after_secs: retry_after.and_then(|value| value.trim().parse().ok()),
        }),
        (400.., Endpoint::Licence | Endpoint::Certificate) => {
            Some(StopReason::LicenceRefused { status })
        }
        (401, Endpoint::Api | Endpoint::Token) | (403, Endpoint::Token) => {
            Some(StopReason::SessionRejected {
                detail: format!("HTTP {status} from the {} endpoint", endpoint.name()),
            })
        }
        _ => None,
    };
    Some(Seen {
        endpoint,
        status,
        licence_request: endpoint == Endpoint::Licence && method.eq_ignore_ascii_case("POST"),
        stop,
    })
}

/// A top-level navigation of the hidden player that means "stop".
pub fn navigation_stop(url: &Url) -> Option<StopReason> {
    let host = url.host_str()?;
    if is_spotify_host(host) && (host.contains("challenge") || url.path().contains("/challenge")) {
        return Some(StopReason::Captcha {
            detail: "sent to a challenge page".into(),
        });
    }
    (host == "accounts.spotify.com").then(|| StopReason::SessionRejected {
        detail: "sent to the login page".into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const LICENCE: &str = "https://gew4-spclient.spotify.com/widevine-license/v1/audio/license";

    fn stop(method: &str, url: &str, status: u16) -> Option<StopReason> {
        classify(method, url, status, None).and_then(|seen| seen.stop)
    }

    #[test]
    fn counts_licence_requests_but_not_certificates_or_preflights() {
        assert!(
            classify("POST", LICENCE, 200, None)
                .unwrap()
                .licence_request
        );
        let certificate =
            "https://spclient.wg.spotify.com/widevine-license/v1/application-certificate";
        assert!(
            !classify("GET", certificate, 200, None)
                .unwrap()
                .licence_request
        );
        assert!(classify("OPTIONS", LICENCE, 200, None).is_none());
    }

    #[test]
    fn stops_on_429_with_retry_after() {
        let seen = classify("GET", "https://i.scdn.co/image/x", 429, Some("120")).unwrap();
        assert_eq!(
            seen.stop,
            Some(StopReason::RateLimited {
                retry_after_secs: Some(120)
            })
        );
    }

    #[test]
    fn stops_on_licence_refusal_and_rejected_session() {
        assert_eq!(
            stop("POST", LICENCE, 403),
            Some(StopReason::LicenceRefused { status: 403 })
        );
        for url in [
            "https://open.spotify.com/api/token?reason=init",
            "https://api-partner.spotify.com/pathfinder/v2/query",
        ] {
            assert!(matches!(
                stop("GET", url, 401),
                Some(StopReason::SessionRejected { .. })
            ));
        }
    }

    #[test]
    fn records_other_errors_without_stopping() {
        assert_eq!(
            stop("GET", "https://open.spotify.com/favicon.ico", 404),
            None
        );
        assert_eq!(stop("GET", "https://spclient.wg.spotify.com/x", 403), None);
    }

    #[test]
    fn leaves_foreign_hosts_alone() {
        assert!(classify("GET", "https://ads.example.com/a", 429, None).is_none());
        assert!(classify("GET", "https://evilspotify.com/a", 429, None).is_none());
        assert!(is_spotify_host("spotify.com"));
    }

    #[test]
    fn challenge_and_login_pages_stop_the_player() {
        let to = |url: &str| navigation_stop(&Url::parse(url).unwrap());
        assert!(matches!(
            to("https://challenge.spotify.com/c/x"),
            Some(StopReason::Captcha { .. })
        ));
        assert!(matches!(
            to("https://accounts.spotify.com/login"),
            Some(StopReason::SessionRejected { .. })
        ));
        assert_eq!(to("https://open.spotify.com/track/x"), None);
        assert_eq!(to("about:blank"), None);
    }
}
