<div align="center">

<a href="https://grapho.pages.dev"><img src="site/logo.svg" width="76" alt=""></a>

# Grapho

**Fully local. Your agent draws back.**

Draw, type or talk, on a page or right over your screen.<br>
Give it to your AI agent, and it can draw back.

<img src="docs/images/demo.gif" width="860" alt="Simulation of the three modes. Think alone: a system is drawn, pasted to Claude Code, and the fix comes back in blue. Think together: you type a request and the agent adds a step in blue. Talk live: drawing moves from the paper to the full Mac screen, over other apps.">

<sub>A simulation with made-up apps. [How it was made](site/README.md)</sub>

</div>

- **Think alone.** Draw, press **Copy**, and paste the note to an agent that can open files on your Mac.
- **Think together.** Type a request. Claude or Codex follows along and draws in blue. [What it sees](docs/guide.md#stay-in-control)
- **Talk live.** Draw over any app and tell your agent what you want.

[How to use each one](docs/guide.md)

## Install

For Apple silicon Macs on macOS 26.

<!--now-->
This builds Grapho on your Mac. It needs the Xcode 26 command line tools and Rust.

```sh
git clone https://github.com/kalanpeace/grapho.git
cd grapho && ./macos/VoiceSketch/install.sh
open ~/Applications/Grapho.app
```
<!--release
With [Homebrew](https://brew.sh):

```sh
brew tap kalanpeace/grapho https://github.com/kalanpeace/grapho
brew install --cask kalanpeace/grapho/grapho
```

Open Grapho from Applications. macOS blocks it the first time, because Apple hasn’t notarized it. Choose **Open Anyway** in **System Settings → Privacy & Security**.
-->

To let your own chat draw back, [connect your agent](docs/guide.md#connect-your-agent).

## How it works

<div align="center">
<picture>
<source media="(prefers-color-scheme: dark)" srcset="docs/images/how-dark.svg">
<img src="docs/images/how-light.svg" width="480" alt="On your Mac: you draw in Grapho, and it saves the drawing as a picture and a list of marks. Your agent gets it in one of two ways. Copy gives you a note to paste that points to the saved drawing, or the agent reads the open board live and draws back on it. Outside your Mac: the agent sends what it read and your question to its provider, and gets the answer.">
</picture>
</div>

- **Your drawing is saved on your Mac,** as a picture and a list of marks. Grapho has no account, no tracking and no network code.
- **Your agent gets it in one of two ways.** You paste a note that points to the saved drawing, or you let the agent read the open board.
- **The agent can draw back** on the open board. You can take its ink back, or approve it first.
- **The agent’s provider sees what the agent reads,** plus your question. That’s the part that leaves your Mac.

## More

[Guide](docs/guide.md) · [Every button](docs/ui.md) · [For developers](docs/map.md) · [MIT license](LICENSE)

<sub>Not affiliated with Anthropic or OpenAI.</sub>
