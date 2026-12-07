# Redesign (2026-12): a real music app, in Lumen's own colours

Owner decision, 2026-12-07: redesign **every** screen so Lumen looks and feels like a polished desktop music
app, taking the layout and feel of Spotify's desktop app and YouTube Music together. Lumen keeps its **own name,
logo, colours and fonts**: no Spotify green, no YouTube red, no copied logos, icons, wording or trademarks
(CLAUDE.md, "own name, colors and logo"). Build straight away, screen by screen, in small PRs. This page is the
single reference for those PRs; when a ticket and this page disagree, fix the page first.

Hard rules still apply: all state in Rust (the UI mirrors events, no polling), no external calls from the
frontend, thumbnails only through `lumen://art/...`, virtualized long lists, and the RAM budget (200 MB idle and
playing). Avoid large `backdrop-filter` blurs and full-window animated gradients: WebView2 GPU memory counts.

## 1. What to borrow from which app

| Area | Feel taken from | What that means for Lumen |
|---|---|---|
| App shell | Spotify | Three columns: left library panel, main view, right panel (Queue / Now playing). All three are rounded panels on a near-black window, 8 px gaps. |
| Top bar | Spotify + YouTube Music | Inside the main view, sticky: back / forward buttons, a central pill search field (Ctrl+F) that works from every page, and the page's chips under it when it has any. The bar fades in the page's header tint as you scroll. |
| Home | YouTube Music + Spotify | A chip row (All / YouTube Music / SoundCloud / Spotify, filtering shelves by source), then a quick-pick grid of up to 8 compact tiles (recently played playlists and songs), then horizontal shelves with titled rows and arrow buttons. |
| Cards | Spotify | Square cover, title, one muted subtitle line. On hover the card lifts its background and a round accent play button slides up in the cover's bottom-right corner. Artists use round covers. |
| Track lists | Spotify | Dense table: `#` (turns into a play icon on hover, an animated bars icon while playing), cover + title + artists, album, date added (library and playlists), duration. Sticky column header. Row actions (like, add to queue, radio, more) show on hover only. Right-click opens a context menu with the same actions. |
| Playlist / album / artist pages | Spotify | Big header tinted by the cover colour (Rust already provides it): cover, type label, huge title, meta line. Action row: big accent play button, shuffle, like, more. Artist pages: banner header, "Popular" list of 5 (show more to 10), then discography shelves. |
| Search | Spotify + YouTube Music | Empty query: browse tiles (by source and by recent searches). With a query: source chips and type chips, then Top result card beside the first 4 songs, then shelves. |
| Player bar | Spotify | Left: cover, title, artists, like, source badge. Centre: shuffle, previous, round play/pause, next, repeat; under it a thin progress bar with times that thickens and shows its thumb on hover. Right: radio, now-playing view, queue, volume. |
| Now playing | YouTube Music | A full-window view (toggle from the player bar or by clicking the cover): large cover on the left, tabs on the right: Up next (the Queue), Related (radio), no lyrics. Escape closes it. |
| Library panel (sidebar) | Spotify | Top card: Home, Search. Below: Library card with filter chips (Playlists, Artists, Liked songs, by source), a sort/search row and a compact list of items with 40 px covers and a muted "Playlist · Source" line. Collapsible to an icon-only rail. Settings moves to a gear in the top bar. |

## 2. Tokens

Keep the existing palette in `src/app.css` (`night`, `deck`, `stage`, `raise`, `lit`, `ink*`, `iris`, `lume`,
`ember`, source tints). Change how it is used:

- **Window** `night`; **panels** `deck`; **hover** `raise`; **pressed / selected** `lit`.
- **Accent** `lume` for the primary play button, the progress fill, the active nav item and the now-playing title.
  The iris → lume → ember gradient is only for the logo and the Home header glow, nowhere else.
- **Radius**: panels 8 px, cards and covers 6 px (artists round), rows 4 px, chips and pills full.
  Replaces the 18 / 12 / 6 px scale.
- **Spacing**: 4 px grid; panel padding 16-24 px; shelf gap 24 px; card gap 16-20 px.
- **Type** (Figtree for text, Bricolage Grotesque for display): page title 32-72 px bold (scales with header),
  section title 22 px bold, card title 15 px semibold, body 14 px, meta 13 px `ink-faint`, table header 12 px
  uppercase-free `ink-faint`.
- **Icons**: one icon set, 16 / 20 / 24 px, 1.5-2 px strokes; filled when active.
- **Motion**: 150-200 ms `--ease-glide` for hover and panel toggles; respect `prefers-reduced-motion`.
- **Focus**: visible `lume-hi` ring on every interactive element; every action reachable by keyboard.

## 3. Rollout

1. Foundation: tokens, app shell (three panels, top bar with back/forward and global search field), shared
   primitives (Button, IconButton, Chip, Card, Shelf, TrackTable row, ContextMenu, Tooltip). Everything later
   builds on these; nothing else starts before it is on `dev`.
2. Then, in parallel where files don't overlap: library panel (sidebar), player bar, Home, Search, track
   table + playlist/album pages, artist (hit) pages, Library page, right panel (Queue) + Now playing view,
   Settings + dialogs + toasts + banners, context menus on every track and card.
3. Each PR: screenshots before/after in the PR, frontend tests updated, no Rust behaviour changes unless a
   ticket says so (new data a screen needs goes through a Rust command or event first).
4. After the last PR: one 3-launch RAM run (`scripts/ram-run.ps1`), recorded in `docs/ram-baseline.md`.
