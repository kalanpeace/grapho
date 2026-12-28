# Grapho landing page

Open `index.html` in Brave. It needs no server, build step or network.

After an edit, `site/publish.sh` puts it online at grapho.pages.dev. It refuses until the source and the Mac download are both public (`--before-release` skips only that check, when Kalan asks for the page first), while the page still says “before the last changes”, and if it finds a private folder path or a key. It uploads only the page and its films, and needs Node and a Cloudflare sign-in. If that sign-in has more than one account, set `CLOUDFLARE_ACCOUNT_ID` first.

The films are simulations, and the page and the README say so. `film/desk.html` draws a made-up Mac desktop, with the toolbars and window cut from pictures of the real app. No Mac, agent, microphone or screen recording is used. Show only what Grapho can do.

To make them again you need Linux, Node with Playwright, ffmpeg, Python with Pillow, and the Inter font in `/usr/share/fonts/opentype/inter` (`fonts-inter` on Debian and Ubuntu). From `film/`, with `FOLDER` set to an empty folder:

1. `python3 desk.py "$FOLDER"` cuts the pictures.
2. `node desk.mjs "$FOLDER"` films each scene. Add `live@16` to get one still instead.
3. `python3 join.py "$FOLDER"` writes `media/`, `demos.js` and the README film.

The films play at normal speed. `WAIT` in `desk.html` holds every wait, in seconds. The timings are from 28 December 2026 on a Mac with Grapho 1.0.0, Claude Code on Sonnet 5.6 at low effort in an open chat, and the films’ own requests. Follow picks its own model settings. Each number is the middle of three runs unless it says otherwise.

| Wait | Seconds | Runs |
| --- | --- | --- |
| Claude reads the pasted drawing | 2.2 | 1.55, 2.18, 2.35 |
| Claude draws the fix | 5.7 | 5.09, 5.67, 6.20 |
| Claude finishes its answer | 7.5 | 7.14, 7.51, 9.61 |
| Follow suggests, after you place the words | 2.6 | 2.31, 2.62, 4.61 |
| “This page needs a button people can find.” is final | 1.2 | 1.18, 1.19, 1.27, with a generated voice |
| “Nobody finds this one. Make it bigger.” is final, as two phrases | 0.1, then 1.0 | 0.07, 0.07, 0.15, then 1.01, 1.01, 1.09, with a generated voice |
| Grapho opens | 0.21 | Middle of 11 launches of an earlier build, 23 December. The release build took 0.22 |

Talk live follows one run from start to finish, the second of three, because its waits belong together. Claude’s notes are the ones it wrote. The last four waits count from when “Nobody finds this one.” arrives.

| Wait | Seconds | The three runs |
| --- | --- | --- |
| Claude draws on the paper | 3.0 | 2.70, 3.02, 2.32 |
| First note on the screen | 4.5 | 5.13, 4.47, 2.40 |
| Claude reads “Make it bigger.” | 5.5 | 5.5, 5.5, 4.1 |
| It changes the page | 7.2 | 7.28, 7.16, 7.71 |
| The note about the change replaces the first | 8.4 | 8.67, 8.41, 10.31 |

**Not measured:** Follow connecting, 0.3. The command itself was ready in 0.01, but the app’s own steps weren’t timed.

**Switched on first:** Grapho is connected to Claude Code for the first and third films. The third also has Share captions and Identify circled controls on, which are off by default.

**Staged:** the agent’s exact marks in the first two films, the position of its marks in all three, and the made-up apps. For the paste, Claude found the same cause and fix, but drew it with other marks, in blue once and green twice. In the test runs the captions were sent as text and the page was a different one with the same button.

Drawing takes about a second a box and typing seven letters a second. The agent’s marks land together, as they do in the app.

The guide pictures come from the real app on a Mac with Brave and Node. Set `FILM_WORK` to an empty folder. `film/build.sh "$FILM_WORK"` makes a separate filming copy and never changes an installed Grapho. `python3 film/design.py --guide` pictures the window and its panels, and `node film/pictures.mjs` lays them out. The README’s diagram, `docs/images/how-light.svg` and `how-dark.svg`, is edited by hand.

## Where the numbers come from

**Agent speed**, on the page and in [the guide](../docs/guide.md#how-fast-is-it). A development build, MacBook Air with M4 and 16 GB, macOS 26.4, measured on 24 December 2026. Times run from sending the request to the first ink on the board. The Claude Code chats were already open, with Grapho as their only tool, on practice boards. Each model had 15 runs on messy boards, 9 on tidy ones and 6 follow-ups. Follow and Codex weren't part of this test.

| Median | Messy boards | Tidy boards | Follow-ups |
| --- | --- | --- | --- |
| claude-opus-5-5, the default on that Mac | 7.9 s | 4.8 s | 4.6 s |
| claude-sonnet-5-6 at low effort | 3.5 s | 3.4 s | 2.9 s |

**The app itself.** These numbers are on the page. If the app changes, measure them again before publishing.

A release build of 1.0.0 from commit 7ba0563, Apple M4 with 16 GB, measured on 28 December 2026 with an isolated board.

- Pen moves: `macos/VoiceSketch/checks.sh bench`. Three runs of 15,000 moves, slowest 0.0032, 0.0012 and 0.0019 ms. App handling only, without the display.
- Agent strokes: three runs of 500 lines piped to `grapho pen`, 0.137, 0.153 and 0.163 ms each, including starting the command.
- Launch: 11 launches until the board answers an agent, 187 to 256 ms, median 224. A second round had a median of 201.
- Memory: `footprint` on the open app plus its worker, with an empty board. Six launches gave 28 or 35 MB.
- Download: the ZIP was 4,779,408 bytes. Check the published one.
- Network: no networking API in the Swift or Rust source, checked again on 28 December. No internet socket was open while it ran on 23 December. macOS can still fetch Apple's own speech model, and a connected agent talks to its provider.

## What “fully local, fully open source” rests on

Checked on 23 December 2026, and the network code and licenses again on 28 December. Check again before each release.

- No networking API, web view, analytics or crash reporter in the Swift or Rust source, and no network crate in `Cargo.lock`. The one web address in the agent code is a dead local placeholder that switches off other tools.
- The Mac app links only Apple system frameworks. All 51 Rust packages in the Mac build have permissive licenses: MIT, Apache 2.0, Zlib, 0BSD, Unlicense or Unicode 3.0.
- Dictation uses `SpeechTranscriber`, which runs on the Mac. macOS can download Apple's speech model the first time. That model is part of macOS and isn't open source.
- Grapho starts `claude` or `codex` only when someone turns on Follow or runs `grapho pair`, `watch` or `draw`. Those tools, and any agent connected over MCP, send what they read to their provider.

The Claude and Codex icons identify the two agents we tested. They belong to Anthropic and OpenAI.
