//! One writer per board. The append-only event log is authoritative.
//! Render checkpoint copies on one worker, outside the input callback.
use crate::{
    evidence,
    paths::{self, atomic, err, json_file, monotonic, owned, read, Res},
    reader, render,
};
use chrono::{DateTime, Local};
use serde_json::{json, Value as V};
use std::{
    fs::{self, File, OpenOptions},
    io::{BufRead, BufReader, Read, Seek, SeekFrom, Write},
    os::unix::fs::{symlink, OpenOptionsExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc::{self, SyncSender},
    thread::{self, JoinHandle},
};

pub fn preference(mode: Option<&str>) -> Res<String> {
    let p = paths::config().join("sketch-handoff");
    let valid = |s: &str| matches!(s, "short" | "off" | "full");
    if let Some(m) = mode {
        if !valid(m) {
            return Err("Choose short, off or full.".into());
        }
        paths::mkdir(&paths::config())?;
        atomic(&p, format!("{m}\n").as_bytes())?;
        return Ok(m.into());
    }
    if p.symlink_metadata()
        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
    {
        return Ok("short".into());
    }
    let value = paths::string(&p).unwrap_or_default();
    Ok(if valid(value.trim()) {
        value.trim()
    } else {
        "off"
    }
    .into())
}
// Preserve the legacy checkout command. A packaged board must always refer
// to Grapho even when a different application owns the old command name.
fn launcher() -> &'static str {
    if std::env::current_exe()
        .is_ok_and(|p| p.file_name().is_some_and(|name| name == "grapho-panel"))
    {
        "grapho"
    } else {
        "voice-sketch"
    }
}
pub struct Saved {
    pub id: Option<String>,
    pub prompt: String,
}
impl Saved {
    pub fn copy_text(&self) -> Option<(String, &'static str)> {
        let Some(id) = &self.id else {
            return (!self.prompt.is_empty()).then(|| (self.prompt.clone(), "Dictation copied."));
        };
        match preference(None).ok()?.as_str() {
            "short" => Some((
                format!(
                    "Check `{} sketches {id} --focus`. Ask before reading screen media.",
                    launcher()
                ),
                "Sketch command copied.",
            )),
            "full" => Some((self.prompt.clone(), "Full notes copied.")),
            _ => None,
        }
    }
    pub fn clipboard(&self) -> &'static str {
        let Some((text, notice)) = self.copy_text() else {
            return if self.id.is_some() {
                "Sketch saved. Clipboard unchanged."
            } else {
                "No speech or drawings recorded."
            };
        };
        let mut cmd = Command::new("timeout");
        cmd.args([
            "-k",
            "1",
            "4",
            "wl-copy",
            "--type",
            "text/plain;charset=utf-8",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
        if let Ok(mut proc) = cmd.spawn() {
            let wrote = proc
                .stdin
                .take()
                .is_some_and(|mut f| f.write_all(text.as_bytes()).is_ok());
            if proc.wait().is_ok_and(|s| s.success()) && wrote {
                return notice;
            }
        }
        "Clipboard unavailable."
    }
}

struct Snapshot {
    file: String,
    label: String,
    size: (i32, i32),
    ms: i64,
    bytes: u64,
}
fn frames(path: PathBuf) -> (SyncSender<Snapshot>, JoinHandle<Vec<V>>) {
    let (tx, rx) = mpsc::sync_channel::<Snapshot>(3);
    let worker = thread::spawn(move || {
        let mut frames = Vec::new();
        let mut events = Vec::new();
        let mut from = 0;
        for job in rx {
            let Ok(mut f) = owned(&path.join("timeline.jsonl")) else {
                continue;
            };
            if f.seek(SeekFrom::Start(from)).is_err() {
                continue;
            }
            let lines = BufReader::new(f.take(job.bytes - from)).lines();
            let Ok(new) = lines
                .map(|s| serde_json::from_str::<V>(&s.map_err(err)?).map_err(|e| e.to_string()))
                .collect::<Res<Vec<_>>>()
            else {
                continue;
            };
            events.extend(new);
            from = job.bytes;
            if let Ok((png, view)) = render::checkpoint(&events, job.size.0, job.size.1) {
                if atomic(&path.join(&job.file), &png).is_ok() {
                    frames.push(json!({"ms":job.ms,"file":job.file,"label":job.label,"view":view}))
                }
            }
        }
        frames
    });
    (tx, worker)
}

pub struct Session {
    pub path: PathBuf,
    pub standalone: bool,
    pub events: Vec<V>,
    pub frames: Vec<V>,
    pub start: f64,
    pub duration: Option<i64>,
    pub parent: Option<String>,
    name: String,
    created: DateTime<Local>,
    identity: V,
    log: File,
    size: u64,
    ink: evidence::Ink,
    captions: Vec<V>,
    offset: u64,
    invalid: usize,
    tx: Option<SyncSender<Snapshot>>,
    worker: Option<JoinHandle<Vec<V>>>,
    queued: usize,
    revision: u64,
    saved_revision: u64,
    closed: bool,
}
impl Session {
    pub fn new(start: Option<f64>) -> Res<Self> {
        let standalone = start.is_none();
        let start = start.unwrap_or_else(monotonic);
        let created = Local::now()
            - chrono::Duration::milliseconds(((monotonic() - start) * 1000.0).round() as i64);
        paths::mkdir(&paths::sketches())?;
        paths::mkdir(&paths::runtime())?;
        let suffix = paths::nonce()?;
        let path = paths::sketches().join(format!(".draft-{suffix}"));
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&path)
            .map_err(err)?;
        let name = format!("{}_{suffix}", created.format("%Y-%m-%d_%H-%M-%S"));
        let log = OpenOptions::new()
            .append(true)
            .create_new(true)
            .mode(0o600)
            .open(path.join("timeline.jsonl"))
            .map_err(err)?;
        let pid = std::process::id();
        let identity = json!({"pid":pid,"name":path.file_name().unwrap().to_string_lossy(),"start":start,"ticks":paths::ticks(pid).ok_or("Cannot verify local process")?});
        json_file(&paths::marker(standalone), &identity)?;
        let (tx, worker) = frames(path.clone());
        Ok(Self {
            start,
            standalone,
            created,
            path,
            name,
            log,
            identity,
            events: vec![],
            frames: vec![],
            captions: vec![],
            size: 0,
            ink: evidence::Ink::new(),
            duration: None,
            parent: None,
            offset: 0,
            invalid: 0,
            tx: Some(tx),
            worker: Some(worker),
            queued: 0,
            revision: 0,
            saved_revision: 0,
            closed: false,
        })
    }
    pub fn ms(&self) -> i64 {
        self.duration.unwrap_or_else(|| {
            ((monotonic() - self.start) * 1000.)
                .round_ties_even()
                .max(0.) as i64
        })
    }
    pub fn push(&mut self, e: V) -> Res<Option<String>> {
        self.append(e, true)
    }
    fn append(&mut self, mut e: V, publish: bool) -> Res<Option<String>> {
        if !e.is_object()
            || !matches!(e["surface"].as_str(), Some("sketch" | "screen"))
            || !e["action"].is_string()
        {
            return Err("Invalid drawing event".into());
        }
        if e["ms"].as_i64().is_none() {
            e["ms"] = json!(self.ms());
        }
        let mut buf = serde_json::to_vec(&e).map_err(|e| e.to_string())?;
        buf.push(b'\n');
        self.log.write_all(&buf).map_err(err)?;
        self.size += buf.len() as u64;
        if e["surface"] == "sketch"
            && matches!(
                e["action"].as_str(),
                Some("draw" | "undo" | "redo" | "erase" | "restore" | "clear")
            )
        {
            self.revision += 1;
        }
        let step = self.ink.append(&e);
        let id = step["id"].as_str().map(String::from);
        self.events.push(e);
        if publish {
            // If the snapshot write fails, readers reconstruct from the complete log.
            let _ = json_file(
                &self.path.join("current.json"),
                &reader::snapshot(&self.ink, self.size),
            );
        }
        Ok(id)
    }
    pub fn paper(&mut self, label: &str, size: (i32, i32)) {
        if self.saved_revision == self.revision
            || self.ink.visible_counts()["sketch"].as_u64().unwrap_or(0) == 0
        {
            return;
        }
        let last = label == "last sketch";
        if !last && self.queued + self.frames.len() >= 80 {
            return;
        }
        if let Some(tx) = &self.tx {
            let job = Snapshot {
                file: format!("paper-{:03}.png", self.queued + 1),
                bytes: self.size,
                ms: self.ms(),
                label: label.into(),
                size,
            };
            if if last {
                tx.send(job).is_ok()
            } else {
                tx.try_send(job).is_ok()
            } {
                self.queued += 1;
                self.saved_revision = self.revision;
            }
        }
    }
    pub fn captions(&mut self) -> Res<()> {
        if !self.standalone {
            return Ok(());
        }
        let mut f = match owned(&self.path.join(".captions.jsonl")) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(err(e)),
        };
        f.seek(SeekFrom::Start(self.offset)).map_err(err)?;
        let mut input = BufReader::new(f);
        loop {
            let mut line = vec![];
            let n = input
                .by_ref()
                .take(16385)
                .read_until(b'\n', &mut line)
                .map_err(err)?;
            if n == 0 {
                break;
            }
            if line.last() != Some(&b'\n') {
                if n < 16385 {
                    break;
                }
                self.invalid += 1;
                self.offset += (n + input.skip_until(b'\n').map_err(err)?) as u64;
                continue;
            }
            self.offset += n as u64;
            let row: V = serde_json::from_slice(&line).unwrap_or_default();
            let Ok(mut cue) = reader::validate_caption(&row["cue"], self.ms()) else {
                self.invalid += 1;
                continue;
            };
            if n > 16384
                || cue.is_null()
                || !matches!(row["cue"]["timing"].as_str(), Some("arrival" | "source"))
            {
                self.invalid += 1;
                continue;
            }
            cue["timing"] = row["cue"]["timing"].clone();
            self.captions.push(cue);
            if row["share"] == true {
                self.push(json!({"action":"caption","surface":"sketch","cue":self.captions.last(),"cue_id":format!("c{}",self.captions.len())}))?;
            }
        }
        Ok(())
    }
    pub fn resume(&mut self, previous: &Path) -> Res<()> {
        if self.parent.is_some()
            || self.ink.visible_counts()["sketch"].as_u64().unwrap_or(0) > 0
            || previous.parent() != Some(paths::sketches().as_path())
            || previous.is_symlink()
        {
            return Err("Cannot resume this paper.".into());
        }
        let f = owned(&previous.join("timeline.jsonl")).map_err(err)?;
        let (mut visible, mut undone, mut erased) = (Vec::new(), Vec::new(), Vec::new());
        for (i, line) in BufReader::new(f).lines().enumerate() {
            let e: V = serde_json::from_str(&line.map_err(err)?).map_err(|e| e.to_string())?;
            if e["surface"] != "sketch" {
                continue;
            }
            match e["action"].as_str() {
                Some("draw") => {
                    visible.push((i + 1, e));
                    undone.clear()
                }
                Some("undo") => {
                    if let Some(v) = visible.pop() {
                        undone.push(v)
                    }
                }
                Some("redo") => {
                    if let Some(v) = undone.pop() {
                        visible.push(v)
                    }
                }
                Some("erase") => {
                    evidence::erase(&mut visible, &mut erased, &e);
                }
                Some("restore") => {
                    evidence::restore(&mut visible, &mut erased, &e);
                }
                Some("clear") => {
                    visible.clear();
                    undone.clear();
                    erased.clear()
                }
                _ => {}
            }
        }
        if visible.is_empty() {
            return Err("No visible paper.".into());
        }
        self.parent = Some(previous.file_name().unwrap().to_string_lossy().into_owned());
        let stamp = self.ms();
        let len = visible.len();
        for (j, (line, e)) in visible.into_iter().enumerate() {
            let mut out =
                json!({"ms":stamp,"surface":"sketch","action":"draw","restored_line":line});
            for key in [
                "tool", "width", "color", "size", "extent", "view", "text", "font_px",
            ] {
                if let Some(v) = e.get(key) {
                    out[key] = v.clone();
                }
            }
            let pts = e["points"]
                .as_array()
                .filter(|p| !p.is_empty())
                .ok_or("No points in previous drawing")?;
            out["points"] = V::Array(pts.iter().map(|p| json!([p[0], p[1], stamp])).collect());
            self.append(out, j + 1 == len)?;
        }
        Ok(())
    }
    fn release(&mut self) {
        let mark = paths::marker(self.standalone);
        // ASR and the panel exchange this marker as JSON. Identity is the unique
        // draft and process, independent of floating-point clock round trips.
        if read(&mark).is_some_and(|m| {
            ["name", "pid", "ticks"]
                .iter()
                .all(|k| m[*k] == self.identity[*k])
        }) {
            let _ = fs::remove_file(mark);
        }
        self.tx.take();
        if let Some(handle) = self.worker.take() {
            if let Ok(v) = handle.join() {
                self.frames.extend(v);
            }
        }
    }
    pub fn cancel(&mut self) {
        self.release();
        // Only the private, newly-created draft may be discarded on explicit cancel.
        if !self.closed
            && self
                .path
                .file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with(".draft-"))
        {
            let _ = fs::remove_dir_all(&self.path);
            self.closed = true;
        }
    }
    pub fn finish(&mut self) -> Res<Saved> {
        self.duration = Some(self.ms());
        self.release();
        self.captions()?;
        if self.events.is_empty() && self.captions.is_empty() {
            let text = paths::string(&self.path.join("transcript.txt")).unwrap_or_default();
            self.cancel();
            return Ok(Saved {
                id: None,
                prompt: text,
            });
        }
        self.log.sync_data().map_err(err)?;
        let mut speech = read(&self.path.join("speech.json")).unwrap_or_default();
        let external = !self.captions.is_empty();
        if external {
            self.captions
                .sort_by_key(|c| c["from_ms"].as_i64().unwrap_or(0));
            speech = json!({"clock":"board_open","timestamps":"external","segments":self.captions});
            json_file(&self.path.join("speech.json"), &speech)?;
        }
        let transcript = paths::string(&self.path.join("transcript.txt")).unwrap_or_else(|| {
            speech["segments"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|e| e["text"].as_str())
                .collect::<Vec<_>>()
                .join(if external { "\n" } else { " " })
        });
        let transcript = transcript.trim();
        let mut program = std::mem::replace(&mut self.ink, evidence::Ink::new()).finish(
            &self.events,
            &speech,
            transcript,
        );
        if external {
            program["clock"] =
                json!("Milliseconds from board open. Caption times are supplied or marked arrival.")
        } else if self.standalone {
            program["clock"] =
                json!("Milliseconds from board open. External speech is not recorded.")
        }
        if let Some(parent) = &self.parent {
            program["parent_session"] = json!(parent)
        }
        let dest = paths::sketches().join(&self.name);
        let write = |name: &str, buf: &[u8]| atomic(&self.path.join(name), buf);
        json_file(
            &self.path.join("brief.json"),
            &evidence::brief(&program, &self.name),
        )?;
        json_file(&self.path.join("drawing.json"), &program)?;
        write("transcript.txt", format!("{transcript}\n").as_bytes())?;
        let mut prompt = if external {
            String::new()
        } else {
            transcript.to_owned()
        };
        let drawing = dest.join("drawing.json");
        prompt.push_str(&format!("\n\nOverview on this computer\n{}\nFull timing, shapes and edits\n{}\n{}\nRun {} sketches {} --focus for the recent timeline. Use --notation for all marks and edits.",dest.join("brief.json").display(),drawing.display(),program["clock"].as_str().unwrap_or(""),launcher(),self.name));
        if self.events.iter().any(|e| e["surface"] == "screen") {
            prompt.push_str("\nAsk before reading screen media. Use --crop MARK_ID for a small detail or --frames MARK_ID and --burst MARK_ID for motion.")
        }
        prompt.push_str("\ntimeline.jsonl contains the original drawing and edit order.");
        if let Some(p) = &self.parent {
            prompt.push_str(&format!(
                "\nContinued from {p}. Earlier speech remains in that session."
            ))
        }
        let mut media = Vec::new();
        let exists = |name: &str| {
            self.path
                .join(name)
                .symlink_metadata()
                .is_ok_and(|m| m.is_file() && m.len() > 0)
        };
        for (i, e) in self.events.iter().enumerate() {
            if let Some(file) = e["clip"].as_str().filter(|f| exists(f)) {
                let end = self.events[i + 1..]
                    .iter()
                    .find(|j| j["action"] == "stop")
                    .and_then(|j| j["ms"].as_i64())
                    .unwrap_or_else(|| self.ms());
                media.push(
                    json!({"file":file,"label":"screen recording","ms":e["ms"],"end_ms":end}),
                );
            }
        }
        media.extend(
            self.frames
                .iter()
                .filter(|f| f["file"].as_str().is_some_and(&exists))
                .cloned(),
        );
        media.sort_by_key(|e| e["ms"].as_i64());
        let mut files = json!({"brief":"brief.json","drawing":"drawing.json","prompt":"prompt.md","transcript":"transcript.txt","samples":"timeline.jsonl","replay":"replay.html"});
        if !speech.is_null() {
            files["speech"] = json!("speech.json")
        }
        let created = self
            .created
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, false);
        let mut info = json!({"schema":"local-voice/session/1","id":self.name,"status":"complete","parent_session":self.parent,
       "has_sketch":program["visible_ids"]["sketch"].as_array().is_some_and(|v|!v.is_empty()),
       "created":created,"duration_ms":self.ms(),
       "timebase":if self.standalone{"milliseconds_from_board_open"}else{"milliseconds_from_dictation_start"},
       "speech_timing":if external{"external"}else if !speech.is_null(){"estimated"}else{"unavailable"},
       "files":files,"media":media});
        if self.invalid > 0 {
            info["invalid_captions"] = json!(self.invalid)
        }
        // Serialize by reference. No duplicate retained history in the UI.
        #[derive(serde::Serialize)]
        struct Replay<'a> {
            events: &'a V,
            raw: &'a [V],
            frames: &'a [V],
            duration: i64,
            created: &'a str,
            transcript: &'a str,
        }
        let duration = program["events"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|e| e["end_ms"].as_i64())
            .max()
            .unwrap_or(1)
            .max(self.ms())
            .max(1);
        let payload = serde_json::to_string(&Replay {
            events: &program["events"],
            raw: &self.events,
            frames: &media,
            duration,
            created: &created,
            transcript,
        })
        .map_err(|e| e.to_string())?
        .replace('<', "\\u003c");
        let page =
            include_str!("../../../app/sketch_replay.html").replace("SESSION_DATA", &payload);
        write("replay.html", page.as_bytes())?;
        write("prompt.md", format!("{}\n", prompt.trim()).as_bytes())?;
        for flag in [
            "screen-requested",
            "stop",
            "current.json",
            ".captions.jsonl",
            ".voice.wav",
        ] {
            let p = self.path.join(flag);
            if p.try_exists().map_err(err)? {
                fs::remove_file(p).map_err(err)?
            }
        }
        json_file(&self.path.join("manifest.json"), &info)?;
        if dest.exists() {
            return Err("Duplicate session identifier".into());
        }
        fs::rename(&self.path, &dest).map_err(err)?;
        self.closed = true;
        self.path = dest;
        let latest = paths::sketches().join("latest");
        if !latest.exists() || latest.is_symlink() {
            let link = paths::sketches().join(format!(".link-{}", self.name));
            if symlink(&self.name, &link).is_ok() && fs::rename(&link, &latest).is_err() {
                let _ = fs::remove_file(link);
            }
        }
        Ok(Saved {
            id: Some(self.name.clone()),
            prompt: prompt.trim().to_owned(),
        })
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        if self.closed {
            return;
        }
        self.release();
        // Never silently discard an uncommitted take on write failure or a process error.
        if self
            .path
            .file_name()
            .is_some_and(|s| s.to_string_lossy().starts_with(".draft-"))
        {
            let out = self.path.with_file_name(format!("recovery-{}", self.name));
            let _ = fs::rename(&self.path, out);
        }
    }
}

#[cfg(test)]
#[path = "session_checks.rs"]
mod tests;
