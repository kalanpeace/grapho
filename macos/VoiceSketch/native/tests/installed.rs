//! Validate the installed Swift/Rust pair using a temporary, synthetic home.
use serde_json::Value;
use std::{
    env, fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

fn read(p: impl AsRef<Path>) -> Value {
    serde_json::from_slice(&fs::read(p).unwrap()).unwrap()
}

#[test]
#[ignore = "run via macos/VoiceSketch/test.sh with the compiled app"]
fn signed_app_archives() {
    let root =
        PathBuf::from(env::var_os("VOICE_SKETCH_TEST_ROOT").expect("missing synthetic home"));
    assert!(root
        .file_name()
        .unwrap()
        .to_string_lossy()
        .starts_with("native-qa."));
    let tmp = root.as_path();
    let reviewed = tmp.join("ideas/sketches/latest");
    let log = fs::read_to_string(reviewed.join("timeline.jsonl")).unwrap();
    assert!(!log.contains("Do not save") && !log.contains("Unreviewed"));
    let mut events: Vec<Value> = log
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect();
    assert_eq!(events.len(), 205);
    // Part of the circle was rubbed out, and an undo put it back.
    let cut: Vec<_> = events.drain(163..167).collect();
    let count = |action: &str| cut.iter().filter(|e| e["action"] == action).count();
    assert_eq!((count("draw"), count("erase"), count("restore")), (1, 2, 1));
    let (ink, events) = events.split_at(8);
    assert!(ink[0]["agent_batch"].is_string());
    assert!(ink[..2].iter().all(|e| e["surface"] == "sketch"
        && e["tool"] == "pen"
        && e["source"] == "agent"
        && e["agent_batch"] == ink[0]["agent_batch"]));
    assert_eq!(ink[0]["points"][1][0].as_f64(), Some(144.0));
    assert_eq!(ink[0]["points"][1][1].as_f64(), Some(164.0));
    for (e, action) in ink.iter().zip([
        "draw", "draw", "undo", "undo", "redo", "redo", "undo", "undo",
    ]) {
        assert_eq!(e["action"], action);
    }
    // Direct agent ink: real strokes in the archive, all taken back again.
    let (direct, events) = events.split_at(34);
    let count = |action: &str| direct.iter().filter(|e| e["action"] == action).count();
    assert!(direct.iter().all(|e| e["surface"] == "sketch"));
    assert_eq!(
        (count("draw"), count("undo"), count("redo"), count("move")),
        (11, 16, 5, 2)
    );
    assert!(direct[..5].iter().all(|e| e["action"] == "draw"
        && e["source"] == "agent"
        && e["agent_batch"] == direct[0]["agent_batch"]));
    assert!(direct[0]["nib"].is_string());
    let own = |e: &&Value| e["action"] == "draw" && e["source"] != "agent";
    assert_eq!(direct.iter().filter(own).count(), 1);
    // Ink placed by name on the board map, all taken back again.
    let (named, events) = events.split_at(92);
    let count = |action: &str| named.iter().filter(|e| e["action"] == action).count();
    assert_eq!((count("draw"), count("undo")), (46, 46));
    assert!(named
        .iter()
        .all(|e| e["surface"] == "sketch"
            && ["draw", "undo"].contains(&e["action"].as_str().unwrap())));
    // Two of those boxes and one stroke are the person's.
    assert_eq!(named.iter().filter(own).count(), 3);
    let (events, screen) = events.split_at(16);
    assert!(events.iter().all(|e| e["surface"] == "sketch"));
    assert!(screen.iter().all(|e| e["surface"] == "screen"));
    assert!(screen[..3]
        .iter()
        .all(|e| e["action"] == "draw" && e["source"] == "agent"));
    assert!(screen[3..6].iter().all(|e| e["action"] == "undo"));
    let screen = &screen[6..];
    assert!(screen[..5].iter().all(|e| e["agent_batch"].is_null()));
    assert_eq!(screen[0]["tool"], "pen");
    assert_eq!(screen[1]["tool"], "pen");
    assert_eq!(screen[2]["action"], "undo");
    assert_eq!(screen[3]["action"], "redo");
    assert_eq!(screen[4]["action"], "undo");
    // A line and a fourteen-part loop were drawn, then undone. Neither
    // dismissed pointer is allowed into the archive or the undo stack.
    let probes = &screen[5..35];
    assert!(probes
        .iter()
        .all(|e| e["agent_batch"].is_null() && e["source"] != "agent"));
    assert_eq!(probes[0]["tool"], "pen");
    assert_eq!(probes[1]["action"], "undo");
    assert!(probes[2..16]
        .iter()
        .all(|e| e["action"] == "draw" && e["tool"] == "pen"));
    assert!(probes[16..].iter().all(|e| e["action"] == "undo"));
    let screen = &screen[35..];
    assert!(screen[0]["agent_batch"].is_string());
    assert_eq!(screen[1]["text"], "Retry queue");
    assert!(screen[0..3].iter().all(|e| e["action"] == "draw"
        && e["source"] == "agent"
        && e["agent_batch"] == screen[0]["agent_batch"]));
    assert!(screen[3..6].iter().all(|e| e["action"] == "undo"));
    assert!(screen[6..9].iter().all(|e| e["action"] == "redo"));
    assert_eq!(screen[9]["action"], "clear");
    assert_eq!(screen[9]["reason"], "return");
    assert!(events[..4].iter().all(|e| e["agent_batch"].is_null()));
    assert!(events[4]["agent_batch"].is_string());
    assert!(events[4..8]
        .iter()
        .all(|e| e["source"] == "agent" && e["agent_batch"] == events[4]["agent_batch"]));
    assert!(events[8..12].iter().all(|e| e["action"] == "undo"));
    assert!(events[12..].iter().all(|e| e["action"] == "redo"));
    let drawing = read(reviewed.join("drawing.json"));
    assert_eq!(
        drawing["visible_ids"]["sketch"].as_array().unwrap().len(),
        8
    );
    assert_eq!(drawing["visible_ids"]["screen"], serde_json::json!([]));
    for name in ["demo", "compact", "blank", "proposal", "screen-codraw"] {
        let bytes = fs::read(tmp.join(format!("render/{name}.png"))).unwrap();
        assert!(bytes.starts_with(b"\x89PNG") && bytes.len() > 2000);
    }
    let archive = tmp.join("data/sketches");
    let latest = archive.join("latest").canonicalize().unwrap();
    let mut count = 0;
    for child in fs::read_dir(&archive).unwrap() {
        let entry = child.unwrap();
        if !entry.file_type().unwrap().is_dir() {
            continue;
        }
        let f = entry.path();
        count += 1;
        assert_eq!(entry.metadata().unwrap().mode() & 0o777, 0o700);
        let meta = read(f.join("manifest.json"));
        assert_eq!(meta["status"], "complete");
        for file in [
            "manifest.json",
            "drawing.json",
            "brief.json",
            "timeline.jsonl",
            "prompt.md",
            "paper-001.png",
            "replay.html",
        ] {
            let info = f.join(file).symlink_metadata().unwrap();
            assert!(info.is_file() && info.len() > 0 && info.mode() & 0o077 == 0);
        }
        let log = fs::read_to_string(f.join("timeline.jsonl")).unwrap();
        let rows: Vec<Value> = log
            .lines()
            .map(|s| serde_json::from_str(s).unwrap())
            .collect();
        let drawing = read(f.join("drawing.json"));
        let ids = drawing["visible_ids"]["sketch"].as_array().unwrap();
        let mut last = 0;
        for e in &rows {
            let ms = e["ms"].as_u64().unwrap();
            assert!(last <= ms && ms <= meta["duration_ms"].as_u64().unwrap());
            last = ms;
        }
        if f.canonicalize().unwrap() == latest {
            assert_eq!((rows.len(), ids.len()), (501, 501));
            let mut n = 0;
            for row in &rows {
                let mut prev = 0;
                for p in row["points"].as_array().unwrap() {
                    let t = p[2].as_u64().unwrap();
                    assert!(prev <= t && t <= row["ms"].as_u64().unwrap());
                    prev = t;
                    n += 1;
                }
            }
            assert_eq!(n, 19597);
        } else {
            assert_eq!(rows.len(), 18);
            assert_eq!(rows.iter().filter(|r| r["assisted"] == true).count(), 1);
            assert_eq!(
                rows.iter()
                    .filter_map(|r| r["action"].as_str())
                    .filter(|a| matches!(*a, "undo" | "redo" | "point"))
                    .collect::<Vec<_>>(),
                ["point", "undo", "redo", "undo"]
            );
            let boxes = drawing["events"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|e| e["type"] == "box")
                .map(|e| e["id"].as_str().unwrap())
                .collect::<Vec<_>>();
            assert_eq!(boxes, ["b1", "b2", "b3"]);
            assert!(ids.iter().all(|v| v != "a3" && v != "l1"));
            let phrase = "Edit the address here.";
            assert!(fs::read_to_string(f.join("transcript.txt"))
                .unwrap()
                .contains(phrase));
            assert!(!fs::read_to_string(f.join("prompt.md"))
                .unwrap()
                .contains(phrase));
            assert!(!fs::read_to_string(f.join("replay.html"))
                .unwrap()
                .contains("SESSION_DATA"));
        }
    }
    assert_eq!(count, 2);
    assert!(!tmp.join("run/local-voice/board.json").exists());
    let metrics = read(tmp.join("bench.json"));
    assert_eq!(metrics["moves"]["n"], 15000);
    assert_eq!(metrics["longStroke"]["n"], 4096);
    let words = read(tmp.join("spoken.json"));
    assert!(words.as_array().is_some_and(|a| !a.is_empty()
        && a.iter()
            .all(|cue| cue["text"].is_string() && cue["from_ms"].is_number())));
    let list = read(tmp.join("list.json"));
    assert_eq!(list.as_array().unwrap().len(), 2);
    let tool = read(tmp.join("mcp.json"));
    let tools = tool["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 5);
    assert_eq!(tools[3]["name"], "point_sketch");
    assert_eq!(tools[4]["name"], "draw_ink");
    assert_eq!(tools[3]["annotations"]["readOnlyHint"], false);
    for index in [0, 1, 3, 4] {
        assert_eq!(tools[index]["_meta"]["anthropic/alwaysLoad"], true);
    }
    assert_eq!(tools[2]["name"], "open_sketch");
    assert_eq!(tools[2]["inputSchema"]["additionalProperties"], false);
    assert_eq!(tools[1]["name"], "add_sketch");
    assert_eq!(
        tools[0]["inputSchema"]["properties"]["wait_ms"]["maximum"],
        10000
    );
    assert_eq!(tools[1]["inputSchema"]["properties"]["move"]["maxItems"], 2);
    assert_eq!(tools[1]["annotations"]["readOnlyHint"], false);
    assert!(voice_sketch_mac::canvas::send(&serde_json::json!({})).is_err());
    assert_eq!(tools[0]["name"], "check_sketch");
    assert_eq!(tools[0]["annotations"]["readOnlyHint"], true);
}
