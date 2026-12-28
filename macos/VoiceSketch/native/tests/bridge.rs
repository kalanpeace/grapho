//! Exercise the actual AppKit pipe and filesystem with a private, synthetic home.
use anyhow::{ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};
use std::{
    fs,
    io::{self, BufRead, BufReader, Write},
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver, RecvTimeoutError},
    thread,
    time::Duration,
};
use tempfile::TempDir;

fn draw() -> Value {
    json!({"action":"draw","tool":"box","ms":10,"points":[[1,2,5],[33,42,10]],
           "color":"#20242A","width":3,"size":[500,400]})
}

fn caption() -> Value {
    json!({"action":"caption","share":false,
          "cue":{"text":"Private.","from_ms":0,"to_ms":1,"timing":"source"}})
}

fn read_json(path: &Path) -> Result<Value> {
    Ok(serde_json::from_slice(&fs::read(path)?)?)
}

const TIMEOUT: Duration = Duration::from_secs(10);

struct Bridge {
    home: TempDir,
    child: Child,
    replies: Receiver<io::Result<String>>,
    draft: PathBuf,
    recovered: u64,
}

impl Bridge {
    fn start() -> Result<Self> {
        Self::start_in(tempfile::tempdir()?)
    }

    fn start_in(home: TempDir) -> Result<Self> {
        let mut child = Command::new(env!("CARGO_BIN_EXE_voice-sketch-mac"))
            .arg("--native")
            .env("HOME", home.path())
            .env("LOCAL_VOICE_DATA_DIR", home.path().join("data"))
            .env("LOCAL_VOICE_CONFIG_DIR", home.path().join("config"))
            .env("XDG_RUNTIME_DIR", home.path().join("runtime"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let stdout = child.stdout.take().unwrap();
        let (send, replies) = mpsc::sync_channel(1);
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                if send.send(line).is_err() {
                    break;
                }
            }
        });
        let mut board = Self {
            home,
            child,
            replies,
            draft: PathBuf::new(),
            recovered: 0,
        };
        let first = board.read()?;
        board.recovered = first["recovered"].as_u64().context("Missing count")?;
        board.draft = board.folder(&first)?;
        assert!(board
            .draft
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with(".draft-"));
        assert!(board.marker().is_file());
        Ok(board)
    }

    /// Start again on the same files.
    fn again(&mut self) -> Result<Self> {
        Self::start_in(std::mem::replace(&mut self.home, tempfile::tempdir()?))
    }
    /// Complete boards, oldest first.
    fn archives(&self) -> Result<Vec<PathBuf>> {
        let mut found = vec![];
        for item in fs::read_dir(self.sketches())? {
            let item = item?;
            if item.file_type()?.is_dir() && item.path().join("manifest.json").is_file() {
                found.push((
                    item.path().join("manifest.json").metadata()?.modified()?,
                    item.path(),
                ));
            }
        }
        found.sort();
        Ok(found.into_iter().map(|(_, path)| path).collect())
    }

    fn marker(&self) -> PathBuf {
        self.home.path().join("runtime/local-voice/board.json")
    }

    fn sketches(&self) -> PathBuf {
        self.home.path().join("data/sketches")
    }

    fn folder(&self, reply: &Value) -> Result<PathBuf> {
        let path = PathBuf::from(reply["folder"].as_str().context("Missing board folder")?);
        assert_eq!(path.parent(), Some(self.sketches().as_path()));
        assert!(path.symlink_metadata()?.is_dir());
        Ok(path)
    }

    // Ignore the optional latest symlink. Only one draft, recovery or save should exist.
    fn only_folder(&self) -> Result<PathBuf> {
        let mut folders = vec![];
        for item in fs::read_dir(self.sketches())? {
            let item = item?;
            if item.file_type()?.is_dir() {
                folders.push(item.path());
            }
        }
        assert_eq!(folders.len(), 1, "{folders:?}");
        Ok(folders.pop().unwrap())
    }

    fn recovery(&self) -> Result<PathBuf> {
        let path = self.only_folder()?;
        assert!(path
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with(".recovery-"));
        assert_eq!(path.metadata()?.permissions().mode() & 0o777, 0o700);
        assert!(!path.join("manifest.json").exists());
        Ok(path)
    }

    fn read(&self) -> Result<Value> {
        let line = self
            .replies
            .recv_timeout(TIMEOUT)
            .context("Missing native reply")??;
        Ok(serde_json::from_str(&line)?)
    }

    fn send(&mut self, message: Value) -> Result<Value> {
        writeln!(self.child.stdin.as_mut().unwrap(), "{message}")?;
        self.read()
    }

    fn ack(&mut self, message: Value) -> Result<()> {
        assert_eq!(self.send(message)?, json!({}));
        Ok(())
    }

    fn close(&mut self) -> Result<()> {
        drop(self.child.stdin.take());
        let tail = self.replies.recv_timeout(TIMEOUT);
        ensure!(
            matches!(tail, Err(RecvTimeoutError::Disconnected)),
            "Unexpected pipe tail: {tail:?}"
        );
        assert!(self.child.wait()?.success());
        assert!(!self.marker().exists());
        Ok(())
    }

    fn finish(&mut self) -> Result<(PathBuf, Value)> {
        let reply = self.send(json!({"action":"finish"}))?;
        assert!(reply.get("error").is_none(), "{reply}");
        self.close()?;
        let folder = self.folder(&reply)?;
        assert_eq!(self.only_folder()?, folder);
        assert_eq!(
            read_json(&folder.join("manifest.json"))?["status"],
            "complete"
        );
        Ok((folder, reply))
    }
}

impl Drop for Bridge {
    fn drop(&mut self) {
        // A failed assertion or timed-out read must not leave a helper running.
        if matches!(self.child.try_wait(), Ok(None)) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

#[test]
fn optional_preview_failure_still_publishes() -> Result<()> {
    let mut board = Bridge::start()?;
    board.ack(draw())?;
    board.ack(caption())?;
    fs::create_dir(board.draft.join("paper-001.png"))?;
    let (folder, reply) = board.finish()?;
    assert!(reply["warning"].is_string());
    assert!(folder.join("drawing.json").is_file());
    assert_eq!(
        fs::read_to_string(folder.join("transcript.txt"))?.trim(),
        "Private."
    );
    let text = reply["prompt"].as_str().unwrap();
    assert!(!text.contains("Private."));
    assert!(text.contains("transcript.txt") && !text.contains("paper-001.png"));
    assert!(text.lines().nth(1).unwrap().starts_with("~/data/sketches/"));
    assert!(!text.contains(board.home.path().to_str().unwrap()));
    assert!(text.contains("brief.json") && !text.contains("screen media"));
    assert!(!fs::read_to_string(folder.join("timeline.jsonl"))?.contains("Private."));
    assert_eq!(
        read_json(&folder.join("manifest.json"))?["media"],
        json!([])
    );
    Ok(())
}

#[test]
fn native_samples_preserve_fractional_and_negative_values_and_reject_truncation() -> Result<()> {
    let points: [(f64, f64, u64); 3] = [
        (-24.75, 3.015, 1),
        (0., -1000., 10500),
        (1. / 3., 1.75, 100001),
    ];
    let mut raw = vec![];
    for (x, y, ms) in points {
        raw.extend(x.to_le_bytes());
        raw.extend(y.to_le_bytes());
        raw.extend(ms.to_le_bytes());
    }
    let mut board = Bridge::start()?;
    let mut stroke = draw();
    stroke.as_object_mut().unwrap().remove("points");
    stroke["tool"] = json!("pen");
    stroke["ms"] = json!(100001);
    stroke["samples_le"] = json!(STANDARD.encode(raw));
    board.ack(stroke.clone())?;
    let row = read_json(&board.draft.join("timeline.jsonl"))?;
    assert_eq!(
        row["points"],
        json!([
            [-24.75, 3.015, 1],
            [0, -1000, 10500],
            [1. / 3., 1.75, 100001]
        ])
    );
    assert!(row.get("samples_le").is_none());
    stroke["samples_le"] = json!("AAAA");
    assert_eq!(board.send(stroke)?["fatal"], true);
    board.close()?;
    assert_eq!(read_json(&board.recovery()?.join("timeline.jsonl"))?, row);
    Ok(())
}

#[test]
fn burst_preserves_order_and_undo_targets_the_last_mark() -> Result<()> {
    let mut board = Bridge::start()?;
    let marks: Vec<_> = (0..32)
        .map(|n| {
            let mut mark = draw();
            mark["ms"] = json!(n + 10);
            mark["points"] = json!([[n, 2, n], [n + 25, 29, n + 10]]);
            mark
        })
        .collect();
    board.ack(json!({"action":"batch","marks":marks}))?;
    board.ack(json!({"action":"undo","ms":50}))?;
    let (folder, _) = board.finish()?;
    let log = fs::read_to_string(folder.join("timeline.jsonl"))?;
    let rows = log
        .lines()
        .map(serde_json::from_str::<Value>)
        .collect::<Result<Vec<_>, _>>()?;
    assert_eq!(rows.len(), 33);
    for (row, mark) in rows.iter().zip(marks) {
        assert_eq!(row["points"], mark["points"]);
    }
    assert_eq!(rows[32]["action"], "undo");
    let drawing = read_json(&folder.join("drawing.json"))?;
    assert_eq!(
        drawing["events"].as_array().unwrap().last().unwrap()["target"],
        "b32"
    );
    assert_eq!(
        drawing["visible_ids"]["sketch"].as_array().unwrap().len(),
        31
    );
    Ok(())
}

#[test]
fn voice_only_saves_speech_without_a_paper_preview() -> Result<()> {
    let mut board = Bridge::start()?;
    board.ack(caption())?;
    let (folder, reply) = board.finish()?;
    assert!(reply.get("warning").is_none());
    assert_eq!(
        read_json(&folder.join("speech.json"))?["segments"][0],
        caption()["cue"]
    );
    assert!(!folder.join("paper-001.png").exists());
    assert_eq!(
        read_json(&folder.join("manifest.json"))?["media"],
        json!([])
    );
    Ok(())
}

#[test]
fn save_error_hides_live_marker_and_allows_retry_in_place() -> Result<()> {
    let mut board = Bridge::start()?;
    board.ack(draw())?;
    // Block the atomic rename of drawing.json, then remove the obstacle for retry.
    let draft_inode = board.draft.metadata()?.ino();
    let obstacle = board.draft.join("drawing.json");
    fs::create_dir(&obstacle)?;
    let error = board.send(json!({"action":"finish"}))?;
    assert!(error["error"].is_string());
    assert!(error.get("fatal").is_none());
    assert!(!board.marker().exists());
    assert_eq!(board.only_folder()?, board.draft);
    assert!(board.draft.join("timeline.jsonl").is_file());
    assert!(!board.draft.join("manifest.json").exists());
    fs::remove_dir(obstacle)?;
    let (folder, _) = board.finish()?;
    assert_eq!(folder.metadata()?.ino(), draft_inode);
    let manifest = read_json(&folder.join("manifest.json"))?;
    assert_eq!(manifest["media"].as_array().unwrap().len(), 1);
    assert_eq!(manifest["media"][0]["file"], "paper-001.png");
    assert!(folder.join("paper-001.png").is_file());
    assert_eq!(
        read_json(&folder.join("drawing.json"))?["visible_ids"]["sketch"],
        json!(["b1"])
    );
    Ok(())
}

#[test]
fn failed_edit_closes_live_access_and_keeps_private_files() -> Result<()> {
    let mut board = Bridge::start()?;
    board.ack(draw())?;
    let log = board.draft.join("timeline.jsonl");
    fs::rename(&log, board.draft.join("old.jsonl"))?;
    fs::create_dir(log)?;
    board.ack(caption())?;
    assert_eq!(board.send(json!({"action":"undo"}))?["fatal"], true);
    board.close()?;
    let folder = board.recovery()?;
    assert_eq!(read_json(&folder.join("old.jsonl"))?["tool"], "box");
    assert_eq!(
        read_json(&folder.join("recovery-captions.json"))?,
        json!([caption()["cue"]])
    );
    Ok(())
}

#[test]
fn failed_recovery_rename_preserves_original_draft() -> Result<()> {
    let mut board = Bridge::start()?;
    board.ack(draw())?;
    // Make the synthetic parent read-only without affecting the draft itself.
    let parent = board.sketches();
    let original = parent.metadata()?.permissions();
    fs::set_permissions(&parent, fs::Permissions::from_mode(0o500))?;
    let reply = board.send(json!({"action":"invalid"}));
    fs::set_permissions(parent, original)?;
    assert_eq!(reply?["fatal"], true);
    board.close()?;
    assert_eq!(board.only_folder()?, board.draft);
    assert_eq!(
        read_json(&board.draft.join("timeline.jsonl"))?["tool"],
        "box"
    );
    Ok(())
}

#[test]
fn parent_eof_drains_unread_caption() -> Result<()> {
    let mut board = Bridge::start()?;
    fs::write(
        board.draft.join(".captions.jsonl"),
        format!("{}\n", caption()),
    )?;
    board.close()?;
    let saved = board.only_folder()?;
    assert_eq!(
        read_json(&saved.join("manifest.json"))?["status"],
        "complete"
    );
    assert_eq!(
        fs::read_to_string(saved.join("transcript.txt"))?.trim(),
        "Private."
    );
    Ok(())
}

#[test]
fn parent_loss_during_recording_keeps_unfinished_clip_private() -> Result<()> {
    let mut board = Bridge::start()?;
    board.ack(
        json!({"action":"record","surface":"screen","output":"synthetic","clip":"screen-01.mp4"}),
    )?;
    fs::write(board.draft.join("screen-01.mp4"), b"synthetic")?;
    board.close()?;
    assert_eq!(
        fs::read(board.recovery()?.join("screen-01.mp4"))?,
        b"synthetic"
    );
    Ok(())
}

#[test]
fn discard_and_empty_eof_leave_no_archive() -> Result<()> {
    for discard in [true, false] {
        let mut board = Bridge::start()?;
        if discard {
            board.ack(draw())?;
            board.ack(json!({"action":"discard"}))?;
        }
        board.close()?;
        assert_eq!(fs::read_dir(board.sketches())?.count(), 0);
    }
    Ok(())
}

#[test]
fn real_pipe_eof_after_acknowledged_stroke() -> Result<()> {
    let mut board = Bridge::start()?;
    board.ack(draw())?;
    board.close()?;
    let saved = board.only_folder()?;
    assert_eq!(
        read_json(&saved.join("manifest.json"))?["status"],
        "complete"
    );
    assert_eq!(
        read_json(&saved.join("drawing.json"))?["visible_ids"]["sketch"],
        json!(["b1"])
    );
    Ok(())
}

#[test]
fn invalid_last_mark_does_not_commit_any_of_its_batch() -> Result<()> {
    let mut board = Bridge::start()?;
    board.ack(draw())?;
    let path = board.draft.join("timeline.jsonl");
    let first = fs::read(path)?;
    let mut broken = draw();
    broken["points"] = json!([]);
    assert_eq!(
        board.send(json!({"action":"batch","marks":[draw(),broken]}))?["fatal"],
        true
    );
    board.close()?;
    assert_eq!(fs::read(board.recovery()?.join("timeline.jsonl"))?, first);
    Ok(())
}

#[test]
fn changed_journal_never_publishes_even_if_length_matches() -> Result<()> {
    let mut board = Bridge::start()?;
    board.ack(draw())?;
    let path = board.draft.join("timeline.jsonl");
    fs::rename(&path, board.draft.join("original"))?;
    fs::copy(board.draft.join("original"), &path)?;
    assert!(board.send(json!({"action":"finish"}))?["error"].is_string());
    assert!(!board.draft.join("manifest.json").exists());
    drop(board.child.stdin.take());
    assert_eq!(board.read()?["fatal"], true);
    board.close()?;
    board.recovery()?;
    Ok(())
}

#[test]
fn view_uses_shared_ids_across_surfaces_and_undo() -> Result<()> {
    let mut board = Bridge::start()?;
    let mut other = draw();
    other["surface"] = json!("screen");
    board.ack(other)?;
    board.ack(draw())?;
    board.ack(draw())?;
    board.ack(json!({"action":"undo"}))?;
    board.ack(json!({"action":"view","view":[0,0,1],"size":[500,400]}))?;
    let (folder, reply) = board.finish()?;
    let handoff = reply["prompt"].as_str().unwrap();
    assert!(handoff.contains("Ask before opening screen media."));
    assert!(handoff.contains("drawing.json") && !handoff.contains("transcript.txt"));
    let row: Value = serde_json::from_str(
        fs::read_to_string(folder.join("timeline.jsonl"))?
            .lines()
            .last()
            .unwrap(),
    )?;
    assert_eq!(row["in_view"], json!(["b2"]));
    assert_eq!(
        read_json(&folder.join("drawing.json"))?["visible_ids"]["sketch"],
        row["in_view"]
    );
    Ok(())
}

// A single pipe client must reuse its socket. Reject a change between the
// two parts of a point request without ever retrying the proposal.
#[cfg(target_os = "macos")]
#[test]
fn one_pointer_uses_the_warm_socket_and_stops_at_a_stale_revision() -> Result<()> {
    use std::os::unix::net::UnixListener;
    use std::time::Instant;

    let home = tempfile::tempdir_in("/tmp")?;
    let runtime = home.path().join("local-voice");
    fs::create_dir(&runtime)?;
    let path = runtime.join("canvas.sock");
    let listener = UnixListener::bind(&path)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    listener.set_nonblocking(true)?;
    let mut client = Command::new(env!("CARGO_BIN_EXE_voice-sketch-mac"))
        .arg("mcp")
        .env("HOME", home.path())
        .env("XDG_RUNTIME_DIR", home.path())
        .env("LOCAL_VOICE_DATA_DIR", home.path().join("data"))
        .env("LOCAL_VOICE_CONFIG_DIR", home.path().join("config"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    {
        let mut pipe = client.stdin.take().unwrap();
        writeln!(
            pipe,
            "{}",
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}})
        )?;
        writeln!(
            pipe,
            "{}",
            json!({"jsonrpc":"2.0","method":"notifications/initialized"})
        )?;
        writeln!(
            pipe,
            "{}",
            json!({"jsonrpc":"2.0","id":2,"method":"tools/call",
            "params":{"name":"point_sketch","arguments":{"request_id":"only","surface":"screen"}}})
        )?;
    }
    let start = Instant::now();
    let (peer, _) = loop {
        match listener.accept() {
            Ok(conn) => break conn,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock && start.elapsed() < TIMEOUT => {
                thread::sleep(Duration::from_millis(1))
            }
            Err(e) => return Err(e.into()),
        }
    };
    // A second connection would now fail. Keep the pathname for identity checks.
    drop(listener);
    peer.set_nonblocking(false)?;
    peer.set_read_timeout(Some(TIMEOUT))?;
    let mut io = BufReader::new(peer);
    for (expected, reply) in [
        (json!({"ready":true}), json!({"ready":true})),
        (
            json!({}),
            json!({"surface":"screen","board":"first","revision":9,"pending":false}),
        ),
        (
            json!({"board":"first","revision":9,"point_loop":"screen","request_id":"only"}),
            json!({"error":"stale revision"}),
        ),
    ] {
        let mut line = String::new();
        io.read_line(&mut line)?;
        assert_eq!(serde_json::from_str::<Value>(&line)?, expected);
        writeln!(io.get_mut(), "{reply}")?;
    }
    assert_eq!(io.read_line(&mut String::new())?, 0);
    let output = client.wait_with_output()?;
    assert!(output.status.success());
    let replies: Vec<Value> = String::from_utf8(output.stdout)?
        .lines()
        .map(serde_json::from_str)
        .collect::<serde_json::Result<_>>()?;
    assert_eq!(replies.len(), 2);
    assert_eq!(replies[1]["id"], 2);
    assert_eq!(replies[1]["result"]["isError"], true);
    assert!(replies[1]["result"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("stale revision"));
    Ok(())
}

#[test]
fn erased_marks_stay_erased_after_save_and_resume() -> Result<()> {
    let mut board = Bridge::start()?;
    for ms in [10, 20, 30] {
        let mut mark = draw();
        mark["ms"] = json!(ms);
        board.ack(mark)?;
    }
    board.ack(json!({"action":"erase","surface":"sketch","at":0,"ms":40}))?;
    board.ack(draw())?;
    board.ack(json!({"action":"undo","surface":"sketch","ms":50}))?;
    board.ack(json!({"action":"restore","surface":"sketch","at":0,"ms":60}))?;
    board.ack(json!({"action":"erase","surface":"sketch","at":1,"ms":70}))?;
    board.ack(json!({"action":"erase","surface":"sketch","at":9,"ms":80}))?;
    board.ack(json!({"action":"view","view":[0,0,1],"size":[500,400],"ms":90}))?;
    let (folder, _) = board.finish()?;
    let drawing = read_json(&folder.join("drawing.json"))?;
    assert_eq!(drawing["visible_ids"]["sketch"], json!(["b1", "b3"]));
    let log = fs::read_to_string(folder.join("timeline.jsonl"))?;
    let view: Value = serde_json::from_str(log.lines().last().unwrap())?;
    assert_eq!(view["in_view"], json!(["b3", "b1"]));
    let mut next = Bridge::start_in(std::mem::replace(&mut board.home, tempfile::tempdir()?))?;
    let strokes = next.send(json!({"action":"resume"}))?["strokes"].take();
    let lines: Vec<_> = strokes
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["restored_line"].as_i64())
        .collect();
    assert_eq!(lines, [Some(1), Some(3)]);
    Ok(())
}

#[test]
fn an_erase_needs_a_position() -> Result<()> {
    let mut board = Bridge::start()?;
    board.ack(draw())?;
    let reply = board.send(json!({"action":"erase","surface":"sketch"}))?;
    assert_eq!(reply["fatal"], true);
    board.close()?;
    board.recovery()?;
    Ok(())
}

fn rows(folder: &Path) -> Result<Vec<Value>> {
    fs::read_to_string(folder.join("timeline.jsonl"))?
        .lines()
        .map(|line| Ok(serde_json::from_str(line)?))
        .collect()
}

#[test]
fn cut_moved_and_edited_marks_survive_save_and_resume() -> Result<()> {
    let mut board = Bridge::start()?;
    let label = json!({"action":"draw","tool":"text","ms":20,"points":[[60,20,20]],"extent":[60,20,100,46],
        "text":"Cart","font_px":110,"scale":5,"color":"#20242A","width":15,"size":[500,400],"view":[0,0,0.2]});
    board.ack(json!({"action":"batch","marks":[draw(),label]}))?;
    let piece = |at: i64, x: i64| {
        json!({"action":"draw","piece":true,"smooth":false,"tool":"pen","at":at,"ms":30,"width":3,
            "points":[[x,2,5],[x+8,2,10]],"extent":[x,2,x+8,2],"color":"#20242A","size":[500,400]})
    };
    board.ack(json!({"action":"batch","marks":[
        {"action":"erase","at":0,"cut":2,"ms":30}, piece(0, 1), piece(1, 20)]}))?;
    board.ack(json!({"action":"batch","marks":[
        {"action":"move","at":1,"by":[100,50],"ms":40},{"action":"move","at":2,"by":[-10,4.5],"ms":40}]}))?;
    board.ack(json!({"action":"edit","at":2,"text":"Cart \n• Pay","soft":[1],"extent":[50,24.5,120,300],"ms":50}))?;
    // A position that no longer exists is recorded, but changes nothing.
    board.ack(json!({"action":"move","at":50,"by":[1,1],"ms":60}))?;
    let mut board = {
        let (folder, _) = board.finish()?;
        let drawing = read_json(&folder.join("drawing.json"))?;
        assert_eq!(drawing["visible_ids"]["sketch"], json!(["p1", "p2", "t1"]));
        let find = |id: &str| {
            let all = drawing["events"].as_array().unwrap();
            all.iter().find(|e| e["id"] == id).unwrap().clone()
        };
        assert_eq!(find("p2")["bounds"]["x"].as_f64(), Some(120.));
        assert_eq!(find("p2")["piece_of"], "b1");
        assert_eq!(find("t1")["text"], "Cart \n• Pay");
        assert_eq!(find("t1")["font_px"], 110);
        assert_eq!(rows(&folder)?.len(), 9);
        assert!(folder.join("paper-001.png").is_file());
        Bridge::start_in(std::mem::replace(&mut board.home, tempfile::tempdir()?))?
    };
    let reply = board.send(json!({"action":"resume"}))?;
    let strokes = reply["strokes"].as_array().unwrap();
    assert_eq!(strokes.len(), 3);
    assert_eq!(strokes[1]["points"][0][0].as_f64(), Some(120.));
    assert_eq!(strokes[1]["smooth"], false);
    let text = &strokes[2];
    assert_eq!(
        json!([
            text["text"],
            text["soft"],
            text["font_px"],
            text["scale"],
            text["extent"]
        ]),
        json!(["Cart \n• Pay", [1], 110, 5, [50, 24.5, 120, 300]])
    );
    assert_eq!(text["points"][0][1].as_f64(), Some(24.5));
    // A restored mark takes part in later edits like any other.
    board.ack(json!({"action":"erase","at":0,"ms":70}))?;
    let reply = board.send(json!({"action":"move","at":0,"by":["x",2]}))?;
    assert_eq!(reply["fatal"], true);
    Ok(())
}

#[test]
fn a_killed_worker_loses_no_acknowledged_ink_or_captions() -> Result<()> {
    let mut board = Bridge::start()?;
    board.ack(draw())?;
    board.ack(caption())?;
    board.ack(json!({"action":"move","at":0,"by":[5,5],"ms":40}))?;
    board.child.kill()?;
    board.child.wait()?;
    // The machine stopped in the middle of writing the next stroke.
    let log = board.draft.join("timeline.jsonl");
    let mut data = fs::read(&log)?;
    data.extend(br#"{"action":"draw","tool":"pen","points":[[1"#);
    fs::write(&log, &data)?;
    let (draft, mut board) = (board.draft.clone(), board.again()?);
    assert_eq!(board.recovered, 1);
    assert!(!draft.exists() && board.draft != draft);
    let saved = board.archives()?;
    assert_eq!(saved.len(), 1);
    assert_eq!(rows(&saved[0])?.len(), 2);
    assert_eq!(fs::read(saved[0].join("timeline-interrupted.jsonl"))?, data);
    let words = fs::read_to_string(saved[0].join("transcript.txt"))?;
    assert_eq!(words.trim(), "Private.");
    assert!(!saved[0].join(".speech.jsonl").exists());
    let drawing = read_json(&saved[0].join("drawing.json"))?;
    let events = drawing["events"].as_array().unwrap();
    let mark = events.iter().find(|e| e["id"] == "b1").unwrap();
    assert_eq!(mark["x"].as_f64(), Some(6.));
    let strokes = board.send(json!({"action":"resume"}))?;
    assert_eq!(strokes["strokes"].as_array().unwrap().len(), 1);
    // A second crash, right after opening it, leaves the one archive.
    board.child.kill()?;
    board.child.wait()?;
    let board = board.again()?;
    assert_eq!(board.recovered, 0);
    assert_eq!(board.archives()?, saved);
    Ok(())
}

#[test]
fn ink_from_an_interrupted_recording_is_archived_on_the_next_start() -> Result<()> {
    let mut board = Bridge::start()?;
    board.ack(draw())?;
    board.ack(json!({"action":"record","surface":"screen","clip":"screen-01.mp4"}))?;
    fs::write(board.draft.join("screen-01.mp4"), b"partial")?;
    board.close()?;
    board.recovery()?;
    let board = board.again()?;
    assert_eq!(board.recovered, 1);
    let saved = board.archives()?;
    assert_eq!(saved.len(), 1);
    assert_eq!(fs::read(saved[0].join("screen-01.mp4"))?, b"partial");
    assert_eq!(
        read_json(&saved[0].join("manifest.json"))?["has_sketch"],
        true
    );
    Ok(())
}

#[test]
fn unreadable_drafts_are_left_untouched() -> Result<()> {
    let mut board = Bridge::start()?;
    board.ack(draw())?;
    board.child.kill()?;
    board.child.wait()?;
    let (draft, log) = (board.draft.clone(), board.draft.join("timeline.jsonl"));
    fs::write(&log, "not json\n{}\n")?;
    let mut board = board.again()?;
    assert_eq!(board.recovered, 0);
    assert_eq!(fs::read_to_string(&log)?, "not json\n{}\n");
    board.ack(draw())?;
    assert!(draft.is_dir());
    Ok(())
}

#[test]
fn copying_for_an_agent_leaves_the_board_open() -> Result<()> {
    let mut board = Bridge::start()?;
    let empty = board.send(json!({"action":"copy"}))?;
    assert!(empty["error"].is_string() && empty.get("fatal").is_none());
    board.ack(draw())?;
    board.ack(caption())?;
    let first = board.send(json!({"action":"copy"}))?;
    let copy = board.folder(&first)?;
    assert!(first["prompt"].as_str().unwrap().contains("brief.json"));
    assert!(copy.join("replay.html").is_file() && copy.join("paper-001.png").is_file());
    assert!(fs::read_to_string(copy.join("transcript.txt"))?.contains("Private."));
    // The live board is the same one, and an unchanged board is not copied twice.
    assert!(board.marker().is_file() && board.draft.join("timeline.jsonl").is_file());
    assert_eq!(board.send(json!({"action":"copy"}))?, first);
    let before = fs::read(copy.join("timeline.jsonl"))?;
    board.ack(draw())?;
    let second = board.send(json!({"action":"copy"}))?;
    assert_ne!(second["folder"], first["folder"]);
    assert_eq!(fs::read(copy.join("timeline.jsonl"))?, before);
    board.ack(json!({"action":"undo","ms":50}))?;
    board.ack(json!({"action":"redo","ms":60}))?;
    let last = board.send(json!({"action":"finish"}))?;
    board.close()?;
    assert_eq!(board.archives()?.len(), 3);
    assert_eq!(rows(&board.folder(&last)?)?.len(), 4);
    // Recording cannot be copied halfway, but the board goes on.
    let mut board = board.again()?;
    board.ack(json!({"action":"record","surface":"screen","clip":"screen-01.mp4"}))?;
    assert!(board.send(json!({"action":"copy"}))?["error"].is_string());
    board.ack(json!({"action":"stop","surface":"screen"}))?;
    Ok(())
}

#[test]
fn history_opens_a_chosen_board_without_duplicates() -> Result<()> {
    let mut board = Bridge::start()?;
    board.ack(draw())?;
    let (older, _) = board.finish()?;
    let mut board = board.again()?;
    board.ack(draw())?;
    board.ack(draw())?;
    board.send(json!({"action":"finish"}))?;
    board.close()?;
    let mut board = board.again()?;
    let list = board.send(json!({"action":"history"}))?;
    let boards = list["boards"].as_array().unwrap();
    assert_eq!(boards.len(), 2);
    let id = older.file_name().unwrap().to_str().unwrap();
    assert_eq!(boards[1]["id"], id);
    assert!(boards[1]["saved"].as_u64().unwrap() > 1_000_000_000);
    for bad in ["../x", "2020-01-01_00-00-00_aa"] {
        let reply = board.send(json!({"action":"resume","board":bad}))?;
        assert!(reply["error"].is_string() && reply.get("fatal").is_none());
    }
    let reply = board.send(json!({"action":"resume","board":id}))?;
    assert_eq!(reply["board"], id);
    assert_eq!(reply["strokes"].as_array().unwrap().len(), 1);
    board.ack(json!({"action":"view","size":[500,400],"view":[4,4,1],"ms":90}))?;
    // Nothing changed, so closing returns to the same archive.
    let reply = board.send(json!({"action":"finish"}))?;
    board.close()?;
    assert_eq!(board.folder(&reply)?, older);
    assert!(reply["prompt"].as_str().unwrap().contains(id));
    assert_eq!(board.archives()?.len(), 2);
    // Any change makes a new board that names the one it continues.
    let mut board = board.again()?;
    board.send(json!({"action":"resume","board":id}))?;
    board.ack(json!({"action":"move","at":0,"by":[8,0],"ms":90}))?;
    let reply = board.send(json!({"action":"finish"}))?;
    board.close()?;
    let next = board.folder(&reply)?;
    assert_eq!(
        read_json(&next.join("manifest.json"))?["parent_session"],
        id
    );
    assert_eq!(board.archives()?.len(), 3);
    Ok(())
}

#[test]
fn a_far_mark_gets_its_own_picture_and_the_brief_has_the_words() -> Result<()> {
    let mut board = Bridge::start()?;
    let near = |i: i64| {
        json!({"action":"draw","tool":"box","ms":10+i,"points":[[60*i,2,5],[60*i+40,42,10]],
            "color":"#20242A","width":3,"size":[500,400]})
    };
    for i in 0..15 {
        board.ack(near(i))?;
    }
    board.ack(
        json!({"action":"draw","tool":"text","ms":40,"points":[[20,90,40]],"text":"Ship on Friday",
        "extent":[20,90,160,116],"font_px":22,"color":"#20242A","width":3,"size":[500,400]}),
    )?;
    // A changed label that was erased leaves none of its words behind.
    board.ack(
        json!({"action":"draw","tool":"text","ms":41,"points":[[20,140,41]],"text":"First",
        "extent":[20,140,160,166],"font_px":22,"color":"#20242A","width":3,"size":[500,400]}),
    )?;
    board.ack(
        json!({"action":"edit","at":16,"text":"Gone words","extent":[20,140,160,166],"ms":42}),
    )?;
    board.ack(json!({"action":"erase","at":16,"ms":43}))?;
    // Drawn far below and undone, then one that stays.
    let far = json!({"action":"draw","tool":"pen","ms":50,"points":[[10,7000,45],[300,7050,50]],
        "color":"#20242A","width":3,"size":[500,400]});
    board.ack(far.clone())?;
    board.ack(json!({"action":"undo","surface":"sketch","ms":60}))?;
    board.ack(far)?;
    let (folder, reply) = board.finish()?;
    let brief = read_json(&folder.join("brief.json"))?;
    assert_eq!(brief["labels"][0]["text"], "Ship on Friday");
    assert_eq!(brief["undone"], 2);
    assert!(!brief.to_string().contains("Gone words"));
    let events = brief["events"].as_array().unwrap();
    assert!(events.len() <= 12 && events.iter().all(|e| e["hidden"] != true));
    let manifest = read_json(&folder.join("manifest.json"))?;
    let files: Vec<_> = manifest["media"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["file"].as_str().unwrap())
        .collect();
    assert_eq!(files, ["paper-001.png", "paper-002.png"]);
    assert_ne!(
        fs::read(folder.join("paper-001.png"))?,
        fs::read(folder.join("paper-002.png"))?
    );
    let prompt = reply["prompt"].as_str().unwrap();
    assert!(prompt.contains("paper-002.png shows the whole paper"));
    Ok(())
}

#[test]
fn a_page_name_follows_the_page_without_copying_it() -> Result<()> {
    let name = |board: &mut Bridge| -> Result<Value> {
        let list = board.send(json!({"action":"history"}))?;
        Ok(list["boards"][0]["name"].clone())
    };
    // An empty page leaves nothing behind, named or not.
    let mut board = Bridge::start()?;
    board.ack(json!({"action":"name","name":"Plan"}))?;
    board.send(json!({"action":"finish"}))?;
    board.close()?;
    assert_eq!(board.archives()?.len(), 0);
    // A bad name is refused and the board goes on.
    let mut board = board.again()?;
    for bad in ["a\nb".to_string(), "x".repeat(5000)] {
        let reply = board.send(json!({"action":"name","name":bad}))?;
        assert!(reply["refused"].is_string() && reply.get("error").is_none());
    }
    board.ack(json!({"action":"name","name":" Checkout "}))?;
    board.ack(draw())?;
    let copy = board.send(json!({"action":"copy"}))?;
    let copy = board.folder(&copy)?;
    assert_eq!(fs::read_to_string(copy.join("name.txt"))?, "Checkout\n");
    board.ack(draw())?;
    // The list is sorted by time, so the two saves need different ones.
    thread::sleep(Duration::from_millis(30));
    board.send(json!({"action":"finish"}))?;
    board.close()?;
    assert_eq!(board.archives()?.len(), 2);
    // Renaming a saved page changes that page only and makes no new copy.
    let mut board = board.again()?;
    assert_eq!(name(&mut board)?, "Checkout");
    assert_eq!(board.send(json!({"action":"resume"}))?["name"], "Checkout");
    board.ack(json!({"action":"name","name":"Payments"}))?;
    board.send(json!({"action":"finish"}))?;
    board.close()?;
    assert_eq!(board.archives()?.len(), 2);
    assert_eq!(fs::read_to_string(copy.join("name.txt"))?, "Checkout\n");
    // A crash right after renaming keeps the new name.
    let mut board = board.again()?;
    assert_eq!(name(&mut board)?, "Payments");
    board.send(json!({"action":"resume"}))?;
    board.ack(json!({"action":"name","name":"Refunds"}))?;
    board.child.kill()?;
    board.child.wait()?;
    let mut board = board.again()?;
    assert_eq!(name(&mut board)?, "Refunds");
    // An empty name takes it away.
    board.send(json!({"action":"resume"}))?;
    board.ack(json!({"action":"name","name":""}))?;
    board.send(json!({"action":"finish"}))?;
    board.close()?;
    let mut board = board.again()?;
    assert_eq!(name(&mut board)?, Value::Null);
    assert!(board
        .send(json!({"action":"resume"}))?
        .get("name")
        .is_none());
    assert_eq!(board.archives()?.len(), 2);
    Ok(())
}

#[test]
fn opening_a_saved_board_keeps_what_the_page_already_had() -> Result<()> {
    let screen = json!({"action":"draw","tool":"box","surface":"screen","points":[[1,2,0],[30,40,8]],
        "extent":[1,2,30,40],"size":[500,400],"view":[0,0,1],"color":"#20242A","width":3,"ms":8});
    for before in [caption(), screen] {
        for last in ["finish", "copy"] {
            let mut board = Bridge::start()?;
            board.ack(draw())?;
            let (old, _) = board.finish()?;
            let mut board = board.again()?;
            board.ack(before.clone())?;
            board.send(json!({"action":"resume"}))?;
            let reply = board.send(json!({"action":last}))?;
            let saved = board.folder(&reply)?;
            assert_ne!(saved, old);
            if before["action"] == "caption" {
                assert!(fs::read_to_string(saved.join("transcript.txt"))?.contains("Private."));
            } else {
                let kept = rows(&saved)?;
                assert!(kept.iter().any(|row| row["surface"] == "screen"));
            }
        }
    }
    Ok(())
}
