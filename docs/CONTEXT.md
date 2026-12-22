# Lumen - domain context

Glossary and model boundaries for Milestone 1 onwards. Behaviour and numbers: [PROJECT.md](PROJECT.md).
Decisions: [adr/](adr/README.md). Use these names in code, tickets and tests.

## Glossary

### Track
One song as Lumen knows it: own `id`, title, artists, optional album, duration, artwork URL, optional ISRC,
and a list of `SourceRef`. The same song on several services is one Track with several refs. A Track is
metadata; it holds no Stream URL. Queue, playlists, likes and history refer to Tracks.

### Artwork
The picture of a Track (or of a playlist: an imported one's own cover, else its first song that has one). The webview never learns where
it lives: it asks for `lumen://art/<size>/<track id>`, with a size of 64 (rows, the player bar) or 300 (cards, page
heads), and Rust fetches it once from an allowlisted image host, resizes it and keeps it on disk. A picture that
cannot be had leaves the placeholder cover showing.

### SourceRef and SourceKind
`SourceRef` is a pointer to one item on one service: `kind` + the service's own `id`.
`SourceKind` is `YouTube` (YouTube Music), `SoundCloud` or `Spotify`.

### Playlist, Album and Collection
A playlist is an ordered list of Tracks that someone put together; an album is a release by its artists.
**Collection** is the word for either one: both are shown as cards. Sample playlists and albums exist as test and `--list` fixtures; live albums, artists and playlists also open from Search on the hit page (`HitPage`). What the user sees in their library are **local playlists**: made, renamed and deleted by the user,
stored in the library, listed in the sidebar and in the Library view, and opened on the playlist route.
An **imported playlist** is a local playlist copied from Spotify, SoundCloud or YouTube Music, marked as such, with that
service's name, cover and order. The user may rename it, add, remove and reorder its songs, hide it, or delete it, all
inside Lumen only. A re-import only appends songs it has not seen and keeps a name the user chose and the hidden choice.
A deleted imported playlist is **ignored**: updates skip it until Settings restores it. One removed on the service stays.

A playlist holds **entries**, each a place in the list that points to a Track. The same Track added twice is two
entries, and removing one moves the later ones up. Deleting a playlist removes its entries and nothing else: the
Tracks, likes and history stay. Playlists keep the order they were made in; reordering comes later. A playlist
the user made has no source of its own; its songs do. A song taken
out of a playlist can be put back from the notice that says so (**undo**, or Ctrl+Z): at its place or the nearest one
left, with its date added. Only the latest removal can be undone, and only while Lumen runs. The filter box on a
playlist's page shows the entries whose title, artist or album holds every word typed, in any case; each keeps its
own place, so playing or removing one acts on that entry, and songs are not moved while it is on.

### Track slice
Some consecutive rows of one list (`offset`, `limit`, at most 200) with the list's total. The whole list
stays in Rust; the playlist route asks for the slices it is about to show.

### Shelf
One horizontal row of cards on Home: of songs or of Collections. **Recently played**, **Liked songs** and **Your
playlists** show the library as it changes; the **Recommendation rows** follow them.

### Recommendation rows
Three shelves of songs on Home, each at most 8 long and hidden when it has nothing to show. Rust builds them from
the library and the kept **Radio** answers once for each visit of Home, so they stay put while it is open, and
sends no request to any service for them (their cards' **Artwork** loads as any card's does). Each follows the
**Recommender**'s rules: one song once (copies count as one), only songs that can be played, at most 2 by one
artist in a row. No song is in two rows; they are filled in the order below, except that **Rediscover** comes before
the artists' songs. Pressing a card queues its row and plays from that card.

- **Because you played X**: songs of the kept radio answers of X, the latest heard (not skipped or failed) of the
  last 50 different songs that has one for a signed-in login (YouTube Music or SoundCloud) and less than 24 hours
  old. Both services' answers are mixed and ordered as a **Radio** does it, without the user's own songs: songs
  played lately are left out unless nothing else is left, often-skipped ones go further back. Never X itself. The
  songs shown are kept in the library, so that they can be played.
- **More from artists you like**: library songs by artists with a liked song or at least 3 finished plays, the
  highest score first (skipped songs rank down). None of the last 50 different songs played, unless nothing else is
  left (then the one heard longest ago first).
- **Rediscover**: songs that are liked or have at least 3 heard plays and were not played in the last 30 days (one
  never played in Lumen counts), the highest score first. The 30 days stand in for the last-50 rule here.

### Discover
The page under Home. Rust builds it from the library and the kept **Radio** answers once for each visit and for each
source chip, and sends no request to any service for it. Its sections, each hidden when empty: songs played lately,
each starting a **Radio** on a press; up to two **Because you played X** rows; up to 12 picks from liked songs' kept
radios and liked artists; up to 8 playlists, ranked by liked artists and by how long they have rested; and
**Rediscover**, holding what the picks left. No song is in two of the last three kinds of song rows.

### Search
A query plus a source chip (`All`, `YouTube`, `SoundCloud` or `Spotify`) and a type chip (`All`, `Songs`, `Albums`, `Artists`
or `Playlists`). Rust does the searching and remembers the last query and chips.

- `All` searches YouTube Music, SoundCloud and, while the **Spotify playback account** is connected, Spotify;
  each other source chip searches that one. Only Enter and a type
  chip send a search, and only for a query that is not blank; changing the source chip sends nothing. One search
  makes at most one YouTube Music request through its gate and one SoundCloud search through its gate (which
  first looks up the `client_id` if none is stored). What each found is kept in memory for an hour (50 searches at
  most each), for that one Session. A search that was already answered shows its answer without a request. A
  replaced search sends nothing more.
- Each service answers on its own: what arrives shows at once, and one that fails or may not be asked never hides
  the others' results. Their songs take turns in one list, each row with its source badges.
- Under the `All` source chip one song is one row, whichever services found it. Another source chip lists its hits
  as they came. Nothing is asked of any service to decide it. Hits are one song if the library holds their refs in
  one Track, or they have the same ISRC. Otherwise their titles have to be the same, and then:
  - with both lengths known, the **Match** scoring of those titles accepts them without review (overall 80 or more)
    and the lengths are at most 3 s apart;
  - with a YouTube Music hit that has no length (the songs of the `All` type chip's list have none), the first
    artists are the same name, not merely alike. A hit of another service without a length is joined to nothing.
- Titles are the same if their words are equal, in order, once these are dropped: features, an artist's whole name
  put before the title, "original mix", and what an upload adds (official, music, video, audio, lyric, lyrics,
  visualizer, hd, hq, remastered, remaster, free, download, premiere, and a year beside remaster or remastered).
  Such a word is dropped where it is a tag (in brackets, after a dash) or one of a run of them; on its own at an
  end of the title itself only hd, hq, visualizer, remaster, remastered and premiere are, so "Video Games" and
  "Free Love" keep theirs. Any other word on either side keeps the hits apart.
- A hit is compared with the row's first hit only (YouTube Music, else Spotify, else SoundCloud), so likeness does
  not chain; any hit of the row can share its ISRC. The first length a row's hits give is the row's, Spotify's
  before SoundCloud's, and a later hit has to be within 3 s of it, so two cuts never share a row. A row holds one
  ref of each service. The order the services answer in does not change the rows they end as. A row with a Spotify
  hit shows Spotify's title and artists.
- A row plays from YouTube Music, else SoundCloud, else Spotify's web player, and its menu has **Play on** for
  each source it can play from. A press that picks no source plays what the row's Track in the library plays when
  queued, if that is not the row's own: its **Match** or **Source choice**, or, where the library holds the row's
  refs in two Tracks, the stream of the one the row goes by. This holds for a Spotify-only row and under a source
  chip too. A Track with no stream is followed only if the user chose Spotify for it: while it waits for a Match, or
  has none, the row's own stream plays. A press still waiting for the library plays nothing once a later play
  command is made (another row, a list, a queue jump, next, previous or Start radio).
- What is kept when a row is pressed, liked, queued or added is one Track with the row's refs. A row goes by the id
  of the Track the library holds one of its refs in (a liked one first), so it may change as answers arrive; an id a
  row went by before still names it until the query changes. Keeping a row never moves a ref off another Track, nor
  gives a Track a second YouTube Music or SoundCloud ref: such a ref stays out. A Track with a Spotify ref keeps
  the title and artists of its first one, which the web player plays and is checked against the title of, whatever
  another service or a second Spotify ref calls the song.
- Away from the Search and a hit page, a like, queue or add is about the library's own Track, not a result still
  held under the same id.
- The `All` type chip finds a **top result** (the best match, with up to 3 quick-play songs), songs, albums,
  artists and playlists. The other type chips ask for one type only. Albums, artists and playlists are listed with
  their pictures. Unknown shelves in a reply are skipped. All but songs come from YouTube Music.
  A top result that is a song is shown only on its card (played there, its other actions in the card's menu),
  and the quick-play rows are filled from the Songs list, which keeps those songs too.
- A YouTube Music album, artist or playlist (a row, or the top result card) can be opened: a **hit page** lists its
  songs, which play and queue like search results and stay playable while the page is open. A hit whose service has
  no page to open is plain text, not pressable. The page is asked for only by that click, with one request through
  YouTube Music's gate (its `browse` page, the first page of songs only; an artist shows the songs of its Songs
  shelf), kept in memory for an hour, so opening it again sends nothing. A `429`, a cool-down, a paused gate or any
  failure is not retried: the page says why and offers Try again, which asks again only when pressed.
- SoundCloud finds songs only (the first 50), so it is asked under the `All` and `Songs` type chips, and under its
  own source chip, which hides the type chips. A song that is blocked, DRM-protected or only a preview and is the
  same song as a playable row only gives that row a struck-through SoundCloud badge (its ref is not kept, played or
  offered), or nothing if the row already plays from SoundCloud. If the library holds that ref, the row goes by that
  Track's id only when it has a YouTube Music hit, which then plays ahead of it, and the Track keeps its own title
  and artists unless it gains its first Spotify ref. On its own it is listed as one that cannot be
  played, after the playable songs (under the SoundCloud chip, where it came). The others play and queue like any
  song.
- Spotify finds songs only (the first 20, those the account can play), so it is asked like SoundCloud: under the
  `All` and `Songs` type chips and its own source chip. It is asked on the playback account alone, never with the
  import's Session: one search query per search, no retry, answers kept for an hour; a search under way sends
  nothing more once the account changes. The **Spotify safety gate** covers it: while stopped nothing more is
  searched, and a `429`, `401`, `403` or challenge met by a search stops playback too. A chip change or Enter then
  shows no Spotify results; rows already under `All` when the web player met the stop stay until then. After 3
  unexpected answers with no search that worked between them, search alone is paused until Lumen is restarted:
  answers already kept still show, and playback goes on. Without the account, while stopped or while paused, the
  Spotify chip says so. A hit is the same Track the import would make of it. Pressing one that only Spotify has
  keeps it in the library and plays it as a Queue of its own in the **Spotify web player**; it can be liked, queued and put in a playlist
  like any kept Track. In a playlist it is matched like any other Spotify song, except that a song no import has
  brought is matched by its title and artists, counted as not explicit: its ISRC is never asked for, so the
  import's sign-in is neither used nor kept for it, also if an import brings the song later. Its result row has no
  **Start radio** button.

### Queue
The ordered list of what plays. Starting a Collection or a catalog search result replaces it with all of their
Tracks. Pressing a row of a local playlist, the liked songs or the recently played replaces it with the whole
list, by Track id, and plays from that row. Only the current entry is resolved, when its turn comes; one that
cannot be resolved is skipped with a **Notice** (after five skips in a row, or when the account is why, playback
stops with the error instead). A song with nothing to play from (unmatched) is skipped with a Notice and, as
that sends no request, does not count towards the five: at most one round of the Queue is passed over this way,
and **Previous** passes such songs over backwards. A song matching has not reached yet is told as "not matched
yet", and several songs passed over at once make one Notice. Play on a Queue that stopped on such a song reads
it again. With the **Spotify playback account** connected, a song matching has not reached yet that does not go to
the **Spotify web player** is not passed over at once: its **Match** is asked for with one search, and it plays, or
is skipped with a Notice, which counts towards the five. A live YouTube Music result empties it and plays by itself;
once the library keeps it, it becomes the first entry, so that autoplay follows it. When Next or the end of a track
passes the last entry, the **Recommender** appends an **autoplay** pick and keeps a few upcoming. The history is the entries before the current one. The whole Queue stays in
Rust; the UI asks for the upcoming or history rows it shows, a window at a time.

### Jump
Pressing a row of the queue panel plays that entry now, by key. A **Next up** row passes over the entries before
it: they join the history without having played, as pressing Next that often would, and Previous walks back
through them. They were never heard, so they get no row in the **play** log and are no **skips**; only the song
that was playing ends as `skipped`, as with Next. A **History** row plays again from the same place in the
Queue: the entries after it, the song that was playing among them, wait as before, so nothing is added,
removed or reordered. Shuffle, repeat and the list order are left alone (a jump moves only the current entry),
and a picked entry keeps its autoplay mark and has more picks kept waiting behind it. The entry starts as any
other: from its pre-resolved stream, its match, or Spotify's web player, and the next 1-2 are resolved ahead.

### Shuffle and repeat
**Shuffle** changes only the play order: the upcoming entries play in a random order, each once, ahead of the
autoplay picks. A list started while shuffled leads with the chosen row and keeps every other song upcoming. The
history stays what played, so Previous walks back through it. The list order is kept beside the play order. Turning
shuffle off goes back to it from the current entry: the songs after it, then those before it that have not played.
Play next and Add to queue also take their place in the list order, and so does a drag made without shuffle; a drag
made while shuffled changes the play order only.
**Repeat** is `off`, `all` or `one`. With `all` the Queue starts over after its last entry, in list order without
shuffle (shuffled, the songs that were there before shuffle was turned on are shuffled then). Previous goes back
over the latest such wrap, not further. With `one` a song that ends by itself plays again, while Next still moves
on. The Recommender adds picks only with repeat off. Both settings are kept between launches.

### Queue entry
One place in the Queue: a Track plus a `key` that is unique and never reused, so the same Track twice is two
entries. Reordering moves an upcoming entry before another, by key.
**Clear queue** drops every upcoming entry. The notice that says so offers **undo** (also Ctrl+Z): the same entries go
back behind the current song, which plays on, in their order, with their autoplay marks and the **Radio** that ran, and
in the shuffle setting of that moment. Rust keeps them while Lumen runs, for the latest clear only. They do not go
back once the user has queued a song, moved to another one, or started a list or a radio; a notice then says so.

### Recommender
What picks the **autoplay** songs a **Refill** has not brought, from the library and nothing else: no request is sent
for a pick. It reads each song's **signals** from the history and the likes: its plays, those that finished, its **skips** (a play moved on
from, `skipped`, with less than 30 s listened; `replaced`, `failed`, `exit` and `interrupted` plays never are),
whether it is liked (in Lumen, or among the imported Spotify, SoundCloud or YouTube Music likes), when it was last played and at
what time of day it is played. Liked, often-finished and rested songs and songs heard at about this time of day
rank up; skipped songs rank down. Rules:

- One **song** is all the library's Tracks that share a ref or an ISRC, or have the same title and an artist in
  common with lengths within 3 s (compared without case, accents and punctuation; an unknown length matches
  nothing). Their signals are added up and the song is picked once, from its YouTube Music copy if it has one.
- Never the current or an upcoming song.
- None of the last 50 different songs played, nor one among the latest Queue entries before the current one. When
  nothing else is left, they come back, the one heard longest ago first.
- At most 2 songs by one artist in a row, counted over the end of the Queue. This limit is never relaxed.
- Only songs with something to play from: not a Spotify song without a Match, one SoundCloud will not stream or a
  made-up sample of a `--list` run's library.
- **Related** songs come first, ranked among themselves by their signals; any other song only when no related one
  may come next (one that is left can still wait out the two-in-a-row artist limit). Related are songs by an artist of a recently heard song (one of the last 20 not skipped, or the playing
  one; the user's own or one a service offered, never a pick from the library alone, though a restored Queue's entries count as the user's own) and songs a service has offered
  for any seed since the app started (copies count as one song). A **Radio**'s own favourites follow the same
  rule, against the artists of its seed and what was offered for its seeds.

The weights are data (`recs/taste.rs`). A thread of its own copies the library into memory through a separate
read-only connection, at start and about a second after a change; a pick reads that copy only, so the player never
waits for it. An empty library, or one that cannot be used, gives no picks.

### Radio
The songs **Start radio** puts behind a song, the **seed**: a button on every playable song row and in the player
bar, except on a Search result only Spotify has. The seed plays, or goes on if it is current (a stand-alone song becomes the Queue's first entry, a paused one
resumes); any other seed replaces the Queue. When the songs arrive they take the place of the upcoming entries,
marked as picks, behind whatever the user queued since the press. Rust asks `Source::related` of each service the
seed has a ref of (its own or its **Match**'s), YouTube Music and SoundCloud, side by side: the kept answer, or one
request through that service's **Account-safety gate**, never a further page. YouTube Music's request waits until
the current song's first run for its stream has ended, so that the song's own run goes first; a retry is not waited for. No search is made to find the
seed on another service. SoundCloud's blocked, preview and DRM-only songs are left out. An answer is kept in the library for
24 hours for the login that asked; a new login and a disconnect drop that service's. Each service answers on its own:
once one has brought songs the other has 5 seconds left, YouTube Music's not counted while its request is held back
(a request already sent is let finish, and its answer is still kept). A
newer radio, or a new list (also **Clear queue**), ends one that still waits: it sends nothing more and never changes
the Queue; moving on in the Queue does not. The services' songs are mixed with up to 25 of the user's own (liked or
heard, not played lately, and either by an artist of the seed or offered by a service for this or an earlier seed of
the radio). A song's place in each list counts, YouTube Music's twice as much, and the shares add up;
a song found in several places is queued once, and the library's Track gains the ref of each service that offered it
(a Spotify song gains none: its Match decides). Then the **Recommender**'s rules apply: each song once and not the
seed or one queued behind it, none played lately unless nothing else is left (then the one heard longest ago first),
the more often skipped the further back, and at most 2 by one artist in a row (one that would be a third waits for
another artist, or is left out). Without a song from either service (no ref, a failure, nothing left) the radio is up
to 25 picks from the library alone. A service that failed or took too long is named in a **Notice**. With no song at
all the Queue is left as it is, and a Notice says so. The queued songs are kept in the library, and their streams are
resolved only as for any queued song: the current one and the next 1-2.

### Refill
How autoplay goes on from **Radio**, and follows the song the user plays: with repeat off, a playing queued song with at
most 5 songs to come asks for one, once, and a song of the user's own with nothing of theirs after it (a **chosen**
song) asks at once, however many picks wait. Its seed is the last song the user queued (the last of their own songs in
play order). A running radio, one whose seed entry has played or plays, goes by its latest song that was not
skipped (finished, or 30 s listened; the playing one once it has had that long), else by its seed; a new list and
**Clear queue** end it. The songs are mixed and ruled as a radio's and appended as autoplay entries, in place of the
waiting picks that came from the library alone or followed another song; a pick that has played, or that the user
moved, stays. A kept answer is used first. Requests are paced: one refill at a time, and only while a song plays. A refill that keeps a Queue
going sends at most once per 10 minutes. A chosen song, and a running radio's new seed (one not asked about yet),
asks each service at most once per 60 s after a refill last asked it, and one that comes sooner asks when the minute
is over, if it is still wanted. Both times are kept across launches, and every refill's request starts both. It appends nothing unless a service offers a song neither queued nor played
lately; the **Recommender** goes on picking meanwhile, so playback never waits for a refill. A failure of any kind
gives no Notice and no retry. A refill whose Queue was replaced changes nothing; one answered while paused or with
repeat on appends nothing, and the song that plays on may ask again. No refill runs while a Start radio waits for its
songs, and the song a radio started from asks for none.

### Engine
What makes sound, behind the `Engine` trait: load, play or pause, seek, volume, position. The app's engine is
libmpv; tests use stand-ins. An engine reports back only through engine events: loaded, duration, progress,
ended and failed.

### Media
What an Engine is asked to play: a local file, a Stream URL with its headers, or a catalog sample. libmpv
cannot play samples: choosing one says "sample track, cannot be played" and changes nothing. Resolving
happens before the Engine sees Media.

### Playback status
`idle`, `loading`, `playing`, `paused`, `ended` or `error`. Real audio (a local file or a live YouTube Music
song) is played by itself: the Queue is emptied, Previous and Next are off, and nothing advances when it ends
(with repeat on, it plays again). A queued library song moves on to the next entry when it ends, and Next and
Previous work.

### Library, like and history
The library is the SQLite file `library.db` in the app's local data folder. It keeps each Track it has met once,
found again by any of its `SourceRef`s, with the **liked songs** and the **history**. A like is one row per Track;
unliking removes it and keeps the Track. An unlike can be undone from the notice that says so (**undo**, or
Ctrl+Z): the like goes back with its date, so to its place in the liked songs. Only the latest unlike can be undone,
only while Lumen runs, and not over a like given again since. A like is kept in the library alone, so neither sends a
request. The history has one row per **play**: written when audio starts (not when
a song is chosen or resolved), with its start time, the time it actually sounded and why it ended (`finished`,
`skipped`, `replaced`, `failed`, `exit`, or `interrupted` after a crash). A pause, a seek, a stream recovery or
a failed load adds no row and no listened time. The Library view's **Recently played** lists each song once, the
latest play first. A file made by a newer Lumen, or a damaged one, is reported and left as it is; likes and
history stay off until it is dealt with. It also holds the **kept streams** of the Resolver, the **match** cache, the
kept **Radio** answers and a few **settings** (shuffle, repeat and volume). Pressing a song of the library, or a row of a
local playlist, queues that whole list and plays from the row. A run with `--list` opens a **throwaway library**
in the system's temp folder, holding one sample playlist of 5,000 songs, and never reads or writes the user's
`library.db`. The sample songs count as never to be matched, so such a run searches for none of them. With
`--keep-list` it
opens the throwaway library the last run left instead (`scripts/milestone-check.ps1` restarts the app that way).

### Notice
The small error message over the app, for a refused command or a failed load or playback. It never holds a
Stream URL, headers or the Engine's own words.

### Log
`lumen.log` in `%LOCALAPPDATA%\dev.lumen.player\logs`, with up to three older files (`lumen.1.log` to `lumen.3.log`, 512 KiB
each; the oldest is removed when the newest is full). Release builds have no console, so what fails is written
here instead: warnings from Lumen's own code, and from a library only when it warns. A line never holds a
cookie, a token, a signature or a **Stream URL**: a web address is cut to its host, and header and `name=value`
secrets are hidden before the line is written. Settings > About has "Open logs folder", which asks Rust to show the folder.

### Source
The metadata role of a service, behind the `Source` trait: `search` and `related` (a song's **Radio**; `kept_related`
gives only a kept answer), returning Tracks. YouTube Music is the first one, SoundCloud the second; `related` for a ref of another service answers
"unsupported" without sending anything. Library import also belongs to the source module. A Source never produces
audio. Spotify has no `Source` implementation: it imports, and its live search is a module of its own with no
`related`. Its songs play in the **Spotify web player**.

### Resolver
The audio role: `SourceRef` -> `StreamInfo`. Only `YouTube` and `SoundCloud` refs can be resolved. The
`Resolver` trait (`resolve`, `forget`, `forget_all`) makes backends swappable, and each ref goes to the backend
of its service: `YtDlpResolver` (`yt-dlp` with Deno, [ADR 0001](adr/0001-ytdlp-primary-resolver.md)) for
`YouTube`, `SoundCloudResolver` for `SoundCloud`. A Spotify ref is never resolved: it is "unsupported" and
nothing runs.

A SoundCloud resolve runs no `yt-dlp`: it asks the web API for the track and then for one transcoding's address,
each through the SoundCloud gate. A whole progressive stream is preferred, else HLS; encrypted (DRM) streams and
previews are never used. Its `StreamInfo` is kept in memory only, for the sign-in that resolved it, and used again
while the URL has at least 1 minute left. A URL that names no expiry is trusted for 5 minutes.

A YouTube resolve is one `yt-dlp` run through the Account-safety gate. Its `StreamInfo` is cached in memory and kept in
the library for the login that resolved it, and used again, even after a restart, while the URL has at least
10 minutes left. A new login, a disconnect and a failed load drop it. A selection that has been replaced before
its turn runs nothing.

### Stream URL and StreamInfo
The Stream URL is a short-lived direct audio URL handed to libmpv. `StreamInfo` is the Stream URL plus what
is needed to play it:

| Part | Meaning |
|---|---|
| `url` | The Stream URL. Sensitive (can include the client IP): never logged or sent to the UI. Kept unencrypted in the library, without any cookie or login header |
| expiry | When the URL stops working (about 6 h in the Milestone 0 YouTube resolves) |
| `available_at` | Optional earliest time to use the URL, to the millisecond (the library keeps whole seconds, rounded up); wait for it, on the monotonic clock, before loading |
| headers | HTTP headers mpv must send, including the pinned `User-Agent` |

The current and next 1-2 queue entries are resolved ahead. HTTP 403, an expired URL or a stall means resolve again; mpv does not do it.

### SoundCloud import
"Import from SoundCloud" in the Library reads the likes and then the playlists the account itself made, once, when
asked. The liked songs go into **Imported from SoundCloud**, a list of its own in SoundCloud's order. Each playlist
becomes an imported playlist once all its songs are read; a song that is gone is left out unless the library
already knows it. A song SoundCloud will not stream is **unplayable**: its row is switched off and says why
(`Preview only`, `Not available here`, `Cannot be played` or `No longer on SoundCloud`), and the Queue passes over
it without a notice or a request. The mark goes once SoundCloud says the song can be played: it resolves to a
stream, or a search or a Match's search shows it as playable. A new import hears again about the likes and about
every playlist song not known to be playable, and asks for each by id once. An import is `idle`,
`importing`, `paused` (an earlier run left it unfinished), `stopped` (a 429, an expired sign-in or a failed
request; nothing is retried until asked) or `done`. It goes on where it stopped. **Cancel import** keeps the songs
already read and the sign-in.

### YouTube Music import
"Import from YouTube Music" in the Library, there while YouTube Music is connected, reads the liked songs, then the
list of playlists in the account's library and then each playlist, once, when asked. The liked songs go into
**Imported from YouTube Music**, a list of its own in YouTube Music's order. Each playlist (the built-in Liked Music,
Episodes for Later and New Episodes aside) becomes an imported playlist once all its songs are read. Its songs are YouTube Music
videos, so they play with no Match. A song that is gone or cannot be played is left out unless the library already
knows it; podcast episodes are left out. The states and **Cancel import** are those of the SoundCloud import. It
goes on where it stopped for the same account, and starts over for another one.

### Update
Once a service has been imported, **Update** (in its part of the Library) and **Update all** bring the library in step
without reading everything again; **Import again**, in the menu beside Update, is the full import. An update runs when
asked, or by itself in the background (see below), and only for the account the last import was made with. It reads the
liked songs from the newest until a page ends in songs that import already listed, and puts the new ones on top of that
service's list, in the service's order. It then reads the list of playlists, and reads only the playlists that are new:
listed by the service, not imported yet and not ignored. A playlist already imported is not read again by an update
(that is **Pull new songs**, below); its new name or cover, taken from the list with no further request, is written
unless the user chose the name. One that could not be read is left alone until its listing changes, or, where its listing
says nothing that changes, for 7 days; **Import again** tries it at once. A playlist gone from the service keeps its local
copy, and songs unliked since stay: an update does not see removals. A
reply of an unknown shape writes nothing, and the new liked songs are written in one step, so a cancelled or failed
update leaves none half done. It can be updated once an import has read all the liked songs and nothing of it is left
unfinished. One that stops in its playlists is gone on with like an import. A notice says what changed
("12 new liked songs, 2 playlists updated" or "Already up to date").

**Pull new songs** is on the page of an imported playlist. It reads that one playlist again at its service, through the
same paced client as an update, and adds only the songs the playlist does not hold, at its end. Nothing is ever taken
out: a song the user removed stays out, a name the user chose stays, and a hidden playlist stays hidden. Spotify forgets
its sign-in when no work is left, so there the login window opens first and the playlist is pulled once the user is in.

**Update in the background** (Settings, on by default) runs an update by itself in rounds, one service at a time with
a pause between, for each service that was imported and is signed in. A round is due three hours plus up to 30 minutes
after the last one, also across restarts, and only if Lumen was used since: a song played, the window came to the
front, something was done in it, or it was started. It runs 20 seconds after the start, or after the
first use once the wait is over. It never opens a login window, so Spotify, which forgets its sign-in, is mostly left
out, and it leaves out a service that is cooling down, paused, expired or already running.

Account: SoundCloud and YouTube Music name the account, and another one is refused. Spotify's replies do not, so where
the last import listed three or more liked songs, the ones read have to end, within the first five pages, in three of
them. Where the whole list holds fewer than three of them, since some were unliked, those left have to end it (where all were unliked, it is
refused), and the playlists decide: two of the import's have to be listed, unless it left fewer than two. Where the import listed fewer
than three liked songs, the playlists decide alone, and five pages with none of those songs on them are still refused.
An update only adds, so it goes on where there is too little to tell. **Import again** is the way for another account.

### Spotify import
"Import from Spotify" in the Library reads the liked songs and then the playlists the user owns or follows, once,
a page of 50 at a time from the web player's Pathfinder queries. The liked songs go into **Imported from Spotify**: a list of its own in Spotify's order, apart from the user's
likes. A song that only Spotify has is **not matched yet**: its row is switched off and cannot be pressed, unless
the **Spotify playback account** is connected; then it can be played and queued like any other. A new
import adds nothing twice and lists its own songs first; songs unliked since stay at the end. Each playlist becomes
an imported playlist once all its songs are read; one song is one Track however many lists hold it. Episodes and
local files are left out. Pressing a matched row of the liked songs queues the list's songs that have had their
turn at **Matching**, from that row; with the playback account connected it queues them all.

An import is `idle`, `importing`, `coolingDown` (it goes on by itself), `paused` (the Spotify gate), `stopped` (a
failed request or sign-in, or the third cool-down of one run; it waits for the user, or for the next launch or
background update to take it up, see `docs/PROJECT.md` 3c; or an unfinished import in the first minute after a start,
which then goes on by itself), `expired` or `done`. Its progress is kept in the library, so an unfinished one goes on
after a restart. **Cancel import** forgets the sign-in and keeps the songs already read. After the import, **Forget
Spotify sign-in** does the same while the sign-in is still kept for lookups; if it expired during them, logging in
again only saves the new one.

The Spotify Session is read-only and kept only while import work is pending: a page still to read, or a song
whose ISRC Matching has not looked up yet (never one a Search hit brought into a playlist). After the last of either, or a cancel, it is removed from Credential
Manager. A new import always asks for a new login. An expired one keeps no cookie. A `--list` run stores its
Session under a name of its own (`lumen-spotify-list`).

### Spotify playback account
A separate free Spotify account on which Spotify Tracks play in Spotify's own web player and live **Search**
asks Spotify ([ADR 0004](adr/0004-spotify-playback-web-player.md)). **Connect** in the **Spotify playback** row under **Accounts** on the settings page opens
a login window on that account's own WebView2 profile. Once the signed-in player shows an upgrade button, Lumen
stores its `sp_dc` in Credential Manager (`lumen-spotify-playback`) and destroys the window; a player without one
is taken to be Premium and refused. It is **connected** while both the credential and the profile folder exist.
**Disconnect** deletes both. A login that is closed, refused or times out (10 minutes) saves nothing and deletes
the profile. It shares nothing with the read-only Spotify Session of the import. A `--list` run has a credential
and a profile of its own. Songs play on it in the **Spotify web player**. The first search keeps a device id
beside the cookie (deleted with it) and sends the user agent and language of Lumen's own webview.

### Spotify web player
Spotify's own player in a hidden WebView2 window on the playback account's profile, in no Tauri capability. A queued
Track plays there when the account is connected, the **Spotify safety gate** allows a start, and either nothing
streams the Track (it has no **Match** or other stream) or the user asked to hear it from Spotify (**Source
choice**). Every other Track plays from its stream, YouTube Music before SoundCloud, also on Next, Previous, a
replay and a change with no gap. A song with no stream that may not start is passed over as paused; one without a
Match gets the single search the Queue section describes if matching has not reached it, and is passed over if it
still has none. After the web player fails 3 such songs in a row, playback stops on the third with "Spotify's
player failed 3 songs in a row" instead of trying the next one, also in a repeating Queue; a song that opens, or
any play, skip or other request of the user's, starts the count over. The player bar names the service whose audio is loaded, as Rust reports it. Lumen presses the
player's own buttons (play at most once, and only if the page has not started the song itself within 4 s) and reads
what it shows. Lumen locks the page's media element volume to its own cubic curve and holds the web player's volume
slider at 100% so Spotify matches YouTube Music and SoundCloud loudness. The window is muted unless the page clearly
plays the requested track id with no sign of an ad. Inside the page, Lumen's script also mutes every media element
until Rust says the requested song may be heard, and again at once when a song ends, an element starts or changes,
or the page shows an ad or anything else, without waiting for Rust's next read; a word that rests on a read made
before such a change is refused. A song that does not play within 15 s, stands still for 10 s while it should play,
plays on for 10 s though Lumen paused it, shows another song, or whose page errs falls back to its Match once, and a
notice says so. Spotify's own next song is never heard: the page is left or loads Lumen's next entry. The window
stays while the web player plays a song, or while the next in play order is one only it can play (the song itself
while one it plays or can only play repeats): at a change to another kind of song it goes to an empty page and
waits, and it is destroyed as soon as neither is true, also after a Queue edit, shuffle or repeat change. A matched
song that comes next keeps no window. It is never opened ahead of a song. A failure or a stop destroys it whatever
comes next. Both windows on the playback profile start with the browser's media key handling off, so media keys and
the Windows overlay (its seek bar too) are Lumen's alone.

### Source choice
Settings has a switch, "Play Spotify songs through Spotify's web player", on by default and kept in the library.
While it is off, playing acts as if no **Spotify playback account** were connected: no player window opens, Spotify
is not offered as a source, matched songs play their **Match**, and unmatched ones are greyed out and passed over
with a Notice that says Spotify playback is off. A Search hit that only Spotify has stays listed, greyed out, and the
Queue is left as it is. Turning it off while a song plays in the web player destroys the window, and the song goes on from
its Match or is passed over. Live **Search** on the account is not affected.

The user's pick of the service a song plays from. Pressing a source badge on a library row plays the list from that
row and that one song from that source; anywhere else on the row plays it as usual. In the player bar, a song that can
play from more than one source shows them as buttons, the one whose audio is loaded pressed; pressing another goes on
with the song there from about the same place, and a paused song stays paused. Spotify is offered while the **Spotify
playback account** is connected, another source unless its service will not stream the song. A song played by itself,
outside the Queue (Play Spotify in Review Matches), shows no buttons: it plays from that one source. The choice is for
that song only: its **Queue** entry keeps it, both a badge pressed to start the song and every switch in the player
bar, so Previous and a repeating Queue start it from there again; the latest choice counts, and none is saved across
launches. A Search result that plays by itself and then joins the Queue keeps the source it played from, picked or
not. A badge for a source the song has no stream from gives way to the usual one; a press in the player bar on a
source that cannot be had is refused, and a switch to Spotify is refused while Spotify playback is paused. A chosen
stream that does not resolve is treated as any other: it is retried, then the song is passed over or stops, and the
user can pick another source. A chosen Spotify start the web player refuses or fails falls back to the song's Match,
and each such entry stays on its Match until Spotify is picked again.

### Spotify ad
Something the web player shows by an ad element in the player bar, or by an ad word in a title while it names no
song. It is never heard: Lumen presses the player's own skip once and waits muted. If the requested song is back,
the ad was **skipped**, and a song it left paused is resumed. If the ad is still up after 3 s, or is gone and the
song that is to play is still not back by then, Lumen leaves the Spotify song for its Match (it **fell back**) and
the player bar says "Spotify ad skipped" for a few seconds. A locked skip button alone mutes
the window but is not counted as an ad. An ad that follows the end of a song only ends that song.

### Spotify safety gate
Stops the web player and Spotify search for the account's sake. Listening has no limit of Lumen's own on track starts or licence
requests. It stops at the first `429` (for `Retry-After`, at least an hour), refused licence or certificate request,
`401`, login or challenge page, log-in button or challenge frame; WebView2 reports each response's kind of endpoint
and status, never its address. A refusal, a rejected session or a challenge holds until the playback account signs
in again (**Disconnect**, then **Connect**); a cool-down cannot be shortened. Its history is one row in the library;
if it cannot be read or written, Spotify playback is off. It never waits: a refused song plays its Match. The same
row keeps the times of the track starts (a load left before it played counts as one) and licence requests of the
last 30 minutes, which the check scripts cap themselves by, and counts **Spotify ads**, as seen, skipped and fell
back, with nothing of the ad itself; neither stops anything. It is not the **Account-safety gate**, which paces the
requests Lumen sends itself.

### Match
A cached mapping from a Spotify Track to a playable `YouTube` (else `SoundCloud`) `SourceRef`, with its
scores (artist, title, duration and overall), kept in the library. ISRC search first, then title/artist/duration scoring. With no match anywhere (and no connected Spotify playback account), the Track is greyed
out, skipped, and a toast is shown; when the playback account is connected, unmatched Spotify tracks play in the web player. A matched Track carries the Match's ref after its own, read from the cache
each time and never stored with the Track, so it plays through the Queue as that item. A duration score of 0
means one of the two lengths was unknown. Keeping a **Search** row that joins a Spotify song with a stream of
another service makes that stream its Match, with the scores measured between the two hits, unless it has a Match
or a **Source choice** already; the **Review list** judges it like any other. Where either hit has no length the
row makes no Match: **Matching** finds one, and a song it gave up on stays so. Such a Track keeps the row's stream
refs, but one that would be played ahead of its Match or Source choice is left out of what it plays from.

### Matching
The background queue that finds Matches: one imported song at a time, the liked songs first and then those of
the imported playlists, each song once. It looks up the song's ISRC (and explicit mark) at Spotify's
`spclient`, once and for good, then searches YouTube Music songs, by ISRC first and otherwise by title and
artists. An ISRC search that gave no single hit is remembered and not made again. Each request passes its
service's Account-safety gate, and every search is followed by a pause of 2-3 s. A song with no Match is
remembered and not searched again. A song whose lookup or search gets no usable answer three times is passed
over until the next import (being offline, signed out or slowed down does not count).
Matching is `idle`, `matching`, `coolingDown` (it goes on by itself), `waiting` (YouTube Music signed out or paused,
which it takes up again by itself once that service can be asked; or a failed request, a Spotify pause, an expired
Spotify sign-in or the third cool-down of one run, which wait for the user) or `done`. It starts when an import
finishes, and a minute after Lumen starts (`docs/PROJECT.md` 3c). **Resume matching** ends a Spotify pause only if
there is one. Without a stored Spotify Session it matches by title, artists and length alone.

A song that has to play before the queue reaches it gets one search of its own, by title and artists, through the
same gate. A Match it finds is kept; a miss or a failure keeps nothing, so the queue still gives the song its turn.
An answered search that found nothing is remembered in memory for an hour and not sent again, unless the user presses
**Try again**.

When no song waits for YouTube Music, each song it had nothing for gets one SoundCloud search with the same
scoring, if an account is connected and its gate is ready; it takes that up again by itself once the account can be
asked. A SoundCloud search without a usable answer leaves matching `waiting` for the user and is dropped after
three tries, without stopping the YouTube Music matching. Being offline or timing out also waits, but is not
counted as a try.

### Review list
The imported songs to look at, shown under **Review matches** in the Library: first the **doubtful** Matches
(more than 3 s off in duration, or an overall score below 80), then the songs matching gave up on. A Match can be
played (by itself, which empties the Queue), accepted, or replaced by a song from a YouTube Music search. A
candidate from SoundCloud says so. An accepted or replaced Match is a
**correction**: it leaves the list, survives restarts and later imports, and matching never changes it.
Any listed song can be **kept on Spotify**: its Match is dropped, nothing else plays it, and that is a correction
too. While the Spotify playback account is connected, a listed song's Spotify version can also be played by itself
in the web player, with no Match standing in if it will not play.

### Session
The one logged-in state per service, captured from the in-app login window: cookies or tokens, the headers
that must stay consistent with that login (`User-Agent`, language) and an expired flag. Stored in Windows
Credential Manager. Rejected credentials (401, 403, logged-out or anonymous replies) mark it expired and
require a new login. A SoundCloud 401/403 first gets one token refresh and one `client_id` re-scrape, each with
one retry. A 403 on a Stream URL does not expire the Session.

The SoundCloud login window lets the page open one provider popup (Google, Apple or Facebook sign-in). The popup
shares the login window's InPrivate session, may load only HTTPS pages, opens no window of its own and is destroyed
with the login window, so nothing outlives the login; its address is never logged.

For SoundCloud, the Session is the web login's `oauth_token` and `oauth_refresh_token`, a name for the login that
stays while they change (kept radios belong to it), the User-Agent and language of the login page, the web
player's public `client_id` and who is signed in. A new login, or **Check again**, finds the `client_id` if none is
kept (the home page, then its script bundles from last to first, at most 20) and asks who is signed in; starting
Lumen asks nothing. A token with five minutes or less left is refreshed before the next request. The refresh token
works once, so the new pair is saved before it is used. A 401 or 403 refreshes the token (unless this request just
did) and asks again, then looks the `client_id` up once and asks once more, and a last refusal expires the Session.
A refresh refused with 400, 401 or 403 expires it at once; one that meets a 429, a bot check, a 5xx or the network
does not, and is tried again by a later request. A login without a refresh token skips all of this. A refused transcoding address, asked right after the track answered, gets no re-scrape: the other form is
asked, and if neither is given the song is unplayable. If that second look-up itself fails, the Session stays and
the reason is shown. A redirect is followed only for a public page and only to a SoundCloud host; the token never
follows one.

For YouTube Music, a Session with no unexpired cookie to sign a request with is also expired, and nothing is
sent. A late reply for a Session that has been replaced changes nothing. If the expired flag cannot be saved,
the Session is still not sent again and the gate pauses. A new login confirms the Session with one library
browse; there is no automatic retry.

### Verified
A Session that YouTube Music has answered as logged in since Lumen started (`logged_in=1`). Kept in memory
only and tied to that one Session, so after a restart the account reads Connected until a request succeeds.
The other outcomes of the check are unchecked, checking, offline and unexpected.

### Account-safety gate
The single per-service checkpoint every service request passes: serialization, minimum spacing, backoff with
jitter, `429` / `Retry-After` cool-down, pause on captcha or repeated errors, and no requests on an expired
Session. A `yt-dlp` run passes the gate as one unit; the requests inside it are not paced by Lumen. Rules:
PROJECT.md section 3c.

YouTube, Spotify and SoundCloud each have a gate, with the same rules and a state file of their own
(`youtube-gate.json`, `spotify-gate.json`, `soundcloud-gate.json`). A gate is ready, cooling down or paused:

- One run at a time, at least 1 s after the previous run ended, and 5 s between two `yt-dlp` runs. A
  `yt-dlp` run the user waits for may start 1 s after a background one; the next background run waits that much
  longer.
- A `429` cools down for 60 s, doubling to 1 h with each one, or for the `Retry-After` time if that is longer.
  Jitter only lengthens a wait. A bot check cools down the same way and also pauses.
- A success does not end the doubling. The step falls by one for each full hour after a cool-down has ended,
  worked out from the saved end of it, so also across a restart. It never counts for less than the number of
  cool-downs since the last success.
- Two limits cool down for at least 1 h: `yt-dlp`'s "rate-limited by YouTube" message, as an error or a warning,
  and a `429` for the Spotify library, as the playback account's gate does. A longer `Retry-After` still wins.
  The 1 h does not apply when a bot check came with the `yt-dlp` message: the gate pauses until Resume then,
  and cools down by the step.
- A job that goes on by itself after a cool-down stops at the third one of a run: a Spotify import, a Spotify
  update and matching. It keeps what it has and shows as stopped (matching: waiting, with **Resume matching**).
- The third failure in a row pauses. A connection that never opened (DNS, refused, unreachable) counts nothing.
- A pause ends only with Resume, which sends nothing and keeps a running cool-down. For Spotify, **Resume
  import** does it.
- Each gate's state is saved in its file in `%LOCALAPPDATA%\dev.lumen.player\` and survives a restart. A file
  that cannot be read or written pauses.
- A `Retry-After` can ask for a very long cool-down, and the UI has no way to shorten it. Deleting that
  gate's file while Lumen is closed is the only override.
- For Spotify, only a page of songs or one song's metadata counts as a success, so the token flow between two
  tries wipes no failure or backoff. A 401 or 403 on a request without the cookie or access token counts as a bot check.
- For SoundCloud, each request also waits up to 0.5 s at random, only a signed-in reply counts as a success (a token
  refresh does not), a 401 or 403 that names a captcha counts as a bot check, and so does any 401 or 403 on the home page.

## Boundaries

| Area | Owns | Does not |
|---|---|---|
| UI (Svelte) | Rendering, user input | Call external services, hold player state or secrets |
| `ipc` | Commands in, events out | Business logic |
| `sources` | Service APIs, import, metadata -> Track | Play audio |
| `matching` | Scoring candidates and the background queue that finds Matches | Send anything past a service's gate, get audio |
| `catalog` | Domain shapes, the static fixtures (tests and `--list` only), Home shelves, catalog search, Track slices | Call services, store data |
| `resolver` | `SourceRef` -> `StreamInfo` | Decide queue order |
| `queue` | Order, shuffle, repeat, pre-resolve timing | Talk to services directly |
| `recs` | Autoplay picks, the **Recommendation rows**, and a **Radio**'s mix and rules, from the library's likes and history | Play audio, send requests, make the player wait for the database |
| `audio` | Engine (libmpv), playback state, transport rules | Resolve URLs |
| `library` | SQLite: Tracks, likes, history, local/imported playlists, kept streams, Matches, Radio answers, Spotify gate, settings | Store secrets |
| `art` | Artwork: fetch from allowlisted hosts, resize, cap and keep on disk, answer `lumen://art` | Send a remote address to the webview, send cookies, use the account gate |

## Invariants

- Spotify is never resolved to a stream. Its audio plays only inside its own web player.
- Player state lives in Rust. The UI mirrors it through events and does not poll.
- Secrets stay in Rust and Windows Credential Manager. They are never sent to the UI, logged (the **Log** scrubs every line) or committed.
  The only plain-file copy is the temporary cookie jar for `yt-dlp` (ADR 0001).
- Only one resolve runs at a time.
- A Spotify import failure never affects playback of what is already cached.
