# Using Grapho

There are three ways to use Grapho. [Install it](../README.md#install) first.

## Think alone: draw it, then paste it

This works with any agent that can open files on your Mac.

**1. Draw, then press Copy.** Grapho copies a short note that says where your drawing is saved:

```text
Read my Grapho sketch on this Mac.
~/.local/share/local-voice/sketches/BOARD/brief.json
See paper-001.png for the drawing.
Use drawing.json for corrections. Ask if my intent is unclear.
```

In a real note, `BOARD` is the name of your drawing’s folder.

**2. Paste it into your agent and type your question under it:**

```text
Why are customers charged twice?
```

**3. The agent opens the drawing and answers.** It reads the picture, plus a list of your labels and marks.

Only that note is pasted, never a picture or a video. It says a little more if you dictated or drew on your screen. Grapho records video only when you start it, and then the note tells the agent to ask before opening it.

## Think together: the agent follows along

This is called Follow. You type on the board and the agent draws. It uses the `claude` or `codex` command line tool, signed in to your own plan, and needs no other setup.

1. Press **B** and drag two boxes. Double-click each one to name it: **Checkout** and **Payments**. Press **Esc** when you’re done.
2. Right-click the people icon at the top and choose **Follow with Claude…** or **Follow with Codex…**. It tells you what will be shared before you start: everything on the open page, not only your request.
3. Press **T** and click an empty spot. Type `add a Refunds step under Payments`, then press **Esc**. Type it yourself, because pasted words don’t count as a request. They’re still sent as part of the page.
4. The agent’s drawing appears in blue. Press **Keep** to add it to your board, or **Dismiss**.

## Talk live: point at your screen

Press **S** to go from the page to your full screen, and draw over any app. Then talk to your agent in one of two ways:

- **In its own chat.** Circle something, press **Space** to click through to your chat, and ask [your connected agent](#connect-your-agent) about it. It can answer, draw, or change your code if that chat can. To talk instead, first ask it to watch your board, then turn on **Share captions** and press **M**. It reads what you say while it’s watching.
- **With Follow, which only draws.** Right-click the people icon in the Screen toolbar and choose **Follow with Claude…** or **Follow with Codex…**. When the icon turns into a stop button, press **M** and say what to draw while you circle the spot. The answer appears in blue, and you **Keep** or **Dismiss** it. If a blue suggestion comes before you finish talking, choose first and your request goes next.

Going between the page and the screen stops Follow, so start it again after you switch.

The agent gets what you draw and type there, not a picture of your screen. You can also choose to share the app and name of a button you circle. [How that works](ui.md#draw-on-screen)

## Connect your agent

To ask from your own chat, connect Grapho once. New chats can then look at the open board and draw on it. For Claude, this covers all your projects.

<!--now-->
```sh
claude mcp add --scope user grapho -- ~/.local/bin/grapho mcp
codex mcp add grapho -- ~/.local/bin/grapho mcp
```
<!--release
```sh
claude mcp add --scope user grapho -- /opt/homebrew/bin/grapho mcp
codex mcp add grapho -- /opt/homebrew/bin/grapho mcp
```

If you built Grapho from source, use `~/.local/bin/grapho` instead.
-->

Start a new chat and ask, “Look at my Grapho board. What’s missing?” The agent draws straight onto the board, and **⌘Z** takes it back. To approve each drawing first, turn off **Board → Live agent → Agents draw directly**.

We’ve tested Claude and Codex. Other agents that run local MCP tools should work too.

## Stay in control

- **While an agent follows,** the labels and layout of everything on the open page go to its provider when you pause or share a caption, even old marks, pasted words and anything out of view. If you’re drawing on your screen, it’s everything drawn there instead. Your recent changes, anything you dictate, where you pointed with **Shift** held down, and the names of circled buttons if you share those, go too. The people icon turns into a stop button. Click it to stop.
- **Click the people icon** to stop agents drawing. If one was following, stop that first. Then, if the people icon is still highlighted, click again. Close the board to stop agents reading it live.
- **Dictation runs on your Mac,** and the audio is never saved. Agents don’t get your words live unless you share captions, which Follow turns on. If you dictated, Copy points your agent to the transcript too. macOS may download Apple’s speech model the first time.
- **Handwriting needs a picture.** An agent in your own chat can get one of the page. Follow doesn’t send one, and on your screen no agent gets one, so type the words you want read.
- **Deleted marks leave the page** but stay in the board’s history, where agents can still read them.
- **An optional prompt hook** sends the open board’s labels and layout along with some of your Claude Code messages. It’s off unless you [set it up](voice-sketch-mac.md#send-the-board-with-your-message).

## How fast is it?

Most of the wait is the AI thinking, so it depends on the model. We timed Claude Code from sending a request to the first ink on the board, on a MacBook Air (M4, 16 GB):

| Model | Typical wait |
| --- | --- |
| Opus 5.5 | About 5 to 8 seconds |
| Sonnet 5.6 at low effort | About 3 to 3.5 seconds |

The chats were already open, and Grapho was their only tool. A new or busy chat can be slower. This table doesn’t cover Follow or Codex. To try the faster setup for one chat, start it with `claude --model claude-sonnet-5-6 --effort low`. [How we measured](../site/README.md#where-the-numbers-come-from)

[Update or remove Grapho](voice-sketch-mac.md) · [How agents read and draw](live-sketch.md)
