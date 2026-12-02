# Issue tracker: GitHub

Issues and specs for Lumen live in GitHub Issues. Use the `gh` CLI (or the T3 issue tools when available).

## Conventions

- **Create an issue:** `gh issue create --title "..." --body "..."` (follow `.github/ISSUE_TEMPLATE/ticket.md`: What to build, Acceptance, Blocked by).
- **Read an issue:** `gh issue view <number> --json number,title,body,labels,comments`.
- **List open issues:** `gh issue list --state open --json number,title,labels`.
- **Sub-issues / parents:** `gh issue create --parent <parent> ...` or `gh issue edit <parent> --add-sub-issue <child>` (or put `Part of #<parent>` at the top of the body).
- **Comment / label / close:** `gh issue comment <number> --body "..."`, `gh issue edit <number> --add-label "..."`, `gh issue close <number> --comment "..."`.
- **Closing via PRs:** ticket PRs target `dev` and include `Closes #<issue>` in the PR body. GitHub closes linked issues automatically when `dev` is promoted to `main`.

Infer the repo from `git remote -v`; `gh` does this automatically inside a clone. GitHub shares one number space across issues and PRs, so resolve an ambiguous `#N` with `gh pr view N` and fall back to `gh issue view N`.
