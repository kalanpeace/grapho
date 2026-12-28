//! Synthetic compatibility tests for drawing/1, brief/1 and saved views.
use super::*;

fn draw(tool: &str, points: Value) -> Value {
    let t = &array(&points).last().unwrap()[2];
    json!({"action":"draw","surface":"sketch","tool":tool,"points":points,"ms":t,"size":[640,360]})
}
fn screen_box(t: i64, x: i64) -> Value {
    let mut e = draw("box", json!([[x, 60, t - 120], [x + 80, 95, t]]));
    e["surface"] = json!("screen");
    e
}
fn words(line: &str, times: &[i64]) -> Value {
    let row: Vec<_> = line
        .split_whitespace()
        .zip(times)
        .map(|(w, &t)| json!({"text":format!(" {w}"),"from_ms":t,"to_ms":t+110}))
        .collect();
    json!({"segments":[{"words":row}]})
}
fn links(p: &Value) -> Vec<&Value> {
    array(&p["events"])
        .iter()
        .flat_map(|e| array(&e["references"]))
        .collect()
}

#[test]
fn delay_does_not_retime_a_move_or_its_correction() {
    let raw = [
        screen_box(3000, 20),
        json!({"action":"clear","surface":"screen","reason":"interact","ms":3240}),
        screen_box(4260, 20),
        json!({"action":"undo","surface":"screen","ms":4750}),
        screen_box(5290, 380),
        screen_box(5870, 125),
    ];
    for offset in [-1200, -700, 0, 700, 1200] {
        let times = [2700, 2900, 4150, 4610, 4750, 4950, 5210, 5390].map(|t| t + offset);
        let p = program(
            &raw,
            &words("move this here. undo that keep this one", &times),
            "",
        );
        let refs = links(&p);
        assert_eq!(
            refs.iter().map(|r| start(r)).collect::<Vec<_>>(),
            [2900, 4150, 4750, 5210].map(|t| t + offset)
        );
        assert_eq!(
            refs.iter()
                .map(|r| id(&r["candidates"][0]))
                .collect::<Vec<_>>(),
            ["b1", "b2", "b2", "b3"],
            "offset {offset}"
        );
        assert!(refs.iter().all(|r| array(&r["candidates"]).len() <= 4));
        assert_eq!(p["visible_ids"]["screen"], json!(["b3", "b4"]));
        if offset >= 700 {
            assert!(notation(&p).contains("b2/before_undo@4750"))
        }
        let output = focus(&p, None);
        assert!(output.contains("screen viewport top-left px b3 minus b1 dx=360 dy=0"));
        assert!(references(&p).contains("4750 S undo b2"));
    }
}

#[test]
fn undo_attaches_to_the_nearby_pronoun() {
    let raw = [
        screen_box(1120, 1),
        screen_box(1720, 2),
        json!({"action":"undo","surface":"screen","ms":2050}),
        screen_box(2590, 3),
    ];
    for (noun, expected) in [("one", "b3"), ("original", "b1")] {
        let p = program(
            &raw,
            &words(
                &format!("undo that keep this {noun}"),
                &[1900, 2050, 2280, 2500, 2690],
            ),
            "",
        );
        let refs = links(&p);
        assert_eq!(
            refs[0]["candidates"][0],
            json!({"id":"b2","action":"undo","gap_ms":0})
        );
        assert_eq!(refs[1]["candidates"][0]["id"], expected);
        assert!(!array(&refs[1]["candidates"]).iter().any(|c| id(c) == "b2"));
    }
}

#[test]
fn descriptions_only_promote_unambiguous_tools() {
    let mut label = draw("text", json!([[5, 20, 370]]));
    label["ms"] = json!(550);
    label["text"] = json!("Oak");
    let raw = [label, draw("box", json!([[50, 10, 1270], [93, 38, 1490]]))];
    for (line, ids) in [
        ("this label", ["t1", "b1"]),
        ("this one", ["b1", "t1"]),
        ("this label and frame", ["b1", "t1"]),
        ("this was a label", ["b1", "t1"]),
    ] {
        let p = program(&raw, &words(line, &[1510, 1630, 1750, 1870]), "");
        let r = links(&p)[0];
        assert_eq!(
            array(&r["candidates"]).iter().map(id).collect::<Vec<_>>(),
            ids
        );
        assert_eq!(start(r), 1510);
    }
    let raw = [
        draw("pen", json!([[15, 90, 510], [38, 40, 800], [80, 90, 1040]])),
        draw("pen", json!([[15, 50, 1290], [75, 50, 1420]])),
    ];
    for (line, winner) in [("this curve", "p1"), ("this one", "p2")] {
        let p = program(&raw, &words(line, &[1380, 1510]), "");
        assert_eq!(links(&p)[0]["candidates"][0]["id"], winner);
    }
}

#[test]
fn label_drafts_and_undone_labels_are_unavailable() {
    let label = json!({"action":"draw","surface":"sketch","tool":"text","points":[[12,34,1000]],"text":"Later","ms":1950});
    let raw = [label, json!({"action":"undo","surface":"sketch","ms":2150})];
    let p = program(&raw, &words("This. This. This.", &[1250, 1990, 2300]), "");
    let refs = links(&p);
    assert_eq!(refs.len(), 1);
    assert_eq!(refs[0]["candidates"], json!([{"id":"t1","gap_ms":40}]));
    assert!(notation(&p).contains("1950 P t1 text 12,34 \"Later\" draft_unknown_from=1000 hidden"));
    assert_eq!(compact(&p["events"][1])["ms"], 1950);
    assert_eq!(raw[0]["points"][0][2], 1000);
}

#[test]
fn sparse_speech_keeps_its_targets_in_a_three_minute_brief() {
    let raw: Vec<_> = (0..180).map(|i| screen_box(1000 * i + 120, 10)).collect();
    let p = program(&raw, &words("move this here", &[90630, 90820, 91100]), "");
    let b = brief(&p, "synthetic");
    let rows = array(&b["events"]);
    assert_eq!(b["schema"], "local-voice/brief/1");
    assert_eq!(b["omitted"], 169);
    assert_eq!(rows.len(), 12);
    for name in ["b91", "b92", "s1"] {
        assert!(rows.iter().any(|e| id(e) == name))
    }
    assert_eq!(
        rows.iter().find(|e| id(e) == "s1").unwrap()["ambiguous"],
        true
    );
    assert!(!focus(&p, Some("  MOVE  this ")).contains("b1 box"));
    assert!(focus_checked(&p, Some("missing"))
        .unwrap_err()
        .contains("No matching"));
}

#[test]
fn the_brief_counts_labels_it_leaves_out_and_keeps_spoken_marks() {
    let note = |i: i64, words: &str| {
        let mut row = draw("text", json!([[10, 40 * i, 100 * i]]));
        row["text"] = json!(words);
        row
    };
    let long = "x".repeat(1500);
    let raw: Vec<_> = (0..8).map(|i| note(i, &format!("{i} {long}"))).collect();
    let b = brief(&program(&raw, &Value::Null, ""), "synthetic");
    // Whole labels, newest kept, and the rest counted.
    assert_eq!(array(&b["labels"]).len(), 5);
    assert_eq!(b["labels"][4]["text"], format!("7 {long}"));
    assert_eq!(b["omitted_labels"], 3);

    let undo = |ms| json!({"action":"undo","surface":"sketch","ms":ms});
    let raw = [
        draw("box", json!([[0, 0, 1000], [80, 80, 1200]])),
        undo(3000),
    ];
    let quiet = brief(&program(&raw, &Value::Null, ""), "synthetic");
    assert_eq!(quiet["undone"], 1);
    assert!(array(&quiet["events"]).iter().all(|e| id(e) != "b1"));
    let spoken = program(&raw, &words("move this", &[1000, 1100]), "");
    let rows = brief(&spoken, "synthetic")["events"].clone();
    let mark = array(&rows).iter().find(|e| id(e) == "b1").unwrap();
    assert_eq!(mark["undone"], true);
    assert!(mark.get("hidden").is_none());
}

#[test]
fn the_brief_never_mixes_up_marks_taken_back_and_marks_put_away() {
    let act = |action: &str, ms: i64| json!({"action":action,"surface":"screen","ms":ms});
    let back = json!({"action":"clear","surface":"screen","ms":9000,"reason":"return"});
    let speech = words("move this", &[1000, 1100]);
    let fate = |rows: &[Value], name: &str| {
        let b = brief(&program(rows, &speech, ""), "synthetic");
        let found = array(&b["events"]).iter().find(|e| id(e) == name);
        let mark = found.unwrap_or_else(|| panic!("{name} is not listed: {b}"));
        let set = |key: &&str| mark[*key] == true;
        let fields: Vec<_> = ["hidden", "undone", "replaced"]
            .into_iter()
            .filter(set)
            .collect();
        (fields.join(" "), b["undone"].clone())
    };
    let mark = || screen_box(1000, 60);
    let is = |field: &str, undone: i64| (field.to_owned(), json!(undone));
    // Undone, then the screen is put away. Taking it back is what counts.
    let undone = [mark(), act("undo", 3000), back.clone()];
    assert_eq!(fate(&undone, "b1"), is("undone", 1));
    // Undone and redone, so it's back until the screen is put away.
    let redone = [mark(), act("undo", 3000), act("redo", 4000)];
    assert_eq!(fate(&redone, "b1"), is("", 0));
    let away = [mark(), act("undo", 3000), act("redo", 4000), back.clone()];
    assert_eq!(fate(&away, "b1"), is("hidden", 0));
    // Its undo isn't in the sample when many marks follow, so the mark says so.
    let mut many = vec![mark(), act("undo", 1300)];
    many.extend((0..20).map(|i| screen_box(20_000 + 200 * i, 60)));
    many.push(back.clone());
    assert_eq!(fate(&many, "b1"), is("undone", 1));
    // Clearing or erasing by hand takes it back too.
    assert_eq!(fate(&[mark(), act("clear", 3000)], "b1"), is("undone", 1));
    let mut erase = act("erase", 3000);
    erase["at"] = json!(0);
    assert_eq!(
        fate(&[mark(), erase.clone(), back.clone()], "b1"),
        is("undone", 1)
    );
    // A new color replaces the mark. The person didn't take it back.
    erase["cut"] = json!(1);
    let mut piece = mark();
    piece["piece"] = json!(true);
    piece["at"] = json!(0);
    assert_eq!(fate(&[mark(), erase, piece], "b1"), is("replaced", 0));
}

#[test]
fn the_brief_keeps_screen_marks_that_went_away_by_themselves() {
    let mut note = draw("text", json!([[10, 40, 2000]]));
    note["text"] = json!("Make this button blue");
    note["surface"] = json!("screen");
    let back = |reason: &str| {
        let mut row = json!({"action":"clear","surface":"screen","ms":9000});
        if !reason.is_empty() {
            row["reason"] = json!(reason);
        }
        row
    };
    // Going back to Paper clears the screen. The person took nothing back.
    let raw = [screen_box(1000, 60), note.clone(), back("return")];
    let b = brief(&program(&raw, &Value::Null, ""), "synthetic");
    assert_eq!(b["undone"], 0);
    assert_eq!(array(&b["events"]).len(), 3);
    assert_eq!(b["labels"][0]["text"], "Make this button blue");
    assert_eq!(b["labels"][0]["hidden"], true);
    // Many marks are sampled the same way.
    let mut many: Vec<_> = (0..14).map(|i| screen_box(1000 + 200 * i, 60)).collect();
    many.push(back("return"));
    let b = brief(&program(&many, &Value::Null, ""), "synthetic");
    assert_eq!(b["undone"], 0);
    assert_eq!(array(&b["events"]).len(), 12);
    // Clearing it by hand does take the marks back.
    let raw = [screen_box(1000, 60), note, back("")];
    let b = brief(&program(&raw, &Value::Null, ""), "synthetic");
    assert_eq!(b["undone"], 2);
    assert!(array(&b["labels"]).is_empty());
}

#[test]
fn the_brief_leaves_out_earlier_wording_and_counts_only_whole_marks() {
    let mut note = draw("text", json!([[10, 40, 1000]]));
    note["text"] = json!("Keep");
    let edit = |words: &str, ms: i64| json!({"action":"edit","surface":"sketch","at":0,"text":words,"extent":[10,40,90,60],"ms":ms});
    let raw = [note, edit("Withdrawn", 1100), edit("Keep", 1200)];
    let b = brief(&program(&raw, &Value::Null, ""), "synthetic");
    assert!(!b.to_string().contains("Withdrawn"));
    assert_eq!(b["labels"][0]["text"], "Keep");

    // What is left of a mark stands in for it, and undoing that restores it.
    let mut piece = draw("pen", json!([[0, 0, 1000], [20, 0, 1010]]));
    piece["piece"] = json!(true);
    piece["at"] = json!(0);
    let raw = [
        draw("pen", json!([[0, 0, 1000], [20, 0, 1010], [80, 0, 1100]])),
        json!({"action":"erase","surface":"sketch","at":0,"cut":1,"ms":2000}),
        piece,
    ];
    let b = brief(&program(&raw, &Value::Null, ""), "synthetic");
    assert_eq!(b["undone"], 0);
    assert_eq!(b["visible"]["sketch"], 1);
}

#[test]
fn chronological_ties_and_caption_links_are_distinct() {
    let raw = [
        screen_box(1120, 5),
        json!({"action":"undo","surface":"screen","ms":30000}),
    ];
    let speech = json!({"segments":[{"text":"Cambiar","translation":"Change this","from_ms":1000,"to_ms":1300,"timing":"arrival"}]});
    let p = program(&raw, &speech, "");
    assert_eq!(p["events"][0]["op"], "say");
    assert!(links(&p).is_empty());
    assert!(references_checked(&p).is_err());
    assert!(focus(&p, Some("change this")).contains("30000 S undo b1"));
    let many = program(&vec![raw[0].clone(); 15], &speech, "");
    assert!(focus_checked(&many, Some("cambiar"))
        .unwrap_err()
        .contains("--at 1.0"));
}

#[test]
fn laser_follows_the_real_samples_and_keeps_redo() {
    let raw = [
        draw("box", json!([[0, 0, 100], [80, 80, 250]])),
        draw("box", json!([[200, 0, 480], [280, 80, 590]])),
        draw("pen", json!([[25, 25, 800]])),
        json!({"surface":"sketch","action":"undo","ms":900}),
        json!({"surface":"sketch","action":"point","ms":3200,"points":[[25,25,1000],[140,25,1510],[225,25,1900],[227,26,2850]]}),
        json!({"surface":"sketch","action":"redo","ms":3300}),
    ];
    let mut ink = Ink::new();
    for row in &raw {
        ink.append(row);
    }
    assert_eq!(ink.visible_counts(), json!({"sketch":3}));
    assert_eq!(ink.steps[5]["target"], "p1");
    assert!(!ink.hidden.contains("p1"));
    assert_eq!(
        compact(&ink.steps[4])["hits"],
        json!([[1000, ["b1"]], [1510, []], [1900, ["b2"]]])
    );
    let speech = words("This then that.", &[1200, 1550, 2060]);
    let p = ink.finish(&raw, &speech, "");
    assert_eq!(p, program(&raw, &speech, ""));
    let r = links(&p);
    assert_eq!(r[0]["candidates"][0]["near_boxes"], json!(["b1"]));
    assert_eq!(r[1]["candidates"][0]["point"], json!([225, 25, 1900]));
}

#[test]
fn loops_retain_historical_centers_only() {
    let mut raw: Vec<_> = [(40, 100), (100, 100), (160, 100), (180, 142)]
        .into_iter()
        .enumerate()
        .map(|(i, (x, y))| {
            draw(
                "box",
                json!([[x - 7, y - 6, i * 250], [x + 7, y + 6, i * 250 + 100]]),
            )
        })
        .collect();
    let points: Vec<_> = (0..34)
        .map(|i| {
            let t = i as f64 * std::f64::consts::PI / 16.;
            json!([
                (100. + 90. * t.cos()).round() as i64,
                (100. + 48. * t.sin()).round() as i64,
                6000 + i * 10
            ])
        })
        .collect();
    raw.push(draw("pen", Value::Array(points)));
    raw.push(json!({"surface":"sketch","action":"clear","ms":7000}));
    let p = program(&raw, &words("These", &[6020]), "");
    assert_eq!(
        links(&p)[0]["candidates"][0]["box_ids"],
        json!(["b1", "b2", "b3"])
    );
    let output = focus(&p, Some("these"));
    assert!(output.contains("around?b1,b2,b3"));
    assert!(output.contains("b3 box"));
    assert!(!output.contains("b4 box"));
    assert_eq!(p["visible_ids"]["sketch"], json!([]));
}

#[test]
fn world_view_and_redo_can_refresh_old_evidence() {
    let mark = draw("box", json!([[8, 12, 100], [70, 81, 240]]));
    let view = json!({"action":"view","surface":"sketch","ms":7000,"size":[640,480],"view":[0,0,1],"in_view":["b1"]});
    let speech = words("This", &[7210]);
    let p = program(&[mark.clone(), view], &speech, "");
    assert_eq!(
        links(&p)[0]["candidates"],
        json!([{"id":"b1","gap_ms":210,"in_view_ms":7000}])
    );
    let p = program(
        &[
            mark,
            json!({"surface":"sketch","action":"undo","ms":500}),
            json!({"surface":"sketch","action":"redo","ms":7000}),
        ],
        &speech,
        "",
    );
    assert_eq!(
        links(&p)[0]["candidates"],
        json!([{"id":"b1","gap_ms":210,"redo_ms":7000}])
    );
    assert_eq!(p["events"][0]["end_ms"], 240);
}

#[test]
fn xml_retains_raw_samples_and_notation_quotes_control_characters() {
    let mut mark = screen_box(300, 0);
    mark["raw_points"] = json!([[0, 60, 180], [9, 10, 205], [80, 95, 300]]);
    mark["assisted"] = json!(true);
    let mut label = draw("text", json!([[23, 34, 2200]]));
    label["text"] = json!("A < B & C\n日\u{202e}");
    let raw = [
        mark,
        label,
        json!({"surface":"sketch","action":"undo","ms":2300}),
    ];
    let speech = words("This", &[200]);
    let p = program(&raw, &speech, "");
    let xml = inkml_exact(
        &p,
        &raw,
        &speech,
        &json!({"id":"x","timebase":"board_open"}),
        1234,
    );
    assert!(xml.contains(r#"<timestamp xml:id="origin" time="1234" />"#));
    assert!(xml.contains(r#"<trace xml:id="b1">0 60 180, 9 10 205, 80 95 300</trace>"#));
    assert!(xml.contains(r"A &lt; B &amp; C\n\u65e5\u202e"));
    assert!(xml.contains(r#""target":"t1""#));
    assert_eq!(xml.matches("<trace xml:id=").count(), 2);
    assert!(!inkml(&p).contains("<trace xml:id="));
    assert!(notation(&p).contains(r"A < B & C\n日\u202e"));
}

#[test]
fn phrase_search_folds_case_and_reports_duplicate_hits() {
    let speech = json!({"segments":[
        {"text":"Oﬃce Straße", "from_ms":100, "to_ms":250},
        {"text":"ΣΟΣ", "translation":"office", "from_ms":4000, "to_ms":5000}
    ]});
    let p = program(&[], &speech, "");
    assert!(focus_checked(&p, Some("  OFFICE \t STRASSE "))
        .unwrap()
        .contains("Oﬃce Straße"));
    assert!(focus_checked(&p, Some("σος")).unwrap().contains("ΣΟΣ"));
    assert_eq!(
        focus_checked(&p, Some("office")).unwrap_err(),
        "2 matches. Try --at SECONDS. First matches in seconds: 0.1, 4.0"
    );
}

/// Compatibility gate against the repository's locked synthetic generators.
/// Run with cargo test --release frozen_evidence -- --ignored --nocapture.
/// Test-only Python, no recordings, models, temporary files or live services.
#[test]
#[ignore = "requires Python and the complete synthetic benchmark checkout"]
fn frozen_evidence() {
    use std::io::{BufRead, BufReader};
    use std::path::Path;
    use std::process::{Command, Stdio};

    // Stream inputs and expected outputs together so each case is independent.
    // Only raw and speech enter the Rust reducer. Targets are used after scoring.
    const GENERATOR: &str = r#"
import sys, json
sys.path[:0] = ['benchmarks', 'app']
import sketch_map_review as maps
import sketch_choice_qa as choices
import sketch_unseen as unseen
from sketch_drawing import drawing_program
from sketch_notation import notation
from sketch_context import brief, focus, references

assert maps.precommit()['sha256'] == maps.FROZEN
assert unseen.identity()['sha256'] == choices.FROZEN

def emit(group, raw, speech, goals=()):
    p = drawing_program(raw, speech, '')
    try:
        links = references(p)
    except ValueError as exc:
        links = str(exc)
    print(json.dumps(dict(group=group,raw=raw,speech=speech,goals=goals,
                          drawing=p,brief=brief(p,'frozen'),notation=notation(p),
                          focus=focus(p),references=links), separators=(',',':')))

for i in range(maps.COUNT):
    for mode, raw, speech, labels in maps.fixture(i):
        goals = [[a['start_ms'], a['word'].lower(), a['ids'][0]]
                 for a in labels if len(a['ids']) == 1]
        emit(mode, raw, speech, goals)
for factory in [unseen.trials, unseen.harder]:
    for mode, _, _, raw, speech, _, _ in factory():
        emit(mode, raw, speech)
for offset in (-1000,-700,-500,-250,-100,0,100,250,500,700,1000):
    for i in range(maps.COUNT):
        _, raw, speech, labels = next(maps.fixture(i))
        for phrase in speech['segments']:
            for item in [phrase, *phrase['words']]:
                item['from_ms'] += offset
                item['to_ms'] += offset
        goals = [[a['start_ms']+offset, a['word'].lower(), a['ids'][0]]
                 for a in labels if len(a['ids']) == 1]
        emit('offset/'+str(offset), raw, speech, goals)
"#;
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .find(|dir| dir.join("benchmarks/sketch_map_review.py").is_file())
        .expect("benchmark checkout");
    let mut child = Command::new("python3")
        .args(["-B", "-I", "-c", GENERATOR])
        .env("VOICE_SKETCH_NATIVE", "0")
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .expect("Python fixture generator");
    let mut count = 0;
    let mut scores = std::collections::BTreeMap::<String, (usize, usize)>::new();
    let mut failure = None;
    for line in BufReader::new(child.stdout.take().unwrap()).lines() {
        let case: Value = serde_json::from_str(&line.unwrap()).expect("synthetic JSON line");
        let p = program(array(&case["raw"]), &case["speech"], "");
        let group = text(&case["group"]);
        let mismatch = if p != case["drawing"] {
            let expected = array(&case["drawing"]["events"]);
            let row = array(&p["events"])
                .iter()
                .zip(expected)
                .position(|(a, b)| a != b);
            Some(format!("drawing, first differing event {row:?}"))
        } else if brief(&p, "frozen") != case["brief"] {
            Some("brief".to_owned())
        } else if notation(&p) != text(&case["notation"]) {
            Some("notation".to_owned())
        } else if focus(&p, None) != text(&case["focus"]) {
            Some("focus".to_owned())
        } else if references(&p) != text(&case["references"]) {
            Some("references".to_owned())
        } else {
            None
        };
        if let Some(problem) = mismatch {
            failure = Some(format!("case {count}, group {group}, {problem}"));
            let _ = child.kill();
            break;
        }
        let refs = links(&p);
        for goal in array(&case["goals"]) {
            let score = scores.entry(group.to_string()).or_default();
            score.1 += 1;
            if refs.iter().any(|r| {
                r["start_ms"] == goal[0]
                    && text(&r["word"]).eq_ignore_ascii_case(text(&goal[1]))
                    && r["candidates"][0]["id"] == goal[2]
            }) {
                score.0 += 1;
            }
        }
        count += 1;
    }
    let status = child.wait().unwrap();
    if let Some(message) = failure {
        panic!("Python parity failed: {message}")
    }
    assert!(status.success());
    assert_eq!(count, 7968);
    assert_eq!(scores["physical"], (1394, 1536));
    assert_eq!(scores["offset/700"], (1284, 1536));
    eprintln!("{count} matching programs, briefs, notations, focused views and references. First choices and totals {scores:?}");
}

#[test]
fn erased_marks_return_to_their_place_after_later_drawing() {
    let b = |t: i64, x: i64| draw("box", json!([[x, 10, t - 50], [x + 40, 50, t]]));
    let edit =
        |name: &str, at: Value, t: i64| json!({"action":name,"at":at,"surface":"sketch","ms":t});
    let ids = |ink: &Ink| ink.visible_ids()["sketch"].clone();
    let mut ink = Ink::new();
    for raw in [b(100, 0), b(200, 100), b(300, 200)] {
        ink.append(&raw);
    }
    assert_eq!(ink.append(&edit("erase", json!(0), 400))["target"], "b1");
    assert_eq!(ids(&ink), json!(["b2", "b3"]));
    assert!(ink.hidden.contains("b1"));
    // The erased box no longer attracts arrows. Its neighbour still does.
    let arrow = draw("arrow", json!([[20, 20, 450], [120, 20, 500]]));
    let e = ink.append(&arrow).clone();
    assert!(e["from"].get("near_boxes").is_none());
    assert_eq!(e["to"]["near_boxes"], json!(["b2"]));
    ink.append(&json!({"action":"undo","surface":"sketch","ms":600}));
    let back = ink.append(&edit("restore", json!(0), 700)).clone();
    assert_eq!(compact(&back), json!({"ms":700,"restore":"b1"}));
    assert_eq!(ids(&ink), json!(["b1", "b2", "b3"]));
    assert!(!ink.hidden.contains("b1"));
    assert_eq!(ink.append(&arrow)["from"]["near_boxes"], json!(["b1"]));
    for at in [json!(99), json!(-1), json!("0"), Value::Null] {
        assert!(ink
            .append(&edit("erase", at.clone(), 800))
            .get("target")
            .is_none());
        assert!(ink
            .append(&edit("restore", at, 800))
            .get("target")
            .is_none());
    }
    // Nothing is left to restore, even at a valid position.
    assert!(ink
        .append(&edit("restore", json!(0), 900))
        .get("target")
        .is_none());
    assert_eq!(ids(&ink), json!(["b1", "b2", "b3", "a2"]));
}

#[test]
fn cut_moved_and_edited_marks_keep_their_identity() {
    let b = |t: i64, x: i64| draw("box", json!([[x, 10, t - 50], [x + 40, 50, t]]));
    let mut ink = Ink::new();
    let ids = |ink: &Ink| ink.visible_ids()["sketch"].clone();
    let event = |v: Value| {
        let mut v = v;
        v["surface"] = json!("sketch");
        v
    };
    ink.append(&b(100, 0));
    ink.append(&b(200, 100));
    let mut label = draw("text", json!([[110, 20, 300]]));
    label["text"] = json!("Cart");
    label["extent"] = json!([110, 20, 150, 46]);
    assert_eq!(ink.append(&label)["near_boxes"][0], "b2");

    // Two pieces take the place of the first box, below the later marks.
    let cut = event(json!({"action":"erase","at":0,"cut":2,"ms":400}));
    let e = compact(ink.append(&cut));
    assert_eq!(e, json!({"ms":400,"erase":"b1","pieces":2}));
    for (at, x) in [(0, 0), (1, 30)] {
        let mut piece = draw("pen", json!([[x, 10, 60], [x + 10, 10, 90]]));
        piece["piece"] = json!(true);
        piece["at"] = json!(at);
        piece["ms"] = json!(400);
        let e = ink.append(&piece).clone();
        assert_eq!(
            (&e["piece_of"], &e["start_ms"]),
            (&json!("b1"), &json!(400))
        );
        assert_eq!(compact(&e)["piece_of"], "b1");
    }
    assert_eq!(ids(&ink), json!(["p1", "p2", "b2", "t1"]));
    // Undo exchanges them for the original. Redo returns the same pieces.
    for row in [
        json!({"action":"erase","at":0,"ms":500}),
        json!({"action":"erase","at":0,"ms":500}),
        json!({"action":"restore","at":0,"from":2,"ms":500}),
    ] {
        ink.append(&event(row));
    }
    assert_eq!(ids(&ink), json!(["b1", "b2", "t1"]));
    for row in [
        json!({"action":"erase","at":0,"cut":2,"ms":600}),
        json!({"action":"restore","at":0,"from":2,"ms":600}),
        json!({"action":"restore","at":1,"from":1,"ms":600}),
    ] {
        ink.append(&event(row));
    }
    assert_eq!(ids(&ink), json!(["p1", "p2", "b2", "t1"]));

    // A move keeps the id and the order, and updates proximity.
    let step = event(json!({"action":"move","at":2,"by":[200,0.5],"ms":700}));
    assert_eq!(
        compact(ink.append(&step)),
        json!({"ms":700,"move":"b2","by":[200,0.5]})
    );
    let probe = draw("arrow", json!([[120, 20, 710], [320, 20, 720]]));
    let arrow = ink.append(&probe).clone();
    assert!(arrow["from"].get("near_boxes").is_none());
    assert_eq!(arrow["to"]["near_boxes"], json!(["b2"]));
    let row =
        json!({"action":"edit","at":3,"text":"Cart\n• Pay","extent":[110,20,170,75],"ms":800});
    let e = ink.append(&event(row)).clone();
    assert_eq!((&e["target"], &e["was"]), (&json!("t1"), &json!("Cart")));
    assert_eq!(
        compact(&e),
        json!({"ms":800,"edit":"t1","label":"Cart\n• Pay"})
    );
    let before = ids(&ink);
    for bad in [
        json!({"action":"move","at":99,"by":[1,1]}),
        json!({"action":"move","at":0,"by":[1]}),
        json!({"action":"move","at":-1,"by":[1,1]}),
        json!({"action":"edit","at":0,"text":"Not a label","extent":[0,0,1,1]}),
        json!({"action":"edit","at":3,"text":"","extent":[0,0,1,1]}),
        json!({"action":"restore","at":0,"from":99}),
        json!({"action":"restore","at":0,"from":"1"}),
    ] {
        let mut bad = event(bad);
        bad["ms"] = json!(900);
        assert!(ink.append(&bad).get("target").is_none(), "{bad}");
    }
    assert_eq!(ids(&ink), before);
}

#[test]
fn final_geometry_follows_moves_and_names_remainders() {
    let mut piece = draw("pen", json!([[0, 0, 10], [40, 0, 60]]));
    piece["piece"] = json!(true);
    piece["at"] = json!(0);
    piece["ms"] = json!(900);
    let rows = [
        draw("pen", json!([[0, 0, 10], [80, 0, 100]])),
        json!({"action":"erase","at":0,"cut":1,"surface":"sketch","ms":900}),
        piece,
        json!({"action":"move","at":0,"by":[5,7],"surface":"sketch","ms":1000}),
    ];
    let p = program(&rows, &json!({}), "");
    let mark = &p["events"][2];
    assert_eq!(
        mark["bounds"],
        json!({"x":5.0,"y":7.0,"width":40,"height":0})
    );
    assert_eq!(mark["path_preview"], "M5 7 L45 7");
    assert_eq!(mark["moved"], json!([5.0, 7.0]));
    assert!(p["changes"].is_string());
    let text = notation(&p);
    assert!(
        text.contains("piece_of=p1") && text.contains("pieces=1"),
        "{text}"
    );
    assert!(text.contains("by="), "{text}");
    let mut raw = rows[2].clone();
    amend(&mut raw, &rows[3]);
    assert_eq!(raw["points"], json!([[5.0, 7.0, 10], [45.0, 7.0, 60]]));
}

#[test]
fn spoken_undo_can_name_an_erased_mark() {
    let raw = [
        draw("box", json!([[0, 0, 900], [40, 40, 1000]])),
        draw("box", json!([[100, 0, 1100], [140, 40, 1200]])),
        json!({"action":"erase","at":0,"surface":"sketch","ms":2100}),
    ];
    let p = program(&raw, &words("Undo that.", &[1900, 2050]), "");
    assert_eq!(links(&p)[0]["candidates"][0]["id"], "b1");
    assert!(notation(&p).contains("2100 P erase b1"));
}
