use super::*;

fn canvas(zoom: f64) -> Value {
    json!({"surface":"sketch","font_px":22. / zoom,"viewport":[0,0,1000. / zoom,587.5 / zoom],
        "covered":[[304. / zoom,510. / zoom,392. / zoom,54. / zoom]]})
}
fn row(tool: &str, points: &[Point]) -> Value {
    let points: Vec<_> = points.iter().map(|p| json!([p[0], p[1], 5])).collect();
    json!({"action":"draw","surface":"sketch","tool":tool,"points":points,"ms":5,
        "color":"#20242A","width":3,"size":[1000,587.5],"view":[0,0,1]})
}
fn text(x: f64, y: f64, words: &str) -> Value {
    let mut v = row("text", &[[x, y]]);
    v["text"] = json!(words);
    v["extent"] = json!([x, y, x + wide(words), y + 26.]);
    v
}
fn node(x: f64, y: f64, name: &str) -> [Value; 2] {
    [
        row("box", &[[x, y], [x + 140., y + 56.]]),
        text(x + 20., y + 15., name),
    ]
}
fn oval(x: f64, y: f64, rx: f64, ry: f64) -> Value {
    let points: Vec<_> = (0..=60)
        .map(|i| f64::from(i) / 60. * 6.5 - 2.)
        .map(|a| [x + rx * a.cos(), y + ry * a.sin()])
        .collect();
    let mut v = row("pen", &points);
    v["color"] = json!("#D04535");
    v
}
/// A, B and C in a row. A hand-drawn arrow with a separate head joins A to B,
/// a one-stroke arrow joins B to C, and C is ringed.
fn board() -> Vec<Value> {
    let mut rows = vec![];
    rows.extend(node(60., 60., "Checkout"));
    rows.extend(node(300., 60., "Pay worker"));
    rows.extend(node(540., 60., "Stripe"));
    let shaft: Vec<_> = (0..10).map(|i| [208. + 9. * f64::from(i), 88.]).collect();
    rows.push(row("pen", &shaft));
    rows.push(row("pen", &[[278., 80.], [290., 88.], [278., 96.]]));
    let mut one: Vec<_> = (0..10).map(|i| [448. + 9. * f64::from(i), 88.]).collect();
    one.extend([[519., 80.], [529., 88.], [519., 97.]]);
    rows.push(row("pen", &one));
    rows.push(oval(610., 88., 92., 46.));
    rows.push(text(330., 24., "retry after 5 s"));
    rows
}
fn scene(rows: &[Value]) -> Scene {
    Scene::new(rows, &canvas(1.)).unwrap()
}
fn command(line: &str) -> Order {
    let (word, rest) = line.split_once(' ').unwrap();
    order(word, rest).unwrap().unwrap()
}

#[test]
fn the_map_names_boxes_links_rings_and_notes() {
    let map = scene(&board()).map();
    let labels: Vec<_> = list(&map["boxes"]).iter().map(|b| &b["label"]).collect();
    assert_eq!(labels, ["Checkout", "Pay worker", "Stripe"]);
    assert_eq!(
        map["arrows"],
        json!([{"id":"p1","from":"b1","to":"b2"},{"id":"p3","from":"b2","to":"b3"}])
    );
    assert_eq!(map["rings"][0]["around"], json!(["b3"]));
    assert_eq!(map["rings"][0]["color"], "red");
    assert_eq!(map["notes"][0]["near"], "b2");
    assert!(map.get("unread").is_none() && !list(&map["free"]).is_empty());
}

#[test]
fn only_ink_that_is_visible_on_this_surface_is_in_the_map() {
    let mut rows = board();
    rows.push(text(60., 300., "secret plan"));
    rows.push(json!({"action":"undo","surface":"sketch","ms":6}));
    let mut other = text(60., 300., "on another app");
    other["surface"] = json!("screen");
    rows.push(other);
    rows.push(json!({"action":"move","surface":"sketch","at":0,"by":[0,200],"ms":7}));
    let map = scene(&rows).map();
    assert!(!map.to_string().contains("secret") && !map.to_string().contains("another"));
    // The moved box leaves its label and its arrow behind.
    assert_eq!(map["boxes"][0]["rect"], json!([60, 260, 200, 316]));
    assert!(map["boxes"][0].get("label").is_none());
    assert_ne!(map["arrows"][0]["from"], "b1");
    rows.push(json!({"action":"clear","surface":"sketch","ms":8}));
    let map = scene(&rows).map();
    assert!(map.get("boxes").is_none() && map.get("notes").is_none());
}

#[test]
fn doubt_is_shown_instead_of_a_guess() {
    let mut rows = vec![];
    rows.extend(node(60., 60., "API"));
    rows.extend(node(300., 60., "API"));
    // Stops well short of the second box, and a scribble nobody can name.
    rows.push(row("arrow", &[[204., 88.], [262., 88.]]));
    rows.push(row(
        "pen",
        &[
            [60., 300.],
            [70., 280.],
            [74., 310.],
            [82., 284.],
            [90., 304.],
        ],
    ));
    let s = scene(&rows);
    let map = s.map();
    let arrow = &map["arrows"][0];
    assert_eq!((&arrow["from"], &arrow["to"]), (&json!("b1"), &Value::Null));
    assert_eq!(arrow["to_maybe"], json!(["b2"]));
    assert_eq!(map["unread"][0]["strokes"], 1);
    let e = s.plan(&command("ring API")).err().unwrap();
    assert!(e.contains("b1") && e.contains("b2"), "{e}");
    assert!(s.plan(&command("ring b2")).is_ok());
    let e = s.plan(&command("box Cache | below Databse")).err().unwrap();
    assert!(e.contains("Nothing here is named"), "{e}");
}

#[test]
fn a_ring_around_two_boxes_and_a_nested_box_keep_their_groups() {
    let mut rows = vec![row("box", &[[40., 40.], [520., 260.]])];
    rows.extend(node(60., 100., "One"));
    rows.extend(node(300., 100., "Two"));
    rows.push(oval(250., 128., 225., 60.));
    let map = scene(&rows).map();
    assert_eq!(map["boxes"][1]["in"], "b1");
    assert_eq!(map["rings"][0]["around"], json!(["b2", "b3"]));
}

#[test]
fn named_marks_never_cover_ink_or_the_toolbar() {
    for zoom in [1., 0.5, 2.] {
        let rows: Vec<Value> = board()
            .into_iter()
            .map(|mut r| {
                for p in r["points"].as_array_mut().unwrap() {
                    p[0] = json!(p[0].as_f64().unwrap() / zoom);
                    p[1] = json!(p[1].as_f64().unwrap() / zoom);
                }
                if r["extent"].is_array() {
                    r["extent"] = json!(four(&r["extent"]).unwrap().map(|n| n / zoom));
                }
                r
            })
            .collect();
        let mut s = Scene::new(&rows, &canvas(zoom)).unwrap();
        for line in [
            "box Idempotency key | below Stripe | to Stripe | note same key on every retry",
            "box Cache | between Checkout > \"Pay worker\"",
            "text up to 8 s | right b3",
            "arrow Cache > \"Idempotency key\" | on miss",
            "box A much longer name that has to wrap over lines | near b1",
            "box Loose",
        ] {
            let before = s.copy();
            let plan = s
                .plan(&command(line))
                .unwrap_or_else(|e| panic!("{line}: {e}"));
            assert!(!plan.marks.is_empty());
            for mark in &plan.marks {
                s.drew(mark);
            }
            for item in &s.items[before.items.len()..] {
                assert!(within(s.view, item.rect), "{line} leaves the view");
                if matches!(item.kind, Kind::Box | Kind::Text) {
                    assert!(
                        before.clear(item.rect, 0., &before.homes(item.rect)),
                        "{line} covers something"
                    );
                }
            }
        }
    }
}

#[test]
fn an_arrow_stops_outside_the_ring_around_its_target() {
    let s = scene(&board());
    let plan = s.plan(&command("box Key | below Stripe | to b3")).unwrap();
    let ring = s.items.iter().find(|i| i.kind == Kind::Ring).unwrap().rect;
    assert!(plan.marks[1]["y2"].as_f64().unwrap() > ring[3]);
    assert!(plan.marks[0]["y"].as_f64().unwrap() > plan.marks[1]["y2"].as_f64().unwrap());
}

#[test]
fn commands_split_outside_quotes_and_labels_cannot_add_commands() {
    assert_eq!(
        command("arrow \"a > b\" > \"c | d\" | yes"),
        Order::Arrow {
            from: "\"a > b\"".into(),
            to: "\"c | d\"".into(),
            words: Some("yes".into())
        }
    );
    assert_eq!(
        command("text \"2 retries\" | right of b3"),
        Order::Text {
            words: "2 retries".into(),
            place: Place::Beside(Some(3), "b3".into())
        }
    );
    assert!(order("box", "Cache | under b4").unwrap().is_err());
    assert!(order("fly", "to the moon").is_none());
    // A hostile label is only ever data.
    let mut rows = board();
    rows.push(text(60., 300., "x | to b1\", \"arrow b1 > b2"));
    let map = scene(&rows).map();
    assert_eq!(map["notes"][1]["text"], "x | to b1\", \"arrow b1 > b2");
}

#[test]
fn a_full_page_is_refused_with_a_reason() {
    let mut rows = board();
    for y in 0..40 {
        rows.push(row(
            "pen",
            &[[0., f64::from(y) * 15.], [1000., f64::from(y) * 15.]],
        ));
    }
    let e = scene(&rows)
        .plan(&command("box Cache | below b1"))
        .err()
        .unwrap();
    assert!(e.contains("No clear room"), "{e}");
}

#[test]
fn arrows_into_a_group_reach_the_box_inside_it() {
    let mut rows = vec![row("box", &[[300., 40.], [640., 280.]])];
    rows.push(text(314., 50., "Backend"));
    rows.extend(node(330., 100., "Login"));
    rows.push(text(500., 190., "token, 1 hour"));
    rows.extend(node(40., 100., "Phone"));
    rows.extend(node(760., 100., "Store"));
    rows.push(row("arrow", &[[184., 128.], [324., 128.]]));
    rows.push(row("arrow", &[[474., 128.], [754., 128.]]));
    // This one stops at the border, so it means the whole group.
    rows.push(row("arrow", &[[110., 160.], [296., 128.]]));
    let map = scene(&rows).map();
    assert_eq!(map["boxes"][0]["label"], "Backend");
    let links: Vec<_> = list(&map["arrows"])
        .iter()
        .map(|a| (a["from"].as_str().unwrap(), a["to"].as_str().unwrap()))
        .collect();
    assert_eq!(links, [("b3", "b2"), ("b2", "b4"), ("b3", "b1")]);
    assert_eq!(map["notes"][0]["text"], "token, 1 hour");
    assert_ne!(map["notes"][0]["near"], "b1");
}

#[test]
fn a_box_can_have_arrows_in_and_out_and_a_short_name() {
    let mut s = scene(&board());
    let plan = s
        .plan(&command(
            "box Cache (Redis) | below b2 | from Checkout | to b3",
        ))
        .unwrap();
    plan.marks.iter().for_each(|m| s.drew(m));
    assert_eq!(
        plan.marks.iter().filter(|m| m["kind"] == "arrow").count(),
        2
    );
    assert!(s.plan(&command("text hit | right cache")).is_ok());
    // Joining what `between` already joins adds no second arrow.
    let plan = s
        .plan(&command("box Queue | between Checkout > b2 | to b2"))
        .unwrap();
    assert_eq!(
        plan.marks.iter().filter(|m| m["kind"] == "arrow").count(),
        2
    );
    let two = [node(60., 60., "Pay worker"), node(60., 200., "Pay queue")].concat();
    let e = scene(&two).plan(&command("ring Pay")).err().unwrap();
    assert!(e.contains("Several match"), "{e}");
}

/// What the app would log for a mark that Grapho placed.
fn logged(mark: &Value) -> Value {
    let n = |k: &str| mark[k].as_f64().unwrap();
    let mut v = match mark["kind"].as_str().unwrap() {
        "pen" => {
            let points: Vec<Point> = serde_json::from_value(mark["points"].clone()).unwrap();
            row("pen", &points)
        }
        "label" => text(n("x"), n("y"), mark["text"].as_str().unwrap()),
        kind => row(kind, &[[n("x"), n("y")], [n("x2"), n("y2")]]),
    };
    v["source"] = json!("agent");
    v
}

#[test]
fn bent_arrows_and_mazes_read_back_as_drawn() {
    // A wall of boxes with one gap forces an arrow with several turns.
    let mut rows = vec![];
    rows.extend(node(40., 200., "Start"));
    rows.extend(node(800., 200., "End"));
    for y in 0..6 {
        rows.extend(node(420., 20. + 62. * f64::from(y), &format!("Wall {y}")));
    }
    let s = scene(&rows);
    let plan = s.plan(&command("arrow Start > End")).unwrap();
    assert!(plan.marks.len() > 1, "{:?}", plan.marks);
    rows.extend(plan.marks.iter().map(logged));
    let map = scene(&rows).map();
    assert_eq!(list(&map["arrows"]).len(), 1);
    assert_eq!(
        (&map["arrows"][0]["from"], &map["arrows"][0]["to"]),
        (&json!("b1"), &json!("b2"))
    );
    assert!(map.get("unread").is_none());
}

#[test]
fn passing_by_letters_and_dividers_are_not_claims() {
    // Aimed at Target, but it passes just under Side and stops short.
    let rows = [
        node(60., 100., "From").to_vec(),
        node(330., 58., "Side").to_vec(),
        node(500., 100., "Target").to_vec(),
        vec![row("arrow", &[[204., 128.], [476., 128.]])],
    ]
    .concat();
    let arrow = &scene(&rows).map()["arrows"][0];
    assert!(arrow["to"].is_null());
    assert!(list(&arrow["to_maybe"]).contains(&json!("b3")));
    // A capital T, and a line that joins two boxes past a word.
    let t = [
        row("pen", &[[130., 300.], [130., 336.]]),
        row("pen", &[[118., 300.], [142., 300.]]),
    ];
    assert!(scene(&t).map().get("arrows").is_none());
    let rows = [
        node(60., 60., "A").to_vec(),
        node(400., 60., "B").to_vec(),
        vec![
            text(260., 60., "retry"),
            row("pen", &[[204., 88.], [396., 88.]]),
        ],
    ]
    .concat();
    assert_eq!(scene(&rows).map()["lines"][0]["joins"], json!(["b1", "b2"]));
    // The line runs through Milk, though Eggs was written first.
    let rows = [
        text(60., 230., "Eggs"),
        text(60., 200., "Milk"),
        row("pen", &[[56., 214.], [110., 214.]]),
    ];
    assert_eq!(scene(&rows).map()["lines"][0]["strikes"], "t2");
}

#[test]
fn both_heads_and_drawn_boxes_are_read() {
    let mut rows = [node(60., 60., "A"), node(400., 60., "B")].concat();
    rows.push(row("pen", &[[208., 88.], [300., 88.], [392., 88.]]));
    rows.push(row("pen", &[[380., 80.], [392., 88.], [380., 96.]]));
    rows.push(row("pen", &[[220., 80.], [208., 88.], [220., 96.]]));
    let square: Vec<_> = [
        [60., 200.],
        [200., 200.],
        [200., 260.],
        [60., 260.],
        [60., 202.],
    ]
    .windows(2)
    .flat_map(|w| {
        (0..8)
            .map(move |i| [0, 1].map(|k: usize| w[0][k] + (w[1][k] - w[0][k]) * f64::from(i) / 8.))
    })
    .collect();
    rows.push(row("pen", &square));
    rows.push(text(90., 216., "Queue"));
    let map = scene(&rows).map();
    assert_eq!(map["arrows"][0]["both_ways"], true);
    assert_eq!(map["boxes"][2]["label"], "Queue");
}

#[test]
fn zooming_does_not_change_the_facts() {
    let facts = |zoom: f64| {
        let map = Scene::new(&board(), &canvas(zoom)).unwrap().map();
        [
            map["boxes"].clone(),
            map["arrows"].clone(),
            map["rings"].clone(),
            map["notes"].clone(),
        ]
    };
    for zoom in [0.2, 0.5, 3., 6.] {
        assert_eq!(facts(1.), facts(zoom), "{zoom}");
    }
}

#[test]
fn groups_have_room_inside() {
    let mut rows = vec![
        row("box", &[[20., 20.], [700., 480.]]),
        text(34., 30., "Cloud"),
    ];
    rows.extend(node(80., 100., "Login"));
    rows.extend(node(460., 100., "Mail"));
    let s = scene(&rows);
    for line in [
        "box X | below Login",
        "box X | inside Cloud",
        "text soon | in Cloud",
    ] {
        let plan = s.plan(&command(line)).unwrap();
        let (x, y) = (
            plan.marks[0]["x"].as_f64().unwrap(),
            plan.marks[0]["y"].as_f64().unwrap(),
        );
        assert!(has([20., 20., 640., 440.], [x, y]), "{line} {x} {y}");
    }
    assert!(s.plan(&command("box X | inside Login")).is_err());
    // Words still land, right beside the full box, and the reply says so.
    let plan = s
        .plan(&command("text a few more words | inside Login"))
        .unwrap();
    assert_eq!(plan.moved, Some("beside it, with no clear room inside"));
    assert!(!plan.marks.is_empty());
}

#[test]
fn odd_words_and_places_are_understood() {
    let s = scene(&board());
    for line in [
        "text 40 ms | right b3",
        "box 3 retries | below b2",
        "box 5\" pipe | below b1",
        "arrow b1 -> b3",
        "arrow b1 → b3",
    ] {
        assert!(s.plan(&command(line)).is_ok(), "{line}");
    }
    assert!(placed("text", "40 ms | right b3") && placed("arrow", "1 > 2"));
    assert!(!placed("text", "40 60 a | b") && !placed("box", "1 2 30 40 to b3"));
    assert!(s
        .plan(&command(
            "text 支付服务在失败后会重试三次然后把订单放进死信队列等待人工处理 | below b2"
        ))
        .is_ok());
    assert!(s.plan(&command("text \"\" | right b1")).is_err());
    let mut rows = board();
    rows.extend(node(3000., 60., "Away"));
    let e = scene(&rows).plan(&command("ring Away")).err().unwrap();
    assert!(e.contains("off screen"), "{e}");
}

#[test]
fn four_strokes_make_a_box_but_letters_do_not() {
    let side = |a: Point, b: Point| {
        let line: Vec<_> = (0..=8)
            .map(|i| f64::from(i) / 8.)
            .map(|t| {
                [
                    a[0] + (b[0] - a[0]) * t,
                    a[1] + (b[1] - a[1]) * t + 2. * (t * 3.).sin(),
                ]
            })
            .collect();
        row("pen", &line)
    };
    let mut rows = node(60., 60., "Rain").to_vec();
    rows.push(side([400., 58.], [545., 62.]));
    rows.push(side([540., 56.], [538., 120.]));
    rows.push(side([544., 116.], [398., 118.]));
    rows.push(side([403., 121.], [401., 60.]));
    rows.push(text(430., 76., "Rivers"));
    rows.push(row("arrow", &[[204., 88.], [394., 88.]]));
    let map = scene(&rows).map();
    assert_eq!(map["boxes"][1]["label"], "Rivers");
    assert_eq!(map["arrows"][0]["to"], map["boxes"][1]["id"]);
    assert!(map.get("unread").is_none() && map.get("lines").is_none());
    // An H and a table's corner are not boxes.
    let h = [
        side([400., 60.], [400., 120.]),
        side([450., 60.], [450., 120.]),
        side([400., 90.], [450., 90.]),
    ];
    assert!(scene(&h).map().get("boxes").is_none());
    let l = [
        side([400., 60.], [600., 60.]),
        side([400., 60.], [400., 200.]),
    ];
    assert!(scene(&l).map().get("boxes").is_none());
}

#[test]
fn a_new_box_lines_up_with_its_siblings() {
    let mut rows = node(400., 60., "Travel").to_vec();
    rows.extend(node(300., 240., "Flights"));
    rows.push(row("arrow", &[[440., 122.], [380., 232.]]));
    let s = scene(&rows);
    for line in [
        "box Train | from Travel | below Travel",
        "box Train | right t2 | from t1",
    ] {
        let mark = &s.plan(&command(line)).unwrap().marks[0];
        assert_eq!(
            (mark["y"].as_f64(), mark["y2"].as_f64()),
            (Some(240.), Some(296.)),
            "{line}"
        );
    }
}

#[test]
fn the_id_of_a_handwritten_word_means_the_whole_word() {
    let stroke = |x: f64, y: f64| row("pen", &[[x, y], [x + 6., y + 18.], [x + 10., y + 4.]]);
    let mut rows: Vec<_> = (0..5)
        .map(|i| stroke(100. + 14. * f64::from(i), 100.))
        .collect();
    // The next line of writing is another word.
    rows.extend((0..3).map(|i| stroke(100. + 14. * f64::from(i), 140.)));
    // So is a word that was crossed out beside it.
    rows.push(row("pen", &[[176., 108.], [230., 110.]]));
    let s = scene(&rows);
    let map = s.map();
    assert_eq!(map["unread"].as_array().unwrap().len(), 3);
    assert_eq!(map["unread"][0]["rect"], json!([100, 100, 166, 118]));
    let id = map["unread"][0]["id"].as_str().unwrap();
    let (_, r) = s
        .plan(&command(&format!("ring {id}")))
        .unwrap()
        .around
        .unwrap();
    assert_eq!(r, [100., 100., 166., 118.]);
}

#[test]
fn the_picture_takes_in_nearby_handwriting_off_the_page() {
    let stroke = |x: f64, y: f64| row("pen", &[[x, y], [x + 6., y + 18.], [x + 10., y + 4.]]);
    let s = scene(&[stroke(100., 100.), stroke(1200., 100.), stroke(9000., 100.)]);
    let (page, area) = s.pictured();
    assert_eq!((area[0], area[1], area[3]), (page[0], page[1], page[3]));
    assert_eq!(area[2], 1222.);
    let s = scene(&[stroke(100., 100.)]);
    assert_eq!(s.pictured().0, s.pictured().1);
}

#[test]
fn a_mark_far_from_its_target_is_reported() {
    // Two rows of boxes fill the top. The only room is far below.
    let mut rows = vec![];
    for x in 0..6 {
        for y in 0..4 {
            let (x, y) = (12. + 164. * f64::from(x), 10. + 80. * f64::from(y));
            rows.extend([
                row("box", &[[x, y], [x + 156., y + 72.]]),
                text(x + 20., y + 22., "Busy"),
            ]);
        }
    }
    let s = scene(&rows);
    for line in ["box Cache | near b2", "text hello there | near b2"] {
        let plan = s.plan(&command(line)).unwrap();
        assert_eq!(plan.moved, Some("farther away"), "{line}");
    }
    let open = scene(&node(300., 200., "Alone"));
    assert_eq!(
        open.plan(&command("box Cache | near b1 | note 60 s"))
            .unwrap()
            .moved,
        None
    );
}

#[test]
fn a_highlighted_word_is_not_crossed_out() {
    let mut swipe = row("pen", &[[198., 212.], [230., 212.], [262., 213.]]);
    let rows = |swipe: &Value| vec![text(200., 200., "Milk"), swipe.clone()];
    assert_eq!(scene(&rows(&swipe)).map()["lines"][0]["strikes"], "t1");
    swipe["marker"] = json!(true);
    let map = scene(&rows(&swipe)).map();
    assert_eq!(map["lines"][0]["highlights"], "t1");
    assert!(map["lines"][0].get("strikes").is_none());
}

#[test]
fn words_far_from_their_arrow_are_reported() {
    // The arrow has a lane of its own, but its words only fit far below.
    let mut rows = vec![];
    for x in 0..6 {
        for y in 0..4 {
            let (x, y) = (12. + 164. * f64::from(x), 10. + 90. * f64::from(y));
            rows.extend([
                row("box", &[[x, y], [x + 146., y + 50.]]),
                text(x + 20., y + 7., "Busy"),
            ]);
        }
    }
    let line = "arrow b1 > b2 | only when the nightly settlement job is late";
    let plan = scene(&rows).plan(&command(line)).unwrap();
    assert_eq!(plan.moved, Some("its words farther away"));
}

#[test]
fn a_waiting_suggestion_keeps_its_place() {
    let rows = node(300., 200., "Alpha");
    let mut now = canvas(1.);
    now["proposed_marks"] = json!([{"kind":"box","x":300,"y":290,"x2":440,"y2":350,"text":"Idea"}]);
    let plan = Scene::new(&rows, &now)
        .unwrap()
        .plan(&command("box Cache | below Alpha | to Alpha"))
        .unwrap();
    let n = |k: &str| plan.marks[0][k].as_f64().unwrap();
    let idea = [300., 290., 440., 350.];
    assert!(
        !meets([n("x"), n("y"), n("x2"), n("y2")], idea),
        "{:?}",
        plan.marks
    );
}

#[test]
fn coordinates_and_names_do_not_mix_in_one_box() {
    let e = order("box", "80 380 220 440 Cache | to Beta")
        .unwrap()
        .unwrap_err();
    assert!(e.contains("not both"), "{e}");
    assert!(order("box", "3 2 1 go | to Beta").unwrap().is_ok());
}

/// A row of handwritten letters across x.
fn scrawl(rows: &mut Vec<Value>, xs: std::ops::Range<i32>, top: f64, bottom: f64) {
    for x in xs {
        let x = 14. * f64::from(x);
        rows.push(row(
            "pen",
            &[[x, top], [x + 6., bottom], [x + 9., top + 4.]],
        ));
    }
}

#[test]
fn an_arrow_goes_around_handwriting() {
    for letters in [8, 12, 14] {
        for gap in [60., 90., 140.] {
            let mut rows = [node(400., 60., "Alpha"), node(400., 120. + gap, "Beta")].concat();
            let mid = 90. + gap / 2.;
            scrawl(
                &mut rows,
                34 - letters / 2..34 + letters / 2,
                mid + 6.,
                mid + 24.,
            );
            let s = scene(&rows);
            let plan = s.plan(&command("arrow Alpha > Beta")).unwrap();
            assert!(
                !s.crosses_ink(&plan.marks),
                "{letters} {gap} {:?}",
                plan.marks
            );
        }
    }
}

#[test]
fn an_arrow_with_no_way_around_handwriting_is_reported() {
    let mut rows = [node(400., 60., "Alpha"), node(400., 400., "Beta")].concat();
    scrawl(&mut rows, 0..72, 230., 300.);
    let s = scene(&rows);
    let plan = s.plan(&command("arrow Alpha > Beta")).unwrap();
    assert!(s.crosses_ink(&plan.marks));
}

/// What the plan drew, as the app saves it.
fn by_agent(mark: &Value, color: &str) -> Value {
    let points: Vec<Point> = list(&mark["points"])
        .iter()
        .map(|p| [p[0].as_f64().unwrap(), p[1].as_f64().unwrap()])
        .collect();
    let mut v = row("pen", &points);
    v["color"] = json!(color);
    v["source"] = json!("agent");
    v
}
fn letters(x: f64, y: f64, count: u32) -> Vec<Value> {
    (0..count)
        .map(|i| {
            let x = x + 12. * f64::from(i);
            row("pen", &[[x, y], [x + 6., y + 18.], [x + 10., y + 4.]])
        })
        .collect()
}
#[test]
fn a_ring_can_go_around_several_things_and_leave_out_the_rest() {
    let mut rows = node(300., 60., "Raj").to_vec();
    rows.extend(node(100., 300., "Omar"));
    rows.extend(node(500., 300., "Tess"));
    // Inside the corners of an oval, outside a loop that hugs the three.
    rows.extend(node(30., 60., "Mei"));
    let s = scene(&rows);
    for line in [
        "ring Raj + Omar + Tess",
        "ring b1, b2, b3",
        "ring b1 b2 b3",
        "ring b1+b2+b3",
    ] {
        let plan = s.plan(&command(line)).unwrap();
        assert!(plan.around.is_none() && plan.marks.len() == 1 && plan.caught.holds.is_empty());
        let points = by_agent(&plan.marks[0], "#2068D6")["points"].clone();
        let points: Vec<Point> = list(&points)
            .iter()
            .map(|p| [p[0].as_f64().unwrap(), p[1].as_f64().unwrap()])
            .collect();
        assert!((8..=128).contains(&points.len()), "{}", points.len());
        for inside in [[370., 88.], [170., 328.], [570., 328.]] {
            assert!(surrounds(&points, inside), "{line} {inside:?}");
        }
        assert!(!surrounds(&points, [100., 88.]), "{line}");
    }
    assert!(s.plan(&command("ring Raj + Nobody")).is_err());
    assert!(s.plan(&command("ring Nobody")).is_err());
    assert!(s.plan(&command("ring Raj")).unwrap().around.is_some());
}

#[test]
fn a_group_ring_never_claims_something_nobody_named() {
    let mut rows = node(60., 60., "Ann").to_vec();
    rows.extend(node(300., 60., "Bob"));
    rows.extend(node(540., 60., "Cal"));
    let s = scene(&rows);
    let refused = s.plan(&command("ring Ann + Cal")).err().unwrap();
    assert!(refused.contains("Bob"), "{refused}");
    assert!(s.plan(&command("ring Ann + Bob + Cal")).is_ok());
    // One that the line would only cut through counts too.
    let mut rows = node(60., 60., "Ann").to_vec();
    rows.extend(node(60., 400., "Bob"));
    rows.extend(node(600., 400., "Cat"));
    rows.extend(node(330., 170., "Dan"));
    let refused = scene(&rows).plan(&command("ring Ann + Bob + Cat")).err();
    assert!(refused.is_some_and(|e| e.contains("Dan")));
    // A box that holds them all is where they are.
    let mut rows = vec![row("box", &[[20., 20.], [760., 300.]])];
    rows.extend(node(60., 80., "Ann"));
    rows.extend(node(300., 80., "Bob"));
    assert!(scene(&rows).plan(&command("ring Ann + Bob")).is_ok());
    // Handwriting in between may be a stray mark, so it is drawn and reported.
    let mut rows = vec![text(60., 60., "Ann"), text(400., 60., "Cal")];
    rows.extend(letters(230., 62., 3));
    let plan = scene(&rows).plan(&command("ring Ann + Cal")).unwrap();
    assert_eq!(plan.caught.holds.len(), 1);
}

#[test]
fn a_group_ring_around_notes_reads_back_as_a_ring() {
    let mut rows = vec![
        text(100., 100., "first note"),
        text(100., 140., "second note"),
    ];
    let plan = scene(&rows)
        .plan(&command("ring first note + second note"))
        .unwrap();
    for color in ["#2068D6", "#D04535", "#20242A"] {
        rows.truncate(2);
        rows.push(by_agent(&plan.marks[0], color));
        // At any zoom the person looks at it later.
        let far = Scene::new(&rows, &canvas(0.5)).unwrap().map();
        assert!(far.get("boxes").is_none(), "{color}");
        let map = scene(&rows).map();
        assert!(map.get("boxes").is_none(), "{color} {map}");
        assert_eq!(list(&map["notes"]).len(), 2);
        assert_eq!(list(&map["rings"][0]["around"]).len(), 2);
    }
}

#[test]
fn a_long_diagonal_group_ring_reads_back_as_a_ring() {
    for (x, y) in [(460., 380.), (700., 470.), (60., 470.), (800., 60.)] {
        let mut rows = node(40., 40., "Ann").to_vec();
        rows.extend(node(x, y, "Bob"));
        let plan = scene(&rows).plan(&command("ring Ann + Bob")).unwrap();
        rows.push(by_agent(&plan.marks[0], "#2068D6"));
        for zoom in [0.5, 1., 2.] {
            let map = Scene::new(&rows, &canvas(zoom)).unwrap().map();
            assert_eq!(list(&map["rings"][0]["around"]).len(), 2, "{x} {y} {map}");
            assert!(map.get("unread").is_none(), "{x} {y} {map}");
        }
    }
}

#[test]
fn a_group_ring_goes_around_words_that_belong_to_the_group() {
    let clear = |rows: &[Value], order: &str, words: Rect, listed: &[&str]| {
        let plan = scene(rows).plan(&command(order)).unwrap();
        assert!(plan.caught.crosses.is_empty());
        assert_eq!(plan.caught.holds, listed);
        let line: Vec<Point> = list(&plan.marks[0]["points"])
            .iter()
            .map(|p| [p[0].as_f64().unwrap(), p[1].as_f64().unwrap()])
            .collect();
        assert!(!line.windows(2).any(|l| cuts(l[0], l[1], words)), "{order}");
        assert!(surrounds(&line, center(words)), "{order}");
    };
    // A label that is wider than its box.
    let mut rows = node(300., 60., "Ann").to_vec();
    rows.push(row("box", &[[300., 200.], [440., 256.]]));
    let mut long = text(250., 215., "x");
    long["text"] = json!("A label far too long for it");
    long["extent"] = json!([250., 215., 490., 241.]);
    rows.push(long);
    clear(&rows, "ring b1 + b2", [250., 215., 490., 241.], &[]);
    // The words on the arrow that joins them, but not those on another arrow.
    let mut rows = node(60., 200., "Ann").to_vec();
    rows.extend(node(400., 200., "Bob"));
    rows.push(row("arrow", &[[204., 228.], [394., 228.]]));
    rows.push(text(260., 190., "to do"));
    clear(
        &rows,
        "ring Ann + Bob",
        [260., 190., 260. + wide("to do"), 216.],
        &["t3 \"to do\""],
    );
    rows.pop();
    rows.push(text(260., 226., "slow call"));
    rows.remove(4);
    let refused = scene(&rows).plan(&command("ring Ann + Bob")).err().unwrap();
    assert!(refused.contains("slow call"), "{refused}");
}

fn drawn(plan: &Plan) -> Vec<Point> {
    list(&plan.marks[0]["points"])
        .iter()
        .map(|p| [p[0].as_f64().unwrap(), p[1].as_f64().unwrap()])
        .collect()
}

#[test]
fn a_ring_around_one_box_and_handwriting_moves_no_other_arrow() {
    // Dan > Cal runs through the empty corner of the ring's bounds.
    let mut rows = node(40., 40., "Ann").to_vec();
    rows.extend(node(420., 40., "Cal"));
    rows.extend(node(760., 40., "Dan"));
    rows.push(row("arrow", &[[754., 68.], [566., 68.]]));
    rows.extend(letters(700., 480., 4));
    let before = scene(&rows).map();
    let id = before["unread"][0]["id"].as_str().unwrap();
    let plan = scene(&rows)
        .plan(&command(&format!("ring Ann + {id}")))
        .unwrap();
    let mut ringed = rows.clone();
    ringed.push(by_agent(&plan.marks[0], "#2068D6"));
    for zoom in [0.5, 1., 2.] {
        let map = Scene::new(&ringed, &canvas(zoom)).unwrap().map();
        assert_eq!(map["rings"][0]["around"], json!(["b1"]), "{map}");
        for end in ["from", "to"] {
            assert_eq!(map["arrows"][0][end], before["arrows"][0][end], "{map}");
        }
    }
    // A new box goes next to Ann, not next to the far end of the ring.
    let new = scene(&ringed)
        .plan(&command("box Key | right Ann | to Ann"))
        .unwrap();
    assert!(
        new.marks[0]["x"].as_f64().unwrap() < 420.,
        "{:?}",
        new.marks[0]
    );
}

#[test]
fn a_group_ring_takes_in_only_words_on_its_arrow_and_says_so() {
    let mut rows = node(60., 200., "Ann").to_vec();
    rows.extend(node(400., 200., "Bob"));
    rows.push(row("arrow", &[[204., 228.], [394., 228.]]));
    let bare = drawn(&scene(&rows).plan(&command("ring Ann + Bob")).unwrap());
    // Under the arrow: in, and listed. Farther down, the ring stays as it was.
    for (y, holds) in [
        (236., vec!["t3 \"ask Kim\""]),
        (275., vec![]),
        (290., vec![]),
    ] {
        let mut rows = rows.clone();
        rows.push(text(260., y, "ask Kim"));
        let s = scene(&rows);
        let plan = s.plan(&command("ring Ann + Bob")).unwrap();
        assert_eq!(plan.caught.holds, holds, "{y}");
        assert!(!holds.is_empty() || drawn(&plan) == bare, "{y}");
        // Nothing to say about words that were named.
        let named = s.plan(&command("ring Ann + Bob + t3")).unwrap();
        assert!(named.caught.holds.is_empty(), "{y}");
    }
    // The title of a box around them all stays out, even close to the arrow.
    let mut rows = vec![row("box", &[[20., 150.], [760., 400.]])];
    rows.extend(node(60., 200., "Ann"));
    rows.extend(node(400., 200., "Bob"));
    rows.push(row("arrow", &[[204., 228.], [394., 228.]]));
    rows.push(text(260., 170., "Team"));
    let plan = scene(&rows).plan(&command("ring Ann + Bob")).unwrap();
    assert_eq!(drawn(&plan), bare);
}

#[test]
fn a_ring_lists_handwriting_inside_an_older_ring_of_the_same_color() {
    let mut rows = node(60., 60., "Ann").to_vec();
    rows.extend(node(640., 60., "Cal"));
    for mut stroke in [letters(300., 70., 3), letters(400., 70., 3)].concat() {
        stroke["color"] = json!("#2068D6");
        rows.push(stroke);
    }
    let map = scene(&rows).map();
    let ids: Vec<_> = list(&map["unread"])
        .iter()
        .map(|p| p["id"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(ids.len(), 2, "{map}");
    let plan = scene(&rows)
        .plan(&command(&format!("ring {}", ids.join(" + "))))
        .unwrap();
    rows.push(by_agent(&plan.marks[0], "#2068D6"));
    let plan = scene(&rows).plan(&command("ring Ann + Cal")).unwrap();
    assert_eq!(plan.caught.holds, ids);
}

#[test]
fn a_note_between_them_is_not_the_title_of_the_box_around_them() {
    let mut rows = vec![row("box", &[[20., 20.], [760., 300.]])];
    rows.extend(node(60., 40., "Ann"));
    rows.push(text(240., 50., "slow call"));
    rows.extend(node(400., 40., "Bob"));
    let refused = scene(&rows).plan(&command("ring Ann + Bob")).err().unwrap();
    assert!(refused.contains("slow call"), "{refused}");
    // A long refusal stops at eight.
    let mut rows = node(20., 20., "Ann").to_vec();
    for i in 0..12 {
        let (x, y) = (200. + 160. * f64::from(i % 4), 20. + 90. * f64::from(i / 4));
        rows.extend(node(x, y, &format!("N{i}")));
    }
    rows.extend(node(840., 400., "Bob"));
    rows.extend(node(20., 400., "Cal"));
    rows.extend(node(840., 20., "Dee"));
    let refused = scene(&rows)
        .plan(&command("ring Ann + Bob + Cal + Dee"))
        .err()
        .unwrap();
    assert!(refused.contains("and 4 more"), "{refused}");
}

#[test]
fn an_outline_an_agent_drew_is_still_a_box() {
    // Around handwriting, with an arrow to it, as on boards from before.
    let side = |a: Point, b: Point| {
        (0..12).map(move |i| {
            let t = f64::from(i) / 12.;
            [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
        })
    };
    let c = [
        [380., 80.],
        [560., 80.],
        [560., 150.],
        [380., 150.],
        [380., 80.],
    ];
    let line: Vec<Point> = c
        .windows(2)
        .flat_map(|w| side(w[0], w[1]))
        .chain([c[4]])
        .collect();
    // One with corners as round as those of a group ring, in larger steps.
    let mut round = vec![];
    for (k, at) in [[548., 92.], [548., 138.], [392., 138.], [392., 92.]]
        .iter()
        .enumerate()
    {
        for i in 0..5 {
            let turn = (f64::from(i) / 4. + k as f64 - 1.) * std::f64::consts::FRAC_PI_2;
            round.push([at[0] + 12. * turn.cos(), at[1] + 12. * turn.sin()]);
        }
    }
    round.push(round[0]);
    for line in [line, round] {
        for color in ["#2068D6", "#20242A"] {
            let mut rows = node(60., 88., "Ann").to_vec();
            rows.extend(letters(420., 100., 6));
            let mut outline = row("pen", &line);
            outline["source"] = json!("agent");
            outline["color"] = json!(color);
            rows.push(outline);
            rows.push(row("arrow", &[[204., 116.], [374., 116.]]));
            let map = scene(&rows).map();
            assert_eq!(list(&map["boxes"]).len(), 2, "{color} {map}");
            assert_eq!(map["arrows"][0]["to"], map["boxes"][1]["id"], "{color}");
        }
    }
}

#[test]
fn a_plus_in_a_label_does_not_split_it() {
    let mut rows = node(60., 60., "C++").to_vec();
    rows.extend(node(60., 160., "Java"));
    rows.extend(node(700., 60., "C"));
    let s = scene(&rows);
    let plan = s.plan(&command("ring C++ + Java")).unwrap();
    let r = plan.marks[0]["points"][0][0].as_f64().unwrap();
    assert!(r < 300.);
    assert_eq!(several("C++ + Java"), ["C++", "Java"]);
    assert_eq!(several("\"a + b\" + c"), ["\"a + b\"", "c"]);
}

#[test]
fn an_arrow_by_points_can_carry_words_at_its_tail() {
    let order = Order::Labeled {
        line: [[610., 238.], [610., 283.]],
        words: "review".into(),
    };
    let plan = scene(&board()).plan(&order).unwrap();
    assert_eq!(plan.marks[0]["kind"], "arrow");
    assert_eq!(plan.marks[1]["text"], "review");
    assert!(plan.marks[1]["y"].as_f64().unwrap() < 238.);
}
