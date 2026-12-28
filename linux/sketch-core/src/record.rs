//! Screen capture is explicit, scoped to one output and independent of speech.
use crate::{
    capture::Capture,
    paths::{self, err, monotonic, Res},
    session::Session,
};
use serde_json::{json, Value};
use std::{
    env,
    ffi::CString,
    fs,
    os::unix::ffi::OsStrExt,
    path::Path,
    process::{Command, Stdio},
    time::Duration,
};

const GRACE: Duration = Duration::from_secs(2);
fn tool(name: &str) -> bool {
    env::var_os("PATH").is_some_and(|p| env::split_paths(&p).any(|dir| dir.join(name).is_file()))
}
fn sufficient(path: &Path, mib: u64) -> bool {
    let Ok(p) = CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    let mut info = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // The output is initialized by statvfs only on success.
    if unsafe { libc::statvfs(p.as_ptr(), info.as_mut_ptr()) } != 0 {
        return false;
    }
    let s = unsafe { info.assume_init() };
    (s.f_bavail as u128) * (s.f_frsize as u128) >= mib as u128 * 1024 * 1024
}
pub fn display() -> Option<(String, i32, i32)> {
    let reply = Command::new("timeout")
        .args(["-k", "1", "2", "hyprctl", "monitors", "-j"])
        .stderr(Stdio::null())
        .stdin(Stdio::null())
        .output()
        .ok()?;
    if !reply.status.success() {
        return None;
    }
    let array: Value = serde_json::from_slice(&reply.stdout).ok()?;
    let m = array.as_array()?.iter().find(|m| m["focused"] == true)?;
    let name = m["name"].as_str()?.to_owned();
    if name.is_empty() || name.starts_with('-') {
        return None;
    }
    Some((
        name,
        m["x"].as_i64()?.try_into().ok()?,
        m["y"].as_i64()?.try_into().ok()?,
    ))
}

fn command(output: &str, path: &Path) -> Vec<String> {
    let mut args = [
        "setpriv",
        "--pdeathsig",
        "SIGINT",
        "wf-recorder",
        "-o",
        output,
        "--no-dmabuf",
        // Encoder estimate only. Keep variable frame times for short motion.
        "-B",
        "15",
        "-c",
        "libx264",
        "-p",
        "preset=ultrafast",
        "-p",
        "crf=23",
        "-x",
        "yuv420p",
        "-F",
        r"scale=trunc(min(iw\,1920)/2)*2:-2",
        "-f",
    ]
    .map(str::to_owned)
    .to_vec();
    args.push(path.to_string_lossy().into_owned());
    args
}
#[derive(Default)]
pub struct Screen {
    output: String,
    rec: Option<Capture>,
    shot: Option<Capture>,
    stopping: Vec<Capture>,
    clips: usize,
    pending: Option<(f64, String, Option<String>)>,
    last_shot: f64,
    last_disk: f64,
}
impl Screen {
    pub fn active(&self) -> bool {
        self.rec.is_some()
    }
    pub fn start(&mut self, s: &mut Session, output: String) -> Res<()> {
        if self.active()
            || output.is_empty()
            || !["wf-recorder", "setpriv", "grim", "ffmpeg"]
                .iter()
                .all(|n| tool(n))
        {
            return Err("Missing tools for screen capture".into());
        }
        if !sufficient(&s.path, 128) {
            return Err("Low disk space".into());
        }
        let file = format!("screen-{:02}.mkv", self.clips + 1);
        paths::atomic(&s.path.join("screen-requested"), b"")?;
        let child = Capture::start(command(&output, &s.path.join(&file))).map_err(err)?;
        s.push(json!({"action":"record","surface":"screen","clip":file,"output":output}))?;
        self.clips += 1;
        self.rec = Some(child);
        self.output = output;
        self.last_disk = monotonic();
        Ok(())
    }
    pub fn schedule(&mut self, label: String, id: Option<String>) {
        if self.active() {
            self.pending = Some((monotonic() + 0.125, label, id))
        }
    }
    pub fn snapshot(&mut self, s: &mut Session, pass: bool) -> Res<()> {
        let now = monotonic();
        if pass || !self.active() {
            self.pending = None
        }
        if self.pending.as_ref().is_none_or(|p| p.0 > now) {
            return Ok(());
        }
        let (_, label, id) = self.pending.take().unwrap();
        if now - self.last_shot < 0.35 || s.frames.len() >= 80 {
            return Ok(());
        }
        if let Some(shot) = &mut self.shot {
            if shot.reap(GRACE).map_err(err)?.is_none() {
                return Ok(());
            }
        }
        let file = format!("mark-{:03}.jpg", s.frames.len() + 1);
        let mut args = [
            "grim",
            "-o",
            &self.output,
            "-s",
            "1",
            "-t",
            "jpeg",
            "-q",
            "91",
        ]
        .map(str::to_owned)
        .to_vec();
        args.push(s.path.join(&file).to_string_lossy().into_owned());
        self.shot = Some(Capture::start(args).map_err(err)?);
        self.last_shot = now;
        let mut e = json!({"file":file,"ms":s.ms(),"label":label});
        if let Some(id) = id {
            e["mark_id"] = json!(id)
        }
        s.frames.push(e);
        Ok(())
    }
    pub fn stop(&mut self, s: &mut Session) -> Res<()> {
        self.pending = None;
        let recording = self.active();
        for mut c in [self.shot.take(), self.rec.take()].into_iter().flatten() {
            c.interrupt().map_err(err)?;
            self.stopping.push(c);
        }
        if recording {
            s.push(json!({"surface":"screen","action":"stop"}))?;
        }
        Ok(())
    }
    pub fn poll(&mut self, s: &Session) -> Res<bool> {
        let mut i = 0;
        while i < self.stopping.len() {
            if self.stopping[i].reap(GRACE).map_err(err)?.is_some() {
                self.stopping.swap_remove(i);
            } else {
                i += 1;
            }
        }
        if let Some(c) = &mut self.rec {
            if c.reap(GRACE).map_err(err)?.is_some() {
                return Err("Capture stopped unexpectedly".into());
            }
            if monotonic() - self.last_disk > 3.0 {
                self.last_disk = monotonic();
                if !sufficient(&s.path, 64) {
                    return Err("Low disk space".into());
                }
            }
        }
        Ok(!self.active() && self.stopping.is_empty())
    }
}

fn mux(clip: &Path, wav: &Path, offset: i64, duration: i64) -> bool {
    let target = clip.with_extension("mux.mkv");
    let seek = format!("{:.3}", offset.max(0) as f64 / 1000.);
    let mut filter = if offset < 0 {
        format!("adelay={}:all=1,apad", offset.unsigned_abs())
    } else {
        "apad".into()
    };
    if duration > 0 {
        filter.push_str(&format!(",atrim=duration={:.3}", duration as f64 / 1000.));
    }
    for codec in ["flac", "aac"] {
        let mut c = Command::new("timeout");
        c.args(["-k", "1", "35", "ffmpeg", "-nostdin", "-v", "error", "-i"])
            .arg(clip)
            .args(["-ss", &seek, "-i"])
            .arg(wav)
            .args([
                "-map", "0:v:0", "-map", "1:a:0", "-c:v", "copy", "-c:a", codec, "-af", &filter,
            ]);
        if duration <= 0 {
            c.arg("-shortest");
        }
        if c.arg(&target)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|v| v.success())
            && target.metadata().is_ok_and(|m| m.len() > 0)
            && fs::rename(&target, clip).is_ok()
        {
            return true;
        }
        let _ = fs::remove_file(&target);
    }
    false
}
pub fn finish_audio(s: &Session) -> bool {
    let wav = s.path.join(".voice.wav");
    let speech = paths::read(&s.path.join("speech.json")).unwrap_or_default();
    let offset = speech["audio_offset_ms"].as_i64().unwrap_or(0);
    let mut ok = true;
    for (i, e) in s.events.iter().enumerate() {
        if let Some(file) = e["clip"].as_str() {
            let path = s.path.join(file);
            if !path
                .symlink_metadata()
                .is_ok_and(|m| m.is_file() && m.len() > 0)
            {
                ok = false;
                continue;
            }
            if !s.standalone {
                let start = e["ms"].as_i64().unwrap_or(0);
                let end = s.events[i + 1..]
                    .iter()
                    .find(|j| j["action"] == "stop")
                    .and_then(|j| j["ms"].as_i64())
                    .unwrap_or(s.ms());
                ok &= wav.is_file() && mux(&path, &wav, start - offset, end - start);
            }
        }
    }
    ok
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scoped_software_record_command() {
        let cmd = command("TEST-1", Path::new("sample.mkv"));
        assert_eq!(cmd[3..6], ["wf-recorder", "-o", "TEST-1"]);
        assert!(cmd.contains(&"libx264".into()));
        assert!(cmd.contains(&"--no-dmabuf".into()));
        assert!(Capture::start(vec!["unscoped".into()]).is_err());
    }
}
