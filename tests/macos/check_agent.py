"""Black-box QA for the packaged CLI, native bridge and the MCP live reader.

No UI, microphone, screen capture or client registration. All child processes
use the test directory as home. Latencies are local pipe round trips in ms,
including JSON encoding and decoding, excluding model or display work.
"""
import argparse
import base64
from contextlib import contextmanager
import json
import math
import os
from pathlib import Path
import select
import struct
import subprocess
import tempfile
from time import monotonic, perf_counter_ns
from xml.etree import ElementTree

MAC = Path(__file__).resolve().parents[2] / "macos/VoiceSketch"
PRIVATE = "Private synthetic phrase."
SHARED = "Move this."
SIZE = [800, 500]


@contextmanager
def channel(command, env):
    """A single outstanding request per pipe, including large preview replies."""
    proc = subprocess.Popen(command, env=env, cwd=env["HOME"], stdin=subprocess.PIPE,
                            stdout=subprocess.PIPE, bufsize=0)
    try:
        def exchange(message=None, *, notify=False):
            if message is not None:
                line = json.dumps(message, separators=(",", ":")).encode() + b"\n"
                if proc.stdin.write(line) != len(line):
                    raise OSError('Incomplete request to packaged process')
            if notify:
                return
            deadline = monotonic() + 10
            data = bytearray()
            while not data.endswith(b"\n"):
                if not select.select([proc.stdout], [], [], max(0, deadline-monotonic()))[0]:
                    raise TimeoutError("No reply from packaged process")
                block = os.read(proc.stdout.fileno(), 65536)
                if not block:
                    raise RuntimeError("Packaged process closed before replying")
                data.extend(block)
            reply = json.loads(data)
            if "error" in reply:
                raise RuntimeError(reply["error"])
            return reply

        yield exchange
    finally:
        proc.stdin.close()
        proc.stdout.close()
        try:
            code = proc.wait(timeout=10)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait()
            raise
    if code:
        raise RuntimeError(f"Packaged process exited with status {code}")


@contextmanager
def agent(launcher, env):
    start = perf_counter_ns()
    with channel([launcher, "mcp"], env) as rpc:
        serial = 0

        def request(method, **params):
            nonlocal serial
            serial += 1
            result = rpc(dict(jsonrpc="2.0", id=serial, method=method, params=params))
            assert result["id"] == serial and result["jsonrpc"] == "2.0"
            return result["result"]

        hello = request("initialize", protocolVersion="2025-06-18", capabilities={},
                        clientInfo=dict(name="synthetic-check", version="1"))
        rpc(dict(jsonrpc="2.0", method="notifications/initialized"), notify=True)
        tools = request("tools/list")["tools"]
        assert [t["name"] for t in tools] == ["check_sketch", "add_sketch", "open_sketch", "point_sketch", "draw_ink"]
        tool = tools[0]
        cold = perf_counter_ns()-start
        assert hello["serverInfo"]["name"] == "voice-sketch" and "tools" in hello["capabilities"]
        assert hello["protocolVersion"] == "2025-06-18"
        version = 'version = "%s"' % hello["serverInfo"]["version"]
        assert version in (MAC/"native/Cargo.toml").read_text().splitlines()
        assert tool["name"] == "check_sketch" and tool["annotations"]["readOnlyHint"]
        assert not tool["annotations"]["destructiveHint"] and not tool["annotations"]["openWorldHint"]
        assert set(tool["inputSchema"]["properties"]) == {"cursor", "limit", "preview", "wait_ms"}
        assert tool["inputSchema"]["properties"]["wait_ms"]["maximum"] == 10_000
        assert request("ping") == {}

        def check(**arguments):
            result = request("tools/call", name="check_sketch", arguments=arguments)
            assert not result.get("isError"), "Live reader reported an error"
            text, *images = result["content"]
            assert text["type"] == "text" and PRIVATE not in text["text"]
            assert env["HOME"] not in text["text"]
            state = json.loads(text["text"])
            # Handwriting comes with its picture unless the agent says no.
            unread = "picture" in state.get("map", {})
            if not images:
                assert not (unread and arguments.get("preview", True)), "Handwriting without a picture"
                return state, None
            image, = images
            assert arguments.get("preview", unread) and image["type"] == "image" and image["mimeType"] == "image/png"
            png = base64.b64decode(image["data"], validate=True)
            assert png[:8] == b"\x89PNG\r\n\x1a\n" and struct.unpack(">II", png[16:24]) == tuple(SIZE)
            return state, png

        yield check, cold


def delta(check, cursor, **args):
    state, png = check(cursor=cursor, **args)
    key, number = cursor.split(":")
    assert state["cursor"] == f"{key}:{int(number)+1}"
    assert state["clock"] == "board" and state["now_ms"] >= 0
    event, = state["events"]
    return state["cursor"], event, png


def archive(cli, session, stamp):
    meta = json.loads(cli(session, "--json"))
    assert meta["id"] == session and meta["status"] == "complete"
    assert meta["timebase"] == "milliseconds_from_board_open" and meta["has_sketch"]
    assert meta["duration_ms"] >= stamp and meta["speech_timing"] != "unavailable"
    assert any(frame["file"].endswith(".png") for frame in meta["media"])
    brief = json.loads(cli(session, "--brief"))
    assert brief["session_id"] == session and brief["visible"] == {"sketch": 2, "screen": 0}
    notation = cli(session, "--notation")
    assert all(token in notation for token in ("Billing", "undo t1", "redo t1", PRIVATE, SHARED))
    ink = ElementTree.fromstring(cli(session, "--inkml"))
    traces = ink.findall(".//{http://www.w3.org/2003/InkML}trace")
    assert [e.get("{http://www.w3.org/XML/1998/namespace}id") for e in traces] == ["b1", "t1"]
    found = json.loads(cli(session, "--find", "billing"))
    assert found["session_id"] == session and found["matches"] == ["t1"]
    assert any(e.get("undo") == "t1" for e in found["events"])
    moment = json.loads(cli(session, "--at", str(stamp/1000)))
    assert moment["at_ms"] == stamp and any(w["text"] == " this." for w in moment["words"])
    shared = next(e for e in moment["events"] if e.get("text") == SHARED)
    assert any(c["id"] == "b1" for c in shared["references"][0]["candidates"])


def workflow(board, cli, check):
    assert check(preview=True) == ({"active": False}, None)
    with board() as send:
        hello = send()
        draft = Path(hello["folder"])
        assert draft.is_dir() and draft.stat().st_mode & 0o777 == 0o700
        empty, blank = check(preview=True)
        assert not empty["visible"] and not empty["events"] and blank is None
        cursor = empty["cursor"]
        assert cursor == draft.name.removeprefix(".draft-")+":0"
        stamp = max(1, round(1000 * (monotonic()-hello["start"])))
        assert abs(stamp - empty["now_ms"]) < 1000
        mark = dict(action="draw", surface="sketch", size=SIZE, view=[0, 0, 1], width=3, color="#20242A")
        send(dict(mark, tool="box", ms=stamp, extent=[80, 80, 250, 190],
                  points=[[80, 80, stamp-1], [250, 190, stamp]]))
        cursor, event, box = delta(check, cursor, preview=True)
        assert event["id"] == "b1" and event["box"] == [80, 80, 170, 110] and box
        send(dict(mark, tool="text", ms=stamp+1, points=[[100, 110, stamp+1]],
                  extent=[100, 110, 178, 138], text="Billing", font_px=22))
        cursor, event, label = delta(check, cursor, preview=True)
        assert event["label"] == "Billing" and event["near"] == ["b1"] and label and label != box
        for action, expected in (("undo", box), ("redo", label)):
            send(dict(action=action))
            cursor, event, png = delta(check, cursor, preview=True)
            assert event[action] == "t1" and png == expected
        send(dict(action="view", view=[50, 20, 1], size=SIZE))
        cursor, event, pan = delta(check, cursor, preview=True)
        assert event["view"] == [50, 20, 1] and set(event["in_view"]) == {"t1", "b1"}
        assert pan and pan != label
        cue = dict(text=PRIVATE, from_ms=0, to_ms=stamp, timing="source")
        send(dict(action="caption", share=False, cue=cue))
        assert check(cursor=cursor, preview=True) == ({"cursor": cursor, "unchanged": True}, pan)
        unchanged = {"cursor": cursor, "unchanged": True}
        assert check(cursor=cursor, wait_ms=10, preview=True) == (unchanged, None)
        assert json.loads(cli("live", "--cursor", cursor, "--wait-ms", "10")) == unchanged
        words = [dict(text="Move", from_ms=0, to_ms=stamp-1),
                 dict(text=" this.", from_ms=stamp-1, to_ms=stamp)]
        send(dict(action="caption", share=True, cue=dict(cue, text=SHARED, words=words)))
        cursor, event, png = delta(check, cursor, preview=True)
        assert event["say"] == SHARED and png == pan
        live = cli("live")
        assert PRIVATE not in live and SHARED in live and json.loads(live)["cursor"] == cursor
        done = send(dict(action="finish"))
        assert PRIVATE not in done["prompt"] and not done.get("warning")
        prompt = done["prompt"]
        folder = Path(done["folder"])
        session = folder.name
        assert prompt.splitlines()[1] == f"~/data/sketches/{session}/brief.json"
        assert str(folder.parents[2]) not in prompt and (folder/"prompt.md").is_file()
        assert all(name in prompt for name in ("transcript.txt", "speech.json", "paper-001.png", "drawing.json"))
        assert SHARED not in prompt and len(prompt) < len(done["folder"]) + 260
    assert check(cursor=cursor, preview=True) == ({"active": False}, None)
    assert json.loads(cli("live")) == {"active": False}
    archive(cli, session, stamp)
    with board() as send:
        send()
        reset, png = check(cursor=cursor, preview=True)
        assert reset.get("reset") and "events" not in reset and not png
        fresh, blank = check(preview=True)
        assert fresh["cursor"] != cursor and not fresh["events"] and not blank
        assert len(send(dict(action="resume"))["strokes"]) == 2
        state, restored = check(cursor=fresh["cursor"], preview=True)
        assert [e["id"] for e in state["events"]] == ["b1", "t1"]
        assert all(e["restored"] for e in state["events"]) and restored == label
        send(dict(action="clear"))
        cursor, event, cleared = delta(check, state["cursor"], preview=True)
        assert event["clear"] == 2 and not cleared
        continued = send(dict(action="finish"))
        assert SHARED not in continued["prompt"]
    meta = json.loads(cli("latest", "--json"))
    assert meta["parent_session"] == session and not meta["has_sketch"] and "speech" not in meta["files"]
    with board() as send:
        send()
        assert send(dict(action="finish")) == {"prompt": "", "folder": ""}
    return meta["id"]


def measure(board, check, count, times):
    def timed(name, callback, *args, **kwargs):
        start = perf_counter_ns()
        value = callback(*args, **kwargs)
        times.setdefault(name, []).append(perf_counter_ns()-start)
        return value

    with board() as send:
        send()
        assert len(send(dict(action="resume"))["strokes"]) == 2
        state, last = check(preview=True)
        cursor = state["cursor"]
        assert last and state["visible"] == {"sketch": 2}
        for turn in range(count):
            view = [20 + turn % 2 * 40, 20, 1]
            send(dict(action="view", view=view, size=SIZE))
            changed, _ = timed("changed", check, cursor=cursor)
            assert changed["events"][0]["view"] == view
            assert changed["cursor"] == cursor.split(":")[0]+":"+str(turn+3)
            cursor = changed["cursor"]
            same = ({"cursor": cursor, "unchanged": True}, None)
            assert timed("unchanged", check, cursor=cursor) == same
            state, image = timed("preview_changed", check, cursor=cursor, preview=True)
            assert state == same[0] and image and image != last
            assert timed("preview_repeat", check, cursor=cursor, preview=True) == (state, image)
            last = image
        send(dict(action="discard"))
    assert check(cursor=cursor, preview=True) == ({"active": False}, None)


def run(app, home, count, starts):
    res = app/"Contents"/"Resources"
    # Exercise the same entry points used by Homebrew and an existing Codex config.
    bin_dir = home/"bin"
    bin_dir.mkdir()
    launcher = bin_dir/"grapho"
    legacy = bin_dir/"voice-sketch"
    for path in (launcher, legacy):
        path.symlink_to(res/"voice-sketch-mac")
    env = dict(HOME=str(home), PATH="/usr/bin:/bin", TMPDIR=str(home), LANG="en_US.UTF-8",
               XDG_CONFIG_HOME=str(home/"config"), XDG_DATA_HOME=str(home/"share"),
               XDG_RUNTIME_DIR=str(home/"run"), LOCAL_VOICE_DATA_DIR=str(home/"data"))

    def board():
        return channel([launcher, "--native"], env)

    def cli(*args):
        return subprocess.check_output([launcher, "sketches", *args], env=env, cwd=home,
                                       timeout=10, text=True)

    times = {"cold_handshake": []}
    for _ in range(starts):
        with agent(launcher, env) as (_, elapsed):
            times["cold_handshake"].append(elapsed)
    with agent(legacy, env) as (check, _):
        last = workflow(board, cli, check)
        measure(board, check, count, times)
        assert json.loads(cli("latest", "--json"))["id"] == last
    assert len(json.loads(cli("list", "--json"))) == 2
    assert not list((home/"data"/"sketches").glob(".draft-*"))
    print("Packaged agent checks passed. Local round trips in ms, including preview base64 decoding.")
    for key, samples in times.items():
        ordered = sorted(samples)
        p = [ordered[math.ceil(len(ordered)*percentile/100)-1]/1e6 for percentile in (50, 95, 99, 100)]
        print(f"{key} n={len(ordered)} p50={p[0]:.3f} p95={p[1]:.3f} p99={p[2]:.3f} max={p[3]:.3f}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app", type=Path, default=MAC/"build"/"Grapho.app")
    parser.add_argument("--iterations", type=int, default=200)
    parser.add_argument("--starts", type=int, default=100)
    args = parser.parse_args()
    if not __debug__ or min(args.starts, args.iterations) < 1:
        parser.error("Run without -O and choose positive iteration counts.")
    scratch = MAC.parents[1]/"work"
    scratch.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(dir=scratch, prefix="Agent QA ") as tmp:
        run(args.app.expanduser().resolve(), Path(tmp).resolve(), args.iterations, args.starts)
