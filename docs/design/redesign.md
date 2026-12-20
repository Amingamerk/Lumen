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
| App shell | Spotify + YouTube Music | Three columns over a full-width player bar: left library panel, main view, right panel (Queue / Now playing). **One continuous near-black surface**: no gaps, rounded corners, borders or shadows around the regions. The sidebar, right panel and player bar are one tone, the main view one step up. The side panels resize from an edge that is invisible until hovered. |
| Top bar | Spotify + YouTube Music | Inside the main view, sticky and transparent over the page: round back / forward buttons, then a wide search field (a rounded rectangle, Ctrl+F) that works from every page, a gear for Settings at the right, and the page's chips under it when it has any. The page's header colour flows behind it, and the bar fills with that tint as you scroll. It is the only way into Search: typing or Enter opens the page. |
| Home | YouTube Music + Spotify | A chip row (All / YouTube Music / SoundCloud / Spotify, filtering shelves by source), then a quick-pick grid of up to 8 compact tiles (recently played playlists and songs), then horizontal shelves with titled rows and arrow buttons. |
| Cards | Spotify | Square cover, title, one muted subtitle line. On hover the card lifts its background and a round accent play button slides up in the cover's bottom-right corner. Artists use round covers. |
| Track lists | Spotify | Dense table: `#` (turns into a play icon on hover, an animated bars icon while playing), cover + title + artists, album, date added (library and playlists), duration. Sticky column header. Row actions (like, add to queue, radio, more) show on hover only. Right-click opens a context menu with the same actions. |
| Playlist / album / artist pages | Spotify | Big header with no box around it: the cover colour (Rust already provides it) washes down from the top edge and fades into the page. Cover, type label, huge title, meta line. Action row: big accent play button, shuffle, like, more. Artist pages: banner header, "Popular" list of 5 (show more to 10), then discography shelves. |
| Search | Spotify + YouTube Music | Empty query: browse tiles (by source and by recent searches). With a query: source chips and type chips, then Top result card beside the first 4 songs, then shelves. |
| Player bar | Spotify | Left: cover, title, artists, like, source badge. Centre: shuffle, previous, round play/pause, next, repeat; under it a thin progress bar with times that thickens and shows its thumb on hover. Right: radio, now-playing view, queue, volume. |
| Now playing | YouTube Music | A full-window view (toggle from the player bar or by clicking the cover): large cover on the left, tabs on the right: Up next (the Queue), Related (radio), no lyrics. Escape closes it. |
| Library panel (sidebar) | YouTube Music + Spotify | Logo, then Home, Discover and Library (no Search entry: the top bar holds the search field) with a filled highlight on the open page, a hairline, a "New playlist" pill, then a plain list of items: title and a muted "Source · count" line, no boxes around groups. #371 adds the filter chips (Playlists, Artists, Liked songs, by source), a sort/search row, 40 px covers and a collapsed icon rail. |

### References

The owner's two reference looks, for structure and feel only (no images are committed, and nothing of their
branding, logos or colours is used):

- **YouTube Music Home**: a near-black surface throughout, the sidebar set off by almost nothing. Logo, a short
  nav list with a filled highlight on the open page, a "New playlist" pill, then plain two-line playlist rows. A
  wide rounded-rectangle search field over the main view. Filled rounded-rectangle filter chips. Shelf heads with
  an optional round picture and small line above a large bold title, and a "More" pill with round arrows at the
  right. Song shelves as compact rows (48 px cover, title, muted meta), three columns of four, paged sideways.
- **Spotify desktop, older playlist page**: the header colour runs from the top edge down into the page and fades,
  with no card around the header; round back / forward buttons over it; the player bar flush at the bottom.

## 2. Tokens

Keep the existing palette in `src/app.css` (`night`, `deck`, `stage`, `raise`, `lit`, `ink*`, `iris`, `lume`,
`ember`, source tints). Change how it is used:

- **Sidebar, right panel and player bar** `night`; **main view** `deck`; **hover** `raise`; **pressed / selected**
  `lit`. Tone separates the regions; a 1 px `edge` hairline only where tone cannot (the right panel lying over the
  main view in a narrow window).
- **Accent** `lume` for the primary play button, the progress fill, the active nav item and the now-playing title.
  The iris → lume → ember gradient is only for the logo and the Home header glow, nowhere else.
- **Radius** only on content, never on the regions: cards, covers, the search field and filter chips 6 px
  (artists round), rows 4 px, buttons and pills full. Replaces the 18 / 12 / 6 px scale.
- **Spacing**: 4 px grid; no gaps between regions; content padding 16-24 px; shelf gap 24 px; card gap 16-20 px.
- **Type** (Figtree for text, Bricolage Grotesque for display): page title 32-72 px bold (scales with header),
  section title 28 px bold, card title 15 px semibold, body 14 px, meta 13 px `ink-faint`, table header 12 px
  uppercase-free `ink-faint`.
- **Icons**: one icon set, 16 / 20 / 24 px, 1.5-2 px strokes; filled when active.
- **Motion**: 150-200 ms `--ease-glide` for hover and panel toggles; respect `prefers-reduced-motion`.
- **Focus**: visible `lume-hi` ring on every interactive element; every action reachable by keyboard.

## 3. Rollout

1. Foundation: tokens, app shell (three columns, top bar with back/forward and global search field), shared
   primitives (Button, IconButton, Chip, Card, Shelf, SongShelf, TrackTable row, ContextMenu, Tooltip). Everything later
   builds on these; nothing else starts before it is on `dev`.
2. Then, in parallel where files don't overlap: library panel (sidebar), player bar, Home, Search, track
   table + playlist/album pages, artist (hit) pages, Library page, right panel (Queue) + Now playing view,
   Settings + dialogs + toasts + banners, context menus on every track and card.
3. Each PR: screenshots before/after in the PR, frontend tests updated, no Rust behaviour changes unless a
   ticket says so (new data a screen needs goes through a Rust command or event first).
4. After the last PR: one 3-launch RAM run (`scripts/ram-run.ps1`), recorded in `docs/ram-baseline.md`.
