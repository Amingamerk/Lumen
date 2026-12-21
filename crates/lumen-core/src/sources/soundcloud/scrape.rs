//! Finds the public web `client_id` in soundcloud.com's page and its JavaScript
//! bundles. Pure text work: the service sends the requests. Measured in spike #5;
//! nothing here is a documented interface.

use std::sync::LazyLock;

use regex::Regex;
use reqwest::Url;

/// Bundles fetched at most per scrape.
pub const MAX_BUNDLES: usize = 20;

/// An id, by the form it was found in.
#[derive(PartialEq)]
pub enum Found {
    /// `client_id:"..."`: the web player's own configuration.
    Key(String),
    /// `client_id=...`: may belong to another service, so only a fallback.
    Query(String),
}

static SCRIPT_SRC: LazyLock<Regex> =
    LazyLock::new(|| pattern(r#"(?i)<script\b[^>]*?\ssrc\s*=\s*["']([^"']+)["']"#));
// The leading group keeps longer keys such as `oauth_client_id` from matching.
static OBJECT_KEY: LazyLock<Regex> =
    LazyLock::new(|| pattern(r#"(?:^|[^A-Za-z0-9_])client_id\s*:\s*"([A-Za-z0-9]{32})""#));
static QUERY_STRING: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?:^|[^A-Za-z0-9_])client_id=([A-Za-z0-9]{32})(?:[^A-Za-z0-9]|$)"));

fn pattern(text: &str) -> Regex {
    Regex::new(text).expect("a constant pattern is valid")
}

/// Whether `url` is plain HTTPS to its host's own port, with no user in it, and
/// that host is `domain` or one below it.
pub(super) fn on_domain(url: &Url, domain: &str) -> bool {
    url.scheme() == "https"
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && url.host_str().is_some_and(|host| {
            host.strip_suffix(domain)
                .is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
        })
}

fn is_asset_bundle(url: &Url) -> bool {
    on_domain(url, "sndcdn.com")
        && url.path().starts_with("/assets/")
        && url.path().ends_with(".js")
}

/// The asset bundles a page lists, in document order. Only SoundCloud's own are
/// named, never third-party scripts.
pub fn bundle_urls(html: &str) -> Vec<Url> {
    SCRIPT_SRC
        .captures_iter(html)
        .filter_map(|found| Url::parse(&found[1]).ok())
        .filter(is_asset_bundle)
        .collect()
}

/// The first id in a bundle, preferring the object key form.
pub fn client_id(js: &str) -> Option<Found> {
    let first = |pattern: &Regex| pattern.captures(js).map(|found| found[1].to_owned());
    first(&OBJECT_KEY)
        .map(Found::Key)
        .or_else(|| first(&QUERY_STRING).map(Found::Query))
}

#[cfg(test)]
mod tests {
    use super::*;

    // Fake 32 character ids. Real ones never appear in this repository.
    const ID_A: &str = "FAKEaaaaFAKEaaaaFAKEaaaaFAKE0001";
    const ID_B: &str = "FAKEbbbbFAKEbbbbFAKEbbbbFAKE0002";

    fn listed(html: &str) -> Vec<String> {
        bundle_urls(html).into_iter().map(String::from).collect()
    }

    #[test]
    fn lists_asset_bundles_in_document_order() {
        let html = r#"<html><head>
            <script crossorigin src="https://a-v2.sndcdn.com/assets/0-aaa.js"></script>
            <script type="text/javascript" src='https://a-v2.sndcdn.com/assets/49-bbb.js' defer></script>
            <script>window.x = 1;</script>
            </head></html>"#;

        assert_eq!(
            listed(html),
            [
                "https://a-v2.sndcdn.com/assets/0-aaa.js",
                "https://a-v2.sndcdn.com/assets/49-bbb.js",
            ]
        );
    }

    #[test]
    fn lists_nothing_but_soundclouds_own_asset_bundles() {
        let html = r#"
            <script src="https://js.example-analytics.com/assets/tag.js"></script>
            <script src="http://a-v2.sndcdn.com/assets/plain-http.js"></script>
            <script src="https://a-v2.sndcdn.com.evil.test/assets/x.js"></script>
            <script src="https://evilsndcdn.com/assets/x.js"></script>
            <script src="https://a-v2.sndcdn.com/other/x.js"></script>
            <script src="https://a-v2.sndcdn.com/assets/x.css"></script>
            <script src="https://a-v2.sndcdn.com:8443/assets/x.js"></script>
            <script src="https://user@a-v2.sndcdn.com/assets/x.js"></script>
            <script data-src="https://a-v2.sndcdn.com/assets/lazy.js"></script>
            <script src="/assets/relative.js"></script>"#;

        assert_eq!(listed(html), Vec::<String>::new());
    }

    #[test]
    fn finds_the_object_key_form_before_the_query_form() {
        for js in [
            format!(r#"a.exports={{api:"x",client_id:"{ID_A}",env:"p"}}"#),
            format!(r#"{{ client_id : "{ID_A}" }}"#),
            format!(r#""?client_id={ID_B}";c={{client_id:"{ID_A}"}}"#),
        ] {
            assert!(client_id(&js) == Some(Found::Key(ID_A.to_owned())), "{js}");
        }
        let query = format!(r#"u="https://api-v2.soundcloud.com/x?client_id={ID_B}&app=1""#);
        assert!(client_id(&query) == Some(Found::Query(ID_B.to_owned())));
    }

    #[test]
    fn takes_no_other_key_and_no_other_length() {
        let long = format!("{ID_A}X");
        let short = &ID_A[..31];
        for js in [
            format!(r#"{{oauth_client_id:"{ID_A}"}}"#),
            format!(r#"{{client_id:"{long}"}}"#),
            format!(r#"{{client_id:"{short}"}}"#),
            format!("?client_id={long}&x=1"),
            format!("?client_id={short}&x=1"),
            format!("?google_client_id={ID_A}"),
            "client_id:e.clientId".to_owned(),
        ] {
            assert!(client_id(&js).is_none(), "{js}");
        }
    }
}
