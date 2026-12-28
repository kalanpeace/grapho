use super::{fit_view, main_view, paper, preview};
use png::{BitDepth, ColorType, Decoder};
use serde_json::{json, Value};
use std::io::Cursor;

#[test]
fn natural_ink_preserves_width_and_falls_back_for_bad_metadata() {
    use base64::{engine::general_purpose::STANDARD, Engine};
    let mut ink = json!({"tool":"pen","points":[[9,15],[39,15],[63,15]],"width":12,"smooth":true,"color":"#20242A"});
    let draw = |s: &Value| paper(std::slice::from_ref(s), (76, 30), Some([0., 0., 1.])).unwrap();
    let original = draw(&ink);
    for bad in [
        String::from("xxxxxx"),
        STANDARD.encode([100, 100]),
        STANDARD.encode([100, 255, 0]),
    ] {
        ink["nib"] = json!(bad);
        assert_eq!(draw(&ink), original);
    }
    ink["nib"] = json!(STANDARD.encode([144, 100, 80]));
    let data = draw(&ink);
    assert_ne!(data, original);
    let mut reader = Decoder::new(Cursor::new(data)).read_info().unwrap();
    let mut rgb = vec![0; reader.output_buffer_size().unwrap()];
    reader.next_frame(&mut rgb).unwrap();
    let weight = |x: usize| (0..30).filter(|y| rgb[(y * 76 + x) * 3] < 128).count();
    assert!(weight(10) >= weight(62) + 3 && weight(62) >= 6);
}

#[test]
fn fit_centers_ink_and_never_magnifies() {
    assert_eq!(fit_view(&[] as &[Value], (200, 100)).unwrap(), [0., 0., 1.]);
    let point = json!({"points":[[-15,20,1]]});
    assert_eq!(fit_view(&[point], (200, 100)).unwrap(), [-115., -30., 1.]);
    let strokes = [
        json!({"extent":[-100, 0, 0, 40]}),
        json!({"points":[[100,100], [200,10], [50,20]]}),
    ];
    assert_eq!(fit_view(&strokes, (200, 100)).unwrap(), [-150., -50., 0.5]);
}

#[test]
fn a_far_mark_does_not_shrink_the_main_drawing() {
    let mark = |x: i32, y: i32| json!({"points":[[x,y],[x+100,y+60]]});
    let size = (1600, 1000);
    let mut marks: Vec<_> = (0..12)
        .map(|i| mark(150 * (i % 4), 100 * (i / 4)))
        .collect();
    let main = fit_view(&marks, size).unwrap();
    assert_eq!(main_view(&marks, size).unwrap(), None);
    // Far below, then far to the right as well.
    marks.push(mark(200, 6000));
    assert_eq!(main_view(&marks, size).unwrap(), Some(main));
    marks.push(mark(9000, 100));
    assert_eq!(main_view(&marks, size).unwrap(), Some(main));
    let few = [mark(0, 0), mark(0, 200), mark(0, 7000)];
    assert!(main_view(&few, size).unwrap().is_some());
    // Two real groups are one drawing, however far apart they are.
    let two: Vec<_> = (0..12)
        .map(|i| mark(150 * (i % 4), 6000 * (i % 2)))
        .collect();
    assert_eq!(main_view(&two, size).unwrap(), None);
    // A gap that costs little is left alone.
    let mut near: Vec<_> = (0..12).map(|i| mark(220 * i, 0)).collect();
    near.push(mark(3400, 0));
    assert_eq!(main_view(&near, size).unwrap(), None);
    assert_eq!(main_view(&[] as &[Value], size).unwrap(), None);
}

#[test]
fn opaque_grid_and_single_sample_use_rgb_order() {
    let dots = [json!({"tool":"pen","points":[[20,20,3]],"color":"#DB4720","width":4})];
    let data = paper(&dots, (41, 33), Some([0., 0., 1.])).unwrap();
    let mut reader = Decoder::new(Cursor::new(data)).read_info().unwrap();
    let mut rgb = vec![0; reader.output_buffer_size().unwrap()];
    let output = reader.next_frame(&mut rgb).unwrap();
    assert_eq!((output.width, output.height), (41, 33));
    assert_eq!(
        (output.color_type, output.bit_depth),
        (ColorType::Rgb, BitDepth::Eight)
    );
    let pixel = |x: usize, y: usize| &rgb[(y * 41 + x) * 3..][..3];
    assert_eq!(pixel(0, 0), [253; 3]);
    assert_eq!(pixel(20, 20), [0xdb, 0x47, 0x20]);
    assert_ne!(pixel(11, 11), pixel(0, 0));
    assert_eq!(pixel(11, 11), pixel(33, 11));
}

#[test]
fn preview_respects_pan_zoom_and_aspect_ratio() {
    let viewport = json!({"size":[1200,600], "view":[-50,40,2]});
    let strokes = [json!({"tool":"arrow","points":[[2,81],[25,90]],"color":"#123456","width":3})];
    assert_eq!(
        preview(&strokes, Some(&viewport)).unwrap(),
        paper(&strokes, (1200, 600), Some([-50., 40., 2.])).unwrap()
    );
    let large = json!({"size":[2800,1000], "view":[0,0,1]});
    assert_eq!(
        preview(&strokes, Some(&large)).unwrap(),
        paper(&strokes, (1400, 500), Some([0., 0., 0.5])).unwrap()
    );
}

#[test]
fn invalid_ink_and_screen_marks_do_not_render() {
    for stroke in [
        json!({"tool":"pen","points":[],"color":"#333333"}),
        json!({"tool":"text","text":"bad\0label","points":[[2,2]],"color":"#123456"}),
        json!({"tool":"pen","surface":"screen","points":[[2,2]],"color":"#123456"}),
    ] {
        assert!(paper(&[stroke], (64, 64), None).is_err());
    }
}

#[test]
fn highlighter_is_see_through_and_never_fades_later_ink() {
    let dot = json!({"tool":"pen","points":[[10,15,0]],"width":12,"marker":true,"color":"#000000"});
    let line = json!({"tool":"pen","points":[[40,15,0],[60,15,1]],"width":12,"color":"#000000"});
    let data = paper(&[dot, line], (76, 30), Some([0., 0., 1.])).unwrap();
    let mut reader = Decoder::new(Cursor::new(data)).read_info().unwrap();
    let mut rgb = vec![0; reader.output_buffer_size().unwrap()];
    reader.next_frame(&mut rgb).unwrap();
    let at = |x: usize| rgb[(15 * 76 + x) * 3];
    assert!((120..190).contains(&at(10)) && at(50) < 8);
}
