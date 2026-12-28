//! GTK-independent Voice Sketch canvas. Input is in logical display pixels
//! and milliseconds since session start. The caller owns all file and device IO.
mod ink;
mod paint;
#[cfg(test)]
mod tests;
mod ui;

use cairo::{Context, Format, ImageSurface};
use ink::*;
use paint::{apply, Brush, Cache};
pub use paint::{checkpoint, preview};
use serde_json::{json, Value};

type Rect = [f64; 4];
type Pixels = (i32, i32, i32, i32);
type Paint = Result<(), cairo::Error>;

fn contains([a, b, w, h]: Rect, x: f64, y: f64) -> bool {
    x >= a && y >= b && x < a + w && y < b + h
}

struct Draft {
    mark: Mark,
    size: (i32, i32),
    view: View,
    assist: bool,
}

pub struct Canvas {
    standalone: bool,
    screen: bool,
    available: bool,
    resumable: bool,
    paper: Board,
    overlay: Board,
    counts: Counts,
    size: (i32, i32),
    left: bool,
    tool: Tool,
    width: i64,
    color: u32,
    view: View,
    remainder: (f64, f64),
    view_changed: Option<i64>,
    last_view: Option<(View, (i32, i32))>,
    pan: Option<(f64, f64, u32)>,
    pending: Option<Draft>,
    typing: Option<Draft>,
    backdrop: Option<ImageSurface>,
    cache: Option<Cache>,
    brush: Option<Brush>,
    damage: Option<Pixels>,
    opened: i64,
    offered: bool,
    toast: Option<i64>,
    buttons: Vec<(&'static str, Rect)>,
    hover: &'static str,
    pressed: (&'static str, i64),
    over_bar: bool,
    message: String,
    events: Vec<Value>,
    actions: Vec<String>,
}
impl Canvas {
    pub fn new(standalone: bool) -> Self {
        Self {
            standalone,
            screen: false,
            available: true,
            resumable: false,
            paper: Board::new(),
            overlay: Board::new(),
            counts: Counts::default(),
            size: (980, 640),
            left: false,
            tool: Tool::Pen,
            width: 4,
            color: COLORS[0],
            view: HOME,
            remainder: (0., 0.),
            view_changed: None,
            last_view: None,
            pan: None,
            pending: None,
            typing: None,
            backdrop: None,
            cache: None,
            brush: None,
            damage: None,
            opened: 0,
            offered: false,
            toast: None,
            buttons: Vec::new(),
            hover: "",
            pressed: ("", 0),
            over_bar: false,
            message: String::new(),
            events: Vec::new(),
            actions: Vec::new(),
        }
    }
    pub fn screen(&self) -> bool {
        self.screen
    }
    pub fn passthrough(&self) -> bool {
        self.screen && self.tool == Tool::Pointer
    }
    pub fn typing(&self) -> bool {
        self.typing.is_some()
    }
    pub fn set_resumable(&mut self, enabled: bool) {
        self.resumable = enabled;
    }
    pub fn set_screen_available(&mut self, enabled: bool) {
        self.available = enabled;
        if !enabled {
            self.toast = None;
        }
    }
    pub fn message(&mut self, text: &str) {
        self.message = text.replace('\0', "");
    }
    pub fn take_actions(&mut self) -> Vec<String> {
        std::mem::take(&mut self.actions)
    }
    pub fn take_events(&mut self) -> Vec<Value> {
        std::mem::take(&mut self.events)
    }

    /// After motion, None requests a full redraw. An empty rectangle needs no paint.
    pub fn take_damage(&mut self) -> Option<Pixels> {
        self.damage.take()
    }
    pub fn cursor(&self) -> &'static str {
        if self.pan.is_some() {
            "grabbing"
        } else if !self.hover.is_empty() {
            "pointer"
        } else if self.over_bar {
            "default"
        } else if self.tool == Tool::Hand {
            "grab"
        } else if self.tool == Tool::Text {
            "text"
        } else {
            "crosshair"
        }
    }
    pub fn animating(&self, ms: i64) -> bool {
        ms - self.opened < 270 || self.toast_visible(ms) || ms < self.pressed.1
    }
    fn toast_visible(&self, ms: i64) -> bool {
        !self.screen && self.available && self.toast.is_some_and(|t| (0..6000).contains(&(ms - t)))
    }
    fn board(&self) -> &Board {
        if self.screen {
            &self.overlay
        } else {
            &self.paper
        }
    }
    fn camera(&self) -> View {
        if self.screen {
            HOME
        } else {
            self.view
        }
    }
    fn surface(&self) -> &'static str {
        if self.screen {
            "screen"
        } else {
            "sketch"
        }
    }
    fn invalidate(&mut self) {
        self.brush = None;
        self.cache = None;
        self.remainder = (0., 0.);
    }

    /// Replay a session after the owner has persisted any resumed marks.
    /// Restoring events never starts a capture or emits a second copy.
    pub fn restore(&mut self, events: &[Value]) {
        self.paper = Board::new();
        self.overlay = Board::new();
        self.counts = Counts::default();
        self.pending = None;
        self.typing = None;
        self.pan = None;
        self.invalidate();
        self.resumable = false;
        for e in events {
            let board = match e["surface"].as_str() {
                Some("sketch") => &mut self.paper,
                Some("screen") => &mut self.overlay,
                _ => continue,
            };
            board.replay(e, &mut self.counts);
        }
        self.view = self.paper.fit(self.paper_size(), true);
        self.view_changed = None;
        self.last_view = Some((self.view, self.paper_size()));
    }

    fn point(&self, x: f64, y: f64, ms: i64) -> Sample {
        let [a, b, w, h] = self.area();
        let [left, top, z] = self.camera();
        [
            (left + (x - a).clamp(0., w) / z).round_ties_even() as i64,
            (top + (y - b).clamp(0., h) / z).round_ties_even() as i64,
            ms,
        ]
    }
    fn shift_view(&mut self, dx: f64, dy: f64, ms: i64) {
        // Carry subpixel trackpad deltas forward. Integer moves let the cache
        // shift without resampling, even at fractional zoom.
        let (u, v) = (dx + self.remainder.0, dy + self.remainder.1);
        let (dx, dy) = (u.round_ties_even(), v.round_ties_even());
        self.remainder = (u - dx, v - dy);
        if dx != 0. || dy != 0. {
            self.view[0] += dx / self.view[2];
            self.view[1] += dy / self.view[2];
            self.view_changed = Some(ms);
        }
    }
    fn zoom(&mut self, scale: f64, u: f64, v: f64, ms: i64) {
        let [x, y, z] = self.view;
        let new = scale.clamp(0.001, 5.);
        self.view = [x + u / z - u / new, y + v / z - v / new, new];
        self.invalidate();
        self.view_changed = Some(ms);
    }
    pub fn scroll(&mut self, dx: f64, dy: f64, ctrl: bool, x: f64, y: f64, ms: i64) {
        if self.screen
            || self.pan.is_some()
            || self.pending.is_some()
            || !dx.is_finite()
            || !dy.is_finite()
            || !contains(self.area(), x, y)
        {
            return;
        }
        if ctrl {
            let [a, b, _, _] = self.area();
            self.zoom(
                self.view[2] * 1.2f64.powf(-dy.clamp(-10., 10.)),
                x - a,
                y - b,
                ms,
            );
        } else {
            self.shift_view(dx * 68., dy * 68., ms);
        }
    }

    /// Called by the panel clock. Record one settled viewport, including up to
    /// six nearby IDs, instead of a stream of intermediate scroll positions.
    pub fn tick(&mut self, ms: i64) {
        if self.pan.is_none()
            && self.pending.is_none()
            && self.view_changed.is_some_and(|t| ms - t >= 100)
        {
            self.log_view(ms);
        }
    }
    fn log_view(&mut self, ms: i64) {
        if self.screen || self.view_changed.take().is_none() {
            return;
        }
        let size = self.paper_size();
        if self.last_view.replace((self.view, size)) == Some((self.view, size))
            || self.paper.visible.is_empty()
        {
            return;
        }
        let [x, y, z] = self.view;
        let bounds = [x, y, x + size.0 as f64 / z, y + size.1 as f64 / z];
        let nearby: Vec<_> = self
            .paper
            .index
            .positions(bounds, true, 6)
            .into_iter()
            .map(|i| &self.paper.visible[i].id)
            .collect();
        self.events
            .push(json!({"ms":ms,"surface":"sketch","action":"view",
            "view":self.view,"size":size,"in_view":nearby}));
    }

    pub fn press(&mut self, x: f64, y: f64, button: u32, ms: i64) {
        self.press_shift(x, y, button, false, ms);
    }
    pub fn press_shift(&mut self, x: f64, y: f64, button: u32, shift: bool, ms: i64) {
        if !x.is_finite() || !y.is_finite() {
            return;
        }
        if button == 3 {
            if !self.passthrough() {
                self.action("undo", ms);
            }
            return;
        }
        if self.pan.is_some() || self.pending.is_some() {
            return;
        }
        if button == 1 {
            let key = self.hit(x, y, ms);
            if !key.is_empty() {
                self.pressed = (key, ms + 140);
                self.action(key, ms);
                return;
            }
        } else if button != 2 || self.screen {
            return;
        }
        if self.passthrough() || contains(self.bar_rect(), x, y) {
            return;
        }
        if !contains(self.area(), x, y) {
            if !self.screen && button == 1 {
                self.actions.push("drag".into());
            }
            return;
        }
        if !self.screen && (button == 2 || self.tool == Tool::Hand) {
            self.pan = Some((x, y, button));
            return;
        }
        self.toast = None;
        self.buttons.clear();
        self.commit_text(ms);
        let p = self.point(x, y, ms);
        let [_, _, w, h] = self.area();
        let draft = Draft {
            mark: Mark::begin(p, self.tool, self.width, self.color),
            size: (w as i32, h as i32),
            view: self.camera(),
            assist: !shift,
        };
        if self.tool == Tool::Text {
            self.typing = Some(draft);
            return;
        }
        if self.tool == Tool::Pen {
            // Do not bake into a stale viewport if the press beats a queued pan redraw.
            if let Some(cache) = self.cache.as_ref().filter(|cache| cache.view == draft.view) {
                self.brush = Brush::new(cache, &draft.mark, self.screen).ok();
                if self
                    .brush
                    .as_ref()
                    .is_some_and(|brush| brush.segment(p, p).is_err())
                {
                    self.invalidate();
                }
            }
        }
        self.pending = Some(draft);
    }
    pub fn motion(&mut self, x: f64, y: f64, ms: i64) {
        self.damage = Some((0, 0, 0, 0));
        if !x.is_finite() || !y.is_finite() {
            return;
        }
        if let Some((a, b, button)) = self.pan {
            self.shift_view(a - x, b - y, ms);
            self.pan = Some((x, y, button));
            self.damage = None;
            return;
        }
        if self.pending.is_none() {
            let hover = self.hit(x, y, ms);
            self.over_bar = contains(self.bar_rect(), x, y);
            if self.hover != hover {
                self.hover = hover;
                self.damage = None;
            }
            return;
        }
        let point = self.point(x, y, ms);
        let d = self.pending.as_mut().unwrap();
        if d.mark.tool != Tool::Pen {
            d.mark.endpoint(point);
            self.damage = None;
            return;
        }
        let prev = d.mark.points[d.mark.points.len() - 1];
        if prev[..2] == point[..2] {
            return;
        }
        d.mark.append(point);
        self.damage = None;
        if let Some(brush) = &self.brush {
            if brush.segment(prev, point).is_err() {
                self.invalidate();
                return;
            }
            let [left, top, z] = self.camera();
            let [a, b, _, _] = self.area();
            let window = |[x, y, _]: Sample| (a + (x as f64 - left) * z, b + (y as f64 - top) * z);
            let (x, y) = window(prev);
            let (u, v) = window(point);
            let pad = self.width as f64 * z + 8.;
            self.damage = Some((
                (x.min(u) - pad).floor() as i32,
                (y.min(v) - pad).floor() as i32,
                ((x - u).abs() + 2. * pad).ceil() as i32 + 1,
                ((y - v).abs() + 2. * pad).ceil() as i32 + 1,
            ));
        }
    }
    pub fn release(&mut self, x: f64, y: f64, button: u32, ms: i64) {
        if let Some((_, _, active)) = self.pan {
            if active == button {
                self.motion(x, y, ms);
                self.pan = None;
            }
        } else if button == 1 && self.pending.is_some() {
            self.motion(x, y, ms);
            self.commit_pending(ms);
        }
    }
    fn commit_pending(&mut self, ms: i64) {
        if let Some(d) = self.pending.take() {
            self.commit(d, ms);
        }
    }
    fn commit_text(&mut self, ms: i64) {
        let Some(mut d) = self.typing.take() else {
            return;
        };
        d.mark.label.truncate(d.mark.label.trim_end().len());
        if d.mark.label.is_empty() {
            return;
        }
        if let Ok(extent) = d.mark.text_extent() {
            d.mark.extent = extent;
        }
        self.commit(d, ms);
    }
    fn commit(&mut self, mut d: Draft, ms: i64) {
        let baked = self.brush.take().is_some();
        let event = d.mark.event(self.surface(), ms, d.view, d.size, d.assist);
        if baked && d.mark.tool != Tool::Pen {
            // Replace the transient freehand pixels with the assisted rectangle.
            self.invalidate();
        } else if !baked {
            if let Some(cache) = &self.cache {
                if cache.view != self.camera()
                    || Context::new(&cache.image)
                        .and_then(|c| {
                            apply(&c, cache.view);
                            d.mark.stroke(&c, self.screen, false)
                        })
                        .is_err()
                {
                    self.invalidate();
                }
            }
        }
        if self.screen {
            self.overlay.add(d.mark, &mut self.counts);
        } else {
            if self.paper.visible.is_empty() {
                self.last_view = Some((d.view, d.size));
            }
            self.paper.add(d.mark, &mut self.counts);
        }
        self.events.push(event);
    }
    fn edit(&mut self, op: &str, ms: i64, reason: Option<&str>) {
        let mut event = json!({"ms":ms,"surface":self.surface(),"action":op});
        if let Some(r) = reason {
            event["reason"] = json!(r);
        }
        let board = if self.screen {
            &mut self.overlay
        } else {
            &mut self.paper
        };
        board.edit(op);
        self.events.push(event);
        self.invalidate();
    }

    /// GTK supplies the clipboard only on an explicit paste while typing.
    pub fn paste(&mut self, text: &str) {
        if let Some(d) = &mut self.typing {
            d.mark
                .label
                .extend(text.chars().filter(|ch| !matches!(ch, '\r' | '\0')));
        }
    }
    pub fn key(&mut self, key: &str, ctrl: bool, shift: bool, ms: i64) {
        let lower = key.to_ascii_lowercase();
        let name = lower.as_str();
        if let Some(d) = &mut self.typing {
            match name {
                "escape" => self.commit_text(ms),
                "return" | "kp_enter" | "\r" | "\n" if shift => d.mark.label.push('\n'),
                "return" | "kp_enter" | "\r" | "\n" => self.commit_text(ms),
                "backspace" | "\u{8}" => {
                    d.mark.label.pop();
                }
                "z" if ctrl => self.typing = None,
                "space" if !ctrl => d.mark.label.push(' '),
                _ if !ctrl && key.chars().count() == 1 && !key.chars().any(char::is_control) => {
                    d.mark.label.push_str(key)
                }
                _ => (),
            }
            return;
        }
        let op = if ctrl {
            match name {
                "z" if shift => "redo",
                "z" => "undo",
                "y" => "redo",
                "0" => "reset",
                "=" | "+" | "equal" | "plus" => "plus",
                "minus" | "-" => "minus",
                _ => return,
            }
        } else {
            match name {
                "d" | "p" => "pen",
                "t" => "text",
                "h" => "hand",
                "f" => "fit",
                "s" | "escape" if self.screen => "sketch",
                "s" => "screen",
                "escape" if self.toast_visible(ms) => "dismiss",
                "1" => "color0",
                "2" => "color1",
                "3" => "color2",
                "4" => "color3",
                "5" => "color4",
                _ => return,
            }
        };
        self.action(op, ms);
    }
    pub fn action(&mut self, op: &str, ms: i64) {
        if op == "offer" {
            if self.available && !self.screen && !self.offered {
                self.toast = Some(ms);
                self.offered = true;
            }
            return;
        }
        if op == "leave" {
            self.hover = "";
            self.over_bar = false;
            return;
        }
        if matches!(op, "screen_close" | "dismiss") {
            self.toast = None;
            self.buttons.clear();
            return;
        }
        if op == "screen" && !self.available {
            self.message("Screen recording is unavailable");
            return;
        }
        if self.screen && matches!(op, "hand" | "fit" | "reset" | "plus" | "minus" | "resume") {
            return;
        }
        if op == "cancel" {
            self.actions.push(op.into());
            return;
        }
        self.commit_pending(ms);
        self.pan = None;
        self.message.clear();
        if !op.starts_with("color") && !op.starts_with("weight") {
            self.commit_text(ms);
        }
        match op {
            "screen" if !self.screen => {
                self.log_view(ms);
                self.change_mode(true, ms);
            }
            "back" | "sketch" if self.screen => {
                self.edit("clear", ms, Some("screen_closed"));
                self.change_mode(false, ms);
            }
            "pointer" if self.screen => {
                if self.passthrough() {
                    self.tool = Tool::Pen;
                } else {
                    // App scrolling changes the meaning of screen positions.
                    // Preserve the existing marks in history only.
                    self.edit("clear", ms, Some("interact"));
                    self.tool = Tool::Pointer;
                }
            }
            "finish" | "flush" => {
                self.log_view(ms);
                if op == "finish" {
                    self.actions.push(op.into());
                }
            }
            "resume" if self.resumable && self.paper.visible.is_empty() => {
                self.toast = None;
                self.buttons.clear();
                self.tool = Tool::Pen;
                self.actions.push(op.into());
            }
            "swap" => {
                self.left = !self.left;
                self.backdrop = None;
                self.buttons.clear();
                self.hover = "";
            }
            "hand" => self.tool = Tool::Hand,
            "fit" => {
                self.view = self.paper.fit(self.paper_size(), false);
                self.view_changed = Some(ms);
                self.invalidate();
            }
            "plus" | "minus" | "reset" => {
                let scale = match op {
                    "plus" => self.view[2] * 1.25,
                    "minus" => self.view[2] * 0.8,
                    _ => 1.,
                };
                let (w, h) = self.paper_size();
                self.zoom(scale, w as f64 / 2., h as f64 / 2., ms);
            }
            "undo" | "redo" | "clear" => self.edit(op, ms, None),
            "weight0" => self.width = 2,
            "weight1" => self.width = 4,
            "weight2" => self.width = 8,
            _ => {
                if let Some(tool) = Tool::parse(op) {
                    self.tool = tool;
                }
                if let Some(color) = op
                    .strip_prefix("color")
                    .and_then(|s| s.parse::<usize>().ok())
                    .and_then(|i| COLORS.get(i))
                {
                    self.color = *color;
                }
            }
        }
        if let Some(d) = &mut self.typing {
            d.mark.width = self.width;
            d.mark.color = self.color;
            d.mark.font = font_size(self.width);
        }
    }
    fn change_mode(&mut self, screen: bool, ms: i64) {
        self.screen = screen;
        self.tool = Tool::Pen;
        self.opened = ms;
        self.toast = None;
        self.hover = "";
        self.buttons.clear();
        self.invalidate();
        self.backdrop = None;
    }
}
