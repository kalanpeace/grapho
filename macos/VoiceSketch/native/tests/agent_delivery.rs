//! Real watcher and board in a private home. The only executable on PATH is
//! our stream-JSON fixture. No credentials, external model or window needed.
#![cfg(target_os = "macos")]

use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use std::{
    fs,
    io::{self, BufRead, BufReader, Write},
    os::unix::{fs::PermissionsExt, net::UnixListener},
    path::Path,
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver, RecvTimeoutError, Sender},
    thread,
    time::{Duration, Instant},
};

#[path = "../../../../linux/sketch-core/src/evidence/typed_model.rs"]
mod typed_model;

const WAIT: Duration = Duration::from_secs(8);
const TOKEN: &str = "local-canvas-token";
const PRIVATE: &str = "UNSHARED-CAPTION-CANARY";
const POINT: &str = "Point to my latest circle in blue.";
const AREA: [i32; 4] = [30, 310, 820, 100];
const LABELS: [[&str; 3]; 2] = [
    ["Intake", "Review", "Publish"],
    ["Cart", "Payment", "Receipt"],
];

struct Pipe {
    child: Child,
    lines: Receiver<io::Result<String>>,
}

impl Pipe {
    fn start(root: &Path, bin: &str, args: &[&str]) -> Result<Self> {
        let mut child = Command::new(bin)
            .args(args)
            .env_clear()
            .env("HOME", root)
            .env("PATH", root)
            .env("TMPDIR", root)
            .env("XDG_RUNTIME_DIR", root)
            .env("LOCAL_VOICE_DATA_DIR", root.join("data"))
            .env("LOCAL_VOICE_CONFIG_DIR", root.join("config"))
            .current_dir(root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let output = child.stdout.take().unwrap();
        let (tx, lines) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(output).lines() {
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        Ok(Self { child, lines })
    }

    fn read(&self) -> Result<Value> {
        let line = self
            .lines
            .recv_timeout(WAIT)
            .context("Missing CLI or worker reply")??;
        Ok(serde_json::from_str(&line)?)
    }

    fn send(&mut self, row: Value) -> Result<Value> {
        writeln!(self.child.stdin.as_mut().unwrap(), "{row}")?;
        self.read()
    }

    fn caption(&mut self, text: &str, share: bool) -> Result<()> {
        assert_eq!(
            self.send(json!({"action":"caption","share":share,
            "cue":{"timing":"source","from_ms":30,"to_ms":60,"text":text}}))?,
            json!({})
        );
        Ok(())
    }

    fn proposal(&self, route: &str, streamed: bool) -> Result<()> {
        let reply = self.read()?;
        assert_eq!(reply["status"], "pending_review");
        assert_eq!(reply["route"], route);
        assert_eq!(reply["streamed"], streamed);
        let first_ink = reply["first_ink_ms"]
            .as_u64()
            .context("Missing first ink time")?;
        assert!(first_ink <= reply["elapsed_ms"].as_u64().unwrap());
        Ok(())
    }

    fn finish_board(&mut self) -> Result<()> {
        assert!(self
            .send(json!({"action":"finish"}))?
            .get("error")
            .is_none());
        self.expect_exit()
    }

    fn expect_exit(&mut self) -> Result<()> {
        let start = Instant::now();
        while self.child.try_wait()?.is_none() {
            ensure!(
                start.elapsed() < WAIT,
                "Child remained alive after board shutdown"
            );
            thread::sleep(Duration::from_millis(5));
        }
        assert!(self.child.wait()?.success());
        assert!(matches!(
            self.lines.recv_timeout(WAIT),
            Err(RecvTimeoutError::Disconnected)
        ));
        Ok(())
    }
}

impl Drop for Pipe {
    fn drop(&mut self) {
        if matches!(self.child.try_wait(), Ok(None)) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

// Hold the final model result until the test sees an actual partial canvas
// write. The handshake makes the ordering independent of scheduler timing.
fn mock_claude(root: &Path) -> Result<()> {
    for (i, labels) in LABELS.iter().enumerate() {
        let n = i + 1;
        let flow = json!({"flow":{"area":AREA,"count":3,"steps":labels}}).to_string();
        let cut = flow.find(&format!("\"{}\"", labels[2])).unwrap();
        let delta = json!({"type":"stream_event","event":{"type":"content_block_delta",
            "delta":{"type":"text_delta","text":&flow[..cut]}}});
        let result = json!({"type":"result","subtype":"success","is_error":false,"result":flow});
        fs::write(root.join(format!("delta-{n}")), format!("{delta}\n"))?;
        fs::write(root.join(format!("result-{n}")), format!("{result}\n"))?;
    }
    let path = root.join("claude");
    fs::write(
        &path,
        r#"#!/bin/sh
set -eu
printf '%s\n' "$$" >> "$HOME/launches"
printf '%s\n' "$@" > "$HOME/arguments"
n=0
while IFS= read -r message; do
    n=$((n+1))
    printf '%s\n' "$message" >> "$HOME/requests"
    /bin/cat "$HOME/delta-$n"
    polls=0
    while [ ! -f "$HOME/allow-$n" ]; do
        polls=$((polls+1))
        [ "$polls" -le 400 ] || exit 1
        /bin/sleep 0.01
    done
    /bin/cat "$HOME/result-$n"
done
"#,
    )?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    Ok(())
}

fn serve(listener: UnixListener, draft: &str, tx: &Sender<Result<Value>>) -> Result<()> {
    let start = Instant::now();
    let mut missed_loop = false;
    let (peer, _) = loop {
        match listener.accept() {
            Ok(peer) => break peer,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock && start.elapsed() < WAIT => {
                thread::sleep(Duration::from_millis(1))
            }
            Err(e) => return Err(e.into()),
        }
    };
    peer.set_nonblocking(false)?;
    peer.set_read_timeout(Some(WAIT))?;
    peer.set_write_timeout(Some(WAIT))?;
    let mut socket = BufReader::new(peer);
    let mut revision = 10;
    let mut snapshots = 0;
    loop {
        let mut line = String::new();
        if socket.read_line(&mut line)? == 0 {
            return Ok(());
        }
        let body: Value = serde_json::from_str(&line)?;
        let reply = if body["for_draft"].is_string() {
            ensure!(body["for_draft"] == draft, "Wrong draft");
            // Let the watcher see the initial speech and an ink-only update
            // separately before publishing the next shared caption.
            if snapshots < 2 {
                snapshots += 1;
                tx.send(Ok(json!({"snapshot":snapshots})))?;
            }
            json!({"board":TOKEN,"surface":"sketch","revision":revision,"pending":false,
                "viewport":[0,0,1200,800],"font_px":18,
                "last_user_mark":{"kind":"pen","loop":true,"center":[80,80]}})
        } else {
            ensure!(
                body["board"] == TOKEN && body["revision"] == revision,
                "Stale proposal"
            );
            let reply = if body.get("point_loop").is_some() && !missed_loop {
                missed_loop = true;
                json!({"error":"No clear loop in the latest ink."})
            } else if let Some(steps) = body["draft_flow"]["steps"].as_array() {
                ensure!(!steps.is_empty(), "Draft with no completed labels");
                json!({"status":"streaming","suggested":2*steps.len()-1})
            } else if body["cancel_draft"] == true {
                json!({"status":"cancelled"})
            } else {
                // Simulate a user dismissing the pending suggestion before the
                // next turn. Only final proposals change the mock revision.
                revision += 1;
                json!({"status":"pending_review","suggested":if body.get("flow").is_some(){5}else{1}})
            };
            tx.send(Ok(body))?;
            reply
        };
        writeln!(socket.get_mut(), "{reply}")?;
    }
}

fn canvas(root: &Path, draft: String) -> Result<Receiver<Result<Value>>> {
    let path = root.join("local-voice/canvas.sock");
    let listener = UnixListener::bind(&path).context("Binding fixture canvas socket")?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    listener.set_nonblocking(true)?;
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        if let Err(error) = serve(listener, &draft, &tx) {
            let _ = tx.send(Err(error));
        }
    });
    Ok(rx)
}

#[derive(PartialEq)]
enum Scenario {
    LocalThenTwoFlows,
    ExplicitPolicy,
    CloseDuringDraft,
}

fn watch(scenario: Scenario) -> Result<()> {
    let home = tempfile::tempdir_in("/private/tmp")?;
    let root = home.path();
    mock_claude(root)?;
    let mut worker = Pipe::start(
        root,
        env!("CARGO_BIN_EXE_voice-sketch-worker"),
        &["--native"],
    )?;
    let opened = worker.read()?;
    assert_eq!(
        opened["runtime"],
        root.join("local-voice").to_str().unwrap()
    );
    let folder = Path::new(opened["folder"].as_str().unwrap());
    assert_eq!(folder.parent(), Some(root.join("data/sketches").as_path()));
    let draft = folder
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .strip_prefix(".draft-")
        .unwrap();
    let writes = canvas(root, draft.to_owned())?;
    worker.caption("Existing shared speech.", true)?;
    let policy = (scenario == Scenario::ExplicitPolicy)
        .then_some("Only propose an editorial flow, even for a pointer request.");
    let mut args = vec!["pair", "claude", "--watch"];
    args.extend(policy);
    let mut watcher = Pipe::start(root, env!("CARGO_BIN_EXE_voice-sketch-mac"), &args)?;
    let next = || writes.recv_timeout(WAIT).context("Missing canvas write")?;
    assert_eq!(next()?["snapshot"], 1);
    worker.caption(PRIVATE, false)?;
    assert_eq!(
        worker.send(json!({"action":"draw","tool":"pen","surface":"sketch",
        "ms":25,"color":"#20242A","width":3,"size":[1200,800],
        "points":[[120,80,1],[108,108,4],[80,120,7],[52,108,10],[40,80,13],
                  [52,52,16],[80,40,19],[108,52,22],[120,80,25]]}))?,
        json!({})
    );
    assert_eq!(next()?["snapshot"], 2);
    assert!(!root.join("requests").exists());

    let mut ids = std::collections::HashSet::new();
    let turns: &[(&str, &str)] = if scenario == Scenario::LocalThenTwoFlows {
        // A drawing error must leave the active listener and CLI usable.
        worker.caption(POINT, true)?;
        assert_eq!(next()?["point_loop"], "sketch");
        assert_eq!(
            watcher.read()?,
            json!({"status":"skipped","reason":"needs-circle"})
        );
        worker.caption(POINT, true)?;
        let point = next()?;
        assert_eq!(point["point_loop"], "sketch");
        ids.insert(point["request_id"].as_str().unwrap().to_owned());
        watcher.proposal("local", false)?;
        assert!(
            !root.join("requests").exists(),
            "A local pointer reached the provider"
        );
        &[
            ("c5", "Sketch our editorial process."),
            ("c6", "Show our checkout process."),
        ]
    } else if scenario == Scenario::ExplicitPolicy {
        &[("c3", POINT)]
    } else {
        &[("c3", "Sketch our editorial process.")]
    };
    for (i, &(trigger, text)) in turns.iter().enumerate() {
        worker.caption(text, true)?;
        let draft = next()?;
        let id = draft["request_id"].as_str().context("Missing draft ID")?;
        assert!(!id.is_empty() && ids.insert(id.to_owned()));
        assert_eq!(
            draft["draft_flow"],
            json!({"area":AREA,"count":3,"steps":&LABELS[i][..2]})
        );
        assert!(draft.get("flow").is_none());
        if scenario == Scenario::CloseDuringDraft {
            // The mock cannot send the result until the test allows it.
            // Closing now must cancel that exact preview and stop waiting.
            worker.finish_board()?;
            let cancel = next()?;
            assert_eq!(
                cancel,
                json!({"board":TOKEN,"revision":draft["revision"],
                "request_id":id,"cancel_draft":true})
            );
            break;
        }
        fs::write(root.join(format!("allow-{}", i + 1)), [])?;
        let proposal = next()?;
        assert_eq!(proposal["request_id"], id);
        assert_eq!(proposal["revision"], draft["revision"]);
        assert_eq!(proposal["flow"], json!({"area":AREA,"steps":LABELS[i]}));
        assert!(proposal.get("draft_flow").is_none());
        watcher.proposal("claude", true)?;

        let requests = fs::read_to_string(root.join("requests"))?;
        assert_eq!(requests.lines().count(), i + 1);
        for excluded in [PRIVATE, TOKEN, ".draft-", root.to_str().unwrap()] {
            assert!(!requests.contains(excluded));
        }
        let envelope: Value = serde_json::from_str(requests.lines().last().unwrap())?;
        assert_eq!(envelope["type"], "user");
        assert_eq!(envelope["message"]["role"], "user");
        let prompt: Value = serde_json::from_str(envelope["message"]["content"].as_str().unwrap())?;
        if let Some(instruction) = policy {
            assert_eq!(prompt["request"], instruction);
        }
        let board = &prompt["board"];
        assert_eq!(board["trigger"], trigger);
        assert!(board.get("revision").is_none() && board.get("board").is_none());
        let timeline = board["timeline"].as_array().unwrap();
        assert!(timeline.iter().all(|x| x["id"] != "c2"));
        assert!(timeline
            .iter()
            .any(|x| x["id"] == trigger && x["say"] == text));
        assert!(timeline.iter().any(|x| x["ink"] == "circle"));
    }

    // Close from outside the watcher with its stdin still open.
    if scenario != Scenario::CloseDuringDraft {
        worker.finish_board()?;
    }
    watcher.expect_exit()?;
    assert!(
        matches!(
            writes.recv_timeout(WAIT),
            Err(RecvTimeoutError::Disconnected)
        ),
        "Extra canvas write after the final proposal"
    );
    assert_eq!(
        fs::read_to_string(root.join("launches"))?.lines().count(),
        1
    );
    assert_eq!(
        fs::read_to_string(root.join("requests"))?.lines().count(),
        turns.len()
    );
    let args = fs::read_to_string(root.join("arguments"))?;
    assert!(!args.contains(PRIVATE) && !args.contains(TOKEN));
    assert!(args.contains("--input-format\nstream-json\n"));
    assert!(args.contains("--output-format\nstream-json\n"));
    assert!(args.contains("--include-partial-messages\n"));
    assert!(args.contains("--system-prompt\n"));
    Ok(())
}

#[test]
fn a_local_pointer_and_two_streamed_turns_share_one_watcher() -> Result<()> {
    watch(Scenario::LocalThenTwoFlows)
}

#[test]
fn explicit_watch_policy_routes_even_a_pointer_through_the_agent() -> Result<()> {
    watch(Scenario::ExplicitPolicy)
}

#[test]
fn closing_during_generation_cancels_the_unfinished_draft() -> Result<()> {
    watch(Scenario::CloseDuringDraft)
}

/// A name can still be on its way when an agent reads. Its next read may say
/// "unchanged" with no canvas, so this reply has to wait for the name.
#[test]
fn an_agent_read_waits_for_a_circled_name() -> Result<()> {
    let home = tempfile::tempdir_in("/private/tmp")?;
    let root = home.path();
    let mut worker = Pipe::start(
        root,
        env!("CARGO_BIN_EXE_voice-sketch-worker"),
        &["--native"],
    )?;
    let opened = worker.read()?;
    ensure!(opened["folder"].is_string(), "Board did not open");
    worker.send(json!({"action":"draw","tool":"box","surface":"screen",
        "ms":25,"color":"#20242A","width":3,"size":[1200,800],
        "points":[[40,40,1],[120,120,25]]}))?;
    let path = root.join("local-voice/canvas.sock");
    let listener = UnixListener::bind(&path)?;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
    // Each client starts while the name is being looked up. It is ready on
    // the third request.
    thread::spawn(move || {
        for peer in listener.incoming().flatten() {
            let mut socket = BufReader::new(peer);
            let mut line = String::new();
            let mut asked = 0;
            while socket.read_line(&mut line).is_ok_and(|n| n > 0) {
                asked += 1;
                let mut mark = json!({"loop":true,"center":[80,80]});
                if asked < 3 {
                    mark["identifying"] = json!(true);
                } else {
                    mark["control"] = json!({"app":"Studio","role":"button","label":"Book"});
                }
                let reply =
                    json!({"board":TOKEN,"surface":"screen","revision":4,"last_user_mark":mark});
                if writeln!(socket.get_mut(), "{reply}").is_err() {
                    break;
                }
                line.clear();
            }
        }
    });
    let cli = env!("CARGO_BIN_EXE_voice-sketch-mac");
    for (args, live) in [
        (&["sketches", "live", "--limit", "1"][..], true),
        (&["canvas"], false),
    ] {
        let reply = Pipe::start(root, cli, args)?.read()?;
        let view = if live { &reply["canvas"] } else { &reply };
        let mark = &view["last_user_mark"];
        assert_eq!(mark["control"]["label"], "Book", "{args:?}: {reply}");
        assert!(mark.get("identifying").is_none());
    }
    Ok(())
}

/// What the Mac menu starts. A pause after drawing is enough for a reply, and
/// a request spoken during a review is acknowledged, kept and then answered.
#[test]
fn follow_answers_drawing_and_keeps_a_request_made_during_a_review() -> Result<()> {
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };
    let home = tempfile::tempdir_in("/private/tmp")?;
    let root = home.path();
    let agent = root.join("claude");
    let pen = json!({"pen":[[10,30],[14,28],[19,32]]}).to_string();
    let result = json!({"type":"result","subtype":"success","is_error":false,"result":pen});
    fs::write(root.join("result"), format!("{result}\n"))?;
    fs::write(
        &agent,
        r#"#!/bin/sh
echo started >> "$HOME/launches"
while IFS= read -r message; do
    printf '%s\n' "$message" >> "$HOME/requests"
    while [ -f "$HOME/busy" ]; do /bin/sleep 0.02; done
    if [ -f "$HOME/fail" ]; then
        # The watcher ends this process as soon as it reads the failure.
        reply=$(/bin/cat "$HOME/fail")
        [ -f "$HOME/broken" ] || /bin/rm "$HOME/fail"
        printf '%s\n' "$reply"
    else
        [ ! -f "$HOME/preview" ] || /bin/cat "$HOME/preview"
        /bin/cat "$HOME/result"
    fi
done
"#,
    )?;
    fs::set_permissions(&agent, fs::Permissions::from_mode(0o700))?;
    let mut worker = Pipe::start(
        root,
        env!("CARGO_BIN_EXE_voice-sketch-worker"),
        &["--native"],
    )?;
    ensure!(worker.read()?["folder"].is_string(), "Board did not open");
    let path = root.join("local-voice/canvas.sock");
    let listener = UnixListener::bind(&path)?;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
    let reviewing = Arc::new(AtomicBool::new(false));
    let pending = reviewing.clone();
    // Refuse the next proposal with these words.
    let refusal = Arc::new(std::sync::Mutex::new(None::<&str>));
    let refuse = refusal.clone();
    let (tx, refused) = mpsc::channel();
    thread::spawn(move || {
        for peer in listener.incoming().flatten() {
            let mut socket = BufReader::new(peer);
            let mut line = String::new();
            while socket.read_line(&mut line).is_ok_and(|n| n > 0) {
                let reply = if line.contains("for_draft") {
                    json!({"board":TOKEN,"surface":"sketch","revision":4,
                        "pending":pending.load(Ordering::SeqCst),"viewport":[0,0,1200,800],
                        "last_user_mark":{"kind":"pen","loop":true,"center":[80,80]}})
                } else if let Some(words) = refuse.lock().unwrap().take() {
                    // A suggestion that arrived first is now up for review.
                    pending.store(words.starts_with("A suggestion"), Ordering::SeqCst);
                    let _ = tx.send(());
                    json!({"error":words})
                } else {
                    json!({"status":"pending_review","suggested":1})
                };
                if writeln!(socket.get_mut(), "{reply}").is_err() {
                    break;
                }
                line.clear();
            }
        }
    });
    worker.caption("Earlier shared words.", true)?;
    let mut watcher = Pipe::start(
        root,
        env!("CARGO_BIN_EXE_voice-sketch-mac"),
        &["pair", "claude", "--follow"],
    )?;
    let start = Instant::now();
    while !root.join("launches").exists() {
        ensure!(start.elapsed() < WAIT, "The agent did not start");
        thread::sleep(Duration::from_millis(5));
    }
    let requests = || -> Result<Vec<Value>> {
        // The scripted agent may still be writing its last line.
        fs::read_to_string(root.join("requests"))?
            .split_inclusive('\n')
            .filter(|line| line.ends_with('\n'))
            .map(|line| {
                let row: Value = serde_json::from_str(line)?;
                let prompt = row["message"]["content"].as_str().context("No prompt")?;
                Ok(serde_json::from_str(prompt)?)
            })
            .collect()
    };

    let circle = |worker: &mut Pipe| -> Result<()> {
        assert_eq!(
            worker.send(json!({"action":"draw","tool":"pen","surface":"sketch",
            "ms":25,"color":"#20242A","width":3,"size":[1200,800],
            "points":[[120,80,1],[108,108,4],[80,120,7],[52,108,10],[40,80,13],
                      [52,52,16],[80,40,19],[108,52,22],[120,80,25]]}))?,
            json!({})
        );
        Ok(())
    };
    let wait_for = |count| -> Result<()> {
        let start = Instant::now();
        while requests()?.len() < count {
            ensure!(start.elapsed() < WAIT, "Missing request {count}");
            thread::sleep(Duration::from_millis(10));
        }
        Ok(())
    };
    // Two marks and a scroll with short gaps are one pause, not three.
    circle(&mut worker)?;
    thread::sleep(Duration::from_millis(500));
    circle(&mut worker)?;
    thread::sleep(Duration::from_millis(500));
    worker.send(json!({"action":"view","size":[1200,800],"view":[5,5,1]}))?;
    watcher.proposal("claude", false)?;
    let sent = requests()?;
    assert_eq!(sent.len(), 1);
    assert!(sent[0]["board"]["ink_trigger"].is_string());
    let asked = sent[0]["request"].as_str().unwrap();
    assert!(asked.starts_with("The person paused after drawing"));
    assert!(!sent[0].to_string().contains("Earlier shared words."));

    reviewing.store(true, Ordering::SeqCst);
    worker.caption("Add a review step.", true)?;
    assert_eq!(
        watcher.read()?,
        json!({"status":"skipped","reason":"after-review"})
    );
    // Longer than a poll. It says so once and sends nothing yet.
    assert!(matches!(
        watcher.lines.recv_timeout(Duration::from_millis(1300)),
        Err(RecvTimeoutError::Timeout)
    ));
    assert_eq!(requests()?.len(), 1);
    worker.caption("Okay, keep that one.", true)?;
    assert_eq!(
        watcher.read()?,
        json!({"status":"skipped","reason":"after-review"})
    );

    // Enough marks to push both phrases out of the live timeline.
    let marks: Vec<_> = (0..30)
        .map(|i| {
            json!({"action":"draw","tool":"box","surface":"sketch","ms":30,
            "color":"#20242A","width":3,"size":[1200,800],
            "points":[[300+20*i,300,1],[310+20*i,310,5]]})
        })
        .collect();
    assert_eq!(
        worker.send(json!({"action":"batch","marks":marks}))?,
        json!({})
    );
    // They choose, and keep talking while the agent works on the request.
    fs::write(root.join("busy"), [])?;
    reviewing.store(false, Ordering::SeqCst);
    wait_for(2)?;
    // Several marks, not just the one that a plain watch would allow.
    for _ in 0..3 {
        circle(&mut worker)?;
        thread::sleep(Duration::from_millis(400));
    }
    wait_for(3)?;
    worker.caption("That looks better.", true)?;
    wait_for(4)?;
    fs::remove_file(root.join("busy"))?;
    watcher.proposal("claude", false)?;
    let sent = requests()?;
    assert_eq!(sent.len(), 4);
    assert_eq!(
        sent[3]["board"]["spoken_requests"],
        json!([
            "Add a review step.",
            "Okay, keep that one.",
            "That looks better."
        ])
    );
    assert!(sent[3]["request"]
        .as_str()
        .unwrap()
        .contains("spoken_requests"));

    // Nobody asked, so a drawing that the app refuses says nothing and the
    // watcher stays. The next request still works.
    *refusal.lock().unwrap() = Some("Make the box larger so the label fits.");
    circle(&mut worker)?;
    refused.recv_timeout(WAIT)?;
    // Another suggestion gets there first. The request waits for that review.
    *refusal.lock().unwrap() = Some("A suggestion is waiting for review.");
    worker.caption("Add one more.", true)?;
    refused.recv_timeout(WAIT)?;
    assert_eq!(
        watcher.read()?,
        json!({"status":"skipped","reason":"after-review"})
    );
    reviewing.store(false, Ordering::SeqCst);
    watcher.proposal("claude", false)?;
    let sent = requests()?;
    assert_eq!(sent.len(), 7);
    assert!(sent[6].to_string().contains("Add one more."));
    assert!(!sent[5].to_string().contains("spoken_requests"));

    // A promised request always gets an answer, even if that is no drawing.
    let skip = json!({"type":"result","subtype":"success","is_error":false,
        "result":"{\"skip\":true}"});
    fs::write(root.join("fail"), format!("{skip}\n"))?;
    reviewing.store(true, Ordering::SeqCst);
    worker.caption("Thanks, that is all.", true)?;
    assert_eq!(
        watcher.read()?,
        json!({"status":"skipped","reason":"after-review"})
    );
    reviewing.store(false, Ordering::SeqCst);
    assert_eq!(
        watcher.read()?,
        json!({"status":"skipped","reason":"nothing-to-draw"})
    );

    // What rubbing out part of a mark leaves behind is not a new drawing.
    let cut = worker.send(json!({"action":"batch","marks":[
        {"action":"erase","surface":"sketch","at":0,"cut":1,"ms":40},
        {"action":"draw","piece":true,"at":0,"tool":"pen","surface":"sketch",
         "ms":40,"color":"#20242A","width":3,"size":[1200,800],
         "points":[[120,80,1],[108,108,4],[80,120,7]]}]}))?;
    assert_eq!(cut, json!({}));
    assert!(matches!(
        watcher.lines.recv_timeout(Duration::from_millis(1800)),
        Err(RecvTimeoutError::Timeout)
    ));
    assert_eq!(requests()?.len(), 8);

    // A request typed on the board is a request, not just another label.
    // Rows sort by time, so these share the time of the marks around them.
    let write = |worker: &mut Pipe, text: &str| -> Result<()> {
        assert_eq!(
            worker.send(json!({"action":"draw","tool":"text","surface":"sketch",
            "ms":1,"color":"#20242A","width":3,"size":[1200,800],"font_px":18,
            "points":[[600,500,1]],"extent":[600,500,300,24],"text":text,"typed":true}))?,
            json!({})
        );
        Ok(())
    };
    write(&mut worker, "Draw an arrow from Cart to Pay")?;
    watcher.proposal("claude", false)?;
    let sent = requests()?;
    assert_eq!(sent.len(), 9);
    assert_eq!(
        sent[8]["board"]["typed_text"],
        json!(["Draw an arrow from Cart to Pay"])
    );
    assert!(sent[8]["request"]
        .as_str()
        .unwrap()
        .starts_with("The person paused after typing"));
    // Typed during a review, it waits. An answered one isn't sent again.
    reviewing.store(true, Ordering::SeqCst);
    write(&mut worker, "Add a refund step")?;
    assert!(matches!(
        watcher.lines.recv_timeout(Duration::from_millis(2500)),
        Err(RecvTimeoutError::Timeout)
    ));
    assert_eq!(requests()?.len(), 9);
    reviewing.store(false, Ordering::SeqCst);
    watcher.proposal("claude", false)?;
    assert_eq!(
        requests()?[9]["board"]["typed_text"],
        json!(["Add a refund step"])
    );
    // New wording in the same label asks again.
    assert_eq!(
        worker.send(json!({"action":"edit","surface":"sketch","at":37,"ms":1,
            "text":"Add a refund step after Pay","typed":true,"extent":[600,500,400,24]}))?,
        json!({})
    );
    watcher.proposal("claude", false)?;
    assert_eq!(
        requests()?[10]["board"]["typed_text"],
        json!(["Add a refund step after Pay"])
    );
    // Undoing that edit writes the old words back. Nobody asked for them again.
    worker.send(json!({"action":"edit","surface":"sketch","at":37,"ms":1,
        "text":"Add a refund step","typed":true,"extent":[600,500,300,24]}))?;
    assert!(matches!(
        watcher.lines.recv_timeout(Duration::from_millis(1800)),
        Err(RecvTimeoutError::Timeout)
    ));
    assert_eq!(requests()?.len(), 11);
    // One failed reply is tried again without another mark.
    let failure = json!({"type":"result","subtype":"error","is_error":true}).to_string() + "\n";
    fs::write(root.join("fail"), &failure)?;
    // Nudged into place at once, so both steps can arrive in one read.
    let label = json!({"action":"draw","tool":"text","surface":"sketch","ms":1,
        "color":"#20242A","width":3,"size":[1200,800],"font_px":18,"points":[[600,500,1]],
        "extent":[600,500,300,24],"text":"Circle the total","typed":true});
    let nudge = json!({"action":"move","surface":"sketch","at":38,"ms":1,"by":[8,0]});
    assert_eq!(
        worker.send(json!({"action":"batch","marks":[label, nudge]}))?,
        json!({})
    );
    watcher.proposal("claude", false)?;
    let sent = requests()?;
    assert_eq!(sent.len(), 13);
    assert_eq!(sent[12]["board"]["typed_text"], json!(["Circle the total"]));
    // Nudging it again after the answer isn't a new request.
    worker.send(json!({"action":"move","surface":"sketch","at":38,"ms":1,"by":[8,0]}))?;
    assert!(matches!(
        watcher.lines.recv_timeout(Duration::from_millis(1800)),
        Err(RecvTimeoutError::Timeout)
    ));
    assert_eq!(requests()?.len(), 13);
    // Speech is answered first, then the words typed just before it.
    write(&mut worker, "Underline Pay")?;
    worker.caption("Add a title.", true)?;
    watcher.proposal("claude", false)?;
    watcher.proposal("claude", false)?;
    let sent = requests()?;
    assert_eq!(sent.len(), 15);
    assert!(sent[13].to_string().contains("Add a title."));
    assert_eq!(sent[14]["board"]["typed_text"], json!(["Underline Pay"]));
    // Without the app's word that it was typed, a label is only board data.
    // This is what a paste, a copy, or an undone or agent label looks like.
    worker.send(
        json!({"action":"draw","tool":"text","surface":"sketch","ms":1,"color":"#20242A",
        "width":3,"size":[1200,800],"font_px":18,"points":[[600,500,1]],
        "extent":[600,500,300,24],"text":"Pasted words"}),
    )?;
    watcher.proposal("claude", false)?;
    let sent = requests()?;
    assert_eq!(sent.len(), 16);
    assert!(sent[15]["board"].get("typed_text").is_none());
    assert!(sent[15]["request"]
        .as_str()
        .unwrap()
        .contains("has not asked"));
    // Words that were undone before the pause are never sent as a request.
    write(&mut worker, "Never mind")?;
    worker.send(json!({"action":"undo","surface":"sketch","ms":1}))?;
    assert!(matches!(
        watcher.lines.recv_timeout(Duration::from_millis(1800)),
        Err(RecvTimeoutError::Timeout)
    ));
    assert_eq!(requests()?.len(), 16);
    // An undone edit that is nudged at once isn't a new request either.
    write(&mut worker, "Add a legend")?;
    watcher.proposal("claude", false)?;
    let mut change = |mut row: Value| -> Result<()> {
        row["surface"] = json!("sketch");
        row["at"] = json!(41);
        row["ms"] = json!(1);
        assert_eq!(worker.send(row)?, json!({}));
        Ok(())
    };
    let extent = [600, 500, 300, 24];
    change(json!({"action":"edit","text":"Add a legend here","typed":true,"extent":extent}))?;
    change(json!({"action":"edit","text":"Add a legend","typed":true,"extent":extent}))?;
    change(json!({"action":"move","by":[8,0]}))?;
    assert!(matches!(
        watcher.lines.recv_timeout(Duration::from_millis(1800)),
        Err(RecvTimeoutError::Timeout)
    ));
    assert_eq!(requests()?.len(), 17);
    // Requests typed during a review stay, however much is drawn after them.
    // Undoing another mark doesn't take them back.
    reviewing.store(true, Ordering::SeqCst);
    write(&mut worker, "Add a footer")?;
    for i in 0..25 {
        worker.send(json!({"action":"view","size":[1200,800],"view":[i,i,1]}))?;
    }
    circle(&mut worker)?;
    worker.send(json!({"action":"undo","surface":"sketch","ms":1}))?;
    write(&mut worker, "Add a title")?;
    thread::sleep(Duration::from_millis(1800));
    reviewing.store(false, Ordering::SeqCst);
    watcher.proposal("claude", false)?;
    assert_eq!(
        requests()?[17]["board"]["typed_text"],
        json!(["Add a footer", "Add a title"])
    );
    // A canvas that stays busy gets three tries, then the person is told.
    let turn_away = || *refusal.lock().unwrap() = Some("Canvas busy. Try again.");
    turn_away();
    write(&mut worker, "Add a border")?;
    for _ in 0..2 {
        refused.recv_timeout(WAIT)?;
        turn_away();
    }
    refused.recv_timeout(WAIT)?;
    assert_eq!(
        watcher.read()?,
        json!({"status":"skipped","reason":"type-again"})
    );
    // The same words in a new label ask again, with tries of their own. This
    // time another agent's preview was in the way.
    *refusal.lock().unwrap() = Some("A different drawing is in progress.");
    write(&mut worker, "Add a border")?;
    refused.recv_timeout(WAIT)?;
    watcher.proposal("claude", false)?;
    let sent = requests()?;
    assert_eq!(sent.len(), 23);
    assert_eq!(sent[20]["board"]["typed_text"], json!(["Add a border"]));
    assert_eq!(sent[22]["board"]["typed_text"], json!(["Add a border"]));
    // The canvas can also turn away the preview, before the agent is done.
    // Giving up then is final too. Nothing more goes to the agent.
    let part = r#"{"flow":{"area":[100,100,600,100],"count":3,"steps":["One","#;
    let delta = json!({"type":"stream_event","event":{"type":"content_block_delta",
        "delta":{"type":"text_delta","text":part}}});
    fs::write(root.join("preview"), format!("{delta}\n"))?;
    turn_away();
    write(&mut worker, "Add a frame")?;
    for _ in 0..2 {
        refused.recv_timeout(WAIT)?;
        turn_away();
    }
    refused.recv_timeout(WAIT)?;
    assert_eq!(
        watcher.read()?,
        json!({"status":"skipped","reason":"type-again"})
    );
    assert!(matches!(
        watcher.lines.recv_timeout(Duration::from_millis(1800)),
        Err(RecvTimeoutError::Timeout)
    ));
    assert_eq!(requests()?.len(), 26);
    fs::remove_file(root.join("preview"))?;

    // One failed reply to a pause stays quiet and the next one works.
    fs::write(root.join("fail"), &failure)?;
    circle(&mut worker)?;
    wait_for(27)?;
    assert!(requests()?[26]["board"].get("typed_text").is_none());
    thread::sleep(Duration::from_millis(300));
    circle(&mut worker)?;
    watcher.proposal("claude", false)?;
    // Two in a row end the watch, so the app can say so.
    fs::write(root.join("broken"), [])?;
    fs::write(root.join("fail"), &failure)?;
    circle(&mut worker)?;
    wait_for(29)?;
    thread::sleep(Duration::from_millis(300));
    ensure!(watcher.child.try_wait()?.is_none(), "Stopped too early");
    circle(&mut worker)?;
    let start = Instant::now();
    let status = loop {
        if let Some(status) = watcher.child.try_wait()? {
            break status;
        }
        ensure!(start.elapsed() < WAIT, "Kept going after two failures");
        thread::sleep(Duration::from_millis(10));
    };
    assert!(!status.success());
    worker.finish_board()
}

/// Follow reads only the newest steps. A box from long ago must still reach the
/// agent, and a typed request that gets no drawing must not end in silence.
#[test]
fn follow_sends_old_boxes_and_says_when_a_typed_request_is_skipped() -> Result<()> {
    let home = tempfile::tempdir_in("/private/tmp")?;
    let root = home.path();
    let agent = root.join("claude");
    let skip = json!({"type":"result","subtype":"success","is_error":false,
        "result":"{\"skip\":true}"});
    fs::write(root.join("result"), format!("{skip}\n"))?;
    fs::write(
        &agent,
        r#"#!/bin/sh
echo started >> "$HOME/launches"
while IFS= read -r message; do
    printf '%s\n' "$message" >> "$HOME/requests"
    /bin/cat "$HOME/result"
done
"#,
    )?;
    fs::set_permissions(&agent, fs::Permissions::from_mode(0o700))?;
    let mut worker = Pipe::start(
        root,
        env!("CARGO_BIN_EXE_voice-sketch-worker"),
        &["--native"],
    )?;
    ensure!(worker.read()?["folder"].is_string(), "Board did not open");
    let path = root.join("local-voice/canvas.sock");
    let listener = UnixListener::bind(&path)?;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
    thread::spawn(move || {
        for peer in listener.incoming().flatten() {
            let mut socket = BufReader::new(peer);
            let mut line = String::new();
            while socket.read_line(&mut line).is_ok_and(|n| n > 0) {
                let reply = json!({"board":TOKEN,"surface":"sketch","revision":4,
                    "pending":false,"viewport":[0,0,1200,800],"font_px":22,
                    "last_user_mark":{"kind":"text","loop":false,"center":[80,80]}});
                if writeln!(socket.get_mut(), "{reply}").is_err() {
                    break;
                }
                line.clear();
            }
        }
    });
    let draw = |tool: &str, points: Value| {
        json!({"action":"draw","tool":tool,"surface":"sketch","ms":1,"color":"#20242A",
            "width":3,"size":[1200,800],"points":points})
    };
    let label = |x: i32, y: i32, words: &str| {
        let mut row = draw("text", json!([[x, y, 1]]));
        row["font_px"] = json!(22);
        row["extent"] = json!([x, y, x + 11 * words.len() as i32, y + 26]);
        row["text"] = json!(words);
        row["typed"] = json!(true);
        row
    };
    let mut old = vec![
        draw("box", json!([[600, 100, 1], [760, 180, 1]])),
        label(630, 127, "Payments"),
        draw("box", json!([[900, 100, 1], [1060, 180, 1]])),
        label(930, 127, "Secret plan"),
        json!({"action":"undo","surface":"sketch","ms":1}),
        json!({"action":"undo","surface":"sketch","ms":1}),
    ];
    // More steps than Follow reads at once, all of them about something else.
    old.extend((0..30).map(|i| draw("box", json!([[20 + 30 * i, 600, 1], [40 + 30 * i, 620, 1]]))));
    for row in old {
        ensure!(worker.send(row)? == json!({}));
    }
    let mut watcher = Pipe::start(
        root,
        env!("CARGO_BIN_EXE_voice-sketch-mac"),
        &["pair", "claude", "--follow"],
    )?;
    let start = Instant::now();
    while !root.join("launches").exists() {
        ensure!(start.elapsed() < WAIT, "The agent did not start");
        thread::sleep(Duration::from_millis(5));
    }
    thread::sleep(Duration::from_millis(300));
    let request = "add a Receipts box after Payments";
    ensure!(worker.send(label(100, 400, request))? == json!({}));
    let reply = watcher.read()?;
    let sent = fs::read_to_string(root.join("requests"))?;
    let sent: Value = serde_json::from_str(sent.lines().next().context("No request")?)?;
    let sent: Value = serde_json::from_str(sent["message"]["content"].as_str().unwrap())?;
    assert_eq!(sent["board"]["typed_text"], json!([request]));
    ensure!(
        sent["board"].to_string().contains("[600,100,"),
        "The box from long ago never reached the agent"
    );
    let boxes = sent["board"]["map"]["boxes"].as_array().context("No map")?;
    assert_eq!(boxes.len(), 31);
    assert_eq!(boxes[0]["label"], "Payments");
    assert_eq!(boxes[0]["rect"], json!([600, 100, 760, 180]));
    // What they took off the page stays off it.
    assert!(!sent.to_string().contains("Secret plan"));
    assert_eq!(reply, json!({"status":"skipped","reason":"nothing-drawn"}));
    // The name of a box and a one-word label are parts of the drawing. A note
    // after each of those would be noise.
    for row in [
        draw("box", json!([[300, 100, 1], [500, 180, 1]])),
        label(310, 127, "Card check"),
    ] {
        ensure!(worker.send(row)? == json!({}));
    }
    assert_eq!(watcher.read()?, json!({"status":"skipped"}));
    ensure!(worker.send(label(100, 300, "yes"))? == json!({}));
    assert_eq!(watcher.read()?, json!({"status":"skipped"}));
    // A sentence inside a box is a request all the same.
    ensure!(worker.send(label(610, 150, "add an icon here"))? == json!({}));
    assert_eq!(
        watcher.read()?,
        json!({"status":"skipped","reason":"nothing-drawn"})
    );
    drop(watcher.child.kill());
    worker.finish_board()
}

/// The app says "saving" until its last steps are on disk. Until then the board
/// on disk can still hold something that was just taken away, so nothing goes to
/// the agent. The person hears about a longer wait, and their request goes once
/// it is over. While a suggestion is open, Follow doesn't wait at all.
#[test]
fn follow_sends_nothing_until_a_removal_is_saved() -> Result<()> {
    use std::sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc,
    };
    let home = tempfile::tempdir_in("/private/tmp")?;
    let root = home.path();
    let agent = root.join("claude");
    let skip = json!({"type":"result","subtype":"success","is_error":false,
        "result":"{\"skip\":true}"});
    fs::write(root.join("result"), format!("{skip}\n"))?;
    fs::write(
        &agent,
        r#"#!/bin/sh
echo started >> "$HOME/launches"
while IFS= read -r message; do
    printf '%s\n' "$message" >> "$HOME/requests"
    /bin/cat "$HOME/result"
done
"#,
    )?;
    fs::set_permissions(&agent, fs::Permissions::from_mode(0o700))?;
    let mut worker = Pipe::start(
        root,
        env!("CARGO_BIN_EXE_voice-sketch-worker"),
        &["--native"],
    )?;
    ensure!(worker.read()?["folder"].is_string(), "Board did not open");
    let path = root.join("local-voice/canvas.sock");
    let listener = UnixListener::bind(&path)?;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
    let flag = || Arc::new(AtomicBool::new(false));
    let (saving, pending) = (flag(), flag());
    // Reads in a row, each soon after the one before. Follow reads the board
    // again and again only while it waits for unsaved changes.
    let (run, longest) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let app = (
        saving.clone(),
        pending.clone(),
        run.clone(),
        longest.clone(),
    );
    thread::spawn(move || {
        let (saving, pending, run, longest) = app;
        let mut last = Instant::now();
        for peer in listener.incoming().flatten() {
            let mut socket = BufReader::new(peer);
            let mut line = String::new();
            while socket.read_line(&mut line).is_ok_and(|n| n > 0) {
                if last.elapsed() > Duration::from_millis(200) {
                    run.store(0, Ordering::SeqCst);
                }
                last = Instant::now();
                let reads = run.fetch_add(1, Ordering::SeqCst) + 1;
                longest.fetch_max(reads, Ordering::SeqCst);
                let mut reply = json!({"board":TOKEN,"surface":"sketch","revision":4,
                    "pending":pending.load(Ordering::SeqCst),"viewport":[0,0,1200,800],
                    "font_px":22,
                    "last_user_mark":{"kind":"text","loop":false,"center":[80,80]}});
                if saving.load(Ordering::SeqCst) {
                    reply["saving"] = json!(true);
                }
                if writeln!(socket.get_mut(), "{reply}").is_err() {
                    break;
                }
                line.clear();
            }
        }
    });
    let label = |x: i32, y: i32, words: &str| {
        json!({"action":"draw","tool":"text","surface":"sketch","ms":1,"color":"#20242A",
            "width":3,"size":[1200,800],"points":[[x, y, 1]],"font_px":22,"text":words,
            "extent":[x, y, x + 11 * words.len() as i32, y + 26],"typed":true})
    };
    ensure!(worker.send(label(100, 100, "Payments"))? == json!({}));
    ensure!(worker.send(label(600, 500, "Secret plan"))? == json!({}));
    ensure!(worker.send(label(600, 560, "Private note"))? == json!({}));
    let mut watcher = Pipe::start(
        root,
        env!("CARGO_BIN_EXE_voice-sketch-mac"),
        &["pair", "claude", "--follow"],
    )?;
    let start = Instant::now();
    while !root.join("launches").exists() {
        ensure!(start.elapsed() < WAIT, "The agent did not start");
        thread::sleep(Duration::from_millis(5));
    }
    thread::sleep(Duration::from_millis(300));
    let sent = |count: usize| -> Result<Value> {
        let text = fs::read_to_string(root.join("requests"))?;
        ensure!(text.lines().count() == count, "Expected {count} requests");
        let row: Value = serde_json::from_str(text.lines().last().context("No request")?)?;
        Ok(serde_json::from_str(
            row["message"]["content"].as_str().context("No prompt")?,
        )?)
    };
    let note = json!({"status":"skipped","reason":"nothing-drawn"});

    // They take a label away, and the app hasn't saved that yet when they pause.
    saving.store(true, Ordering::SeqCst);
    ensure!(worker.send(label(100, 300, "add a Receipts box after Payments"))? == json!({}));
    let start = Instant::now();
    while run.load(Ordering::SeqCst) < 5 {
        ensure!(
            !root.join("requests").exists(),
            "Follow didn't wait for unsaved changes"
        );
        ensure!(start.elapsed() < WAIT, "Follow never read the board again");
        thread::sleep(Duration::from_millis(1));
    }
    ensure!(worker.send(json!({"action":"erase","surface":"sketch","at":1,"ms":1}))? == json!({}));
    saving.store(false, Ordering::SeqCst);
    assert_eq!(watcher.read()?, note);
    let first = sent(1)?;
    let notes = first["board"]["map"]["notes"]
        .as_array()
        .context("No map")?;
    ensure!(notes.iter().any(|n| n["text"] == "Payments"));
    ensure!(!first.to_string().contains("Secret plan"), "Sent {first}");

    // They take another label away, and this time saving is slow. The board on
    // disk still has the label, so the request waits and the person is told.
    let wait = json!({"status":"skipped","reason":"still-saving"});
    saving.store(true, Ordering::SeqCst);
    ensure!(worker.send(label(100, 400, "add a Refunds box after Payments"))? == json!({}));
    let reply = watcher.read()?;
    ensure!(
        reply == wait,
        "Expected a wait, got {reply} after sending {}",
        sent(2)?
    );
    sent(1)?;
    // Second on the page now, since the first removal.
    ensure!(worker.send(json!({"action":"erase","surface":"sketch","at":1,"ms":1}))? == json!({}));
    saving.store(false, Ordering::SeqCst);
    assert_eq!(watcher.read()?, note);
    let second = sent(2)?;
    assert_eq!(
        second["board"]["typed_text"],
        json!(["add a Refunds box after Payments"])
    );
    ensure!(second["board"]["map"].is_object(), "No map");
    ensure!(
        !second.to_string().contains("Private note"),
        "Sent {second}"
    );

    // Something they say waits in the same way, and isn't lost. If they go on
    // talking after they were told so, both go.
    saving.store(true, Ordering::SeqCst);
    worker.caption("Connect Payments to the note.", true)?;
    assert_eq!(watcher.read()?, wait);
    worker.caption("Okay, that looks good.", true)?;
    thread::sleep(Duration::from_millis(700));
    sent(2)?;
    saving.store(false, Ordering::SeqCst);
    assert_eq!(watcher.read()?["status"], "skipped");
    assert_eq!(
        sent(3)?["board"]["spoken_requests"],
        json!(["Connect Payments to the note.", "Okay, that looks good."])
    );

    // With a suggestion open there is nothing to send, so there is no wait.
    saving.store(true, Ordering::SeqCst);
    pending.store(true, Ordering::SeqCst);
    thread::sleep(Duration::from_millis(700));
    longest.store(0, Ordering::SeqCst);
    worker.caption("Now add a Delivery box.", true)?;
    assert_eq!(
        watcher.read()?,
        json!({"status":"skipped","reason":"after-review"})
    );
    let reads = longest.load(Ordering::SeqCst);
    ensure!(
        reads < 10,
        "Follow asked the app {reads} times in a row during a review"
    );
    sent(3)?;
    // Once the review ends, their words go with the board as it is then.
    ensure!(worker.send(label(600, 300, "Orders"))? == json!({}));
    thread::sleep(Duration::from_millis(300));
    sent(3)?;
    saving.store(false, Ordering::SeqCst);
    pending.store(false, Ordering::SeqCst);
    watcher.read()?;
    let last = sent(4)?;
    let notes = last["board"]["map"]["notes"].as_array().context("No map")?;
    ensure!(notes.iter().any(|n| n["text"] == "Orders"));
    ensure!(last.to_string().contains("Now add a Delivery box."));
    drop(watcher.child.kill());
    worker.finish_board()
}

/// The other ways to hand a board to an agent wait for the app to save as well.
/// Until then the board on disk still has the label they just took away. A short
/// wait is silent and loses no request. A long one is said, and still sends no
/// old label.
#[test]
fn no_agent_gets_a_board_that_is_still_being_saved() -> Result<()> {
    use std::sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc,
    };
    let home = tempfile::tempdir_in("/private/tmp")?;
    let root = home.path();
    let agent = root.join("claude");
    let skip = json!({"type":"result","subtype":"success","is_error":false,
        "result":"{\"skip\":true}"});
    fs::write(root.join("result"), format!("{skip}\n"))?;
    fs::write(
        &agent,
        r#"#!/bin/sh
echo started >> "$HOME/launches"
while IFS= read -r message; do
    printf '%s\n' "$message" >> "$HOME/requests"
    /bin/cat "$HOME/result"
done
"#,
    )?;
    fs::set_permissions(&agent, fs::Permissions::from_mode(0o700))?;
    let mut worker = Pipe::start(
        root,
        env!("CARGO_BIN_EXE_voice-sketch-worker"),
        &["--native"],
    )?;
    ensure!(worker.read()?["folder"].is_string(), "Board did not open");
    let path = root.join("local-voice/canvas.sock");
    let listener = UnixListener::bind(&path)?;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
    let flag = || Arc::new(AtomicBool::new(false));
    let (saving, busy, review, open) = (flag(), flag(), flag(), flag());
    let app = (saving.clone(), busy.clone(), review.clone(), open.clone());
    // Which question from now on finds that something was just removed and saved.
    let trap = Arc::new(AtomicUsize::new(usize::MAX));
    let (asked, questions) = mpsc::channel::<Sender<()>>();
    let (count, asked) = (trap.clone(), Arc::new(std::sync::Mutex::new(asked)));
    thread::spawn(move || {
        for peer in listener.incoming().flatten() {
            let (saving, busy, review, open) = app.clone();
            let (count, asked) = (count.clone(), asked.clone());
            thread::spawn(move || {
                let mut socket = BufReader::new(peer);
                let mut line = String::new();
                while socket.read_line(&mut line).is_ok_and(|n| n > 0) {
                    if count.load(Ordering::SeqCst) != usize::MAX
                        && count.fetch_sub(1, Ordering::SeqCst) == 0
                    {
                        count.store(usize::MAX, Ordering::SeqCst);
                        let (done, wait) = mpsc::channel();
                        asked.lock().unwrap().send(done).unwrap();
                        let _ = wait.recv_timeout(WAIT);
                    }
                    let mut reply = json!({"board":TOKEN,"surface":"sketch","revision":4,
                        "pending":review.load(Ordering::SeqCst),"viewport":[0,0,1200,800],"font_px":22,
                        "last_user_mark":{"kind":"text","loop":false,"center":[80,80]}});
                    if busy.load(Ordering::SeqCst) {
                        reply = json!({"error":
                            "Canvas busy or closed. Check the current board first."});
                    }
                    if saving.load(Ordering::SeqCst) {
                        reply["saving"] = json!(true);
                    }
                    if open.load(Ordering::SeqCst) {
                        reply = json!({"saving":true,"label":true,"error":
                            "Canvas busy or closed. Check the current board first."});
                    }
                    if writeln!(socket.get_mut(), "{reply}").is_err() {
                        break;
                    }
                    line.clear();
                }
            });
        }
    });
    let label = |x: i32, y: i32, words: &str| {
        json!({"action":"draw","tool":"text","surface":"sketch","ms":1,"color":"#20242A",
            "width":3,"size":[1200,800],"points":[[x, y, 1]],"font_px":22,"text":words,
            "extent":[x, y, x + 11 * words.len() as i32, y + 26]})
    };
    let erase = |at: usize| json!({"action":"erase","surface":"sketch","at":at,"ms":1});
    let requests = || fs::read_to_string(root.join("requests")).unwrap_or_default();
    let slow = json!({"status":"skipped","reason":"still-saving"});
    let cli = env!("CARGO_BIN_EXE_voice-sketch-mac");
    let ask = json!({"jsonrpc":"2.0","id":1,"method":"tools/call",
        "params":{"name":"check_sketch","arguments":{}}});
    let empty = Pipe::start(root, cli, &["mcp"])?.send(ask)?;
    ensure!(empty["result"]["isError"].is_null(), "New board: {empty}");
    ensure!(worker.send(label(100, 100, "Payments"))? == json!({}));

    // One request, and one read of the board from a terminal. "Secret plan" is
    // always the second mark on the page.
    for args in [
        &["pair", "claude", "Add a border."][..],
        &["pair", "claude", "--draw-ink", "Add a border."],
        &["sketches", "live"],
        &["sketches", "live", "--cursor"],
        &["feed", "--once"],
    ] {
        // While someone draws, the app still says that it has more to save.
        for (short, drawing) in [(false, false), (true, false), (false, true), (true, true)] {
            busy.store(false, Ordering::SeqCst);
            let _ = fs::remove_file(root.join("requests"));
            let mut args = args.to_vec();
            let read = Pipe::start(root, cli, &["sketches", "live"])?.read()?;
            if args.last() == Some(&"--cursor") {
                args.push(read["cursor"].as_str().context("No cursor")?);
            }
            ensure!(worker.send(label(600, 500, "Secret plan"))? == json!({}));
            saving.store(true, Ordering::SeqCst);
            busy.store(drawing, Ordering::SeqCst);
            let mut one = Pipe::start(root, cli, &args)?;
            if drawing && args[0] == "pair" {
                // A single request asks them to finish first.
                while one.child.try_wait()?.is_none() {
                    thread::sleep(Duration::from_millis(5));
                }
                ensure!(!one.child.wait()?.success() && requests().is_empty());
                saving.store(false, Ordering::SeqCst);
                ensure!(worker.send(erase(1))? == json!({}));
                continue;
            }
            thread::sleep(Duration::from_millis(400));
            ensure!(requests().is_empty(), "{args:?} didn't wait");
            ensure!(one.child.try_wait()?.is_none(), "{args:?} didn't wait");
            let seen = if short {
                ensure!(worker.send(erase(1))? == json!({}));
                saving.store(false, Ordering::SeqCst);
                busy.store(false, Ordering::SeqCst);
                let reply = one.read()?;
                one.expect_exit()?;
                format!("{reply}{}", requests())
            } else {
                let start = Instant::now();
                while one.child.try_wait()?.is_none() {
                    ensure!(start.elapsed() < WAIT, "{args:?} never gave up");
                    thread::sleep(Duration::from_millis(5));
                }
                ensure!(!one.child.wait()?.success(), "{args:?} didn't say so");
                ensure!(one.lines.recv_timeout(WAIT).is_err(), "{args:?} replied");
                ensure!(worker.send(erase(1))? == json!({}));
                saving.store(false, Ordering::SeqCst);
                requests()
            };
            if args[0] != "pair" {
                // The history names a removed mark, and says that it is hidden.
                let last = seen.matches("Secret plan").count();
                let hidden = seen
                    .matches(r#""label":"Secret plan","hidden":true"#)
                    .count();
                ensure!(
                    last == hidden && (last > 0) == (short && args[0] == "sketches"),
                    "{args:?} sent {seen}"
                );
                continue;
            }
            ensure!(!seen.contains("Secret plan"), "{args:?} sent {seen}");
            ensure!(seen.contains("Payments") == short, "{args:?} sent {seen}");
        }
    }

    busy.store(false, Ordering::SeqCst);

    // The same for the tool that agents call, also when only a picture would
    // show what was removed.
    let call = |args: &Value| {
        json!({"jsonrpc":"2.0","id":1,"method":"tools/call",
            "params":{"name":"check_sketch","arguments":args}})
    };
    let mut tool = Pipe::start(root, cli, &["mcp"])?;
    for (cursor, preview) in [(false, false), (true, false), (false, true), (true, true)] {
        for drawing in [false, true] {
            let args = json!({ "preview": preview });
            let clean = tool.send(call(&args))?["result"]["content"][1].clone();
            ensure!(worker.send(label(600, 500, "Secret plan"))? == json!({}));
            let read = tool.send(call(&args))?["result"]["content"].clone();
            ensure!(!preview || (clean["data"].is_string() && read[1] != clean));
            let mut args = args;
            if cursor {
                let text: Value = serde_json::from_str(read[0]["text"].as_str().unwrap())?;
                args["cursor"] = text["cursor"].clone();
                if !preview {
                    // Without a picture, only a change says anything about the page.
                    ensure!(worker.send(label(100, 700, "y"))? == json!({}));
                }
            }
            saving.store(true, Ordering::SeqCst);
            busy.store(drawing, Ordering::SeqCst);
            let reply = tool.send(call(&args))?["result"].clone();
            ensure!(
                reply["isError"] == true
                    && reply["content"][0]["text"] == "The board is still saving. Try again.",
                "{args} replied {reply}"
            );
            writeln!(tool.child.stdin.as_mut().unwrap(), "{}", call(&args))?;
            ensure!(
                tool.lines.recv_timeout(Duration::from_millis(400)).is_err(),
                "{args} didn't wait"
            );
            if cursor && !preview {
                ensure!(worker.send(erase(2))? == json!({}));
            }
            ensure!(worker.send(erase(1))? == json!({}));
            saving.store(false, Ordering::SeqCst);
            busy.store(false, Ordering::SeqCst);
            let reply = tool.read()?["result"]["content"].clone();
            ensure!(reply[0]["text"].is_string() && reply[1] == clean, "{args}");
            let text = reply[0]["text"].as_str().unwrap();
            ensure!(
                text.matches("Secret plan").count()
                    == text
                        .matches(r#""label":"Secret plan","hidden":true"#)
                        .count(),
                "{args} sent {text}"
            );
        }
    }
    // Someone is still busy when the first wait ends, and then takes a label away.
    // It is saved before the reply, or it still has to be.
    for (preview, slow) in [(false, false), (true, false), (true, true)] {
        let args = json!({ "preview": preview });
        let clean = tool.send(call(&args))?["result"]["content"][1].clone();
        ensure!(worker.send(label(600, 500, "Secret plan"))? == json!({}));
        busy.store(true, Ordering::SeqCst);
        writeln!(tool.child.stdin.as_mut().unwrap(), "{}", call(&args))?;
        thread::sleep(Duration::from_millis(2200));
        saving.store(slow, Ordering::SeqCst);
        thread::sleep(Duration::from_millis(if slow { 200 } else { 600 }));
        ensure!(worker.send(erase(1))? == json!({}));
        busy.store(false, Ordering::SeqCst);
        saving.store(false, Ordering::SeqCst);
        let reply = tool.read()?["result"]["content"].clone();
        ensure!(reply[1] == clean, "{args}");
    }
    // A label with changed words is open. Waiting is no help, so say what is.
    open.store(true, Ordering::SeqCst);
    let esc = "A label with changed words is still open. Ask the person to press Esc in Grapho, then try again.";
    let reply = tool.send(call(&json!({})))?["result"].clone();
    ensure!(reply["isError"] == true && reply["content"][0]["text"] == esc);
    for (args, words) in [
        (&["sketches", "live"][..], esc),
        (&["map"], "press Esc in Grapho"),
        (&["feed", "--once"], "You are still drawing or typing."),
    ] {
        let said = Command::new(cli)
            .args(args)
            .env_clear()
            .env("HOME", root)
            .env("XDG_RUNTIME_DIR", root)
            .env("LOCAL_VOICE_DATA_DIR", root.join("data"))
            .env("LOCAL_VOICE_CONFIG_DIR", root.join("config"))
            .output()?;
        let error = String::from_utf8_lossy(&said.stderr);
        ensure!(!said.status.success() && said.stdout.is_empty());
        ensure!(error.contains(words), "{args:?} said {error}");
    }
    open.store(false, Ordering::SeqCst);
    drop(tool.child.kill());

    // Something is removed and saved at each question before a map is printed,
    // or its removal is still being saved at the last one.
    for slow in [false, true] {
        for at in 0..3 {
            ensure!(worker.send(label(600, 500, "Secret plan"))? == json!({}));
            trap.store(at, Ordering::SeqCst);
            let mut one = Pipe::start(root, cli, &["map"])?;
            let done = questions.recv_timeout(WAIT)?;
            if slow {
                saving.store(true, Ordering::SeqCst);
                done.send(())?;
                thread::sleep(Duration::from_millis(300));
            }
            ensure!(worker.send(erase(1))? == json!({}));
            saving.store(false, Ordering::SeqCst);
            if !slow {
                done.send(())?;
            }
            let map = one.read()?.to_string();
            // Removed and saved during the last question, it can still be there.
            ensure!(
                map.contains("Payments") && (!map.contains("Secret plan") || (at == 2 && !slow)),
                "Question {at}, {slow}: {map}"
            );
            one.expect_exit()?;
        }
    }

    // The eraser comes down right before a read, and that save is slow.
    busy.store(true, Ordering::SeqCst);
    ensure!(worker.send(label(600, 500, "Secret plan"))? == json!({}));
    let mut one = Pipe::start(root, cli, &["feed", "--once"])?;
    thread::sleep(Duration::from_millis(200));
    saving.store(true, Ordering::SeqCst);
    busy.store(false, Ordering::SeqCst);
    thread::sleep(Duration::from_millis(400));
    ensure!(worker.send(erase(1))? == json!({}));
    saving.store(false, Ordering::SeqCst);
    let reply = one.read()?.to_string();
    ensure!(!reply.contains("Secret plan"), "Sent {reply}");
    one.expect_exit()?;

    // Something is removed and saved between two steps of one request, at each
    // question that the app gets.
    for at in 0.. {
        let _ = fs::remove_file(root.join("requests"));
        ensure!(worker.send(label(600, 500, "Secret plan"))? == json!({}));
        trap.store(at, Ordering::SeqCst);
        let mut one = Pipe::start(root, cli, &["pair", "claude", "Add a border."])?;
        let start = Instant::now();
        let (mut caught, mut sent) = (false, false);
        while one.child.try_wait()?.is_none() {
            ensure!(start.elapsed() < WAIT, "Never finished");
            if let Ok(done) = questions.recv_timeout(Duration::from_millis(5)) {
                caught = true;
                sent = !requests().is_empty();
                ensure!(worker.send(erase(1))? == json!({}));
                done.send(())?;
            }
        }
        ensure!(caught, "The app was asked only {at} times");
        if sent {
            // The agent had it already. There is nothing left to try.
            ensure!(at > 1, "The app was asked only {at} times before");
            break;
        }
        ensure!(!requests().contains("Secret plan"), "Sent at question {at}");
    }

    // Both watchers keep what was asked until the board is saved, whether that
    // takes a moment or long enough to say so.
    for flag in ["--watch", "--watch-ink"] {
        let _ = fs::remove_file(root.join("requests"));
        let _ = fs::remove_file(root.join("launches"));
        let mut watcher = Pipe::start(root, cli, &["pair", "claude", flag, "Tidy up."])?;
        let start = Instant::now();
        while !root.join("launches").exists() {
            ensure!(start.elapsed() < WAIT, "The agent did not start");
            thread::sleep(Duration::from_millis(5));
        }
        thread::sleep(Duration::from_millis(300));
        for (count, long) in [(1, false), (2, true)] {
            // Where the secret is among the marks on the page.
            let spot = if flag == "--watch-ink" { count } else { 1 };
            ensure!(worker.send(label(600, 500, "Secret plan"))? == json!({}));
            thread::sleep(Duration::from_millis(700));
            if flag == "--watch-ink" {
                // That label was a mark of its own, and was answered.
                watcher.read()?;
                fs::remove_file(root.join("requests"))?;
            }
            saving.store(true, Ordering::SeqCst);
            if flag == "--watch" {
                worker.caption("Connect Payments to the note.", true)?;
            } else {
                ensure!(worker.send(label(100, 300, "Orders"))? == json!({}));
            }
            if long {
                ensure!(watcher.read()? == slow, "{flag} didn't say that it waits");
            } else {
                // Past the pause after a mark, and not yet a wait worth a note.
                thread::sleep(Duration::from_millis(if flag == "--watch" {
                    100
                } else {
                    500
                }));
            }
            let sent = requests();
            let before = if flag == "--watch" { count - 1 } else { 0 };
            ensure!(sent.lines().count() == before, "{flag} didn't wait: {sent}");
            // Two removals are saved one after the other.
            ensure!(worker.send(erase(spot))? == json!({}));
            thread::sleep(Duration::from_millis(if long { 700 } else { 50 }));
            ensure!(worker.send(label(900, 700, "x"))? == json!({}));
            ensure!(worker.send(json!({"action":"undo","surface":"sketch","ms":1}))? == json!({}));
            saving.store(false, Ordering::SeqCst);
            let reply = watcher.read()?;
            // Someone who was told that their words are next always gets an answer.
            let answer = if long && flag == "--watch" {
                json!({"status":"skipped","reason":"nothing-to-draw"})
            } else {
                json!({"status":"skipped"})
            };
            ensure!(reply == answer, "{flag} lost it: {reply}");
            let sent = requests();
            ensure!(sent.lines().count() == before + 1, "{flag} sent {sent}");
            let last = sent.lines().last().context("No request")?;
            ensure!(!last.contains("Secret plan"), "{flag} sent {last}");
            ensure!(last.contains(if flag == "--watch" {
                "Connect Payments to the note."
            } else {
                "Orders"
            }));
        }
        drop(watcher.child.kill());
    }

    // A mark that waits for saving also waits for a suggestion that opens in the
    // meantime, whatever is drawn during that review.
    let _ = fs::remove_file(root.join("requests"));
    let _ = fs::remove_file(root.join("launches"));
    let mut watcher = Pipe::start(root, cli, &["pair", "claude", "--watch-ink", "Tidy up."])?;
    let start = Instant::now();
    while !root.join("launches").exists() {
        ensure!(start.elapsed() < WAIT, "The agent did not start");
        thread::sleep(Duration::from_millis(5));
    }
    thread::sleep(Duration::from_millis(300));
    saving.store(true, Ordering::SeqCst);
    ensure!(worker.send(label(100, 400, "Refunds"))? == json!({}));
    ensure!(watcher.read()? == slow, "Didn't say that it waits");
    review.store(true, Ordering::SeqCst);
    ensure!(worker.send(label(100, 600, "Returns"))? == json!({}));
    thread::sleep(Duration::from_millis(500));
    saving.store(false, Ordering::SeqCst);
    thread::sleep(Duration::from_millis(1000));
    ensure!(requests().is_empty(), "Sent during a review");
    review.store(false, Ordering::SeqCst);
    ensure!(
        watcher.read()? == json!({"status":"skipped"}),
        "Lost the mark"
    );
    ensure!(requests().lines().count() == 1 && requests().contains("Refunds"));

    // Two marks in a row, and the second one is undone during the save.
    saving.store(true, Ordering::SeqCst);
    ensure!(worker.send(label(700, 100, "Invoices"))? == json!({}));
    thread::sleep(Duration::from_millis(60));
    ensure!(worker.send(label(700, 200, "Oops"))? == json!({}));
    ensure!(watcher.read()? == slow, "Didn't say that it waits");
    ensure!(worker.send(json!({"action":"undo","surface":"sketch","ms":1}))? == json!({}));
    saving.store(false, Ordering::SeqCst);
    ensure!(
        watcher.read()? == json!({"status":"skipped"}),
        "Lost the mark"
    );
    ensure!(requests().lines().count() == 2 && !requests().contains("Oops"));
    ensure!(requests().contains("Invoices"));
    drop(watcher.child.kill());
    worker.finish_board()
}

/// An agent program can take a second to start again after a failure. The board
/// was read before that, so it is checked once more right before it is sent. The
/// same goes for the name of a circled control if they stop sharing it.
#[test]
fn a_slow_agent_restart_sends_nothing_that_was_taken_back() -> Result<()> {
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };
    let home = tempfile::tempdir_in("/private/tmp")?;
    let root = home.path();
    let agent = root.join("codex");
    // It fails on the first turn it gets. Each later start takes a second.
    fs::write(
        &agent,
        r#"#!/bin/sh
case "$*" in *app-server*) ;; *) echo '[]'; exit ;; esac
if [ -f "$HOME/failed" ]; then
    echo x >> "$HOME/restarts"
    /bin/sleep 1
fi
while IFS= read -r message; do
    case "$message" in
    *'"initialize"'*) echo '{"id":1,"result":{}}' ;;
    *'"thread/start"'*) echo '{"id":2,"result":{"thread":{"id":"t"}}}' ;;
    *'"mcpServerStatus/list"'*) echo '{"id":3,"result":{"data":[]}}' ;;
    *'"turn/start"'*)
        printf '%s\n' "$message" >> "$HOME/requests"
        if [ ! -f "$HOME/failed" ]; then echo x > "$HOME/failed"; exit; fi
        echo '{"method":"item/completed","params":{"threadId":"t","item":{"type":"agentMessage","text":"{\"skip\":true}"}}}'
        echo '{"method":"turn/completed","params":{"threadId":"t","turn":{"status":"completed"}}}'
        ;;
    esac
done
"#,
    )?;
    fs::set_permissions(&agent, fs::Permissions::from_mode(0o700))?;
    let mut worker = Pipe::start(
        root,
        env!("CARGO_BIN_EXE_voice-sketch-worker"),
        &["--native"],
    )?;
    ensure!(worker.read()?["folder"].is_string(), "Board did not open");
    let path = root.join("local-voice/canvas.sock");
    let listener = UnixListener::bind(&path)?;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
    let flag = || Arc::new(AtomicBool::new(false));
    let (saving, named) = (flag(), flag());
    let app = (saving.clone(), named.clone());
    thread::spawn(move || {
        let (saving, named) = app;
        for peer in listener.incoming().flatten() {
            let mut socket = BufReader::new(peer);
            let mut line = String::new();
            while socket.read_line(&mut line).is_ok_and(|n| n > 0) {
                let mut reply = json!({"board":TOKEN,"surface":"sketch","revision":4,
                    "pending":false,"viewport":[0,0,1200,800],"font_px":22,
                    "last_user_mark":{"kind":"text","loop":false,"center":[80,80]}});
                if named.load(Ordering::SeqCst) {
                    reply["last_user_mark"]["control"] =
                        json!({"app":"Studio","role":"button","label":"Secret button"});
                }
                if saving.load(Ordering::SeqCst) {
                    reply["saving"] = json!(true);
                }
                if writeln!(socket.get_mut(), "{reply}").is_err() {
                    break;
                }
                line.clear();
            }
        }
    });
    let label = |x: i32, y: i32, words: &str| {
        json!({"action":"draw","tool":"text","surface":"sketch","ms":1,"color":"#20242A",
            "width":3,"size":[1200,800],"points":[[x, y, 1]],"font_px":22,"text":words,
            "extent":[x, y, x + 11 * words.len() as i32, y + 26],"typed":true})
    };
    let until = |name: &str| -> Result<()> {
        let start = Instant::now();
        while !root.join(name).exists() {
            ensure!(start.elapsed() < WAIT, "No {name}");
            thread::sleep(Duration::from_millis(2));
        }
        Ok(())
    };
    ensure!(worker.send(label(100, 100, "Payments"))? == json!({}));
    ensure!(worker.send(label(600, 500, "Secret plan"))? == json!({}));
    for control in [false, true] {
        for file in ["failed", "restarts", "requests"] {
            let _ = fs::remove_file(root.join(file));
        }
        named.store(control, Ordering::SeqCst);
        let mut watcher = Pipe::start(
            root,
            env!("CARGO_BIN_EXE_voice-sketch-mac"),
            &["pair", "codex", "--follow"],
        )?;
        thread::sleep(Duration::from_millis(500));
        let ask = format!("add a Receipts box after Payments, {control}");
        ensure!(worker.send(label(100, 300, &ask))? == json!({}));
        until("failed")?;
        let first = fs::read_to_string(root.join("requests"))?;
        ensure!(first.contains(if control {
            "Secret button"
        } else {
            "Secret plan"
        }));
        until("restarts")?;
        thread::sleep(Duration::from_millis(300));
        if control {
            named.store(false, Ordering::SeqCst);
        } else {
            saving.store(true, Ordering::SeqCst);
            thread::sleep(Duration::from_millis(1500));
            let sent = fs::read_to_string(root.join("requests"))?;
            ensure!(sent == first, "Sent {sent}");
            ensure!(
                worker.send(json!({"action":"erase","surface":"sketch","at":1,"ms":1}))?
                    == json!({})
            );
            saving.store(false, Ordering::SeqCst);
        }
        let reply = loop {
            let reply = watcher.read()?;
            if reply["reason"] != "still-saving" {
                break reply;
            }
        };
        assert_eq!(reply["reason"], "nothing-drawn");
        let sent = fs::read_to_string(root.join("requests"))?;
        ensure!(sent.lines().count() == 2, "Sent {sent}");
        let last = sent.lines().last().context("No request")?;
        ensure!(
            last.contains(&ask) && !last.contains("Secret"),
            "Sent {last}"
        );
        drop(watcher.child.kill());
    }
    worker.finish_board()
}

/// People type, undo, redo, erase, recolor, move and scroll in any order while a
/// suggestion is up for review. When the review ends, every typed wording that
/// is on the board and has no answer yet is sent once, and nothing else is.
#[test]
fn follow_asks_every_unanswered_typed_label_once_after_random_edits() -> Result<()> {
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };
    // Set these to look for rarer orders than a normal run has time for.
    let number = |name: &str, usual: u64| {
        std::env::var(name)
            .ok()
            .and_then(|n| n.parse().ok())
            .unwrap_or(usual)
    };
    // Order 11 erases a request and brings it back before the review ends.
    let (seed, rounds) = (number("GRAPHO_SEED", 11), number("GRAPHO_ROUNDS", 12));
    let home = tempfile::tempdir_in("/private/tmp")?;
    let root = home.path();
    let agent = root.join("claude");
    let skip = json!({"type":"result","subtype":"success","is_error":false,
        "result":"{\"skip\":true}"});
    fs::write(root.join("result"), format!("{skip}\n"))?;
    fs::write(
        &agent,
        r#"#!/bin/sh
echo started >> "$HOME/launches"
while IFS= read -r message; do
    printf '%s\n' "$message" >> "$HOME/requests"
    /bin/cat "$HOME/result"
done
"#,
    )?;
    fs::set_permissions(&agent, fs::Permissions::from_mode(0o700))?;
    let mut worker = Pipe::start(
        root,
        env!("CARGO_BIN_EXE_voice-sketch-worker"),
        &["--native"],
    )?;
    ensure!(worker.read()?["folder"].is_string(), "Board did not open");
    let path = root.join("local-voice/canvas.sock");
    let listener = UnixListener::bind(&path)?;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
    let reviewing = Arc::new(AtomicBool::new(false));
    let pending = reviewing.clone();
    thread::spawn(move || {
        for peer in listener.incoming().flatten() {
            let mut socket = BufReader::new(peer);
            let mut line = String::new();
            while socket.read_line(&mut line).is_ok_and(|n| n > 0) {
                let reply = json!({"board":TOKEN,"surface":"sketch","revision":4,
                    "pending":pending.load(Ordering::SeqCst),"viewport":[0,0,1200,800],
                    "last_user_mark":{"kind":"pen","loop":false,"center":[80,80]}});
                if writeln!(socket.get_mut(), "{reply}").is_err() {
                    break;
                }
                line.clear();
            }
        }
    });
    let mut model = typed_model::Model::new(seed);
    // Some words are there before Follow starts. Those are never a request.
    for _ in 0..6 {
        for row in model.step() {
            ensure!(worker.send(row)? == json!({}), "Refused a step");
        }
    }
    let mut watcher = Pipe::start(
        root,
        env!("CARGO_BIN_EXE_voice-sketch-mac"),
        &["pair", "claude", "--follow"],
    )?;
    let start = Instant::now();
    while !root.join("launches").exists() {
        ensure!(start.elapsed() < WAIT, "The agent did not start");
        thread::sleep(Duration::from_millis(5));
    }
    // The board is quiet, so the watcher has read it before the first step.
    thread::sleep(Duration::from_millis(300));
    model.start();
    let asked = || -> Result<Vec<Value>> {
        let text = fs::read_to_string(root.join("requests")).unwrap_or_default();
        let mut found = vec![];
        for line in text.split_inclusive('\n').filter(|l| l.ends_with('\n')) {
            let row: Value = serde_json::from_str(line)?;
            let prompt = row["message"]["content"].as_str().context("No prompt")?;
            let prompt: Value = serde_json::from_str(prompt)?;
            if let Some(words) = prompt["board"].get("typed_text") {
                found.push(words.clone());
            }
        }
        Ok(found)
    };
    let mut expected = vec![];
    for round in 0..rounds {
        reviewing.store(true, Ordering::SeqCst);
        for _ in 0..=model.below(8) {
            for row in model.step() {
                ensure!(worker.send(row)? == json!({}), "Refused a step");
            }
            // Sometimes the watcher reads between two steps, sometimes not.
            if model.below(3) == 0 {
                thread::sleep(Duration::from_millis(60));
            }
        }
        // Half the time they pause before they finish the review.
        if model.below(2) == 0 {
            thread::sleep(Duration::from_millis(1500));
        }
        let waiting = model.waiting();
        reviewing.store(false, Ordering::SeqCst);
        if !waiting.is_empty() {
            expected.push(json!(waiting));
            let start = Instant::now();
            while asked()?.len() < expected.len() && start.elapsed() < WAIT {
                thread::sleep(Duration::from_millis(20));
            }
            model.answer();
        }
        // Long enough for a second, unwanted request to show itself.
        thread::sleep(Duration::from_millis(1700));
        ensure!(
            asked()? == expected,
            "seed {seed}, round {round}\nasked {:?}\nexpected {expected:?}\n{:#?}",
            asked()?,
            model.log
        );
    }
    ensure!(expected.len() > 2, "Seed {seed} asked for too little");
    drop(watcher.child.kill());
    worker.finish_board()
}
