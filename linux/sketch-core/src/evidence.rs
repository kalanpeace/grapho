//! Voice Sketch drawing/1 reducer and read-only projections. No display or media access.
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

mod alignment;
mod context;
mod geometry;
mod inkml;
mod notation;
#[cfg(test)]
mod tests;
mod typed;

pub use context::{brief, compact, focus, focus_checked, references, references_checked};
pub use inkml::{inkml, inkml_exact};
pub use notation::notation;
pub use typed::{Request, Typed};

/// Stable IDs shared by lightweight viewport indexes and full session exports.
pub fn mark_prefix(tool: &str) -> char {
    match tool {
        "box" => 'b',
        "arrow" => 'a',
        "pen" => 'p',
        "pin" => 'm',
        "text" => 't',
        "laser" => 'l',
        _ => 'u',
    }
}

fn array(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}
// A blue stroke can be human ink. Preserve explicit agent provenance only.
fn copy_agent_source(from: &Value, to: &mut Value) {
    if from["source"] != "agent" {
        return;
    }
    to["source"] = json!("agent");
    let batch = text(&from["agent_batch"]);
    if (1..=64).contains(&batch.len())
        && batch
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        to["agent_batch"] = json!(batch);
    }
}

fn number(v: &Value) -> f64 {
    v.as_f64().unwrap_or_default()
}
fn ms(v: &Value) -> i64 {
    // Keep arithmetic on imported time fields within range.
    v.as_i64()
        .unwrap_or_else(|| number(v) as i64)
        .clamp(i64::MIN / 8, i64::MAX / 8)
}
fn start(e: &Value) -> i64 {
    ms(&e["start_ms"])
}
fn end(e: &Value) -> i64 {
    ms(&e["end_ms"])
}
fn id(e: &Value) -> &str {
    text(&e["id"])
}
fn op(e: &Value) -> &str {
    text(&e["op"])
}
fn kind(e: &Value) -> &str {
    text(&e["type"])
}
fn surface(e: &Value) -> &str {
    text(&e["surface"])
}
fn diff(a: &Value, b: &Value) -> Value {
    match (a.as_i64(), b.as_i64()) {
        (Some(a), Some(b)) => json!(a.saturating_sub(b)),
        _ => json!(number(a) - number(b)),
    }
}
fn same_coords(a: &Value, b: &Value) -> bool {
    array(a).len() == array(b).len()
        && array(a)
            .iter()
            .zip(array(b))
            .all(|(x, y)| number(x) == number(y))
}
fn rounded_view(v: &Value) -> Value {
    Value::Array(
        array(v)
            .iter()
            .map(|x| {
                if x.is_f64() {
                    json!(format!("{:.5}", number(x))
                        .parse::<f64>()
                        .unwrap_or_default())
                } else {
                    x.clone()
                }
            })
            .collect(),
    )
}
fn between(a: &Value, b: &Value) -> Value {
    json!({"x":a[0],"y":a[1],"width":diff(&b[0],&a[0]),"height":diff(&b[1],&a[1])})
}
fn merge(dst: &mut Value, src: Value) {
    if let (Some(map), Value::Object(other)) = (dst.as_object_mut(), src) {
        map.extend(other)
    }
}

fn position(v: &Value) -> Option<usize> {
    usize::try_from(v.as_u64()?).ok()
}
/// Show a new mark. A piece of a cut mark takes the place of its original.
pub fn place<T>(shown: &mut Vec<T>, mark: T, row: &Value) {
    let at = position(&row["at"]).unwrap_or(shown.len());
    shown.insert(at.min(shown.len()), mark);
}
/// Move one mark out of the visible stack by position. The erased stack
/// outlives later drawing, so an undone erase can return to the same place.
/// Returns None and changes nothing for a missing or stale position.
pub fn erase<T>(shown: &mut Vec<T>, erased: &mut Vec<T>, row: &Value) -> Option<usize> {
    let at = position(&row["at"]).filter(|&at| at < shown.len())?;
    erased.push(shown.remove(at));
    Some(at)
}
/// The optional from counts back from the most recently erased mark. It lets
/// an undo exchange the pieces of a cut mark for their original.
pub fn restore<T>(shown: &mut Vec<T>, erased: &mut Vec<T>, row: &Value) -> Option<usize> {
    let at = position(&row["at"]).filter(|&at| at <= shown.len())?;
    let back = match row.get("from") {
        Some(v) => position(v)?,
        None => 0,
    };
    let k = erased.len().checked_sub(back.checked_add(1)?)?;
    shown.insert(at, erased.remove(k));
    Some(at)
}

fn finite<const N: usize>(v: &Value) -> Option<[f64; N]> {
    let items = array(v);
    if items.len() != N {
        return None;
    }
    let mut out = [0.; N];
    for (n, v) in out.iter_mut().zip(items) {
        *n = v.as_f64().filter(|n| n.is_finite())?;
    }
    Some(out)
}
/// A move has by [dx,dy]. An edit has the whole new label and its extent.
pub fn valid_change(change: &Value) -> bool {
    match text(&change["action"]) {
        "move" => finite::<2>(&change["by"]).is_some(),
        "edit" => {
            let label = text(&change["text"]);
            !label.trim().is_empty()
                && !label.contains('\0')
                && finite::<4>(&change["extent"]).is_some()
                && (change.get("soft").is_none() || change["soft"].is_array())
        }
        _ => false,
    }
}
/// Resolve a move or edit to a visible mark. A stale position matches nothing.
pub fn changed<T: Copy>(shown: &[T], change: &Value) -> Option<T> {
    if !valid_change(change) {
        return None;
    }
    shown.get(position(&change["at"])?).copied()
}
fn add(v: &mut Value, by: f64) {
    if let Some(n) = v.as_f64() {
        *v = json!(n + by)
    }
}
/// Bring a raw draw row up to date. The journal itself is never rewritten.
pub fn amend(row: &mut Value, change: &Value) {
    if change["action"] == "edit" {
        if row["tool"] == "text" {
            row["text"] = change["text"].clone();
            row["extent"] = change["extent"].clone();
            // Lines in soft were wrapped by the editor, not by Return.
            row["soft"] = change["soft"].clone();
        }
        return;
    }
    let Some([dx, dy]) = finite(&change["by"]) else {
        return;
    };
    let points = row["points"].as_array_mut().into_iter().flatten();
    for p in points.filter(|p| array(p).len() > 1) {
        add(&mut p[0], dx);
        add(&mut p[1], dy);
    }
    if array(&row["extent"]).len() == 4 {
        for (i, by) in [dx, dy, dx, dy].into_iter().enumerate() {
            add(&mut row["extent"][i], by);
        }
    }
}
/// The same shift for an indexed mark, including its sampled path.
fn shift(e: &mut Value, dx: f64, dy: f64) {
    for key in ["from", "to", "bounds"] {
        if e.get(key).is_some() {
            add(&mut e[key]["x"], dx);
            add(&mut e[key]["y"], dy);
        }
    }
    if e.get("x").is_some() {
        add(&mut e["x"], dx);
        add(&mut e["y"], dy);
    }
    if let Some(path) = e["path_preview"].as_str() {
        let points = path
            .trim_start_matches('M')
            .split(" L")
            .filter_map(|p| {
                let (x, y) = p.split_once(' ')?;
                Some((x.parse::<f64>().ok()? + dx, y.parse::<f64>().ok()? + dy))
            })
            .map(|(x, y)| format!("{x} {y}"))
            .collect::<Vec<_>>();
        e["path_preview"] = json!(format!("M{}", points.join(" L")));
    }
    // Recorded pixels still show the mark where it was first drawn.
    let [x, y] = finite(&e["moved"]).unwrap_or_default();
    e["moved"] = json!([x + dx, y + dy]);
}

/// Closed intervals. Imports may have out-of-order starts or ends.
struct TimeIndex<'a> {
    rows: Vec<&'a Value>,
    ordered: bool,
}
impl<'a> TimeIndex<'a> {
    fn new(rows: impl IntoIterator<Item = &'a Value>) -> Self {
        let rows: Vec<_> = rows.into_iter().collect();
        let ordered = rows
            .windows(2)
            .all(|w| start(w[0]) <= start(w[1]) && end(w[0]) <= end(w[1]));
        Self { rows, ordered }
    }
    fn overlap(&self, lo: i64, hi: i64) -> impl DoubleEndedIterator<Item = &'a Value> + '_ {
        let rows = if self.ordered {
            let l = self.rows.partition_point(|r| end(r) < lo);
            let r = self.rows.partition_point(|r| start(r) <= hi);
            &self.rows[l.min(r)..r]
        } else {
            &self.rows[..]
        };
        rows.iter()
            .copied()
            .filter(move |r| start(r) <= hi && end(r) >= lo)
    }
    fn nearest(&self, lo: i64, hi: i64) -> Value {
        let mut ids: Vec<_> = self.overlap(lo, hi).map(|e| e["id"].clone()).collect();
        if ids.is_empty() {
            if let Some(r) = self
                .overlap(lo - 1500, hi + 1500)
                .min_by_key(|r| (start(r) - hi).max(lo - end(r)))
            {
                ids.push(r["id"].clone())
            }
        }
        Value::Array(ids)
    }
}

#[derive(Default)]
struct Layer {
    shown: Vec<usize>,
    removed: Vec<usize>,
    erased: Vec<usize>,
    boxes: geometry::Boxes,
}
#[derive(Default)]
pub struct Ink {
    pub steps: Vec<Value>,
    /// Values index steps in capture order. An undo never renumbers objects.
    pub objects: HashMap<String, usize>,
    pub labels: HashMap<String, Vec<String>>,
    pub hidden: HashSet<String>,
    layers: [Layer; 2],
    counts: HashMap<char, usize>,
    /// What the person typed, by the step of each label.
    typed: HashMap<usize, typed::Wording>,
}
impl Ink {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn visible_ids(&self) -> Value {
        let ids = |k: usize| {
            self.layers[k]
                .shown
                .iter()
                .map(|&i| id(&self.steps[i]))
                .collect::<Vec<_>>()
        };
        json!({"sketch":ids(0),"screen":ids(1)})
    }
    pub fn visible_counts(&self) -> Value {
        let mut counts = json!({});
        for (name, layer) in ["sketch", "screen"].into_iter().zip(&self.layers) {
            if !layer.shown.is_empty() {
                counts[name] = json!(layer.shown.len())
            }
        }
        counts
    }
    pub fn append(&mut self, raw: &Value) -> &Value {
        let idx = self.steps.len();
        let action = text(&raw["action"]);
        let layer = &mut self.layers[usize::from(surface(raw) == "screen")];
        let mut worded = None;
        let points = array(&raw["points"]);
        let at = &raw["ms"];
        let first = points.first().and_then(|p| p.get(2)).unwrap_or(at);
        let mut e = json!({"op":action,"surface":raw["surface"],"start_ms":first,"end_ms":at,"source_line":idx+1});
        match action {
            "draw" | "point" if !points.is_empty() => {
                let p = &points[0];
                let q = &points[points.len() - 1];
                copy_agent_source(raw, &mut e);
                if let Some(line) = raw.get("restored_line") {
                    e["restored_line"] = line.clone()
                }
                let tool = if action == "point" {
                    "laser"
                } else {
                    text(&raw["tool"])
                };
                let prefix = mark_prefix(tool);
                let count = self.counts.entry(prefix).or_default();
                *count += 1;
                merge(
                    &mut e,
                    json!({"id":format!("{prefix}{count}"),"type":tool,"canvas":raw["size"],"color":raw["color"],"stroke_px":raw["width"]}),
                );
                if raw["marker"] == true {
                    e["highlighter"] = json!(true);
                }
                let view = &raw["view"];
                if !array(view).is_empty() && !same_coords(view, &json!([0, 0, 1])) {
                    e["view"] = rounded_view(view)
                }
                let endpoint = |p: &Value| layer.boxes.endpoint(p, &self.steps);
                match tool {
                    "laser" => {
                        let mut hits = Vec::<Value>::new();
                        for sample in points {
                            let ids = layer.boxes.hits(sample, &self.steps);
                            if hits
                                .last()
                                .is_none_or(|prev| array(&prev["near_boxes"]) != ids.as_slice())
                            {
                                hits.push(json!({"ms":sample[2],"near_boxes":ids}))
                            }
                        }
                        merge(
                            &mut e,
                            json!({"transient":true,"hits":hits,"path_preview":geometry::preview(points),"bounds":geometry::bounds(points),"from":endpoint(p),"to":endpoint(q)}),
                        );
                    }
                    "box" => {
                        if raw["assisted"] == true {
                            e["assisted"] = json!(true)
                        }
                        merge(&mut e, geometry::bounds(&[p.clone(), q.clone()]));
                    }
                    "arrow" => {
                        e["from"] = endpoint(p);
                        e["to"] = endpoint(q)
                    }
                    "pin" => merge(&mut e, endpoint(q)),
                    "text" => {
                        if ms(first) < ms(at) {
                            e["start_ms"] = at.clone();
                            e["draft_from_ms"] = first.clone()
                        }
                        merge(&mut e, endpoint(p));
                        e["text"] = json!(text(&raw["text"]));
                        e["font_px"] = raw["font_px"].clone();
                        let ext = array(&raw["extent"]);
                        if ext.len() == 4 {
                            e["bounds"] =
                                between(&json!([ext[0], ext[1]]), &json!([ext[2], ext[3]]))
                        }
                    }
                    "pen" => {
                        e["bounds"] = geometry::bounds(points);
                        e["path_preview"] = json!(geometry::preview(points));
                        let group = layer.boxes.circled(points, &e["bounds"], &self.steps);
                        if !group.is_empty() {
                            e["box_ids"] = Value::Array(group)
                        }
                    }
                    _ => {}
                }
                // A remainder keeps its sample times, but exists only from now on.
                if raw["piece"] == true {
                    if let Some(&i) = layer.erased.last() {
                        // A new color puts a new label in the old one's place.
                        if let Some(words) = self.typed.get(&i).filter(|_| tool == "text") {
                            let words = words.clone();
                            self.typed.insert(idx, words);
                        }
                        e["piece_of"] = self.steps[i]["id"].clone();
                    }
                    e["start_ms"] = at.clone();
                    e["at"] = raw["at"].clone();
                }
                if action == "draw" {
                    self.objects.insert(id(&e).to_owned(), idx);
                    if tool == "text" {
                        worded = Some(idx);
                        for b in array(&e["near_boxes"]).iter().take(4) {
                            self.labels
                                .entry(text(b).to_owned())
                                .or_default()
                                .push(id(&e).to_owned());
                        }
                    }
                    layer.boxes.change(&e, idx, true);
                    place(&mut layer.shown, idx, raw);
                    layer.removed.clear()
                }
            }
            "undo" | "redo" => {
                let redo = action == "redo";
                let (src, dst) = if redo {
                    (&mut layer.removed, &mut layer.shown)
                } else {
                    (&mut layer.shown, &mut layer.removed)
                };
                if let Some(i) = src.pop() {
                    let target = &self.steps[i];
                    e["target"] = target["id"].clone();
                    if redo {
                        self.hidden.remove(id(target));
                    } else {
                        self.hidden.insert(id(target).to_owned());
                    }
                    layer.boxes.change(target, i, redo);
                    dst.push(i);
                }
            }
            "erase" | "restore" => {
                let back = action == "restore";
                let changed = if back {
                    restore(&mut layer.shown, &mut layer.erased, raw).map(|at| layer.shown[at])
                } else {
                    erase(&mut layer.shown, &mut layer.erased, raw)
                        .and_then(|_| layer.erased.last().copied())
                };
                if let Some(i) = changed {
                    let target = &self.steps[i];
                    e["target"] = target["id"].clone();
                    if back {
                        self.hidden.remove(id(target));
                    } else {
                        self.hidden.insert(id(target).to_owned());
                    }
                    layer.boxes.change(target, i, back);
                    if back {
                        e["at"] = raw["at"].clone();
                    } else if raw["cut"].is_u64() {
                        e["pieces"] = raw["cut"].clone();
                    }
                }
            }
            "move" | "edit" => {
                let target = changed(&layer.shown, raw)
                    .filter(|&i| action == "move" || kind(&self.steps[i]) == "text");
                if let Some(i) = target {
                    let mut mark = self.steps[i].take();
                    e["target"] = mark["id"].clone();
                    layer.boxes.change(&mark, i, false);
                    if let Some([dx, dy]) = finite(&raw["by"]).filter(|_| action == "move") {
                        e["by"] = raw["by"].clone();
                        shift(&mut mark, dx, dy);
                    } else {
                        worded = Some(i);
                        e["was"] = mark["text"].clone();
                        e["text"] = raw["text"].clone();
                        e["extent"] = raw["extent"].clone();
                        mark["text"] = raw["text"].clone();
                        let ext = &raw["extent"];
                        mark["bounds"] =
                            between(&json!([ext[0], ext[1]]), &json!([ext[2], ext[3]]));
                    }
                    // Proximity follows the place where a mark was last put down.
                    match kind(&mark) {
                        "arrow" => {
                            for key in ["from", "to"] {
                                let p = json!([mark[key]["x"], mark[key]["y"]]);
                                mark[key] = layer.boxes.endpoint(&p, &self.steps);
                            }
                        }
                        "text" | "pin" => {
                            if let Some(map) = mark.as_object_mut() {
                                map.shift_remove("near_boxes");
                            }
                            let p = json!([mark["x"], mark["y"]]);
                            merge(&mut mark, layer.boxes.endpoint(&p, &self.steps));
                        }
                        _ => {}
                    }
                    if kind(&mark) == "text" {
                        let name = id(&mark).to_owned();
                        self.labels
                            .values_mut()
                            .for_each(|v| v.retain(|l| *l != name));
                        for b in array(&mark["near_boxes"]).iter().take(4) {
                            self.labels
                                .entry(text(b).to_owned())
                                .or_default()
                                .push(name.clone());
                        }
                    }
                    layer.boxes.change(&mark, i, true);
                    self.steps[i] = mark;
                }
            }
            "clear" => {
                if let Some(reason) = raw.get("reason") {
                    e["reason"] = reason.clone()
                }
                e["targets"] = Value::Array(
                    layer
                        .shown
                        .iter()
                        .map(|&i| self.steps[i]["id"].clone())
                        .collect(),
                );
                self.hidden
                    .extend(layer.shown.iter().map(|&i| id(&self.steps[i]).to_owned()));
                *layer = Layer::default()
            }
            "caption" => {
                let cue = &raw["cue"];
                merge(
                    &mut e,
                    json!({"id":raw["cue_id"],"start_ms":cue["from_ms"],"end_ms":cue["to_ms"],"text":cue["text"],"timing":cue["timing"]}),
                );
                if let Some(t) = cue.get("translation") {
                    e["translation"] = t.clone()
                }
            }
            "view" => merge(
                &mut e,
                json!({"view":rounded_view(&raw["view"]),"canvas":raw["size"],"in_view":raw["in_view"]}),
            ),
            "record" => merge(&mut e, json!({"output":raw["output"],"file":raw["clip"]})),
            _ => {}
        }
        self.steps.push(e);
        if let Some(mark) = worded {
            self.note_typed(mark, raw, idx);
        }
        &self.steps[idx]
    }
}

fn sentence_end(s: &str) -> bool {
    s.trim_end().ends_with(['.', '?', '!'])
}

fn phrases(speech: &Value) -> (Vec<Value>, Vec<&[Value]>) {
    let mut sayings = Vec::new();
    let mut parts = Vec::new();
    for segment in array(&speech["segments"]) {
        let words = array(&segment["words"]);
        if words.is_empty() {
            let mut say = json!({"op":"say","id":format!("s{}",sayings.len()+1),"start_ms":segment["from_ms"],"end_ms":segment["to_ms"],"text":segment["text"]});
            for key in ["translation", "language", "timing"] {
                if let Some(value) = segment.get(key) {
                    say[key] = value.clone()
                }
            }
            sayings.push(say);
            parts.push(words);
            continue;
        }
        let mut lo = 0;
        for (i, word) in words.iter().enumerate() {
            if i + 1 == words.len()
                || i + 1 - lo >= 18
                || sentence_end(text(&word["text"]))
                || ms(&words[i + 1]["from_ms"]) - ms(&word["to_ms"]) > 650
            {
                let group = &words[lo..=i];
                let phrase: String = group.iter().map(|w| text(&w["text"])).collect();
                sayings.push(json!({"op":"say","id":format!("s{}",sayings.len()+1),"start_ms":group[0]["from_ms"],"end_ms":word["to_ms"],"text":phrase.trim()}));
                parts.push(group);
                lo = i + 1;
            }
        }
    }
    (sayings, parts)
}

pub fn program(raw: &[Value], speech: &Value, transcript: &str) -> Value {
    let mut ink = Ink::new();
    for item in raw {
        ink.append(item);
    }
    ink.finish(raw, speech, transcript)
}

impl Ink {
    /// Seal a live index without reducing its geometry a second time.
    pub fn finish(mut self, raw: &[Value], speech: &Value, transcript: &str) -> Value {
        let (mut sayings, parts) = phrases(speech);
        let timed = !sayings.is_empty();
        if timed {
            let spoken = TimeIndex::new(&sayings);
            for step in &mut self.steps {
                if step.get("restored_line").is_none()
                    && matches!(
                        op(step),
                        "draw"
                            | "point"
                            | "undo"
                            | "redo"
                            | "erase"
                            | "restore"
                            | "move"
                            | "edit"
                            | "clear"
                    )
                {
                    step["near_speech"] = spoken.nearest(start(step), end(step));
                }
            }
            alignment::align(&parts, &mut sayings, &self.steps, raw);
        }
        let visible = self.visible_ids();
        let changed = self.steps.iter().any(|e| {
            matches!(op(e), "move" | "edit") && e.get("target").is_some()
                || e.get("piece_of").is_some()
        });
        sayings.extend(self.steps.into_iter().filter(|e| op(e) != "caption"));
        sayings.sort_by_key(start);
        let mut clock =
            "Milliseconds from dictation start. Speech alignment is estimated.".to_string();
        if speech["timing_warning"] == true || !text(&speech["timing_warning"]).is_empty() {
            clock.push_str(&format!(" Sync unverified. Check the stop time and nearby marks (measured audio offset {} ms).",speech["measured_offset_ms"]));
        }
        let mut output = json!({
            "schema":"local-voice/drawing/1","clock":clock,
            "coordinates":"Screen pixels from top left. Sketch coordinates are unbounded. canvas is viewport [width,height] in logical px. view is [world_left,world_top,zoom], default [0,0,1].",
            "hints":"near_boxes means inside or within 16 px. near_speech means overlapping or nearest within 1500 ms. box_ids are possible centers inside a pen loop at drawing time. Word candidates span 3000 ms before to 1000 ms after, up to 2300 ms for loops or explicit future marks. These are proximity hints, not confirmed meaning.",
            "events":null,"visible_ids":visible
        });
        output["events"] = Value::Array(sayings);
        if changed {
            output["changes"] = json!("Each mark shows its final place and label. A move gives by [dx,dy]. An edit gives the earlier label as was. moved is the total offset from the raw timeline points. An erase with pieces rubbed out part of a mark. The parts left over name it in piece_of.");
        }
        if !timed && !transcript.is_empty() {
            output["untimed_transcript"] = json!(transcript)
        }
        output
    }
}
