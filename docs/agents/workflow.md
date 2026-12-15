# Agent workflow

How agents set up, run and tear down ticket work in Lumen. CLAUDE.md links here; the agent files in `.claude/agents/` follow it.

## Approvals

- Feature-branch commits, pushes and ticket PRs into `dev` need no approval. Report the diff in the PR and to the coordinator.
- Ticket PRs into `dev` and `dev` -> `main` promotion PRs merge without asking the owner, once CI is green on the head SHA and a review verdict names that SHA with no open findings.
- Every release (tag, GitHub release, published build) needs the owner's explicit OK.
- Nothing is ever pushed to `main` directly.

## Reviews

One review per PR, sized by risk:

- Docs, measurement and config-only PRs: the coordinator reviews the diff itself.
- PRs that change Rust or Svelte code: one independent review (using the `.claude/agents/pr-reviewer.md` checklist - run on the configured reviewer from `claude/model-chooser.md`, such as OpenCode `github-copilot/auto`, `opencode/hy4-flash-free`, Codex, or a fresh Claude session) that checks out the PR head, runs checks when CI has not covered them, and names the head SHA. Add the `account-safety-auditor` checklist when sources, login or the resolver change.
- A fix after review gets a re-check of the changed lines only, not a full new review.

## Worktree setup

Worktrees created by tools often start from `main`. Before any change:

```bash
git fetch origin && git checkout -B <type>/<issue#>-short-name origin/dev
```

Read-only reviews check out the PR head, not the base, so tests run against the code under review:

```bash
git fetch origin pull/<N>/head && git checkout --detach FETCH_HEAD
git rev-parse --short HEAD   # must equal the head SHA named in the review
```

## Long commands: time limits and trimmed output

Nothing may run without a limit or flood the context. Always enable `set -o pipefail` when piping to `tail` so a failed or timed-out check still returns a non-zero exit status (Git Bash on Windows has GNU `timeout`):

```bash
set -o pipefail
timeout 20m cargo fmt --check 2>&1 | tail -n 20
timeout 20m cargo clippy --all-targets -- -D warnings 2>&1 | tail -n 40
timeout 20m cargo test -q 2>&1 | tail -n 40
timeout 10m pnpm run lint 2>&1 | tail -n 30
timeout 10m pnpm run check 2>&1 | tail -n 30
timeout 10m pnpm run test 2>&1 | tail -n 40
timeout 15m pnpm run build 2>&1 | tail -n 20
```

- A first build in a fresh worktree compiles the whole Tauri dependency tree and takes several minutes. That is not a hang. Run at most one cold Rust build at a time across worktrees.
- Before building, make sure no `lumen.exe` from this worktree is still running (Windows locks the exe and linking fails or stalls): `tasklist | grep -i lumen`, then `taskkill //im lumen.exe //f` if needed. Close the app again after every real-app check.
- `Blocking waiting for file lock` means another cargo process uses the same directory. Wait for it or ask the coordinator; do not delete lock files.
- A command counts as hung only if it printed nothing for 10+ minutes of real time. Check with `date` before deciding, then stop it and report the command, how long it ran and its last output lines.
- While iterating, run the targeted test (`cargo test -q <name>`, `pnpm exec vitest run <file>`). Run the full set once before reporting done.

## UI preview without Windows

`pnpm preview:ui` serves the whole UI at `http://localhost:1421` in a normal browser, on made-up songs, with no Rust behind it (`src/preview/`: the test fake from `src/lib/testing/bridge.ts` plus a small simulated player, which is simplified: for example shuffle only flips the switch and does not reorder songs). Use it to look at and click through UI changes on a machine without WebView2, for example Linux. Add `--host` to open it from another machine on the network. Open `http://localhost:1421/?mini` to see the mini player (there is no tray to turn it on). It shows no cover pictures and sends nothing to any service. `pnpm build` runs `scripts/check-build.mjs`, which fails if preview code got into the build. It does not replace the real-app check on Windows.

## Saving context

Every turn re-reads the whole conversation, so wasted reads are paid again and again.

- Search first (`rg`, Grep, Glob), then read only the relevant ranges. Read `docs/PROJECT.md` by section, not whole.
- Review from `git diff --stat` and `gh pr diff <N>` before opening whole files.
- Never print lockfiles, `dist/`, generated schemas, full CI logs or `target/` output.
- Screenshots: crop or downscale (about 1000 px wide) before reading, and read at most two per session. Prefer DOM or row-count assertions.
- Briefs to other agents point to files and sections instead of pasting them, and ask for a short report.
- If a session's context grows large before the work is done, stop at a clean point: commit WIP on the ticket branch, write next steps in the PR description or a note for the coordinator, and continue in a fresh session.

## Teardown after a merge

The squash-merged ticket branch is deleted on GitHub automatically. Remove the local worktree and branch:

```bash
cmd //c "rmdir /s /q <worktree>\\node_modules"
cmd //c "rmdir /s /q <worktree>\\src-tauri\\target"
cmd //c "rmdir /s /q <worktree>\\dist"
git worktree remove --force <worktree>
git branch -D <type>/<issue#>-short-name
git worktree prune
git fetch origin dev:dev
```

After a `dev` -> `main` promotion, verify `dev` still exists on GitHub (`dev` is branch-protected against deletion and force-push since 2026-11-28, so this is a quick sanity check):

```bash
git ls-remote --heads origin dev
```

`rmdir` first, because `git worktree remove` is slow on (or fails on) deep `node_modules` and `target` trees on Windows, and some hooks hold plain `rm -rf`.
