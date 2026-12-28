//! InkML uses the full raw sample stream when supplied. Never fabricate
//! unsampled points by interpreting a drawing/1 path preview as a trace.
use super::*;
use std::fmt::Write;

fn annotation(out: &mut String, kind: &str, payload: &Value) {
    let _ = write!(out, r#"<annotation type="voice-sketch-{kind}">"#);
    for c in payload.to_string().chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            ' '..='~' => out.push(c),
            _ => {
                for unit in c.encode_utf16(&mut [0; 2]) {
                    let _ = write!(out, "\\u{unit:04x}");
                }
            }
        }
    }
    out.push_str("</annotation>");
}

/// Export a complete session using its manifest time and source-line order.
/// Assisted geometry draws as a box, but the trace remains the original pen.
pub fn inkml_exact(
    program: &Value,
    raw: &[Value],
    speech: &Value,
    meta: &Value,
    origin_ms: i64,
) -> String {
    let mut out = format!(
        r##"<ink xmlns="http://www.w3.org/2003/InkML">
<definitions><timestamp xml:id="origin" time="{origin_ms}" /><context xml:id="board"><traceFormat><channel name="X" type="decimal" /><channel name="Y" type="decimal" /><channel name="T" type="integer" units="ms" respectTo="#origin" /></traceFormat></context></definitions>
"##
    );
    let session = json!({"id":meta["id"],"timebase":meta["timebase"],"clock":program["clock"],
        "coordinates":program["coordinates"],"visible_ids":program["visible_ids"],"parent":meta["parent_session"]});
    annotation(&mut out, "session", &session);
    out.push('\n');
    if speech.as_object().is_some_and(|m| !m.is_empty()) {
        annotation(&mut out, "speech", speech);
        out.push('\n');
    }
    if !text(&program["untimed_transcript"]).is_empty() {
        annotation(&mut out, "transcript", &program["untimed_transcript"]);
        out.push('\n');
    }
    let mut marks = vec![];
    for e in array(&program["events"]) {
        if matches!(op(e), "draw" | "point") && !id(e).is_empty() {
            marks.push(e)
        } else {
            annotation(&mut out, "event", e);
            out.push('\n');
        }
    }
    marks.sort_by_key(|e| ms(&e["source_line"]));
    for mark in marks {
        let source = ms(&mark["source_line"]).saturating_sub(1) as usize;
        let points = raw
            .get(source)
            .map(|row| array(row.get("raw_points").unwrap_or(&row["points"])))
            .unwrap_or_default();
        let name = id(mark);
        if points.is_empty()
            || !points
                .iter()
                .all(|p| array(p).len() == 3 && array(p).iter().all(Value::is_number))
            || !name.starts_with(|c: char| c.is_ascii_alphabetic())
            || !name.bytes().all(|c| c.is_ascii_alphanumeric())
        {
            // An annotations-only export has no permission or means to read
            // the raw history. Retain the preview and the original clock.
            annotation(&mut out, "mark", mark);
            out.push('\n');
            continue;
        }
        let mut payload = mark.clone();
        if let Some(obj) = payload.as_object_mut() {
            obj.shift_remove("path_preview");
        }
        out.push_str(r##"<traceGroup contextRef="#board">"##);
        annotation(&mut out, "mark", &payload);
        let _ = write!(out, r#"<trace xml:id="{name}">"#);
        for (i, p) in points.iter().enumerate() {
            if i > 0 {
                out.push_str(", ")
            }
            let _ = write!(out, "{} {} {}", p[0], p[1], p[2]);
        }
        out.push_str("</trace></traceGroup>\n");
    }
    out.push_str("</ink>\n");
    out
}

/// A bare drawing/1 has no timeline samples or absolute timestamp.
/// Store the drawing as annotations with a relative origin in that case.
pub fn inkml(program: &Value) -> String {
    inkml_exact(
        program,
        array(&program["timeline"]),
        &program["speech"],
        &program["manifest"],
        ms(&program["origin_ms"]),
    )
}
