//! The same logical hit rectangles drive both input and rendering. The GTK
//! layer uses toolbar() to restrict pointer events while the app is active.
use super::paint::{color, font, rect};
use super::*;
use cairo::{LineCap, LineJoin, Operator};
use std::f64::consts::TAU;

const LABEL: u32 = 0x1d1d1f;
const BLUE: u32 = 0x007aff;
const WHITE: u32 = 0xffffff;
const RED: u32 = 0xff3b30;
const MUTED: u32 = 0xaeaeb2;
const PANEL: u32 = 0xf5f5f7;

fn ease(t: f64) -> f64 {
    1. - (1. - t.clamp(0., 1.)).powi(3)
}

fn fill(c: &Context, bounds: Rect, r: f64, rgb: u32, alpha: f64) -> Paint {
    rect(c, bounds, r);
    color(c, rgb, alpha);
    c.fill()
}

fn shadow(c: &Context, [x, y, w, h]: Rect, r: f64, layers: i32, strength: f64, drop: f64) -> Paint {
    for i in (1..=layers).rev() {
        let i = i as f64;
        fill(
            c,
            [x - i, y - i + drop, w + 2. * i, h + 2. * i],
            r + i,
            0,
            strength,
        )?;
    }
    Ok(())
}

fn dot(c: &Context, x: f64, y: f64, r: f64, rgb: u32, alpha: f64) -> Paint {
    c.new_path();
    c.arc(x, y, r, 0., TAU);
    color(c, rgb, alpha);
    c.fill()
}

fn text(
    c: &Context,
    (x, y): (f64, f64),
    s: &str,
    size: f64,
    rgb: u32,
    bold: bool,
    align: f64,
) -> Paint {
    font(c, size, bold);
    let x = if align == 0. {
        x
    } else {
        x - align * c.text_extents(s)?.x_advance()
    };
    color(c, rgb, 1.);
    c.move_to(x.round_ties_even(), y.round_ties_even());
    c.show_text(s)
}

fn icon(c: &Context, key: &str, y: f64, rgb: u32) -> Paint {
    c.save()?;
    c.new_path();
    c.translate(22., y - 10.);
    c.set_line_cap(LineCap::Round);
    c.set_line_join(LineJoin::Round);
    c.set_line_width(1.75);
    color(c, rgb, 1.);
    let path = |points: &[(f64, f64)]| {
        c.move_to(points[0].0, points[0].1);
        for &(x, y) in &points[1..] {
            c.line_to(x, y);
        }
        c.stroke()
    };
    match key {
        "pen" => {
            path(&[
                (3., 17.),
                (4., 13.),
                (14., 3.),
                (17., 6.),
                (7., 16.),
                (3., 17.),
            ])?;
            path(&[(12., 5.), (15., 8.)])?;
        }
        "text" => {
            path(&[(4., 4.), (16., 4.)])?;
            path(&[(10., 4.), (10., 17.)])?;
            path(&[(7.5, 17.), (12.5, 17.)])?;
        }
        "undo" => {
            path(&[(7., 4.), (3., 8.), (7., 12.)])?;
            c.move_to(3.5, 8.);
            c.curve_to(12., 7., 17., 9., 17., 16.);
            c.stroke()?;
        }
        "screen" => {
            rect(c, [2., 3., 16., 11.], 3.);
            c.stroke()?;
            path(&[(10., 14.), (10., 17.)])?;
            path(&[(6., 17.5), (14., 17.5)])?;
        }
        "sketch" => {
            path(&[(9., 2.), (17., 2.), (17., 18.), (5., 18.), (5., 14.)])?;
            path(&[(6., 5.), (2., 9.), (6., 13.)])?;
            path(&[(2., 9.), (12., 9.)])?;
        }
        "pointer" => path(&[
            (4., 2.),
            (16., 11.),
            (11., 12.),
            (14., 18.),
            (12., 19.),
            (9., 13.),
            (5., 17.),
            (4., 2.),
        ])?,
        "finish" => path(&[(4., 10.5), (8.5, 15.), (16., 5.5)])?,
        _ => (),
    }
    c.restore()
}

impl Canvas {
    fn strip_height(&self) -> f64 {
        if self.screen {
            404.
        } else {
            356.
        }
    }
    pub(super) fn scale(&self) -> f64 {
        ((self.size.1 as f64 - 24.) / self.strip_height()).clamp(0.01, 1.)
    }

    pub fn toolbar(&self) -> (i32, i32, i32, i32) {
        let scale = self.scale();
        let (w, h) = (
            (64. * scale).round_ties_even() as i32,
            (self.strip_height() * scale).round_ties_even() as i32,
        );
        (
            if self.left { 14 } else { self.size.0 - w - 14 },
            (self.size.1 - h) / 2,
            w,
            h,
        )
    }
    pub(super) fn bar_rect(&self) -> Rect {
        let (x, y, w, h) = self.toolbar();
        [x as f64, y as f64, w as f64, h as f64]
    }
    pub fn paper_size(&self) -> (i32, i32) {
        (
            (self.size.0 - self.toolbar().2 - 42).max(1),
            (self.size.1 - 28).max(1),
        )
    }
    pub(super) fn area(&self) -> Rect {
        if self.screen {
            return [0., 0., self.size.0 as f64, self.size.1 as f64];
        }
        let (w, h) = self.paper_size();
        [
            if self.left {
                self.toolbar().2 as f64 + 28.
            } else {
                14.
            },
            14.,
            w as f64,
            h as f64,
        ]
    }

    fn tools(&self) -> impl Iterator<Item = (&'static str, Rect)> {
        let h = self.strip_height();
        let mode = if self.screen { "sketch" } else { "screen" };
        let screen = self.screen;
        [
            ("swap", [6., 8., 52., 46.]),
            ("pen", [8., 70., 48., 44.]),
            ("text", [8., 118., 48., 44.]),
            ("undo", [8., 166., 48., 44.]),
            (mode, [8., 222., 48., 44.]),
            ("pointer", [8., 270., 48., 44.]),
            ("finish", [8., h - 60., 48., 48.]),
        ]
        .into_iter()
        .filter(move |(k, _)| screen || *k != "pointer")
    }
    fn enabled(&self, key: &str) -> bool {
        match key {
            "undo" => !self.board().visible.is_empty() || self.typing(),
            "screen" => self.available,
            _ => true,
        }
    }
    pub(super) fn hit(&self, x: f64, y: f64, ms: i64) -> &'static str {
        let [a, b, _, _] = self.bar_rect();
        let scale = self.scale();
        for (key, bounds) in self.tools() {
            if self.enabled(key) && contains(bounds, (x - a) / scale, (y - b) / scale) {
                return key;
            }
        }
        if !self.screen {
            for &(key, bounds) in &self.buttons {
                let active = match key {
                    "screen" | "screen_close" => self.toast_visible(ms),
                    "resume" => self.resumable && self.paper.visible.is_empty() && !self.typing(),
                    _ => false,
                };
                if active && contains(bounds, x, y) {
                    return key;
                }
            }
        }
        ""
    }

    fn hint(&self, key: &str) -> (&'static str, &'static str) {
        match key {
            "swap" => ("Move this strip", ""),
            "pen" => ("Draw", "D"),
            "text" => ("Text", "T"),
            "undo" => ("Undo", "Ctrl Z"),
            "screen" => ("Record screen", "S"),
            "sketch" => ("Stop recording and return", "S"),
            "pointer" if self.passthrough() => ("Resume drawing", ""),
            "pointer" => ("Use app and scroll", ""),
            "finish" => ("Finish and copy", if self.standalone { "" } else { "F5" }),
            _ => ("", ""),
        }
    }
    fn draw_strip(&self, c: &Context, ms: i64) -> Paint {
        let [x, y, _, _] = self.bar_rect();
        let h = self.strip_height();
        c.save()?;
        c.translate(x, y);
        c.scale(self.scale(), self.scale());
        shadow(c, [0., 0., 64., h], 20., 12, 0.02, 5.)?;
        fill(c, [-0.5, -0.5, 65., h + 1.], 20.5, 0, 0.1)?;
        fill(c, [0., 0., 64., h], 20., PANEL, 0.98)?;
        for y in [62., 214.] {
            c.rectangle(14., y, 36., 0.7);
            color(c, 0xd2d2d7, 1.);
            c.fill()?;
        }
        let mut tooltip = None;
        for (key, [x, y, w, h]) in self.tools() {
            let enabled = self.enabled(key);
            let pressed = enabled && self.pressed.0 == key && ms < self.pressed.1;
            let on = self.tool.name() == key;
            let r = if key == "finish" { 16. } else { 12. };
            let bounds = if pressed {
                [x + 1.5, y + 1.5, w - 3., h - 3.]
            } else {
                [x, y, w, h]
            };
            let cy = y + h / 2.;
            let ink = if key == "finish" {
                shadow(c, [x, y, w, h], 16., 4, 0.06, 2.)?;
                fill(c, bounds, r, BLUE, 1.)?;
                WHITE
            } else if on && key == "pointer" {
                fill(c, bounds, r, 0xd4f5dd, 1.)?;
                0x1f9d47
            } else if on {
                fill(c, bounds, r, 0xd6e8ff, 1.)?;
                BLUE
            } else if enabled {
                LABEL
            } else {
                MUTED
            };
            if pressed {
                fill(c, bounds, r, 0, 0.10)?;
            } else if self.hover == key && enabled {
                fill(c, bounds, r, 0, 0.05)?;
            }
            if self.hover == key && enabled {
                tooltip = Some((key, cy));
            }
            if key == "swap" {
                if self.standalone && !self.screen {
                    dot(c, 32., 22., 4., MUTED, 1.)?;
                } else {
                    let pulse = 0.55 + 0.45 * (ms as f64 * TAU / 1400.).cos();
                    dot(c, 32., 22., 8., RED, 0.2 * pulse)?;
                    dot(c, 32., 22., 4., RED, 1.)?;
                }
                let sec = ms.max(0) / 1000;
                text(
                    c,
                    (32., 46.),
                    &format!("{}:{:02}", sec / 60, sec % 60),
                    12.,
                    0x6e6e73,
                    true,
                    0.5,
                )?;
            } else {
                icon(c, key, cy, ink)?;
            }
        }
        if let Some((key, cy)) = tooltip {
            let (label, shortcut) = self.hint(key);
            font(c, 13., true);
            let extra = if shortcut.is_empty() {
                0.
            } else {
                c.text_extents(shortcut)?.x_advance() + 14.
            };
            let w = c.text_extents(label)?.x_advance() + extra + 24.;
            let tx = if self.left { 74. } else { -w - 10. };
            fill(c, [tx, cy - 15., w, 30.], 9., LABEL, 0.92)?;
            text(c, (tx + 12., cy + 5.), label, 13., WHITE, true, 0.)?;
            if !shortcut.is_empty() {
                text(
                    c,
                    (tx + w - 12., cy + 5.),
                    shortcut,
                    12.,
                    0xa1a1a6,
                    false,
                    1.,
                )?;
            }
        }
        c.restore()
    }

    fn pill(
        &self,
        c: &Context,
        cx: f64,
        y: f64,
        label: &str,
        action: Option<&str>,
        close: bool,
    ) -> Result<Option<Rect>, cairo::Error> {
        font(c, 13., true);
        let lw = c.text_extents(label)?.x_advance();
        let pw = if let Some(s) = action {
            c.text_extents(s)?.x_advance() + 26.
        } else {
            0.
        };
        let width = lw + 32. + if pw > 0. { pw + 8. } else { 0. } + if close { 28. } else { 0. };
        let x = cx - width / 2.;
        shadow(c, [x, y, width, 40.], 20., 6, 0.05, 3.)?;
        fill(c, [x, y, width, 40.], 20., LABEL, 0.94)?;
        text(c, (x + 16., y + 25.), label, 13., PANEL, true, 0.)?;
        if close {
            let bx = x + width - 30.;
            c.set_source_rgba(1., 1., 1., 0.55);
            c.set_line_width(1.6);
            c.move_to(bx + 5., y + 15.);
            c.line_to(bx + 15., y + 25.);
            c.move_to(bx + 15., y + 15.);
            c.line_to(bx + 5., y + 25.);
            c.stroke()?;
        }
        if let Some(s) = action {
            let bounds = [x + lw + 28., y + 6., pw, 28.];
            let selected = self.hover == if close { "screen" } else { "resume" };
            fill(
                c,
                bounds,
                14.,
                if selected { 0x3d9bff } else { 0x0a84ff },
                1.,
            )?;
            text(c, (bounds[0] + 13., y + 25.), s, 13., WHITE, true, 0.)?;
            return Ok(Some(bounds));
        }
        Ok(None)
    }
    fn paper_hints(&mut self, c: &Context, ms: i64) -> Paint {
        let [x, y, w, h] = self.area();
        let cx = x + w / 2.;
        if self.paper.visible.is_empty() && self.pending.is_none() && !self.typing() {
            let cy = y + h / 2.;
            text(
                c,
                (cx, cy - 6.),
                "Draw or type anywhere",
                17.,
                0xb0b0b6,
                true,
                0.5,
            )?;
            let hint = if w > 290. {
                "D draw   ·   T text   ·   Shift keeps a box freehand"
            } else {
                "D draw   ·   T text"
            };
            text(c, (cx, cy + 18.), hint, 12., 0xc4c4c9, false, 0.5)?;
            if self.resumable {
                let label = if w > 300. {
                    "Pick up where you left off?"
                } else {
                    "Last sketch"
                };
                if let Some(b) = self.pill(c, cx, cy + 44., label, Some("Continue"), false)? {
                    self.buttons.push(("resume", b));
                }
            }
        }
        if self.toast_visible(ms) {
            let age = (ms - self.toast.unwrap_or(ms)) as f64;
            let alpha = ease(age / 250.) * ease((6000. - age) / 250.);
            let top = y + h - 64. + (1. - alpha) * 16.;
            let label = if w > 300. {
                "Record your screen instead?"
            } else {
                "Record screen?"
            };
            c.save()?;
            c.push_group();
            if let Some(b) = self.pill(c, cx, top, label, Some("Switch"), true)? {
                // Only accept the explicit, visible capture control.
                if alpha >= 0.5 {
                    self.buttons.push(("screen", b));
                    self.buttons
                        .push(("screen_close", [b[0] + b[2] + 6., top + 6., 28., 28.]));
                }
            }
            c.pop_group_to_source()?;
            c.paint_with_alpha(alpha)?;
            c.restore()?;
        }
        Ok(())
    }
    fn draw_backdrop(&mut self, c: &Context) -> Paint {
        if self.backdrop.is_none() {
            let image = ImageSurface::create(Format::ARgb32, self.size.0, self.size.1)?;
            let g = Context::new(&image)?;
            color(&g, 0xe8e8ed, 1.);
            g.paint()?;
            let [x, y, w, h] = self.area();
            shadow(&g, [x, y, w, h], 18., 10, 0.02, 4.)?;
            fill(&g, [x - 0.5, y - 0.5, w + 1., h + 1.], 18.5, 0, 0.1)?;
            self.backdrop = Some(image);
        }
        if let Some(image) = &self.backdrop {
            c.set_source_surface(image, 0., 0.)?;
            c.paint()?;
        }
        Ok(())
    }
    fn paint(&mut self, c: &Context, ms: i64) -> Paint {
        let fade = ease((ms - self.opened) as f64 / 220.);
        c.save()?;
        c.set_operator(Operator::Source);
        c.set_source_rgba(0., 0., 0., 0.);
        if self.screen || fade < 1. {
            c.paint()?;
        }
        if fade < 1. {
            c.push_group();
        }
        if !self.screen {
            self.draw_backdrop(c)?;
        }
        c.set_operator(Operator::Over);
        let [x, y, w, h] = self.area();
        let (a, b, u, v) = c.clip_extents()?;
        if u > x && v > y && a < x + w && b < y + h {
            self.ensure_cache()?;
            c.save()?;
            c.translate(x, y);
            if !self.screen {
                rect(c, [0., 0., w, h], 18.);
                c.clip();
            }
            if let Some(cache) = &self.cache {
                c.set_source_surface(&cache.image, 0., 0.)?;
                c.paint()?;
            }
            apply(c, self.camera());
            if let Some(d) = self.pending.as_ref().filter(|_| self.brush.is_none()) {
                d.mark.stroke(c, self.screen, false)?;
            }
            if let Some(d) = &self.typing {
                d.mark.stroke(c, self.screen, ms.rem_euclid(1060) < 620)?;
            }
            c.restore()?;
            self.buttons.clear();
            if self.screen {
                if v >= h - 80. {
                    let label = if self.passthrough() {
                        "Recording  ·  Select Draw to annotate"
                    } else {
                        "Recording  ·  Use app to scroll"
                    };
                    self.pill(c, w / 2., h - 70., label, None, false)?;
                }
            } else {
                self.paper_hints(c, ms)?;
            }
            if !self.message.is_empty() {
                self.pill(c, x + w / 2., y + 16., &self.message, None, false)?;
            } else if !self.standalone && (390000..420000).contains(&ms) {
                let msg = format!("Saving in {}s  ·  F5 twice to keep going", 420 - ms / 1000);
                self.pill(c, x + w / 2., y + 16., &msg, None, false)?;
            }
        }
        let [tx, ty, tw, th] = self.bar_rect();
        if (!self.hover.is_empty() || (u > tx - 14. && a < tx + tw + 14.))
            && v > ty - 14.
            && b < ty + th + 18.
        {
            self.draw_strip(c, ms)?;
        }
        if fade < 1. {
            c.pop_group_to_source()?;
            c.paint_with_alpha(fade)?;
        }
        c.restore()
    }
    pub fn resize(&mut self, w: i32, h: i32, ms: i64) {
        if self.size != (w, h) && w > 0 && h > 0 {
            self.size = (w, h);
            self.invalidate();
            self.backdrop = None;
            self.buttons.clear();
            if !self.screen && !self.paper.visible.is_empty() {
                self.view_changed = Some(ms);
            }
        }
    }
    pub fn draw(&mut self, ctx: &Context, w: i32, h: i32, ms: i64) {
        if w <= 0 || h <= 0 {
            return;
        }
        self.resize(w, h, ms);
        if let Err(error) = self.paint(ctx, ms) {
            self.invalidate();
            self.backdrop = None;
            self.message(&format!("Could not draw the board ({error})"));
        }
    }
}
