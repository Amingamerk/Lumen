# Domain Docs

Lumen uses a single-context domain layout:

- **Glossary and model boundaries:** [`docs/CONTEXT.md`](../CONTEXT.md)
- **Architecture Decision Records (ADRs):** [`docs/adr/`](../adr/README.md)

## Rules

1. **Read before exploring:** check `docs/CONTEXT.md` and any ADR in `docs/adr/` that touches the area you are editing.
2. **Use the glossary's vocabulary:** in issue titles, code, tests, and PR descriptions, use the exact domain terms from `docs/CONTEXT.md` (for example `Track`, `SourceRef`, `Match`, `Account-safety gate`, `Session`) rather than inventing synonyms.
3. **Keep docs in sync:** when a ticket changes domain behavior or boundaries, update `docs/CONTEXT.md` in the same PR.
4. **Flag ADR conflicts:** never silently override an accepted ADR. Surface any conflict explicitly:

> _Contradicts ADR-0004 (Spotify web-player playback), worth reopening because..._
