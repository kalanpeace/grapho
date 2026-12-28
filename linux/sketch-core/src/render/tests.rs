//! Synthetic tests. No window, display server, device, filesystem or service.
use super::*;

fn surface(w: i32, h: i32) -> Context {
    Context::new(&ImageSurface::create(Format::ARgb32, w, h).unwrap()).unwrap()
}
fn window(screen: bool) -> (Canvas, Context) {
    let mut c = Canvas::new(true);
    let ctx = surface(1100, 700);
    if screen {
        c.action("screen", 0);
    }
    c.draw(&ctx, 1100, 700, 300);
    assert!(c.message.is_empty(), "{}", c.message);
    (c, ctx)
}

#[test]
fn input_creates_one_mark() {
    let (mut c, _) = window(false);
    c.press(100., 100., 1, 400);
    c.motion(150., 120., 420);
    let (_, _, w, h) = c.take_damage().unwrap();
    assert!(w > 0 && w < 120 && h > 0 && h < 100);
    c.release(160., 130., 1, 450);
    let events = c.take_events();
    assert_eq!(events.len(), 1);
    assert_eq!(
        events[0]["points"],
        json!([[86, 86, 400], [136, 106, 420], [146, 116, 450]])
    );
}

fn pixels(image: &ImageSurface) -> Vec<u8> {
    let mut out = Vec::new();
    image.with_data(|data| out.extend_from_slice(data)).unwrap();
    out
}
fn digest(image: &ImageSurface) -> String {
    use cairo::glib::{Checksum, ChecksumType};
    let mut sha = Checksum::new(ChecksumType::Sha256).unwrap();
    image.with_data(|data| sha.update(data)).unwrap();
    sha.string().unwrap()
}
fn path(c: &mut Canvas, points: &[(i32, i32)], shift: bool) {
    let (x, y) = points[0];
    c.press_shift(x as f64, y as f64, 1, shift, 500);
    for (i, &(x, y)) in points[1..points.len() - 1].iter().enumerate() {
        c.motion(x as f64, y as f64, 501 + i as i64);
    }
    let (x, y) = points[points.len() - 1];
    c.release(x as f64, y as f64, 1, 500 + points.len() as i64);
}

#[test]
fn assisted_box_is_one_edit_and_keeps_freehand_samples() {
    let (mut c, ctx) = window(false);
    let points = [(105, 100), (247, 104), (245, 220), (100, 213), (103, 102)];
    path(&mut c, &points, false);
    c.draw(&ctx, 1100, 700, 520);
    path(&mut c, &points, true);
    let marks = c.take_events();
    assert_eq!(marks[0]["tool"], "box");
    assert_eq!(marks[0]["assisted"], true);
    assert_eq!(marks[0]["raw_points"], marks[1]["points"]);
    assert_eq!(marks[0]["points"], json!([[86, 86, 500], [233, 206, 505]]));
    assert_eq!(marks[1]["tool"], "pen");
    c.press(100., 100., 3, 550);
    assert_eq!(c.paper.visible.len(), 1);
    assert_eq!(c.paper.visible[0].id, "b1");
    c.key("z", true, false, 560);
    assert!(c.paper.index.bounds().is_none());
    c.key("Z", true, true, 570);
    c.key("y", true, false, 580);
    assert_eq!(c.paper.visible[1].id, "p1");
    c.action("clear", 590);
    c.action("redo", 600);
    assert!(c.paper.visible.is_empty());
}

#[test]
fn open_round_crossed_retraced_and_small_shapes_stay_freehand() {
    let mut c = Canvas::new(true);
    for pts in [
        vec![(100, 100), (200, 100), (200, 200), (100, 200), (100, 150)],
        vec![(100, 100), (200, 200), (100, 200), (200, 100), (100, 100)],
        vec![
            (100, 100),
            (200, 100),
            (200, 200),
            (100, 200),
            (100, 100),
            (200, 100),
            (200, 200),
            (100, 200),
            (100, 100),
        ],
        vec![(100, 100), (120, 100), (120, 120), (100, 120), (100, 100)],
        (0..=256)
            .map(|i| {
                let t = i as f64 * std::f64::consts::TAU / 256.;
                (
                    (150. + 50. * t.cos()).round() as i32,
                    (150. + 50. * t.sin()).round() as i32,
                )
            })
            .collect(),
    ] {
        path(&mut c, &pts, false);
    }
    assert_eq!(c.paper.visible.len(), 5);
    assert!(c.paper.visible.iter().all(|m| m.tool == Tool::Pen));
}

#[test]
fn draft_text_is_private_until_commit_and_uses_anchor_time() {
    let mut c = Canvas::new(true);
    c.key("t", false, false, 0);
    c.press(200., 200., 1, 20);
    c.paste("private");
    c.key("z", true, false, 30);
    c.press(200., 200., 1, 50);
    c.key("H", false, true, 60);
    c.key("i", false, false, 70);
    c.key("Return", false, true, 80);
    c.paste("there\r\0");
    c.key("BackSpace", false, false, 90);
    assert!(c.take_events().is_empty());
    assert!(c.typing());
    assert!(!c.animating(700));
    c.key("Return", false, false, 800);
    let events = c.take_events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["text"], "Hi\nther");
    assert_eq!(events[0]["ms"], 800);
    assert_eq!(events[0]["points"][0][2], 50);
    let [a, b, u, v] = c.paper.visible[0].extent;
    assert!(u > a && v - b > 22);
    c.press(100., 150., 1, 820);
    c.key("Escape", false, false, 850);
    assert!(c.take_events().is_empty());
    assert!(!c.screen());
}

#[test]
fn app_click_through_and_return_keep_paper_and_clear_old_overlay() {
    let (mut c, ctx) = window(false);
    path(&mut c, &[(40, 50), (70, 60)], false);
    let preview_before = preview(&c.events).unwrap();
    c.key("s", false, false, 600);
    c.draw(&ctx, 1100, 700, 900);
    assert!(c.screen());
    c.press(100., 100., 1, 950);
    for x in 101..=360 {
        c.motion(x as f64, 100., 950 + x);
    }
    let sample = |c: &Canvas| {
        let image = &c.cache.as_ref().unwrap().image;
        let i = 100 * image.stride() as usize + 220 * 4;
        let mut px = pixels(image)[i..i + 4].to_vec();
        px.sort_unstable();
        px
    };
    assert_eq!(sample(&c), vec![29, 29, 31, 255]);
    c.key("t", false, false, 1400);
    c.invalidate();
    c.draw(&ctx, 1100, 700, 1410);
    assert_eq!(sample(&c), vec![29, 29, 31, 255]);
    assert_eq!(c.paper.visible[0].color, c.overlay.visible[0].color);
    let (x, y, _, _) = c.toolbar();
    c.press((x + 32) as f64, (y + 292) as f64, 1, 1500);
    assert!(c.passthrough());
    assert_eq!(c.events.last().unwrap()["reason"], "interact");
    assert!(c.overlay.visible.is_empty());
    let n = c.events.len();
    c.press(180., 120., 1, 1550);
    c.release(250., 165., 1, 1620);
    c.scroll(0., 1., false, 100., 120., 1630);
    assert_eq!(c.events.len(), n);
    c.press((x + 32) as f64, (y + 92) as f64, 1, 1700);
    assert!(!c.passthrough());
    c.key("Escape", false, false, 1800);
    assert!(!c.screen());
    assert_eq!(c.events.last().unwrap()["reason"], "screen_closed");
    assert_eq!(preview(&c.events).unwrap(), preview_before);
    assert!(preview(&c.events[1..]).is_err());
    assert_eq!(c.paper.visible.len(), 1);
}

#[test]
fn explicit_actions_only_and_scaled_controls() {
    let (mut c, ctx) = window(false);
    c.set_screen_available(false);
    c.action("offer", 310);
    c.key("s", false, false, 340);
    assert!(!c.screen() && !c.toast_visible(350));
    c.set_screen_available(true);
    c.action("offer", 400);
    c.draw(&ctx, 1100, 700, 700);
    assert!(!c.screen() && c.toast_visible(700));
    let b = c.buttons.iter().find(|(k, _)| *k == "screen").unwrap().1;
    c.press(b[0] + 5., b[1] + 5., 1, 701);
    assert!(c.screen());
    c.action("back", 710);
    c.action("offer", 800);
    assert!(!c.toast_visible(900));
    c.resize(320, 300, 950);
    let (x, y, w, _) = c.toolbar();
    c.press(x as f64 + w as f64 / 2., y as f64 + 32. * c.scale(), 1, 960);
    assert_eq!(c.toolbar().0, 14);
    c.press(3., 100., 1, 1000);
    assert_eq!(c.take_actions(), ["drag"]);
    c.action("finish", 1050);
    assert_eq!(c.take_actions(), ["finish"]);
}

#[test]
fn zoom_anchor_pan_clamping_and_debounced_view_targets() {
    let (mut c, _) = window(false);
    for i in 0..8 {
        path(&mut c, &[(120 + i, 230), (240 + i, 260)], false);
    }
    c.take_events();
    c.scroll(0., -1., true, 175., 230., 600);
    assert_eq!(c.point(175., 230., 600), [161, 216, 600]);
    c.press(120., 100., 2, 620);
    c.motion(180., 200., 660);
    c.tick(770);
    assert!(c.take_events().is_empty());
    c.release(190., 240., 2, 800);
    assert_eq!(c.point(245., 370., 801), [161, 216, 801]);
    c.tick(850);
    assert!(c.take_events().is_empty());
    c.tick(901);
    c.tick(1150);
    let events = c.take_events();
    assert_eq!(events.len(), 1);
    assert_eq!(
        events[0]["in_view"],
        json!(["p8", "p7", "p6", "p5", "p4", "p3"])
    );
    c.action("hand", 1160);
    path(&mut c, &[(120, 140), (130, 190)], false);
    assert_eq!(c.paper.visible.len(), 8);
    c.action("pen", 1200);
    c.press(180., 160., 1, 1210);
    c.release(-50., 3000., 1, 1220);
    let last = c.paper.visible.last().unwrap();
    assert_eq!(*last.points.last().unwrap(), c.point(14., 686., 1220));
}

#[test]
fn integer_scroll_cache_and_full_render_agree_even_when_input_precedes_redraw() {
    let (mut c, ctx) = window(false);
    c.action("box", 350);
    path(&mut c, &[(42, 102), (260, 200)], false);
    for (dx, dy) in [(0.25, 0.25); 4]
        .into_iter()
        .chain([(51., 85.), (-150., -190.), (180., 0.)])
    {
        c.shift_view(dx, dy, 550);
        c.draw(&ctx, 1100, 700, 560);
    }
    assert_eq!(c.view, [82., -104., 1.]);
    let saved = digest(&c.cache.as_ref().unwrap().image);
    c.invalidate();
    c.draw(&ctx, 1100, 700, 580);
    assert_eq!(saved, digest(&c.cache.as_ref().unwrap().image));
    c.shift_view(0., 100., 600);
    path(&mut c, &[(400, 160), (490, 220)], false);
    c.draw(&ctx, 1100, 700, 620);
    let after = digest(&c.cache.as_ref().unwrap().image);
    c.invalidate();
    c.draw(&ctx, 1100, 700, 640);
    assert_eq!(after, digest(&c.cache.as_ref().unwrap().image));
    assert_ne!(saved, after);
}

#[test]
fn viewport_clipping_one_corner_cannot_change_pixels_at_the_opposite_corner() {
    // Frame 4 of the spread lattice. Clipping the left edge changed five
    // channels by one near world x=50 in an otherwise identical redraw.
    let mut c = Canvas::new(true);
    let ctx = surface(1440, 900);
    let mut m = Mark::begin([1, 539, 10], Tool::Box, 2, 0x27776a);
    m.append([50, 588, 11]);
    c.paper.add(m, &mut c.counts);
    c.draw(&ctx, 1440, 900, 9000);
    for i in 0..5 {
        c.shift_view(if i % 3 == 1 { 5. } else { 0. }, 12., 9010 + i);
        c.draw(&ctx, 1440, 900, 9010 + i);
    }
    let shifted = digest(&c.cache.as_ref().unwrap().image);
    assert_eq!(c.view, [10., 60., 1.]);
    c.invalidate();
    c.draw(&ctx, 1440, 900, 9100);
    assert_eq!(shifted, digest(&c.cache.as_ref().unwrap().image));
}

#[test]
fn resume_fits_all_paper_even_beyond_original_bounds_and_never_opens_overlay() {
    let (mut c, _) = window(false);
    c.action("box", 350);
    for (dx, dy) in [(0., 0.), (10000., -8000.), (-3500., 28000.)] {
        c.shift_view(dx, dy, 375);
        path(&mut c, &[(78, 85), (300, 400)], false);
    }
    c.action("screen", 600);
    path(&mut c, &[(60, 70), (240, 265)], false);
    let mut next = Canvas::new(true);
    next.restore(&c.take_events());
    assert!(next.take_events().is_empty() && !next.screen());
    assert_eq!(next.paper.visible.len(), 3);
    let [x, y, z] = next.view;
    let (w, h) = next.paper_size();
    for m in &next.paper.visible {
        for [a, b, _] in &m.points {
            assert!((0.0..w as f64).contains(&((*a as f64 - x) * z)));
            assert!((0.0..h as f64).contains(&((*b as f64 - y) * z)));
        }
    }
}

#[test]
fn viewport_preview_and_saved_checkpoint_have_distinct_extents() {
    let events = vec![
        json!({"action":"draw","surface":"sketch","tool":"box","points":[[50,60,0],[125,200,1]],"width":4,"color":"#1d1d1f"}),
        json!({"action":"view","surface":"sketch","size":[1000,500],"view":[1000,0,1]}),
        json!({"action":"draw","surface":"screen","tool":"text","points":[[50,60,2]],"text":"hidden"}),
    ];
    let p = preview(&events).unwrap();
    let (full, view) = checkpoint(&events, 1000, 500).unwrap();
    let dimensions = |data: &[u8]| {
        let im = ImageSurface::create_from_png(&mut &data[..]).unwrap();
        (im.width(), im.height())
    };
    assert_eq!(dimensions(&p), (960, 480));
    assert_eq!(dimensions(&full), (1000, 500));
    assert_eq!(view, json!(HOME));
    assert_ne!(p, full);
    assert_eq!(preview(&events[..2]).unwrap(), p);
}

// Manual, CPU-only comparisons. Keep input timing separate from session IO,
// compositor scheduling, display refresh, and speech recognition latency.
// cargo test --release --bin voice-sketch render::tests::bench -- --ignored --nocapture --test-threads=1
use std::time::Instant;
fn stats(ns: &[u128]) -> Value {
    let mut v = ns.to_vec();
    v.sort_unstable();
    let n = v.len();
    json!({"n":n,
        "median_us":(v[(n-1)/2]+v[n/2]) as f64/2000.,
        "p95_us":v[(95*n-1)/100] as f64/1000.,
        "p99_us":v[(99*n-1)/100] as f64/1000.,
        "max_us":v[n-1] as f64/1000.})
}

#[test]
#[ignore = "synthetic pen input and redraw benchmark"]
fn bench_pen() {
    // Same 500 x 81 samples, window and cache as benchmarks/sketch_input.py.
    // Reference hashes from the Python run of sketch_linux_pairs.py, 3e55ed5.
    for (screen, expected) in [
        (
            false,
            "81dd279e155c9f8d499a6ff4e9bd017cfcd28580e966d618d48e662ccac205de",
        ),
        (
            true,
            "49ff5bcbd6c3724e4c62d671080dcc2450f0349ab11e14feab8c9b7ba82b6544",
        ),
    ] {
        let ctx = surface(1900, 1050);
        let mut c = Canvas::new(true);
        if screen {
            c.action("screen", 0);
        }
        let start = Instant::now();
        c.draw(&ctx, 1900, 1050, 9000);
        let first = start.elapsed().as_nanos();
        let mut press = Vec::with_capacity(500);
        let mut motion = Vec::with_capacity(40000);
        let mut release = Vec::with_capacity(500);
        for i in 0..500 {
            let x = (70 + i % 20 * 83) as f64;
            let y = (50 + i / 20 * 37) as f64;
            let ms = 9010 + 100 * i;
            let t = Instant::now();
            c.press(x, y, 1, ms);
            press.push(t.elapsed().as_nanos());
            for j in 1..=80 {
                let t = Instant::now();
                c.motion(x + j as f64, y + (j % 23) as f64, ms + j);
                motion.push(t.elapsed().as_nanos());
            }
            let t = Instant::now();
            c.release(x + 80., y + 11., 1, ms + 81);
            release.push(t.elapsed().as_nanos());
        }
        assert_eq!(c.events.len(), 500);
        let pad = if screen { 0 } else { 14 };
        for (i, row) in c.events.iter().enumerate() {
            let i = i as i64;
            let x = 70 + i % 20 * 83 - pad;
            let y = 50 + i / 20 * 37 - pad;
            let ms = 9010 + 100 * i;
            assert_eq!(row["tool"], "pen");
            assert_eq!(row["ms"], ms + 81);
            assert_eq!(row["points"].as_array().unwrap().len(), 81);
            for j in 0..=80 {
                assert_eq!(
                    row["points"][j as usize],
                    json!([x + j, y + j % 23, ms + j])
                );
            }
        }
        let pixels = digest(&c.cache.as_ref().unwrap().image);
        println!(
            "{}",
            json!({"canvas":c.surface(),"first_draw_us":first as f64/1000.,
            "marks":c.events.len(),"samples":40500,"cache_sha256":pixels,
            "press":stats(&press),"motion":stats(&motion),"release_excluding_io":stats(&release)})
        );
        if cfg!(target_endian = "little") {
            assert_eq!(pixels, expected);
        }
        if screen {
            continue;
        }
        let mut redraw = Vec::new();
        let mut pan = Vec::new();
        for (moving, store) in [(false, &mut redraw), (true, &mut pan)] {
            for i in 0..65 {
                if moving {
                    c.shift_view(0., if i % 2 == 0 { -10. } else { 10. }, 60000 + i);
                }
                let t = Instant::now();
                c.draw(&ctx, 1900, 1050, 60000 + i);
                let dt = t.elapsed().as_nanos();
                if i >= 5 {
                    store.push(dt);
                }
            }
        }
        let mut undo = Vec::new();
        for i in 0..40 {
            let t = Instant::now();
            c.action("undo", 61000 + i);
            undo.push(t.elapsed().as_nanos());
        }
        assert_eq!(c.paper.visible.len(), 460);
        println!(
            "{}",
            json!({"canvas":"sketch","cached_full_redraw":stats(&redraw),
            "pan_across_ink":stats(&pan),"undo_excluding_io":stats(&undo)})
        );
    }
}

#[test]
#[ignore = "paired synthetic panning benchmark"]
fn bench_pan() {
    // Same viewport, paths, spans and mark counts as sketch_linux_pan.py.
    // Use a deterministic staggered lattice, avoiding a runtime PRNG dependency.
    // Each pair compares a cold cache with an integer shift on the same board.
    for span in [48000_i64, 4400] {
        let mut c = Canvas::new(true);
        for i in 0..100000_i64 {
            let row = i / 320;
            let col = i % 320;
            let x = col * span / 320 - span / 2 + (row * 13) % 11;
            let y = row * span / 313 - span / 2 + (col * 17) % 13;
            let mut m = Mark::begin([x, y, 2 * i], Tool::Box, 2, 0x27776a);
            m.append([x + 15 + (i * 29) % 106, y + 12 + (i * 23) % 49, 2 * i + 1]);
            c.paper.add(m, &mut c.counts);
        }
        let ctx = surface(1440, 900);
        c.draw(&ctx, 1440, 900, 9000);
        let mut incremental = Vec::new();
        let mut full = Vec::new();
        let mut min_visible = usize::MAX;
        let mut max_visible = 0;
        let mut hashes = Vec::new();
        for i in 0..64 {
            let dx = if i % 3 == 1 { 5. } else { 0. };
            let dy = if i % 32 < 16 { 12. } else { -12. };
            let initial = c.view;
            let mut reused = c.cache.take();
            let mut checks = [String::new(), String::new()];
            for warm in [i % 2 == 0, i % 2 != 0] {
                c.cache = if warm { reused.take() } else { None };
                c.view = initial;
                let t = Instant::now();
                c.shift_view(dx, dy, 9100 + i);
                c.draw(&ctx, 1440, 900, 9100 + i);
                let dt = t.elapsed().as_nanos();
                if i >= 4 {
                    if warm {
                        incremental.push(dt);
                    } else {
                        full.push(dt);
                    }
                }
                checks[warm as usize] = digest(&c.cache.as_ref().unwrap().image);
            }
            assert_eq!(checks[0], checks[1], "span {span} frame {i}");
            hashes.push(checks[0].clone());
            let [x, y, _] = c.view;
            let (w, h) = c.paper_size();
            let n = c
                .paper
                .index
                .positions(
                    [x - 24., y - 24., x + w as f64 + 24., y + h as f64 + 24.],
                    false,
                    100000,
                )
                .len();
            min_visible = min_visible.min(n);
            max_visible = max_visible.max(n);
        }
        let mut sha = cairo::glib::Checksum::new(cairo::glib::ChecksumType::Sha256).unwrap();
        sha.update(hashes.join("").as_bytes());
        let before = stats(&full);
        let after = stats(&incremental);
        println!(
            "{}",
            json!({"canvas":"pan","span":span,"marks":100000,
            "visible_min":min_visible,"visible_max":max_visible,
            "frames_verified":hashes.len(),"cache_hashes_sha256":sha.string().unwrap(),
            "full":before,"incremental":after,
            "ratio":before["median_us"].as_f64().unwrap()/after["median_us"].as_f64().unwrap()})
        );
    }
}
