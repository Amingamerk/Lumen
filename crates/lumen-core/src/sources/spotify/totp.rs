//! TOTP (RFC 6238, HMAC-SHA1) and the web player's secret derivation, as measured
//! in spike #6. Spotify rotates the secret and its version together.

use hmac::{Hmac, KeyInit, Mac};
use sha1::Sha1;

/// `totpVer` of the secret below.
pub const VERSION: u32 = 61;

/// Public constant from the web player bundle. It is the same for every visitor.
const CIPHER: &str = ",7/*F(\"rLJ2oxaKL^f+E1xvP@N";
const STEP_SECS: u64 = 30;

/// The six-digit code sent as `totp` and `totpServer`.
pub fn code(unix_secs: u64) -> String {
    let mut mac = Hmac::<Sha1>::new_from_slice(&key()).expect("HMAC accepts any key length");
    mac.update(&(unix_secs / STEP_SECS).to_be_bytes());
    let hash = mac.finalize().into_bytes();
    // Dynamic truncation, RFC 4226 section 5.3.
    let offset = usize::from(hash[hash.len() - 1] & 0x0f);
    let word = u32::from_be_bytes(std::array::from_fn(|at| hash[offset + at])) & 0x7fff_ffff;
    format!("{:06}", word % 1_000_000)
}

/// The HMAC key the web player builds from its obfuscated secret: each character
/// XORed with its place, the numbers written out as one text.
fn key() -> Vec<u8> {
    CIPHER
        .bytes()
        .zip((0u8..33).cycle())
        .map(|(byte, place)| (byte ^ (place + 9)).to_string())
        .collect::<String>()
        .into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Vectors computed with Node's HMAC over the transform copied from the web
    /// player bundle (web-player.4c608093.js, 2026-11-26).
    #[test]
    fn matches_the_web_player_for_the_current_version() {
        assert_eq!(VERSION, 61);
        for (time, expected) in [(0, "204513"), (59, "332823"), (1_111_111_109, "611107")] {
            assert_eq!(code(time), expected, "T={time}");
        }
    }
}
