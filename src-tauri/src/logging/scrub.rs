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
    Regex::new(r"(?i)\b(set-cookie|cookie|proxy-authorization|authorization|x-api-key|client-token)\b\s*[:=][^\r\n]*")
        .expect("the header pattern is valid")
});

static BEARER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\bbearer\s+[\w.~+/=\-]+").expect("the bearer pattern is valid")
});

/// A named secret and its value, as `name=value`, `name: value` or in JSON. The
/// name is made of whole words (`access_token`, `__Secure-3PSID`), so `inside`
/// or `keyring` are not mistaken for one.
static NAMED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?i)\b(?P<name>(?:[a-z0-9_]+[.\-])*(?:[a-z0-9]+_)*(?:token|secret|password|passwd|cookie|signature|sig|sid|sapisid|apisid|hsid|ssid|psid|psidts|psidcc|sp_dc|sp_t|auth|apikey|api_key|key|client_id|clientid)s?)\b(?P<sep>["']?\s*[:=]\s*["']?)[^\s"'&;,}\[\]]+"#,
    )
    .expect("the name pattern is valid")
});

/// Hides what must never reach the log: cookies, tokens, signed query strings
/// and where a window went. A web address keeps only its scheme and host, since
/// its path and query can carry a signature, an id or a one-time code. This is a
/// safety net for text that might carry one, such as an error from a library;
/// the events themselves are written without secrets.
pub fn scrub(text: &str) -> Cow<'_, str> {
    let mut scrubbed = Cow::Borrowed(text);
    let steps: [(&Regex, &str); 4] = [
        (&ADDRESS, "${scheme}${host}/..."),
        (&HEADER, "$1: [hidden]"),
        (&BEARER, "Bearer [hidden]"),
        (&NAMED, "${name}${sep}[hidden]"),
    ];
    for (pattern, replacement) in steps {
        if let Cow::Owned(replaced) = pattern.replace_all(&scrubbed, replacement) {
            scrubbed = Cow::Owned(replaced);
        }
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
