//! One Rust process owns one Mac board. Never expose private captions in the
//! live log. An unfinished draft is retained on errors, including parent loss.
use crate::{paths, render};
use anyhow::{anyhow, ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use chrono::{DateTime, Local, SecondsFormat};
use serde_json::{json, Value as V};
use std::{
    borrow::Cow,
    fs::{self, OpenOptions},
    io::{self, BufRead, BufReader, Seek, SeekFrom, Write},
    os::unix::fs::{symlink, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::mpsc,
    time::Duration,
};

fn safe<T>(result: paths::Res<T>) -> Result<T> {
    result.map_err(anyhow::Error::msg)
}
fn write_file(dir: &Path, file: &str, bytes: &[u8]) -> Result<()> {
    safe(paths::atomic(&dir.join(file), bytes))
}
fn write_data(dir: &Path, file: &str, data: &V) -> Result<()> {
    safe(paths::json_file(&dir.join(file), data))
}
fn printable(ms: i64) -> String {
    format!("{:02}:{:02}.{:03}", ms / 60000, (ms / 1000) % 60, ms % 1000)
}

fn coordinate(x: f64) -> Result<V> {
    ensure!(x.is_finite() && x.abs() <= 1.0e12, "Invalid coordinates");
    Ok(if x.fract() == 0.0 {
        json!(x as i64)
    } else {
        json!(x)
    })
}

// Expand packed samples straight into the journal buffer. A long stroke never
// needs a second tree of heap-allocated JSON arrays while the board is open.
fn write_row(out: &mut Vec<u8>, event: &mut V) -> Result<()> {
    let row = event.as_object_mut().context("Invalid mark")?;
    let packed = row.remove("samples_le");
    let mark = matches!(event["action"].as_str(), Some("draw" | "point"));
    if mark {
        ensure!(
            matches!(
                event["tool"].as_str(),
                Some("pen" | "arrow" | "box" | "text" | "laser" | "pin")
            ),
            "Invalid drawing tool"
        );
    }
    if let Some(s) = packed {
        let bytes = s.as_str().context("Missing points")?.as_bytes();
        ensure!(
            mark && event.get("points").is_none() && !bytes.is_empty() && bytes.len() % 32 == 0,
            "Invalid point data"
        );
        serde_json::to_writer(&mut *out, &*event)?;
        out.pop(); // close the object after streaming the points
        out.extend_from_slice(b",\"points\":[");
        // Each sample takes exactly 32 base64 bytes. Decode 128 at a time.
        let mut decoded = [0u8; 3072];
        for (block, chunk) in bytes.chunks(4096).enumerate() {
            let n = STANDARD.decode_slice(chunk, &mut decoded)?;
            ensure!(n % 24 == 0, "Broken sample");
            for (i, p) in decoded[..n].as_chunks::<24>().0.iter().enumerate() {
                let x = coordinate(f64::from_le_bytes(p[..8].try_into().unwrap()))?;
                let y = coordinate(f64::from_le_bytes(p[8..16].try_into().unwrap()))?;
                let t = i64::from_le_bytes(p[16..].try_into().unwrap());
                ensure!(t >= 0, "Negative timestamp");
                if i > 0 || block > 0 {
                    out.push(b',');
                }
                serde_json::to_writer(&mut *out, &(x, y, t))?;
            }
        }
        out.extend_from_slice(b"]}");
    } else {
        if mark {
            let points = event["points"].as_array().context("Expected points")?;
            ensure!(
                !points.is_empty()
                    && points
                        .iter()
                        .all(|p| p.as_array().is_some_and(|v| v.len() == 3)
                            && p[0].is_number()
                            && p[1].is_number()
                            && p[2].as_f64().is_some_and(|v| v >= 0.0)),
                "Invalid point data"
            );
        }
        serde_json::to_writer(&mut *out, &*event)?;
    }
    out.push(b'\n');
    Ok(())
}

// Only the viewport index stays resident. The reader follows complete rows
// in the journal independently and the board materializes the replay at Finish.
struct Mark {
    id: String,
    extent: Option<[f64; 4]>,
}

#[derive(PartialEq, Eq)]
struct Journal {
    device: u64,
    inode: u64,
    bytes: u64,
    changed: (i64, i64),
}
impl Journal {
    fn inspect(file: &fs::File) -> Result<Self> {
        let m = file.metadata()?;
        ensure!(m.is_file(), "Expected regular log");
        Ok(Self {
            device: m.dev(),
            inode: m.ino(),
            bytes: m.len(),
            changed: (m.ctime(), m.ctime_nsec()),
        })
    }
}

#[derive(Default)]
pub(crate) struct Paper {
    pub(crate) shown: Vec<usize>,
    undone: Vec<usize>,
    erased: Vec<usize>,
}
impl Paper {
    fn target(&self, row: &V) -> Option<usize> {
        if row["surface"] != "sketch" {
            return None;
        }
        crate::evidence::changed(&self.shown, row)
    }
    pub(crate) fn apply(&mut self, row: &V, idx: usize) {
        if row["surface"] != "sketch" {
            return;
        }
        match row["action"].as_str() {
            Some("draw") => {
                crate::evidence::place(&mut self.shown, idx, row);
                self.undone.clear();
            }
            Some("undo") => {
                if let Some(i) = self.shown.pop() {
                    self.undone.push(i)
                }
            }
            Some("redo") => {
                if let Some(i) = self.undone.pop() {
                    self.shown.push(i)
                }
            }
            Some("erase") => {
                crate::evidence::erase(&mut self.shown, &mut self.erased, row);
            }
            Some("restore") => {
                crate::evidence::restore(&mut self.shown, &mut self.erased, row);
            }
            Some("clear") => {
                self.shown.clear();
                self.undone.clear();
                self.erased.clear();
            }
            _ => {}
        }
    }
}

/// Visible paper marks in order, with later moves and label edits applied.
pub(crate) fn visible(rows: &[V]) -> Vec<(usize, Cow<'_, V>)> {
    let mut paper = Paper::default();
    let mut marks: std::collections::HashMap<usize, V> = Default::default();
    for (i, row) in rows.iter().enumerate() {
        if let Some(k) = paper.target(row) {
            let mark = marks.entry(k).or_insert_with(|| rows[k].clone());
            crate::evidence::amend(mark, row);
        }
        paper.apply(row, i);
    }
    paper
        .shown
        .into_iter()
        .map(|i| match marks.remove(&i) {
            Some(mark) => (i, Cow::Owned(mark)),
            None => (i, Cow::Borrowed(&rows[i])),
        })
        .collect()
}

struct Board {
    path: PathBuf,
    identity: V,
    created: DateTime<Local>,
    start: f64,
    history: Vec<Option<Mark>>,
    journal: Option<Journal>,
    counts: std::collections::HashMap<char, usize>,
    recording: bool,
    paper: Paper,
    captions: Vec<V>,
    parent: Option<String>,
    offset: u64,
    bad: u64,
    sealed: bool,
    complete: bool,
    /// Changes by the user. Restored marks and moving the view do not count.
    changes: usize,
    saved: Option<Saved>,
}

/// An archive that already holds this board, until the next change.
struct Saved {
    reply: V,
    changes: usize,
    captions: usize,
}

const SPEECH: &str = ".speech.jsonl";
/// The page name the person chose. It is kept beside the drawing, not in the
/// timeline, so renaming a saved page never makes a second copy of it.
const NAME: &str = "name.txt";

fn page_name(dir: &Path) -> Option<String> {
    let text = paths::string(&dir.join(NAME))?;
    let name = text.trim();
    (!name.is_empty()).then(|| name.to_owned())
}
fn write_name(dir: &Path, name: Option<&str>) -> Result<()> {
    if page_name(dir).as_deref() == name {
        return Ok(());
    }
    if let Some(name) = name {
        return write_file(dir, NAME, format!("{name}\n").as_bytes());
    }
    match fs::remove_file(dir.join(NAME)) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}

/// The text copied for an agent. It has no spoken content. prompt.md beside
/// the brief retains the detailed commands and media index.
fn handoff(folder: &Path, voice: bool, paper: bool, far: bool, screen: bool) -> String {
    let brief = folder.join("brief.json");
    let reference = brief
        .strip_prefix(paths::home())
        .map(|relative| Path::new("~").join(relative))
        .unwrap_or(brief);
    let mut text = format!(
        "Read my Grapho sketch on this Mac.\n{}",
        reference.display()
    );
    text.push_str(match (voice, paper) {
        (true, true) => "\nMatch transcript.txt to paper-001.png. Use speech.json for timing.",
        (true, false) => "\nRead transcript.txt. Use speech.json for timing.",
        (false, true) => "\nSee paper-001.png for the drawing.",
        (false, false) => "",
    });
    if far {
        text.push_str("\nSome marks are far from the rest. paper-002.png shows the whole paper.");
    }
    if screen {
        text.push_str("\nAsk before opening screen media.");
    }
    text.push_str("\nUse drawing.json for corrections. Ask if my intent is unclear.");
    text
}

/// The same reply as saving, for a board that is already in the archive.
fn archived(folder: &Path) -> Result<V> {
    let meta = paths::read(&folder.join("manifest.json")).context("Missing manifest")?;
    let media = |test: fn(&str) -> bool| {
        let rows = meta["media"].as_array();
        rows.is_some_and(|m| m.iter().any(|row| row["file"].as_str().is_some_and(test)))
    };
    let screen = media(|name| name.starts_with("screen-"))
        || paths::string(&folder.join("timeline.jsonl"))
            .is_some_and(|log| log.contains("\"surface\":\"screen\""));
    let prompt = handoff(
        folder,
        meta["files"]["speech"].is_string(),
        media(|name| name == "paper-001.png"),
        media(|name| name == "paper-002.png"),
        screen,
    );
    Ok(json!({"folder":folder,"prompt":prompt}))
}

fn suffix(name: &str) -> Option<&str> {
    name.strip_prefix(".draft-")
        .or_else(|| name.strip_prefix(".recovery-"))
}

/// Append one private caption. Readers never open this file.
fn note_cue(dir: &Path, cue: &V) -> Result<()> {
    let mut line = serde_json::to_vec(cue)?;
    line.push(b'\n');
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(dir.join(SPEECH))?;
    Ok(file.write_all(&line)?)
}

impl Board {
    fn new() -> Result<Self> {
        safe(paths::mkdir(&paths::sketches()))?;
        let created = Local::now();
        let name = format!(".draft-{}", safe(paths::nonce())?);
        let path = paths::sketches().join(&name);
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new().mode(0o700).create(&path)?;
        let start = paths::monotonic();
        let pid = std::process::id();
        let identity = json!({"pid":pid,"name":name,"start":start,"ticks":paths::ticks(pid).context("Cannot identify board owner")?});
        safe(paths::json_file(&paths::marker(true), &identity))?;
        Ok(Self {
            path,
            identity,
            created,
            start,
            history: Vec::new(),
            paper: Paper::default(),
            journal: None,
            counts: Default::default(),
            recording: false,
            captions: vec![],
            parent: None,
            offset: 0,
            bad: 0,
            sealed: false,
            complete: false,
            changes: 0,
            saved: None,
        })
    }

    /// Rebuild a board left behind by a crash from its own files. A line cut
    /// off in the middle of a write is kept aside, never repaired.
    fn adopt(path: PathBuf) -> Result<Self> {
        let meta = path.symlink_metadata()?;
        ensure!(meta.is_dir() && meta.uid() == paths::uid(), "Not a board");
        let name = path.file_name().and_then(|s| s.to_str());
        let name = name.and_then(suffix).context("Not a board")?;
        let mut board = Self {
            identity: json!({"name":format!(".draft-{name}")}),
            created: meta.created().or_else(|_| meta.modified())?.into(),
            start: paths::monotonic(),
            history: Vec::new(),
            paper: Paper::default(),
            journal: None,
            counts: Default::default(),
            recording: false,
            captions: vec![],
            parent: None,
            offset: 0,
            bad: 0,
            sealed: false,
            complete: false,
            changes: 0,
            saved: None,
            path,
        };
        let log = board.path.join("timeline.jsonl");
        if log.symlink_metadata().is_ok() {
            let mut data = Vec::new();
            io::Read::read_to_end(&mut paths::owned(&log)?, &mut data)?;
            let whole = data.iter().rposition(|&b| b == b'\n').map_or(0, |n| n + 1);
            let mut last = 0;
            for line in data[..whole].split(|&b| b == b'\n') {
                if line.is_empty() {
                    continue;
                }
                let row: V = serde_json::from_slice(line)?;
                last = last.max(row["ms"].as_i64().unwrap_or(0));
                if let Some(parent) = row["parent"].as_str() {
                    board.parent = Some(parent.to_owned());
                }
                if row["action"] == "caption" {
                    board.captions.push(row["cue"].clone());
                }
                board.track(&row);
            }
            if whole < data.len() {
                write_file(&board.path, "timeline-interrupted.jsonl", &data)?;
                write_file(&board.path, "timeline.jsonl", &data[..whole])?;
            }
            board.journal = Some(Journal::inspect(&paths::owned(&log)?)?);
            board.start -= last as f64 / 1000.;
        }
        // Private captions are complete here. The log only has shared ones.
        if let Ok(file) = paths::owned(&board.path.join(SPEECH)) {
            board.captions = BufReader::new(file)
                .lines()
                .map_while(|line| serde_json::from_str(&line.ok()?).ok())
                .collect();
            let inbox = board.path.join(".captions.jsonl");
            board.offset = inbox.metadata().map_or(0, |m| m.len());
        } else if let Some(V::Array(cues)) = paths::read(&board.path.join("recovery-captions.json"))
        {
            board.captions = cues;
        }
        // Nothing can still be recording. Keep whatever part of it was saved.
        board.recording = false;
        Ok(board)
    }

    /// Put a board left by a crash in the archive, with the usual files.
    fn rescue(path: &Path) -> Result<String> {
        let mut board = Self::adopt(path.to_owned())?;
        let empty = board.changes == 0 && board.captions.is_empty();
        if let Some(parent) = board.parent.as_ref().filter(|_| empty) {
            let reply = archived(&paths::sketches().join(parent)).ok();
            board.saved = reply.map(|reply| Saved {
                reply,
                changes: 0,
                captions: 0,
            });
        }
        ensure!(
            !empty || board.identity["name"].as_str() == path.file_name().and_then(|n| n.to_str()),
            "Nothing to restore"
        );
        let draft = paths::sketches().join(board.identity["name"].as_str().unwrap());
        if draft != path {
            ensure!(!draft.exists(), "Board already present");
            fs::rename(path, &draft)?;
        }
        let saved = Self {
            path: draft.clone(),
            ..board
        }
        .publish();
        if saved.is_err() && draft != path && draft.exists() {
            let _ = fs::rename(&draft, path);
        }
        let folder = saved?["folder"].as_str().unwrap_or_default().to_owned();
        // An opened board without changes was never at risk.
        Ok(if empty { String::new() } else { folder })
    }

    /// The caller owns the only board, so every other draft was interrupted.
    fn rescue_all() -> usize {
        let busy = [true, false].map(|own| paths::live(own).map(|(path, _)| path));
        let Ok(dir) = fs::read_dir(paths::sketches()) else {
            return 0;
        };
        dir.flatten()
            .filter(|e| e.file_name().to_str().and_then(suffix).is_some())
            .map(|e| e.path())
            .filter(|path| !busy.iter().flatten().any(|other| other == path))
            .filter(|path| Self::rescue(path).is_ok_and(|folder| !folder.is_empty()))
            .count()
    }

    fn unchanged(&self) -> Option<&Saved> {
        self.saved.as_ref().filter(|s| {
            s.changes == self.changes
                && s.captions == self.captions.len()
                && s.reply["folder"]
                    .as_str()
                    .is_some_and(|f| Path::new(f).is_dir())
        })
    }

    /// Give an archive that already holds this drawing its latest name.
    fn name_archive(&self, saved: &Saved) -> Result<()> {
        let folder = saved.reply["folder"].as_str().context("Missing folder")?;
        write_name(Path::new(folder), page_name(&self.path).as_deref())
    }

    /// Archive the board as it is now and keep drawing on it. The archive is a
    /// separate copy, so an agent never reads a board that is still changing.
    fn copy(&mut self) -> Result<V> {
        self.drain()?;
        ensure!(!self.recording, "Stop recording before copying this board.");
        if let Some(saved) = self.unchanged() {
            self.name_archive(saved)?;
            return Ok(saved.reply.clone());
        }
        ensure!(
            self.changes > 0 || !self.captions.is_empty(),
            "Draw something before copying this board."
        );
        let history = self.read_history()?;
        let name = format!(".draft-{}", safe(paths::nonce())?);
        let path = paths::sketches().join(&name);
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new().mode(0o700).create(&path)?;
        let mut files: Vec<_> = history.iter().filter_map(|r| r["clip"].as_str()).collect();
        files.push(NAME);
        if self.journal.is_some() {
            files.push("timeline.jsonl");
        }
        let copied = (|| {
            for file in files {
                let from = self.path.join(file);
                if from.symlink_metadata().is_ok_and(|m| m.is_file()) {
                    fs::copy(&from, path.join(file))?;
                }
            }
            for cue in &self.captions {
                note_cue(&path, cue)?;
            }
            let mut twin = Self::adopt(path.clone())?;
            twin.created = self.created;
            twin.start = self.start;
            twin.bad = self.bad;
            // Publish this version even if nothing was added to its parent.
            twin.saved = None;
            twin.publish()
        })();
        if copied.is_err() && path.exists() {
            let _ = fs::remove_dir_all(&path);
        }
        let reply = copied?;
        self.saved = Some(Saved {
            reply: reply.clone(),
            changes: self.changes,
            captions: self.captions.len(),
        });
        Ok(reply)
    }
    fn ms(&self) -> i64 {
        ((paths::monotonic() - self.start) * 1000.).round().max(0.) as i64
    }
    fn release(&mut self) {
        let marker = paths::marker(true);
        if paths::read(&marker).as_ref() == Some(&self.identity) {
            let _ = fs::remove_file(&marker);
        }
        self.sealed = true;
    }
    fn prepare(&self, event: &mut V) -> Result<()> {
        ensure!(event.is_object(), "Invalid mark");
        if event.get("surface").is_none() {
            event["surface"] = json!("sketch");
        }
        ensure!(
            matches!(event["surface"].as_str(), Some("sketch" | "screen")),
            "Invalid surface"
        );
        if event.get("ms").is_none() {
            event["ms"] = json!(self.ms());
        }
        ensure!(event["ms"].as_i64().is_some_and(|x| x >= 0), "Invalid time");
        if event["action"] == "record" {
            let file = event["clip"].as_str().context("Missing clip")?;
            ensure!(
                Path::new(file).file_name().and_then(|s| s.to_str()) == Some(file)
                    && file.ends_with(".mp4"),
                "Invalid screen clip"
            );
        }
        Ok(())
    }

    fn log(&mut self, mut event: V) -> Result<()> {
        self.append(std::slice::from_mut(&mut event))
    }

    // Serialize and validate the entire batch before writing any of it.
    fn append(&mut self, events: &mut [V]) -> Result<()> {
        let hint = events
            .iter()
            .filter_map(|v| v["samples_le"].as_str())
            .map(str::len)
            .sum::<usize>();
        let mut data = Vec::with_capacity(hint + hint / 3 + events.len() * 256);
        for event in events.iter_mut() {
            self.prepare(event)?;
            write_row(&mut data, event)?;
        }
        let mut writer = OpenOptions::new()
            .create_new(self.journal.is_none())
            .append(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(self.path.join("timeline.jsonl"))?;
        let before = Journal::inspect(&writer)?;
        ensure!(
            self.journal.as_ref().is_none_or(|last| *last == before),
            "Drawing log changed"
        );
        writer.write_all(&data)?;
        let after = Journal::inspect(&writer)?;
        ensure!(
            after.bytes == before.bytes + data.len() as u64,
            "Unexpected log length"
        );
        self.journal = Some(after);
        for event in events.iter() {
            self.track(event);
        }
        Ok(())
    }
    /// Follow one journal row. Rebuilding from the file takes the same path.
    fn track(&mut self, event: &V) {
        if event["action"] != "view"
            && event["action"] != "caption"
            && event["restored_line"].is_null()
        {
            self.changes += 1;
        }
        if let Some(Some(mark)) = self.paper.target(event).map(|i| &mut self.history[i]) {
            if event["action"] == "move" || mark.id.starts_with('t') {
                let mut row = json!({"tool":"text","extent":mark.extent});
                crate::evidence::amend(&mut row, event);
                mark.extent = serde_json::from_value(row["extent"].take()).ok();
            }
        }
        self.paper.apply(event, self.history.len());
        let mut mark = None;
        match event["action"].as_str() {
            Some("record") => self.recording = true,
            Some("stop") => self.recording = false,
            Some(action @ ("point" | "draw")) => {
                let tool = if action == "point" {
                    "laser"
                } else {
                    event["tool"].as_str().unwrap_or_default()
                };
                let prefix = crate::evidence::mark_prefix(tool);
                let count = self.counts.entry(prefix).or_default();
                *count += 1;
                if action == "draw" && event["surface"] == "sketch" {
                    let e = &event["extent"];
                    let extent = (|| {
                        Some([
                            e[0].as_f64()?,
                            e[1].as_f64()?,
                            e[2].as_f64()?,
                            e[3].as_f64()?,
                        ])
                    })();
                    mark = Some(Mark {
                        id: format!("{prefix}{count}"),
                        extent,
                    });
                }
            }
            _ => {}
        }
        self.history.push(mark);
    }
    fn read_history(&self) -> Result<Vec<V>> {
        let Some(expected) = &self.journal else {
            return Ok(Vec::new());
        };
        let file = paths::owned(&self.path.join("timeline.jsonl"))?;
        ensure!(Journal::inspect(&file)? == *expected, "Drawing log changed");
        let mut reader = BufReader::new(file);
        let mut rows = Vec::with_capacity(self.history.len());
        let mut line = Vec::new();
        while reader.read_until(b'\n', &mut line)? != 0 {
            ensure!(line.ends_with(b"\n"), "Unfinished drawing");
            rows.push(serde_json::from_slice(&line)?);
            line.clear();
        }
        ensure!(
            rows.len() == self.history.len() && Journal::inspect(reader.get_ref())? == *expected,
            "Drawing log changed"
        );
        Ok(rows)
    }
    fn cue(&mut self, cue: V, share: bool) -> Result<()> {
        ensure!(
            cue["text"].as_str().is_some_and(|s| !s.trim().is_empty())
                && cue["from_ms"]
                    .as_i64()
                    .is_some_and(|x| x >= 0 && Some(x) <= cue["to_ms"].as_i64()),
            "Invalid caption"
        );
        // Keep every phrase on disk at once, outside the shared live log.
        note_cue(&self.path, &cue)?;
        self.captions.push(cue);
        if share {
            self.log(json!({"action":"caption","cue":self.captions.last(),"cue_id":format!("c{}",self.captions.len())}))?;
        }
        Ok(())
    }
    fn drain(&mut self) -> Result<()> {
        let file = match paths::owned(&self.path.join(".captions.jsonl")) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e.into()),
        };
        let mut source = BufReader::new(file);
        source.seek(SeekFrom::Start(self.offset))?;
        let mut line = Vec::new();
        loop {
            line.clear();
            if source.read_until(b'\n', &mut line)? == 0 || !line.ends_with(b"\n") {
                break;
            }
            self.offset += line.len() as u64;
            let v = serde_json::from_slice::<V>(&line).unwrap_or_default();
            let c = &v["cue"];
            if line.len() <= 16384
                && matches!(c["timing"].as_str(), Some("source" | "arrival"))
                && c.get("from_ms").is_some()
                && c.get("to_ms").is_some()
            {
                if let Ok(cue) = crate::reader::validate_caption(c, self.ms() + 100) {
                    if !cue.is_null() {
                        self.cue(cue, v["share"] == true)?;
                        continue;
                    }
                }
            }
            self.bad += 1;
        }
        Ok(())
    }
    fn resume(&mut self, board: &V) -> Result<V> {
        ensure!(
            self.parent.is_none() && self.paper.shown.is_empty(),
            "Start on an empty board."
        );
        let previous = match board.as_str() {
            Some(id) => {
                let known = paths::saved_papers().find(|(_, m)| m["id"] == id);
                known.context("That board is no longer saved here.")?.0
            }
            None => paths::latest_paper().context("No saved paper yet.")?,
        };
        let mut old = Vec::new();
        for line in BufReader::new(paths::owned(&previous.join("timeline.jsonl"))?).lines() {
            old.push(serde_json::from_str::<V>(&line?)?);
        }
        let shown = visible(&old);
        ensure!(!shown.is_empty(), "No sketch to resume");
        self.parent = previous
            .file_name()
            .and_then(|s| s.to_str())
            .map(str::to_string);
        // Words, Screen ink or a clip already here are in no archive yet.
        let unused = self.changes == 0 && self.captions.is_empty();
        let now = self.ms();
        let mut restored = Vec::with_capacity(shown.len());
        for (i, row) in &shown {
            let mut mark = json!({"action":"draw","surface":"sketch","ms":now,"restored_line":i+1});
            for k in [
                "tool",
                "width",
                "color",
                "size",
                "extent",
                "view",
                "text",
                "font_px",
                "soft",
                "scale",
                "source",
                "agent_batch",
                "smooth",
                "nib",
                "marker",
            ] {
                if let Some(value) = row.get(k) {
                    mark[k] = value.clone();
                }
            }
            mark["points"] = V::Array(
                row["points"]
                    .as_array()
                    .context("Malformed stroke")?
                    .iter()
                    .map(|p| json!([p[0], p[1], now]))
                    .collect(),
            );
            restored.push(mark);
        }
        if let Some(name) = page_name(&previous) {
            write_name(&self.path, Some(&name))?;
        }
        // Survives a crash, so recovery knows which board this continues.
        restored[0]["parent"] = json!(self.parent);
        self.append(&mut restored)?;
        self.saved = archived(&previous)
            .ok()
            .filter(|_| unused)
            .map(|reply| Saved {
                reply,
                changes: self.changes,
                captions: self.captions.len(),
            });
        let mut reply = json!({"board":self.parent});
        if let Some(name) = page_name(&self.path) {
            reply["name"] = json!(name);
        }
        reply["strokes"] = V::Array(restored);
        Ok(reply)
    }

    fn view(&mut self, mut row: V) -> Result<()> {
        let v = &row["view"];
        let (x, y, z) = (
            v[0].as_f64().context("Bad view")?,
            v[1].as_f64().context("Bad view")?,
            v[2].as_f64().context("Bad zoom")?,
        );
        ensure!(z > 0., "Invalid zoom");
        let right = x + row["size"][0].as_f64().context("Bad width")? / z;
        let bottom = y + row["size"][1].as_f64().context("Bad height")? / z;
        let mut visible = Vec::new();
        for &index in self.paper.shown.iter().rev() {
            let Some(mark) = &self.history[index] else {
                continue;
            };
            if let Some([a, b, c, d]) = mark.extent {
                if a > right || b > bottom || c < x || d < y {
                    continue;
                }
            }
            visible.push(json!(mark.id));
            if visible.len() == 6 {
                break;
            }
        }
        row["in_view"] = V::Array(visible);
        self.log(row)
    }
    fn interrupted_capture(&self) -> bool {
        self.recording
    }
    fn recover(&mut self) {
        if self.complete {
            return;
        }
        self.release();
        let suffix = self.identity["name"]
            .as_str()
            .unwrap()
            .trim_start_matches(".draft-");
        let to = paths::sketches().join(format!(".recovery-{suffix}"));
        if !to.exists() && fs::rename(&self.path, &to).is_ok() {
            self.path = to;
        }
        if !self.captions.is_empty() {
            let _ = write_data(&self.path, "recovery-captions.json", &json!(self.captions));
        }
        self.complete = true;
    }
    fn discard(&mut self) -> Result<V> {
        self.release();
        ensure!(
            self.path.file_name().and_then(|p| p.to_str()) == self.identity["name"].as_str(),
            "Draft changed"
        );
        fs::remove_dir_all(&self.path)?;
        self.complete = true;
        Ok(json!({}))
    }
    fn publish(&mut self) -> Result<V> {
        self.release();
        self.drain()?;
        ensure!(
            !self.interrupted_capture(),
            "Unfinished capture retained for recovery"
        );
        if let Some(saved) = self.unchanged() {
            // Already in the archive. Looking at a board adds no duplicate.
            self.name_archive(saved)?;
            let reply = saved.reply.clone();
            self.discard()?;
            return Ok(reply);
        }
        if self.history.is_empty() && self.captions.is_empty() {
            if self.path.read_dir()?.any(|e| {
                e.is_ok_and(|f| {
                    f.file_name() != ".captions.jsonl"
                        && f.file_name() != SPEECH
                        && f.file_name() != NAME
                        && f.file_name() != "timeline.jsonl"
                        && f.file_name() != "current.json"
                })
            }) {
                self.recover();
                return Ok(
                    json!({"folder":"","prompt":"","warning":"A partial recording was retained for recovery."}),
                );
            }
            self.discard()?;
            return Ok(json!({"folder":"","prompt":""}));
        }
        self.captions
            .sort_by_key(|v| v["from_ms"].as_i64().unwrap_or(0));
        let transcript = self
            .captions
            .iter()
            .filter_map(|v| v["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let has_voice = !self.captions.is_empty();
        let speech = json!({"clock":"board_open","timestamps":"external","segments":self.captions});
        if has_voice {
            write_data(&self.path, "speech.json", &speech)?;
        }
        if self.history.is_empty() {
            write_file(&self.path, "timeline.jsonl", b"")?;
        }
        let name = format!(
            "{}{}",
            self.created.format("%Y-%m-%d_%H-%M-%S_"),
            self.identity["name"]
                .as_str()
                .unwrap()
                .trim_start_matches(".draft-")
        );
        let final_dir = paths::sketches().join(&name);
        let history = self.read_history()?;
        let duration = history
            .iter()
            .filter_map(|e| e["ms"].as_i64())
            .chain(self.captions.iter().filter_map(|e| e["to_ms"].as_i64()))
            .max()
            .unwrap_or(0)
            .max(self.ms());
        let mut media = Vec::new();
        let mut reply = json!({});
        let clock = if has_voice {
            "Milliseconds from board open. Caption times are supplied or marked arrival."
        } else {
            "Milliseconds from board open. External speech is not recorded."
        };
        let strokes: Vec<_> = visible(&history).into_iter().map(|(_, v)| v).collect();
        // True when marks far from the rest got a picture of their own.
        let render_paper = || -> Result<bool> {
            const SIZE: (u32, u32) = (1600, 1000);
            // Finish can be retried in the same folder.
            let wide = self.path.join("paper-002.png");
            if wide.exists() {
                fs::remove_file(&wide)?;
            }
            let near = render::main_view(&strokes, SIZE)?;
            if near.is_some() {
                write_file(
                    &self.path,
                    "paper-002.png",
                    &render::paper(&strokes, SIZE, None)?,
                )?;
            }
            let main = render::paper(&strokes, SIZE, near)
                .and_then(|bytes| write_file(&self.path, "paper-001.png", &bytes));
            if main.is_err() && near.is_some() {
                fs::remove_file(&wide)?;
            }
            main.map(|()| near.is_some())
        };
        let (program, image) = std::thread::scope(|scope| -> Result<_> {
            let task = if strokes.is_empty() {
                None
            } else {
                std::thread::Builder::new()
                    .name("Grapho paper".into())
                    .spawn_scoped(scope, render_paper)
                    .ok()
            };
            let mut program = crate::evidence::program(&history, &speech, &transcript);
            program["clock"] = json!(clock);
            if let Some(p) = &self.parent {
                program["parent_session"] = json!(p);
            }
            let brief = crate::evidence::brief(&program, &name);
            write_data(&self.path, "brief.json", &brief)?;
            write_data(&self.path, "drawing.json", &program)?;
            write_file(
                &self.path,
                "transcript.txt",
                format!("{}\n", transcript.trim()).as_bytes(),
            )?;
            let image = match task {
                Some(job) => job
                    .join()
                    .unwrap_or_else(|_| Err(anyhow!("Paper renderer stopped"))),
                None if !strokes.is_empty() => render_paper(),
                None => Ok(false),
            };
            Ok((program, image))
        })?;
        if !strokes.is_empty() {
            match image {
                Ok(far) => {
                    media.push(json!({"ms":duration,"file":"paper-001.png","label":if far {
                        "main drawing, without marks far from it"
                    } else {
                        "final paper"
                    }}));
                    if far {
                        media.push(
                            json!({"ms":duration,"file":"paper-002.png","label":"whole paper"}),
                        )
                    }
                }
                Err(_) => {
                    reply["warning"] =
                        json!("Paper preview unavailable. Original marks are preserved.")
                }
            }
        }
        for (i, row) in history.iter().enumerate() {
            if let Some(clip) = row["clip"].as_str() {
                if paths::owned(&self.path.join(clip))
                    .and_then(|f| f.metadata())
                    .is_ok_and(|m| m.len() > 0)
                {
                    let end = history[i + 1..]
                        .iter()
                        .find(|e| e["action"] == "stop")
                        .and_then(|e| e["ms"].as_i64())
                        .unwrap_or(duration);
                    media.push(
                        json!({"ms":row["ms"],"end_ms":end,"file":clip,"label":"screen recording"}),
                    );
                }
            }
        }
        media.sort_by_key(|x| x["ms"].as_i64());
        let mut meta = json!({"schema":"local-voice/session/1","id":name,"status":"complete","parent_session":self.parent,
            "has_sketch":!self.paper.shown.is_empty(),"created":self.created.to_rfc3339_opts(SecondsFormat::Millis,false),
            "duration_ms":duration,"timebase":"milliseconds_from_board_open","speech_timing":if has_voice{"external"}else{"unavailable"},
            "files":{"brief":"brief.json","drawing":"drawing.json","prompt":"prompt.md","transcript":"transcript.txt","samples":"timeline.jsonl"},
            "media":media});
        if has_voice {
            meta["files"]["speech"] = json!("speech.json");
        }
        if self.bad != 0 {
            meta["invalid_captions"] = json!(self.bad);
        }
        let mut lines = vec![
            "Start with the visual overview on this computer".to_owned(),
            final_dir.join("brief.json").display().to_string(),
            "Full timing, shapes and edits".into(),
            final_dir.join("drawing.json").display().to_string(),
            clock.to_string(),
        ];
        if has_voice {
            lines.push(format!("For recent speech and edits run grapho sketches {name} --focus. Add a quoted phrase for an earlier request. Use --notation for the full timeline."));
            lines.push(format!("speech.json contains timed captions. To find a phrase run grapho sketches {name} --find 'your phrase'."));
        } else {
            lines.push(format!(
                "For a compact timeline run grapho sketches {name} --notation."
            ));
        }
        if history.iter().any(|e| e["surface"] == "screen") {
            lines.push(format!("Check with me before reading any screen media. For local detail use grapho sketches {name} --crop MARK_ID. For motion try --frames MARK_ID, then --burst MARK_ID."));
        }
        if let Some(ref prior) = self.parent {
            lines.push(format!(
                "Continued from {prior}. Earlier speech stays in that session."
            ));
        }
        lines.push(
            "timeline.jsonl contains each drawing, undo, redo and clear in order.".to_owned(),
        );
        for f in &media {
            lines.push(format!(
                "{}  {} ({})",
                printable(f["ms"].as_i64().unwrap_or(0)),
                f["file"].as_str().unwrap_or(""),
                f["label"].as_str().unwrap_or("")
            ));
        }
        let prompt = lines.join("\n");
        let data = Replay {
            events: &program["events"],
            raw: &history,
            frames: &media,
            duration: duration.max(1),
            created: &meta["created"],
            transcript: &transcript,
        };
        let page = include_str!("../../../../app/sketch_replay.html").replace(
            "SESSION_DATA",
            &serde_json::to_string(&data)?.replace('<', "\\u003c"),
        );
        if write_file(&self.path, "replay.html", page.as_bytes()).is_ok() {
            meta["files"]["replay"] = json!("replay.html");
        }
        write_file(&self.path, "prompt.md", format!("{prompt}\n").as_bytes())?;
        for flag in [".captions.jsonl", SPEECH, "current.json"] {
            if let Err(e) = fs::remove_file(self.path.join(flag)) {
                if e.kind() != io::ErrorKind::NotFound {
                    return Err(e.into());
                }
            }
        }
        write_data(&self.path, "manifest.json", &meta)?;
        ensure!(!final_dir.exists(), "This session already exists");
        fs::rename(&self.path, &final_dir)?;
        self.complete = true;
        let link = paths::sketches().join("latest");
        if !link.exists() || link.is_symlink() {
            let tmp = paths::sketches().join(format!(".link-{name}"));
            if symlink(&name, &tmp).is_ok() {
                let _ = fs::rename(tmp, link);
            }
        }
        reply["folder"] = json!(final_dir);
        let paper = media.iter().any(|row| row["file"] == "paper-001.png");
        let far = media.iter().any(|row| row["file"] == "paper-002.png");
        let screen = history.iter().any(|event| event["surface"] == "screen")
            || media.iter().any(|row| {
                let file = row["file"].as_str();
                file.is_some_and(|name| name.starts_with("screen-"))
            });
        reply["prompt"] = json!(handoff(&final_dir, has_voice, paper, far, screen));
        Ok(reply)
    }

    fn command(&mut self, mut msg: V) -> Result<V> {
        let op = msg["action"].as_str().context("Missing action")?;
        ensure!(
            !self.sealed || matches!(op, "finish" | "discard" | "ping"),
            "Retry saving or discard this board."
        );
        match op {
            "finish" => return self.publish(),
            "discard" => return self.discard(),
            "resume" => return self.resume(&msg["board"]),
            "copy" => return self.copy(),
            "name" => {
                let name = msg["name"].as_str().context("Missing name")?.trim();
                ensure!(
                    name.len() <= 4096 && !name.chars().any(char::is_control),
                    "Invalid page name"
                );
                write_name(&self.path, Some(name).filter(|n| !n.is_empty()))?;
            }
            "history" => {
                let recent: Vec<_> = paths::saved_papers()
                    .take(12)
                    .map(|(path, m)| {
                        let seconds = path
                            .join("manifest.json")
                            .metadata()
                            .and_then(|m| m.modified())
                            .ok()
                            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                            .map(|t| t.as_secs());
                        json!({"id":m["id"],"saved":seconds,"name":page_name(&path),"paper":path.join("paper-001.png")})
                    })
                    .collect();
                return Ok(json!({"boards":recent,"parent":self.parent}));
            }
            "batch" => {
                let marks = msg["marks"].as_array_mut().context("Invalid mark batch")?;
                let n = marks.len();
                ensure!(
                    (1..=256).contains(&n)
                        && marks.iter().all(|x| match x["action"].as_str() {
                            Some("draw" | "point") => true,
                            // Publish a cut and its remaining pieces in one append.
                            Some("erase" | "restore") => x["at"].is_u64(),
                            Some("move") => {
                                x["at"].is_u64() && crate::evidence::valid_change(x)
                            }
                            _ => false,
                        }),
                    "Invalid mark batch"
                );
                self.append(marks)?;
            }
            "caption" => {
                let shared = msg["share"] == true;
                self.cue(msg["cue"].take(), shared)?;
            }
            "view" => self.view(msg)?,
            "erase" | "restore" => {
                ensure!(msg["at"].is_u64(), "Invalid mark position");
                self.log(msg)?
            }
            "move" | "edit" => {
                ensure!(
                    msg["at"].is_u64() && crate::evidence::valid_change(&msg),
                    "Invalid mark change"
                );
                self.log(msg)?
            }
            "draw" | "undo" | "redo" | "point" | "clear" | "record" | "stop" => self.log(msg)?,
            "ping" => {}
            _ => return Err(anyhow!("Unknown board operation")),
        }
        Ok(json!({}))
    }
}
#[derive(serde::Serialize)]
struct Replay<'a> {
    events: &'a V,
    raw: &'a [V],
    frames: &'a [V],
    duration: i64,
    created: &'a V,
    transcript: &'a str,
}

fn respond(v: &V) -> Result<()> {
    let mut buf = serde_json::to_vec(v)?;
    buf.push(b'\n');
    let mut out = io::stdout().lock();
    out.write_all(&buf)?;
    out.flush()?;
    Ok(())
}
fn exchange(board: &mut Board, recovered: usize) -> Result<()> {
    respond(
        &json!({"folder":board.path,"start":board.start,"runtime":paths::runtime(),"recovered":recovered}),
    )?;
    // Input is blocking. The writer still needs to service an external
    // caption pipe while no marks are arriving, including a final partial line.
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::spawn(move || {
        for line in io::stdin().lock().lines() {
            if tx.send(line).is_err() {
                return;
            }
        }
    });
    while !board.complete {
        let raw = match rx.recv_timeout(Duration::from_millis(180)) {
            Ok(data) => data?,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if !board.sealed {
                    board.drain()?;
                }
                continue;
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                if board.interrupted_capture() {
                    board.recover();
                } else {
                    board.publish()?;
                }
                break;
            }
        };
        let v: V = serde_json::from_str(&raw)?;
        drop(raw);
        let op = v["action"].as_str().unwrap_or_default().to_string();
        let before = board.history.len();
        if !board.sealed {
            board.drain()?;
        }
        match board.command(v) {
            Ok(result) => respond(&result)?,
            Err(e) if op == "finish" && board.sealed && !board.complete => {
                respond(
                    &json!({"error":format!("Could not save this board. Check available space and retry Finish. {e}")}),
                )?;
            }
            Err(e) if op == "copy" => respond(&json!({"error":e.to_string()}))?,
            // Not an error for the app. A page change may already be waiting behind it.
            Err(e) if op == "name" => respond(&json!({"refused":e.to_string()}))?,
            Err(e) if op == "resume" && before == board.history.len() => {
                respond(&json!({"error":e.to_string()}))?
            }
            Err(e) => return Err(e),
        }
    }
    Ok(())
}
pub fn serve() -> Result<()> {
    let _lock = match paths::lock() {
        Ok(f) => f,
        Err(e) => return respond(&json!({"error":e})),
    };
    let recovered = Board::rescue_all();
    let mut board = Board::new()?;
    if let Err(error) = exchange(&mut board, recovered) {
        if !board.complete
            && error
                .downcast_ref::<io::Error>()
                .is_some_and(|e| e.kind() == io::ErrorKind::BrokenPipe)
            && !board.interrupted_capture()
            && board.publish().is_ok()
        {
            return Ok(());
        }
        board.recover();
        let _ = respond(
            &json!({"fatal":true,"error":format!("The local board stopped. Recovery folder {}. {error}",board.path.display())}),
        );
    }
    Ok(())
}
