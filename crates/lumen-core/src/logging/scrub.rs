//! Takes anything secret out of a log line before it is written.

use std::borrow::Cow;
use std::sync::LazyLock;

use regex::Regex;

/// A web address: its scheme and host are kept (the user name before an `@` is
/// not), everything after the host goes.
static ADDRESS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?P<scheme>[A-Za-z][A-Za-z0-9+.\-]*://)(?:[^\s/?#@"'<>]*@)?(?P<host>[^\s/?#"'<>()\[\]]*)[^\s"'<>()\[\]]*"#)
        .expect("the address pattern is valid")
});

/// A header that is secret as a whole, to the end of its line.
static HEADER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?i)["']?\b(?P<name>set-cookies?|cookies?|proxy-authorization|authorization|x-api-key|client-token)\b["']?\s*[:=]\s*(?:"[^"]*"|'[^']*'|[^\r\n]*)"#,
    )
        .expect("the header pattern is valid")
});

static BEARER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\bbearer\s+[\w.~+/=\-]+").expect("the bearer pattern is valid")
});

static OAUTH: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\boauth\s+[\w.~+/=\-]+").expect("the oauth pattern is valid")
});

/// A JSON web token, which is secret also with no name before it. Its header is
/// JSON, so it starts with the encoding of `{"`.
static JWT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\beyJ[\w\-]*\.[\w\-]+\.[\w\-]+").expect("the jwt pattern is valid")
});

/// A name and its value, as `name=value`, `name: value` or in JSON. Whether the
/// name is a secret's is decided by [`is_secret_name`].
static PAIR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?P<name>[A-Za-z0-9_.\-]+)(?P<sep>["']?\s*[:=]\s*["']?)(?P<value>[^\s"'&;,}\[\]]+)"#,
    )
    .expect("the pair pattern is valid")
});

/// Words that end a secret's name wherever they stand, as in `accesstoken`.
const SECRET_ENDINGS: [&str; 14] = [
    "token",
    "secret",
    "password",
    "passwd",
    "cookie",
    "signature",
    "apikey",
    "clientid",
    "sapisid",
    "apisid",
    "psid",
    "hsid",
    "psidts",
    "psidcc",
];
/// Short words that count only as a whole word of the name, so `inside` and
/// `keyring` do not.
const SECRET_WORDS: [&str; 5] = ["sig", "sid", "ssid", "auth", "key"];
/// Two words that make a secret's name together.
const SECRET_PAIRS: [(&str, &str); 5] = [
    ("client", "id"),
    ("session", "id"),
    ("sp", "dc"),
    ("sp", "t"),
    ("api", "key"),
];

/// The words of a name: split at `_`, `.` and `-`, and in camel case before each
/// capital that follows a small letter or digit.
fn words(name: &str) -> Vec<String> {
    let mut words = vec![String::new()];
    let mut before: Option<char> = None;
    for letter in name.chars() {
        if matches!(letter, '_' | '.' | '-') {
            words.push(String::new());
        } else {
            if letter.is_ascii_uppercase()
                && before
                    .is_some_and(|before| before.is_ascii_lowercase() || before.is_ascii_digit())
            {
                words.push(String::new());
            }
            words
                .last_mut()
                .expect("there is always a word")
                .push(letter.to_ascii_lowercase());
        }
        before = Some(letter);
    }
    words.retain(|word| !word.is_empty());
    words
}

/// Whether a name is that of a secret: `access_token`, `accessToken`,
/// `__Secure-3PSID`, `sessionId`; not `inside`, `keyring` or `sidecar`.
fn is_secret_name(name: &str) -> bool {
    let words = words(name);
    let Some(last) = words.last() else {
        return false;
    };
    // The plural too: `tokens`, `cookies`.
    let singular = last.strip_suffix('s').unwrap_or(last);
    if SECRET_ENDINGS
        .iter()
        .any(|ending| last.ends_with(ending) || singular.ends_with(ending))
        || SECRET_WORDS.contains(&singular)
    {
        return true;
    }
    let last = singular;
    words.len() > 1
        && SECRET_PAIRS
            .iter()
            .any(|&(first, second)| words[words.len() - 2] == first && last == second)
}

/// Hides what must never reach the log: cookies, tokens, signed query strings
/// and where a window went. A web address keeps only its scheme and host, since
/// its path and query can carry a signature, an id or a one-time code. This is a
/// safety net for text that might carry one, such as an error from a library;
/// the events themselves are written without secrets.
pub fn scrub(text: &str) -> Cow<'_, str> {
    let mut scrubbed = Cow::Borrowed(text);
    let steps: [(&Regex, &str); 5] = [
        (&ADDRESS, "${scheme}${host}/..."),
        (&HEADER, "${name}: [hidden]"),
        (&BEARER, "Bearer [hidden]"),
        (&OAUTH, "OAuth [hidden]"),
        (&JWT, "[hidden]"),
    ];
    for (pattern, replacement) in steps {
        if let Cow::Owned(replaced) = pattern.replace_all(&scrubbed, replacement) {
            scrubbed = Cow::Owned(replaced);
        }
    }
    // Only text that holds a secret is copied.
    if PAIR
        .captures_iter(&scrubbed)
        .any(|found| is_secret_name(&found["name"]))
    {
        let replaced = PAIR.replace_all(&scrubbed, |found: &regex::Captures| {
            if is_secret_name(&found["name"]) {
                format!("{}{}[hidden]", &found["name"], &found["sep"])
            } else {
                found[0].to_owned()
            }
        });
        scrubbed = Cow::Owned(replaced.into_owned());
    }
    scrubbed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_web_address_keeps_only_its_host() {
        let line = "stream failed: https://rr1---sn-abc.googlevideo.com/videoplayback?expire=1767225600&sig=AOq0QJ8w&ip=1.2.3.4 (403)";

        let scrubbed = scrub(line);

        assert_eq!(
            scrubbed,
            "stream failed: https://rr1---sn-abc.googlevideo.com/... (403)"
        );
    }

    #[test]
    fn a_path_with_a_signature_is_hidden_too() {
        let scrubbed =
            scrub("get https://rr2.googlevideo.com/videoplayback/expire/1767/sig/AOq0 failed");

        assert!(!scrubbed.contains("AOq0"));
        assert!(scrubbed.contains("https://rr2.googlevideo.com/"));
    }

    #[test]
    fn a_login_popup_address_is_not_kept() {
        let scrubbed = scrub(
            "popup opened for https://accounts.google.com/o/oauth2/auth?client_id=abc&state=xyz",
        );

        assert!(!scrubbed.contains("oauth2"));
        assert!(!scrubbed.contains("abc"));
        assert!(!scrubbed.contains("xyz"));
    }

    #[test]
    fn a_user_name_in_an_address_is_dropped() {
        let scrubbed = scrub("proxy http://me:hunter2@proxy.local:8080/ failed");

        assert!(!scrubbed.contains("hunter2"));
        assert!(scrubbed.contains("proxy.local:8080"));
    }

    #[test]
    fn cookie_and_authorization_headers_are_hidden_to_the_end_of_the_line() {
        let scrubbed = scrub("sent Cookie: SID=abc; SAPISID=def; __Secure-3PSID=ghi\nnext line");

        assert!(!scrubbed.contains("abc"));
        assert!(!scrubbed.contains("def"));
        assert!(!scrubbed.contains("ghi"));
        assert!(scrubbed.ends_with("\nnext line"));

        let scrubbed = scrub("Authorization: SAPISIDHASH 1767_abcdef");
        assert!(!scrubbed.contains("abcdef"));
    }

    #[test]
    fn bearer_tokens_are_hidden() {
        let scrubbed = scrub("header was Bearer BQDx9-aZ_q.123~+/= and more");

        assert!(!scrubbed.contains("BQDx9"));
        assert!(scrubbed.contains("and more"));
    }

    #[test]
    fn named_secrets_are_hidden_in_pairs_and_in_json() {
        let line = r#"body {"access_token":"tok123","client_id":"cid456","name":"night owl"} sp_dc=dc789&api_key=key000 oauth-token: ot111"#;

        let scrubbed = scrub(line);

        for secret in ["tok123", "cid456", "dc789", "key000", "ot111"] {
            assert!(!scrubbed.contains(secret), "{secret} survived: {scrubbed}");
        }
        assert!(scrubbed.contains("night owl"));
    }

    #[test]
    fn camel_case_secret_names_are_hidden_in_json_and_in_pairs() {
        let line = r#"{"accessToken":"BQaccess","refreshToken":"rfrefresh","authToken":"auth123","sessionId":"sess456"} accessToken=pairaccess&refreshToken=pairrefresh authToken: pairauth sessionId=pairsess"#;

        let scrubbed = scrub(line);

        for secret in [
            "BQaccess",
            "rfrefresh",
            "auth123",
            "sess456",
            "pairaccess",
            "pairrefresh",
            "pairauth",
            "pairsess",
        ] {
            assert!(!scrubbed.contains(secret), "{secret} survived: {scrubbed}");
        }
    }

    #[test]
    fn an_oauth_token_without_a_header_is_hidden() {
        let scrubbed = scrub("sent OAuth 2-12345-abcDEF and went on");

        assert!(!scrubbed.contains("12345"));
        assert!(scrubbed.contains("and went on"));
    }

    #[test]
    fn refresh_tokens_are_hidden_in_cookies_pairs_and_json() {
        for line in [
            "found oauth_refresh_token=FAKErefresh here",
            "found oauth_refresh_token: FAKErefresh here",
            "sent refresh_token=FAKErefresh",
            r#"reply {"refresh_token":"FAKErefresh","scope":"x"}"#,
            r#"reply {"refresh_token": "FAKE+re/fresh=="}"#,
        ] {
            let scrubbed = scrub(line);
            assert!(!scrubbed.contains("FAKE"), "{line} became {scrubbed}");
            assert!(scrubbed.contains("[hidden]"), "{scrubbed}");
        }
    }

    #[test]
    fn the_form_body_of_a_token_refresh_is_hidden() {
        let scrubbed =
            scrub("client_id=FAKEid&grant_type=refresh_token&refresh_token=FAKE%2Brefresh%2F%3D");

        assert_eq!(
            scrubbed,
            "client_id=[hidden]&grant_type=refresh_token&refresh_token=[hidden]"
        );
    }

    #[test]
    fn a_jwt_is_hidden_with_or_without_a_name_before_it() {
        let jwt = "eyJhbGciOiJub25lIn0.eyJleHAiOjF9.RkFLRXNpZ25hdHVyZQ";
        for line in [
            format!("could not read {jwt}"),
            format!("sent OAuth {jwt}"),
            format!("oauth_token={jwt}"),
            format!(r#"{{"access_token":"{jwt}"}}"#),
            format!("({jwt}) was refused"),
        ] {
            let scrubbed = scrub(&line);
            for part in jwt.split('.') {
                assert!(!scrubbed.contains(part), "{line} became {scrubbed}");
            }
        }
    }

    #[test]
    fn a_quoted_cookie_header_is_hidden_to_its_closing_quote() {
        let line = r#"headers {"cookie": "NID=aaa; CONSENT=bbb", "accept": "text/html"}"#;

        let scrubbed = scrub(line);

        assert!(!scrubbed.contains("aaa"), "{scrubbed}");
        assert!(!scrubbed.contains("bbb"), "{scrubbed}");
        assert!(scrubbed.contains("text/html"), "{scrubbed}");
    }

    #[test]
    fn a_plural_cookies_header_is_hidden() {
        let scrubbed = scrub("sent cookies: NID=aaa; CONSENT=bbb");

        assert!(!scrubbed.contains("aaa"));
        assert!(!scrubbed.contains("bbb"));
    }

    #[test]
    fn the_timestamp_and_context_cookies_of_a_google_session_are_hidden() {
        let scrubbed = scrub("__Secure-1PSIDTS=tsval __Secure-1PSIDCC: ccval");

        assert!(!scrubbed.contains("tsval"));
        assert!(!scrubbed.contains("ccval"));
    }

    #[test]
    fn plain_words_that_contain_a_secret_name_are_left_alone() {
        let line = "inside: the keyring could not open (sidecar: yt-dlp)";

        assert_eq!(scrub(line), line);
    }

    #[test]
    fn text_without_secrets_is_returned_as_it_is() {
        let line = "lumen: could not keep the volume: the library is not open";

        assert!(matches!(scrub(line), Cow::Borrowed(_)));
        assert_eq!(scrub(line), line);
    }
}
