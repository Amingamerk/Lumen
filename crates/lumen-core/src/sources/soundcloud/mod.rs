//! SoundCloud: the session a login window captured, the public `client_id` its
//! web player uses, and the one gate every request passes. All of it is
//! unofficial and stays in this module.

mod import;
mod pages;
mod scrape;
mod search;
mod service;
mod session;
mod source;
mod stream;
mod web;

pub use import::{Import, ImportStatus};
#[cfg(any(test, feature = "test-support"))]
pub use import::{ImportState, PlaylistProgress};
pub use service::{LoginAttempt, SoundCloud, Status, StreamFault};
pub use session::{PageIdentity, Session, refresh_token_cookie, token_cookie};
pub use stream::Stream;

/// The Credential Manager name the session is stored under.
pub const CREDENTIAL_SERVICE: &str = "lumen-soundcloud";
/// The name a `--list` run uses instead, beside its throwaway library.
pub const LIST_CREDENTIAL_SERVICE: &str = "lumen-soundcloud-list";

/// A connected service on fakes, for the tests of the modules that play its
/// songs.
#[cfg(any(test, feature = "test-support"))]
pub mod testing {
    use std::sync::Arc;

    use serde_json::json;

    pub use super::search::fake::{reply as search_reply, track as search_track};
    pub use super::session::fake::{REFRESH, TOKEN, jwt, session};
    use super::*;
    use crate::secrets::ChunkedSecret;
    use crate::secrets::fake::MemoryStore;
    use crate::sources::youtube::testing::{FakeClock, FakeTransport, TempDir};
    use crate::sources::youtube::{Response, Transport};

    // A fake 32 character id. Real ones never appear in this repository.
    pub const CLIENT_ID: &str = "FAKEaaaaFAKEaaaaFAKEaaaaFAKE0001";

    pub type Service = SoundCloud<MemoryStore, FakeTransport, FakeClock>;

    /// Signed in, with the web player's id known, so that a stream needs two
    /// requests.
    pub fn connected<T: Transport>(
        dir: &TempDir,
        clock: &FakeClock,
        transport: T,
    ) -> Arc<SoundCloud<MemoryStore, T, FakeClock>> {
        signed_in(dir, clock, transport, Some(CLIENT_ID)).0
    }

    /// Signed in, with the web player's id still to be looked up. The store is
    /// the one the session is kept in.
    pub fn without_client_id<T: Transport>(
        dir: &TempDir,
        clock: &FakeClock,
        transport: T,
    ) -> (Arc<SoundCloud<MemoryStore, T, FakeClock>>, MemoryStore) {
        signed_in(dir, clock, transport, None)
    }

    fn signed_in<T: Transport>(
        dir: &TempDir,
        clock: &FakeClock,
        transport: T,
        client_id: Option<&str>,
    ) -> (Arc<SoundCloud<MemoryStore, T, FakeClock>>, MemoryStore) {
        let store = MemoryStore::default();
        let stored = Session {
            client_id: client_id.map(str::to_owned),
            ..session(TOKEN)
        };
        let bytes = serde_json::to_vec(&stored).expect("a session");
        ChunkedSecret::new(store.clone())
            .save(&bytes)
            .expect("a memory store");
        let service = SoundCloud::new(
            store.clone(),
            transport,
            clock.clone(),
            dir.path().join("soundcloud-gate.json"),
            |_| {},
        );
        (service, store)
    }

    /// The two replies a look-up of the web player's id takes.
    pub fn web_player() -> [Response; 2] {
        let bundle = "https://a-v2.sndcdn.com/assets/0-fake.js";
        [
            ok(format!(r#"<script crossorigin src="{bundle}"></script>"#)),
            ok(format!(r#"e={{client_id:"{CLIENT_ID}"}}"#)),
        ]
    }

    pub fn ok(body: String) -> Response {
        Response {
            status: 200,
            body,
            ..Response::default()
        }
    }

    pub fn status(status: u16) -> Response {
        Response {
            status,
            ..Response::default()
        }
    }

    /// A reply about the song `id` with a stream of each of these forms.
    pub fn track(id: u64, forms: &[&str]) -> Response {
        let transcodings: Vec<_> = forms
            .iter()
            .map(|form| {
                json!({
                    "url": format!("https://api-v2.soundcloud.com/media/soundcloud:tracks:{id}/fake/stream/{form}"),
                    "snipped": false,
                    "format": {"protocol": form}
                })
            })
            .collect();
        ok(json!({
            "kind": "track", "id": id, "policy": "ALLOW", "streamable": true,
            "track_authorization": "FAKEauth",
            "media": {"transcodings": transcodings}
        })
        .to_string())
    }

    /// The signed address of the song `id`, good until `expires_s`.
    pub fn address(id: u64, expires_s: u64) -> String {
        format!("https://cf-media.sndcdn.com/fake{id}.mp3?Expires={expires_s}&Signature=fake")
    }

    pub fn link(url: &str) -> Response {
        ok(json!({ "url": url }).to_string())
    }
}
