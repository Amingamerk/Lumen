//! Header values taken from what a login page's browser says about itself.

/// Longer than any real User-Agent.
const MAX_HEADER_BYTES: usize = 512;
/// More languages than a browser sends.
const MAX_LANGUAGES: usize = 10;

/// Whether `user_agent` can be sent as a header as it is.
pub fn usable_user_agent(user_agent: &str) -> bool {
    !user_agent.trim().is_empty()
        && user_agent.len() <= MAX_HEADER_BYTES
        && user_agent.bytes().all(|b| (b' '..=b'~').contains(&b))
}

/// The `Accept-Language` header that Chromium builds from its language list.
pub fn accept_language(languages: &[String]) -> String {
    let is_tag = |tag: &&String| {
        (1..=35).contains(&tag.len()) && tag.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    };
    let weighted: Vec<String> = languages
        .iter()
        .filter(is_tag)
        .take(MAX_LANGUAGES)
        .enumerate()
        .map(|(place, tag)| match place {
            0 => tag.clone(),
            _ => format!("{tag};q=0.{}", MAX_LANGUAGES.saturating_sub(place).max(1)),
        })
        .collect();
    if weighted.is_empty() {
        "en".to_owned()
    } else {
        weighted.join(",")
    }
}
