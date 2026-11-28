//! A song's track metadata from `spclient`, the one place the web player has an
//! ISRC for a liked song (spike #6: the library pages carry none).

use serde_json::Value;

use super::Session;
use super::web::{self, AccessToken, ClientToken};
use crate::library::SpotifyMeta;
use crate::sources::youtube::Request;

const METADATA_URL: &str = "https://spclient.wg.spotify.com/metadata/4/track/";

/// The request for the metadata of the song `id`. `None` for an id that is not
/// a Spotify track id, which then goes into no address.
pub fn metadata(
    session: &Session,
    version: &str,
    access: &AccessToken,
    client: &ClientToken,
    id: &str,
) -> Option<Request> {
    let url = format!("{METADATA_URL}{}?market=from_token", gid(id)?);
    Some(web::signed_get(session, version, access, client, url))
}

/// The 32 hex digit form of a 22 character base62 track id.
fn gid(id: &str) -> Option<String> {
    if id.len() != 22 {
        return None;
    }
    let number = id.bytes().try_fold(0_u128, |number, byte| {
        let digit = match byte {
            b'0'..=b'9' => byte - b'0',
            b'a'..=b'z' => byte - b'a' + 10,
            b'A'..=b'Z' => byte - b'A' + 36,
            _ => return None,
        };
        number.checked_mul(62)?.checked_add(u128::from(digit))
    })?;
    Some(format!("{number:032x}"))
}

/// What the reply says of the song. `None` for one Lumen cannot read.
pub fn parse(body: &str) -> Option<SpotifyMeta> {
    let reply: Value = serde_json::from_str(body).ok()?;
    reply["gid"].as_str()?;
    let ids = reply["external_id"].as_array().into_iter().flatten();
    let isrc = ids
        .filter(|id| id["type"] == "isrc")
        .find_map(|id| isrc(id["id"].as_str()?));
    Some(SpotifyMeta {
        isrc,
        // Left out when the song is not.
        explicit: reply["explicit"] == true,
    })
}

/// Two letters, three letters or digits, seven digits. Hyphens are dropped.
fn isrc(raw: &str) -> Option<String> {
    let isrc = raw.replace('-', "").to_ascii_uppercase();
    let bytes = isrc.as_bytes();
    let valid = bytes.len() == 12
        && bytes[..2].iter().all(u8::is_ascii_uppercase)
        && bytes[2..5].iter().all(u8::is_ascii_alphanumeric)
        && bytes[5..].iter().all(u8::is_ascii_digit);
    valid.then_some(isrc)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_track_id_becomes_its_32_hex_digits() {
        // Measured in spike #6.
        assert_eq!(
            gid("4uLU6hMCjMI75M1A2tKUQC").as_deref(),
            Some("93bc414a606747b2b612491ef83d5a3e")
        );
        assert_eq!(
            gid("0000000000000000000010").as_deref(),
            Some("0000000000000000000000000000003e")
        );
        for other in [
            "",
            "short",
            "000000000000000000000/",
            "ZZZZZZZZZZZZZZZZZZZZZZ",
        ] {
            assert_eq!(gid(other), None, "{other}");
        }
    }

    #[test]
    fn the_isrc_and_the_explicit_mark_are_read() {
        let meta = |isrc: Option<&str>, explicit| SpotifyMeta {
            isrc: isrc.map(str::to_owned),
            explicit,
        };
        for (body, expected) in [
            (
                r#"{"gid":"00","explicit":true,"external_id":[
                    {"type":"upc","id":"1"},{"type":"isrc","id":"us-um7-17-03861"}]}"#,
                meta(Some("USUM71703861"), true),
            ),
            (r#"{"gid":"00"}"#, meta(None, false)),
            // Not an ISRC: it would only be searched for in vain.
            (
                r#"{"gid":"00","external_id":[{"type":"isrc","id":"nonsense"}]}"#,
                meta(None, false),
            ),
        ] {
            assert_eq!(parse(body), Some(expected), "{body}");
        }
        for body in ["<html>", "{}", "[]"] {
            assert_eq!(parse(body), None, "{body}");
        }
    }
}
