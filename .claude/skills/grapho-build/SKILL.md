---
name: grapho-build
description: Build a Grapho change with one agent and put it through five checks before Kalan merges it. Use for any change to Grapho's app, agent tools, docs or release files.
---

# Build with five checks

One agent builds. Others check, and none of them checks its own work. Kalan merges.

| Check | Who runs it | What it catches |
| --- | --- | --- |
| 1. Nothing lost | Script | A feature that disappears |
| 2. It works | Script | Broken builds and failing tests, on a clean copy of the commit |
| 3. Second reader | `grapho-reviewer` | Bugs and silent failures the tests miss |
| 4. Docs are true | Script and `grapho-docs` | Dead links and promises the app doesn't keep |
| 5. Stays private | Script and `grapho-privacy` | New data leaving the Mac or shared without a yes |

## Steps

1. Write down in one sentence what the change is for and how you will know it works. Take one change at a time.
2. Make a branch from `main` named `claude/…` or `codex/…`. Build the change with a test that fails without it. Add a line to `tools/features.tsv` for a new feature.
3. Commit, then run `tools/check.sh`. Fix what it blocks.
4. Start the three agents at the same time, each fresh. Give them only the base commit, the head commit and the sentence from step 1. Don't tell them what you think of the code.
5. Save each answer, unchanged, in `outputs/checks/COMMIT/` as `review.txt`, `docs-review.txt` or `private-review.txt`.
6. Fix every `BLOCK` and commit. A new commit starts all five checks again, because a fix can break something else.
7. Run `tools/check.sh status`. The work is done only when every line says `PASS`.
8. Tell Kalan what changed, what each check found and what nobody tested.

## Rules

- The builder can't overrule a `BLOCK`. If you think one is wrong, show Kalan both sides.
- Stop after three rounds and ask Kalan. More rounds mean the plan is wrong.
- Never weaken a test, a check or `tools/features.tsv` to get a `PASS`.
- Merging, installing, releasing, publishing the page and making anything public need Kalan's yes.
- The checks send nothing to a drawing agent. If a change affects live Codex or Claude replies, say that this wasn't tested.
