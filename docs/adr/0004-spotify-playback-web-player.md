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
- **Lumen never plays ads** (owner's hard rule for the whole app, same day). In the Spotify window an ad is
  muted at once and skipped. This raises the ban risk, which is why playback uses a separate account the owner
  can lose; if that account is banned, Spotify tracks fall back to matching.
- Playback uses a **separate Spotify account** with its own session. The library session (import) and the
  playback session are never mixed. This is the second accepted exception to "one session per service".
- **RAM:** while that window is open, the hard cap is **550 MB** in total. The window opens only when a Spotify
  track is about to play and is destroyed as soon as no Spotify track is playing or next; then the normal
  200 MB cap applies again.
- The playback window keeps its WebView2 profile, including the playback account's cookies, on disk, because
  the web player needs them. Its `sp_dc` stays in Credential Manager. No other secret goes to disk.
- Licence requests are paced by the Spotify safety gate (at most 7 track starts per rolling 30 minutes, stop at
  the first 429 or refused licence; the initial 90 s minimum gap between starts was removed on 2026-12-01 by the
  owner). The long daily-use test on issue #79 sets the final limits.
- Matching on YouTube Music, then SoundCloud, stays as the fallback when playback is off, paused by the gate,
  or fails.
- The work is its own milestone (9), after SoundCloud (7) and before Recommendations (6), so every source
  plays before recommendations pick songs (the owner moved it there the same day; first written as after 6).

## Consequences

- Peak memory while a Spotify track plays is about 2.5 times the normal cap. Everything else keeps the 200 MB
  cap, and Milestone 9 measures the real figure with Lumen and the web player together.
- The account risk grows: one more unofficial use, on an account the owner can afford to lose.
- Playback depends on the web player's page structure (selectors), which can change without notice. Isolate it
  in one module and fail over to matching.
