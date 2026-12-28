use super::*;
use crate::reader::Fixture;
use std::{fs::OpenOptions, io::Write};

fn append(session: &Session, events: &[Value]) {
    let mut file = OpenOptions::new()
        .append(true)
        .create(true)
        .open(session.folder.join("timeline.jsonl"))
        .unwrap();
    for event in events {
        writeln!(file, "{event}").unwrap();
    }
}

fn fixture(events: &[Value]) -> (Fixture, Session) {
    let root = Fixture::new();
    let session = Session {
        folder: root.0.clone(),
        start: paths::monotonic(),
        clock: "board",
    };
    append(&session, events);
    (root, session)
}

fn rectangle() -> Value {
    json!({"action":"draw","surface":"sketch","tool":"box","ms":20,"points":[[10,10,10],[120,90,20]]})
}

fn label(text: &str, ms: i64) -> Value {
    json!({"action":"draw","surface":"sketch","tool":"text","ms":ms,"points":[[20,20,ms]],"text":text})
}

fn circle(surface: &str) -> Value {
    json!({"action":"draw","surface":surface,"tool":"pen","ms":220,
        "points":[[65,0,180],[111,15,185],[130,50,190],[111,85,195],[65,100,200],
            [19,85,205],[0,50,210],[19,15,215],[65,0,220]]})
}

fn speech() -> Value {
    json!({"action":"caption","cue_id":"c9","surface":"sketch","ms":900,
        "cue":{"from_ms":110,"to_ms":440,"text":"À côté, change this!","timing":"source",
            "words":[{"text":" À","from_ms":120,"to_ms":145},
                {"text":" côté, ","from_ms":148,"to_ms":190},
                {"text":"change","from_ms":225,"to_ms":280},
                {"text":" this!","from_ms":310,"to_ms":430}]}})
}

#[test]
fn words_split_at_stroke_onsets_without_changing_raw_events() {
    let arrow = json!({"action":"draw","surface":"sketch","tool":"arrow","ms":290,
        "points":[[300,50,260],[110,50,290]]});
    let (_root, session) = fixture(&[
        rectangle(),
        label("API", 50),
        circle("sketch"),
        arrow,
        speech(),
    ]);
    let page = LiveReader::default()
        .check_at(None, 6, 0, || Some(session.clone()))
        .unwrap();
    assert_eq!(rows(&page["events"]).len(), 5);
    assert_eq!(page["events"][2]["ms"], json!([180, 220]));
    assert_eq!(
        page["events"][4],
        json!({"id":"c9","ms":[110,440],"say":"À côté, change this!","timing":"source"})
    );
    assert_eq!(
        page["timeline"],
        json!([
            {"ms":10,"id":"b1","ink":"box","bounds":[10,10,110,80]},
            {"ms":50,"id":"t1","ink":"label","label":"API","at":[20,20]},
            {"ms":120,"id":"c9","say":"À côté,"},
            {"ms":180,"id":"p1","ink":"circle","target":"API","center":[65.,50.]},
            {"ms":225,"id":"c9","say":"change"},
            {"ms":260,"id":"a1","ink":"arrow","target":"API","line":[300,50,110,50]},
            {"ms":310,"id":"c9","say":"this!"}
        ])
    );
}

#[test]
fn a_late_final_includes_the_previous_gesture_as_context_only() {
    let (_root, session) = fixture(&[rectangle(), label("API", 50), circle("sketch")]);
    let mut reader = LiveReader::default();
    let current = || Some(session.clone());
    let first = reader.check_at(None, 1, 0, current).unwrap();
    assert_eq!(first["timeline"][0]["target"], "API");
    append(&session, &[speech()]);
    let page = reader
        .check_at(first["cursor"].as_str(), 1, 0, current)
        .unwrap();
    assert_eq!(rows(&page["events"]).len(), 1);
    assert_eq!(page["events"][0]["id"], "c9");
    assert_eq!(
        page["timeline"],
        json!([
            {"ms":120,"id":"c9","say":"À côté,"},
            {"ms":180,"id":"p1","ink":"circle","target":"API","center":[65.,50.],"context":true},
            {"ms":225,"id":"c9","say":"change this!"}
        ])
    );
    let repeated = LiveReader::default()
        .check_at(first["cursor"].as_str(), 1, 0, current)
        .unwrap();
    assert_eq!(page["timeline"], repeated["timeline"]);
    assert_eq!(
        reader
            .check_at(page["cursor"].as_str(), 1, 0, current)
            .unwrap(),
        json!({"cursor":page["cursor"],"unchanged":true})
    );
}

#[test]
fn ambiguous_and_cross_surface_gestures_never_guess_a_label() {
    let stroke = json!({"action":"draw","surface":"screen","tool":"pen","ms":401,
        "points":[[20,20,400],[60,75,401]]});
    let (_root, session) = fixture(&[
        rectangle(),
        label("API", 50),
        label("Web", 60),
        circle("sketch"),
        circle("screen"),
        stroke,
    ]);
    let page = LiveReader::default()
        .check_at(None, 3, 0, || Some(session.clone()))
        .unwrap();
    let items = rows(&page["timeline"]);
    assert_eq!(items[0]["ink"], "circle");
    assert_eq!(items[1]["ink"], "circle");
    assert_eq!(items[1]["surface"], "screen");
    assert_eq!(items[2]["ink"], "stroke");
    assert!(items.iter().all(|row| row.get("target").is_none()));
}

#[test]
fn future_labels_and_edits_do_not_rewrite_earlier_timeline_pages() {
    let (_root, session) = fixture(&[
        rectangle(),
        circle("sketch"),
        label("Later label", 330),
        json!({"action":"edit","surface":"sketch","ms":400,"at":2,"text":"Replacement","extent":[20,20,100,60]}),
        speech(),
    ]);
    let cursor = format!("{}:0", session.key().unwrap());
    let page = LiveReader::default()
        .check_at(Some(&cursor), 2, 0, || Some(session.clone()))
        .unwrap();
    assert_eq!(page["more"], 3);
    assert_eq!(page["timeline"][1]["id"], "p1");
    assert!(page["timeline"][1].get("target").is_none());
    assert!(!page.to_string().contains("Replacement"));
    assert!(!page["timeline"].to_string().contains("c9"));
}

#[test]
fn timeline_does_not_copy_private_cues_bad_word_text_media_or_hidden_geometry() {
    let mut broken = speech();
    broken["cue"]["words"][1]["text"] = json!("private-marker");
    let (_root, session) = fixture(&[
        json!({"action":"record","surface":"screen","ms":1,"clip":"private.mp4","output":"private-monitor"}),
        json!({"action":"draw","surface":"screen","tool":"pin","ms":200,"points":[[12345,45678,200]]}),
        json!({"action":"undo","surface":"screen","ms":230}),
        broken,
    ]);
    paths::atomic(
        &session.folder.join(".captions.jsonl"),
        br#"{"share":false,"cue":{"text":"local-only"}}"#,
    )
    .unwrap();
    let page = LiveReader::default()
        .check_at(None, 6, 0, || Some(session.clone()))
        .unwrap();
    assert_eq!(
        page["timeline"],
        json!([
            {"ms":110,"id":"c9","say":"À côté, change this!"},
            {"ms":230,"id":"e3","ink":"undo","target":"m1","surface":"screen"}
        ])
    );
    assert!(!page.to_string().contains("local-only"));
    assert!(!page.to_string().contains("private-"));
    assert!(!page.to_string().contains(session.folder.to_str().unwrap()));
}

#[test]
fn arrival_timing_and_invalid_word_ranges_stay_whole() {
    let mut arrival = speech();
    arrival["cue"]["timing"] = json!("arrival");
    let mut invalid = speech();
    invalid["cue_id"] = json!("c10");
    invalid["cue"]["words"][2]["from_ms"] = json!(10);
    let (_root, session) = fixture(&[circle("screen"), arrival, invalid]);
    let page = LiveReader::default()
        .check_at(None, 6, 0, || Some(session.clone()))
        .unwrap();
    let items = rows(&page["timeline"]);
    assert_eq!(items.len(), 3);
    assert_eq!(
        items[0],
        json!({"ms":110,"id":"c10","say":"À côté, change this!"})
    );
    assert_eq!(
        items[2],
        json!({"ms":440,"id":"c9","say":"À côté, change this!","timing":"arrival"})
    );
}

#[test]
fn a_free_label_uses_its_visible_center_and_never_an_ambiguous_match() {
    let mut target = label("API", 30);
    target["points"] = json!([[-5, 30, 30]]);
    target["extent"] = json!([-5, 30, 135, 70]);
    let mut other = label("Other", 40);
    other["extent"] = json!([40, 25, 100, 45]);
    let (_root, session) = fixture(&[target, circle("sketch"), other, circle("sketch")]);
    let page = LiveReader::default()
        .check_at(None, 6, 0, || Some(session.clone()))
        .unwrap();
    assert_eq!(page["timeline"][0]["at"], json!([-5, 30]));
    assert_eq!(page["timeline"][2]["target"], "API");
    assert!(page["timeline"][3].get("target").is_none());
}

#[test]
fn source_onset_recovers_a_first_word_adjusted_outside_the_cue() {
    let mut adjusted = speech();
    adjusted["cue"]["words"][0]["from_ms"] = json!(90);
    adjusted["cue"]["words"][0]["source_from_ms"] = json!(120);
    let (_root, session) = fixture(&[circle("screen"), adjusted]);
    let page = LiveReader::default()
        .check_at(None, 6, 0, || Some(session.clone()))
        .unwrap();
    assert_eq!(
        page["timeline"][0],
        json!({"ms":120,"id":"c9","say":"À côté,"})
    );
    assert_eq!(
        page["timeline"][2],
        json!({"ms":225,"id":"c9","say":"change this!"})
    );
}

#[test]
fn missing_punctuation_times_use_the_caption_and_never_extend_truncated_text() {
    let mut timed = speech();
    timed["cue"]["words"][1]["text"] = json!(" côté");
    timed["cue"]["words"][3]["text"] = json!(" this");
    let mut long = speech();
    long["cue_id"] = json!("c10");
    let text = format!("{} do-not-forward", "λ".repeat(240));
    long["cue"]["text"] = json!(text);
    long["cue"]["words"] = json!([{"from_ms":120,"to_ms":300,"text":text}]);
    let (_root, session) = fixture(&[circle("screen"), timed, long]);
    let page = LiveReader::default()
        .check_at(None, 6, 0, || Some(session.clone()))
        .unwrap();
    assert_eq!(page["timeline"][0]["say"], "λ".repeat(240));
    assert_eq!(page["timeline"][1]["say"], "À côté,");
    assert_eq!(page["timeline"][3]["say"], "change this!");
    assert!(!page.to_string().contains("do-not-forward"));
}

#[test]
fn an_edited_label_is_shown_only_when_current_and_a_hidden_target_is_suppressed() {
    let (_root, session) = fixture(&[
        rectangle(),
        label("Draft", 30),
        json!({"action":"edit","surface":"sketch","ms":60,"at":1,"text":"API","extent":[30,30,100,60]}),
        circle("sketch"),
    ]);
    let mut reader = LiveReader::default();
    let current = || Some(session.clone());
    let page = reader.check_at(None, 6, 0, current).unwrap();
    assert_eq!(
        page["timeline"][1],
        json!({"ms":60,"id":"e3","ink":"edit","target":"t1","label":"API"})
    );
    assert_eq!(page["timeline"][2]["target"], "API");
    assert!(!page["timeline"].to_string().contains("Draft"));
    append(
        &session,
        &[
            json!({"action":"erase","surface":"sketch","ms":260,"at":1}),
            speech(),
        ],
    );
    let page = reader.check_at(None, 6, 0, current).unwrap();
    assert!(!page["timeline"].to_string().contains("API"));
    assert_eq!(
        rows(&page["timeline"])
            .iter()
            .find(|e| e["ink"] == "circle")
            .unwrap()["id"],
        "p1"
    );
}
