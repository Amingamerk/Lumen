//! The web client's requests, with the headers a browser sends, and what their
//! replies say.

use reqwest::Url;

use serde::Deserialize;

use super::session::{self, Profile};
use super::{Session, scrape};
use crate::sources::youtube::{Request, Response};

pub const HOME_URL: &str = "https://soundcloud.com/";
const ORIGIN: &str = "https://soundcloud.com";
const TOKEN_URL: &str = "https://secure.soundcloud.com/oauth/token";
const ME_URL: &str = "https://api-v2.soundcloud.com/me";
const SEARCH_URL: &str = "https://api-v2.soundcloud.com/search/tracks";
const TRACKS_URL: &str = "https://api-v2.soundcloud.com/tracks";
/// How many songs one search asks for, which is also the most that are shown.
pub const SEARCH_PAGE: usize = 50;
const API_URL: &str = "https://api-v2.soundcloud.com";
/// How many likes or playlists one page of an import asks for.
const IMPORT_PAGE: usize = 50;
/// Found in the challenges of DataDome, SoundCloud's bot protection.
const BOT_CHECK_MARKERS: [&str; 2] = ["captcha", "datadome"];
/// Longer than any real display name.
const MAX_NAME_CHARS: usize = 100;

/// A public page or script. Never carries the token.
pub fn page(session: &Session, url: &str) -> Request {
    Request {
        url: url.to_owned(),
        headers: vec![
            ("user-agent", session.user_agent.clone()),
            ("accept", "*/*".to_owned()),
            ("accept-language", session.accept_language.clone()),
        ],
        body: String::new(),
    }
}

/// Who is signed in.
pub fn me(session: &Session, client_id: &str) -> Request {
    // The id is letters and digits only, so it needs no escaping.
    api(session, &format!("{ME_URL}?client_id={client_id}"))
}

/// The first page of songs matching `query`.
pub fn search(session: &Session, client_id: &str, query: &str) -> Request {
    let limit = SEARCH_PAGE.to_string();
    let url = Url::parse_with_params(
        SEARCH_URL,
        [
            ("q", query),
            ("client_id", client_id),
            ("limit", limit.as_str()),
            ("offset", "0"),
            ("linked_partitioning", "1"),
        ],
    )
    .expect("a constant address is valid");
    api(session, url.as_str())
}

/// One track, with the forms its audio comes in.
pub fn track(session: &Session, client_id: &str, id: u64) -> Request {
    api(session, &format!("{TRACKS_URL}/{id}?client_id={client_id}"))
}

/// The first page of the songs related to the track `id`, a number.
pub fn related(session: &Session, client_id: &str, id: u64) -> Request {
    let limit = SEARCH_PAGE;
    api(
        session,
        &format!(
            "{TRACKS_URL}/{id}/related?client_id={client_id}&limit={limit}&offset=0&linked_partitioning=1"
        ),
    )
}

/// Where one form of a track's audio is. `address` must already have been judged
/// to be one of the web API's: the token goes with it.
pub fn media(session: &Session, client_id: &str, address: &str) -> Request {
    // The address was built from a parsed one, with or without a query.
    let joint = if address.contains('?') { '&' } else { '?' };
    api(session, &format!("{address}{joint}client_id={client_id}"))
}

pub fn likes_path(user: u64) -> String {
    format!("/users/{user}/track_likes")
}

pub fn playlists_path(user: u64) -> String {
    format!("/users/{user}/playlists_without_albums")
}

/// A page of a list: the first one, or the one at `next`, an address already
/// judged to be the web API's for that list.
pub fn list_page(session: &Session, client_id: &str, path: &str, next: Option<&str>) -> Request {
    match next {
        Some(address) => media(session, client_id, address),
        None => api(
            session,
            &format!(
                "{API_URL}{path}?client_id={client_id}&limit={IMPORT_PAGE}&linked_partitioning=1"
            ),
        ),
    }
}

/// One playlist, with the ids of its songs.
pub fn playlist(session: &Session, client_id: &str, id: u64) -> Request {
    api(
        session,
        &format!("{API_URL}/playlists/{id}?client_id={client_id}"),
    )
}

/// Several songs at once. The ids are digits only.
pub fn tracks(session: &Session, client_id: &str, ids: &[String]) -> Request {
    let ids = ids.join("%2C");
    api(
        session,
        &format!("{TRACKS_URL}?ids={ids}&client_id={client_id}"),
    )
}

/// A call to the web API, as the web player makes it: the only requests that
/// carry the token.
fn api(session: &Session, url: &str) -> Request {
    let mut request = page(session, url);
    request.headers.extend([
        ("origin", ORIGIN.to_owned()),
        ("referer", HOME_URL.to_owned()),
        ("authorization", format!("OAuth {}", session.oauth_token)),
    ]);
    request
}

/// Trades `refresh_token`, which works once, for new tokens. The refresh token
/// is the only proof it carries: no `authorization` header and no cookie.
pub fn refresh(session: &Session, client_id: &str, refresh_token: &str) -> Request {
    let form = Url::parse_with_params(
        HOME_URL,
        [
            ("client_id", client_id),
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh_token),
        ],
    )
    .expect("a constant address is valid");
    Request {
        url: TOKEN_URL.to_owned(),
        headers: vec![
            ("user-agent", session.user_agent.clone()),
            ("accept", "application/json; charset=utf-8".to_owned()),
            ("accept-language", session.accept_language.clone()),
            (
                "content-type",
                "application/x-www-form-urlencoded".to_owned(),
            ),
            ("origin", ORIGIN.to_owned()),
            ("referer", HOME_URL.to_owned()),
        ],
        body: form.query().expect("parameters were added").to_owned(),
    }
}

/// What a refresh gave.
#[derive(Deserialize)]
pub struct RefreshedTokens {
    pub access_token: String,
    /// The one for next time. Absent if the old one still stands.
    pub refresh_token: Option<String>,
}

/// No token appears in `Debug` output.
impl std::fmt::Debug for RefreshedTokens {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RefreshedTokens").finish_non_exhaustive()
    }
}

pub fn parse_refresh(body: &str) -> Option<RefreshedTokens> {
    // The serde error is dropped on purpose: it can quote the body.
    let tokens: RefreshedTokens = serde_json::from_str(body).ok()?;
    let usable = session::is_valid_token(&tokens.access_token)
        && tokens
            .refresh_token
            .as_deref()
            .is_none_or(session::is_valid_token);
    usable.then_some(tokens)
}

/// Only what is shown or asked for later. The rest of the profile, such as the
/// email address, is never read.
#[derive(Deserialize)]
struct Me {
    id: u64,
    username: String,
}

pub fn parse_me(body: &str) -> Option<Profile> {
    // The serde error is dropped on purpose: it can quote the body.
    let me: Me = serde_json::from_str(body).ok()?;
    Some(Profile {
        id: me.id,
        name: me.username.chars().take(MAX_NAME_CHARS).collect(),
    })
}

/// Where a public page that redirects from `from` may be followed to.
pub fn redirect_target(from: &str, location: &str) -> Option<String> {
    let target = Url::parse(from).ok()?.join(location).ok()?;
    ["soundcloud.com", "sndcdn.com"]
        .iter()
        .any(|domain| scrape::on_domain(&target, domain))
        .then(|| target.into())
}

/// SoundCloud's anti-bot service answers with a captcha challenge.
pub fn is_bot_check(response: &Response) -> bool {
    let text = match response.status {
        401 | 403 => [Some(&response.body), response.location.as_ref()],
        300..=399 => [None, response.location.as_ref()],
        _ => return false,
    };
    text.into_iter().flatten().any(|text| names_a_captcha(text))
}

/// For a reply that should have been data and was not.
pub fn names_a_captcha(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    BOT_CHECK_MARKERS.iter().any(|marker| text.contains(marker))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sources::soundcloud::session::fake::{TOKEN, session};

    fn header<'a>(request: &'a Request, name: &str) -> Option<&'a str> {
        let found = request.headers.iter().find(|(n, _)| *n == name);
        found.map(|(_, value)| value.as_str())
    }

    #[test]
    fn only_the_api_request_carries_the_token() {
        let session = session(TOKEN);

        let public = page(&session, HOME_URL);
        let api = me(&session, "FAKEid");
        let found = search(&session, "FAKEid", "a&b=c #d");

        assert_eq!(
            found.url,
            "https://api-v2.soundcloud.com/search/tracks?q=a%26b%3Dc+%23d&client_id=FAKEid&limit=50&offset=0&linked_partitioning=1"
        );
        assert_eq!(
            header(&found, "authorization"),
            header(&api, "authorization")
        );
        assert_eq!(header(&public, "authorization"), None);
        assert_eq!(header(&public, "cookie"), None);
        assert_eq!(api.url, "https://api-v2.soundcloud.com/me?client_id=FAKEid");
        let expected = format!("OAuth {TOKEN}");
        assert_eq!(header(&api, "authorization"), Some(expected.as_str()));
        assert_eq!(header(&api, "origin"), Some("https://soundcloud.com"));
        assert_eq!(header(&api, "referer"), Some("https://soundcloud.com/"));
        for request in [public, api] {
            assert_eq!(
                header(&request, "user-agent"),
                Some("Mozilla/5.0 FakeAgent")
            );
            assert_eq!(
                header(&request, "accept-language"),
                Some("da-DK,da;q=0.9,en-US;q=0.8")
            );
        }
    }

    #[test]
    fn a_refresh_is_a_form_that_carries_neither_the_token_nor_a_cookie() {
        let session = session(TOKEN);

        let request = refresh(&session, "FAKEid", "FAKE+refresh/=&x");

        assert_eq!(request.url, "https://secure.soundcloud.com/oauth/token");
        assert_eq!(
            request.body,
            "client_id=FAKEid&grant_type=refresh_token&refresh_token=FAKE%2Brefresh%2F%3D%26x"
        );
        assert_eq!(
            request.headers,
            [
                ("user-agent", "Mozilla/5.0 FakeAgent".to_owned()),
                ("accept", "application/json; charset=utf-8".to_owned()),
                ("accept-language", "da-DK,da;q=0.9,en-US;q=0.8".to_owned()),
                (
                    "content-type",
                    "application/x-www-form-urlencoded".to_owned()
                ),
                ("origin", "https://soundcloud.com".to_owned()),
                ("referer", "https://soundcloud.com/".to_owned()),
            ]
        );
    }

    #[test]
    fn a_refresh_reply_gives_the_new_tokens() {
        let body = r#"{"access_token":"FAKE.new.access","refresh_token":"FAKEnext","scope":"x"}"#;

        let tokens = parse_refresh(body).unwrap();

        assert_eq!(tokens.access_token, "FAKE.new.access");
        assert_eq!(tokens.refresh_token.as_deref(), Some("FAKEnext"));

        let kept = parse_refresh(r#"{"access_token":"FAKE.new.access"}"#).unwrap();
        assert_eq!(kept.refresh_token, None);
    }

    #[test]
    fn a_refresh_reply_without_usable_tokens_gives_nothing() {
        for body in [
            "",
            "{}",
            "<html>captcha</html>",
            r#"{"refresh_token":"FAKEnext"}"#,
            r#"{"access_token":""}"#,
            r#"{"access_token":"two words"}"#,
            r#"{"access_token":"FAKE","refresh_token":"bad\r\nvalue"}"#,
            r#"{"access_token":"FAKE","refresh_token":""}"#,
        ] {
            assert!(parse_refresh(body).is_none(), "{body}");
        }
    }

    #[test]
    fn refreshed_tokens_print_no_token() {
        let body = r#"{"access_token":"FAKEaccess","refresh_token":"FAKEnext"}"#;

        let printed = format!("{:?}", parse_refresh(body).unwrap());

        assert!(!printed.contains("FAKE"), "{printed}");
    }

    #[test]
    fn reads_only_the_id_and_the_name_of_a_profile() {
        let body = r#"{"id": 42, "username": "Test Listener", "primary_email": "x@example.test"}"#;

        assert_eq!(
            parse_me(body),
            Some(Profile {
                id: 42,
                name: "Test Listener".to_owned()
            })
        );
        for other in ["", "{}", "[]", r#"{"id": 42}"#, r#"{"username": "x"}"#] {
            assert_eq!(parse_me(other), None, "{other}");
        }
    }

    #[test]
    fn redirects_are_followed_to_https_soundcloud_hosts_only() {
        let target = |location| redirect_target(HOME_URL, location);

        assert_eq!(
            target("/discover").as_deref(),
            Some("https://soundcloud.com/discover")
        );
        assert!(target("https://www.soundcloud.com/").is_some());
        assert!(target("https://a-v2.sndcdn.com/assets/1.js").is_some());
        for other in [
            "http://soundcloud.com/",
            "https://soundcloud.com.evil.test/",
            "https://notsoundcloud.com/",
            "https://soundcloud.com:8443/",
            "https://user@soundcloud.com/",
            "//evil.test/",
        ] {
            assert_eq!(target(other), None, "{other}");
        }
    }

    #[test]
    fn a_bot_check_is_a_refusal_or_redirect_that_names_a_captcha() {
        let reply = |status, body: &str, location: Option<&str>| Response {
            status,
            body: body.to_owned(),
            location: location.map(str::to_owned),
            retry_after: None,
        };
        let challenge = "https://geo.captcha-delivery.com/captcha/?x";

        assert!(is_bot_check(&reply(403, r#"{"url":"DataDome"}"#, None)));
        assert!(is_bot_check(&reply(401, "<html>captcha</html>", None)));
        assert!(is_bot_check(&reply(302, "", Some(challenge))));
        assert!(!is_bot_check(&reply(403, "", None)));
        // The ordinary pages name their bot protection too.
        assert!(!is_bot_check(&reply(200, "datadome captcha", None)));
    }
}
