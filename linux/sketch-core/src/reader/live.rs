//! A bounded snapshot for ordinary checks and an incremental log reader for
//! paging. The paper preview is rendered lazily from committed ink only.
use super::{io_error, regular, rows};
use crate::{
    evidence::{compact, Ink},
    paths, render,
};
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    fs::File,
    io::{self, BufRead, BufReader, Read, Seek, SeekFrom},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    rc::Rc,
    time::{Duration, Instant},
};

#[cfg(target_os = "macos")]
#[path = "live/timeline.rs"]
mod timeline;
#[cfg(all(test, target_os = "macos"))]
#[path = "live/timeline_tests.rs"]
mod timeline_tests;

fn describe(ink: &Ink, step: &Value) -> Value {
    let mut item = compact(step);
    if step["id"]
        .as_str()
        .is_some_and(|id| ink.hidden.contains(id))
    {
        item["hidden"] = json!(true);
    }
    item
}

fn links<'a>(ink: &'a Ink, step: &'a Value) -> Vec<&'a str> {
    let mut ids = Vec::new();
    if let Some(target) = step["target"].as_str() {
        ids.push(target);
    }
    ids.extend(rows(&step["in_view"]).iter().filter_map(Value::as_str));
    // A reader can join mid-sketch with no earlier events. Keep the box
    // next to its latest visible label, including for loops and laser hits.
    let mut add_box = |id: &'a str| {
        ids.push(id);
        if let Some(label) = ink
            .labels
            .get(id)
            .and_then(|labels| labels.iter().rev().find(|l| !ink.hidden.contains(*l)))
        {
            ids.push(label.as_str());
        }
    };
    for id in rows(&step["box_ids"]).iter().filter_map(Value::as_str) {
        add_box(id);
    }
    for at in [step, &step["from"], &step["to"]] {
        for id in rows(&at["near_boxes"])
            .iter()
            .take(4)
            .filter_map(Value::as_str)
        {
            add_box(id);
        }
    }
    if step["op"] == "point" {
        let hits = rows(&step["hits"]);
        for hit in hits
            .iter()
            .take(4)
            .chain(hits.iter().skip(hits.len().saturating_sub(4)))
        {
            for id in rows(&hit["near_boxes"])
                .iter()
                .take(4)
                .filter_map(Value::as_str)
            {
                add_box(id);
            }
        }
    }
    let mut seen = HashSet::new();
    ids.retain(|id| ink.objects.contains_key(*id) && seen.insert(*id));
    ids
}

fn window(ink: &Ink, first: usize, last: usize) -> Value {
    let mut objects = json!({});
    let mut events = Vec::new();
    let mut related = Vec::new();
    for step in &ink.steps[first..last] {
        events.push(describe(ink, step));
        let ids = links(ink, step);
        for id in &ids {
            if objects.get(*id).is_none() {
                let index = ink.objects[*id];
                objects[*id] = describe(ink, &ink.steps[index]);
            }
        }
        related.push(ids);
    }
    json!({"first":first,"revision":ink.steps.len(),"visible":ink.visible_counts(),
        "events":events,"links":related,"objects":objects,"typed":ink.typed()})
}

/// Keep a fixed number of recent steps, plus their referenced shapes. The
/// durable timeline remains the source of truth for older cursors.
pub fn snapshot(ink: &Ink, size: u64) -> Value {
    let end = ink.steps.len();
    let mut head = window(ink, end.saturating_sub(24), end);
    head["size"] = json!(size);
    head
}

#[derive(Clone, Debug, PartialEq)]
struct Session {
    folder: PathBuf,
    start: f64,
    clock: &'static str,
}
impl Session {
    fn key(&self) -> Result<&str, String> {
        self.folder
            .file_name()
            .and_then(|s| s.to_str())
            .and_then(|s| s.strip_prefix(".draft-"))
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "Invalid draft.".into())
    }
}

fn location() -> Option<Session> {
    for standalone in [true, false] {
        if let Some((folder, start)) = paths::live(standalone) {
            return Some(Session {
                folder,
                start,
                clock: if standalone { "board" } else { "f5" },
            });
        }
    }
    None
}

#[derive(Default)]
struct Head {
    bytes: Vec<u8>,
    parsed: Option<Rc<Value>>,
}

impl Head {
    fn load(&mut self, path: &Path) -> Option<Rc<Value>> {
        let mut data = Vec::new();
        let file = regular(path).ok()?;
        const MAX_HEAD: u64 = 4 * 1024 * 1024;
        if file.take(MAX_HEAD + 1).read_to_end(&mut data).ok()? as u64 > MAX_HEAD {
            return None;
        }
        if data == self.bytes {
            return self.parsed.clone();
        }
        let head: Value = serde_json::from_slice(&data).ok()?;
        let rev = head["revision"].as_u64()?;
        let count = rev.checked_sub(head["first"].as_u64()?)?;
        if count != rev.min(24)
            || head["events"].as_array()?.len() as u64 != count
            || head["links"].as_array()?.len() as u64 != count
            || !head["visible"].is_object()
            || !head["objects"].is_object()
        {
            return None;
        }
        self.bytes = data;
        let head = Rc::new(head);
        self.parsed = Some(head.clone());
        Some(head)
    }
}

/// Only advance past complete, valid lines. A concurrent append can be
/// arbitrarily long. Avoid interpreting a partial line as a committed event.
fn consume(
    file: &mut File,
    offset: &mut u64,
    end: u64,
    mut accept: impl FnMut(Value),
) -> Result<(), String> {
    if *offset >= end {
        return Ok(());
    }
    file.seek(SeekFrom::Start(*offset)).map_err(io_error)?;
    let mut stream = BufReader::new(file.take(end - *offset));
    let mut line = Vec::new();
    while stream.read_until(b'\n', &mut line).map_err(io_error)? > 0 {
        if !line.ends_with(b"\n") {
            break;
        }
        let event: Value = serde_json::from_slice(&line).map_err(|_| "Invalid timeline.")?;
        if !matches!(event["surface"].as_str(), Some("sketch" | "screen"))
            || !event["action"].is_string()
            || !event["ms"].is_number()
        {
            return Err("Invalid timeline event.".into());
        }
        accept(event);
        *offset += line.len() as u64;
        line.clear();
    }
    Ok(())
}

fn parse_cursor(cursor: &str) -> Result<(&str, usize), String> {
    let invalid = "Invalid cursor.";
    if cursor.len() > 272 {
        return Err(invalid.into());
    }
    let (key, revision) = cursor.split_once(':').ok_or(invalid)?;
    if key.is_empty()
        || !key
            .chars()
            .all(|c| c.is_alphanumeric() || c == '_' || c == '-')
        || revision.is_empty()
        || revision.len() > 16
        || !revision.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(invalid.into());
    }
    Ok((key, revision.parse().map_err(|_| invalid)?))
}

pub(super) const MAX_WAIT_MS: u64 = 10_000;

// Arm before reading. If an append lands between the read and the sleep,
// the event is already pending. Never watch the private caption input.
#[cfg(target_os = "macos")]
fn vnode_wait(path: &Path) -> Option<impl FnOnce(Duration) -> bool> {
    use std::{fs::OpenOptions, os::unix::fs::OpenOptionsExt};

    match regular(path) {
        Ok(file) => watch_file(file),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            // Empty boards do not create a journal until the first shared
            // event. A directory wakeup watches for that creation, never
            // opens caption input, and is replaced by the file watch below.
            let dir = OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
                .open(path.parent()?)
                .ok()?;
            if dir.metadata().ok()?.uid() != paths::uid() {
                return None;
            }
            let on_create = watch_file(dir)?;
            // Cover file creation between the failed open and arming the directory.
            match regular(path) {
                Ok(file) => watch_file(file),
                Err(_) => Some(on_create),
            }
        }
        Err(_) => None,
    }
}

#[cfg(target_os = "macos")]
fn watch_file(file: File) -> Option<impl FnOnce(Duration) -> bool> {
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

    // SAFETY: this system call takes no arguments.
    let fd = unsafe { libc::kqueue() };
    if fd < 0 {
        return None;
    }
    // SAFETY: this successful kqueue call gave us a fresh file descriptor.
    let queue = unsafe { OwnedFd::from_raw_fd(fd) };
    let mut event = libc::kevent {
        ident: file.as_raw_fd() as usize,
        filter: libc::EVFILT_VNODE,
        flags: libc::EV_ADD | libc::EV_ONESHOT,
        fflags: libc::NOTE_WRITE | libc::NOTE_DELETE | libc::NOTE_RENAME | libc::NOTE_REVOKE,
        data: 0,
        udata: std::ptr::null_mut(),
    };
    // SAFETY: install a single event with both descriptors live. No output is requested.
    let result = unsafe {
        libc::kevent(
            queue.as_raw_fd(),
            &event,
            1,
            std::ptr::null_mut(),
            0,
            std::ptr::null(),
        )
    };
    if result < 0 {
        return None;
    }
    Some(move |duration: Duration| {
        let timeout = libc::timespec {
            tv_sec: duration.as_secs() as _,
            tv_nsec: duration.subsec_nanos() as _,
        };
        // SAFETY: one initialized output slot, no input records, a bounded timeout.
        let result = unsafe {
            libc::kevent(
                queue.as_raw_fd(),
                std::ptr::null(),
                0,
                &mut event,
                1,
                &timeout,
            )
        };
        drop(file);
        result >= 0
    })
}

fn watch(session: &Session) -> impl FnOnce(Duration) {
    let path = session.folder.join("timeline.jsonl");
    #[cfg(target_os = "macos")]
    let native = vnode_wait(&path);
    // Linux or a filesystem without vnode watches.
    // Compare cheap metadata only. Do not parse the timeline on every tick.
    let stamp = move || {
        path.symlink_metadata()
            .ok()
            .map(|s| (s.dev(), s.ino(), s.len()))
    };
    let before = stamp();
    move |duration: Duration| {
        let until = Instant::now() + duration;
        #[cfg(target_os = "macos")]
        if native.is_some_and(|wait| wait(duration)) {
            return;
        }
        while let Some(left) = until.checked_duration_since(Instant::now()) {
            std::thread::sleep(left.min(Duration::from_millis(16)));
            if stamp() != before {
                break;
            }
        }
    }
}

#[derive(Default)]
pub(super) struct LiveReader {
    session: Option<Session>,
    file_id: Option<(u64, u64)>,
    offset: u64,
    head: Head,
    archive: Option<Ink>,
    #[cfg(target_os = "macos")]
    timeline: timeline::Index,
    archive_offset: u64,
    paper: Vec<Value>,
    paper_offset: u64,
    png: Option<Vec<u8>>,
    wide: bool,
    has_paper: bool,
    sent: HashSet<String>,
    last_cursor: Option<String>,
    #[cfg(target_os = "macos")]
    typed: Vec<Value>,
}

fn allowed(cursor: Option<&str>, limit: usize, wait_ms: u64) -> Result<(), String> {
    if !(1..=24).contains(&limit) {
        return Err("Limit must be between 1 and 24".into());
    }
    if wait_ms > MAX_WAIT_MS || (wait_ms > 0 && cursor.is_none()) {
        return Err(format!(
            "Waiting requires a cursor and at most {MAX_WAIT_MS} ms."
        ));
    }
    Ok(())
}

impl LiveReader {
    /// The labels that the person typed and that are on the board as of the last
    /// check. Only Follow asks for them, so no other reply says how a label came
    /// to be.
    #[cfg(target_os = "macos")]
    pub(super) fn typed(&self) -> &[Value] {
        &self.typed
    }

    fn refresh(
        &mut self,
        session: &Session,
        after: Option<usize>,
        limit: usize,
    ) -> Result<Option<Rc<Value>>, String> {
        if self.session.as_ref() != Some(session) {
            *self = Self {
                session: Some(session.clone()),
                ..Self::default()
            };
        }
        let mut file = match regular(&session.folder.join("timeline.jsonl")) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                if self.file_id.is_some() {
                    *self = Self::default();
                    return Ok(None);
                }
                return Ok(Some(Rc::new(snapshot(&Ink::new(), 0))));
            }
            Err(error) => return Err(io_error(error)),
        };
        let info = file.metadata().map_err(io_error)?;
        let id = (info.dev(), info.ino());
        let mut end = info.len();
        if self.file_id != Some(id) || end < self.offset {
            *self = Self {
                session: Some(session.clone()),
                file_id: Some(id),
                ..Self::default()
            };
        }
        let path = session.folder.join("current.json");
        for attempt in 0..2 {
            let Some(head) = self.head.load(&path) else {
                break;
            };
            if after.is_some_and(|n| (n as u64) < head["first"].as_u64().unwrap_or_default()) {
                break;
            }
            if head["size"].as_u64() == Some(end) {
                self.offset = end;
                return Ok(Some(head));
            }
            if attempt == 0 {
                // The writer appends before replacing its snapshot.
                std::thread::sleep(Duration::from_micros(200));
                end = file.metadata().map_err(io_error)?.len();
            }
        }
        let archive = self.archive.get_or_insert_with(Ink::new);
        consume(&mut file, &mut self.archive_offset, end, |event| {
            archive.append(&event);
            #[cfg(target_os = "macos")]
            self.timeline.observe(archive, &event);
        })?;
        self.offset = self.archive_offset;
        let last = archive.steps.len();
        let first = after
            .unwrap_or_else(|| last.saturating_sub(limit))
            .min(last);
        Ok(Some(Rc::new(window(
            archive,
            first,
            (first + limit).min(last),
        ))))
    }

    fn page(
        &mut self,
        session: &Session,
        head: &Value,
        cursor: Option<&str>,
        after: Option<(&str, usize)>,
        limit: usize,
    ) -> Result<Value, String> {
        let key = session.key()?;
        let rev = head["revision"].as_u64().ok_or("Invalid revision.")? as usize;
        #[cfg(target_os = "macos")]
        {
            self.typed = rows(&head["typed"]).to_vec();
        }
        self.has_paper = head["visible"]["sketch"].as_u64().unwrap_or(0) > 0;
        if after.is_some_and(|(name, n)| name != key || n > rev) {
            return Ok(
                json!({"reset":true,"reason":"Board changed. Check again without a cursor."}),
            );
        }
        let first = after.map_or_else(|| rev.saturating_sub(limit), |(_, n)| n);
        let last = rev.min(first + limit);
        let next = format!("{key}:{last}");
        if first == last && cursor.is_some() {
            return Ok(json!({"cursor":next,"unchanged":true}));
        }
        let base = head["first"].as_u64().ok_or("Invalid snapshot.")? as usize;
        let range = first.checked_sub(base).ok_or("Invalid snapshot.")?
            ..last.checked_sub(base).ok_or("Invalid snapshot.")?;
        let events = rows(&head["events"])
            .get(range.clone())
            .ok_or("Invalid snapshot events.")?;
        let links = rows(&head["links"])
            .get(range)
            .ok_or("Invalid snapshot links.")?;
        if cursor.is_none() || self.last_cursor.as_deref() != cursor {
            self.sent.clear();
        }
        self.sent.extend(
            events
                .iter()
                .filter_map(|e| e["id"].as_str().map(str::to_owned)),
        );
        #[cfg(target_os = "macos")]
        let ink = self.archive.as_ref().filter(|ink| ink.steps.len() == rev);
        let mut related = Vec::new();
        for id in links.iter().rev().flat_map(rows).filter_map(Value::as_str) {
            if related.len() == 6 {
                break;
            }
            if !self.sent.contains(id) {
                // The reducer's box index describes the current board. A label
                // may belong to a later page of the same cursor sequence.
                #[cfg(target_os = "macos")]
                if last < rev
                    && self
                        .timeline
                        .is_later(ink, &rows(&head["events"])[last - base..], id, last)
                {
                    continue;
                }
                if let Some(object) = head["objects"].get(id) {
                    related.push(object);
                    self.sent.insert(id.to_owned());
                }
            }
        }
        let mut state = json!({"cursor":next});
        if cursor.is_none() && first > 0 {
            state["omitted"] = json!(first);
        }
        if last < rev {
            state["more"] = json!(rev - last);
        }
        state["clock"] = json!(session.clock);
        state["now_ms"] =
            json!(((paths::monotonic() - session.start) * 1000.).round_ties_even() as i64);
        state["visible"] = head["visible"].clone();
        state["events"] = json!(events);
        #[cfg(target_os = "macos")]
        {
            state["timeline"] = self.timeline.page(ink, head, first, events);
        }
        if !related.is_empty() {
            state["related"] = json!(related);
        }
        self.last_cursor = Some(next);
        Ok(state)
    }

    pub(super) fn check(
        &mut self,
        cursor: Option<&str>,
        limit: usize,
        wait_ms: u64,
    ) -> Result<Value, String> {
        let state = self.check_at(cursor, limit, wait_ms, location)?;
        #[cfg(target_os = "macos")]
        let state = crate::canvas::include_for_reply(state);
        Ok(state)
    }

    /// Is what was last read still everything that is saved?
    #[cfg(target_os = "macos")]
    pub(super) fn current(&self) -> bool {
        self.session.as_ref().is_none_or(|session| {
            location().as_ref() == Some(session)
                // A new board has no file until the first mark.
                && std::fs::metadata(session.folder.join("timeline.jsonl"))
                    .map_or(0, |info| info.len())
                    == self.offset
        })
    }

    /// The same, for a reply that goes to an agent. While the app is saving, the
    /// board on disk can still hold something that was just taken away. `picture`
    /// says that a picture of the board goes along, even if nothing changed.
    pub(super) fn check_saved(
        &mut self,
        cursor: Option<&str>,
        limit: usize,
        wait_ms: u64,
        picture: bool,
    ) -> Result<Value, String> {
        #[cfg(target_os = "macos")]
        {
            allowed(cursor, limit, wait_ms)?;
            if cursor.is_some() {
                let state = self.check(cursor, limit, wait_ms)?;
                if state["active"] == false || (state["unchanged"] == true && !picture) {
                    return Ok(state);
                }
            }
            // Ask the app first, then read. The other way around, a save can end
            // in between.
            for _ in 0..3 {
                crate::canvas::saved(cursor.is_none())?;
                let state = self.check(cursor, limit, 0)?;
                // Without a canvas, someone began to draw or erase just now.
                let behind = match state.get("canvas") {
                    Some(canvas) => canvas["saving"] == true,
                    None => state["active"] != false && crate::canvas::unsaved().is_some(),
                };
                if !behind {
                    return Ok(state);
                }
            }
            Err(crate::canvas::unsaved()
                .unwrap_or(crate::canvas::SAVING)
                .into())
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = picture;
            self.check(cursor, limit, wait_ms)
        }
    }

    fn check_at(
        &mut self,
        cursor: Option<&str>,
        limit: usize,
        wait_ms: u64,
        locate: impl Fn() -> Option<Session>,
    ) -> Result<Value, String> {
        allowed(cursor, limit, wait_ms)?;
        let after = cursor.map(parse_cursor).transpose()?;
        let deadline = (wait_ms > 0).then(|| Instant::now() + Duration::from_millis(wait_ms));
        let Some(session) = locate() else {
            *self = Self::default();
            return Ok(json!({"active":false}));
        };
        loop {
            let wake = deadline.map(|_| watch(&session));
            let Some(head) = self.refresh(&session, after.map(|(_, n)| n), limit)? else {
                return Ok(json!({"active":false}));
            };
            let result = self.page(&session, &head, cursor, after, limit)?;
            if locate().as_ref() != Some(&session) {
                *self = Self::default();
                return Ok(json!({"active":false}));
            }
            let (Some(until), Some(wait)) = (deadline, wake) else {
                return Ok(result);
            };
            if result["unchanged"] != true || Instant::now() >= until {
                return Ok(result);
            }
            // Revalidate the board periodically even if its owner exits silently.
            wait(
                until
                    .saturating_duration_since(Instant::now())
                    .min(Duration::from_millis(250)),
            );
        }
    }

    /// The visible page, or the area of a `view` row given here.
    pub(super) fn preview(&mut self, area: Option<Value>) -> Result<Option<&[u8]>, String> {
        if !self.has_paper || self.session.is_none() || location() != self.session {
            return Ok(None);
        }
        let Some(session) = self.session.as_ref() else {
            return Ok(None);
        };
        let mut file = regular(&session.folder.join("timeline.jsonl")).map_err(io_error)?;
        let info = file.metadata().map_err(io_error)?;
        if self.file_id != Some((info.dev(), info.ino())) || info.len() < self.offset {
            return Ok(None);
        }
        consume(&mut file, &mut self.paper_offset, self.offset, |row| {
            if row["surface"] == "sketch"
                && matches!(
                    row["action"].as_str(),
                    Some(
                        "draw"
                            | "undo"
                            | "redo"
                            | "erase"
                            | "restore"
                            | "move"
                            | "edit"
                            | "clear"
                            | "view"
                    )
                )
            {
                self.paper.push(row);
                self.png = None;
            }
        })?;
        // A picture of another area is never reused for the page.
        if area.is_some() || self.wide {
            self.png = None;
        }
        self.wide = area.is_some();
        if self.png.is_none() {
            let page = self.paper.len();
            self.paper.extend(area);
            let png = render::preview(&self.paper);
            self.paper.truncate(page);
            self.png = Some(png?);
        }
        if location() != self.session {
            *self = Self::default();
            return Ok(None);
        }
        Ok(self.png.as_deref().filter(|bytes| !bytes.is_empty()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cursor_validation_rejects_paths_oversize_and_injections() {
        assert_eq!(parse_cursor("abc_1-z:42").unwrap(), ("abc_1-z", 42));
        for bad in [
            "a:-1",
            "../a:0",
            "abc:",
            "x:y:0",
            "a:00000000000000000",
            ":0",
            "a:+3",
        ] {
            assert!(parse_cursor(bad).is_err());
        }
    }

    #[test]
    fn a_late_reader_gets_the_current_label_for_a_circled_box() {
        let mut ink = Ink::new();
        ink.append(&json!({"ms":110,"surface":"sketch","action":"draw","tool":"box","points":[[10,10,100],[120,90,110]]}));
        for (n, label) in ["Mail worker", "Obsolete"].iter().enumerate() {
            ink.append(&json!({"ms":120+n,"surface":"sketch","action":"draw","tool":"text","points":[[20,20,120+n]],"text":label}));
        }
        ink.append(&json!({"ms":130,"surface":"sketch","action":"undo"}));
        for n in 0..30 {
            ink.append(&json!({"ms":140+n,"surface":"sketch","action":"draw","tool":"pin","points":[[240,240,140+n]]}));
        }
        ink.append(
            &json!({"ms":240,"surface":"sketch","action":"draw","tool":"pen",
            "points":[[65,0,200],[111,15,205],[130,50,210],[111,85,215],[65,100,220],
                [19,85,225],[0,50,230],[19,15,235],[65,0,240]]}),
        );
        let session = Session {
            folder: PathBuf::from(".draft-t1"),
            start: paths::monotonic(),
            clock: "board",
        };
        let page = LiveReader::default()
            .page(&session, &snapshot(&ink, 4500), None, None, 1)
            .unwrap();
        assert_eq!(page["events"][0]["box_ids"], json!(["b1"]));
        assert_eq!(page["related"][0]["id"], "b1");
        assert_eq!(page["related"][1]["label"], "Mail worker");
        assert!(!page.to_string().contains("Obsolete"));
    }

    #[test]
    fn bounded_head_context_and_pagination() {
        let mut ink = Ink::new();
        ink.append(&json!({"ms":110,"surface":"sketch","action":"draw","tool":"box","points":[[10,10,100],[120,90,110]]}));
        ink.append(&json!({"ms":130,"surface":"sketch","action":"draw","tool":"text","points":[[20,20,120]],"text":"Destination"}));
        for n in 0..30 {
            ink.append(&json!({"ms":140+n,"surface":"sketch","action":"draw","tool":"pin","points":[[22,25,140+n]]}));
        }
        let head = snapshot(&ink, 4321);
        assert_eq!(head["first"], 8);
        assert_eq!(head["events"].as_array().unwrap().len(), 24);
        assert_eq!(head["size"], 4321);
        let mut reader = LiveReader::default();
        let session = Session {
            folder: PathBuf::from(".draft-t1"),
            start: paths::monotonic(),
            clock: "board",
        };
        let page = reader.page(&session, &head, None, None, 1).unwrap();
        assert_eq!(page["related"][0]["id"], "b1");
        assert_eq!(page["related"][1]["label"], "Destination");
        assert_eq!(page["omitted"], 31);
        assert_eq!(page["cursor"], "t1:32");
        let unchanged = reader
            .page(&session, &head, Some("t1:32"), Some(("t1", 32)), 1)
            .unwrap();
        assert_eq!(unchanged, json!({"cursor":"t1:32","unchanged":true}));
        let early = reader
            .page(
                &session,
                &window(&ink, 0, 2),
                Some("t1:0"),
                Some(("t1", 0)),
                2,
            )
            .unwrap();
        assert_eq!(early["more"], 30);
        assert_eq!(early["events"][0]["id"], "b1");
        ink.append(&json!({"ms":600,"surface":"sketch","action":"undo"}));
        let edited = snapshot(&ink, 4500);
        assert_eq!(edited["objects"]["m30"]["hidden"], true);
        assert_eq!(edited["visible"]["sketch"], 31);
    }
}

#[cfg(test)]
mod log_tests {
    use super::*;
    use crate::reader::Fixture;
    use std::{fs::OpenOptions, io::Write};

    #[test]
    fn wait_respects_private_captions_and_does_not_replay_ink() {
        let root = Fixture::new();
        let session = Session {
            folder: root.0.clone(),
            start: paths::monotonic(),
            clock: "board",
        };
        let mut reader = LiveReader::default();
        let path = root.0.join("timeline.jsonl");
        let mut writer = OpenOptions::new()
            .create_new(true)
            .append(true)
            .open(&path)
            .unwrap();
        writeln!(
            &mut writer,
            "{}",
            json!({"surface":"screen","action":"draw","tool":"pin","ms":30,"points":[[20,20,30]]})
        )
        .unwrap();
        let current = || Some(session.clone());
        let initial = reader.check_at(None, 6, 0, current).unwrap();
        let cursor = initial["cursor"].as_str();
        assert_eq!(rows(&initial["events"]).len(), 1);

        // The capture process writes raw private captions to a separate input.
        // This reader must only return cues published in the shared log.
        paths::atomic(
            &root.0.join(".captions.jsonl"),
            b"{\"share\":false,\"cue\":{\"text\":\"private words\"}}\n",
        )
        .unwrap();
        let started = Instant::now();
        let quiet = reader.check_at(cursor, 6, 20, current).unwrap();
        assert!(started.elapsed() >= Duration::from_millis(20));
        assert_eq!(quiet, json!({"cursor":cursor,"unchanged":true}));

        // Append exactly after the snapshot and before the sleep. The first
        // wait must not miss this event or re-emit the old screen mark.
        let calls = std::cell::Cell::new(0);
        let writer = std::cell::RefCell::new(writer);
        let reply = reader
            .check_at(cursor, 6, 1_000, || {
                calls.set(calls.get() + 1);
                if calls.get() == 2 {
                    let mut file = writer.borrow_mut();
                    writeln!(
                        &mut file,
                        "{}",
                        json!({"surface":"sketch","action":"caption","ms":100,
                    "cue_id":"c1","cue":{"from_ms":40,"to_ms":100,"text":"change this"}})
                    )
                    .unwrap();
                }
                current()
            })
            .unwrap();
        assert_eq!(rows(&reply["events"]).len(), 1);
        assert_eq!(reply["events"][0]["say"], "change this");
        assert!(!reply.to_string().contains("private words"));
        assert_ne!(reply["cursor"], initial["cursor"]);
        let next = reader
            .check_at(reply["cursor"].as_str(), 6, 0, current)
            .unwrap();
        assert_eq!(next, json!({"unchanged":true,"cursor":reply["cursor"]}));
    }

    #[test]
    fn empty_board_wait_returns_the_first_shared_event() {
        let root = Fixture::new();
        let session = Session {
            folder: root.0.clone(),
            start: paths::monotonic(),
            clock: "board",
        };
        let mut reader = LiveReader::default();
        let initial = reader
            .check_at(None, 1, 0, || Some(session.clone()))
            .unwrap();
        let path = root.0.join("timeline.jsonl");
        let calls = std::cell::Cell::new(0);
        let next = reader.check_at(initial["cursor"].as_str(),1,1000,||{
            calls.set(calls.get()+1);
            if calls.get()==2 {
                paths::atomic(&path,b"{\"action\":\"draw\",\"tool\":\"pin\",\"surface\":\"screen\",\"ms\":50,\"points\":[[42,42,50]]}\n").unwrap();
            }
            Some(session.clone())
        }).unwrap();
        assert_eq!(next["events"][0]["id"], "m1");
        assert_eq!(next["events"][0]["surface"], "screen");
        assert_ne!(next["cursor"], initial["cursor"]);
    }

    #[test]
    fn waits_require_a_valid_cursor_and_end_on_close_or_reset() {
        let mut reader = LiveReader::default();
        assert!(reader
            .check_at(None, 6, 100, || panic!("No cursor"))
            .is_err());
        assert!(reader
            .check_at(Some("ok:1"), 6, MAX_WAIT_MS + 1, || panic!(
                "Excessive wait"
            ))
            .is_err());
        let root = Fixture::new();
        let session = Session {
            folder: root.0.clone(),
            start: paths::monotonic(),
            clock: "board",
        };
        let current = || Some(session.clone());
        let stale = reader.check_at(Some("past:0"), 1, 100, current).unwrap();
        assert_eq!(stale["reset"], true);
        assert!(stale.get("events").is_none());
        let empty = reader.check_at(None, 1, 0, current).unwrap();
        let closed = std::cell::Cell::new(false);
        let reply = reader
            .check_at(empty["cursor"].as_str(), 1, 100, || {
                if closed.replace(true) {
                    None
                } else {
                    current()
                }
            })
            .unwrap();
        assert_eq!(reply, json!({"active":false}));
        assert!(reader.session.is_none());
    }

    #[test]
    fn head_is_bounded_torn_lines_wait_and_old_cursors_use_the_log() {
        let root = Fixture::new();
        let session = Session {
            folder: root.0.clone(),
            start: paths::monotonic(),
            clock: "board",
        };
        let mut reader = LiveReader::default();
        let mut ink = Ink::new();
        let mut bytes = Vec::new();
        let path = root.0.join("timeline.jsonl");
        for i in 1..=30 {
            let event =
                json!({"surface":"sketch","action":"draw","tool":"pin","ms":i,"points":[[i,i,i]]});
            ink.append(&event);
            writeln!(&mut bytes, "{event}").unwrap();
        }
        paths::atomic(&path, &bytes).unwrap();
        paths::atomic(
            &root.0.join("current.json"),
            snapshot(&ink, bytes.len() as u64).to_string().as_bytes(),
        )
        .unwrap();
        let head = reader.refresh(&session, None, 2).unwrap().unwrap();
        assert_eq!(head["first"], 6);
        assert!(reader.archive.is_none());
        let history = reader.refresh(&session, Some(0), 2).unwrap().unwrap();
        assert_eq!(history["events"][0]["id"], "m1");
        assert_eq!(history["events"][1]["id"], "m2");
        assert!(reader.archive.is_some());
        let mut out = OpenOptions::new().append(true).open(&path).unwrap();
        out.write_all(br#"{"action":"undo","#).unwrap();
        let torn = reader.refresh(&session, Some(30), 1).unwrap().unwrap();
        assert_eq!(torn["revision"], 30);
        assert_eq!(reader.offset, bytes.len() as u64);
        out.write_all(b"\"surface\":\"sketch\",\"ms\":35}\n")
            .unwrap();
        let edited = reader.refresh(&session, Some(30), 1).unwrap().unwrap();
        assert_eq!(edited["events"][0], json!({"ms":35,"undo":"m30"}));
        assert_eq!(edited["objects"]["m30"]["hidden"], true);
        paths::atomic(&path, b"").unwrap();
        let empty = reader.refresh(&session, None, 1).unwrap().unwrap();
        assert_eq!(empty["revision"], 0);
        assert!(!reader.has_paper);
    }

    #[test]
    fn live_source_rejects_links_and_screen_rows_have_no_media() {
        let root = Fixture::new();
        let session = Session {
            folder: root.0.clone(),
            start: paths::monotonic(),
            clock: "f5",
        };
        paths::atomic(&root.0.join("unrelated"), b"not a sketch").unwrap();
        std::os::unix::fs::symlink("unrelated", root.0.join("timeline.jsonl")).unwrap();
        let mut reader = LiveReader::default();
        assert!(reader.refresh(&session, None, 6).is_err());
        let mut ink = Ink::new();
        ink.append(&json!({"action":"record","surface":"screen","ms":5,"clip":"private.mkv","output":"unknown"}));
        ink.append(
            &json!({"action":"draw","surface":"screen","ms":90,"tool":"pin","points":[[20,20,90]]}),
        );
        let page = reader
            .page(&session, &snapshot(&ink, 200), None, None, 6)
            .unwrap();
        assert_eq!(page["clock"], "f5");
        assert!(!reader.has_paper);
        assert!(!page.to_string().contains("private.mkv"));
        assert!(!page.to_string().contains("unknown"));
        let reset = reader
            .page(
                &session,
                &snapshot(&ink, 200),
                Some("stale:1"),
                Some(("stale", 1)),
                6,
            )
            .unwrap();
        assert_eq!(reset["reset"], true);
        assert!(reset.get("events").is_none());
    }
}
