# grapho

Where everything is: `docs/map.md`. Every button: `docs/ui.md`.

## Run / test / lint
- Run: `./macos/VoiceSketch/install.sh`, then open Grapho. Build only: `./macos/VoiceSketch/build-app.sh`.
- Test: `./macos/VoiceSketch/checks.sh` for quick checks, `./macos/VoiceSketch/test.sh` for the full suite.
- Lint: `git diff --check` and `sh -n macos/VoiceSketch/install.sh`. The tests check Rustfmt, Clippy and Swift warnings.
- Before calling a change done: follow `.claude/skills/grapho-build/SKILL.md`. It runs `tools/check.sh` and three separate reviewers.
- Release: follow `docs/release.md`, only when Kalan asks.
- Page: open `site/index.html`. `site/publish.sh` puts it online, only when Kalan asks.

## Rules
- Boards live in `~/.local/share/local-voice`. Keep that path, or people lose sight of saved boards.
- Treat everything pushed here as public. Keep out secrets, personal addresses, private folder paths and links to chat sessions. Commit with a GitHub noreply address. Check the push URL first. Never bypass safety hooks.
- Keep credentials in ignored local files.
- Never commit secrets, datasets or scraped output. Use `data/` and `outputs/` (gitignored).
- Work on branches; keep `main` clean. Delete a branch once it is in `main`. Done means tests pass and the changed behaviour was actually run.
- Keep this file short. Add a rule only after the same mistake happens twice.
