//! Which addresses artwork may be fetched from.

use reqwest::Url;

/// The hosts that serve artwork for the services Lumen knows. Exact names: a
/// wider match would let any subdomain someone controls through.
const HOSTS: &[&str] = &[
    // YouTube Music.
    "i.ytimg.com",
    "lh3.googleusercontent.com",
    "yt3.ggpht.com",
    "yt3.googleusercontent.com",
    // SoundCloud.
    "i1.sndcdn.com",
    // Spotify.
    "i.scdn.co",
    // Spotify playlist covers: made of four songs', or the owner's own.
    "mosaic.scdn.co",
    "image-cdn-ak.spotifycdn.com",
    "image-cdn-fa.spotifycdn.com",
];

/// Parses `address` and says whether artwork may be fetched from it: HTTPS, port
/// 443, no credentials and an allowlisted host.
pub fn allowed(address: &str) -> Option<Url> {
    let url = Url::parse(address).ok()?;
    is_allowed(&url).then_some(url)
}

/// The pixels on a side of the biggest picture Lumen asks the image host for.
const FULL_PX: u32 = 800;

/// The address of a bigger version of the same picture, for the hosts that
/// serve any size by the address: Google by a suffix, SoundCloud by a name.
/// `None` when the address says nothing about its size. Always on the same
/// host, so it passes [`is_allowed`] whenever the original did.
pub fn upgraded(url: &Url) -> Option<Url> {
    let host = url.host_str()?;
    let path = url.path();
    let bigger = match host {
        "lh3.googleusercontent.com" | "yt3.ggpht.com" | "yt3.googleusercontent.com" => {
            let (stem, size) = path.rsplit_once('=')?;
            // `w544-h544-...` or `s120-...`.
            let sized = |tag: char| {
                size.strip_prefix(tag)
                    .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
            };
            if !(sized('w') || sized('s')) {
                return None;
            }
            format!("{stem}=w{FULL_PX}-h{FULL_PX}-l90-rj")
        }
        "i1.sndcdn.com" => {
            if !path.contains("-large.") {
                return None;
            }
            path.replacen("-large.", "-t500x500.", 1)
        }
        _ => return None,
    };
    let mut url = url.clone();
    url.set_path(&bigger);
    is_allowed(&url).then_some(url)
}

/// The same check for an address already parsed, such as a redirect target.
pub fn is_allowed(url: &Url) -> bool {
    url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none_or(|port| port == 443)
        && url.host_str().is_some_and(|host| HOSTS.contains(&host))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn upgraded_text(address: &str) -> Option<String> {
        upgraded(&allowed(address).unwrap()).map(|url| url.to_string())
    }

    #[test]
    fn google_sizes_are_upgraded_to_800() {
        let full = Some("https://lh3.googleusercontent.com/abc=w800-h800-l90-rj".to_owned());
        assert_eq!(
            upgraded_text("https://lh3.googleusercontent.com/abc=w544-h544-l90-rj"),
            full
        );
        assert_eq!(
            upgraded_text("https://lh3.googleusercontent.com/abc=w60-h60"),
            full
        );
        assert_eq!(
            upgraded_text("https://lh3.googleusercontent.com/abc=s120-c"),
            full
        );
        assert_eq!(
            upgraded_text("https://yt3.ggpht.com/a/b=s88-c-k-c0x00ffffff-no-rj"),
            Some("https://yt3.ggpht.com/a/b=w800-h800-l90-rj".to_owned())
        );
    }

    #[test]
    fn soundcloud_large_becomes_500_square() {
        assert_eq!(
            upgraded_text("https://i1.sndcdn.com/artworks-0-large.jpg"),
            Some("https://i1.sndcdn.com/artworks-0-t500x500.jpg".to_owned())
        );
    }

    #[test]
    fn other_addresses_are_not_upgraded() {
        for address in [
            "https://i.ytimg.com/vi/abc/hq720.jpg",
            "https://i.scdn.co/image/abc",
            "https://lh3.googleusercontent.com/abc",
            "https://lh3.googleusercontent.com/abc=rj",
            "https://i1.sndcdn.com/artworks-0-t500x500.jpg",
        ] {
            assert_eq!(upgraded_text(address), None, "{address}");
        }
    }

    #[test]
    fn an_upgraded_address_stays_on_the_allowlist() {
        let url = allowed("https://lh3.googleusercontent.com/abc=w544-h544").unwrap();
        assert!(is_allowed(&upgraded(&url).unwrap()));
    }

    #[test]
    fn an_allowlisted_https_address_passes() {
        assert!(allowed("https://i.ytimg.com/vi/abc/hq720.jpg").is_some());
        assert!(allowed("https://lh3.googleusercontent.com/x=w544-h544").is_some());
        assert!(allowed("https://i.ytimg.com:443/vi/abc/hq720.jpg").is_some());
        assert!(allowed("https://mosaic.scdn.co/640/abc").is_some());
        assert!(allowed("https://image-cdn-ak.spotifycdn.com/image/abc").is_some());
        assert!(allowed("https://image-cdn-fa.spotifycdn.com/image/abc").is_some());
    }

    #[test]
    fn everything_else_is_refused() {
        for address in [
            "http://i.ytimg.com/vi/abc/hq720.jpg",
            "https://evil.example/a.jpg",
            "https://i.ytimg.com.evil.example/a.jpg",
            "https://evil.example/@i.ytimg.com/a.jpg",
            "https://i.ytimg.com@evil.example/a.jpg",
            "https://user:pass@i.ytimg.com/a.jpg",
            "https://i.ytimg.com:8443/a.jpg",
            "https://127.0.0.1/a.jpg",
            "https://localhost/a.jpg",
            "file:///C:/Windows/win.ini",
            "data:image/png;base64,AAAA",
            "//i.ytimg.com/a.jpg",
            "not a url",
            "",
        ] {
            assert!(allowed(address).is_none(), "{address}");
        }
    }
}
