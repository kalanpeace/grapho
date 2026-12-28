//! A chronological view of the public log. The cursor still counts log entries,
//! not fragments. Never read the caption inbox, saved audio or screen media.
use super::{compact, describe, rows, Ink};
use serde_json::{json, Value};
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct Index {
    words: HashMap<usize, Vec<Onset>>,
    labels: Vec<usize>,
    loops: HashMap<usize, Option<usize>>,
    changed: HashMap<usize, usize>,
}

struct Onset {
    ms: i64,
    byte: usize,
}

// Timing metadata is not a second text channel. Match every run against the
// public caption, keeping only indices into that string. SpeechTranscriber can
// attach whitespace to either run. Fall back to one phrase on any mismatch.
fn onsets(cue: &Value, public: &Value) -> Option<Vec<Onset>> {
    let text = public.as_str()?;
    let words = rows(&cue["words"]);
    if cue["timing"] != "source" || words.is_empty() || cue["text"] != *public {
        return None;
    }
    let mut previous = cue["from_ms"].as_i64()?;
    let mut previous_end = previous;
    let end = cue["to_ms"].as_i64()?;
    // The recognizer sometimes omits timestamps for punctuation.
    let separator =
        |c: char| c.is_whitespace() || matches!(c, ',' | '.' | '?' | '!' | '…' | '"' | '“' | '”');
    let mut remaining = text;
    let mut result = Vec::new();
    for word in words {
        let mut ms = word["from_ms"].as_i64()?;
        if result.is_empty() && ms < previous {
            // The first word may have an energy-adjusted onset. Never move
            // it outside the shared segment; try its unadjusted source time.
            ms = word["source_from_ms"].as_i64()?;
        }
        let to = word["to_ms"].as_i64()?;
        if ms < previous || to < previous_end || to < ms || to > end {
            return None;
        }
        previous = ms;
        previous_end = to;
        let part = word["text"].as_str()?.trim();
        if part.is_empty() {
            continue;
        }
        remaining = remaining.trim_start();
        if !remaining.starts_with(part) {
            remaining = remaining.trim_start_matches(separator);
        }
        let byte = if result.is_empty() {
            0
        } else {
            text.len() - remaining.len()
        };
        remaining = remaining.strip_prefix(part)?;
        result.push(Onset { ms, byte });
    }
    (remaining.chars().all(separator) && !result.is_empty()).then_some(result)
}

// An unlabelled Screen loop has no box_ids. Check closure, normalized area
// and travel on bounded samples, without trying to identify screen content.
fn loop_path(points: &[Value], bounds: &Value) -> Option<Vec<(f64, f64)>> {
    let n = points.len();
    let w = bounds["width"].as_f64().unwrap_or_default();
    let h = bounds["height"].as_f64().unwrap_or_default();
    if n < 8 || w.min(h) < 8. {
        return None;
    }
    let x = bounds["x"].as_f64().unwrap_or_default();
    let y = bounds["y"].as_f64().unwrap_or_default();
    let normalized = |p: &Value| {
        (
            (p[0].as_f64().unwrap_or(f64::NAN) - x) / w - 0.5,
            (p[1].as_f64().unwrap_or(f64::NAN) - y) / h - 0.5,
        )
    };
    let (mut a, mut b) = normalized(&points[n - 1]);
    let (sx, sy) = normalized(&points[0]);
    if (sx - a).hypot(sy - b) > 0.32 {
        return None;
    }
    let count = n.min(64);
    let mut path = Vec::with_capacity(count);
    let (mut area, mut length) = (0., 0.);
    for i in 0..count {
        let p = &points[i * (n - 1) / (count - 1)];
        let (u, v) = normalized(p);
        if !(0.075..=0.43).contains(&(u * u + v * v)) {
            return None;
        }
        path.push((p[0].as_f64()?, p[1].as_f64()?));
        area += a * v - b * u;
        length += (u - a).hypot(v - b);
        (a, b) = (u, v);
    }
    ((1.1..=1.83).contains(&area.abs()) && length <= 4.4).then_some(path)
}

fn center(bounds: &Value) -> Option<(f64, f64)> {
    Some((
        bounds["x"].as_f64()? + bounds["width"].as_f64()? / 2.,
        bounds["y"].as_f64()? + bounds["height"].as_f64()? / 2.,
    ))
}

fn contains(path: &[(f64, f64)], (x, y): (f64, f64)) -> bool {
    let (mut ax, mut ay) = path[path.len() - 1];
    let mut inside = false;
    for &(bx, by) in path {
        if (ay > y) != (by > y) && x < ax + (y - ay) * (bx - ax) / (by - ay) {
            inside = !inside;
        }
        (ax, ay) = (bx, by);
    }
    inside
}

fn times(event: &Value) -> Option<(i64, i64)> {
    let ms = &event["ms"];
    if let Some(at) = ms.as_i64() {
        return Some((at, at));
    }
    Some((ms[0].as_i64()?, ms[1].as_i64()?))
}

impl Index {
    pub(super) fn observe(&mut self, ink: &Ink, raw: &Value) {
        let i = ink.steps.len() - 1;
        let step = &ink.steps[i];
        match step["op"].as_str() {
            Some("caption") => {
                if let Some(words) = onsets(&raw["cue"], &compact(step)["say"]) {
                    self.words.insert(i, words);
                }
            }
            Some("draw") if step["type"] == "text" => self.labels.push(i),
            Some("draw") if step["type"] == "pen" && step["box_ids"].is_null() => {
                if let Some(path) = loop_path(rows(&raw["points"]), &step["bounds"]) {
                    let label = self.enclosed_label(ink, step, &path);
                    self.loops.insert(i, label);
                }
            }
            Some("move" | "edit") => {
                // The shared reducer updates the original draw in place.
                // Don't backdate its new contents to a previous page.
                if let Some(index) = step["target"].as_str().and_then(|id| ink.objects.get(id)) {
                    self.changed.insert(*index, i);
                }
            }
            _ => {}
        }
    }

    fn changed_after(&self, index: usize, at: usize) -> bool {
        self.changed.get(&index).is_some_and(|&last| last > at)
    }

    pub(super) fn is_later(
        &self,
        ink: Option<&Ink>,
        future: &[Value],
        id: &str,
        last: usize,
    ) -> bool {
        if let Some(&i) = ink.and_then(|ink| ink.objects.get(id)) {
            return i >= last || self.changed_after(i, last.saturating_sub(1));
        }
        future
            .iter()
            .any(|e| e["id"] == id || e["edit"] == id || e["move"] == id)
    }

    // Without a box, test the center of the label as it appeared when the
    // loop was drawn. Decline crowded boards rather than search a subset.
    fn enclosed_label(&self, ink: &Ink, step: &Value, path: &[(f64, f64)]) -> Option<usize> {
        if self.labels.len() > 256 {
            return None;
        }
        let mut found = None;
        for &i in &self.labels {
            let label = &ink.steps[i];
            if label["surface"] != step["surface"] || ink.hidden.contains(label["id"].as_str()?) {
                continue;
            }
            let at = center(&label["bounds"])
                .or_else(|| Some((label["x"].as_f64()?, label["y"].as_f64()?)))?;
            if contains(path, at) {
                if found.is_some() || !rows(&label["near_boxes"]).is_empty() {
                    return None;
                }
                found = Some(i);
            }
        }
        found
    }

    // Only one visible label on one box, already present on this surface at
    // the time of the gesture. Never choose the nearest of multiple guesses.
    fn box_label(&self, ink: &Ink, i: usize, candidates: &Value) -> Option<usize> {
        let [candidate] = rows(candidates) else {
            return None;
        };
        let id = candidate.as_str()?;
        let b = ink.objects.get(id).copied()?;
        let surface = &ink.steps[i]["surface"];
        if b >= i
            || ink.hidden.contains(id)
            || self.changed_after(b, i)
            || ink.steps[b]["surface"] != *surface
        {
            return None;
        }
        let mut labels = ink.labels.get(id)?.iter().filter_map(|name| {
            let j = *ink.objects.get(name)?;
            (j < i && !ink.hidden.contains(name)).then_some(j)
        });
        let j = labels.next()?;
        let label = &ink.steps[j];
        if labels.next().is_some()
            || label["surface"] != *surface
            || label["near_boxes"] != *candidates
        {
            return None;
        }
        Some(j)
    }

    fn target<'a>(&self, ink: &'a Ink, i: usize, candidates: &Value) -> Option<&'a str> {
        let j = self
            .loops
            .get(&i)
            .copied()
            .flatten()
            .or_else(|| self.box_label(ink, i, candidates))?;
        let label = &ink.steps[j];
        if self.changed_after(j, i) || ink.hidden.contains(label["id"].as_str()?) {
            return None;
        }
        let text = label["text"].as_str()?.trim();
        (!text.is_empty() && text.chars().nth(80).is_none()).then_some(text)
    }

    fn mark(&self, ink: Option<&Ink>, i: usize, event: &Value) -> Option<Value> {
        if event["hidden"] == true || self.changed_after(i, i) {
            return None;
        }
        let (ms, _) = times(event)?;
        let key = [
            "pen", "arrow", "box", "pin", "text", "laser", "undo", "redo", "clear", "erase",
            "restore", "move", "edit",
        ]
        .into_iter()
        .find(|k| event.get(*k).is_some())?;
        let kind = match key {
            "pen" if self.loops.contains_key(&i) || !rows(&event["box_ids"]).is_empty() => "circle",
            "pen" => "stroke",
            "text" => "label",
            "laser" => "point",
            k => k,
        };
        let id = event["id"]
            .as_str()
            .map_or_else(|| format!("e{}", i + 1), String::from);
        let mut item = json!({"ms":ms,"id":id,"ink":kind});
        if event["surface"] == "screen" {
            item["surface"] = json!("screen");
        }
        if event["source"] == "agent" {
            item["source"] = json!("agent");
        }
        // What an eraser or a new color leaves behind is not a new drawing.
        if let Some(whole) = event.get("piece_of") {
            item["piece_of"] = whole.clone();
        }
        let candidates = match key {
            "pen" => &event["box_ids"],
            "arrow" | "laser" => &event["to"],
            "pin" => &event["near"],
            _ => &Value::Null,
        };
        if let Some(label) = ink.and_then(|ink| self.target(ink, i, candidates)) {
            item["target"] = json!(label);
        }
        match key {
            "pen" => {
                if let Some(ink) = ink {
                    item["center"] = json!(center(&ink.steps[i]["bounds"])?);
                }
            }
            "text" => {
                item["label"] = event["label"].clone();
                item["at"] = event[key].clone();
            }
            "box" => item["bounds"] = event[key].clone(),
            "arrow" => item["line"] = event[key].clone(),
            "pin" => item["at"] = event[key].clone(),
            "laser" => item["at"] = json!([event[key][2], event[key][3]]),
            _ => {
                if let Some(target) = event[key].as_str() {
                    item["target"] = json!(target);
                    if ink.is_some_and(|ink| {
                        !ink.hidden.contains(target)
                            && ink
                                .objects
                                .get(target)
                                .is_some_and(|&j| !self.changed_after(j, i))
                    }) {
                        match key {
                            "edit" => item["label"] = event["label"].clone(),
                            "move" => item["by"] = event["by"].clone(),
                            _ => {}
                        }
                    }
                }
            }
        }
        Some(item)
    }

    // A final phrase may arrive on the next check. Include overlapping marks
    // and at most one just-prior gesture as context, never earlier captions.
    fn context(
        &self,
        ink: Option<&Ink>,
        head: &Value,
        first: usize,
        events: &[Value],
    ) -> Vec<Value> {
        let spans: Vec<_> = events
            .iter()
            .filter(|e| e["say"].is_string() && e["timing"] == "source")
            .filter_map(times)
            .collect();
        let mut context = Vec::new();
        if spans.is_empty() {
            return context;
        }
        let on_page = events.iter().any(|e| {
            e["id"].is_string()
                && e["say"].is_null()
                && e["hidden"] != true
                && times(e).is_some_and(|(a, b)| spans.iter().any(|&(lo, hi)| a <= hi && b >= lo))
        });
        let base = head["first"].as_u64().unwrap_or_default() as usize;
        for i in (first.saturating_sub(24)..first).rev() {
            let previous;
            let event = if let Some(ink) = ink {
                let step = &ink.steps[i];
                if !matches!(step["op"].as_str(), Some("draw" | "point")) {
                    continue;
                }
                previous = describe(ink, step);
                &previous
            } else if i >= base {
                &head["events"][i - base]
            } else {
                break;
            };
            let Some((start, end)) = times(event) else {
                continue;
            };
            let overlaps = spans.iter().any(|&(lo, hi)| start <= hi && end >= lo);
            if !overlaps
                && (on_page
                    || !context.is_empty()
                    || !spans
                        .iter()
                        .any(|&(lo, _)| end <= lo && lo.abs_diff(end) <= 1500))
            {
                continue;
            }
            if let Some(mut row) = self.mark(ink, i, event) {
                row["context"] = json!(true);
                context.push(row);
                if context.len() >= 6 {
                    break;
                }
            }
        }
        context.reverse();
        context
    }

    pub(super) fn page(
        &self,
        ink: Option<&Ink>,
        head: &Value,
        first: usize,
        events: &[Value],
    ) -> Value {
        let mut items = self.context(ink, head, first, events);
        items.extend(
            events
                .iter()
                .enumerate()
                .filter_map(|(n, e)| self.mark(ink, first + n, e)),
        );
        let mut cuts: Vec<_> = items.iter().filter_map(|e| e["ms"].as_i64()).collect();
        cuts.sort_unstable();
        for (n, event) in events.iter().enumerate() {
            let (Some(text), Some(id), Some((start, end))) =
                (event["say"].as_str(), event["id"].as_str(), times(event))
            else {
                continue;
            };
            if event["timing"] == "arrival" {
                items.push(json!({"ms":end,"id":id,"say":text,"timing":"arrival"}));
                continue;
            }
            let Some(words) = self.words.get(&(first + n)).filter(|_| ink.is_some()) else {
                items.push(json!({"ms":start,"id":id,"say":text}));
                continue;
            };
            // Split at the first word starting at or after each mark. Several
            // gestures during one word never produce empty or repeated speech.
            let mut begin = &words[0];
            for cut in &cuts {
                let n = words.partition_point(|word| word.ms < *cut);
                if let Some(next) = words.get(n).filter(|word| word.byte > begin.byte) {
                    items.push(
                        json!({"ms":begin.ms,"id":id,"say":text[begin.byte..next.byte].trim()}),
                    );
                    begin = next;
                }
            }
            items.push(json!({"ms":begin.ms,"id":id,"say":text[begin.byte..].trim()}));
        }
        items.sort_by_key(|row| row["ms"].as_i64());
        Value::Array(items)
    }
}
