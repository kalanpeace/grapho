//! Command-line library of completed sessions. Metadata and text views do
//! not invoke a decoder. The live selector takes a separate, narrower path.
use super::{io_error, live::LiveReader, media, read_json, regular, rows};
use crate::{evidence, paths};
use chrono::DateTime;
use regex::Regex;
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    fs,
    io::{BufRead, BufReader, Read, Write},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::LazyLock,
};

static SESSION_ID: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[0-9]{4}-[0-9]{2}-[0-9]{2}_[0-9]{2}-[0-9]{2}-[0-9]{2}_[a-z0-9_-]+$").unwrap()
});
const USAGE: &str =
    "Usage: voice-sketch sketches [list | latest | live | SESSION_ID] [--limit N] [--search TEXT]
  live [--cursor CURSOR]       Read the current board, up to 24 events
  --wait-ms MS                 With a live cursor, wait once for a change (0–10000)
  --json                       Show saved session metadata and paths
  --brief                      Show a bounded summary with omissions
  --find TEXT                  Locate text, speech and related edits in a saved session
  --focus [PHRASE]             Select context, optionally around a unique spoken phrase
  --references                 Show speech, word-linked marks and edits
  --notation                   Show one line per saved event
  --at SECONDS                 Inspect nearby words, events and related shapes
  --drawing | --inkml          Export the drawing program or exact timed samples
  --changes                    Scan saved clips locally for candidate change times
  --crop ID                    Extract one screen detail locally
  --frames ID_OR_SECONDS       Sample up to seven local images
  --burst ID_OR_SECONDS        Inspect up to 48 consecutive recorded frames";
const SELECT_SAVED: &str = "Choose latest or a saved session ID for this command.";

#[derive(Clone, Copy, Debug, PartialEq)]
enum View<'a> {
    Default,
    Json,
    Brief,
    Find(&'a str),
    Focus(Option<&'a str>),
    References,
    Notation,
    At(f64),
    Drawing,
    Inkml,
    Changes,
    Crop(&'a str),
    Frames(&'a str),
    Burst(&'a str),
}

struct Options<'a> {
    session: &'a str,
    cursor: Option<&'a str>,
    wait_ms: u64,
    search: Option<&'a str>,
    limit: usize,
    view: View<'a>,
}

fn parse(args: &[String]) -> Result<Options<'_>, String> {
    let mut session = None;
    let mut cursor = None;
    let mut wait_ms = None;
    let mut search = None;
    let mut limit = 10;
    let mut view = View::Default;
    let mut tail = args.iter().map(String::as_str).peekable();
    let mut positional_only = false;
    while let Some(arg) = tail.next() {
        if !positional_only && arg == "--" {
            positional_only = true;
            continue;
        }
        if positional_only || !arg.starts_with('-') {
            if session.replace(arg).is_some() {
                return Err("Choose only one session.".into());
            }
            continue;
        }
        let (flag, value) = arg
            .split_once('=')
            .map_or((arg, None), |(k, v)| (k, Some(v)));
        let mut required = || {
            value
                .or_else(|| tail.next())
                .ok_or_else(|| format!("Missing value for {flag}."))
        };
        let chosen = match flag {
            "--cursor" => {
                cursor = Some(required()?);
                continue;
            }
            "--wait-ms" => {
                wait_ms = Some(
                    required()?
                        .parse::<u64>()
                        .map_err(|_| "Expected an integer number of milliseconds.")?,
                );
                continue;
            }
            "--search" => {
                search = Some(required()?);
                continue;
            }
            "--limit" => {
                limit = required()?
                    .parse::<usize>()
                    .map_err(|_| "Use a positive list limit.")?;
                if limit == 0 {
                    return Err("Use a positive list limit.".into());
                }
                continue;
            }
            "--find" => View::Find(required()?),
            "--focus" => View::Focus(value.or_else(|| tail.next_if(|s| !s.starts_with('-')))),
            "--crop" => View::Crop(required()?),
            "--frames" => View::Frames(required()?),
            "--burst" => View::Burst(required()?),
            "--at" => View::At(required()?.parse().map_err(|_| "Expected seconds.")?),
            _ if value.is_some() => return Err(format!("Unexpected value for {flag}.")),
            "--json" => View::Json,
            "--brief" => View::Brief,
            "--changes" => View::Changes,
            "--references" => View::References,
            "--notation" => View::Notation,
            "--drawing" => View::Drawing,
            "--inkml" => View::Inkml,
            _ => return Err(format!("Unknown sketches option {flag}. Use --help.")),
        };
        if view != View::Default {
            return Err("Select one sketch view at a time.".into());
        }
        view = chosen;
    }
    let session = session.unwrap_or("list");
    if !matches!(session, "list" | "latest" | "live") && !SESSION_ID.is_match(session) {
        return Err("Use list, latest or a session ID from local-voice sketches list.".into());
    }
    if matches!(session, "list" | "live") && !matches!(view, View::Default | View::Json) {
        return Err(SELECT_SAVED.into());
    }
    if session == "live" && search.is_some() {
        return Err("Use live with --cursor, --limit or --wait-ms.".into());
    }
    if session != "live" && wait_ms.is_some() {
        return Err("Only live sessions accept --wait-ms.".into());
    }
    if session != "live" && cursor.is_some() {
        return Err("Only live sessions accept --cursor.".into());
    }
    Ok(Options {
        session,
        cursor,
        wait_ms: wait_ms.unwrap_or(0),
        search,
        limit,
        view,
    })
}

fn read_text(path: &Path) -> Result<String, String> {
    let mut text = String::new();
    regular(path)
        .and_then(|mut file| file.read_to_string(&mut text))
        .map_err(io_error)?;
    Ok(text)
}

fn folders(root: &Path, selector: &str) -> Result<Vec<PathBuf>, String> {
    if !root.is_dir() {
        return Ok(Vec::new());
    }
    let paths = if matches!(selector, "list" | "latest") {
        fs::read_dir(root)
            .map_err(io_error)?
            .filter_map(Result::ok)
            .filter(|e| {
                e.file_name()
                    .to_str()
                    .is_some_and(|name| SESSION_ID.is_match(name))
            })
            .map(|e| e.path())
            .collect()
    } else {
        vec![root.join(selector)]
    };
    let uid = paths::uid();
    let mut folders: Vec<_> = paths
        .into_iter()
        .filter_map(|path| {
            let info = path.symlink_metadata().ok()?;
            if !info.is_dir() || info.uid() != uid {
                return None;
            }
            let manifest = path.join("manifest.json").symlink_metadata().ok()?;
            if !manifest.is_file() || manifest.uid() != uid {
                return None;
            }
            Some((manifest.modified().ok()?, path))
        })
        .collect();
    folders.sort_unstable_by(|a, b| b.cmp(a));
    Ok(folders.into_iter().map(|(_, path)| path).collect())
}

fn matches_query(path: &Path, query: Option<&str>) -> bool {
    let Some(term) = query.filter(|s| !s.is_empty()) else {
        return true;
    };
    let folded = |s: &str| s.to_uppercase().to_lowercase();
    let needle = folded(term);
    read_text(&path.join("transcript.txt")).is_ok_and(|s| folded(&s).contains(&needle))
}

fn near(event: &Value, from: &str, to: &str, at: i64) -> bool {
    event[from].as_i64().is_some_and(|start| {
        let end = event[to].as_i64().unwrap_or(start);
        start <= at.saturating_add(2000) && end >= at.saturating_sub(2000)
    })
}

fn add_ids<'a>(ids: &mut HashSet<&'a str>, list: &'a Value) {
    ids.extend(rows(list).iter().filter_map(Value::as_str));
}

// Include older shapes mentioned by edits and speech even if the selected
// four-second interval contains no drawing of its own.
fn moment(
    folder: &Path,
    meta: &Value,
    program: &Value,
    speech: &Value,
    seconds: f64,
) -> Result<Value, String> {
    let duration = meta["duration_ms"].as_f64().ok_or("Missing duration.")?;
    if !seconds.is_finite() || seconds < 0. || seconds > duration / 1000. {
        return Err("Choose a time in seconds inside this recording.".into());
    }
    let at = (seconds * 1000.).round_ties_even() as i64;
    let events = rows(&program["events"]);
    let nearby: Vec<_> = events
        .iter()
        .filter(|e| near(e, "start_ms", "end_ms", at))
        .collect();
    let mut ids = HashSet::new();
    for event in &nearby {
        if let Some(target) = event["target"].as_str() {
            ids.insert(target);
        }
        for reference in rows(&event["references"]) {
            for candidate in rows(&reference["candidates"]) {
                if let Some(id) = candidate["id"].as_str() {
                    ids.insert(id);
                }
                add_ids(&mut ids, &candidate["box_ids"]);
            }
        }
        for field in ["box_ids", "near_boxes", "in_view"] {
            add_ids(&mut ids, &event[field]);
        }
        for hit in rows(&event["hits"]) {
            add_ids(&mut ids, &hit["near_boxes"]);
        }
        for end in ["from", "to"] {
            add_ids(&mut ids, &event[end]["near_boxes"]);
        }
    }
    let related: Vec<_> = events
        .iter()
        .filter(|e| {
            e["id"].as_str().is_some_and(|id| ids.contains(id))
                && !near(e, "start_ms", "end_ms", at)
        })
        .collect();
    let words: Vec<_> = rows(&speech["segments"])
        .iter()
        .flat_map(|s| rows(&s["words"]))
        .filter(|w| near(w, "from_ms", "to_ms", at))
        .collect();
    let media: Vec<_> = rows(&meta["media"])
        .iter()
        .filter(|m| near(m, "ms", "end_ms", at))
        .collect();
    Ok(
        json!({"id":meta["id"],"folder":folder,"at_ms":at,"clock":program["clock"],
        "events":nearby,"related_shapes":related,"words":words,"media":media}),
    )
}

fn inkml(folder: &Path, meta: &Value, program: &Value, speech: &Value) -> Result<String, String> {
    let origin =
        DateTime::parse_from_rfc3339(meta["created"].as_str().ok_or("Missing creation time.")?)
            .map_err(|_| "Invalid session creation time.")?
            .timestamp_millis();
    let input = BufReader::new(regular(&folder.join("timeline.jsonl")).map_err(io_error)?);
    let mut raw = Vec::new();
    for line in input.lines() {
        raw.push(serde_json::from_str(&line.map_err(io_error)?).map_err(|_| "Invalid timeline.")?);
    }
    Ok(evidence::inkml_exact(program, &raw, speech, meta, origin))
}

fn render_saved(
    folder: &Path,
    meta: &Value,
    item: Value,
    options: &Options<'_>,
) -> Result<String, String> {
    let drawing_path = folder.join("drawing.json");
    let drawing = || {
        read_json(&drawing_path)
            .filter(|program| program["events"].is_array())
            .ok_or_else(|| "Expected a saved drawing file.".to_string())
    };
    let speech = || read_json(&folder.join("speech.json")).unwrap_or(Value::Null);
    let json = |value: Value| Ok(format!("{value}\n"));
    match options.view {
        View::Default => read_text(&folder.join("prompt.md")),
        View::Json => {
            let mut result = meta.clone();
            if let (Some(fields), Value::Object(pairs)) = (result.as_object_mut(), item) {
                fields.extend(pairs);
            }
            json(result)
        }
        View::Drawing => read_text(&drawing_path),
        View::Brief => {
            let summary = match read_json(&folder.join("brief.json")).filter(|v| v.is_object()) {
                Some(cached) => cached,
                None => evidence::brief(
                    &drawing()?,
                    meta["id"].as_str().ok_or("Missing session ID.")?,
                ),
            };
            json(summary)
        }
        View::Inkml => inkml(folder, meta, &drawing()?, &speech()),
        View::Find(query) => json(super::find::find(&drawing()?, meta, query, options.limit)?),
        View::At(sec) => json(moment(folder, meta, &drawing()?, &speech(), sec)?),
        View::Focus(phrase) => Ok(format!(
            "{}\n",
            evidence::focus_checked(&drawing()?, phrase)?
        )),
        View::References => Ok(format!("{}\n", evidence::references_checked(&drawing()?)?)),
        View::Notation => Ok(format!("{}\n", evidence::notation(&drawing()?))),
        View::Changes => json(media::changes(folder, meta, options.limit)?),
        View::Crop(id) => json(media::crop(folder, meta, &drawing()?, id)?),
        View::Frames(target) | View::Burst(target) => {
            let program = if media::seconds(target).is_some() {
                Value::Null
            } else {
                drawing()?
            };
            json(media::frames(
                folder,
                meta,
                &program,
                target,
                matches!(options.view, View::Burst(_)),
            )?)
        }
    }
}

fn show(root: &Path, options: &Options<'_>, out: &mut impl Write) -> Result<(), String> {
    if options.session == "live" {
        let state = LiveReader::default().check_saved(
            options.cursor,
            options.limit,
            options.wait_ms,
            false,
        )?;
        return writeln!(out, "{state}").map_err(io_error);
    }
    let mut results = Vec::new();
    for folder in folders(root, options.session)? {
        let Some(name) = folder.file_name().and_then(|v| v.to_str()) else {
            continue;
        };
        let manifest = folder.join("manifest.json");
        let Some(meta) = read_json(&manifest) else {
            continue;
        };
        if meta["id"] != name
            || meta["status"] != "complete"
            || !matches_query(&folder, options.search)
        {
            continue;
        }
        let item = json!({"id":name,"folder":folder,"manifest":manifest,"drawing":folder.join("drawing.json"),
            "prompt":folder.join("prompt.md"),"created":meta["created"],"duration_ms":meta["duration_ms"]});
        if options.session != "list" {
            let text = render_saved(&folder, &meta, item, options)?;
            return out.write_all(text.as_bytes()).map_err(io_error);
        }
        results.push(item);
        if results.len() >= options.limit {
            break;
        }
    }
    let missing = || format!("No matching completed sketches in {}", root.display());
    if options.session != "list" {
        if options.view == View::Json {
            writeln!(out, "null").map_err(io_error)?;
        }
        return Err(missing());
    }
    if options.view == View::Json {
        writeln!(out, "{}", Value::Array(results)).map_err(io_error)?;
    } else if results.is_empty() {
        writeln!(out, "{}", missing()).map_err(io_error)?;
    } else {
        for row in results {
            let duration =
                (row["duration_ms"].as_f64().unwrap_or_default() / 1000.).round_ties_even() as i64;
            writeln!(
                out,
                "{}\t{duration}s\t{}",
                row["id"].as_str().unwrap_or_default(),
                row["prompt"].as_str().unwrap_or_default()
            )
            .map_err(io_error)?;
        }
    }
    Ok(())
}

pub fn sketches(args: &[String]) -> Result<(), String> {
    if args
        .iter()
        .any(|arg| matches!(arg.as_str(), "--help" | "-h"))
    {
        println!("{USAGE}");
        return Ok(());
    }
    let options = parse(args)?;
    show(&paths::sketches(), &options, &mut std::io::stdout().lock())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn never_routes_live_or_list_requests_to_media() {
        for op in ["--burst", "--crop", "--frames", "--focus", "--find"] {
            for selector in ["live", "list"] {
                let args = [selector.to_owned(), op.to_owned(), "b2".to_owned()];
                assert!(matches!(parse(&args),Err(ref e) if e==SELECT_SAVED));
            }
        }
        for arg in ["../session", ".draft-abc", "--at=1", "--limit=0"] {
            assert!(parse(&[arg.to_owned()]).is_err());
        }
        let args = ["live", "--wait-ms=125", "--cursor", "abc:3"].map(str::to_owned);
        let options = parse(&args).unwrap();
        assert_eq!(options.wait_ms, 125);
        assert_eq!(options.cursor, Some("abc:3"));
        for args in [["latest", "--wait-ms=10"], ["live", "--wait-ms=-1"]] {
            assert!(parse(&args.map(str::to_owned)).is_err());
        }
        let args = ["latest", "--focus", "undo that"].map(str::to_owned);
        assert_eq!(parse(&args).unwrap().view, View::Focus(Some("undo that")));
        let args = ["latest", "--frames", "1", "--changes"].map(str::to_owned);
        assert!(parse(&args).is_err());
    }
    #[test]
    fn moment_includes_earlier_targets_and_words() {
        let program = json!({"clock":"ms","events":[
            {"id":"b1","op":"draw","start_ms":100,"end_ms":120},
            {"id":"b2","op":"draw","start_ms":200,"end_ms":220},
            {"id":"b3","op":"draw","start_ms":300,"end_ms":320},
            {"op":"undo","target":"b1","start_ms":45000,"end_ms":45000},
            {"op":"say","id":"s1","references":[{"candidates":[{"id":"b3"}]}],"start_ms":45020,"end_ms":45500}
        ]});
        let speech =
            json!({"segments":[{"words":[{"text":"that","from_ms":45020,"to_ms":45100}]}]});
        let meta = json!({"id":"test","duration_ms":46000,"media":[{"ms":42000,"end_ms":45400}]});
        let query = |s| moment(Path::new("synthetic"), &meta, &program, &speech, s);
        let out = query(45.).unwrap();
        assert_eq!(out["events"].as_array().unwrap().len(), 2);
        assert_eq!(out["related_shapes"][0]["id"], "b1");
        assert_eq!(out["related_shapes"][1]["id"], "b3");
        assert_eq!(out["words"][0]["text"], "that");
        assert_eq!(out["media"][0]["ms"], 42000);
        for invalid in [f64::NAN, f64::INFINITY, -1., 47.] {
            assert!(query(invalid).is_err());
        }
    }
}
