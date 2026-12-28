//! Literal search over one saved drawing. Never open a transcript, clip or image.
use super::rows;
use crate::evidence::compact;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}
fn fold(s: &str) -> String {
    s.to_lowercase().replace('ß', "ss").replace('ς', "σ")
}
fn excerpt(s: &str, needle: &str) -> String {
    if s.chars().count() <= 180 {
        return s.to_owned();
    }
    // Account for expansions such as German sharp s when mapping the match back.
    let offset = fold(s).find(needle).unwrap_or_default();
    let mut bytes = 0;
    let index = s
        .chars()
        .take_while(|ch| {
            bytes += fold(&ch.to_string()).len();
            bytes <= offset
        })
        .count();
    let start = index.saturating_sub(30);
    let mut chars = s.chars().skip(start);
    let mut result = String::new();
    if start > 0 {
        result.push('…')
    }
    result.extend(chars.by_ref().take(180));
    if chars.next().is_some() {
        result.push('…')
    }
    result
}

fn start(e: &Value) -> i64 {
    e["start_ms"].as_i64().unwrap_or_default()
}
fn context(events: &[Value], idx: usize, before: i64, after: i64) -> Vec<usize> {
    let anchor = start(&events[idx]);
    let end = events[idx]["end_ms"]
        .as_i64()
        .unwrap_or(anchor)
        .saturating_add(after);
    let lo = events.partition_point(|e| start(e) < anchor.saturating_sub(before));
    let hi = events.partition_point(|e| start(e) <= end);
    let mut nearby: Vec<_> = (lo..hi)
        .filter(|&i| {
            matches!(
                text(&events[i]["op"]),
                "say"
                    | "draw"
                    | "point"
                    | "undo"
                    | "redo"
                    | "erase"
                    | "restore"
                    | "move"
                    | "edit"
                    | "clear"
            )
        })
        .collect();
    nearby.sort_by_key(|&i| {
        (
            matches!(text(&events[i]["op"]), "draw" | "point"),
            start(&events[i]).abs_diff(anchor),
        )
    });
    nearby.truncate(10);
    nearby
}

pub(super) fn find(
    program: &Value,
    meta: &Value,
    query: &str,
    limit: usize,
) -> Result<Value, String> {
    let needle = fold(query.trim());
    if limit == 0 {
        return Err("Use a positive result limit.".into());
    }
    if needle.is_empty() || needle.chars().count() > 128 {
        return Err("Choose a search phrase of 1 to 128 characters.".into());
    }
    let events = program["events"]
        .as_array()
        .ok_or("The saved drawing is missing or unreadable.")?;
    let hits: Vec<_> = events
        .iter()
        .enumerate()
        .filter(|(_, e)| {
            (e["op"] == "say" || e["type"] == "text")
                && ["text", "translation"]
                    .iter()
                    .any(|&k| fold(text(&e[k])).contains(&needle))
        })
        .map(|(i, _)| i)
        .collect();
    let seeds = &hits[hits.len().saturating_sub(limit.min(3))..];
    let mut result = json!({"schema":"local-voice/find/1","session_id":meta["id"],"clock":program["clock"],
        "speech_timing":meta.get("speech_timing").cloned().unwrap_or_else(||json!("unknown")),
        "matches":seeds.iter().map(|&i|&events[i]["id"]).collect::<Vec<_>>(),"omitted_matches":hits.len()-seeds.len(),
        "events":[],"omitted_events":events.len()});
    let untimed = text(&program["untimed_transcript"]);
    if fold(untimed).contains(&needle) {
        result["untimed_match"] = json!(excerpt(untimed, &needle))
    }
    if seeds.is_empty() {
        return Ok(result);
    }
    let ids: HashMap<_, _> = events
        .iter()
        .enumerate()
        .filter_map(|(i, e)| e["id"].as_str().map(|id| (id, i)))
        .collect();
    let nearby: Vec<_> = seeds
        .iter()
        .rev()
        .flat_map(|&i| context(events, i, 2000, 5000))
        .collect();
    let mut links = Vec::new();
    for &i in seeds.iter().chain(&nearby) {
        let e = &events[i];
        let targets = e
            .get("target")
            .into_iter()
            .chain(
                rows(&e["references"])
                    .iter()
                    .take(4)
                    .map(|r| &r["candidates"][0]["id"]),
            )
            .chain(rows(&e["near_boxes"]).iter().take(2));
        links.extend(targets.filter_map(|t| ids.get(text(t)).copied()));
    }
    let drawn = |&i: &usize| (events[i]["op"] == "draw").then(|| text(&events[i]["id"]));
    let mut marks: HashSet<_> = seeds
        .iter()
        .chain(&nearby)
        .chain(&links)
        .filter_map(drawn)
        .collect();
    let related = |marks: &HashSet<&str>| {
        events
            .iter()
            .enumerate()
            .filter_map(|(i, e)| {
                (marks.contains(text(&e["target"]))
                    || (e["op"] == "clear"
                        && rows(&e["targets"]).iter().any(|v| marks.contains(text(v)))))
                .then_some(i)
            })
            .collect::<Vec<_>>()
    };
    let mut edits = related(&marks);
    let mut follow = Vec::new();
    if let Some(&late) = edits
        .iter()
        .rev()
        .find(|&&i| matches!(text(&events[i]["op"]), "undo" | "erase") && !nearby.contains(&i))
    {
        follow = context(events, late, 1000, 3000);
        marks.extend(follow.iter().filter_map(drawn));
        edits = related(&marks);
    }
    // Keep the last six edits ahead of ordinary context. Cap the entire response.
    let mut selected = Vec::new();
    for &i in seeds
        .iter()
        .chain(&edits[edits.len().saturating_sub(6)..])
        .chain(&links)
        .chain(&follow)
        .chain(&nearby)
    {
        if !selected.contains(&i) {
            selected.push(i)
        }
        if selected.len() == 20 {
            break;
        }
    }
    selected.sort_unstable();
    let ids: HashSet<_> = selected
        .iter()
        .filter_map(|&i| events[i]["id"].as_str())
        .collect();
    result["omitted_events"] = json!(events.len() - selected.len());
    result["omitted_edits"] = json!(edits.iter().filter(|i| !selected.contains(i)).count());
    result["details"]=json!("Latest literal matches and nearby events. Links are estimates. A clear with reason interact hides the overlay. Use --at SECONDS for detail.");
    let mut output = Vec::new();
    for i in selected {
        let e = &events[i];
        let mut item = compact(e);
        if seeds.contains(&i) {
            if let Some(s) = e["translation"].as_str() {
                item["translation"] = json!(excerpt(s, &needle))
            }
            let key = if e["op"] == "say" { "say" } else { "label" };
            item[key] = json!(excerpt(text(&e["text"]), &needle));
        }
        if e["op"] == "clear" {
            item["affected"] = json!(rows(&e["targets"])
                .iter()
                .filter(|t| ids.contains(text(t)))
                .collect::<Vec<_>>());
        }
        let refs = rows(&e["references"]);
        if !refs.is_empty() {
            item["refs"]=Value::Array(refs.iter().take(4).map(|r|json!({"word":r["word"],"ms":[r["start_ms"],r["end_ms"]],
                "candidates":rows(&r["candidates"]).iter().take(4).map(|c|&c["id"]).collect::<Vec<_>>()})).collect());
            if refs.len() > 4 {
                item["omitted_refs"] = json!(refs.len() - 4)
            }
            if refs.iter().any(|r| rows(&r["candidates"]).len() > 1) {
                item["ambiguous"] = json!(true)
            }
        }
        output.push(item)
    }
    result["events"] = Value::Array(output);
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn late_edits_follow_literal_translated_text() {
        let program = json!({"events":[
            {"op":"say","start_ms":100,"end_ms":400,"id":"s1","text":"street","translation":"Straße"},
            {"op":"draw","type":"box","start_ms":700,"end_ms":750,"id":"b1"},
            {"op":"undo","target":"b1","start_ms":30000,"end_ms":30000},
            {"op":"draw","type":"box","start_ms":30500,"end_ms":31000,"id":"b2"},
            {"op":"clear","targets":["b2"],"reason":"interact","start_ms":91000,"end_ms":91000}
        ]});
        let result = find(&program, &Value::Null, "STRASSE", 3).unwrap();
        assert_eq!(result["matches"], json!(["s1"]));
        assert_eq!(result["events"][2]["undo"], "b1");
        assert_eq!(result["events"][4]["affected"], json!(["b2"]));
        assert_eq!(
            find(&program, &Value::Null, ".*", 1).unwrap()["events"],
            json!([])
        );
        assert!(find(&program, &Value::Null, " ", 1).is_err());
    }
}
