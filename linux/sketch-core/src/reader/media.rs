//! Explicit local media reads, available only for completed sessions.
//! FFmpeg gets a verified regular file on fd 0, never a client-supplied
//! path or URL. Audio is excluded. No temporary media is written.
use super::{regular, rows};
use crate::paths;
use regex::Regex;
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    io::{self, Read},
    path::Path,
    process::{Command, Output, Stdio},
    sync::LazyLock,
};

static MARK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z][0-9]+$").unwrap());
static STILL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^mark-[0-9]+\.jpg$").unwrap());
static SCREEN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^screen-[0-9]+\.mkv$").unwrap());
static SECONDS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[0-9]{1,10}(?:\.[0-9]{1,6})?$").unwrap());
static TIMING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"frame:(\d+)\s+pts:(-?\d+)[^\n]*\nlavfi\.signalstats\.YDIF=([0-9.eE+-]+)").unwrap()
});

const SCALE: &str = r"scale=min(iw\,768):min(ih\,512):force_original_aspect_ratio=decrease";
const INVALID_TIMING: &str = "Frame timestamps unavailable. Check the local clip.";
const INVALID_FRAME: &str = "Incomplete image from the local decoder.";
const UNAVAILABLE: &str = "Screen recording unavailable.";
const BURST_LIMIT: usize = 48;

// Name validation is separate from the file descriptor check. Only the
// stored media pattern for this session is ever passed to regular().
#[derive(Clone, Copy)]
struct Clip<'a> {
    name: &'a str,
    start: i64,
    end: i64,
}

impl<'a> Clip<'a> {
    fn parse(row: &'a Value) -> Option<Self> {
        let name = row["file"].as_str().filter(|s| SCREEN.is_match(s))?;
        let start = row["ms"].as_i64()?;
        let end = row["end_ms"].as_i64()?;
        if start < 0 || end < start {
            return None;
        }
        Some(Self { name, start, end })
    }
    fn contains(self, at: i64) -> bool {
        (self.start..=self.end).contains(&at)
    }
}

pub(super) fn seconds(target: &str) -> Option<i64> {
    if !SECONDS.is_match(target) {
        return None;
    }
    Some((target.parse::<f64>().ok()? * 1000.).round_ties_even() as i64)
}

fn screen_mark<'a>(program: &'a Value, id: &str) -> Result<&'a Value, String> {
    if !MARK.is_match(id) {
        return Err("Use a screen mark ID such as b1.".into());
    }
    rows(&program["events"])
        .iter()
        .find(|e| {
            e["id"] == id
                && e["surface"] == "screen"
                && matches!(e["op"].as_str(), Some("draw" | "point"))
        })
        .ok_or_else(|| "No such screen mark. Use --drawing for IDs.".into())
}

fn region(mark: &Value, margin: f64) -> Result<[f64; 4], String> {
    let size = &mark["canvas"];
    let (width, height) = (
        size[0].as_f64().unwrap_or(0.),
        size[1].as_f64().unwrap_or(0.),
    );
    if width <= 0. || height <= 0. {
        return Err("Missing screen dimensions.".into());
    }
    let coords = |point: &Value| -> Result<(f64, f64), String> {
        let missing = "Missing screen coordinates.";
        Ok((
            point["x"].as_f64().ok_or(missing)?,
            point["y"].as_f64().ok_or(missing)?,
        ))
    };
    let (x, y, u, v) = if let Some(from) = mark.get("from") {
        let (a, b) = coords(from)?;
        let (c, d) = coords(&mark["to"])?;
        (a.min(c), b.min(d), a.max(c), b.max(d))
    } else {
        let bounds = mark.get("bounds").unwrap_or(mark);
        let (x, y) = coords(bounds)?;
        (
            x,
            y,
            x + bounds["width"].as_f64().unwrap_or(0.),
            y + bounds["height"].as_f64().unwrap_or(0.),
        )
    };
    let (left, top, right, bottom) = (
        (x - margin).max(0.),
        (y - margin).max(0.),
        (u + margin).min(width),
        (v + margin).min(height),
    );
    if left >= right || top >= bottom {
        return Err("Mark is outside the recorded screen.".into());
    }
    Ok([
        left / width,
        top / height,
        (right - left) / width,
        (bottom - top) / height,
    ])
}

fn crop_filter(mark: &Value, margin: f64) -> Result<String, String> {
    let [x, y, w, h] = region(mark, margin)?;
    Ok(format!("crop=iw*{w}:ih*{h}:iw*{x}:ih*{y}"))
}

// The descriptor stays seekable, unlike a pipe. A filename change during
// decoding cannot redirect the read. Never use input metadata in a command.
fn decoder(
    folder: &Path,
    name: &str,
    seek_ms: Option<i64>,
    sparse: bool,
    timeout: &str,
) -> Result<Command, String> {
    let format = if STILL.is_match(name) {
        "mjpeg"
    } else if SCREEN.is_match(name) {
        "matroska"
    } else {
        return Err(UNAVAILABLE.into());
    };
    let file = regular(&folder.join(name)).map_err(|_| UNAVAILABLE)?;
    let mut cmd = Command::new("timeout");
    cmd.stdin(Stdio::from(file)).args([
        "--kill-after=2s",
        timeout,
        "ffmpeg",
        "-v",
        "error",
        "-nostdin",
        "-hwaccel",
        "none",
    ]);
    if let Some(ms) = seek_ms {
        cmd.arg("-ss")
            .arg(format!("{:.3}", ms.max(0) as f64 / 1000.));
        if sparse {
            cmd.arg("-noaccurate_seek");
        }
    }
    cmd.args([
        "-protocol_whitelist",
        "file",
        "-f",
        format,
        "-i",
        "/proc/self/fd/0",
        "-map",
        "0:v:0",
        "-an",
        "-sn",
        "-dn",
    ]);
    Ok(cmd)
}

fn decode(mut cmd: Command, filters: &str, count: usize, native: bool) -> Result<Output, String> {
    let message = if native {
        "Could not inspect consecutive frames. Try --frames or the local clip."
    } else {
        "Could not sample this recording."
    };
    cmd.args(["-vf", filters]);
    if native {
        cmd.args(["-fps_mode", "passthrough"]);
    }
    // Multipart supplies explicit lengths for JPEGs. No binary marker
    // scanning, intermediate files or duplicate copies of a clip.
    let out = cmd
        .arg("-frames:v")
        .arg(count.to_string())
        .args(["-q:v", "2", "-f", "mpjpeg", "-c:v", "mjpeg", "pipe:1"])
        .output()
        .map_err(|_| "The local FFmpeg decoder or timeout command is unavailable.")?;
    if !out.status.success() {
        return Err(message.into());
    }
    Ok(out)
}

fn jpeg_parts(mut data: &[u8], limit: usize) -> Result<Vec<&[u8]>, String> {
    let mut parts = Vec::new();
    while !data.is_empty() {
        data = data.strip_prefix(b"--ffmpeg\r\n").ok_or(INVALID_FRAME)?;
        if data.is_empty() {
            break;
        }
        if parts.len() == limit {
            return Err(INVALID_FRAME.into());
        }
        let end = data
            .windows(4)
            .position(|s| s == b"\r\n\r\n")
            .ok_or(INVALID_FRAME)?;
        let headers = std::str::from_utf8(&data[..end]).map_err(|_| INVALID_FRAME)?;
        let length = headers
            .lines()
            .filter_map(|s| s.split_once(':'))
            .find(|(key, _)| key.eq_ignore_ascii_case("Content-length"))
            .and_then(|(_, n)| n.trim().parse::<usize>().ok())
            .ok_or(INVALID_FRAME)?;
        let (part, rest) = data[end + 4..]
            .split_at_checked(length)
            .ok_or(INVALID_FRAME)?;
        if !part.starts_with(b"\xff\xd8") || !part.ends_with(b"\xff\xd9") {
            return Err(INVALID_FRAME.into());
        }
        parts.push(part);
        data = rest.strip_prefix(b"\r\n").ok_or(INVALID_FRAME)?;
    }
    Ok(parts)
}

pub(super) fn crop(
    folder: &Path,
    meta: &Value,
    program: &Value,
    id: &str,
) -> Result<Value, String> {
    let mark = screen_mark(program, id)?;
    let at = mark["end_ms"].as_i64().ok_or("Missing mark time.")?;
    let filters = format!("{},{SCALE}", crop_filter(mark, 64.)?);
    for still in [true, false] {
        for row in rows(&meta["media"]) {
            let Some(name) = row["file"].as_str() else {
                continue;
            };
            let (frame_ms, seek) = if still {
                if row["mark_id"] != id || !STILL.is_match(name) {
                    continue;
                }
                let Some(ms) = row["ms"].as_i64() else {
                    continue;
                };
                (ms, None)
            } else {
                let Some(clip) = Clip::parse(row).filter(|c| c.contains(at)) else {
                    continue;
                };
                let ms = at.saturating_add(65).min(clip.end - 1).max(clip.start);
                (ms, Some(ms - clip.start))
            };
            let Ok(cmd) = decoder(folder, name, seek, false, "12s") else {
                continue;
            };
            let Ok(out) = decode(cmd, &filters, 1, false) else {
                continue;
            };
            let Ok(parts) = jpeg_parts(&out.stdout, 1) else {
                continue;
            };
            let Some(image) = parts.first() else {
                continue;
            };
            let dest = folder.join(format!("crop-{id}.jpg"));
            paths::atomic(&dest, image)?;
            return Ok(
                json!({"id":id,"mark_ms":at,"source":name,"frame_ms":frame_ms,
                "timing":if still {"linked still"}else{"approximate seek"},"file":dest}),
            );
        }
    }
    Err("No usable still or video for this mark. Check the recording locally.".into())
}

fn timestamps(data: &[u8], count: usize) -> Result<Vec<(i64, f64)>, String> {
    let mut result = Vec::new();
    let text = String::from_utf8_lossy(data);
    for (i, row) in TIMING.captures_iter(&text).take(count).enumerate() {
        if row[1].parse::<usize>().ok() != Some(i) {
            return Err(INVALID_TIMING.into());
        }
        let pts = row[2].parse::<i64>().map_err(|_| INVALID_TIMING)?;
        let change = row[3].parse::<f64>().map_err(|_| INVALID_TIMING)?;
        if !change.is_finite() {
            return Err(INVALID_TIMING.into());
        }
        result.push((pts, (change * 1000.).round_ties_even() / 1000.));
    }
    if result.len() != count {
        return Err(INVALID_TIMING.into());
    }
    Ok(result)
}

pub(super) fn frames(
    folder: &Path,
    meta: &Value,
    program: &Value,
    target: &str,
    native: bool,
) -> Result<Value, String> {
    let (at, mark) = if let Some(at) = seconds(target) {
        (at, None)
    } else {
        let event = screen_mark(program, target)?;
        (
            event["end_ms"].as_i64().ok_or("Missing mark time.")?,
            Some(event),
        )
    };
    let clip = rows(&meta["media"])
        .iter()
        .filter_map(Clip::parse)
        .find(|c| c.contains(at))
        .ok_or("Choose a time or mark inside one screen recording.")?;
    let start = clip.start.max(at - 750);
    let end = clip.end.min(at.saturating_add(750));
    let count = if native {
        BURST_LIMIT + 1
    } else {
        (1 + (end - start) / 250).min(7) as usize
    };
    let mut filters = vec![if native {
        format!("trim=start=0:end={:.3}", (end - start) as f64 / 1000.)
    } else {
        "fps=4:start_time=0:round=up".to_owned()
    }];
    if let Some(event) = mark {
        filters.push(crop_filter(event, 100.)?);
    }
    filters.push(SCALE.to_owned());
    if native {
        // The metadata filter can emit one extra record before the encoder
        // stops. Verify a consecutive timestamp for every returned image.
        filters.push(r"settb=1/1000,signalstats,metadata=mode=print:key=lavfi.signalstats.YDIF:file='pipe\:2'".to_owned());
    }
    let cmd = decoder(
        folder,
        clip.name,
        Some(start - clip.start),
        !native,
        if native { "15s" } else { "12s" },
    )?;
    let out = decode(cmd, &filters.join(","), count, native)?;
    let parts = jpeg_parts(&out.stdout, count)?;
    if parts.is_empty() {
        return Err(if native {
            "No recorded frame in that interval. Try --frames for a held image."
        } else {
            "No frames at this time. Check the local clip."
        }
        .into());
    }
    let times = if native {
        timestamps(&out.stderr, parts.len())?
    } else {
        Vec::new()
    };
    let id = mark.map(|_| target);
    let key = id.map_or_else(|| at.to_string(), str::to_owned);
    let prefix = if native { "burst" } else { "frames" };
    let mut output = Vec::new();
    for (i, part) in parts.iter().take(BURST_LIMIT).enumerate() {
        let name = format!("{prefix}-{key}-{i}.jpg");
        let dest = folder.join(&name);
        paths::atomic(&dest, part)?;
        output.push(if native {
            let (pts, change) = times[i];
            json!({"ms":start.saturating_add(pts),"change":change,"file":name})
        } else {
            json!({"ms":start.saturating_add(250*i as i64),"file":dest})
        });
    }
    if native {
        Ok(
            json!({"at_ms":at,"source":clip.name,"mark_id":id,"folder":folder,
            "approximate":true,"truncated":parts.len()>BURST_LIMIT,"frames":output,
            "note":concat!("Recorded frame times relative to an estimated clip start. Change is mean absolute ",
                "luma difference from the preceding frame. Missing or static frames are not synthesized.")}),
        )
    } else {
        Ok(
            json!({"at_ms":at,"source":clip.name,"mark_id":id,"approximate":true,"interval_ms":250,"frames":output,
            "omissions":"Only sampled times are shown. Try --burst for short changes between samples."}),
        )
    }
}

const WIDTH: usize = 192;
const HEIGHT: usize = 108;
const PERIOD: i64 = 125;
const FILTER: &str = concat!(
    "fps=8:start_time=0:round=up,scale=192:108:flags=area,format=gray,",
    "tblend=all_mode=difference,lut=y='if(gte(val,22),255,0)'"
);

#[derive(Clone, Copy, Debug, PartialEq)]
struct Bounds {
    left: usize,
    top: usize,
    right: usize,
    bottom: usize,
}

impl Bounds {
    fn merge(&mut self, b: Self) {
        self.left = self.left.min(b.left);
        self.top = self.top.min(b.top);
        self.right = self.right.max(b.right);
        self.bottom = self.bottom.max(b.bottom);
    }
    fn xywh(self) -> [usize; 4] {
        [
            self.left,
            self.top,
            self.right - self.left,
            self.bottom - self.top,
        ]
    }
}

fn bounds(mask: &[u8]) -> Option<Bounds> {
    let mut area = Bounds {
        left: WIDTH,
        top: HEIGHT,
        right: 0,
        bottom: 0,
    };
    let mut count = 0;
    for (i, &sample) in mask.iter().enumerate() {
        if sample != 255 {
            continue;
        }
        count += 1;
        let (x, y) = (i % WIDTH, i / WIDTH);
        area.merge(Bounds {
            left: x,
            top: y,
            right: x + 1,
            bottom: y + 1,
        });
    }
    (count >= 8).then_some(area)
}

#[derive(Default)]
struct Changes {
    first: Vec<Value>,
    tail: VecDeque<Value>,
    total: usize,
    limit: usize,
}

impl Changes {
    fn push(&mut self, clip: &str, start: i64, end: i64, area: Bounds) {
        let event = json!({"ms":start,"end_ms":end,"box":area.xywh(),"clip":clip});
        self.total += 1;
        let n = self.limit / 2;
        if self.first.len() < self.limit - n {
            self.first.push(event);
        } else if n > 0 {
            if self.tail.len() == n {
                self.tail.pop_front();
            }
            self.tail.push_back(event);
        }
    }
}

fn scan(input: &mut impl Read, clip: Clip<'_>, changes: &mut Changes) -> Result<(), String> {
    let mut mask = [0u8; WIDTH * HEIGHT];
    let mut cluster: Option<(i64, i64, Bounds)> = None;
    let mut at = clip.start;
    loop {
        // read_exact alone cannot distinguish a clean EOF from a torn mask.
        let n = match input.read(&mut mask) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => return Err("Unable to read a screen clip.".into()),
        };
        input
            .read_exact(&mut mask[n..])
            .map_err(|_| "Incomplete motion sample.")?;
        at = at.saturating_add(PERIOD);
        if at > clip.end {
            continue;
        }
        if let Some(area) = bounds(&mask) {
            match cluster.as_mut() {
                Some((_, last, prev)) => {
                    *last = at;
                    prev.merge(area);
                }
                None => cluster = Some((at, at, area)),
            }
        } else if let Some((start, end, area)) = cluster.take() {
            changes.push(clip.name, start, end, area);
        }
    }
    if let Some((start, end, area)) = cluster {
        changes.push(clip.name, start, end, area);
    }
    Ok(())
}

pub(super) fn changes(folder: &Path, meta: &Value, limit: usize) -> Result<Value, String> {
    let mut changes = Changes {
        limit: limit.clamp(1, 100),
        ..Changes::default()
    };
    let mut clips = 0;
    for row in rows(&meta["media"]) {
        if !row["file"]
            .as_str()
            .is_some_and(|name| SCREEN.is_match(name))
        {
            continue;
        }
        let clip = Clip::parse(row).ok_or("Missing or invalid screen clip.")?;
        clips += 1;
        let mut cmd = decoder(folder, clip.name, None, false, "300s")?;
        let mut child = cmd
            .args([
                "-vf", FILTER, "-pix_fmt", "gray", "-f", "rawvideo", "pipe:1",
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| "Could not start the local decoder.")?;
        let result = match child.stdout.take() {
            Some(mut stream) => scan(&mut stream, clip, &mut changes),
            None => Err("Unable to read a screen clip.".into()),
        };
        if result.is_err() {
            let _ = child.kill();
        }
        let status = child.wait().map_err(|_| "Unable to read a screen clip.")?;
        result?;
        if !status.success() {
            return Err("Unable to read a screen clip.".into());
        }
    }
    if clips == 0 {
        return Err("This session has no recorded screen clips.".into());
    }
    changes.first.extend(changes.tail);
    Ok(json!({"id":meta["id"],"clips":clips,"total":changes.total,
        "omitted":changes.total-changes.first.len(),"grid":[WIDTH,HEIGHT],"step_ms":PERIOD,
        "changes":changes.first,"approximate":true,
        "note":concat!("Candidate changes in logical time, box x,y,w,h on the reduced grid. ",
            "Ink and animations count. Small, brief or low-contrast changes can be missed.")}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reader::Fixture;
    use std::{fs, os::unix::fs::MetadataExt};

    #[test]
    fn clamp_region_and_reject_other_surfaces_paths_and_links() {
        let mark = json!({"id":"b1","op":"draw","surface":"screen","x":0,"y":0,"width":100,"height":50,
            "canvas":[640,360],"end_ms":15});
        assert_eq!(
            region(&mark, 64.).unwrap(),
            [0., 0., 164. / 640., 114. / 360.]
        );
        let program = json!({"events":[mark,{"id":"p1","op":"draw","surface":"sketch"}]});
        for id in ["../b1", "b99", "p1", "b1.jpg"] {
            assert!(screen_mark(&program, id).is_err());
        }
        assert!(seconds("../b1").is_none());
        assert!(seconds("-1").is_none());
        assert_eq!(seconds("3.500"), Some(3500));
        let root = Fixture::new();
        paths::atomic(&root.0.join("other"), b"synthetic").unwrap();
        std::os::unix::fs::symlink("other", root.0.join("screen-01.mkv")).unwrap();
        for name in [
            "../screen-01.mkv",
            "screen-01.mkv",
            "/etc/passwd",
            "file:///tmp/example",
        ] {
            let meta = json!({"media":[{"file":name,"ms":0,"end_ms":5000}]});
            assert!(frames(&root.0, &meta, &program, "b1", false).is_err());
            assert!(crop(&root.0, &meta, &program, "b1").is_err());
            assert!(changes(&root.0, &meta, 10).is_err());
        }
    }

    #[test]
    fn motion_noise_floor_clustering_and_output_budget() {
        let mut mask = vec![0u8; WIDTH * HEIGHT];
        mask[WIDTH * 5 + 4..WIDTH * 5 + 11].fill(255);
        assert!(bounds(&mask).is_none());
        mask[WIDTH * 6 + 12] = 255;
        assert_eq!(bounds(&mask).unwrap().xywh(), [4, 5, 9, 2]);
        let mut stream = Vec::new();
        for _ in 0..6 {
            stream.extend_from_slice(&mask);
            stream.extend_from_slice(&mask);
            stream.extend_from_slice(&[0; WIDTH * HEIGHT]);
        }
        let clip = Clip {
            name: "screen-01.mkv",
            start: 900,
            end: 9900,
        };
        let mut out = Changes {
            limit: 4,
            ..Changes::default()
        };
        scan(&mut stream.as_slice(), clip, &mut out).unwrap();
        assert_eq!(out.total, 6);
        assert_eq!(out.first[0]["ms"], 1025);
        assert_eq!(out.first[0]["end_ms"], 1150);
        assert_eq!(out.first[0]["box"], json!([4, 5, 9, 2]));
        assert_eq!(out.first[1]["ms"], 1400);
        assert_eq!(out.tail[0]["ms"], 2525);
        assert_eq!(out.tail[1]["ms"], 2900);
        assert!(scan(&mut &mask[..17], clip, &mut out).is_err());
    }

    #[test]
    fn truncated_frames_and_missing_timestamps_do_not_produce_wrong_evidence() {
        let data=b"--ffmpeg\r\nContent-type: image/jpeg\r\nContent-length: 4\r\n\r\n\xff\xd8\xff\xd9\r\n--ffmpeg\r\n";
        assert_eq!(jpeg_parts(data, 1).unwrap().len(), 1);
        assert!(jpeg_parts(&data[..data.len() - 15], 1).is_err());
        assert!(jpeg_parts(data, 0).is_err());
        let log = b"frame:0    pts:10  pts_time:0.01\nlavfi.signalstats.YDIF=1.23456\n";
        assert_eq!(timestamps(log, 1).unwrap(), vec![(10, 1.235)]);
        assert!(timestamps(log, 2).is_err());
    }

    #[test]
    fn synthetic_flash_is_visible_in_native_burst_and_fast_video_is_capped() {
        if Command::new("ffmpeg")
            .arg("-version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_err()
        {
            return;
        }
        for rate in [15, 60] {
            let root = Fixture::new();
            let clip = root.0.join("screen-01.mkv");
            let status = Command::new("ffmpeg")
                .args([
                    "-nostdin", "-v", "error", "-hwaccel", "none", "-f", "lavfi", "-i",
                ])
                .arg(format!("color=black:s=160x90:r={rate}:d=3"))
                .args([
                    "-vf",
                    "drawbox=c=white:t=fill:enable='eq(n,26)'",
                    "-threads",
                    "1",
                    "-c:v",
                    "ffv1",
                ])
                .arg(&clip)
                .status()
                .unwrap();
            assert!(status.success());
            let original = fs::read(&clip).unwrap();
            let mut meta =
                json!({"id":"test","media":[{"ms":2000,"end_ms":5000,"file":"screen-01.mkv"}]});
            let program = json!({"events":[{"op":"draw","id":"b1","surface":"screen","end_ms":3500,
                "canvas":[160,90],"x":60,"y":26,"width":48,"height":28}]});
            let burst = frames(&root.0, &meta, &program, "3.5", true).unwrap();
            let seq = rows(&burst["frames"]);
            assert_eq!(burst["truncated"], rate == 60);
            assert!(seq
                .windows(2)
                .all(|w| w[0]["ms"].as_i64() <= w[1]["ms"].as_i64()));
            for row in seq {
                assert!((2750..4250).contains(&row["ms"].as_i64().unwrap()));
                let file = root.0.join(row["file"].as_str().unwrap());
                assert_eq!(file.metadata().unwrap().mode() & 0o777, 0o600);
            }
            if rate == 60 {
                assert_eq!(seq.len(), BURST_LIMIT);
            } else {
                let transitions: Vec<_> = seq
                    .iter()
                    .filter(|row| row["change"].as_f64().unwrap() > 100.)
                    .map(|row| row["ms"].as_i64().unwrap())
                    .collect();
                assert_eq!(transitions.len(), 2);
                assert!((transitions[0] - 3733).abs() <= 2);
                let sampled = frames(&root.0, &meta, &program, "b1", false).unwrap();
                assert_eq!(rows(&sampled["frames"]).len(), 7);
                assert_eq!(sampled["mark_id"], "b1");
                let detail = crop(&root.0, &meta, &program, "b1").unwrap();
                assert_eq!(detail["source"], "screen-01.mkv");
                let jpeg = fs::read(root.0.join("crop-b1.jpg")).unwrap();
                assert!(jpeg.starts_with(b"\xff\xd8"));
                paths::atomic(&root.0.join("mark-01.jpg"), &jpeg).unwrap();
                meta["media"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!({"file":"mark-01.jpg","ms":3510,"mark_id":"b1"}));
                assert_eq!(
                    crop(&root.0, &meta, &program, "b1").unwrap()["source"],
                    "mark-01.jpg"
                );
                assert_eq!(changes(&root.0, &meta, 4).unwrap()["clips"], 1);
            }
            assert_eq!(original, fs::read(&clip).unwrap());
        }
    }
}
