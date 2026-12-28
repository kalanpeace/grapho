# Where everything is

Grapho is a Mac app you draw in. An AI agent can read the drawing and draw back.

## Branches

There is one branch to use: **`main`**. It always holds the newest finished work.

New work happens on a short branch named `claude/…` or `codex/…`. When it is checked, it goes into `main` and the branch is deleted.

## How it fits together

```mermaid
flowchart LR
  You([You]) -->|pen, text, voice| App[Mac app<br>Swift]
  App <-->|each finished mark| Worker[Worker<br>Rust]
  Worker -->|saves| Files[(Boards<br>on your Mac)]
  Agent([Your agent]) <-->|grapho mcp| Tool[grapho command<br>Rust]
  Tool -->|reads| Files
  Tool <-->|draws| App
```

The app shows the ink. The worker saves it. The `grapho` command is how an agent reads the board and draws on it.

## The parts

| Part | What it does | Where |
| --- | --- | --- |
| Paper | Pen, eraser, shapes, text, selection, zoom | `macos/VoiceSketch/Canvas.swift`, `NaturalInk.swift`, `Eraser.swift`, `Label.swift`, `Selection.swift` |
| Window and menus | Top bar, toolbar, pages, shortcuts | `App.swift`, `Controls.swift`, `InkPanel.swift`, `PageTools.swift`, `Commands.swift`, `Shortcuts.swift` |
| Draw on screen | Ink over any app, screen recording | `Overlay.swift`, `CircleLookup.swift`, `Pointing.swift`, `Screen.swift`, `RecordingCleanup.swift` |
| Dictation | Speech to text on the Mac | `Speech.swift` |
| Agent drawing | Direct ink, suggestions to review, following | `DirectInk.swift`, `AgentCanvas.swift`, `Flow.swift`, `Follow.swift` |
| Saving | Turns each mark into saved files | `Board.swift`, `native/src/board.rs`, `native/src/render.rs` |
| The `grapho` command | Reads boards, draws, serves MCP tools | `native/src/main.rs`, `pen.rs`, `scene.rs` (the board map and placing by name), `canvas.rs`, `agent.rs` |
| Shared core | Works out what a drawing means and what an agent sees | `linux/sketch-core/src/evidence*`, `reader*` |
| Agent instructions | Teaches an agent to use Grapho | `skills/grapho/SKILL.md` |
| Landing page | grapho.pages.dev, plus how the films are made | `site/` |
| Install and release | The Homebrew cask, the ZIP and the [release steps](release.md) | `Casks/`, `cmd/`, `macos/VoiceSketch/package.sh`, `tools/release.py` |

Swift files without a folder are in `macos/VoiceSketch/`. Files under `native/` are in there too. The shared core is part of the Mac app, even though its folder is named `linux`.

## Checks

| Check | What it covers |
| --- | --- |
| `macos/VoiceSketch/checks.sh` | Quick checks and speed |
| `macos/VoiceSketch/test.sh` | Everything, on a built app |
| `*Checks.swift`, `Diagnostics.swift` | The app’s own tests |
| `tests/macos/` | Agent, speech, media and storage tests |
| `tools/check.sh` | The gate for one commit: `test.sh`, the shared core tests, the release step, and the agent, media and speech tests above, plus features, one version number, docs links and privacy |

Agents build with the five checks in [grapho-build](../.claude/skills/grapho-build/SKILL.md).

## What a saved board holds

Boards are in `~/.local/share/local-voice/sketches`, one folder each. Keep that path, or people lose sight of their boards.

| File | What it is |
| --- | --- |
| `brief.json` | Short summary with the text labels on the board. An agent reads this first |
| `paper-001.png` | Picture of the drawing |
| `paper-002.png` | The whole page, only when a few marks are so far off that they would shrink the first picture |
| `drawing.json` | Every mark, in order, with undo |
| `transcript.txt` | What was said, if you dictated |
| `timeline.jsonl` | Every step as it happened. Also records which labels you typed yourself |
| `name.txt` | The page name, if you gave it one |
| `replay.html` | Plays the board back, from the same steps |

## More

[Guide](guide.md) · [Every button](ui.md) · [Mac guide](voice-sketch-mac.md) · [Agent guide](live-sketch.md)
