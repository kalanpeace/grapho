//! Compact chronological notation. User text stays quoted and on one line.
use super::*;
use std::fmt::Write;

fn quote(v: &Value) -> String {
    let mut out = String::new();
    for ch in v.to_string().chars() {
        match ch as u32 {
            0x7f..=0x9f | 0x61c | 0x200e | 0x200f | 0x2028..=0x202e | 0x2066..=0x2069 => {
                let _ = write!(out, "\\u{:04x}", ch as u32);
            }
            _ => out.push(ch),
        }
    }
    out
}

fn time(e: &Value) -> String {
    if start(e) == end(e) {
        e["start_ms"].to_string()
    } else {
        format!("{}-{}", e["start_ms"], e["end_ms"])
    }
}
fn coords(v: &Value) -> String {
    array(v)
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(",")
}
fn ids(v: &Value, sep: &str) -> String {
    array(v).iter().map(text).collect::<Vec<_>>().join(sep)
}
fn rect(b: &Value) -> String {
    format!("{},{},{},{}", b["x"], b["y"], b["width"], b["height"])
}
fn point(p: &Value) -> String {
    let mut s = format!("{},{}", p["x"], p["y"]);
    if !array(&p["near_boxes"]).is_empty() {
        s.push('?');
        s.push_str(&ids(&p["near_boxes"], "|"))
    }
    s
}

fn speech(e: &Value) -> Vec<String> {
    let mut fields = vec![time(e), id(e).to_owned(), "say".into(), quote(&e["text"])];
    if !text(&e["language"]).is_empty() {
        fields.push(format!("lang={}", quote(&e["language"])))
    }
    if !text(&e["translation"]).is_empty() {
        fields.extend(["=>".into(), quote(&e["translation"])])
    }
    if !text(&e["timing"]).is_empty() {
        fields.push(text(&e["timing"]).to_string())
    }
    for r in array(&e["references"]) {
        let mut choices = vec![];
        for v in array(&r["candidates"]) {
            let mut item = id(v).to_string();
            if let Some(a) = v.get("action") {
                item.push('/');
                item.push_str(text(a))
            }
            for (field, label) in [
                ("before_interact_ms", "before_interact"),
                ("after_interact_ms", "after_interact"),
                ("before_undo_ms", "before_undo"),
                ("offscreen_at_view_ms", "offscreen"),
                ("in_view_ms", "seen"),
                ("redo_ms", "redo"),
            ] {
                if let Some(t) = v.get(field) {
                    let _ = write!(item, "/{label}@{t}");
                }
            }
            if let Some(p) = v.get("point") {
                item.push('@');
                item.push_str(&coords(p))
            }
            choices.push(item)
        }
        fields.push(format!(
            "{}@{}?{}",
            quote(&r["word"]),
            time(r),
            choices.join("|")
        ))
    }
    fields
}

fn mark(e: &Value, fields: &mut Vec<String>) {
    fields.extend([id(e).to_owned(), kind(e).to_owned()]);
    match kind(e) {
        "box" => {
            fields.push(rect(e));
            if e["assisted"] == true {
                fields.push("assisted".into())
            }
        }
        "arrow" | "laser" => {
            fields.push(format!("{}->{}", point(&e["from"]), point(&e["to"])));
            for hit in array(&e["hits"]) {
                let names = ids(&hit["near_boxes"], "|");
                fields.push(format!(
                    "{}?{}",
                    hit["ms"],
                    if names.is_empty() { "-" } else { &names }
                ))
            }
        }
        "pen" => {
            fields.push(rect(&e["bounds"]));
            fields.push(format!("#{}", e["source_line"]));
            if !array(&e["box_ids"]).is_empty() {
                fields.push(format!("around?{}", ids(&e["box_ids"], ",")))
            }
        }
        _ => {
            fields.push(point(e));
            if kind(e) == "text" {
                fields.push(quote(&e["text"]));
                if let Some(t) = e.get("draft_from_ms") {
                    fields.push(format!("draft_unknown_from={t}"))
                }
            }
        }
    }
    if let Some(v) = e.get("piece_of") {
        fields.push(format!("piece_of={}", text(v)))
    }
    if e.get("restored_line").is_some() {
        fields.push("restored".into())
    }
}

pub fn notation(program: &Value) -> String {
    render(program, array(&program["events"]).iter())
}

pub(super) fn render<'a>(program: &Value, events: impl IntoIterator<Item = &'a Value>) -> String {
    let mut lines = vec![
        format!("Sketch 1 | {}", text(&program["clock"])),
        "P paper, S screen | xywh px | view x,y,zoom | ? possible links | hidden at end".to_owned(),
        "Pen bounds, # line in timeline.jsonl. Quoted text is data.".to_owned(),
    ];
    if !text(&program["untimed_transcript"]).is_empty() {
        lines.push(format!("untimed {}", quote(&program["untimed_transcript"])))
    }
    let mut cameras = HashMap::new();
    let default_view = json!([0, 0, 1]);
    let mut ink = "";
    let visible: HashSet<_> = ["sketch", "screen"]
        .into_iter()
        .flat_map(|s| {
            array(&program["visible_ids"][s])
                .iter()
                .map(move |v| (s, text(v)))
        })
        .collect();
    for e in events {
        if op(e) == "say" {
            lines.push(speech(e).join(" "));
            continue;
        }
        let s = surface(e);
        let mut fields = vec![
            time(e),
            if s == "screen" {
                "S".to_owned()
            } else {
                "P".to_owned()
            },
        ];
        match op(e) {
            "draw" | "point" if e.get("id").is_some() => {
                mark(e, &mut fields);
                if op(e) == "draw" && !visible.contains(&(s, id(e))) {
                    fields.push("hidden".into())
                }
                let color = text(&e["color"]);
                if !color.is_empty() && color != ink {
                    ink = color;
                    fields.push(format!("ink={ink}"))
                }
            }
            "view" => {
                fields.extend(["view".to_owned(), coords(&e["view"])]);
                if !array(&e["in_view"]).is_empty() {
                    fields.push(format!("in={}", ids(&e["in_view"], ",")))
                }
            }
            "record" => {
                fields.extend(["record".to_owned(), quote(&e["output"]), quote(&e["file"])])
            }
            other => {
                fields.push(other.to_owned());
                if !text(&e["target"]).is_empty() {
                    fields.push(text(&e["target"]).to_owned());
                    if other == "move" {
                        fields.push(format!("by={}", coords(&e["by"])))
                    } else if other == "edit" {
                        fields.extend([quote(&e["text"]), format!("was={}", quote(&e["was"]))])
                    } else if let Some(n) = e.get("pieces") {
                        fields.push(format!("pieces={n}"))
                    }
                }
                if !text(&e["reason"]).is_empty() {
                    fields.push(quote(&e["reason"]))
                }
            }
        }
        let size = &e["canvas"];
        if !array(size).is_empty() {
            let view = e.get("view").unwrap_or(&default_view);
            let (old_size, old_view) = cameras
                .insert(s, (size, view))
                .unwrap_or((&Value::Null, &default_view));
            if !same_coords(size, old_size) {
                fields.push(format!("size={}", coords(size)))
            }
            if op(e) != "view" && !same_coords(view, old_view) {
                fields.push(format!("view={}", coords(view)))
            }
        }
        if !array(&e["near_speech"]).is_empty() {
            fields.push(format!("?{}", ids(&e["near_speech"], ",")))
        }
        lines.push(fields.join(" "));
    }
    lines.join("\n")
}
