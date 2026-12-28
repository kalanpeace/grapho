//! Exercise the real write path in a child with disposable XDG folders.
use super::*;
use std::{env, os::unix::fs::MetadataExt};
fn mark(tool: &str, at: i64) -> V {
    json!({"action":"draw","tool":tool,"surface":"sketch","color":"#005544",
      "width":4,"size":[840,520],"view":[0,0,1],"ms":at,
      "points":[[50,60,at-10],[175,130,at]],"extent":[50,60,175,130]})
}

#[test]
fn publish_resume_captions_and_process_identity() {
    if env::var_os("VS_CHILD").is_none() {
        let home = env::temp_dir().join(paths::nonce().unwrap());
        paths::mkdir(&home).unwrap();
        let status = Command::new(env::current_exe().unwrap())
            .arg("--exact")
            .arg("session::tests::publish_resume_captions_and_process_identity")
            .env_clear()
            .env("HOME", &home)
            .env("VS_CHILD", &home)
            .env("XDG_RUNTIME_DIR", home.join("runtime"))
            .env("XDG_CACHE_HOME", home.join("cache"))
            .status()
            .unwrap();
        assert!(status.success());
        fs::remove_dir_all(home).unwrap();
        return;
    }
    let base = PathBuf::from(env::var_os("VS_CHILD").unwrap());
    assert_eq!(paths::home(), base);
    assert!(paths::sketches().starts_with(&base));
    assert!(paths::runtime().starts_with(&base));
    let lock = paths::lock().unwrap();
    assert!(paths::lock().is_err());
    let mut s = Session::new(None).unwrap();
    assert_eq!(paths::live(true).unwrap().0, s.path);
    assert!(paths::live(false).is_none());
    let identity = read(&paths::marker(true)).unwrap();
    let mut stale = identity.clone();
    stale["ticks"] = json!("stale");
    json_file(&paths::marker(true), &stale).unwrap();
    assert!(paths::live(true).is_none());
    json_file(&paths::marker(true), &identity).unwrap();
    let p = s.path.join(".captions.jsonl");
    let first = json!({"cue":{"text":"private </script>","timing":"arrival","from_ms":0,"to_ms":0},"share":false});
    let second = json!({"cue":{"text":"this one","timing":"source","from_ms":5,"to_ms":20,"translation":"este"},"share":true});
    let stream = format!("{first}\ninvalid\n{second}\n");
    atomic(&p, &stream.as_bytes()[..stream.len() - 3]).unwrap();
    s.captions().unwrap();
    assert_eq!(s.captions.len(), 1);
    assert!(s.events.is_empty());
    atomic(&p, stream.as_bytes()).unwrap();
    s.captions().unwrap();
    assert_eq!(s.captions.len(), 2);
    assert_eq!(s.invalid, 1);
    assert_eq!(s.push(mark("box", 40)).unwrap().as_deref(), Some("b1"));
    s.paper("before undo", (840, 520));
    s.push(json!({"action":"undo","surface":"sketch","ms":44}))
        .unwrap();
    s.push(mark("box", 65)).unwrap();
    let live = paths::string(&s.path.join("current.json")).unwrap();
    assert!(!live.contains("private"));
    assert!(live.contains("this one"));
    assert_eq!(s.events.len(), 4);
    s.duration = Some(110);
    s.paper("last sketch", (840, 520));
    let saved = s.finish().unwrap();
    assert!(paths::live(true).is_none());
    assert_eq!(paths::latest_paper().as_ref(), Some(&s.path));
    let mode = preference(None).unwrap();
    assert_eq!(mode, "short");
    let short = saved.copy_text().unwrap().0;
    assert!(short.contains(saved.id.as_ref().unwrap()));
    assert!(!short.contains("private"));
    preference(Some("off")).unwrap();
    assert!(saved.copy_text().is_none());
    let m = read(&s.path.join("manifest.json")).unwrap();
    assert_eq!(m["duration_ms"], 110);
    assert_eq!(m["invalid_captions"], 1);
    assert_eq!(m["media"].as_array().unwrap().len(), 2);
    assert_eq!(m["has_sketch"], true);
    let d = read(&s.path.join("drawing.json")).unwrap();
    assert_eq!(d["visible_ids"]["sketch"], json!(["b2"]));
    assert!(d["events"]
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e["op"] == "undo" && e["target"] == "b1"));
    let html = paths::string(&s.path.join("replay.html")).unwrap();
    assert!(!html.contains("private </script>"));
    assert!(!html.contains("SESSION_DATA"));
    for entry in fs::read_dir(&s.path).unwrap().flatten() {
        assert_eq!(entry.metadata().unwrap().mode() & 0o077, 0);
    }
    let mut restored = Session::new(None).unwrap();
    restored.resume(&s.path).unwrap();
    assert_eq!(restored.events.len(), 1);
    assert_eq!(restored.events[0]["restored_line"], 4);
    assert!(restored.captions.is_empty());
    assert!(restored.resume(&s.path).is_err());
    restored.cancel();
    let mut dict = Session::new(Some(monotonic() - 1.)).unwrap();
    assert_eq!(paths::live(false).unwrap().0, dict.path);
    assert!(paths::live(true).is_none());
    dict.push(mark("box", 120)).unwrap();
    json_file(&dict.path.join("speech.json"),&json!({"segments":[{"text":"here","from_ms":90,"to_ms":200,"words":[{"text":"here","from_ms":100,"to_ms":147}]}]})).unwrap();
    dict.finish().unwrap();
    assert_eq!(
        read(&dict.path.join("manifest.json")).unwrap()["speech_timing"],
        "estimated"
    );
    assert!(paths::string(&dict.path.join("transcript.txt"))
        .unwrap()
        .contains("here"));
    let mut failed = Session::new(None).unwrap();
    failed.push(mark("box", 50)).unwrap();
    let recovery = failed
        .path
        .with_file_name(format!("recovery-{}", failed.name));
    drop(failed);
    assert!(recovery.join("timeline.jsonl").is_file());
    assert!(paths::live(true).is_none());
    drop(lock)
}
