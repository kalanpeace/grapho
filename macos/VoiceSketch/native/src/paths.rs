//! Darwin paths compatible with Grapho, based on the portable Linux helpers.
use serde_json::Value;
use std::{
    env,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};
pub type Res<T> = Result<T, String>;
pub fn err(e: std::io::Error) -> String {
    e.to_string()
}
pub fn home() -> PathBuf {
    env::var_os("HOME")
        .map(PathBuf::from)
        .expect("HOME is required")
}
fn base(kind: &str, default: &str) -> PathBuf {
    env::var_os(format!("LOCAL_VOICE_{kind}_DIR"))
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            env::var_os(format!("XDG_{kind}_HOME"))
                .map(PathBuf::from)
                .unwrap_or_else(|| home().join(default))
                .join("local-voice")
        })
}
pub fn sketches() -> PathBuf {
    base("DATA", ".local/share").join("sketches")
}
pub fn runtime() -> PathBuf {
    env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join("Library/Caches"))
        .join("local-voice")
}
pub fn uid() -> u32 {
    unsafe { libc::getuid() }
}
pub fn monotonic() -> f64 {
    let mut t = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // Same sleep-excluding epoch as ProcessInfo.systemUptime in the UI.
    assert_eq!(
        unsafe { libc::clock_gettime(libc::CLOCK_UPTIME_RAW, &mut t) },
        0
    );
    t.tv_sec as f64 + t.tv_nsec as f64 / 1e9
}
pub fn mkdir(path: &Path) -> Res<()> {
    fs::DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(path)
        .map_err(err)?;
    let m = fs::symlink_metadata(path).map_err(err)?;
    if m.is_dir() && m.uid() == uid() {
        Ok(())
    } else {
        Err("Unsafe local directory".into())
    }
}
pub fn owned(path: &Path) -> std::io::Result<File> {
    let f = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let m = f.metadata()?;
    if !m.is_file() || m.uid() != uid() {
        return Err(std::io::Error::other("Not an owned regular file"));
    }
    Ok(f)
}
pub fn string(path: &Path) -> Option<String> {
    let mut text = String::new();
    owned(path).ok()?.read_to_string(&mut text).ok()?;
    Some(text)
}
pub fn read(path: &Path) -> Option<Value> {
    serde_json::from_str(&string(path)?).ok()
}
pub fn atomic(path: &Path, data: &[u8]) -> Res<()> {
    static N: AtomicU64 = AtomicU64::new(0);
    let tmp = path.with_file_name(format!(
        ".write-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    let mut f = OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&tmp)
        .map_err(err)?;
    if let Err(e) = f.write_all(data).and_then(|_| fs::rename(&tmp, path)) {
        let _ = fs::remove_file(&tmp);
        return Err(err(e));
    }
    Ok(())
}
pub fn json_file(path: &Path, v: &Value) -> Res<()> {
    let mut data = serde_json::to_vec(v).map_err(|e| e.to_string())?;
    data.push(b'\n');
    atomic(path, &data)
}
pub fn ticks(pid: u32) -> Option<String> {
    let mut info = std::mem::MaybeUninit::<libc::proc_bsdinfo>::uninit();
    let len = std::mem::size_of::<libc::proc_bsdinfo>() as i32;
    // SAFETY: the OS receives the exact storage for PROC_PIDTBSDINFO.
    if unsafe {
        libc::proc_pidinfo(
            pid.try_into().ok()?,
            libc::PROC_PIDTBSDINFO,
            0,
            info.as_mut_ptr().cast(),
            len,
        )
    } != len
    {
        return None;
    }
    let info = unsafe { info.assume_init() };
    (info.pbi_pid == pid && info.pbi_uid == uid())
        .then(|| (info.pbi_start_tvsec * 1_000_000 + info.pbi_start_tvusec).to_string())
}
pub fn marker(standalone: bool) -> PathBuf {
    runtime().join(if standalone {
        "board.json"
    } else {
        "sketch.json"
    })
}
pub fn live(standalone: bool) -> Option<(PathBuf, f64)> {
    let info = read(&marker(standalone))?;
    let name = info["name"].as_str()?;
    let tail = name.strip_prefix(".draft-")?;
    if tail.is_empty()
        || !tail
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return None;
    }
    let start = info["start"].as_f64()?;
    let age = monotonic() - start;
    if age < 0.0 || (!standalone && age > 1050.0) {
        return None;
    }
    let pid = u32::try_from(info["pid"].as_u64()?).ok()?;
    if ticks(pid)? != info["ticks"].as_str()? {
        return None;
    }
    let path = sketches().join(name);
    let m = path.symlink_metadata().ok()?;
    (m.is_dir() && m.uid() == uid()).then_some((path, start))
}
pub fn lock() -> Res<File> {
    mkdir(&runtime())?;
    let f = OpenOptions::new()
        .append(true)
        .create(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(runtime().join("mac-board.lock"))
        .map_err(err)?;
    use std::os::fd::AsRawFd;
    if unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        return Err("Grapho already has an open board.".into());
    }
    Ok(f)
}
pub fn nonce() -> Res<String> {
    let mut bytes = [0u8; 10];
    File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut bytes))
        .map_err(err)?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}
pub fn latest_paper() -> Option<PathBuf> {
    saved_papers().next().map(|(path, _)| path)
}
/// Complete boards with visible paper ink and their manifests, newest first.
pub fn saved_papers() -> impl Iterator<Item = (PathBuf, Value)> {
    let valid = regex::Regex::new(r"^\d{4}-\d\d-\d\d_\d\d-\d\d-\d\d_[a-z\d_-]+$").unwrap();
    let mut found = Vec::new();
    for entry in fs::read_dir(sketches()).into_iter().flatten().flatten() {
        let path = entry.path();
        if !entry.file_type().is_ok_and(|t| t.is_dir())
            || !valid.is_match(&entry.file_name().to_string_lossy())
        {
            continue;
        }
        let manifest = path.join("manifest.json");
        if let Ok(time) = manifest.symlink_metadata().and_then(|m| m.modified()) {
            found.push((time, path))
        }
    }
    found.sort_unstable_by(|a, b| b.cmp(a));
    found.into_iter().filter_map(|(_, p)| {
        let m = read(&p.join("manifest.json"))?;
        (m["status"] == "complete"
            && m["has_sketch"] == true
            && m["id"].as_str() == p.file_name().and_then(|s| s.to_str()))
        .then_some((p, m))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn private_atomic_reads() {
        let base = env::temp_dir().join(nonce().unwrap());
        mkdir(&base).unwrap();
        let dest = base.join("a");
        atomic(&dest, b"one").unwrap();
        atomic(&dest, b"two").unwrap();
        assert_eq!(string(&dest).as_deref(), Some("two"));
        assert_eq!(dest.metadata().unwrap().mode() & 0o777, 0o600);
        let link = base.join("b");
        std::os::unix::fs::symlink(&dest, &link).unwrap();
        assert!(string(&link).is_none());
        fs::remove_file(link).unwrap();
        fs::remove_file(dest).unwrap();
        fs::remove_dir(base).unwrap();
    }
}
