//! What an HTTP response or an address of the player window means for the
//! account. Only the kind of endpoint and the status code leave this module:
//! URLs can carry tokens, so they are never stored or logged.

use url::Url;

use super::gate::StopReason;

/// The kind of endpoint a response came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Endpoint {
    Licence,
    Certificate,
    Token,
    Api,
    Other,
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

fn is_spotify_host(host: &str) -> bool {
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

/// `None` for anything that is not a Spotify response (other hosts, ads from
/// them included, are left alone).
pub fn classify(method: &str, url: &str, status: u16, retry_after: Option<&str>) -> Option<Seen> {
    if method.eq_ignore_ascii_case("OPTIONS") {
        return None;
    }
    let url = Url::parse(url).ok()?;
    let host = url.host_str().filter(|host| is_spotify_host(host))?;
    let endpoint = endpoint(host, url.path());
    let stop = match (status, endpoint) {
        (429, _) => Some(StopReason::RateLimited {
            retry_after_secs: retry_after.and_then(|value| value.trim().parse().ok()),
        }),
        (400.., Endpoint::Licence | Endpoint::Certificate) => {
            Some(StopReason::LicenceRefused { status })
        }
        (401, Endpoint::Api | Endpoint::Token) | (403, Endpoint::Token) => {
            Some(StopReason::SessionRejected)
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

/// An address of the player window that means "stop". A passing redirect to the
/// login page is fine; staying there is not, which the caller judges.
pub fn navigation_stop(url: &Url) -> Option<StopReason> {
    let host = url.host_str().filter(|host| is_spotify_host(host))?;
    if host.contains("challenge") || url.path().contains("/challenge") {
        return Some(StopReason::Challenge);
    }
    (host == "accounts.spotify.com").then_some(StopReason::SessionRejected)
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
    fn stops_on_a_refused_licence_or_certificate() {
        assert_eq!(
            stop("POST", LICENCE, 403),
            Some(StopReason::LicenceRefused { status: 403 })
        );
        let certificate =
            "https://spclient.wg.spotify.com/widevine-license/v1/application-certificate";
        assert_eq!(
            stop("GET", certificate, 500),
            Some(StopReason::LicenceRefused { status: 500 })
        );
    }

    #[test]
    fn stops_on_a_rejected_session() {
        for url in [
            "https://open.spotify.com/api/token?reason=init",
            "https://api-partner.spotify.com/pathfinder/v2/query",
        ] {
            assert_eq!(stop("GET", url, 401), Some(StopReason::SessionRejected));
        }
        assert_eq!(
            stop("GET", "https://open.spotify.com/api/token", 403),
            Some(StopReason::SessionRejected)
        );
    }

    #[test]
    fn other_errors_stop_nothing() {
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
    }

    #[test]
    fn what_is_kept_of_a_response_holds_no_address() {
        let url =
            "https://gew4-spclient.spotify.com/widevine-license/v1/audio/license?token=SECRET";

        let seen = classify("POST", url, 429, Some("5")).unwrap();

        let kept = format!("{seen:?}");
        assert!(
            !kept.contains("SECRET") && !kept.contains("spotify.com"),
            "{kept}"
        );
    }

    #[test]
    fn a_challenge_or_login_page_is_told_from_the_player() {
        let at = |url: &str| navigation_stop(&Url::parse(url).unwrap());
        assert_eq!(
            at("https://challenge.spotify.com/c/x"),
            Some(StopReason::Challenge)
        );
        assert_eq!(
            at("https://accounts.spotify.com/en/challenge/x"),
            Some(StopReason::Challenge)
        );
        assert_eq!(
            at("https://accounts.spotify.com/login"),
            Some(StopReason::SessionRejected)
        );
        assert_eq!(at("https://open.spotify.com/track/x"), None);
        assert_eq!(at("about:blank"), None);
    }
}
