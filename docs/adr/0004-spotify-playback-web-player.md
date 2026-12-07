# 0004: Spotify tracks may play through Spotify's own web player

## Status

Accepted, 2026-11-29. Supersedes the "Metadata only" line for Spotify in
[ADR 0002](0002-in-app-login-no-api-keys.md) and the Non-goal "No playing Spotify audio directly" in
[PROJECT.md 1](../PROJECT.md#non-goals-for-now).

## Context

Lumen plays imported Spotify songs by matching them on YouTube Music (then SoundCloud). Some songs have no
good match. Spike #79 ([findings](../../spikes/7-spotify-playback/FINDINGS.md)) played Spotify tracks in
Spotify's own web player, hidden in a WebView2 window with Widevine, on a separate free account:

- One track played to its natural end at about 130 kbps; playback started in 408 ms.
- The web player alone used 372 MB while playing (393 MB peak). Together with Lumen playing (124 MB) that is
  about 500 MB, against the 200 MB cap. The two were not measured together.
- 3 licence requests, all accepted; no 429, captcha or ad in 261 s of music.
- Not tested yet: pause, seek, "next" on the real player, ads, longer use.

Spotify's terms of use do not allow playback outside Spotify's own apps, and the account can be warned or
closed. The owner was told and decided **go** on 2026-11-29.

## Decision

- Spotify tracks may play inside Spotify's web player in a hidden WebView2 window. Lumen adds no audio
  element of its own and never downloads or records the audio.
- **Which source plays** (since 2026-12-01): a song with a Match plays from it, YouTube Music before
  SoundCloud. The web player takes a song with nothing else to play from, and a song the user asks to hear from
  Spotify, by its badge on a row or in the player bar.
- **Switch** (since 2026-12-07, issue #323): web-player playback is on by default and Settings can turn it off.
  Off, the playback window never opens and songs play from their Match only; turning it off closes the window at
  once. Live search on the playback account stays, because it opens no player window.
- **Lumen never plays ads** (owner's hard rule for the whole app, same day). In the Spotify window an ad is
  muted at once and skipped. This raises the ban risk, which is why playback uses a separate account the owner
  can lose; if that account is banned, Spotify tracks fall back to matching.
- Playback uses a **separate Spotify account** with its own session. The library session (import) and the
  playback session are never mixed. This is the second accepted exception to "one session per service".
- **RAM:** while that window is open, the hard cap is **550 MB** in total. The window opens only when the web
  player is about to play a track and is destroyed as soon as it plays none and none of its own comes next; then
  the normal 200 MB cap applies again.
- The playback window keeps its WebView2 profile, including the playback account's cookies, on disk, because
  the web player needs them. Its `sp_dc` stays in Credential Manager. No other secret goes to disk.
- Listening has no cap of Lumen's own on track starts or licence requests. The Spotify safety gate still stops
  playback at the first 429 (for at least an hour), refused licence or certificate request, rejected session or
  challenge. The first limits (a 90 s gap between starts, 7 starts per rolling 30 minutes, a stop at 10 licence
  requests) were removed on 2026-12-01. Unattended check scripts still cap themselves.
- **Search** (since 2026-12-01, issue #207): the playback account is also searched live. Lumen's own Rust
  code becomes a second client on that session: it takes the web player's token flow with the playback `sp_dc`
  and asks the web player's persisted `searchTracks` query (not REST `/v1/search`), with the user agent and
  language of Lumen's own webview and a device id kept beside the cookie. The import account is never used.
  One search query per submit or chip, no retry, answers kept for an hour, at least 1 s between searches and a
  growing wait after failed ones. Search and playback share the safety gate: a stopped gate sends no search, and
  a `429`, `401`, `403` or challenge met by a search stops playback too. Repeated unexpected answers (3, with no
  search that worked between them) pause search alone until Lumen is restarted.
- Matching on YouTube Music, then SoundCloud, is also the fallback when playback is off, paused by the gate,
  or fails.
- The work is its own milestone (9), after SoundCloud (7) and before Recommendations (6), so every source
  plays before recommendations pick songs (the owner moved it there the same day; first written as after 6).

## Consequences

- Peak memory while a Spotify track plays is up to ~2.5x the normal cap (Milestone 9 measured 281.1 MB median while playing and 548.0 MB median cold-start peak, with launch 1 hitting 619.1 MB under investigation in #197). Everything else keeps the 200 MB cap.
- Search adds requests from a second client, with a TLS and header profile that is not the browser's, to the
  session the web player uses. That raises the risk to that account.
- The account risk grows: skipping ads on a free account is the main behavior Spotify's User Guidelines forbid. Desk research (2026-11-27) found that the most common enforcement against unofficial web/desktop clients is breakage (token/TOTP/GraphQL changes), while suspension or ban risk on a personal free account is plausible (~10-25%/yr, low confidence). Keeping playback on a separate account, backing up playlists, and keeping matched songs on their Match mitigate that risk.
- Playback depends on the web player's page structure (selectors), which can change without notice. Isolate it
  in one module and fail over to matching.
