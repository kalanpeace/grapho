//! Mac-only delivery. Read only the public log, pin one Co-draw session,
//! and bind every proposal to the revision that the agent actually saw.
use super::{io_error, live::LiveReader, rows};
use crate::{
    agent::{Session, ISOLATION},
    canvas::{self, CHANGED},
    evidence::{Request, Typed},
};
use serde_json::{json, Value};
use std::io::{self, Write};
use std::time::{Duration, Instant};

const OFF: &str = "Turn on Co-draw in Grapho first. Restart after switching boards or surfaces.";
const DRAWING: &str = "You are still drawing or typing. Finish that and try again.";
const USAGE: &str = "Usage: grapho pair codex|claude 'instruction' or grapho pair codex|claude --watch ['instruction'] or grapho pair codex|claude --follow\nThis sends recent ink and shared captions to the selected CLI. --watch waits for new shared finals. --follow also answers when you pause after drawing or typing, and sends the labels and layout of everything drawn on this surface. Use --watch-ink 'instruction' for new marks without captions. Ctrl-C stops.";
const MAX_BYTES: usize = 16 * 1024;
/// Room for the marks in the map. Its list of free areas is short.
const MAX_MAP: usize = 12 * 1024;
// People draw several strokes in a row. Following a whole board waits for a
// real pause, so it doesn't start a provider turn for each stroke.
const PAUSE_MS: u64 = 1200;
/// How long a one-off request waits for the app to save, and how long a watcher
/// waits before it reads the board again.
const SAVING: Duration = Duration::from_secs(2);
const BRIEF: Duration = Duration::from_millis(300);
const HELD: &str = "The person said spoken_requests, oldest first, while they reviewed your last suggestion or Grapho saved the board, and was told they would be answered. Draw the newest drawing request among them, with any later correction. Ignore remarks such as keeping or dismissing that suggestion.";
// More speech than this during one review can't be answered as one request.
const MAX_HELD: usize = 8 * 1024;
const PAUSED: &str = r#"The person paused after drawing and has not asked for anything. If last_user_mark.loop is true, point to that circle with {"point":true}. If the newest marks leave a diagram plainly unfinished, add the one mark that completes it, beside their ink. Otherwise return {"skip":true}."#;

const TYPED: &str = r#"The person paused after typing typed_text on the board, oldest first. They typed it themselves. If any of it asks for something to be drawn, added, connected, pointed at or marked, that is their request to you. Draw it, once, and follow the newest wording. Use the labels and ink it names for positions, leave their words where they are and draw on empty space. A name, heading or note that is only part of the drawing is not a request. If nothing there asks for a drawing, treat this as an ordinary pause. Then, if last_user_mark.loop is true, point to that circle with {"point":true}. If the newest marks leave a diagram plainly unfinished, add the one mark that completes it, beside their ink. Otherwise return {"skip":true}."#;

/// Whether a board can go to an agent, and if not, why.
#[derive(Clone, Copy, PartialEq)]
enum Hold {
    Send,
    Saving,
    Changed,
}

#[derive(Default)]
struct Feed {
    reader: LiveReader,
    cursor: Option<String>,
    board: Option<Value>,
    surface: Option<Value>,
    /// Follow also sends what is on the board now, not just the newest steps.
    whole: bool,
    /// The app was still saving when the board was last read for the agent.
    late: bool,
    /// The circled control that the agent would be told about.
    named: Value,
}

fn compact(state: &Value, view: &Value) -> Value {
    let mut result = json!({});
    for field in [
        "board",
        "revision",
        "surface",
        "viewport",
        "font_px",
        "avoid",
        "pending",
        "streaming",
        "batch",
        "last_user_mark",
    ] {
        if let Some(value) = view.get(field) {
            result[field] = value.clone();
        }
    }
    // Raw events, including long pen paths, stay available via check_sketch.
    let on_screen = view["surface"] == "screen";
    let timeline: Vec<_> = rows(&state["timeline"])
        .iter()
        .filter(|e| e.get("say").is_some() || (e["surface"] == "screen") == on_screen)
        .collect();
    result["timeline"] = json!(timeline);
    for field in ["more", "omitted"] {
        if let Some(v) = state.get(field) {
            result[field] = v.clone();
        }
    }
    result
}

impl Feed {
    // A changed surface has a new token. Do not follow it, even if the user
    // re-enables sharing immediately or the next board has an identical name.
    fn page(&mut self, latest: bool) -> Result<Option<Value>, String> {
        let mut busy_since = None;
        let mut unsaved = 0;
        let cursor = if latest { None } else { self.cursor.clone() };
        loop {
            let state = self.reader.check(
                cursor.as_deref(),
                24,
                if cursor.is_some() { 500 } else { 0 },
            )?;
            if state["active"] == false || state["reset"] == true {
                return Err(OFF.into());
            }
            let next = state["cursor"].as_str().ok_or(OFF)?;
            let key = next.split_once(':').ok_or(OFF)?.0;
            if self
                .cursor
                .as_deref()
                .and_then(|s| s.split_once(':'))
                .is_some_and(|(old, _)| old != key)
            {
                return Err(CHANGED.into());
            }
            let view = if let Some(view) = state.get("canvas") {
                view.clone()
            } else {
                match canvas::send(&json!({"for_draft":key})) {
                    Ok(v) => v,
                    // A drag or text edit can last seconds. Once pinned, keep
                    // the cursor until the app returns the same surface or disconnects.
                    Err(e)
                        if e.starts_with("Canvas busy")
                            && (self.board.is_some()
                                || busy_since.get_or_insert_with(Instant::now).elapsed()
                                    < Duration::from_millis(375)) =>
                    {
                        std::thread::sleep(Duration::from_millis(35));
                        continue;
                    }
                    Err(e) if e.starts_with("Canvas busy") => return Err(DRAWING.into()),
                    Err(_) => return Err(OFF.into()),
                }
            };
            if !view["board"].is_string()
                || !view["revision"].is_u64()
                || self.board.as_ref().is_some_and(|id| *id != view["board"])
            {
                return Err(CHANGED.into());
            }
            self.board = Some(view["board"].clone());
            self.surface = view.get("surface").cloned();
            self.cursor = Some(next.to_owned());
            if state["unchanged"] == true {
                return Ok(None);
            }
            let view = canvas::resolve_control(view, || canvas::send(&json!({"for_draft":key})))?;
            self.named = view["last_user_mark"]["control"].clone();
            let mut packet = compact(&state, &view);
            if self.maps(latest, &view) {
                // Something they just took away must not go along.
                self.late = view["saving"] == true;
                if self.late && unsaved < 20 {
                    unsaved += 1;
                    std::thread::sleep(Duration::from_millis(15));
                    continue;
                }
            }
            self.add_map(latest, &view, &mut packet, || canvas::whole(key, &view));
            return Ok(Some(packet));
        }
    }

    // Nothing is sent while a suggestion waits, so don't read it all.
    fn maps(&self, latest: bool, view: &Value) -> bool {
        latest && self.whole && view["pending"] == false && view["streaming"] != true
    }

    fn add_map(
        &self,
        latest: bool,
        view: &Value,
        packet: &mut Value,
        read: impl FnOnce() -> Option<Value>,
    ) {
        if self.maps(latest, view) && view["saving"] != true {
            if let Some(map) = read() {
                packet["map"] = map;
            }
        }
    }

    // Ask this last, right before the board goes to an agent. Until the app has
    // saved, the board on disk can still hold something they just took away.
    // Turning off names of circled controls also saves nothing, so look at that.
    fn unsaved(&mut self) -> Result<Hold, String> {
        if self.late {
            return Ok(Hold::Saving);
        }
        Ok(match self.look()? {
            Some(view) if view["saving"] == true => Hold::Saving,
            Some(view)
                if self.named.is_null() || view["last_user_mark"]["control"] == self.named =>
            {
                Hold::Send
            }
            _ => Hold::Changed,
        })
    }

    // Most saves end within a few milliseconds, so look again for a while.
    fn saves_within(&self, limit: Duration) -> Result<bool, String> {
        let end = Instant::now() + limit;
        while self.view()?.is_none_or(|view| view["saving"] == true) {
            if Instant::now() >= end {
                return Ok(false);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok(true)
    }

    // A newer spoken instruction can arrive without changing the ink revision.
    // Peek without advancing the delivery cursor so --watch can read it next.
    fn unchanged(&mut self) -> Result<bool, String> {
        Ok(self.look()?.is_some())
    }

    /// The canvas, if nothing was saved since the board was read.
    fn look(&mut self) -> Result<Option<Value>, String> {
        // An idle cursor alone cannot reveal a disabled Co-draw socket or
        // a new token on a different surface of the same board. Ask before
        // reading the file, or a save can end in between.
        let view = self.view()?;
        let current = self.reader.check(self.cursor.as_deref(), 1, 0)?;
        if current["active"] == false || current["reset"] == true {
            return Err(OFF.into());
        }
        if current["unchanged"] != true {
            return Ok(None);
        }
        Ok(view)
    }

    /// The canvas, or nothing while someone is drawing.
    fn view(&self) -> Result<Option<Value>, String> {
        let key = self
            .cursor
            .as_deref()
            .and_then(|s| s.split_once(':'))
            .ok_or(OFF)?
            .0;
        match canvas::send(&json!({"for_draft":key})) {
            Ok(view) if self.board.as_ref() == view.get("board") => Ok(Some(view)),
            Ok(_) => Err(CHANGED.into()),
            Err(e) if e.starts_with("Canvas busy") => Ok(None),
            Err(_) => Err(OFF.into()),
        }
    }

    fn waiting(&self, typed: &Typed) -> Vec<Request> {
        typed.waiting(self.reader.typed(), self.surface.as_ref())
    }

    // How many steps the board had at the last read.
    fn revision(&self) -> u64 {
        let end = self.cursor.as_deref().and_then(|s| s.rsplit_once(':'));
        end.and_then(|(_, n)| n.parse().ok()).unwrap_or_default()
    }

    // Reading a bounded delta and refreshing the viewport are separate
    // operations. Never let a refresh consume a later caption (e.g. "stop").
    fn same_head(&mut self, delta_end: Option<String>) -> bool {
        if self.cursor == delta_end {
            return true;
        }
        self.cursor = delta_end;
        false
    }

    fn snapshot(&mut self) -> Result<Value, String> {
        self.page(true)?.ok_or_else(|| CHANGED.into())
    }
}

/// In a terminal, an open label is their own typing.
fn typing(e: String) -> String {
    if e == canvas::LABEL {
        DRAWING.into()
    } else {
        e
    }
}

pub fn feed(args: &[String]) -> Result<(), String> {
    let once = match args {
        [] => false,
        [arg] if arg == "--once" => true,
        _ => {
            return Err(
                "Usage: grapho feed [--once]. Enable Co-draw. Output stays local on stdout.".into(),
            )
        }
    };
    let mut source = Feed::default();
    let mut output = io::stdout().lock();
    let start = Instant::now();
    loop {
        if once {
            canvas::saved(false).map_err(typing)?;
        }
        let Some(packet) = source.page(false)? else {
            continue;
        };
        if once {
            let hold = source.unsaved()?;
            if hold != Hold::Send {
                if start.elapsed() >= SAVING {
                    return Err(if hold == Hold::Saving {
                        typing(canvas::unsaved().unwrap_or(canvas::SAVING).into())
                    } else {
                        DRAWING.into()
                    });
                }
                source = Feed::default();
                continue;
            }
        }
        let line = serde_json::to_string(&packet).map_err(|e| e.to_string())?;
        if let Err(e) = writeln!(output, "{line}").and_then(|_| output.flush()) {
            if e.kind() == io::ErrorKind::BrokenPipe {
                return Ok(());
            }
            return Err(io_error(e));
        }
        if once {
            return Ok(());
        }
    }
}

fn request(packet: &Value, reply: &str) -> Result<Value, String> {
    let bad = "Agent did not return one valid drawing. No change was made.";
    if reply.len() > MAX_BYTES {
        return Err(bad.into());
    }
    let mut value: Value = serde_json::from_str(reply.trim()).map_err(|_| bad)?;
    if let Some(flow) = value.get_mut("flow").and_then(Value::as_object_mut) {
        if let Some(count) = flow.remove("count") {
            let n = flow
                .get("steps")
                .and_then(Value::as_array)
                .ok_or(bad)?
                .len();
            if count.as_u64() != Some(n as u64) {
                return Err(bad.into());
            }
        }
    }
    if value.as_object().map(|m| m.len()) != Some(1) || packet["pending"] != false {
        return Err(bad.into());
    }
    let mut body = json!({"board":packet["board"],"revision":packet["revision"],
        "request_id":format!("pair-{}-{}",std::process::id(),packet["revision"])});
    if value["skip"] == true {
        return Ok(Value::Null);
    }
    // Swift also recognizes loops completed across multiple strokes.
    if value["point"] == true {
        body["point_loop"] = packet["surface"].clone();
    } else if let Some(flow) = value.get("flow").filter(|v| v.is_object()) {
        body["flow"] = flow.clone();
    } else if let Some(points) = value.get("pen").filter(|v| v.is_array()) {
        // Same native validation, review and undo as the longer marks form.
        body["marks"] = json!([{"kind":"pen","points":points}]);
    } else if let Some(marks) = value.get("marks").filter(|v| v.is_array()) {
        body["marks"] = marks.clone();
    } else {
        return Err(bad.into());
    }
    Ok(body)
}

// Consume only closed JSON string values in the trailing steps array.
// No free-form text or partial escape sequence may become a native label.
// Missing stream metadata simply falls back to a normal final proposal.
fn prefix(text: &str) -> Option<Value> {
    if !text.contains("\"steps\"") {
        return None;
    }
    for (index, _) in text.rmatch_indices('"').take(4) {
        let candidate = format!("{}]}}}}", &text[..=index]);
        let Ok(mut value) = serde_json::from_str::<Value>(&candidate) else {
            continue;
        };
        if value.as_object()?.len() != 1 {
            return None;
        }
        let flow = value.get_mut("flow")?;
        let count = flow["count"].as_u64()?;
        let steps = flow["steps"].as_array()?;
        if flow.as_object()?.len() != 3
            || !(2..=5).contains(&count)
            || steps.is_empty()
            || steps.len() > count as usize
            || !steps.iter().all(Value::is_string)
            || flow["area"].as_array()?.len() != 4
        {
            return None;
        }
        return Some(flow.take());
    }
    None
}

struct Draft {
    base: Value,
    shown: usize,
    first: Option<Duration>,
}
impl Draft {
    fn show(&mut self, flow: Value, started: Instant) -> Result<(), String> {
        let n = rows(&flow["steps"]).len();
        if n <= self.shown {
            return Ok(());
        }
        let mut draft = self.base.clone();
        draft["draft_flow"] = flow;
        let ack = canvas::send(&draft)?;
        if ack["status"] != "streaming" {
            return Err("Preview was not accepted.".into());
        }
        self.shown = n;
        self.first.get_or_insert_with(|| started.elapsed());
        Ok(())
    }
}
impl Drop for Draft {
    fn drop(&mut self) {
        if self.shown > 0 {
            self.base["cancel_draft"] = json!(true);
            let _ = canvas::send(&self.base);
        }
    }
}

/// Keep the map small enough to answer quickly. Marks that the request names in
/// full go first, then ones that share a word with it, then the newest of each
/// kind. The rest are counted.
fn fit(map: &mut Value, request: &str, limit: usize) {
    let request = request.to_lowercase();
    let asked: Vec<_> = words(&request).collect();
    let far = |row: &Value| {
        let label = row["label"].as_str().or(row["text"].as_str());
        let label = label.unwrap_or_default().to_lowercase();
        let name: Vec<_> = words(&label).collect();
        if !name.is_empty() && asked.windows(name.len()).any(|said| said == name) {
            return 0;
        }
        // "payment" for Payments, or a language that puts no spaces in between.
        let part = |a: &str, b: &str| b.chars().count() > 1 && a.contains(b);
        let long = |w: &&&str| w.chars().count() > 3 || !w.is_ascii();
        if name.iter().any(|w| part(&request, w))
            || asked.iter().filter(long).any(|w| part(&label, w))
        {
            return 1;
        }
        2
    };
    let Some(lists) = map.as_object_mut() else {
        return;
    };
    let mut order = vec![];
    for (key, list) in lists.iter().filter(|(key, _)| *key != "free") {
        let all = rows(list);
        for (i, row) in all.iter().enumerate() {
            order.push((far(row), all.len() - i, key.clone(), i));
        }
    }
    order.sort_unstable();
    let mut size = 0;
    let mut dropped = std::collections::HashSet::new();
    for (_, _, key, i) in order {
        size += lists[&key][i].to_string().len() + 1;
        if size > limit {
            dropped.insert((key, i));
        }
    }
    if dropped.is_empty() {
        return;
    }
    for (key, list) in lists.iter_mut() {
        let mut i = 0;
        if let Some(list) = list.as_array_mut() {
            list.retain(|_| {
                i += 1;
                !dropped.contains(&(key.clone(), i - 1))
            });
        }
    }
    let before = lists.get("left_out").and_then(Value::as_u64).unwrap_or(0);
    lists.insert("left_out".into(), json!(before + dropped.len() as u64));
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
}

/// Could this label be a request? A lone word such as "yes" on an arrow, or a
/// few words inside a box, name a part of the drawing. A note after each of
/// those would be noise. Anything longer gets one, wherever it is.
fn may_ask(packet: &Value, id: &str, words: &str) -> bool {
    let count = words.split_whitespace().count();
    let notes = packet["map"].as_object().map(|map| map.get("notes"));
    let boxed = notes.is_some_and(|notes| {
        let mut notes = notes.map(rows).unwrap_or_default().iter();
        !notes.any(|note| note["id"] == id)
    });
    if boxed {
        return count > 3 || words.chars().count() > 30;
    }
    count > 1 || !words.is_ascii()
}

fn context(packet: &Value, instruction: &str) -> Result<String, String> {
    let mut board = packet.clone();
    if board.get("map").is_some() {
        let said = rows(&packet["timeline"]).iter().map(|row| &row["say"]);
        let request: Vec<_> = rows(&packet["typed_text"])
            .iter()
            .chain(rows(&packet["spoken_requests"]))
            .chain(said)
            .filter_map(Value::as_str)
            .collect();
        fit(&mut board["map"], &request.join(" "), MAX_MAP);
    }
    if let Some(fields) = board.as_object_mut() {
        for field in ["board", "revision", "batch"] {
            fields.remove(field);
        }
    }
    // Very long labels can fill the prompt. Leave out the oldest rows, and
    // count them, but never the words that asked or the newest row.
    let asked = |row: &Value| row["say"].is_string() && row["id"] == packet["trigger"];
    loop {
        let prompt = json!({"request":instruction,"board":board}).to_string();
        if prompt.len() <= MAX_BYTES * 2 {
            return Ok(prompt);
        }
        let old = rows(&board["timeline"]).split_last();
        let Some(i) = old.and_then(|(_, old)| old.iter().position(|row| !asked(row))) else {
            // Their words matter more than the map.
            if board
                .as_object_mut()
                .is_some_and(|b| b.remove("map").is_some())
            {
                continue;
            }
            return Err("The live context is too large. Try a smaller request.".into());
        };
        board["timeline"].as_array_mut().unwrap().remove(i);
        board["omitted"] = json!(board["omitted"].as_u64().unwrap_or(0) + 1);
    }
}

// Local commands are opt-in through the built-in watcher. A caller's own
// watch policy always goes to their agent, even for an exact phrase.
fn pointer(packet: &Value, id: &str) -> Option<Value> {
    let trigger = packet.get("trigger")?.as_str()?;
    let cue = rows(&packet["timeline"])
        .iter()
        .filter(|r| r["id"] == trigger && r["context"] != true)
        .filter_map(|r| r["say"].as_str())
        .collect::<Vec<_>>()
        .join(" ");
    canvas::voice_pointer(packet, cue, id.into())
}

fn captions(packet: &Value) -> impl Iterator<Item = &str> {
    rows(&packet["timeline"])
        .iter()
        .filter(|r| r["say"].is_string() && r["context"] != true)
        .filter_map(|r| r["id"].as_str())
}

// A normal chat may ask to follow the pen without sending speech.
// A kept proposal, an undo, or context carried over from the last page
// must never ask the agent for another drawing.
// The laser leaves nothing on the page, so a pause after it is not drawing.
fn human_ink(packet: &Value, laser: bool) -> Option<&str> {
    human_inks(packet, laser).next_back()
}

fn human_inks(packet: &Value, laser: bool) -> impl DoubleEndedIterator<Item = &str> {
    rows(&packet["timeline"]).iter().filter_map(move |entry| {
        if entry["source"] == "agent"
            || entry["context"] == true
            || entry.get("piece_of").is_some()
            || (entry["ink"] == "point" && !laser)
            || !matches!(
                entry["ink"].as_str(),
                Some("label" | "stroke" | "circle" | "arrow" | "box" | "point" | "pin")
            )
        {
            return None;
        }
        entry["id"].as_str()
    })
}

// Don't spend a provider turn on each edge of one small joined gesture.
// A complete circle can be acted on immediately, even after many segments.
fn settle_ms(delta: &Value) -> u64 {
    let mark = &delta["last_user_mark"];
    if mark["loop"] == true {
        return 40;
    }
    if mark["kind"] == "pen"
        && mark["bounds"][2].as_f64().is_some_and(|w| w < 75.0)
        && mark["bounds"][3].as_f64().is_some_and(|h| h < 75.0)
    {
        return 450;
    }
    150
}

fn ink_only(packet: &mut Value) {
    if let Some(events) = packet["timeline"].as_array_mut() {
        events.retain(|row| row["ink"].is_string() && row.get("say").is_none());
    }
}

#[derive(Default)]
struct Turn {
    cue: String,
    retried: bool,
    // A review is open. Ask again once it is over.
    waiting: bool,
    // The app was still saving, so nothing has gone to the agent yet.
    unsaved: bool,
    // The person was told that their request is next. Everything they say
    // stays in `said` until it is answered. With --follow that holds however
    // much they draw. With --watch, drawing during the reply can drop it,
    // and they are asked to repeat it.
    promised: bool,
    said: Vec<(String, String)>,
}

impl Turn {
    fn follow(&mut self, delta: &Value) -> bool {
        if let Some(id) = captions(delta).last() {
            if !self.promised {
                self.said.clear();
            }
            for row in rows(&delta["timeline"]) {
                let (Some(id), Some(words)) = (row["id"].as_str(), row["say"].as_str()) else {
                    continue;
                };
                if row["context"] == true {
                    continue;
                }
                // Ink can split one phrase into parts with the same ID.
                match self.said.last_mut() {
                    Some((last, text)) if last == id => {
                        text.push(' ');
                        text.push_str(words);
                    }
                    _ => self.said.push((id.into(), words.into())),
                }
            }
            self.cue = id.into();
            self.retried = false;
            self.waiting = false;
        } else if self.waiting
            || self.unsaved
            || (!self.cue.is_empty() && rows(&delta["timeline"]).is_empty())
        {
            // Ink during a review or a save doesn't use up the one retry. Neither does
            // a touch that left no mark but still cancelled the last try.
        } else if !self.cue.is_empty() && !self.retried {
            // Finish a circle after speaking. Re-plan once against the new
            // coordinates, never replay the old agent reply on fresh ink.
            self.retried = true;
        } else {
            *self = Self::default();
            return false;
        }
        true
    }

    // True the first time, so the person hears once that it is saved.
    fn hold(&mut self) -> bool {
        self.promised = true;
        !std::mem::replace(&mut self.waiting, true)
    }
}

pub fn pair(args: &[String]) -> Result<(), String> {
    let mut source = Feed::default();
    let result = pairing(args, &mut source);
    if source.board.is_some()
        && args
            .get(1)
            .is_some_and(|a| ["--watch", "--watch-ink", "--follow"].contains(&a.as_str()))
        && matches!(result.as_ref(), Err(e) if e == OFF || e == CHANGED)
    {
        eprintln!("Co-draw ended or the active surface changed. Watch stopped.");
        return Ok(());
    }
    result
}

fn skipped(reason: &str) {
    if std::env::var_os("GRAPHO_WATCH_TOKEN").is_some() {
        println!("{reason}");
    } else {
        println!("{}", json!({"status":"skipped","reason":reason}));
    }
}

fn pairing(args: &[String], source: &mut Feed) -> Result<(), String> {
    let watch_ink = args.get(1).is_some_and(|arg| arg == "--watch-ink");
    let draw_ink = args.get(1).is_some_and(|arg| arg == "--draw-ink");
    let follow = args.get(1).is_some_and(|arg| arg == "--follow");
    source.whole = follow;
    let (agent, watch, local, instruction) = match args {
        [agent, flag] if flag == "--watch" || follow => (
            agent,
            true,
            true,
            "Follow the newest shared spoken request. Draw only when asked.",
        ),
        [agent, prompt] => (agent, false, false, prompt.as_str()),
        [agent, _, prompt] if draw_ink => (agent, false, false, prompt.as_str()),
        [agent, flag, prompt] if flag == "--watch" || watch_ink => {
            (agent, true, false, prompt.as_str())
        }
        _ => return Err(USAGE.into()),
    };
    if !matches!(agent.as_str(), "codex" | "claude")
        || instruction.trim().is_empty()
        || instruction.starts_with("--")
        || instruction.len() > 4096
    {
        return Err(USAGE.into());
    }
    let mut packet = source.snapshot()?;
    if draw_ink {
        ink_only(&mut packet);
    }
    let mut session = None;
    if watch {
        // The Mac menu pins this child to the session that the user chose.
        // A delayed launch must never attach to a new surface or board.
        let app_token = std::env::var("GRAPHO_WATCH_TOKEN").ok();
        if app_token
            .as_ref()
            .is_some_and(|token| packet["board"] != *token)
        {
            return Err(CHANGED.into());
        }
        session = Some(Session::open(agent)?);
        if app_token.is_some() {
            println!("watching");
        }
        if watch_ink {
            eprintln!("Watching ink · {agent} · marks, labels and any circled control names you share · Ctrl-C stops.");
        } else if follow {
            eprintln!("Following your ink, typed requests and new shared captions on this surface. Sending the labels and layout of everything drawn here, recent changes, laser positions and any circled control names you share to {agent}. Ctrl-C stops.");
        } else {
            eprintln!("Waiting for new shared final captions on this surface. Sending recent board context to {agent}. Ctrl-C stops.");
        }
    }
    let mut turn = Turn::default();
    let mut serial = 0u64;
    // The newest mark that a pause has not answered yet. Scrolling or an undo
    // can interrupt the pause without adding a mark of its own.
    let mut unanswered: Option<String> = None;
    let mut typed = Typed::from(source.revision());
    let mut quiet_failures = 0;
    // Marks that --watch-ink has yet to send, because the app was still saving.
    let mut held: Vec<String> = Vec::new();
    // Every mark since the last answer. The newest may be undone.
    let mut drawn: Vec<String> = Vec::new();
    // The person knows that a suggestion has to go first.
    let mut reviewing = false;
    let mut changing = None;
    // Turns in a row that waited for the app to save, and if the person knows.
    let mut slow = 0u32;
    let mut told = false;
    loop {
        let mut spoken = false;
        // The typed requests that go with this turn.
        let mut asking = Vec::new();
        if watch {
            let delta = match source.page(false)? {
                Some(delta) => delta,
                // Keep, Dismiss or a brief touch may add nothing to the timeline.
                None if !turn.cue.is_empty()
                    || unanswered.is_some()
                    || !held.is_empty()
                    || (follow && !source.waiting(&typed).is_empty()) =>
                {
                    json!({})
                }
                None => continue,
            };
            if !watch_ink {
                let asked = !turn.cue.is_empty();
                let replan = follow && asked && !turn.waiting && captions(&delta).next().is_none();
                spoken = turn.follow(&delta);
                if replan {
                    // They drew while the agent was answering. Keep what they
                    // said and start again when they pause, not at each mark.
                    turn.retried = false;
                    let peek = source.reader.check(source.cursor.as_deref(), 1, PAUSE_MS)?;
                    if peek["active"] == false || peek["reset"] == true {
                        return Err(OFF.into());
                    }
                    if peek["unchanged"] != true {
                        continue;
                    }
                }
                if asked && !spoken {
                    eprintln!("The board is still changing. Repeat your request when ready.");
                    skipped("repeat-request");
                    continue;
                }
            }
            if spoken {
                unanswered = None;
                let delta_end = source.cursor.clone();
                packet = source.snapshot()?;
                if !source.same_head(delta_end) {
                    continue;
                }
                if turn.promised {
                    let words: Vec<_> = turn.said.iter().map(|(_, text)| text).collect();
                    if words.iter().map(|text| text.len()).sum::<usize>() > MAX_HELD {
                        turn = Turn::default();
                        eprintln!(
                            "Too much was said while your request was waiting. Please repeat it."
                        );
                        skipped("repeat-request");
                        continue;
                    }
                    packet["spoken_requests"] = json!(words);
                } else if captions(&packet).last() != Some(turn.cue.as_str()) {
                    turn = Turn::default();
                    eprintln!(
                        "The request has scrolled out of the live timeline. Please repeat it."
                    );
                    skipped("repeat-request");
                    continue;
                }
                packet["trigger"] = json!(turn.cue);
            } else if watch_ink || follow {
                let fresh = human_ink(&delta, !follow).map(String::from);
                let ink = if follow {
                    unanswered = fresh.or(unanswered);
                    let newest = || source.waiting(&typed).pop().map(|r| r.id);
                    unanswered.clone().or_else(newest)
                } else {
                    let marks: Vec<_> = human_inks(&delta, true).map(String::from).collect();
                    if !held.is_empty() {
                        held.extend(marks.clone());
                    }
                    drawn.extend(marks);
                    fresh.or_else(|| held.last().cloned())
                };
                let Some(mut ink) = ink else {
                    continue;
                };
                if delta.get("pending").is_some_and(|p| *p != false) || delta["streaming"] == true {
                    unanswered = None;
                    // Marks made during a review ask for nothing.
                    drawn.clone_from(&held);
                    continue;
                }
                // Wake on the next edge instead of sleeping past the closing
                // segment. Leave the cursor in place for the next iteration.
                let pause = if follow { PAUSE_MS } else { settle_ms(&delta) };
                let peek = source.reader.check(source.cursor.as_deref(), 1, pause)?;
                if peek["active"] == false || peek["reset"] == true {
                    return Err(OFF.into());
                }
                if peek["unchanged"] != true {
                    continue;
                }
                let end = source.cursor.clone();
                packet = source.snapshot()?;
                if !source.same_head(end) {
                    continue;
                }
                if follow {
                    asking = source.waiting(&typed);
                    if typed.fit(&mut asking, MAX_HELD) {
                        eprintln!(
                            "Too much was typed at once. Type the first part again as a new label."
                        );
                        skipped("type-again");
                    }
                }
                // The newest of them may be undone by now.
                let newest = human_ink(&packet, !follow);
                if let Some(id) = held.iter().find(|id| newest == Some(id.as_str())) {
                    ink = id.clone();
                }
                // Typed words stand on their own, even if a later mark was
                // undone or a kept suggestion is now the newest ink.
                if asking.is_empty()
                    && (newest != Some(ink.as_str())
                        || (follow && packet["last_user_mark"].is_null()))
                {
                    unanswered = None;
                    held.clear();
                    drawn.clear();
                    (slow, told) = (0, false);
                    continue;
                }
                ink_only(&mut packet);
                if !asking.is_empty() {
                    let words: Vec<_> = asking.iter().map(|r| &r.words).collect();
                    packet["typed_text"] = json!(words);
                }
                packet["ink_trigger"] = json!(ink);
            } else {
                continue;
            }
        }
        if packet["pending"] != false || packet["streaming"] == true {
            if spoken {
                if turn.hold() {
                    eprintln!(
                        "Keep or dismiss the suggestion. Your request is next{}.",
                        if follow {
                            ""
                        } else {
                            ", unless you draw while the agent is answering"
                        }
                    );
                    skipped("after-review");
                }
                continue;
            }
            if watch {
                unanswered = None;
                if asking.is_empty() && !std::mem::replace(&mut reviewing, true) {
                    eprintln!("Finish the current drawing first.");
                }
                continue;
            }
            return Err("Review the pending drawing first.".into());
        }
        turn.waiting = false;
        reviewing = false;
        // Nobody asked for a reply to a pause, so its failures stay quiet. If
        // the agent tried to draw after they typed, they may be waiting for it.
        let asked_in_text = !asking.is_empty();
        // Their words are on the board already, so say how to ask again.
        let tell = |reason| {
            if asked_in_text {
                skipped(if reason == "needs-circle" {
                    "circle-then-type"
                } else {
                    "type-again"
                });
            } else if spoken || !follow {
                skipped(reason);
            }
        };
        serial += 1;
        let id = format!("pair-{}-{serial}", std::process::id());
        let started = Instant::now();
        let mut draft = Draft {
            base: json!({"board":packet["board"],"revision":packet["revision"],"request_id":id}),
            shown: 0,
            first: None,
        };
        // Several phrases can correct each other, so let the agent weigh them.
        let direct = if local && (!turn.promised || turn.said.len() < 2) {
            pointer(&packet, &id)
        } else {
            None
        };
        let route = if direct.is_some() {
            "local"
        } else {
            agent.as_str()
        };
        let body = if let Some(body) = direct {
            if !source.unchanged()? {
                continue;
            }
            body
        } else {
            let prompt = context(
                &packet,
                if asked_in_text {
                    TYPED
                } else if follow && !spoken {
                    PAUSED
                } else if local && turn.promised {
                    HELD
                } else {
                    instruction
                },
            )?;
            if session.as_mut().is_none_or(Session::expired) {
                session = Some(Session::open(agent)?);
            }
            let Some(client) = session.as_mut() else {
                return Err(OFF.into());
            };
            let mut hold = None;
            let mut preview_unsupported = false;
            let result = client.ask(&prompt, |partial| {
                if let Some(text) = partial {
                    if !preview_unsupported {
                        if let Some(flow) = prefix(text) {
                            if rows(&flow["steps"]).len() > draft.shown {
                                if !source.unchanged()? {
                                    return Ok(false);
                                }
                                // An older app or a tight layout may support
                                // the complete diagram but not this preview.
                                if let Err(e) = draft.show(flow, started) {
                                    if e.starts_with("Canvas busy")
                                        || e.starts_with("The canvas changed")
                                        || (draft.shown > 0 && e.starts_with("Already submitted"))
                                    {
                                        return Ok(false);
                                    }
                                    if draft.shown > 0 {
                                        return Err(e);
                                    }
                                    preview_unsupported = true
                                }
                            }
                        }
                    }
                    Ok(true)
                } else if hold.is_none() {
                    // The first look comes right before the board is sent.
                    let now = source.unsaved()?;
                    hold = Some(now);
                    Ok(now == Hold::Send)
                } else {
                    source.unchanged()
                }
            });
            let saving = hold == Some(Hold::Saving);
            if result.is_ok() && hold != Some(Hold::Send) {
                // Nothing went out. Follow waits for the app as it reads the
                // whole board. The others read less, so they wait here.
                if !watch {
                    if !source.saves_within(SAVING)? {
                        return Err(
                            "Grapho is still saving the last changes, or you are still drawing. Try again."
                                .into(),
                        );
                    }
                    // Someone who goes on drawing asks again.
                    if changing.get_or_insert_with(Instant::now).elapsed() >= SAVING {
                        return Err(CHANGED.into());
                    }
                    packet = source.snapshot()?;
                    if draw_ink {
                        ink_only(&mut packet);
                    }
                    continue;
                }
                if !follow {
                    source.saves_within(BRIEF)?;
                }
                // Go around again, with a fresh look at the board. What they
                // asked stays unanswered, so it goes once this is over. Most
                // saves take a moment, so the first wait is not worth a note.
                if watch_ink {
                    held = drawn.clone();
                }
                turn.unsaved = !follow;
                slow += u32::from(saving);
                if slow > 1 && !told && (spoken || asked_in_text || watch_ink) {
                    told = true;
                    // Whatever they say from here on goes along with it.
                    turn.promised |= spoken;
                    eprintln!("Still saving the last changes. Your request goes after that.");
                    skipped("still-saving");
                }
                continue;
            }
            (slow, told) = (0, false);
            turn.unsaved = false;
            held.clear();
            drawn.clear();
            let answer = match result {
                // One failed reply to a pause is no reason to interrupt. Two
                // in a row mean that the agent itself needs attention.
                Err(e)
                    if follow
                        && !spoken
                        && quiet_failures == 0
                        && ![OFF, CHANGED, ISOLATION].contains(&e.as_str()) =>
                {
                    eprintln!("{e}");
                    quiet_failures += 1;
                    // Typed words are still unanswered, so they get one more try.
                    unanswered = None;
                    session = None;
                    continue;
                }
                other => other?,
            };
            let Some(reply) = answer else {
                drop(draft);
                session = None;
                if !watch {
                    return Err(CHANGED.into());
                }
                if asked_in_text && source.unchanged()? && typed.refuse(&asking) {
                    eprintln!("The canvas stayed busy. Type your request again as a new label.");
                    skipped("type-again");
                    unanswered = None;
                    continue;
                }
                eprintln!("The live timeline changed. Skipping the older reply.");
                continue;
            };
            if !source.unchanged()? {
                if !watch {
                    return Err(CHANGED.into());
                }
                continue;
            }
            let mut body = match request(&packet, &reply) {
                Err(e) if watch => {
                    turn = Turn::default();
                    unanswered = None;
                    typed.answer(&asking);
                    eprintln!("{e}");
                    tell("retry-drawing");
                    continue;
                }
                other => other?,
            };
            if !body.is_null() {
                body["request_id"] = json!(id)
            }
            body
        };
        let asked = std::mem::take(&mut turn);
        unanswered = None;
        quiet_failures = 0;
        if body.is_null() {
            typed.answer(&asking);
            if asked.promised {
                skipped("nothing-to-draw");
            } else if asking.iter().any(|r| may_ask(&packet, &r.id, &r.words)) {
                // Never leave a request without an answer, even if the agent
                // took it for a heading or could not find what it names.
                skipped("nothing-drawn");
            } else {
                println!("{}", json!({"status":"skipped"}));
            }
        } else {
            let sent = canvas::send(&body);
            // The board moved on or another suggestion got there first. The
            // typed words are still unanswered, so they go again.
            if asked_in_text
                && sent.as_ref().is_err_and(|e| {
                    let again = [
                        "Canvas busy",
                        "The canvas changed",
                        "Already submitted",
                        "A suggestion is waiting",
                        "Review the pending",
                        "A different drawing is in progress",
                    ];
                    again.iter().any(|start| e.starts_with(start))
                })
            {
                if typed.refuse(&asking) {
                    eprintln!("The canvas stayed busy. Type your request again as a new label.");
                    skipped("type-again");
                }
                continue;
            }
            typed.answer(&asking);
            let result = match sent {
                Err(e) if watch && e.starts_with("No clear loop") => {
                    eprintln!("{e}");
                    tell("needs-circle");
                    continue;
                }
                // Another agent's suggestion got there first.
                Err(e)
                    if spoken
                        && (e.starts_with("A suggestion is waiting")
                            || e.starts_with("Review the pending")) =>
                {
                    eprintln!("{e}");
                    turn = asked;
                    if turn.hold() {
                        skipped("after-review");
                    }
                    continue;
                }
                Err(e)
                    if watch
                        && (e.starts_with("Canvas busy")
                            || e.starts_with("The canvas changed")
                            || e.starts_with("Already submitted")) =>
                {
                    if asked.promised {
                        turn = asked;
                        continue;
                    }
                    eprintln!("The canvas changed. Repeat your request when ready.");
                    if spoken {
                        skipped("repeat-request");
                    }
                    continue;
                }
                // The app explains each refusal in its own words, so don't list
                // them here. If the board has closed, the next read ends this.
                Err(e) if watch && !e.starts_with("Start a new Co-draw session") => {
                    eprintln!("{e}");
                    tell("retry-drawing");
                    continue;
                }
                other => other?,
            };
            draft.shown = 0;
            let elapsed = started.elapsed();
            println!(
                "{}",
                json!({"status":result["status"],"suggested":result["suggested"],"route":route,
                "streamed":draft.first.is_some(),"first_ink_ms":draft.first.unwrap_or(elapsed).as_millis(),"elapsed_ms":elapsed.as_millis()})
            );
        }
        if !watch {
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn settle_waits_for_small_segments_but_releases_closed_loops() {
        let mut d = json!({"last_user_mark":{"kind":"pen","loop":false,"bounds":[780,250,9,39]}});
        assert_eq!(settle_ms(&d), 450);
        d["last_user_mark"]["bounds"][2] = json!(218);
        assert_eq!(settle_ms(&d), 150);
        d["last_user_mark"]["loop"] = json!(true);
        assert_eq!(settle_ms(&d), 40);
        assert_eq!(settle_ms(&json!({})), 150);
    }

    #[test]
    fn long_labels_shorten_the_board_and_never_the_request() {
        let row = |i| json!({"id":format!("s{i}"),"ink":"label","label":"語".repeat(600)});
        let timeline: Vec<_> = (0..24).map(row).collect();
        let typed = vec!["語".repeat(600); 4];
        let packet = json!({"timeline":timeline,"typed_text":typed,"omitted":3});
        let prompt = context(&packet, TYPED).unwrap();
        assert!(prompt.len() <= MAX_BYTES * 2);
        let sent: Value = serde_json::from_str(&prompt).unwrap();
        let left = rows(&sent["board"]["timeline"]);
        assert_eq!(left.last().unwrap()["id"], "s23");
        assert_eq!(sent["board"]["omitted"], 3 + 24 - left.len());
        assert_eq!(rows(&sent["board"]["typed_text"]).len(), 4);
        // A spoken request is itself one of the rows, and can be in parts.
        let mut packet = packet;
        packet["trigger"] = json!("c2");
        let said = [("c1", "Hello."), ("c2", "Add a"), ("c2", "border.")];
        let said = said.map(|(id, words)| json!({"id":id,"say":words}));
        packet["timeline"]
            .as_array_mut()
            .unwrap()
            .splice(0..0, said);
        let sent: Value = serde_json::from_str(&context(&packet, HELD).unwrap()).unwrap();
        let left = rows(&sent["board"]["timeline"]);
        let said: Vec<_> = left.iter().filter_map(|row| row["say"].as_str()).collect();
        assert_eq!(said, ["Add a", "border."]);
        assert_eq!(left.last().unwrap()["id"], "s23");
        assert_eq!(sent["board"]["omitted"], 3 + 27 - left.len());
        assert!(context(&json!({}), &"x".repeat(MAX_BYTES * 2)).is_err());
    }

    #[test]
    fn a_crowded_map_keeps_what_the_request_names() {
        let row = |i| json!({"id":format!("b{i}"),"label":format!("Step {i}"),"rect":[0,0,9,9]});
        let mut boxes: Vec<_> = (0..900).map(row).collect();
        boxes[0]["label"] = json!("Payments");
        let packet = json!({"timeline":[{"id":"t1","ink":"label"}],
            "typed_text":["add a receipts box after payments"],
            "map":{"boxes":boxes,"notes":[{"id":"t9","text":"old"}],"free":[[1,2,3,4]]}});
        let prompt = context(&packet, TYPED).unwrap();
        assert!(prompt.len() < MAX_BYTES);
        let sent: Value = serde_json::from_str(&prompt).unwrap();
        let map = &sent["board"]["map"];
        let kept = rows(&map["boxes"]);
        assert_eq!(kept[0]["label"], "Payments");
        assert_eq!(kept.last().unwrap()["id"], "b899");
        let left = kept.len() + rows(&map["notes"]).len();
        assert_eq!(map["left_out"], 901 - left);
        assert_eq!(map["free"], json!([[1, 2, 3, 4]]));
        // An old box with a full name beats newer ones that only share a word.
        for (name, request) in [
            ("Step 0", "add a box after step 0"),
            ("A", "connect A to B"),
            ("付款", "在付款后面添加收据"),
        ] {
            let mut packet = packet.clone();
            packet["map"]["boxes"][0]["label"] = json!(name);
            packet["typed_text"] = json!([request]);
            let sent: Value = serde_json::from_str(&context(&packet, TYPED).unwrap()).unwrap();
            assert_eq!(sent["board"]["map"]["boxes"][0]["label"], name);
        }
        // A small map goes whole and says nothing about missing marks.
        let small = json!({"map":{"boxes":[{"id":"b1","label":"Cart"}]}});
        let sent: Value = serde_json::from_str(&context(&small, PAUSED).unwrap()).unwrap();
        assert_eq!(sent["board"]["map"], small["map"]);
    }

    #[test]
    fn the_whole_board_is_read_only_when_it_can_be_sent() {
        let follow = Feed {
            whole: true,
            ..Feed::default()
        };
        let read = |feed: &Feed, latest: bool, view: Value| {
            let mut packet = json!({});
            let mut reads = 0;
            feed.add_map(latest, &view, &mut packet, || {
                reads += 1;
                Some(json!({"boxes":[]}))
            });
            assert_eq!(packet.get("map").is_some(), reads == 1);
            reads
        };
        assert_eq!(read(&follow, true, json!({"pending":false})), 1);
        for view in [
            json!({"pending":true}),
            json!({"pending":false,"streaming":true}),
            json!({"pending":false,"saving":true}),
        ] {
            assert_eq!(read(&follow, true, view), 0);
        }
        // A look for changes, and every mode but Follow, never needs it.
        assert_eq!(read(&follow, false, json!({"pending":false})), 0);
        assert_eq!(read(&Feed::default(), true, json!({"pending":false})), 0);
    }

    #[test]
    fn only_words_that_may_ask_for_a_drawing_get_a_note() {
        let packet = json!({"map":{"notes":[{"id":"t2"},{"id":"t3"},{"id":"t4"}]}});
        assert!(may_ask(&packet, "t2", "connect them"));
        assert!(may_ask(&packet, "t3", "添加退款框"));
        assert!(!may_ask(&packet, "t4", "yes"));
        assert!(!may_ask(&packet, "t1", "Card check"));
        // A sentence inside a box or a page frame is still a request.
        assert!(may_ask(&packet, "t1", "add a login button here"));
        assert!(!may_ask(&json!({"map":{}}), "t1", "Card check"));
        // Without a map there is no telling, so say it.
        assert!(may_ask(&json!({}), "t1", "Card check"));
    }

    #[test]
    fn short_pen_reply_uses_the_same_review_batch() {
        let mut packet = json!({"board":"test","revision":3,"pending":false});
        let reply = r#"{"pen":[[10,30],[14,28],[19,32]]}"#;
        let body = request(&packet, reply).unwrap();
        assert_eq!(
            body["marks"],
            json!([{"kind":"pen","points":[[10,30],[14,28],[19,32]]}])
        );
        assert_eq!(body["revision"], 3);
        assert!(request(&packet, r#"{"pen":[],"skip":true}"#).is_err());
        packet["pending"] = json!(true);
        assert!(request(&packet, reply).is_err());
    }

    #[test]
    fn following_ink_never_loops_or_includes_speech() {
        let mut packet = json!({"timeline":[
            {"id":"a","source":"agent","ink":"stroke"},
            {"id":"b","ink":"circle","context":true},
            {"id":"c","ink":"undo"},
            {"id":"d","say":"private words"}
        ]});
        assert_eq!(human_ink(&packet, true), None);
        packet["timeline"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id":"e","ink":"stroke"}));
        assert_eq!(human_ink(&packet, true), Some("e"));
        ink_only(&mut packet);
        assert!(!packet.to_string().contains("private words"));
        assert_eq!(human_ink(&packet, true), Some("e"));
    }

    #[test]
    fn only_complete_step_names_become_preview_ink() {
        let start = r#"{"flow":{"area":[80,365,850,100],"count":3,"steps":["Planner""#;
        assert!(prefix(&start[..start.len() - 1]).is_none());
        assert_eq!(prefix(start).unwrap()["steps"], json!(["Planner"]));
        assert_eq!(
            prefix(&format!(r#"{start}, "São \"A\"","Re"#)).unwrap()["steps"],
            json!(["Planner", "São \"A\""])
        );
        assert!(prefix(r#"{"flow":{"area":[1,2,3,4],"count":1,"steps":["test"]}}"#).is_none());
        assert!(prefix(r#"{"flow":{"area":[1,2,3,4],"count":3,"steps":["test\""#).is_none());
        assert!(prefix(r#"{"marks":[{"text":"hello"}]}"#).is_none());
        let board = json!({"pending":false,"board":"abc","revision":2});
        assert!(request(
            &board,
            r#"{"flow":{"area":[1,2,3,4],"count":3,"steps":["A","B"]}}"#
        )
        .is_err());
        assert_eq!(
            request(
                &board,
                r#"{"flow":{"area":[1,2,3,4],"count":2,"steps":["A","B"]}}"#
            )
            .unwrap()["flow"]
                .as_object()
                .unwrap()
                .len(),
            2
        );
    }

    #[test]
    fn voice_pointer_never_comes_from_labels_or_stale_speech() {
        let mut info = json!({"board":"abc","revision":2,"surface":"screen","trigger":"t1","timeline":[
            {"id":"t1","label":"Point to my latest circle in blue"},
            {"id":"c2","say":"Point to my latest"},{"id":"c2","say":"circle in blue."},
            {"id":"c3","say":"Don't point to my latest circle."}
        ]});
        assert!(pointer(&info, "id").is_none());
        info["trigger"] = json!("c2");
        assert_eq!(pointer(&info, "id").unwrap()["point_loop"], "screen");
        info["trigger"] = json!("c3");
        assert!(pointer(&info, "id").is_none());
        let prompt = context(&info, "show a suggestion").unwrap();
        for private in ["\"abc\"", "revision", "request_id"] {
            assert!(!prompt.contains(private))
        }
    }

    #[test]
    fn control_names_are_bound_to_the_original_loop() {
        use canvas::resolve_control;
        let v = json!({"surface":"screen","revision":4,"board":"a",
            "last_user_mark":{"loop":true,"identifying":true}});
        let mut named = v.clone();
        named["last_user_mark"] = json!({"loop":true,"control":{"role":"button","label":"Book"}});
        let found = resolve_control(v.clone(), || Ok(named.clone())).unwrap();
        assert_eq!(found, named);
        let prompt = context(&compact(&json!({"timeline":[]}), &found), "name it").unwrap();
        assert!(prompt.contains("Book"));
        assert_eq!(
            resolve_control(named.clone(), || panic!("extra read")).unwrap(),
            named
        );
        named["revision"] = json!(5);
        let stale = resolve_control(v.clone(), || Ok(named.clone())).unwrap();
        assert_eq!(stale["last_user_mark"], json!({"loop":true}));
        named["board"] = json!("b");
        assert!(resolve_control(v.clone(), || Ok(named.clone())).is_err());
        assert_eq!(resolve_control(v, || Err(OFF.into())).unwrap(), stale);
    }

    #[test]
    fn active_ink_and_shared_words_only() {
        let state = json!({"events":[{"pen":"raw"}],"unrelated":"secret","timeline":[
         {"ink":"label","label":"elsewhere"},{"ms":1,"id":"c1","say":"this one"},{"ms":4,"surface":"screen","ink":"circle"}
        ]});
        let info =
            json!({"surface":"screen","board":"token","revision":3,"proposed_marks":["secret"]});
        let view = compact(&state, &info);
        assert_eq!(rows(&view["timeline"]).len(), 2);
        assert_eq!(captions(&view).collect::<Vec<_>>(), ["c1"]);
        assert!(
            captions(&json!({"timeline":[{"id":"c2","say":"old","context":true}]}))
                .next()
                .is_none()
        );
        for s in ["elsewhere", "raw", "secret"] {
            assert!(!view.to_string().contains(s))
        }
    }

    #[test]
    fn a_newer_caption_between_delta_and_refresh_cannot_be_swallowed() {
        let mut feed = Feed {
            cursor: Some("demo:1".into()),
            ..Feed::default()
        };
        let mut turn = Turn::default();
        assert!(turn
            .follow(&json!({"timeline":[{"id":"c1","say":"Point to my latest circle in blue."}]})));
        let after_first = feed.cursor.clone();
        feed.cursor = Some("demo:2".into());
        assert!(!feed.same_head(after_first));
        assert_eq!(feed.cursor.as_deref(), Some("demo:1"));
        assert!(turn.follow(&json!({"timeline":[{"id":"c2","say":"Don't point."}]})));
        feed.cursor = Some("demo:2".into());
        assert!(feed.same_head(Some("demo:2".into())));
        assert_eq!(turn.cue, "c2");
    }
    #[test]
    fn a_late_circle_can_refresh_one_current_utterance() {
        let mut turn = Turn::default();
        let ink = json!({"timeline":[{"id":"p1","ink":"circle"}]});
        let cue = |n| json!({"timeline":[{"id":format!("c{n}"),"say":"this"}]});
        assert!(!turn.follow(&ink));
        assert!(turn.follow(&cue(1)));
        assert!(turn.follow(&ink));
        assert_eq!(turn.cue, "c1");
        assert!(turn.follow(&cue(2)));
        assert!(turn.follow(&ink));
        assert_eq!(turn.cue, "c2");
        assert!(!turn.follow(&ink));
        assert!(turn.cue.is_empty());
    }

    #[test]
    fn a_touch_without_a_mark_keeps_the_request_and_its_retry() {
        let mut turn = Turn::default();
        assert!(turn.follow(&json!({"timeline":[{"id":"c1","say":"Add a step."}]})));
        assert!(turn.follow(&json!({})) && turn.follow(&json!({})));
        assert!(!turn.retried);
        assert!(!Turn::default().follow(&json!({})));
        let laser = json!({"timeline":[{"id":"p1","ink":"point"}]});
        assert_eq!(human_ink(&laser, true), Some("p1"));
        assert_eq!(human_ink(&laser, false), None);
    }

    #[test]
    fn a_request_made_during_a_review_is_kept_until_it_is_answered() {
        let mut turn = Turn::default();
        let kept = json!({"timeline":[{"id":"a1","source":"agent","ink":"stroke"}]});
        assert!(turn.follow(&json!({"timeline":[{"id":"c1","say":"Add a step."}]})));
        assert!(turn.hold());
        // Each quiet poll and the kept suggestion itself must not drop it.
        for delta in [json!({}), kept.clone(), kept, json!({})] {
            assert!(turn.follow(&delta));
            assert!(!turn.hold());
        }
        assert_eq!(turn.cue, "c1");
        // Later words don't push it out, and the person hears about those too.
        assert!(turn.follow(&json!({"timeline":[{"id":"c2","say":"Two steps."}]})));
        assert!(turn.hold());
        // Still true once the review ends and the agent is working on it.
        turn.waiting = false;
        assert!(turn.follow(&json!({"timeline":[{"id":"c3","say":"Okay,"},
            {"id":"p9","ink":"stroke"},{"id":"c3","say":"keep that."}]})));
        let words: Vec<_> = turn.said.iter().map(|(_, text)| text.as_str()).collect();
        assert_eq!(words, ["Add a step.", "Two steps.", "Okay, keep that."]);
        // Once answered, new words start afresh.
        turn = Turn::default();
        for id in ["c4", "c5"] {
            assert!(turn.follow(&json!({"timeline":[{"id":id,"say":"Point here."}]})));
            assert_eq!(turn.said.len(), 1);
        }
    }

    #[test]
    fn drawing_cannot_retarget_or_bypass_review() {
        let mut board = json!({"surface":"screen","board":"abc","revision":7,"pending":false,"last_user_mark":{"loop":true}});
        let p = request(&board, r#"{"point":true}"#).unwrap();
        assert_eq!(p["board"], "abc");
        assert_eq!(p["point_loop"], "screen");
        assert_eq!(p["revision"], 7);
        assert!(request(&board, r#"{"skip":true}"#).unwrap().is_null());
        for s in [
            r#"{"board":"evil","point":true}"#,
            r#"{"marks":[],"flow":{}}"#,
            r#"{"revision":8}"#,
            r#"{"move":[1,2]}"#,
            "[]",
            "not JSON",
        ] {
            assert!(request(&board, s).is_err())
        }
        board["pending"] = json!(true);
        assert!(request(&board, r#"{"point":true}"#).is_err());
        board["pending"] = json!(false);
        board["last_user_mark"]["loop"] = json!(false);
        assert_eq!(
            request(&board, r#"{"point":true}"#).unwrap()["point_loop"],
            "screen"
        );
        assert!(pair(&["sh".into(), "example".into()]).is_err());
        assert!(pair(&["claude".into(), "--invalid".into()]).is_err());
    }
}
