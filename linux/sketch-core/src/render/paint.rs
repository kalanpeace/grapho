//! Cairo image surfaces only. Live and exported ink share the same paths.
//! The live pen keeps a prepared context and appends one segment per sample.
use super::*;
use cairo::{Extend, FontSlant, FontWeight, LineCap, LineJoin, Matrix, Operator, SurfacePattern};
use std::f64::consts::{FRAC_PI_2, TAU};

pub(super) fn color(c: &Context, rgb: u32, alpha: f64) {
    let channel = |shift: u32| ((rgb >> shift) & 255) as f64 / 255.;
    c.set_source_rgba(channel(16), channel(8), channel(0), alpha);
}
pub(super) fn rect(c: &Context, [x, y, w, h]: Rect, r: f64) {
    let r = r.min(w / 2.).min(h / 2.).max(0.);
    c.new_sub_path();
    for (a, b, i) in [
        (x + w - r, y + r, -1.),
        (x + w - r, y + h - r, 0.),
        (x + r, y + h - r, 1.),
        (x + r, y + r, 2.),
    ] {
        c.arc(a, b, r, i * FRAC_PI_2, (i + 1.) * FRAC_PI_2);
    }
    c.close_path();
}
pub(super) fn font(c: &Context, size: f64, bold: bool) {
    c.select_font_face(
        "Google Sans Flex",
        FontSlant::Normal,
        if bold {
            FontWeight::Bold
        } else {
            FontWeight::Normal
        },
    );
    c.set_font_size(size);
}
pub(super) fn apply(c: &Context, [x, y, z]: View) {
    c.scale(z, z);
    c.translate(-x, -y);
}

impl Mark {
    pub(super) fn text_extent(&self) -> Result<[i64; 4], cairo::Error> {
        let c = Context::new(&ImageSurface::create(Format::A8, 1, 1)?)?;
        let [x, y, _] = self.points[0];
        let size = self.font as f64;
        font(&c, size, false);
        let mut width = 0f64;
        let mut lines = 0;
        for line in self.label.split('\n') {
            width = width.max(c.text_extents(line)?.x_advance());
            lines += 1;
        }
        Ok([
            x,
            y,
            (x as f64 + width).round_ties_even() as i64,
            (y as f64 + lines as f64 * size * 1.3).round_ties_even() as i64,
        ])
    }
    pub(super) fn stroke(&self, c: &Context, screen: bool, caret: bool) -> Paint {
        let [x, y, _] = self.points[0].map(|n| n as f64);
        let [u, v, _] = self.points[self.points.len() - 1].map(|n| n as f64);
        let width = self.width as f64;
        c.set_line_join(LineJoin::Round);
        c.set_line_cap(LineCap::Round);
        match self.tool {
            Tool::Text => {
                let size = self.font as f64;
                font(c, size, false);
                let mut last = ("", y);
                for (i, line) in self.label.split('\n').enumerate() {
                    let base = y + size * 0.9 + i as f64 * size * 1.3;
                    c.move_to(x, base);
                    c.text_path(line);
                    last = (line, base);
                }
                if screen {
                    color(c, 0xffffff, 0.82);
                    c.set_line_width(3.);
                    c.stroke_preserve()?;
                }
                color(c, self.color, 1.);
                c.fill()?;
                if caret {
                    let right = x + c.text_extents(last.0)?.x_advance() + 2.;
                    c.rectangle(
                        right,
                        last.1 - size * 0.85,
                        (size / 14.).max(1.5),
                        size * 1.05,
                    );
                    color(c, 0x007aff, 1.);
                    c.fill()?;
                }
                return Ok(());
            }
            Tool::Box => {
                rect(c, [x.min(u), y.min(v), (x - u).abs(), (y - v).abs()], 6.);
                color(c, self.color, 0.09);
                c.fill_preserve()?;
            }
            Tool::Arrow => {
                let angle = (v - y).atan2(u - x);
                let length = (12. + width * 1.5).min((u - x).hypot(v - y) * 0.45);
                c.move_to(x, y);
                c.line_to(u, v);
                for wing in [angle - 0.52, angle + 0.52] {
                    c.move_to(u, v);
                    c.line_to(u - length * wing.cos(), v - length * wing.sin());
                }
            }
            Tool::Pin => {
                c.arc(u, v, 14., 0., TAU);
                color(c, self.color, 0.22);
                c.fill_preserve()?;
                c.new_sub_path();
                c.arc(u, v, 2., 0., TAU);
            }
            _ => {
                c.move_to(x, y);
                for [a, b, _] in &self.points[1..] {
                    c.line_to(*a as f64, *b as f64);
                }
                if self.points.len() == 1 {
                    c.line_to(x, y);
                }
            }
        }
        if screen {
            color(c, 0xffffff, 0.82);
            c.set_line_width(width + 3.);
            c.stroke_preserve()?;
        }
        color(c, self.color, 1.);
        c.set_line_width(width);
        c.stroke()
    }
}

pub(super) struct Brush {
    ink: Context,
    halo: Option<Context>,
}
impl Brush {
    pub fn new(cache: &Cache, m: &Mark, screen: bool) -> Result<Self, cairo::Error> {
        let layer = |rgb, alpha, width| -> Result<Context, cairo::Error> {
            let c = Context::new(&cache.image)?;
            apply(&c, cache.view);
            c.set_line_cap(LineCap::Round);
            c.set_line_width(width);
            color(&c, rgb, alpha);
            Ok(c)
        };
        let ink = layer(m.color, 1., m.width as f64)?;
        let halo = if screen {
            let c = layer(0xffffff, 0.82, m.width as f64 + 3.)?;
            // Self-crossings must not wash out previous ink.
            c.set_operator(Operator::DestOver);
            Some(c)
        } else {
            None
        };
        Ok(Self { ink, halo })
    }
    pub fn segment(&self, [x, y, _]: Sample, [u, v, _]: Sample) -> Paint {
        let paint = |c: &Context| {
            c.move_to(x as f64, y as f64);
            c.line_to(u as f64, v as f64);
            c.stroke()
        };
        if let Some(c) = &self.halo {
            paint(c)?;
        }
        paint(&self.ink)
    }
}

fn paper(c: &Context, [x, y, z]: View) -> Paint {
    color(c, 0xfdfdfd, 1.);
    c.paint()?;
    let tile = ImageSurface::create(Format::ARgb32, 22, 22)?;
    let dots = Context::new(&tile)?;
    dots.arc(11., 11., 1.05, 0., TAU);
    color(&dots, 0xd8d8de, 1.);
    dots.fill()?;
    let grid = SurfacePattern::create(&tile);
    let spacing = z.log2().round_ties_even().exp2() / z;
    grid.set_extend(Extend::Repeat);
    grid.set_matrix(Matrix::new(
        spacing,
        0.,
        0.,
        spacing,
        x * z * spacing,
        y * z * spacing,
    ));
    c.set_source(&grid)?;
    c.paint()
}

// The independent static PNG renderer uses one clip, preserving existing saved
// and live preview pixels without allocating world tiles on every export.
impl Board {
    fn paint_still(&self, c: &Context, view: View, screen: bool) -> Paint {
        if !screen {
            paper(c, view)?;
        }
        c.save()?;
        apply(c, view);
        let (a, b, u, v) = c.clip_extents()?;
        let query = [a - 24., b - 24., u + 24., v + 24.];
        for i in self.index.positions(query, false, self.visible.len()) {
            self.visible[i].stroke(c, screen, false)?;
        }
        c.restore()
    }
}

impl Board {
    fn paint(&self, c: &Context, view: View, screen: bool) -> Paint {
        let (a, b, u, v) = c.clip_extents()?;
        if screen {
            for i in self.index.positions(
                [a - 24., b - 24., u + 24., v + 24.],
                false,
                self.visible.len(),
            ) {
                self.visible[i].stroke(c, true, false)?;
            }
            return Ok(());
        }
        if self.visible.is_empty() {
            return paper(c, view);
        }

        // Cairo flattens curves differently when a viewport boundary clips
        // one end of a shape. Even pixels at the other end can change by one
        // level. Rasterize in stable, world-aligned tiles instead. Pan and
        // full redraw now use the same clipping geometry for every sample.
        // One scratch tile serves the whole region, including narrow strips.
        const SIDE: i32 = 256;
        let tile = ImageSurface::create(Format::ARgb32, SIDE, SIDE)?;
        let brush = Context::new(&tile)?;
        let [x, y, z] = view;
        let step = SIDE as f64;
        let start = |p: f64, origin: f64| p - (p + (origin * z).floor()).rem_euclid(step);
        let mut top = start(b, y);
        while top < v {
            let mut left = start(a, x);
            while left < u {
                let l = left.max(a);
                let t = top.max(b);
                let r = (left + step).min(u);
                let bottom = (top + step).min(v);
                let (x0, y0, x1, y1) = (x + l / z, y + t / z, x + r / z, y + bottom / z);
                let query = [x0 - 24., y0 - 24., x1 + 24., y1 + 24.];
                let ids = self.index.positions(query, false, self.visible.len());
                let local = [x + left / z, y + top / z, z];
                // Only reset the pixels being copied. Draw vectors with the
                // full tile as clip, independent of the exposed strip size.
                brush.save()?;
                brush.rectangle(l - left, t - top, r - l, bottom - t);
                brush.clip();
                paper(&brush, local)?;
                brush.restore()?;
                brush.save()?;
                apply(&brush, local);
                for i in ids {
                    let mark = &self.visible[i];
                    // The broad query includes pin radii and arrow wings. A
                    // narrow exposed strip needs only the actual round pen
                    // or box radius plus one antialias pixel on either side.
                    if matches!(mark.tool, Tool::Pen | Tool::Box) {
                        let pad = mark.width as f64 * 0.5 + 1. / z;
                        let [mx, my, mu, mv] = mark.extent.map(|n| n as f64);
                        if mu + pad < x0 || mv + pad < y0 || mx - pad > x1 || my - pad > y1 {
                            continue;
                        }
                    }
                    mark.stroke(&brush, false, false)?;
                }
                brush.restore()?;
                c.save()?;
                c.set_source_surface(&tile, left, top)?;
                c.rectangle(l, t, r - l, bottom - t);
                c.fill()?;
                c.restore()?;
                left += step;
            }
            top += step;
        }
        Ok(())
    }
}

pub(super) struct Cache {
    pub image: ImageSurface,
    pub view: View,
}
impl Canvas {
    pub(super) fn ensure_cache(&mut self) -> Paint {
        let view = self.camera();
        if self.cache.as_ref().is_some_and(|old| old.view == view) {
            return Ok(());
        }
        let [_, _, w, h] = self.area();
        let image = ImageSurface::create(Format::ARgb32, w as i32, h as i32)?;
        let c = Context::new(&image)?;
        let mut rebuilt = false;
        if let Some(old) = &self.cache {
            // A translated paper can reuse the exact overlapping pixels.
            // Zoom, edits, a resize and a surface change invalidate the cache.
            let [x, y, z] = old.view;
            let dx = ((x - view[0]) * z).round_ties_even();
            let dy = ((y - view[1]) * z).round_ties_even();
            if !self.screen && z == view[2] && dx.abs() < w && dy.abs() < h {
                c.set_operator(Operator::Source);
                c.set_source_surface(&old.image, dx, dy)?;
                c.paint()?;
                c.set_operator(Operator::Over);
                for [a, b, r, s] in [
                    [if dx > 0. { 0. } else { w + dx }, 0., dx.abs(), h],
                    [
                        dx.max(0.),
                        if dy > 0. { 0. } else { h + dy },
                        w - dx.abs(),
                        dy.abs(),
                    ],
                ] {
                    if r > 0. && s > 0. {
                        c.save()?;
                        c.rectangle(a, b, r, s);
                        c.clip();
                        self.paper.paint(&c, view, false)?;
                        c.restore()?;
                    }
                }
                rebuilt = true;
            }
        }
        if !rebuilt {
            self.board().paint(&c, view, self.screen)?;
        }
        let cache = Cache { image, view };
        // This also handles resizing the window during a stroke.
        if let Some(d) = self.pending.as_ref().filter(|d| d.mark.tool == Tool::Pen) {
            apply(&c, view);
            d.mark.stroke(&c, self.screen, false)?;
            self.brush = Some(Brush::new(&cache, &d.mark, self.screen)?);
        }
        self.cache = Some(cache);
        Ok(())
    }
}

fn paper_log(events: &[Value]) -> Result<Board, String> {
    let mut board = Board::new();
    let mut counts = Counts::default();
    for e in events.iter().filter(|e| e["surface"] == "sketch") {
        board.replay(e, &mut counts);
    }
    if board.visible.is_empty() {
        Err("No visible paper".into())
    } else {
        Ok(board)
    }
}
fn png(board: &Board, (w, h): (i32, i32), view: View) -> Result<Vec<u8>, String> {
    let draw = || -> Result<ImageSurface, cairo::Error> {
        let image = ImageSurface::create(Format::Rgb24, w, h)?;
        board.paint_still(&Context::new(&image)?, view, false)?;
        Ok(image)
    };
    let image = draw().map_err(|e| e.to_string())?;
    let mut data = Vec::new();
    image.write_to_png(&mut data).map_err(|e| e.to_string())?;
    Ok(data)
}

/// A saved checkpoint fits all visible paper marks, including off-screen ink.
pub fn checkpoint(events: &[Value], w: i32, h: i32) -> Result<(Vec<u8>, Value), String> {
    if w < 1 || h < 1 {
        return Err("Invalid paper size".into());
    }
    let board = paper_log(events)?;
    let view = board.fit((w, h), true);
    Ok((png(&board, (w, h), view)?, json!(view)))
}

/// Live preview is only the last paper viewport. Never include a desktop,
/// overlay mark, caption, undone text, toolbar or private in-progress input.
pub fn preview(events: &[Value]) -> Result<Vec<u8>, String> {
    let board = paper_log(events)?;
    let viewport = events.iter().rev().find(|e| {
        e["surface"] == "sketch"
            && matches!(e["action"].as_str(), Some("view" | "draw"))
            && e["size"].is_array()
    });
    let current = viewport.and_then(|e| {
        let w = e["size"][0].as_f64()?;
        let h = e["size"][1].as_f64()?;
        let (x, y, z) = (
            e["view"][0].as_f64()?,
            e["view"][1].as_f64()?,
            e["view"][2].as_f64()?,
        );
        if !(w >= 1. && h >= 1. && z > 0.) {
            return None;
        }
        let scale = (960. / w).min(600. / h);
        let size = (
            (w * scale).round_ties_even().max(1.) as i32,
            (h * scale).round_ties_even().max(1.) as i32,
        );
        Some((size, [x, y, z * scale]))
    });
    let (size, view) = current.unwrap_or_else(|| ((960, 600), board.fit((960, 600), false)));
    png(&board, size, view)
}
