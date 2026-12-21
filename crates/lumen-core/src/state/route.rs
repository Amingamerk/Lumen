use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// The view shown in the main frame.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "view", rename_all = "lowercase")]
pub enum Route {
    Home,
    /// The page of mixes, picks and playlists to try.
    Discover,
    Search,
    Library,
    /// The settings page.
    Settings,
    Playlist {
        id: String,
    },
    /// The page of an album, artist or playlist that a search hit opened.
    Hit {
        id: Uuid,
    },
}

/// Whether the command line asks for the 5,000-track sample playlist.
pub fn wants_list<I>(args: I) -> bool
where
    I: IntoIterator,
    I::Item: AsRef<str>,
{
    args.into_iter().any(|arg| arg.as_ref() == "--list")
}

/// Whether a `--list` run is to open the library the last one left, as
/// `scripts/milestone-check.ps1` does to restart the app on one it has filled.
pub fn wants_kept_list<I>(args: I) -> bool
where
    I: IntoIterator,
    I::Item: AsRef<str>,
{
    args.into_iter().any(|arg| arg.as_ref() == "--keep-list")
}

impl Route {
    /// Picks the opening route from command-line arguments. `--list` opens
    /// the 5,000-track playlist directly so RAM checks need no clicking.
    pub fn from_args<I>(args: I) -> Self
    where
        I: IntoIterator,
        I::Item: AsRef<str>,
    {
        if wants_list(args) {
            Self::Playlist {
                id: crate::catalog::LONG_PLAYLIST_ID.to_owned(),
            }
        } else {
            Self::Home
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::catalog::LONG_PLAYLIST_ID;
    use crate::state::test_support::playlist_route;

    #[test]
    fn route_defaults_to_home_without_list_flag() {
        assert_eq!(Route::from_args(std::iter::empty::<&str>()), Route::Home);
        assert_eq!(Route::from_args(["lumen.exe"]), Route::Home);
        assert_eq!(Route::from_args(["lumen.exe", "--listing"]), Route::Home);
    }

    #[test]
    fn list_flag_selects_the_long_playlist_route() {
        let expected = playlist_route(LONG_PLAYLIST_ID);
        assert_eq!(Route::from_args(["--list"]), expected);
        assert_eq!(Route::from_args(["lumen.exe", "--list"]), expected);
    }

    #[test]
    fn routes_serialize_with_a_view_tag() {
        let cases = [
            (Route::Home, json!({ "view": "home" })),
            (Route::Discover, json!({ "view": "discover" })),
            (Route::Search, json!({ "view": "search" })),
            (Route::Library, json!({ "view": "library" })),
            (Route::Settings, json!({ "view": "settings" })),
            (
                playlist_route("abc"),
                json!({ "view": "playlist", "id": "abc" }),
            ),
        ];

        for (route, wire) in cases {
            assert_eq!(serde_json::to_value(&route).unwrap(), wire);
            assert_eq!(serde_json::from_value::<Route>(wire).unwrap(), route);
        }
    }

    #[test]
    fn routes_reject_unknown_views_and_missing_ids() {
        for wire in [
            json!({ "view": "preferences" }),
            json!({ "view": "playlist" }),
            json!("home"),
        ] {
            assert!(
                serde_json::from_value::<Route>(wire.clone()).is_err(),
                "accepted {wire}"
            );
        }
    }
}
