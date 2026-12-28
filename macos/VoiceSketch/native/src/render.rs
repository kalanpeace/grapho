//! Opaque paper images from the visible sketch strokes. No desktop or video input.
use anyhow::{ensure, Context as _, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use core_graphics::{
    base::kCGImageAlphaNoneSkipLast,
    color_space::CGColorSpace,
    context::{CGContext, CGLineCap, CGLineJoin, CGPathDrawingMode},
    geometry::{CGAffineTransform, CGPoint, CGRect, CGSize},
};
use png::{BitDepth, ColorType, DeflateCompression, Encoder, Filter};
use serde_json::Value;
use std::borrow::Borrow;

// Points may carry a third component for sample time. Draw only their x and y.
fn numbers<const N: usize>(value: &Value) -> Result<[f64; N]> {
    let mut result = [0.; N];
    for (i, n) in result.iter_mut().enumerate() {
        *n = value[i].as_f64().context("Invalid paper coordinates")?;
    }
    Ok(result)
}

fn points(stroke: &Value) -> Result<&[Value]> {
    let points = stroke["points"]
        .as_array()
        .context("Missing stroke points")?;
    ensure!(!points.is_empty(), "Empty stroke");
    Ok(points)
}

fn bounds(stroke: &Value) -> Result<[f64; 4]> {
    if !stroke["extent"].is_null() {
        return numbers(&stroke["extent"]);
    }
    let samples = points(stroke)?;
    let [x, y] = numbers(&samples[0])?;
    let mut rect = [x, y, x, y];
    for point in &samples[1..] {
        let [x, y] = numbers(point)?;
        rect = [
            rect[0].min(x),
            rect[1].min(y),
            rect[2].max(x),
            rect[3].max(y),
        ];
    }
    Ok(rect)
}

fn fit_view(strokes: &[impl Borrow<Value>], (w, h): (u32, u32)) -> Result<[f64; 3]> {
    let Some((first, rest)) = strokes.split_first() else {
        return Ok([0., 0., 1.]);
    };
    let [mut x, mut y, mut u, mut v] = bounds(first.borrow())?;
    for stroke in rest {
        let [left, top, right, bottom] = bounds(stroke.borrow())?;
        x = x.min(left);
        y = y.min(top);
        u = u.max(right);
        v = v.max(bottom);
    }
    // Keep a 50-unit margin and never magnify a small drawing.
    let (w, h) = (w as f64, h as f64);
    let z = 1_f64.min(w / (u - x + 100.)).min(h / (v - y + 100.));
    Ok([(x + u - w / z) / 2., (y + v - h / z) / 2., z])
}

/// One stray mark far away would shrink the whole picture until nothing can be
/// read. When most marks sit together and the rest are far off, this is
/// the view of the main group. The caller must also show the whole page.
pub fn main_view(strokes: &[impl Borrow<Value>], size: (u32, u32)) -> Result<Option<[f64; 3]>> {
    const FAR: f64 = 800.;
    let boxes = strokes
        .iter()
        .map(|stroke| bounds(stroke.borrow()))
        .collect::<Result<Vec<_>>>()?;
    let mut main: Vec<usize> = (0..boxes.len()).collect();
    loop {
        let before = main.len();
        for axis in 0..2 {
            main.sort_by(|&a, &b| boxes[a][axis].total_cmp(&boxes[b][axis]));
            let mut runs: Vec<Vec<usize>> = vec![];
            let mut end = f64::INFINITY;
            for i in main {
                if runs.is_empty() || boxes[i][axis] - end > FAR {
                    runs.push(vec![]);
                    end = f64::NEG_INFINITY;
                }
                end = end.max(boxes[i][axis + 2]);
                runs.last_mut().context("Missing group")?.push(i);
            }
            main = runs.into_iter().max_by_key(Vec::len).unwrap_or_default();
        }
        if main.len() == before {
            break;
        }
    }
    if main.len() == boxes.len() || main.len() * 3 < boxes.len() * 2 {
        return Ok(None);
    }
    let group: Vec<&Value> = main.iter().map(|&i| strokes[i].borrow()).collect();
    let (near, whole) = (fit_view(&group, size)?, fit_view(strokes, size)?);
    Ok((near[2] >= whole[2] * 1.5).then_some(near))
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> CGRect {
    CGRect::new(&CGPoint::new(x, y), &CGSize::new(w, h))
}

fn color(ctx: &CGContext, rgb: u32, alpha: f64) {
    let [_, r, g, b] = rgb.to_be_bytes();
    let (r, g, b) = (r as f64 / 255., g as f64 / 255., b as f64 / 255.);
    ctx.set_rgb_fill_color(r, g, b, alpha);
    ctx.set_rgb_stroke_color(r, g, b, 1.);
}

fn grid(ctx: &mut CGContext, [x, y, zoom]: [f64; 3], w: f64, h: f64) {
    // Fill the RGBX bitmap once, then stamp tiny antialiased dots directly.
    // A large paper otherwise requires thousands of separate Quartz paths.
    let pixels = ctx.data();
    pixels.fill(253);
    let step = 22. * zoom / zoom.log2().round_ties_even().exp2();
    if !step.is_finite() || step < 1. {
        return;
    }
    // Keep the dot phase fixed on the paper while the viewport moves.
    let first = |n: f64| (step * 0.5 - n * zoom).rem_euclid(step) - step;
    let mut cy = first(y);
    while cy < h + 1. {
        let mut cx = first(x);
        while cx < w + 1. {
            for py in cy.floor() as isize - 1..=cy.floor() as isize + 1 {
                if !(0..h as isize).contains(&py) {
                    continue;
                }
                for px in cx.floor() as isize - 1..=cx.floor() as isize + 1 {
                    if !(0..w as isize).contains(&px) {
                        continue;
                    }
                    let dx = px as f64 + 0.5 - cx;
                    let dy = py as f64 + 0.5 - cy;
                    let alpha = (1.35 - (dx * dx + dy * dy).sqrt()).clamp(0., 1.);
                    let offset = (py as usize * w as usize + px as usize) * 4;
                    for (p, diff) in pixels[offset..offset + 3].iter_mut().zip([28., 29., 35.]) {
                        *p = (253. - alpha * diff).round() as u8;
                    }
                }
            }
            cx += step;
        }
        cy += step;
    }
}

fn label(ctx: &CGContext, stroke: &Value, [x, y]: [f64; 2], width: f64) -> Result<()> {
    use core_foundation::{
        attributed_string::CFMutableAttributedString,
        base::{CFRange, TCFType},
        boolean::CFBoolean,
        string::CFString,
    };
    use core_text::{
        font,
        line::CTLine,
        string_attributes::{kCTFontAttributeName, kCTForegroundColorFromContextAttributeName},
    };
    let size = stroke["font_px"]
        .as_f64()
        .filter(|&n| n > 0.)
        .unwrap_or(match width {
            2. => 16.,
            8. => 32.,
            _ => 22.,
        });
    let text = stroke["text"].as_str().unwrap_or_default();
    ensure!(!text.contains('\0'), "Invalid character in paper label");
    // The same face and 1.3 line step as the app, so wide labels and lists match.
    let font = font::new_ui_font_for_language(font::kCTFontSystemFontType, size, None);
    ctx.save();
    ctx.set_text_matrix(&CGAffineTransform::new(1., 0., 0., -1., 0., 0.));
    for (i, line) in text.split('\n').enumerate() {
        if line.is_empty() {
            continue;
        }
        let mut string = CFMutableAttributedString::new();
        string.replace_str(&CFString::new(line), CFRange::init(0, 0));
        let range = CFRange::init(0, string.char_len());
        // SAFETY: These immutable CFString keys are provided by Core Text.
        unsafe {
            string.set_attribute(range, kCTFontAttributeName, &font);
            string.set_attribute(
                range,
                kCTForegroundColorFromContextAttributeName,
                &CFBoolean::true_value(),
            );
        }
        ctx.set_text_position(x, y + size * 0.876 + i as f64 * size * 1.3);
        CTLine::new_with_attributed_string(string.as_concrete_TypeRef()).draw(ctx);
    }
    ctx.restore();
    Ok(())
}

// The width stream is optional. Old sketches and malformed metadata keep
// the original uniform centerline. Match inkOutline in NaturalInk.swift.
fn nibs(stroke: &Value, count: usize) -> Option<Vec<u8>> {
    let encoded = stroke["nib"].as_str()?;
    if encoded.len() != count.div_ceil(3) * 4 {
        return None;
    }
    STANDARD
        .decode(encoded)
        .ok()
        .filter(|bytes| bytes.len() == count && bytes.iter().all(|b| (64..=160).contains(b)))
}

fn displayed(a: [f64; 2], p: [f64; 2], c: [f64; 2], scale: f64) -> [f64; 2] {
    let (x, y, dx, dy) = (c[0] - a[0], c[1] - a[1], c[0] - p[0], c[1] - p[1]);
    let len = x * x + y * y;
    if len <= 0. || len > 144. * scale * scale {
        return p;
    }
    let t = (dx * x + dy * y) / len;
    let (ex, ey) = (dx - x * t, dy - y * t);
    if t > 0.15
        && t < 0.85
        && ex * ex + ey * ey <= 1.44 * scale * scale
        && (p[0] - a[0]) * dx + (p[1] - a[1]) * dy > 0.
    {
        [p[0] + ex * 0.45, p[1] + ey * 0.45]
    } else {
        p
    }
}

fn ribbon(
    ctx: &CGContext,
    samples: &[Value],
    nib: &[u8],
    width: f64,
    scale: f64,
    smooth: bool,
) -> Result<()> {
    let last = samples.len() - 1;
    let mut sides = Vec::with_capacity(samples.len());
    let mut a = numbers::<2>(&samples[0])?;
    let mut p = a;
    if last == 0 {
        let r = width * f64::from(nib[0]) / 256.;
        ctx.fill_ellipse_in_rect(rect(p[0] - r, p[1] - r, 2. * r, 2. * r));
        return Ok(());
    }
    for (i, size) in nib.iter().enumerate() {
        let b = if smooth && i + 1 < last {
            displayed(
                numbers(&samples[i])?,
                numbers(&samples[i + 1])?,
                numbers(&samples[i + 2])?,
                scale,
            )
        } else {
            numbers(&samples[(i + 1).min(last)])?
        };
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let factor = width * f64::from(*size) / (256. * dx.hypot(dy).max(0.00001));
        let (x, y) = (-dy * factor, dx * factor);
        sides.push(([p[0] + x, p[1] + y], [p[0] - x, p[1] - y]));
        a = p;
        p = b;
    }
    let edge = |[x, y]: [f64; 2], [u, v]: [f64; 2]| {
        if smooth {
            ctx.add_quad_curve_to_point(x, y, (x + u) / 2., (y + v) / 2.);
        } else {
            ctx.add_line_to_point(x, y);
        }
    };
    let cap = |[x, y]: [f64; 2], [u, v]: [f64; 2]| {
        let (dx, dy) = ((y - v) / 2., (u - x) / 2.);
        ctx.add_line_to_point(x, y);
        ctx.add_quad_curve_to_point(x + dx, y + dy, (x + u) / 2. + dx, (y + v) / 2. + dy);
        ctx.add_quad_curve_to_point(u + dx, v + dy, u, v);
    };
    let [x, y] = sides[0].0;
    ctx.move_to_point(x, y);
    for i in 1..last {
        edge(sides[i].0, sides[i + 1].0);
    }
    cap(sides[last].0, sides[last].1);
    for i in (1..last).rev() {
        edge(sides[i].1, sides[i - 1].1);
    }
    cap(sides[0].1, sides[0].0);
    ctx.close_path();
    ctx.draw_path(CGPathDrawingMode::CGPathFill);
    Ok(())
}

/// Match markerOpacity in Selection.swift.
const MARKER_OPACITY: f64 = 0.4;

fn draw(ctx: &CGContext, stroke: &Value) -> Result<()> {
    let samples = points(stroke)?;
    let [x, y] = numbers(&samples[0])?;
    let [u, v] = numbers(&samples[samples.len() - 1])?;
    let width = stroke["width"].as_f64().unwrap_or(3.);
    // Arrowheads and corners follow the zoom at which the mark was made.
    let scale = stroke["scale"].as_f64().filter(|&n| n > 0.).unwrap_or(1.);
    let hex = stroke["color"]
        .as_str()
        .and_then(|s| s.strip_prefix('#'))
        .filter(|s| s.len() == 6)
        .context("Invalid paper color")?;
    let rgb = u32::from_str_radix(hex, 16)?;
    color(ctx, rgb, 1.);
    // A path is stroked once, so highlighter ink never doubles over itself.
    if stroke["tool"] == "pen" && stroke["marker"] == true {
        ctx.set_alpha(MARKER_OPACITY);
    }
    ctx.set_line_width(width);
    ctx.begin_path();
    if stroke["tool"] == "pen" {
        if let Some(nib) = nibs(stroke, samples.len()) {
            return ribbon(ctx, samples, &nib, width, scale, stroke["smooth"] == true);
        }
    }
    match stroke["tool"].as_str() {
        Some("text") => return label(ctx, stroke, [x, y], width),
        Some("box") => {
            let r = (7. * scale).min((u - x).abs() / 2.).min((v - y).abs() / 2.);
            let (l, t, bottom, right) = (x.min(u), y.min(v), y.max(v), x.max(u));
            ctx.move_to_point(l + r, t);
            ctx.add_line_to_point(right - r, t);
            ctx.add_quad_curve_to_point(right, t, right, t + r);
            ctx.add_line_to_point(right, bottom - r);
            ctx.add_quad_curve_to_point(right, bottom, right - r, bottom);
            ctx.add_line_to_point(l + r, bottom);
            ctx.add_quad_curve_to_point(l, bottom, l, bottom - r);
            ctx.add_line_to_point(l, t + r);
            ctx.add_quad_curve_to_point(l, t, l + r, t);
            ctx.close_path();
            color(ctx, rgb, 0.09);
            ctx.draw_path(CGPathDrawingMode::CGPathFillStroke);
            return Ok(());
        }
        Some("arrow") => {
            let angle = (v - y).atan2(u - x);
            let length = (12. * scale + width * 1.5).min((u - x).hypot(v - y) * 0.45);
            ctx.move_to_point(x, y);
            ctx.add_line_to_point(u, v);
            for wing in [angle - 0.52, angle + 0.52] {
                ctx.move_to_point(u, v);
                ctx.add_line_to_point(u - length * wing.cos(), v - length * wing.sin());
            }
        }
        Some("pin") => {
            color(ctx, rgb, 0.22);
            let outer = rect(u - 14., v - 14., 28., 28.);
            ctx.fill_ellipse_in_rect(outer);
            ctx.stroke_ellipse_in_rect(outer);
            ctx.stroke_ellipse_in_rect(rect(u - 2., v - 2., 4., 4.));
            return Ok(());
        }
        Some("pen") if stroke["smooth"] == true && samples.len() > 2 => {
            ctx.move_to_point(x, y);
            for pair in samples[1..].windows(2) {
                let [a, b] = numbers(&pair[0])?;
                let [c, d] = numbers(&pair[1])?;
                ctx.add_quad_curve_to_point(a, b, (a + c) * 0.5, (b + d) * 0.5);
            }
            ctx.add_line_to_point(u, v);
        }
        _ if samples.len() == 1 => {
            ctx.fill_ellipse_in_rect(rect(x - width / 2., y - width / 2., width, width));
            return Ok(());
        }
        _ => {
            ctx.move_to_point(x, y);
            for point in &samples[1..] {
                let [sx, sy] = numbers(point)?;
                ctx.add_line_to_point(sx, sy);
            }
        }
    }
    ctx.stroke_path();
    Ok(())
}

fn png(ctx: &mut CGContext, (w, h): (u32, u32)) -> Result<Vec<u8>> {
    // Compact RGBX in place, saving one full-sized image during Finish.
    ctx.flush();
    let data = ctx.data();
    let count = (w as usize) * (h as usize);
    for i in 0..count {
        data.copy_within(4 * i..4 * i + 3, 3 * i);
    }
    let rgb = &data[..count * 3];
    let mut bytes = Vec::new();
    let mut encoder = Encoder::new(&mut bytes, w, h);
    encoder.set_color(ColorType::Rgb);
    encoder.set_depth(BitDepth::Eight);
    encoder.set_deflate_compression(DeflateCompression::Level(if w <= 960 && h <= 600 {
        1
    } else {
        6
    }));
    encoder.set_filter(Filter::NoFilter);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(rgb)?;
    writer.finish()?;
    Ok(bytes)
}

/// With no explicit view, center all visible ink as in the Mac final export.
pub fn paper(
    strokes: &[impl Borrow<Value>],
    size: (u32, u32),
    view: Option<[f64; 3]>,
) -> Result<Vec<u8>> {
    ensure!(size.0 > 0 && size.1 > 0, "Empty paper");
    let [x, y, zoom] = match view {
        Some(view) => view,
        None => fit_view(strokes, size)?,
    };
    ensure!(
        x.is_finite() && y.is_finite() && zoom.is_finite() && zoom > 0.,
        "Invalid paper view"
    );
    let (w, h) = (size.0 as usize, size.1 as usize);
    ensure!(
        w <= 4096 && h <= 4096 && (1e-12..=1e12).contains(&zoom),
        "Invalid paper dimensions"
    );
    let space = CGColorSpace::create_device_rgb();
    let mut ctx =
        CGContext::create_bitmap_context(None, w, h, 8, w * 4, &space, kCGImageAlphaNoneSkipLast);
    ctx.translate(0., h as f64);
    ctx.scale(1., -1.);
    grid(&mut ctx, [x, y, zoom], w as f64, h as f64);
    ctx.scale(zoom, zoom);
    ctx.translate(-x, -y);
    ctx.set_line_join(CGLineJoin::CGLineJoinRound);
    ctx.set_line_cap(CGLineCap::CGLineCapRound);
    let (left, top, right, bottom) = (x, y, x + (w as f64) / zoom, y + (h as f64) / zoom);
    for item in strokes {
        let stroke = item.borrow();
        ensure!(
            stroke["surface"] != "screen",
            "Paper cannot contain screen marks"
        );
        if !stroke["extent"].is_null() {
            let [x, y, u, v] = numbers(&stroke["extent"])?;
            if u < left - 24. || v < top - 24. || x > right + 24. || y > bottom + 24. {
                continue;
            }
        }
        ctx.save();
        draw(&ctx, stroke)?;
        ctx.restore();
    }
    png(&mut ctx, size)
}

/// The latest view or draw event's viewport. One pixel is one point on the
/// screen, so an agent can aim by what it sees. Large windows are scaled down.
pub fn preview(strokes: &[impl Borrow<Value>], viewport: Option<&Value>) -> Result<Vec<u8>> {
    let Some(row) = viewport.filter(|row| !row["view"].is_null()) else {
        return paper(strokes, (960, 600), None);
    };
    let [w, h] = numbers(&row["size"])?;
    let scale = voice_sketch_mac::canvas::picture_scale(w, h);
    let scaled = |n: f64| (n * scale).round_ties_even().max(1.) as u32;
    let [x, y, z] = numbers(&row["view"])?;
    paper(strokes, (scaled(w), scaled(h)), Some([x, y, z * scale]))
}

#[cfg(test)]
#[path = "render_tests.rs"]
mod tests;
