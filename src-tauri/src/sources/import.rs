//! What a library import tells the UI, the same for every service that reads
//! likes and playlists, and what their updates share: which liked songs to put
//! on top and which playlists to read again. The wire shape is mirrored in
//! `src/lib/ipc.ts`.

use std::collections::{HashMap, HashSet};

use serde::Serialize;

use crate::catalog::SourceKind;
use crate::library::{Library, LibraryError, Listable, Listed, PlaylistContent};

/// Why an update is refused before anything is asked.
pub(crate) const NO_IMPORT: &str = "there is no finished import to update; import first";
/// Why an update is refused for a sign-in of another account.
pub(crate) const OTHER_ACCOUNT: &str =
    "this looks like another account than the last import's; choose Import again";
/// How many liked songs at the end of a page have to be listed already for an
/// update to read no further. More than one, as a song liked anew moves up.
pub(crate) const KNOWN_TAIL: usize = 3;

/// Pages of liked songs within which the last import's have to turn up, where
/// nothing surer tells the account, or the account is taken to be another.
pub(crate) const ACCOUNT_PAGES: usize = 5;

/// The liked songs an update reads, newest first, until it reaches those the
/// last import listed.
pub(crate) struct NewLikes<T> {
    /// Each song with whether it was listed already.
    read: Vec<(T, bool)>,
    seen: HashSet<String>,
    /// Some song read was listed already.
    pub met_known: bool,
}

impl<T> NewLikes<T> {
    pub fn start() -> Self {
        Self {
            read: Vec::new(),
            seen: HashSet::new(),
            met_known: false,
        }
    }

    /// Adds a page, each song with its id at the service and whether it was
    /// listed already. True once nothing new can follow: the list `ends` here,
    /// or the page does in songs listed before.
    pub fn page(&mut self, songs: Vec<(String, T, bool)>, ends: bool) -> bool {
        let tail = songs.len().min(KNOWN_TAIL);
        let reached = tail > 0
            && songs[songs.len() - tail..]
                .iter()
                .all(|(_, _, known)| *known);
        for (id, song, known) in songs {
            self.met_known |= known;
            // A list that shifted between two pages can name a song twice.
            if self.seen.insert(id) {
                self.read.push((song, known));
            }
        }
        ends || reached
    }

    /// Whether what has been read ends in enough songs listed before to tell
    /// that this is the list the last import read, where nothing else does.
    pub fn ends_in_known(&self) -> bool {
        self.known_at_end() >= KNOWN_TAIL
    }

    /// How many songs listed before what has been read ends in.
    pub fn known_at_end(&self) -> usize {
        let known = self.read.iter().rev().take_while(|(_, known)| *known);
        known.count()
    }

    /// How many of the songs read were listed before.
    pub fn known(&self) -> usize {
        self.read.iter().filter(|(_, known)| *known).count()
    }

    /// The songs to put on top, newest first, and how many of them are new:
    /// everything down to the last new one, as one listed before that stands
    /// above a new one has been liked again since.
    pub fn into_top(self) -> (Vec<T>, usize) {
        let new = self.read.iter().filter(|(_, known)| !known).count();
        let end = self
            .read
            .iter()
            .rposition(|(_, known)| !known)
            .map_or(0, |last| last + 1);
        let top = self.read.into_iter().take(end).map(|(song, _)| song);
        (top.collect(), new)
    }
}

/// What the listed playlists ask of an update.
pub(crate) struct Sorted<P> {
    /// Those to read, in the service's order.
    read: Vec<P>,
    /// What the local copy of each holds.
    before: HashMap<String, PlaylistContent>,
    /// Those whose name or cover was written anew, and whether the name was.
    refreshed: Vec<(String, bool)>,
}

/// Sorts the listed playlists into those to read and the others, writing new
/// names and covers. One no longer listed keeps its local copy.
pub(crate) fn sort_listed<P: Listable>(
    library: &Library,
    kind: SourceKind,
    listed: Vec<P>,
) -> Result<Sorted<P>, LibraryError> {
    let mut sorted = Sorted {
        read: Vec::new(),
        before: HashMap::new(),
        refreshed: Vec::new(),
    };
    let mut seen = HashSet::new();
    for playlist in listed {
        // A list that shifted between two pages can name one twice.
        if !seen.insert(playlist.listed().service_id.to_owned()) {
            continue;
        }
        match library.see_listed_playlist(kind, playlist.listed())? {
            Listed::Read {
                playlist: local,
                before,
            } => {
                sorted.before.extend(before.map(|before| (local, before)));
                sorted.read.push(playlist);
            }
            Listed::Refreshed {
                playlist: local,
                renamed,
            } => sorted.refreshed.push((local, renamed)),
            Listed::Unchanged => {}
        }
    }
    Ok(sorted)
}

/// What a service keeps of the update it runs.
#[derive(Default)]
pub(crate) struct UpdateRun {
    /// The run shown is an update.
    pub on: bool,
    /// Its changed playlists are queued, so their progress can be shown.
    pub queued: bool,
    songs: usize,
    changed: HashSet<String>,
    before: HashMap<String, PlaylistContent>,
}

impl UpdateRun {
    pub fn new(on: bool) -> Self {
        Self {
            on,
            ..Self::default()
        }
    }

    pub fn added(&mut self, songs: usize) {
        self.songs += songs;
    }

    /// Takes in the sorted playlists: those to read, and the ids of those to
    /// tell the UI of at once.
    pub fn take<P>(&mut self, sorted: Sorted<P>) -> (Vec<P>, Vec<String>) {
        self.before = sorted.before;
        let renamed = sorted.refreshed.iter().filter(|(_, renamed)| *renamed);
        self.changed.extend(renamed.map(|(id, _)| id.clone()));
        let refreshed = sorted.refreshed.into_iter().map(|(id, _)| id).collect();
        (sorted.read, refreshed)
    }

    /// Counts the playlist `id` as changed if reading it left it other than it
    /// was.
    pub fn wrote(&mut self, library: &Library, id: &str) {
        if !self.on {
            return;
        }
        let now = library.playlist_content(id).ok().flatten();
        if now.as_ref() != self.before.get(id) {
            self.changed.insert(id.to_owned());
        }
    }

    /// What to say it changed, once it is done.
    pub fn changes(&self) -> UpdateChanges {
        UpdateChanges {
            songs: self.songs,
            playlists: self.changed.len(),
        }
    }
}

/// Where an import stands.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(
    tag = "state",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ImportState {
    Idle,
    Importing,
    /// An earlier run left it unfinished.
    Paused,
    /// A fixed text says why.
    Stopped {
        message: String,
    },
    Done,
}

/// What an update added or changed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize)]
pub struct UpdateChanges {
    /// New liked songs.
    pub songs: usize,
    /// Playlists added, changed or renamed.
    pub playlists: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct PlaylistProgress {
    pub done: usize,
    pub total: usize,
}

/// All the UI may know.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportStatus {
    /// Rises with every change, so an older one can be dropped.
    pub revision: u64,
    #[serde(flatten)]
    pub state: ImportState,
    /// How many songs the imported list holds.
    pub imported: usize,
    /// How many likes the latest import has read.
    pub read: usize,
    /// How far the playlists have come, once all of them are known.
    pub playlists: Option<PlaylistProgress>,
    /// The run shown is an update, not an import.
    pub update: bool,
    /// Nothing runs, no import is left unfinished, and there is something of
    /// an import to go on from (imported liked songs or playlists, or likes
    /// read to their end), so an update can bring the library in step.
    pub updatable: bool,
    /// What the update changed, once it is done.
    pub changes: Option<UpdateChanges>,
}
