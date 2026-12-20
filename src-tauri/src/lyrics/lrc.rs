//! LRC timestamp parser for synced lyrics (`[mm:ss.xx]`, `[mm:ss.xxx]`, `[mm:ss]`).

use serde::{Deserialize, Serialize};

/// One timed lyric line ready for the UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LyricLine {
    pub time_ms: u64,
    pub text: String,
}

/// Parses an LRC string into chronologically sorted [`LyricLine`] entries.
///
/// Supports multiple leading timestamps per line (for repeated choruses),
/// 1- to 3-digit fractional seconds, optional `[offset:N]` (in milliseconds),
/// and ignores metadata tags like `[ar:...]` or `[ti:...]`.
pub fn parse_lrc(input: &str) -> Vec<LyricLine> {
    let mut offset_ms: i64 = 0;
    let mut raw: Vec<(i64, String)> = Vec::new();

    for line in input.lines() {
        let mut rest = line.trim();
        if rest.is_empty() {
            continue;
        }

        let mut timestamps = Vec::new();
        while let Some(after_open) = rest.strip_prefix('[') {
            let Some(close) = after_open.find(']') else {
                break;
            };
            let tag = &after_open[..close];
            let next = &after_open[close + 1..];
            if let Some(ms) = parse_timestamp(tag) {
                timestamps.push(ms);
                rest = next;
                continue;
            }
            if let Some(val) = parse_offset_tag(tag) {
                offset_ms = val;
                rest = next.trim();
                continue;
            }
            // Any other bracketed tag (e.g. [ar:...], [ti:...]) at start of line
            // is metadata, not a timed lyric.
            if timestamps.is_empty() && tag.contains(':') {
                rest = next.trim();
                continue;
            }
            break;
        }

        if timestamps.is_empty() {
            continue;
        }
        let text = rest.trim();
        if text.is_empty() {
            continue;
        }
        for ms in timestamps {
            raw.push((ms, text.to_owned()));
        }
    }

    let mut lines: Vec<LyricLine> = raw
        .into_iter()
        .map(|(ms, text)| {
            // In LRC, positive offset means lyrics appear earlier (subtract offset).
            let shifted = ms.saturating_sub(offset_ms).max(0);
            LyricLine {
                time_ms: u64::try_from(shifted).unwrap_or(0),
                text,
            }
        })
        .collect();
    lines.sort_by_key(|line| line.time_ms);
    lines
}

fn parse_offset_tag(tag: &str) -> Option<i64> {
    let (key, val) = tag.split_once(':')?;
    if !key.trim().eq_ignore_ascii_case("offset") {
        return None;
    }
    val.trim().parse::<i64>().ok()
}

fn parse_timestamp(tag: &str) -> Option<i64> {
    let (min_part, sec_part) = tag.trim().split_once(':')?;
    if min_part.is_empty() || !min_part.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let minutes: i64 = min_part.parse().ok()?;

    let (whole_sec, frac_ms) = match sec_part
        .split_once('.')
        .or_else(|| sec_part.split_once(':'))
    {
        Some((sec, frac)) => {
            if sec.is_empty()
                || frac.is_empty()
                || !sec.bytes().all(|b| b.is_ascii_digit())
                || !frac.bytes().all(|b| b.is_ascii_digit())
            {
                return None;
            }
            let seconds: i64 = sec.parse().ok()?;
            let ms = match frac.len() {
                1 => frac.parse::<i64>().ok()? * 100,
                2 => frac.parse::<i64>().ok()? * 10,
                3 => frac.parse::<i64>().ok()?,
                _ => frac[..3].parse::<i64>().ok()?,
            };
            (seconds, ms)
        }
        None => {
            if sec_part.is_empty() || !sec_part.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            (sec_part.parse::<i64>().ok()?, 0)
        }
    };

    if whole_sec >= 60 {
        return None;
    }

    minutes
        .checked_mul(60_000)?
        .checked_add(whole_sec.checked_mul(1_000)?)?
        .checked_add(frac_ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_standard_lrc_timestamps_and_ignores_metadata() {
        let lrc = "\
[ar:Ada Brook]
[ti:Harbor Lights]
[00:12.34]First line
[00:18.5]Second line
[01:02.005]Third line
[01:05]Fourth line
[01:08.00]
";

        assert_eq!(
            parse_lrc(lrc),
            vec![
                LyricLine {
                    time_ms: 12_340,
                    text: "First line".to_owned(),
                },
                LyricLine {
                    time_ms: 18_500,
                    text: "Second line".to_owned(),
                },
                LyricLine {
                    time_ms: 62_005,
                    text: "Third line".to_owned(),
                },
                LyricLine {
                    time_ms: 65_000,
                    text: "Fourth line".to_owned(),
                },
            ]
        );
    }

    #[test]
    fn expands_multi_timestamp_lines_and_sorts_chronologically() {
        let lrc = "\
[00:10.00][01:10.00]Chorus
[00:30.00]Verse
";

        assert_eq!(
            parse_lrc(lrc),
            vec![
                LyricLine {
                    time_ms: 10_000,
                    text: "Chorus".to_owned(),
                },
                LyricLine {
                    time_ms: 30_000,
                    text: "Verse".to_owned(),
                },
                LyricLine {
                    time_ms: 70_000,
                    text: "Chorus".to_owned(),
                },
            ]
        );
    }

    #[test]
    fn applies_offset_and_clamps_to_zero() {
        let lrc = "\
[offset:500]
[00:00.20]Early
[00:02.00]Later
";

        assert_eq!(
            parse_lrc(lrc),
            vec![
                LyricLine {
                    time_ms: 0,
                    text: "Early".to_owned(),
                },
                LyricLine {
                    time_ms: 1_500,
                    text: "Later".to_owned(),
                },
            ]
        );
    }

    #[test]
    fn rejects_malformed_timestamps() {
        let lrc = "\
[00:75.00]Invalid seconds
[xx:10.00]Non-numeric
[00:10.ab]Bad fraction
[00:12.50]Valid line
";

        assert_eq!(
            parse_lrc(lrc),
            vec![LyricLine {
                time_ms: 12_500,
                text: "Valid line".to_owned(),
            }]
        );
    }
}
