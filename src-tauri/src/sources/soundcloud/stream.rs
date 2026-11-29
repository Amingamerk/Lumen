//! A song's audio: what the reply about one track and the reply about one of its
//! transcodings say. SoundCloud's replies are unofficial and are not trusted: an
//! address is used only on a known host, and one that is missing is never made
//! up.

use std::fmt;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use reqwest::Url;
use serde::Deserialize;
use serde_json::Value;

use super::scrape::on_domain;
use super::search::{Media, Transcoding, playability};
use crate::catalog::{Playability, Unplayable};

/// A resolved stream: the address, until when it works and what to send with it.
#[derive(Clone, PartialEq)]
pub struct Stream {
    pub url: String,
    /// Never the token: the audio servers are given the address alone.
    pub headers: Vec<(String, String)>,
    /// Unix seconds after which the address stops working.
    pub expires_at: u64,
}

/// How long an address that names no expiry is trusted: short, so that a wrong
/// guess costs one request, never a long dead address.
const ASSUMED_LIFE_S: u64 = 300;
/// The only host that is asked for a transcoding's address, with the token.
const API_HOST: &str = "api-v2.soundcloud.com";
/// The domains the audio itself may come from.
const AUDIO_DOMAINS: [&str; 2] = ["sndcdn.com", "soundcloud.cloud"];
/// Addresses worth asking for: the best, and one in case it is gone.
const MAX_CANDIDATES: usize = 2;

/// One track as the web API answers about it.
#[derive(Deserialize)]
struct Reply {
    id: u64,
    policy: Option<String>,
    streamable: Option<bool>,
    media: Option<Media>,
    track_authorization: Option<String>,
}

/// Never shows the address, which is signed for this account.
impl fmt::Debug for Stream {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Stream")
            .field("expires_at", &self.expires_at)
            .finish_non_exhaustive()
    }
}

/// The addresses to ask for the audio of track `id`, the best first and never
/// none, or why the song may not be played. `None` when the reply is not about
/// that track.
pub(super) fn candidates(body: &str, id: u64) -> Option<Result<Vec<String>, Unplayable>> {
    // The serde error is dropped on purpose: it can quote the body.
    let reply: Reply = serde_json::from_str(body).ok()?;
    if reply.id != id {
        return None;
    }
    match playability(
        reply.policy.as_deref(),
        reply.streamable,
        reply.media.as_ref(),
    ) {
        Playability::Whole => {}
        Playability::No(why) => return Some(Err(why)),
        Playability::Unsaid => return Some(Err(Unplayable::Refused)),
    }
    let mut plain: Vec<Transcoding> = reply
        .media
        .map(|media| media.transcodings)
        .unwrap_or_default()
        .into_iter()
        .filter(Transcoding::plain)
        .collect();
    // A progressive file seeks best. Otherwise the reply's order is kept.
    plain.sort_by_key(|transcoding| transcoding.format.protocol != "progressive");
    let preview = plain
        .iter()
        .filter_map(|transcoding| transcoding.url.as_deref())
        .any(|url| url.contains("/preview/"));
    let authorization = reply.track_authorization.as_deref();
    let mut found: Vec<String> = Vec::new();
    for transcoding in plain {
        let address = transcoding
            .url
            .as_deref()
            .and_then(|url| media_address(url, authorization));
        // One of each form, so the second is a different one.
        if let Some(address) = address
            && found.len() < MAX_CANDIDATES
            && !found.iter().any(|known| form(known) == form(&address))
        {
            found.push(address);
        }
    }
    if found.is_empty() {
        let why = if preview {
            Unplayable::Preview
        } else {
            Unplayable::Refused
        };
        return Some(Err(why));
    }
    Some(Ok(found))
}

/// The last part of an address's path, which names the form it asks for.
fn form(address: &str) -> &str {
    let path = address.split_once('?').map_or(address, |(path, _)| path);
    path.rsplit('/').next().unwrap_or(path)
}

/// The address to ask, if it is one of the web API's media addresses: the token
/// goes with the request. An address of a preview is not taken.
fn media_address(url: &str, authorization: Option<&str>) -> Option<String> {
    let mut url = Url::parse(url).ok()?;
    let ours = on_domain(&url, API_HOST)
        && url.host_str() == Some(API_HOST)
        && url.path().starts_with("/media/")
        && !url.path().contains("/preview/");
    if !ours {
        return None;
    }
    // The id is appended later, which a fragment would swallow.
    url.set_fragment(None);
    if let Some(authorization) = authorization {
        url.query_pairs_mut()
            .append_pair("track_authorization", authorization);
    }
    Some(url.into())
}

/// The address a transcoding reply gives, as it was written.
pub(super) fn link(body: &str) -> Option<String> {
    #[derive(Deserialize)]
    struct Link {
        url: String,
    }
    let link: Link = serde_json::from_str(body).ok()?;
    (!link.url.is_empty()).then_some(link.url)
}

/// The address as it was understood, if it is HTTPS on a SoundCloud audio host.
/// The player is given this form, so it cannot read another host into it.
pub(super) fn audio_address(url: &str) -> Option<String> {
    let url = Url::parse(url).ok()?;
    AUDIO_DOMAINS
        .iter()
        .any(|domain| on_domain(&url, domain))
        .then(|| url.into())
}

/// Unix seconds at which the signed address stops working.
pub(super) fn expiry(url: &str, now_ms: u64) -> u64 {
    let now_s = now_ms / 1_000;
    Url::parse(url)
        .ok()
        .and_then(|url| {
            url.query_pairs()
                .find_map(|(name, value)| match name.as_ref() {
                    "Expires" | "expires" => value.parse().ok(),
                    "Policy" => policy_expiry(&value),
                    _ => None,
                })
        })
        // One that has passed already is a clock that is off, or no expiry.
        .filter(|&at| at > now_s)
        .unwrap_or(now_s + ASSUMED_LIFE_S)
}

/// The end of a CloudFront policy, which is base64 with `-_~` for `+=/`.
fn policy_expiry(policy: &str) -> Option<u64> {
    let standard = policy.replace('-', "+").replace('_', "=").replace('~', "/");
    let json: Value = serde_json::from_slice(&STANDARD.decode(standard).ok()?).ok()?;
    json.pointer("/Statement/0/Condition/DateLessThan/AWS:EpochTime")?
        .as_u64()
}

#[cfg(test)]
mod tests {
    use base64::engine::general_purpose::STANDARD;
    use serde_json::{Value, json};

    use super::*;

    const NOW_MS: u64 = 1_700_000_000_000;
    const NOW_S: u64 = NOW_MS / 1_000;

    fn transcoding(protocol: &str, name: &str) -> Value {
        json!({
            "url": format!("https://api-v2.soundcloud.com/media/soundcloud:tracks:42/{name}/stream/{protocol}"),
            "snipped": false,
            "format": {"protocol": protocol, "mime_type": "audio/mpeg"}
        })
    }

    fn track(transcodings: Vec<Value>) -> Value {
        json!({
            "kind": "track", "id": 42, "policy": "ALLOW", "streamable": true,
            "track_authorization": "FAKE.auth&x=1",
            "media": {"transcodings": transcodings}
        })
    }

    fn media(protocol: &str, name: &str) -> String {
        format!(
            "https://api-v2.soundcloud.com/media/soundcloud:tracks:42/{name}/stream/{protocol}?track_authorization=FAKE.auth%26x%3D1"
        )
    }

    #[test]
    fn a_progressive_stream_comes_first_and_two_addresses_are_the_most() {
        let body = track(vec![
            transcoding("ctr-encrypted-hls", "drm"),
            transcoding("hls", "a"),
            transcoding("hls", "b"),
            transcoding("progressive", "c"),
        ]);

        assert_eq!(
            candidates(&body.to_string(), 42),
            Some(Ok(vec![media("progressive", "c"), media("hls", "a")]))
        );
    }

    #[test]
    fn previews_encrypted_and_blocked_songs_have_no_address_and_say_why() {
        use Unplayable::{Blocked, Preview, Refused};
        let whole = || vec![transcoding("progressive", "a")];
        let mut preview = transcoding("progressive", "a");
        preview["snipped"] = json!(true);
        let mut named_preview = transcoding("progressive", "a");
        named_preview["url"] =
            json!("https://api-v2.soundcloud.com/media/soundcloud:tracks:42/a/preview/progressive");
        let changed = |key: &str, value: Value| {
            let mut changed = track(whole());
            changed[key] = value;
            changed
        };

        for (body, why) in [
            (track(vec![preview]), Preview),
            (track(vec![named_preview]), Preview),
            (track(vec![transcoding("cbc-encrypted-hls", "a")]), Refused),
            (track(vec![]), Refused),
            (changed("policy", json!("SNIP")), Preview),
            (changed("policy", json!("BLOCK")), Blocked),
            (changed("streamable", json!(false)), Refused),
            (changed("media", Value::Null), Refused),
        ] {
            assert_eq!(candidates(&body.to_string(), 42), Some(Err(why)), "{body}");
        }
    }

    #[test]
    fn only_the_web_apis_media_addresses_are_asked() {
        // The request carries the token.
        for url in [
            "https://evil.test/media/x",
            "http://api-v2.soundcloud.com/media/x",
            "https://api-v2.soundcloud.com.evil.test/media/x",
            "https://user@api-v2.soundcloud.com/media/x",
            "https://api-v2.soundcloud.com:8443/media/x",
            "https://soundcloud.com/media/x",
            "https://api-v2.soundcloud.com/me",
            "https://api-v2.soundcloud.com/media/../me",
            "not an address",
        ] {
            let mut bad = transcoding("progressive", "a");
            bad["url"] = json!(url);

            let found = candidates(&track(vec![bad]).to_string(), 42);

            assert_eq!(found, Some(Err(Unplayable::Refused)), "{url}");
        }
    }

    #[test]
    fn a_reply_about_something_else_is_not_read() {
        let body = track(vec![transcoding("hls", "a")]).to_string();

        assert_eq!(candidates(&body, 43), None);
        for other in ["", "{}", "[]", "<html></html>", r#"{"id": "42"}"#] {
            assert_eq!(candidates(other, 42), None, "{other}");
        }
    }

    #[test]
    fn a_link_reply_gives_its_address() {
        assert_eq!(
            link(r#"{"url": "https://cf-media.sndcdn.com/a.mp3"}"#).as_deref(),
            Some("https://cf-media.sndcdn.com/a.mp3")
        );
        for other in ["", "{}", "[]", r#"{"url": 1}"#, r#"{"url": ""}"#] {
            assert_eq!(link(other), None, "{other}");
        }
    }

    #[test]
    fn audio_comes_from_soundclouds_own_hosts_over_https() {
        for url in [
            "https://cf-media.sndcdn.com/a.128.mp3?Policy=x",
            "https://cf-hls-media.sndcdn.com/playlist/a.m3u8",
            "https://playback.media-streaming.soundcloud.cloud/a/playlist.m3u8?expires=1",
        ] {
            assert_eq!(audio_address(url).as_deref(), Some(url));
        }
        for url in [
            "http://cf-media.sndcdn.com/a.mp3",
            "https://sndcdn.com.evil.test/a.mp3",
            "https://evilsndcdn.com/a.mp3",
            "https://user@cf-media.sndcdn.com/a.mp3",
            "https://cf-media.sndcdn.com:8443/a.mp3",
            "file:///C:/a.mp3",
            "",
        ] {
            assert_eq!(audio_address(url), None, "{url}");
        }
    }

    #[test]
    fn the_expiry_is_read_from_the_signed_address() {
        let at = NOW_S + 3_600;
        let policy = format!(
            r#"{{"Statement":[{{"Resource":"*","Condition":{{"DateLessThan":{{"AWS:EpochTime":{at}}}}}}}]}}"#
        );
        let policy = STANDARD
            .encode(policy)
            .replace('+', "-")
            .replace('=', "_")
            .replace('/', "~");
        let base = "https://cf-media.sndcdn.com/a.mp3";

        for url in [
            format!("{base}?Expires={at}&Signature=x"),
            format!("{base}?expires={at}"),
            format!("{base}?Policy={policy}&Signature=x"),
        ] {
            assert_eq!(expiry(&url, NOW_MS), at, "{url}");
        }
    }

    #[test]
    fn an_address_that_names_no_expiry_is_trusted_briefly() {
        let base = "https://cf-media.sndcdn.com/a.mp3";
        let assumed = NOW_S + ASSUMED_LIFE_S;

        for query in ["", "?Policy=%%%", "?Expires=soon", "?Expires=12", "?x=1"] {
            assert_eq!(
                expiry(&format!("{base}{query}"), NOW_MS),
                assumed,
                "{query}"
            );
        }
    }
}
