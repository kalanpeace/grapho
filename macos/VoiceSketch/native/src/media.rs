//! On-demand details from saved sessions. No decoder runs while recording.
use crate::paths;
use anyhow::{anyhow, bail, ensure, Context, Result};
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    fs::{self, Permissions},
    io::{Read, Write},
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::Path,
    process::{ChildStdout, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const SCALE: &str = r"scale=min(iw\,768):min(ih\,512):force_original_aspect_ratio=decrease";
const BURST_LIMIT: usize = 48;
const WIDTH: usize = 192;
const HEIGHT: usize = 108;
const STEP_MS: i64 = 125;
const DIFFERENCE: &str = "fps=8:start_time=0:round=up,scale=192:108:flags=area,format=gray,\
    tblend=all_mode=difference,lut=y='if(gte(val,22),255,0)'";

pub fn run(folder: &Path, meta: &Value, flag: &str, target: &str, limit: usize) -> Result<Value> {
    let folder_info = folder.symlink_metadata()?;
    ensure!(
        folder_info.is_dir()
            && folder_info.uid() == paths::uid()
            && !folder
                .file_name()
                .is_some_and(|n| n.as_encoded_bytes().starts_with(b".draft-"))
            && meta.get("status").is_none_or(|s| s == "complete"),
        "Choose a saved session."
    );
    let media = meta["media"].as_array().context("Missing media list.")?;
    match flag.strip_prefix("--").unwrap_or(flag) {
        "crop" => crop(folder, media, target),
        "frames" => frames(folder, media, target, false),
        "burst" => frames(folder, media, target, true),
        "changes" => changes(folder, media, limit),
        _ => bail!("Unknown media command."),
    }
}

fn digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

fn numbered(name: &str, prefix: &str, suffix: &str) -> bool {
    name.strip_prefix(prefix)
        .and_then(|s| s.strip_suffix(suffix))
        .is_some_and(digits)
}

struct Clip<'a> {
    name: &'a str,
    start: i64,
    end: i64,
}

fn clip(row: &Value) -> Option<Clip<'_>> {
    let name = row["file"].as_str()?;
    if !numbered(name, "screen-", ".mp4") && !numbered(name, "screen-", ".mkv") {
        return None;
    }
    let (start, end) = (row["ms"].as_i64()?, row["end_ms"].as_i64()?);
    (0 <= start && start <= end).then_some(Clip { name, start, end })
}

fn screen_mark(folder: &Path, id: &str) -> Result<Value> {
    ensure!(
        id.as_bytes().first().is_some_and(u8::is_ascii_lowercase) && digits(&id[1..]),
        "Use a screen mark ID such as b1."
    );
    let file =
        paths::owned(&folder.join("drawing.json")).context("Expected a saved drawing file.")?;
    let drawing: Value = serde_json::from_reader(std::io::BufReader::new(file))?;
    drawing["events"]
        .as_array()
        .context("Expected saved drawing events.")?
        .iter()
        .find(|e| {
            e["id"] == id && e["surface"] == "screen" && (e["op"] == "draw" || e["op"] == "point")
        })
        .cloned()
        .context("No such screen mark. Use --drawing for IDs.")
}

// Coordinates in the drawing use logical pixels. Fractional crop filters also work on Retina movies.
fn region(mark: &Value, margin: f64) -> Result<String> {
    let number = |v: &Value| v.as_f64().context("Missing screen coordinates.");
    let w = number(&mark["canvas"][0])?;
    let h = number(&mark["canvas"][1])?;
    ensure!(w > 0.0 && h > 0.0, "Missing screen dimensions.");
    let (x, y, u, v) = if let Some(a) = mark.get("from") {
        let (x, y) = (number(&a["x"])?, number(&a["y"])?);
        let (u, v) = (number(&mark["to"]["x"])?, number(&mark["to"]["y"])?);
        (x.min(u), y.min(v), x.max(u), y.max(v))
    } else {
        let b = mark.get("bounds").unwrap_or(mark);
        let (x, y) = (number(&b["x"])?, number(&b["y"])?);
        (
            x,
            y,
            x + b["width"].as_f64().unwrap_or(0.0),
            y + b["height"].as_f64().unwrap_or(0.0),
        )
    };
    let (left, top) = ((x - margin).max(0.0), (y - margin).max(0.0));
    let (right, bottom) = ((u + margin).min(w), (v + margin).min(h));
    ensure!(
        left < right && top < bottom,
        "Mark is outside the recorded screen."
    );
    Ok(format!(
        "crop=iw*{}:ih*{}:iw*{}:ih*{}",
        (right - left) / w,
        (bottom - top) / h,
        left / w,
        top / h
    ))
}

fn ffmpeg(folder: &Path, name: &str, seek: Option<i64>, held_frame: bool) -> Result<Command> {
    // Hand the already-checked descriptor to FFmpeg. Reopening the pathname would
    // leave a symlink race. A regular file on stdin remains seekable via /dev/fd.
    let file = paths::owned(&folder.join(name))?;
    let mut cmd = Command::new("ffmpeg");
    cmd.stdin(file)
        .stderr(Stdio::null())
        .args(["-v", "error", "-nostdin"]);
    if let Some(ms) = seek {
        cmd.arg("-ss").arg((ms as f64 / 1000.0).to_string());
        if held_frame {
            // Sparse recordings can hold a frame that predates the seek.
            cmd.arg("-noaccurate_seek");
        }
    }
    if !name.ends_with(".jpg") {
        let format = if name.ends_with(".mp4") {
            "mov"
        } else {
            "matroska"
        };
        cmd.args(["-f", format, "-i", "/dev/fd/0"]);
    } else {
        cmd.args(["-f", "image2pipe", "-c:v", "mjpeg", "-i", "pipe:0"]);
    }
    cmd.arg("-an");
    Ok(cmd)
}

// Drain stdout concurrently with the deadline so neither a full pipe nor a
// stalled decoder can hang the reader. Always reap the process on failure.
fn decode<T>(
    cmd: &mut Command,
    seconds: u64,
    read: impl FnOnce(ChildStdout) -> Result<T>,
) -> Result<T> {
    let mut child = cmd
        .stdout(Stdio::piped())
        .spawn()
        .context("Could not launch ffmpeg.")?;
    let pipe = child.stdout.take().unwrap();
    let waiter = thread::spawn(move || -> Result<()> {
        let deadline = Instant::now() + Duration::from_secs(seconds);
        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    ensure!(status.success(), "Unable to read a screen clip.");
                    return Ok(());
                }
                Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(2)),
                result => {
                    let _ = child.kill();
                    let _ = child.wait();
                    result?;
                    bail!("Screen clip decoding timed out.");
                }
            }
        }
    });
    let output = read(pipe);
    waiter
        .join()
        .map_err(|_| anyhow!("Unable to wait for ffmpeg."))??;
    output
}

fn crop(folder: &Path, media: &[Value], id: &str) -> Result<Value> {
    let mark = screen_mark(folder, id)?;
    let at = mark["end_ms"].as_i64().context("Missing mark time.")?;
    let filter = format!("{},{SCALE}", region(&mark, 64.0)?);
    for still in [true, false] {
        for row in media {
            let (name, frame, seek) = if still {
                let name = row["file"].as_str().unwrap_or_default();
                if row["mark_id"] != id || !numbered(name, "mark-", ".jpg") {
                    continue;
                }
                (
                    name,
                    row["ms"].as_i64().context("Missing still time.")?,
                    None,
                )
            } else {
                let Some(c) = clip(row).filter(|c| (c.start..=c.end).contains(&at)) else {
                    continue;
                };
                let frame = at.saturating_add(65).min(c.end - 1);
                (c.name, frame, Some((frame - c.start).max(0)))
            };
            let Ok(mut cmd) = ffmpeg(folder, name, seek, false) else {
                continue;
            };
            cmd.args([
                "-frames:v",
                "1",
                "-vf",
                &filter,
                "-q:v",
                "2",
                "-f",
                "image2pipe",
                "-c:v",
                "mjpeg",
                "pipe:1",
            ]);
            let mut tmp = tempfile::NamedTempFile::new_in(folder)?;
            let result = decode(&mut cmd, 12, |mut pipe| {
                let mut magic = [0; 2];
                pipe.read_exact(&mut magic)?;
                ensure!(magic == [0xff, 0xd8], "Invalid JPEG.");
                tmp.write_all(&magic)?;
                std::io::copy(&mut pipe, &mut tmp)?;
                Ok(())
            });
            if result.is_err() {
                continue;
            }
            let dest = folder.join(format!("crop-{id}.jpg"));
            tmp.persist(&dest)?;
            return Ok(
                json!({"id":id, "mark_ms":at, "source":name, "frame_ms":frame,
                "timing": if still {"linked still"} else {"approximate seek"}, "file":dest}),
            );
        }
    }
    bail!("No usable still or video for this mark. Check the recording locally.")
}

pub fn seconds_ms(target: &str) -> Option<i64> {
    let (whole, fraction) = target
        .split_once('.')
        .map_or((target, None), |(a, b)| (a, Some(b)));
    if !digits(whole) || whole.len() > 10 || fraction.is_some_and(|s| !digits(s) || s.len() > 6) {
        return None;
    }
    Some((target.parse::<f64>().ok()? * 1000.0).round_ties_even() as i64)
}

// Read the filter's integer millisecond PTS rather than assuming constant frame rate.
fn timestamps(path: &Path, count: usize) -> Result<Vec<(i64, f64)>> {
    let text = fs::read_to_string(path)?;
    let mut lines = text.lines();
    let parse = |line: Option<&str>, n: usize, diff: Option<&str>| -> Option<(i64, f64)> {
        let mut fields = line?.split_ascii_whitespace();
        let index = fields
            .next()?
            .strip_prefix("frame:")?
            .parse::<usize>()
            .ok()?;
        let pts = fields.next()?.strip_prefix("pts:")?.parse::<i64>().ok()?;
        let delta = diff?
            .strip_prefix("lavfi.signalstats.YDIF=")?
            .parse::<f64>()
            .ok()?;
        if n != index || !delta.is_finite() {
            return None;
        }
        Some((pts, format!("{delta:.3}").parse().ok()?))
    };
    (0..count)
        .map(|i| {
            parse(lines.next(), i, lines.next())
                .context("Frame timestamps unavailable. Check the local clip.")
        })
        .collect()
}

fn frames(folder: &Path, media: &[Value], target: &str, burst: bool) -> Result<Value> {
    let (at, mark) = if let Some(ms) = seconds_ms(target) {
        (ms, None)
    } else {
        let mark = screen_mark(folder, target)?;
        (
            mark["end_ms"].as_i64().context("Missing mark time.")?,
            Some(mark),
        )
    };
    let c = media
        .iter()
        .filter_map(clip)
        .find(|c| (c.start..=c.end).contains(&at))
        .context("Choose a time or mark inside one screen recording.")?;
    let start = (at - 750).max(c.start);
    let end = at.saturating_add(750).min(c.end);
    let mut cmd = ffmpeg(folder, c.name, Some(start - c.start), !burst)
        .context("Screen recording unavailable.")?;
    let mut filters = vec![if burst {
        format!("trim=start=0:end={}", (end - start) as f64 / 1000.0)
    } else {
        "fps=4:start_time=0:round=up".into()
    }];
    if let Some(m) = &mark {
        filters.push(region(m, 100.0)?);
    }
    filters.push(SCALE.into());
    let count = if burst {
        filters.push("settb=1/1000,signalstats,metadata=mode=print:key=lavfi.signalstats.YDIF:file=timing.txt".into());
        cmd.args(["-map", "0:v:0", "-fps_mode", "passthrough"]);
        BURST_LIMIT + 1 // one extra tells us whether the requested window was truncated
    } else {
        7.min(1 + (end - start) as usize / 250)
    };

    // Keep intermediate JPEGs inside a private directory. Publish completed files
    // atomically on the same filesystem without following stale destination links.
    let tmp = tempfile::Builder::new()
        .permissions(Permissions::from_mode(0o700))
        .tempdir_in(folder)?;
    cmd.current_dir(tmp.path())
        .arg("-vf")
        .arg(filters.join(","))
        .arg("-frames:v")
        .arg(count.to_string())
        .args(["-q:v", "2", "-start_number", "0", "sample-%02d.jpg"]);
    decode(&mut cmd, if burst { 15 } else { 12 }, |_| Ok(())).context(if burst {
        "Could not inspect consecutive frames. Try --frames or the local clip."
    } else {
        "Could not sample this recording."
    })?;
    let samples: Vec<_> = (0..count)
        .map(|i| tmp.path().join(format!("sample-{i:02}.jpg")))
        .take_while(|p| p.is_file())
        .collect();
    if samples.is_empty() {
        if burst {
            bail!("No recorded frame in that interval. Try --frames for a held image.");
        }
        bail!("No frames at this time. Check the local clip.");
    }
    let times = if burst {
        timestamps(&tmp.path().join("timing.txt"), samples.len())?
    } else {
        vec![]
    };
    let mark_id = mark.as_ref().map(|_| target);
    let key = mark_id
        .map(str::to_string)
        .unwrap_or_else(|| at.to_string());
    let prefix = if burst { "burst" } else { "frames" };
    let mut output = Vec::new();
    for (i, sample) in samples.iter().take(BURST_LIMIT).enumerate() {
        let name = format!("{prefix}-{key}-{i}.jpg");
        let dest = folder.join(&name);
        fs::set_permissions(sample, Permissions::from_mode(0o600))?;
        fs::rename(sample, &dest)?;
        output.push(if burst {
            let (pts, change) = times[i];
            json!({"ms":start.checked_add(pts).context("Invalid frame time.")?, "change":change, "file":name})
        } else {
            json!({"ms":start+250*i as i64, "file":dest})
        });
    }
    Ok(if burst {
        json!({"at_ms":at, "source":c.name, "mark_id":mark_id, "folder":folder, "approximate":true,
            "truncated":samples.len()>BURST_LIMIT, "frames":output,
            "note":"Recorded frame times relative to an estimated clip start. Change is mean absolute luma difference from the preceding frame. Missing or static frames are not synthesized."})
    } else {
        json!({"at_ms":at, "source":c.name, "mark_id":mark_id, "approximate":true, "interval_ms":250,
            "frames":output, "omissions":"Only sampled times are shown. Try --burst for short changes between samples."})
    })
}

#[derive(Debug, PartialEq)]
struct Bounds {
    left: usize,
    top: usize,
    right: usize,
    bottom: usize,
}

impl Bounds {
    fn include(&mut self, other: Self) {
        self.left = self.left.min(other.left);
        self.top = self.top.min(other.top);
        self.right = self.right.max(other.right);
        self.bottom = self.bottom.max(other.bottom);
    }
}

fn bounds(mask: &[u8]) -> Option<Bounds> {
    // The difference filter emits 0 or 255. Reject isolated compression noise.
    if mask.iter().filter(|&&p| p == 255).take(8).count() < 8 {
        return None;
    }
    let mut b = Bounds {
        left: WIDTH,
        top: HEIGHT,
        right: 0,
        bottom: 0,
    };
    for (y, row) in mask.as_chunks::<WIDTH>().0.iter().enumerate() {
        if let Some(x) = row.iter().position(|&p| p == 255) {
            let u = row.iter().rposition(|&p| p == 255).unwrap();
            b.include(Bounds {
                left: x,
                top: y,
                right: u + 1,
                bottom: y + 1,
            });
        }
    }
    Some(b)
}

fn scan(mut stream: impl Read, clip: &Clip, mut emit: impl FnMut(Value)) -> Result<()> {
    let mut at = clip.start;
    let mut mask = [0; WIDTH * HEIGHT];
    let mut current: Option<(i64, i64, Bounds)> = None;
    let mut flush = |(start, end, b): (i64, i64, Bounds)| {
        emit(json!({"ms":start, "end_ms":end,
            "box":[b.left,b.top,b.right-b.left,b.bottom-b.top], "clip":clip.name}));
    };
    loop {
        let n = stream.read(&mut mask)?;
        if n == 0 {
            break;
        }
        stream
            .read_exact(&mut mask[n..])
            .context("Incomplete motion sample.")?;
        at = at.checked_add(STEP_MS).context("Invalid clip time.")?; // tblend drops the first frame
        if at > clip.end {
            continue;
        }
        if let Some(b) = bounds(&mask) {
            if let Some((_, last, area)) = &mut current {
                *last = at;
                area.include(b);
            } else {
                current = Some((at, at, b));
            }
        } else if let Some(change) = current.take() {
            flush(change);
        }
    }
    if let Some(change) = current {
        flush(change);
    }
    Ok(())
}

fn changes(folder: &Path, media: &[Value], limit: usize) -> Result<Value> {
    ensure!(limit > 0, "Use a positive limit.");
    let limit = limit.min(100);
    let mut first = vec![];
    let mut tail = VecDeque::new();
    let mut total = 0_usize;
    let mut clips = 0;
    for c in media.iter().filter_map(clip) {
        let mut cmd =
            ffmpeg(folder, c.name, None, false).context("Missing or invalid screen clip.")?;
        cmd.args([
            "-vf", DIFFERENCE, "-pix_fmt", "gray", "-f", "rawvideo", "pipe:1",
        ]);
        clips += 1;
        decode(&mut cmd, 300, |pipe| {
            scan(pipe, &c, |event| {
                total += 1;
                if first.len() < limit - limit / 2 {
                    first.push(event);
                } else if limit > 1 {
                    if tail.len() == limit / 2 {
                        tail.pop_front();
                    }
                    tail.push_back(event);
                }
            })
        })?;
    }
    ensure!(clips > 0, "This session has no recorded screen clips.");
    first.extend(tail);
    Ok(
        json!({"id":folder.file_name().and_then(|n| n.to_str()),"clips":clips,"total":total,
        "omitted":total-first.len(), "grid":[WIDTH,HEIGHT], "step_ms":STEP_MS,"changes":first,"approximate":true,
        "note":"Candidate changes in logical time, box x,y,w,h on the reduced grid. Ink and animations count. Small, brief or low-contrast changes can be missed."}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    fn drawing(folder: &Path) -> Result<()> {
        fs::write(
            folder.join("drawing.json"),
            json!({"events":[
                {"id":"b1","surface":"screen","op":"draw","end_ms":3500,
                 "canvas":[160,90],"x":5,"y":10,"width":25,"height":12},
                {"id":"b2","surface":"sketch","op":"draw","end_ms":3500}
            ]})
            .to_string(),
        )?;
        Ok(())
    }

    #[test]
    fn reject_untrusted_sources() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let folder = tmp.path();
        drawing(folder)?;
        let invalid = json!({"media":[{"file":"../screen-01.mp4","ms":2000,"end_ms":5000}]});
        for target in ["../b1", "b2", "b9", "b1"] {
            assert!(run(folder, &invalid, "--crop", target, 10).is_err());
        }
        assert!(run(folder, &invalid, "--changes", "", 10).is_err());
        assert!(run(folder, &invalid, "--frames", "3.5", 10).is_err());
        let media = json!({"media":[{"file":"screen-01.mp4","ms":2000,"end_ms":5000}]});
        symlink("drawing.json", folder.join("screen-01.mp4"))?;
        assert!(run(folder, &media, "--burst", "3.5", 10)
            .unwrap_err()
            .to_string()
            .contains("unavailable"));
        assert!(run(folder, &media, "--changes", "", 10)
            .unwrap_err()
            .to_string()
            .contains("invalid"));
        fs::rename(folder.join("drawing.json"), folder.join("external"))?;
        symlink("external", folder.join("drawing.json"))?;
        assert!(screen_mark(folder, "b1").is_err());
        Ok(())
    }

    #[test]
    fn coordinates_and_time() -> Result<()> {
        let arrow = json!({"canvas":[640,360],"from":{"x":100,"y":50},"to":{"x":5,"y":2}});
        let ink = json!({"canvas":[640,360],"bounds":{"x":5,"y":2,"width":95,"height":48}});
        assert_eq!(region(&arrow, 64.)?, region(&ink, 64.)?);
        assert_eq!(
            region(&arrow, 64.)?,
            format!("crop=iw*{}:ih*{}:iw*0:ih*0", 164. / 640., 114. / 360.)
        );
        assert!(region(&json!({"canvas":[1,1],"x":90,"y":90}), 64.).is_err());
        assert_eq!(seconds_ms("1.234500"), Some(1234));
        assert_eq!(seconds_ms("1.2355"), Some(1236));
        for target in ["-1", "1.", ".2", "0.1111111", "1e3", "b1", "../1", "NaN"] {
            assert_eq!(seconds_ms(target), None);
        }
        Ok(())
    }

    #[test]
    fn merge_adjacent_masks_and_reject_partial_frames() -> Result<()> {
        let mut mask = vec![0; WIDTH * HEIGHT];
        mask[5 * WIDTH + 4..5 * WIDTH + 11].fill(255);
        assert!(bounds(&mask).is_none());
        mask[6 * WIDTH + 12] = 255;
        let mut raw = mask.clone();
        mask[..8].fill(255);
        raw.extend(&mask);
        raw.extend(vec![0; WIDTH * HEIGHT]);
        raw.extend(&mask);
        let clip = Clip {
            name: "screen-01.mp4",
            start: 2400,
            end: 3000,
        };
        let mut output = vec![];
        scan(&raw[..], &clip, |row| output.push(row))?;
        assert_eq!(output.len(), 2);
        assert_eq!(
            output[0],
            json!({"ms":2525,"end_ms":2650,"box":[0,0,13,7],"clip":clip.name})
        );
        assert_eq!(output[1]["ms"], 2900);
        assert!(scan(&raw[..raw.len() - 1], &clip, |_| {}).is_err());
        Ok(())
    }

    fn synthetic(folder: &Path, name: &str, fps: u32, pulse: &str) -> Result<Value> {
        let mut cmd = Command::new("ffmpeg");
        cmd.current_dir(folder).args([
            "-nostdin",
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            &format!("color=black:s=320x180:r={fps}:d=3"),
            "-vf",
            &format!("drawbox=c=white:t=fill:enable='{pulse}'"),
            "-c:v",
            "libx264",
            name,
        ]);
        decode(&mut cmd, 12, |_| Ok(()))?;
        Ok(json!({"media":[{"file":name,"ms":2000,"end_ms":5000}]}))
    }

    #[test]
    fn stalled_decode_is_stopped() {
        let mut cmd = Command::new("ffmpeg");
        cmd.args([
            "-nostdin",
            "-v",
            "error",
            "-re",
            "-f",
            "lavfi",
            "-i",
            "color=black:s=16x16:d=5",
            "-f",
            "null",
            "-",
        ]);
        let error = decode(&mut cmd, 0, |mut stream| {
            std::io::copy(&mut stream, &mut std::io::sink())?;
            Ok(())
        })
        .unwrap_err();
        assert!(error.to_string().contains("timed out"));
    }

    fn private_jpeg(file: &Path) -> Result<()> {
        assert_eq!(file.symlink_metadata()?.permissions().mode() & 0o777, 0o600);
        assert!(fs::read(file)?.starts_with(&[0xff, 0xd8]));
        Ok(())
    }

    #[test]
    fn crop_fallback_and_native_flash() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let folder = tmp.path();
        drawing(folder)?;
        let mut media = synthetic(folder, "screen-02.mkv", 15, "eq(n,26)")?;
        let original = fs::read(folder.join("screen-02.mkv"))?;
        let still = folder.join("mark-01.jpg");
        media["media"]
            .as_array_mut()
            .unwrap()
            .push(json!({"file":"mark-01.jpg","ms":3520,"mark_id":"b1"}));
        fs::write(&still, b"bad still")?;
        let dest = folder.join("crop-b1.jpg");
        symlink("screen-02.mkv", &dest)?;
        let crop = run(folder, &media, "--crop", "b1", 10)?;
        assert_eq!(crop["source"], "screen-02.mkv");
        assert_eq!(crop["frame_ms"], 3565);
        private_jpeg(&dest)?;
        fs::copy(&dest, &still)?;
        let linked = run(folder, &media, "--crop", "b1", 10)?;
        assert_eq!(linked["source"], "mark-01.jpg");
        assert_eq!(linked["frame_ms"], 3520);
        let burst = run(folder, &media, "--burst", "b1", 10)?;
        assert_eq!(burst["truncated"], false);
        assert_eq!(burst["mark_id"], "b1");
        let mut changed = vec![];
        for f in burst["frames"].as_array().unwrap() {
            let ms = f["ms"].as_i64().unwrap();
            assert!((2750..4250).contains(&ms));
            private_jpeg(&folder.join(f["file"].as_str().unwrap()))?;
            if f["change"].as_f64().unwrap() > 100.0 {
                changed.push(ms);
            }
        }
        assert_eq!(changed.len(), 2);
        assert!((changed[0] - 3733).abs() <= 2);
        assert_eq!(fs::read(folder.join("screen-02.mkv"))?, original);
        Ok(())
    }

    #[test]
    fn sampled_frames_burst_cap_and_change_budget() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let folder = tmp.path();
        drawing(folder)?;
        let media = synthetic(folder, "screen-01.mp4", 60, "lt(mod(n,30),15)")?;
        for target in ["b1", "3.5"] {
            let frames = run(folder, &media, "--frames", target, 10)?;
            assert_eq!(frames["at_ms"], 3500);
            assert_eq!(frames["frames"].as_array().unwrap().len(), 7);
            for (i, f) in frames["frames"].as_array().unwrap().iter().enumerate() {
                assert_eq!(f["ms"], 2750 + i * 250);
                private_jpeg(Path::new(f["file"].as_str().unwrap()))?;
            }
        }
        let burst = run(folder, &media, "--burst", "3.5", 10)?;
        assert_eq!(burst["truncated"], true);
        assert_eq!(burst["frames"].as_array().unwrap().len(), BURST_LIMIT);
        assert!(run(folder, &media, "--changes", "", 0).is_err());
        let scan = run(folder, &media, "--changes", "", 3)?;
        assert_eq!(scan["total"], 11);
        assert_eq!(scan["omitted"], 8);
        assert_eq!(scan["changes"][0]["ms"], 2250);
        assert_eq!(scan["changes"][1]["ms"], 2500);
        assert_eq!(scan["changes"][2]["ms"], 4750);
        Ok(())
    }
}
