//! Voice Sketch readers. The live MCP route has no access to saved sketches or media.
#[path = "reader/find.rs"]
mod find;
#[path = "reader/library.rs"]
mod library;
#[path = "reader/live.rs"]
mod live;
#[path = "reader/mcp.rs"]
mod mcp;
#[cfg(not(target_os = "macos"))]
#[path = "reader/media.rs"]
mod media;
#[cfg(target_os = "macos")]
use crate::mac_media as media;

pub use library::sketches;
pub use live::snapshot;

#[cfg(target_os = "macos")]
#[path = "reader/delivery.rs"]
mod delivery;
#[cfg(target_os = "macos")]
pub use delivery::{feed, pair};
pub use mcp::serve;

use crate::paths::{self, owned as regular, read as read_json};
use serde_json::{json, Value};
use std::fs::OpenOptions;
use std::io::{self, BufRead, Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};

fn rows(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}

fn io_error(error: impl std::fmt::Display) -> String {
    error.to_string()
}

// A long, malformed request is a single bad request. Do not treat any
// remaining bytes after the limit as another caption or JSON-RPC message.
fn next_line(input: &mut impl BufRead, data: &mut Vec<u8>, limit: u64) -> io::Result<usize> {
    data.clear();
    let n = input.take(limit + 1).read_until(b'\n', data)?;
    if n as u64 > limit {
        if !data.ends_with(b"\n") {
            input.skip_until(b'\n')?;
        }
        data.clear();
    }
    Ok(n)
}

const CAPTION_LIMIT: u64 = 16384;
const CAPTION_LONG: &str = "Caption exceeds 16 KiB. Split long text into phrases.";
const BAD_TIME: &str = "Caption timestamps must be integer milliseconds within this board session.";

/// Validate one completed cue received by the panel. Interim cues are null.
/// Preserve the declared timing of an already normalized arrival-time row.
pub fn validate_caption(cue: &Value, now_ms: i64) -> Result<Value, String> {
    let mut result = normalize(cue, now_ms, 0)?;
    if !result.is_null() && cue["timing"] == "arrival" {
        result["timing"] = json!("arrival");
    }
    Ok(result)
}

fn normalize(cue: &Value, now: i64, offset: i64) -> Result<Value, String> {
    if !cue.is_object() {
        return Err("Expected a caption object.".into());
    }
    if cue.get("final").is_some_and(|v| v != true) {
        return Ok(Value::Null);
    }
    let text = cue["text"]
        .as_str()
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .ok_or("Each caption needs text.")?;
    let mut item = json!({"text":text});
    for key in ["translation", "language"] {
        if let Some(field) = cue.get(key) {
            if !field.is_string() {
                return Err("Translation and language must be text.".into());
            }
            item[key] = field.clone();
        }
    }
    let (from, to, timing) = if cue.get("from_ms").is_some() || cue.get("to_ms").is_some() {
        let time = |key: &str| {
            cue[key]
                .as_i64()
                .and_then(|t| t.checked_add(offset))
                .ok_or(BAD_TIME)
        };
        let (from, to) = (time("from_ms")?, time("to_ms")?);
        if from < 0 || from > to || to > now.saturating_add(100) {
            return Err(BAD_TIME.into());
        }
        (from, to, "source")
    } else {
        (now, now, "arrival")
    };
    item["from_ms"] = json!(from);
    item["to_ms"] = json!(to);
    item["timing"] = json!(timing);
    Ok(item)
}

pub fn captions(args: &[String]) -> Result<(), String> {
    let mut share = false;
    let mut from_now = false;
    let mut offset = None;
    let mut args = args.iter().map(String::as_str);
    while let Some(arg) = args.next() {
        match arg {
            "--share" => share = true,
            "--from-now" => from_now = true,
            "--offset-ms" => offset = Some(args.next().ok_or("Missing --offset-ms value.")?),
            "-h" | "--help" => {
                println!("Usage: voice-sketch captions [--share] [--offset-ms MS | --from-now]\nPipe final lines or JSON captions to the open independent board. Only --share also sends text to live readers.");
                return Ok(());
            }
            _ if arg.starts_with("--offset-ms=") => offset = arg.strip_prefix("--offset-ms="),
            _ => return Err("Use captions [--share] [--offset-ms MS | --from-now].".into()),
        }
    }
    if from_now && offset.is_some() {
        return Err("Use either --from-now or --offset-ms.".into());
    }
    let current = paths::live(true)
        .ok_or("Open Voice Sketch in independent mode before sending captions.")?;
    let elapsed = || ((paths::monotonic() - current.1) * 1000.).round_ties_even() as i64;
    let offset = if from_now {
        elapsed()
    } else {
        offset
            .unwrap_or("0")
            .parse::<i64>()
            .map_err(|_| "Expected integer milliseconds.")?
    };
    let mut input = io::stdin().lock();
    let mut data = Vec::new();
    while next_line(&mut input, &mut data, CAPTION_LIMIT).map_err(io_error)? != 0 {
        if data.is_empty() {
            return Err(CAPTION_LONG.into());
        }
        let line = std::str::from_utf8(&data)
            .map_err(|_| "Expected UTF-8 captions.")?
            .trim();
        if line.is_empty() {
            continue;
        }
        let row = if line.starts_with('{') {
            serde_json::from_str(line).map_err(|_| "Invalid caption JSON.")?
        } else {
            json!({"text":line})
        };
        let cue = normalize(&row, elapsed(), offset)?;
        if cue.is_null() {
            continue;
        }
        let mut encoded =
            serde_json::to_vec(&json!({"cue":cue,"share":share})).map_err(io_error)?;
        encoded.push(b'\n');
        if encoded.len() > CAPTION_LIMIT as usize {
            return Err(CAPTION_LONG.into());
        }
        if paths::live(true).as_ref() != Some(&current) {
            return Err("Board changed. Start a new caption stream.".into());
        }
        // O_APPEND and one write keep complete cues from multiple clients apart.
        let mut out = OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(current.0.join(".captions.jsonl"))
            .map_err(io_error)?;
        let info = out.metadata().map_err(io_error)?;
        if !info.is_file()
            || info.uid() != paths::uid()
            || info.nlink() != 1
            || info.mode() & 0o077 != 0
        {
            return Err("Invalid caption destination.".into());
        }
        if out.write(&encoded).map_err(io_error)? != encoded.len() {
            return Err("Caption write failed.".into());
        }
    }
    Ok(())
}

/// A dedicated, synthetic-only directory with no process-wide path changes.
/// Tests never look for the user's active board, saved files or recordings.
#[cfg(test)]
struct Fixture(std::path::PathBuf);

#[cfg(test)]
impl Fixture {
    fn new() -> Self {
        use std::os::unix::fs::DirBuilderExt;
        let path = std::env::temp_dir().join(format!(".draft-{}", paths::nonce().unwrap()));
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&path)
            .unwrap();
        Self(path)
    }
}
#[cfg(test)]
impl Drop for Fixture {
    fn drop(&mut self) {
        if let Ok(files) = std::fs::read_dir(&self.0) {
            for entry in files.flatten() {
                let _ = std::fs::remove_file(entry.path());
            }
        }
        let _ = std::fs::remove_dir(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn captions_are_final_text_only_and_offsets_preserve_intervals() {
        let mut cue = json!({"final":false});
        assert!(validate_caption(&cue, 500).unwrap().is_null());
        cue = json!({"text":" esta ","translation":"this","language":"es","from_ms":100,"to_ms":210,"ignored":"extra"});
        let out = normalize(&cue, 500, 200).unwrap();
        assert_eq!(
            out,
            json!({"text":"esta","translation":"this","language":"es","from_ms":300,"to_ms":410,"timing":"source"})
        );
        assert!(normalize(&cue, 500, -101).is_err());
        assert!(normalize(&cue, 500, 391).is_err());
        assert!(normalize(&cue, 500, i64::MAX).is_err());
        cue["from_ms"] = json!(false);
        assert!(validate_caption(&cue, 500).is_err());
        let arrival = normalize(&json!({"text":"hello"}), 456, 300).unwrap();
        assert_eq!(arrival["from_ms"], 456);
        assert_eq!(validate_caption(&arrival, 560).unwrap(), arrival);
    }
    #[test]
    fn overlong_line_is_consumed_entirely() {
        let mut reader = &b"123456789\nok\n"[..];
        let mut buf = Vec::new();
        assert_eq!(next_line(&mut reader, &mut buf, 4).unwrap(), 5);
        assert!(buf.is_empty());
        assert_eq!(next_line(&mut reader, &mut buf, 4).unwrap(), 3);
        assert_eq!(&buf, b"ok\n");
    }
}
