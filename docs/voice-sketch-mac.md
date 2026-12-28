# Grapho on Mac

Grapho is an agent-driven whiteboard for Mac. Circle a detail while saying “move this here.” Grapho pairs the drawing with the words spoken at that moment. You can work alone, use a live agent or save the idea for later.

![The Mac scratchpad showing three checkout steps with a handwritten correction under Review](voice-sketch-mac.png)

## Install

Use an Apple silicon Mac with macOS 26 or later. Quit any previous board before upgrading. Existing sessions remain in your local library.

<!--now-->
There’s no download yet, so [build from source](#build-from-source).
<!--release
Follow [Install](../README.md#install) in the README, or [build from source](#build-from-source).

To update, finish or close the open board and run `brew upgrade --cask grapho`. If you built Grapho from source before, [remove that copy](#remove-the-app) first, then [connect your agent](guide.md#connect-your-agent) again. Your boards stay.
-->

The app itself needs no Python or Rust to run. Drawing, local speech and paper previews use system frameworks. Install FFmpeg separately for saved screen crops, frames and motion analysis. First use of Dictate may download the English speech model. Permissions may need review after a change of signature.

## Build from source

From the root of the checkout, use the Xcode 26 command line tools and current stable Rust. These instructions were tested on macOS 26.4.

```sh
./macos/VoiceSketch/install.sh
open "$HOME/Applications/Grapho.app"
```

To make a release, follow [the release steps](release.md). `./macos/VoiceSketch/package.sh` makes the ZIP and needs `jq`. It checks system library paths, includes license notices and installs the extracted files twice inside an isolated home directory.

## Drawing

- Press **I** or click the color swatch for the same ink picker on Paper and Screen. **Natural** narrows fast strokes and smooths small wobbles. **Uniform** holds the selected width. The app remembers pen feel, the hold setting and whether the eraser takes part of a mark or all of it.
- Draw a line, box or ellipse and pause for about half a second before lifting. Move again to cancel the preview. A committed shape takes one undo. With **Eraser** selected, the same swatch opens three eraser sizes, **Part** or **Whole mark**, and **Clear page**. So does pressing the eraser again.
- **Co-draw** accepts local previews by default. Use the people icon to pause. Grapho remembers the setting. Opening a page starts no provider, microphone, caption sharing or screen recording.
- Click **+** or press **⌘N** to start a clean page and keep the last drawing. A new page starts with the pen if you were selecting or erasing. Use the page name or **⌘[** and **⌘]** to return during this session. Saved boards remain available after closing. Click the page name to rename the page. The trash can after **+** deletes it, and a deleted drawing can [come back](#pages). Resolve a pending suggestion first.
- **Copy** or **⌘Return** saves a handoff and keeps the page open. **Board → Finish & copy** closes it. Use the shapes menu for Highlighter, Box, Arrow and Text. Right-click Undo for Redo.
- Agents can submit [blue pen strokes](live-sketch.md#watch-a-drawing-without-a-call) on Paper and Screen. **Keep** groups the strokes for one undo. **Dismiss** drops the preview.

## Your first board

You can draw without speaking. In a live voice chat, keep using that app for the conversation and use Grapho to point. For a long design review, tap **Dictate** in Grapho and talk as you move between changes. Ordinary dictation adds captions. An explicitly enabled live agent can act on shared requests. If you choose Follow, it also gets the labels and layout of everything drawn on the open page, or on Screen if you’re drawing there. That goes when you pause after drawing or typing and with each shared caption. It can also answer a request you type on the board.

1. Open **Grapho**. A blank board opens ready for ink. The microphone and screen recording start off. Connected agents can request the open board.
2. Click and drag to draw on the paper. Try circling a detail or sketching a landscape. Press **S** to draw over the display.
3. Press **T**, click and type. Return starts a new line. Press **Esc** or click away to place the label, then press **P**. Hold **Shift** as you start a stroke to point without leaving ink. Press **⌘Z** to undo.
4. Use your existing voice chat or type a request. If you want an on-device transcript synchronized with the marks, click **Dictate** in the bottom toolbar or press **M**. Say “move this here” as you draw the source and destination.
5. Choose **Finish & copy**. Paste into an agent with local file access. The clipboard points to the overview and names supporting files. The transcript, drawing and optional video remain in the saved folder. Add your request and review before sending. The app does not submit a message. Closing the window saves without changing the clipboard.

While Grapho is running, **⌥ Space** opens a blank board if the last one is closed. An open board in the background comes forward with its contents intact. Pressing the shortcut on a focused board saves and closes it without copying. If another app uses that shortcut, open Grapho from the Dock, menu bar or **⌃⌥V**. Use **Board → Continue last sketch** on a blank board to restore visible ink without carrying over speech. **Board → Show saved sketches** opens the library. Open a saved `replay.html` in Brave and keep its media in the same folder.

Use **Board** in the Mac menu bar for saved sketches, drawing preferences and recording options. **Copy last handoff** restores the link to the last saved board in this app session. The reference uses `~/` for the home folder, leaves out spoken words, and stays on this Mac’s clipboard. Local clipboard managers can still read it.

### Controls

| Action | Control |
| --- | --- |
| Draw on paper | Click and drag with a mouse or trackpad. |
| Aim on Screen | Move the pointer normally. For a touch stroke, aim with two fingers. |
| Draw on Screen | Click and drag as on paper. Or aim with two fingers and lift one to draw with the other. |
| Return to paper | Press **Esc** or **S** in the drawing overlay. |
| Select and move | **V**, then click a mark or drag around several. **⇧ click** adds or removes one. Drag to move them together. Moving a box takes its labels along. A label belongs to the smallest box around it. Clicking or dragging the word in the middle of a box takes the whole box, unless the box holds other labels too. Hold **⌘** to take only the word. |
| Edit a selection | **⌘D** duplicates, **⌫** deletes, arrow keys nudge and **⇧ arrow** nudges further. **1** through **4** recolor it and **W** changes its thickness. **⌘A** selects everything. |
| Highlighter | **L**. It uses the pen color and thickness. A black pen highlights in yellow. |
| Copy as image | **⇧⌘C** copies the drawing as a picture. **⌘C** copies only the selection. The picture stays on this Mac's clipboard, so it won't paste on your other Apple devices. |
| Fit the drawing | **⌘9**, or click the percentage at 100% |
| Grab paper | Hold **Space** and drag, click the middle mouse button and drag, or toggle the hand with **H**. |
| Switch surfaces | Press **S** to enter Screen or return to paper. **Space** on Screen passes control to the app underneath. Click the pen or another drawing tool to resume. |
| Pen, box, arrow, label | **P**, **B**, **A**, **T** |
| Edit a label | With **T**, click where you want to type. With **V**, double-click there. Double-click an empty box with **V** or **B** to write in the middle of it, unless the box is too narrow for a word. The words wrap between its sides and stay in its middle when you edit them. A long label can run past the top and bottom, and in a very small box one long word can break in the middle. New labels stay inside the right edge. On Screen, only the text gets a light background. |
| Type a list | Start a line with **-** or **\*** and a space. **Tab** and **⇧Tab** indent. Return on an empty bullet ends the list. **⌘Return**, **Esc** or a click elsewhere places the label. |
| Eraser | **E**, then rub out the part you drag over. A label goes away when the tip crosses its letters. One **⌘Z** brings back everything from that drag. Press the eraser again and choose **Whole mark** to delete everything it touches. |
| Clear the page | **⌘⌫** with nothing selected. **⌘Z** brings it all back. On paper that also works after a visit to another page, until you close the board. On Screen it works until you return to paper. Cleared marks stay in the board's history, where agents can still read them. Clearing also stops an agent whose unfinished drawing is on the page. Keep or dismiss a blue suggestion first. |
| Ink or eraser settings | **I** opens the picker. **1** through **4** select a color. **W** cycles through widths or eraser sizes. |
| Straighten a rough rectangle | Draw a closed box. Uncheck **Board → Drawing → Straighten boxes** for handwriting. |
| Pan and zoom | On paper, scroll with two fingers or pinch. Scrolling also works while you draw, erase or move a mark. With a mouse, use **+** and **−** at the bottom right, **⌘+** and **⌘−**, or hold **⌘** and scroll. **⌘0** or the percentage resets the view. |
| Right-click | On a mark or inside a box: duplicate, copy as image or delete. Elsewhere: undo, redo, select all or clear the page. |
| Undo, redo | **⌘Z** undoes the latest mark. **⇧⌘Z** redoes it. |
| Dictate | **M** to start or stop English (US) captions |
| Hand off the board | **⌘Return** or **Copy** leaves the board open. **Board → Finish & copy** closes it. |
| Show shortcuts | **⌘/** |

### Pages

- **Rename:** click the page name and choose **Rename page…**. Press **Return** or click elsewhere to keep the new name, or **Esc** to leave the old one. Names can have 60 characters. An empty name brings back the page number. The name is saved in the board’s folder, where an agent you give that folder to can read it. Renaming without drawing also renames the last saved copy.
- **Delete:** click the trash can after **+**. It hides while a blue suggestion waits for **Keep** or **Dismiss**. The other pages renumber.
- **Bring back:** click the page name and choose **Bring back**. This works until you close the board or delete another page with a drawing on it. The page returns as the last one, or on the open page if that is untouched, unnamed and not being followed, without its undo steps. Later, look for it among the saved boards in the same menu, which shows the 12 newest. If you cleared the page first, or only drew on Screen or dictated, those marks and words stay in the saved sketches folder, but the page can’t come back from the menu.

Deleting a page doesn’t erase it from your Mac. To remove it for good, use **Board → Show saved sketches**, move every folder of that page to the Trash and empty the Trash. A page can have several folders: one for each **Copy**, and one for each time you changed it and then left. Folders are named by date, and `replay.html` inside shows the drawing. A page you never drew on or dictated to isn’t kept.

### Deleting and undo

| To delete | Do this |
| --- | --- |
| Part of a mark | Drag the eraser over it |
| A whole mark | Set the eraser to **Whole mark** and touch it. It fades, and goes when you let go. A box takes its label along, and a tap inside the box is enough |
| Chosen marks | **V**, click or drag around them, then **⌫**, **Delete** or **Edit → Delete selection**. Or right-click a mark, with any tool |
| Everything on the page | **⌘⌫** with nothing selected, or **Clear page** in the eraser's choices, the Edit menu or the Board menu. With marks chosen, **⌘⌫** deletes only those. Clearing also stops an agent whose unfinished drawing is on the page. Keep or dismiss a blue suggestion first |

One **⌘Z** brings back everything from the last delete. On paper, Grapho remembers the last 20 deletions, recolors and thickness changes on each page while you visit others with the page name or **⌘[** and **⌘]**. It keeps what you drew after them too, and lets you redo marks you had undone. A delete, recolor, move or label edit that you undid before leaving can't be redone when you come back. Moves and label edits stay on the page, but you can't undo them after a visit to another page. If you moved or reworded a mark after recoloring it, changing its thickness or rubbing out part of it, undoing that change there also puts back its old place and words. Closing the board ends that, and a saved board opened from the list starts without them. On Screen, undo ends when you return to paper.

Deleted marks leave the page but stay in the board's history, where agents can still read them. **Discard board** closes the board without saving it. Copies you saved earlier, and pages you left before, stay.

A right-click opens a menu. While you are drawing or dragging, it cancels that instead. On a mark or inside a box it offers **Duplicate**, **Copy as image** and **Delete**. Elsewhere it offers **Undo**, **Redo**, **Select all** and **Clear page**.

### From pointing to drawing

On **Screen**, move two fingers together until the cursor reaches the detail you want. Lift one finger, then move the other to start a stroke. Lifting both fingers ends the gesture. A small motion threshold helps prevent stray dots. Moving one finger on its own moves the pointer without drawing. You can always click and drag with the trackpad or mouse.

Paper keeps regular scrolling, zooming and click-and-drag input. **Box** and **Arrow** are available on both surfaces.

### Choose how to speak

- **Existing voice client or Apple Dictation.** Keep Grapho’s microphone off. An agent with tools can inspect the marks when you ask. A separate voice client’s private transcript is unavailable to the board.
- **On-device speech.** The **Dictate** button uses [Apple’s on-device recognizer](https://developer.apple.com/videos/play/wwdc2025/277/). Apple may need to fetch the language model on first use. When compatible local Dictation assets are already on the Mac, Apple Dictation supplies early drafts. These may change while you speak. The primary recognizer supplies the saved words and timing. Audio buffers are processed in memory. Completed speech is saved as text with estimated times. The bars in the **Stop mic** button show recent signal energy before transcription catches up. If present, `first_preview_ms` and `final_received_ms` in `speech.json` record when the app received text. Use individual word ranges to relate a phrase to the drawing. Preview times can span revisions. A short history of volume levels helps trim silence before a sentence. The original timing remains available when adjusted.
- **Live speech sharing.** By default, live agents get the marks. Click **Share captions** or choose **Board → Live agent → Share new captions with agents** to also expose finalized phrases that started after opt-in. Turning this off stops new sharing. Previously exposed phrases can remain in this board’s history or in client responses. Sharing resets at finish.

## Working over a screen

Press **S** or choose **Draw on screen** to move the drawing toolbar to the bottom of the display. The pen, eraser, Select, highlighter, box, arrow, text, ink, undo, redo, Share captions and Dictate controls stay in the same order. The selected tool, color and width follow you both ways. Paper and Screen each have their own undo history. Dragging a stroke off the paper can show a brief invitation to switch.

Click **Use app** or press **Space** to interact with the underlying app. The ink stays fixed to the display as you click or scroll. Click **Draw** to resume drawing. Click **Paper** or press **S** or **Esc** while drawing to return to your board. This clears the display, keeps the screen marks in the timeline and stops an active recording.

Recording starts off. Click **Record** to save a silent H.264 MP4 when the underlying pixels or motion matter. The red **Stop** button shows elapsed time. Recording continues while you use the app underneath. Start **Dictate** separately for a timed transcript.

**Board → Recording → 3-minute test…** asks before opening this display and the microphone. Clear private windows and notifications first. The timer starts when the video stream starts. **Stop**, **Paper**, or the three-minute deadline ends both inputs. Finish the board to save. A manual recording is independent of Voice and has no three-minute limit.

Compact recording is the default. It limits the long edge to 1,600 physical pixels and capture to 15 fps. Uncheck **Board → Recording → Compact video** before capture for 2,560 pixels and 30 fps. Use that setting for fine text and short transitions. Both save a silent H.264 clip. The setting never reduces the precision of saved pen coordinates. Actual file size depends on motion and the encoder.

By default, screen marks describe geometry and timing. For a name, turn on Co-draw on Screen, right-click the Co-draw button and choose **Identify circled controls…**. Allow Accessibility for Grapho in macOS, then choose the item again and confirm sharing. On new circles Grapho looks up the center locally. Supported controls include buttons, checkboxes and links. Connected agents and their providers can receive the app name, role and short label, which may be sensitive. Grapho never asks for field values for this lookup. It stores no lookup in your saved sketch. An agent can still write the name on the board as a label, and that label is saved like other ink. A miss or timeout leaves just the position. Uncheck sharing in the same menu to stop. Leaving Screen, pausing Co-draw or stopping Follow resets this choice. A name goes with your latest circle, also while you use another app, and is dropped when anything new is drawn or suggested. A browser scroll does not identify the same control on a new page. When recording, check for private windows and notifications. The live tool never receives desktop pixels or the video.

**Grapho → Capture permissions…** requests Microphone and Screen Recording access. In **System Settings → Privacy & Security**, review **Microphone** and **Screen & System Audio Recording**. Reopen the app if macOS requests it. The standard board and command-line reader work without either permission. The app needs no global keystroke listener or Accessibility grant for ordinary drawing.

## Recording cleanup

Leave cleanup off to keep recordings. To limit what accumulates, choose **Board → Recording → Trash new videos after 7 days…** and confirm **Enable for new videos**. This applies only to new recordings started with the setting on and saved with a completed board. Earlier videos, drafts, paper, captions and edit history stay in place.

Grapho checks when it opens and hourly while running. After seven days from saving, it moves matching, unchanged MP4s to macOS Trash. Turn the setting off to cancel pending moves. Restore a clip from Trash to its original folder if you still need it. A saved reference to a moved clip can be unavailable. Disk space returns when you empty Trash.

## Connect your agent

Use [the registration commands](guide.md#connect-your-agent) for the clients that should have live access. Open a fresh task after registration. Ask “Use check_sketch. Which box did I just undo?” The tool reads committed marks on demand. A voice mode that cannot call local tools can still use a pasted handoff in a client with local file access.

### Review a suggestion on Paper or Screen

A connected agent can use `open_sketch {}` to show Grapho when asked. This preserves an existing board and leaves all capture settings alone. For a voice conversation, keep **Dictate** off and let your client handle the microphone. The agent reads ink on demand. See [what a tool call returns](live-sketch.md#how-an-agent-reads-the-board).

**Co-draw** is on unless you paused it, on both Paper and Screen. If the people icon isn’t highlighted, click it. Circle a detail, lift your finger and ask the agent. Keep working over the same app while the reply appears.

- For a **live feed**, click **Share captions**, then **Dictate**. Ask a connected chat or CLI to wait for new ink and final captions. An agent can read changes only while it is calling the tools.
- For a **conversation**, start [voice in a local Codex task](https://learn.chatgpt.com/docs/features/voice) or [Talk to Claude in a local Code session](https://code.claude.com/docs/en/desktop#talk-to-claude-in-a-voice-call). Leave Grapho’s **Dictate** off. The host handles speech. Availability and tool approvals depend on your client. Test the connection by asking the agent to identify a labeled box.
- If you also want local captions during a call, explicitly enable **Share captions** and **Dictate** when your Mac allows both apps to use the mic. Ask the agent to check the feed for context and act only once on repeated instructions. Grapho cannot read a private call transcript or inject text into the call. During shared dictation Grapho asks Apple’s recognizer to finalize a phrase after about 820 ms of quiet. Only finalized text is shared. A noisy room can delay recognition.
- For **screen context**, use **Board → Live agent → Identify circled controls…** on Screen with Co-draw enabled. If no control is available, supply the app layout or use the voice client’s own permitted visual context. Geometry alone cannot identify a label.

For a quick test, say **“Put a blue arrow beside my latest circle.”** The agent can use `point_sketch` once to suggest an arrow on the current surface. Draw a closed loop with the pen and leave room for the arrow. Review the suggestion before requesting another. If your client still has the previous tool list, reconnect Grapho once.

For a design change, give the agent a specific goal.

> Read the checkout sketch. Show how email can retry without blocking checkout. Leave my two boxes alone and suggest a queue between them.

1. The agent calls `check_sketch` for a map of the committed ink. If the page has handwriting, a picture of the paper comes with it. Screen pixels and microphone audio stay out of the live tool.
2. The agent can use `canvas` in that reply for the current board ID, revision and visible area. If it is missing or stale, call `add_sketch` with `{}`. It can submit one proposed group of up to 12 boxes, arrows or labels. The app rejects stale requests and draws the proposed marks in blue.
3. Choose **Keep** beside the drawing controls on Screen or in the header on Paper. On Screen, Return keeps the proposal and Esc dismisses it while drawing. **⌘Z** undoes the group and **⇧⌘Z** restores it. **Dismiss** or **Esc** removes the preview without recording it. Turning off Co-draw or finishing discards an unreviewed proposal.

### Let an agent draw for real

An agent can put ink straight on Paper or Screen. It sends strokes over Grapho's private local socket. It does not move your pointer, take focus or read your screen.

```sh
grapho pen 'ring last' 'text 420 180 This one'
```

It can also place ink by name. Grapho finds clear space, sizes the box and routes the arrow, so the agent does not have to work out coordinates.

```sh
grapho map
grapho pen 'box Email queue | below Checkout | to Checkout | note retries here' 'arrow "Email queue" > "Mail worker"'
```

`ring Checkout + "Email queue"` draws one loop around both. Typed words close to an arrow that joins them go inside too. If they sit closer to a box, Grapho may ask the agent to name them. If another box or typed note would end up inside, or the line would cut through one, Grapho leaves that ring out and says what is in the way. It still draws around handwriting nobody named, or over the title or border of a box that holds the whole group. The reply lists all of these, and any arrow words that went inside.

`grapho map` prints what is on the active surface, up to the newest 80 of each kind: boxes with their labels, which boxes each arrow joins, what a ring goes around, notes and free space. Agents get the same map from `check_sketch`. An arrow that stops more than about 20 points short of a box is reported as unsure instead of guessed, and handwriting is listed as `unread`. If you change page or surface after an agent has looked, its next `draw_ink` call draws nothing and asks it to look again. The exception is a call that only points at your latest mark, such as `ring last`.

#### Send the board with your message

Normally an agent reads the board first and then draws. In Claude Code you can hand over the map with your message instead, which saves that first step. This is off until you add it. Run `command -v grapho` to find your copy. The direct installer uses `~/.local/bin/grapho`, and Homebrew on Apple silicon normally uses `/opt/homebrew/bin/grapho`. Put this in `~/.claude/settings.json`, with that path if yours is different:

```json
{"hooks": {"UserPromptSubmit": [{"hooks": [
  {"type": "command", "command": "~/.local/bin/grapho map --hook", "timeout": 3}
]}]}}
```

It only adds the map when your message contains a word such as “Grapho”, “board”, “sketch”, “diagram”, “draw” or “circled”. Then the labels, notes and layout of the open page, or of Screen if that is active, go to Claude with that message, as they would if it had read the board itself. The words can come up in unrelated work too, and this setting applies to every project. No handwriting images, screen pixels, audio or captions are included, so Claude still has to read the board itself to see handwriting on Paper. Pausing Co-draw stops it. Remove the entry to turn it off.

Run `grapho pen --help` for all commands, including freehand strokes and SVG paths. Pipe lines to `grapho pen` to draw as they arrive. Agents with Grapho tools use `draw_ink`. An agent can start a later `draw_ink` call with `undo` to replace its own last drawing. **⌘Z** takes back what it drew since your last change and stops the agent from continuing it. Turn off **Board → Live agent → Agents draw directly** to review every idea first. Pausing Co-draw stops both.

### Keep working after you copy

Click **Copy** to copy the board for an agent without closing it. Click the page name to open another page or a saved board, or **+** to start a new page. Opening another board saves the current one first. A copy is a separate saved snapshot, so later changes to the drawing appear as another entry.

Grapho writes each mark to disk as you finish it. **Saved** appears once everything on the board is written. Quitting saves the board. If Grapho stops unexpectedly, the board goes to your saved sketches right away or the next time you open the app. A stroke in progress and text still open for editing are not saved until you finish them. A power failure can lose the last few seconds.

Ink, arrowheads and labels start at the same size on screen at any zoom. After that they scale with the paper.

Co-draw starts on unless paused. When enabled, any process running as your local user can propose marks on the active surface. It cannot approve a proposal, delete your ink, start recording or change sharing settings through this tool. Connected agents can still read committed ink. Treat any content they read as shared with the client and its provider.

For a local terminal test, run `grapho canvas` to inspect the board. With the paper at its default position and size, this example uses `jq` to send a single suggestion.

```sh
grapho canvas | jq '{board,revision,request_id:"queue-once",marks:[
  {kind:"box",x:390,y:212,x2:610,y2:292,text:"Email queue"},
  {kind:"arrow",x:278,y:252,x2:376,y2:252},
  {kind:"arrow",x:624,y:252,x2:722,y2:252}
]}' | grapho canvas add
```

Use a new request ID for each idea. Coordinates are points from the top left of the active surface, with positive y downward. Switching surfaces changes the board ID. A delayed call for an old surface fails. The latest user mark includes bounds and a center. A loop flag is a shape hint. The screen toolbar area is listed under `avoid`. `pending_review` means the app is waiting for the person drawing. The next `grapho canvas` call reports `pending` and, when available, `last_decision`. A decision records the review action. To check what remains after undo or later edits, use `check_sketch`.

To adjust the pending preview, send its current `batch` as `revise` together with the current board, revision, fresh request ID and either `"move":[30,10]` or the new complete marks array. A revision produces a new batch ID. Only the user can commit a proposal. Earlier accepted marks remain under human undo and redo. Returning to Paper drops the pending screen preview and restores any unfinished paper preview.

### Read a saved session

Saved sessions use `~/.local/share/local-voice/sketches/`. Begin with a brief. If there are several sessions, use the returned session ID instead of `latest` for follow-ups.

```sh
grapho sketches latest --brief
grapho sketches latest --focus
grapho sketches latest --references
grapho sketches latest --find 'edit the address'
grapho sketches latest --at 92
grapho sketches latest --notation
```

Start with the timeline and preserve the session ID. If someone names what they just drew, check preceding marks as well as the one active at that word. Use the final paper, and `paper-002.png` if there is one, for handwriting and curves. An undo can be completely absent from the final rendering.

The literal, case-insensitive `--find` search covers timed speech, translations and typed labels. It includes up to three recent matches, related marks, later corrections and omission counts. Inspect alternatives and timestamps before treating “this” as a definite match. Handwriting needs a preview. The search does not transcribe pixels.

If a recorded screen matters and the person who recorded it agrees to inspect those pixels, use `--crop b2`, `--changes` or `--frames 92`. Motion detection suggests candidate times using a reduced image. Fast or tiny changes can still be missed. These commands open local media separately from the live tool.

## Check your build

```sh
./macos/VoiceSketch/test.sh "$HOME/Applications/Grapho.app"
```

The native suite checks the signed app, simulated trackpad contacts, generated speech, account-private files, recovery, a synthetic video, the live reader and blue suggestions. It verifies that only kept proposals reach the live reader and saved timeline. It leaves your own boards and capture permissions alone.

For faster iteration, run `./macos/VoiceSketch/checks.sh` after building. The runner isolates each check and waits for compilation before timing. Supply any subset of `types rust ideas history render bench` to run just those checks. Use `./macos/VoiceSketch/test-partner.sh --local` to replay a generated pen reply. Both scripts accept `GRAPHO_CHECK_APP="$HOME/Applications/Grapho.app"` to target the installed bundle.

### Natural pen measurements

A development build, on an Apple silicon Mac running macOS 26.4. Each row is a median across ten runs after one warm-up. A p95 row uses each run’s 95th percentile.

| Measurement | Result |
| --- | ---: |
| Draw 501 marks with 19,597 points | 30.23 ms |
| Publish a 128-move line every four points, including release | 0.377 ms |
| Pen release p95 | 8.46 µs |
| Pan p95 | 21.29 µs |
| Finish after the queue drains | 22.24 ms |
| Swift and Rust footprint, empty | 22.45 MiB |
| Swift and Rust footprint, drawn | 36.72 MiB |
| Timeline size for this board | 661,350 bytes |

All timed input moves and releases took under 1 ms. The full-board burst is sensitive to machine load, so use the per-stroke measurement to judge rendering work. These offscreen timings exclude physical input latency and display refresh.

In a separate 257-point test with a fixed pattern of small deviations around a straight line, the root-mean-square error on the flattened centerline was 0.1360 points. The pen preserved every original position and timestamp. This measures one synthetic path. It does not measure handwriting recognition or physical trackpad precision. The optional `nib` field stores one byte of width per point, encoded as Base64. Coordinates and timestamps stay in their original format.

**Codex watch.** Three runs with `GRAPHO_CHECK_APP` set to the installed app and `test-partner.sh --codex`. This opt-in test sends generated marks and labels to Codex. The booking-page prompt requested a pen arrow, an underlined Waitlist label and no boxes. From the completed board write to the first preview took 6.308, 8.061 and 6.674 seconds. All three runs returned pen suggestions for review. Network and model speed vary. The subsequent Screen test uses the local `point_sketch` tool to target a synthetic circle and checks the arrow. The fixture never starts dictation, voice chat or screen recording.

### Measure the Mac pen

After building from source, run the following from the repository root. The app uses a fresh test library. The test neither opens a device nor displays your board.

```sh
sample=$(mktemp -d /private/tmp/grapho-pen.XXXXXXXX)
mkdir -m 700 "$sample/data" "$sample/run"
LOCAL_VOICE_DATA_DIR="$sample/data" XDG_RUNTIME_DIR="$sample/run" \
  macos/VoiceSketch/build/Grapho.app/Contents/MacOS/VoiceSketch \
  --bench "$sample/result.json" --memory --with-pan --profile-pen
cat "$sample/result.json"
```

- `publishByBatch.input` measures the time to collect a burst of moves. A single clock interval spans the burst. The app timestamps each point as it arrives.
- The numbered entries in `publishByBatch` include the cost of publishing the path. Each trial draws a 128-move stroke, updates Core Animation every N points, then releases the pen. The display refresh and the time taken by the physical input device are outside this measurement.
- `drawing_ms` covers a synthetic 501-mark board. `backlog_ms` and `finish_ms` measure the remaining writer queue and export separately. The two memory samples cover the offscreen app and worker. Voice and screen recording stay off.

For comparisons use the same diagnostic code in both builds, alternate their order, and check that final images and point coordinates match. A faster input loop can leave more work for pen release. Check the complete stroke cost before drawing conclusions.

## Remove the app

Finish or discard the open board, then quit Grapho. If you installed with Homebrew, use `brew uninstall --cask grapho`. Remove its registration from any clients where you enabled it with `codex mcp remove grapho` and `claude mcp remove --scope user grapho`. For a direct install, move the app to the Trash and remove only the matching `grapho` and `voice-sketch` symlinks under `~/.local/bin/`. Saved sketches remain in the private library.
