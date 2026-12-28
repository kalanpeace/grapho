//! World-space samples, conservative box assistance, and independent undo stacks.
//! Drawing IDs count by tool across both surfaces, including hidden marks.
use super::*;
use crate::spatial::SpatialIndex;

pub(super) const COLORS: [u32; 5] = [0x1d1d1f, 0xff3b30, 0x007aff, 0x28a745, 0xff9500];
pub(super) type Sample = [i64; 3];
pub(super) type View = [f64; 3];
pub(super) const HOME: View = [0., 0., 1.];

#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub(super) enum Tool {
    Pen,
    Box,
    Arrow,
    Pin,
    Text,
    Pointer,
    Hand,
}
impl Tool {
    pub fn name(self) -> &'static str {
        match self {
            Self::Pen => "pen",
            Self::Box => "box",
            Self::Arrow => "arrow",
            Self::Pin => "pin",
            Self::Text => "text",
            Self::Pointer => "pointer",
            Self::Hand => "hand",
        }
    }
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "pen" => Some(Self::Pen),
            "box" => Some(Self::Box),
            "arrow" => Some(Self::Arrow),
            "pin" => Some(Self::Pin),
            "text" => Some(Self::Text),
            _ => None,
        }
    }
}

#[derive(Default)]
pub(super) struct Counts([usize; 5]);
impl Counts {
    fn id(&mut self, tool: Tool) -> String {
        let (index, prefix) = match tool {
            Tool::Box => (0, 'b'),
            Tool::Arrow => (1, 'a'),
            Tool::Pen => (2, 'p'),
            Tool::Pin => (3, 'm'),
            Tool::Text => (4, 't'),
            Tool::Hand | Tool::Pointer => return String::new(),
        };
        self.0[index] += 1;
        format!("{prefix}{}", self.0[index])
    }
}

pub(super) struct Mark {
    pub id: String,
    pub points: Vec<Sample>,
    pub extent: [i64; 4],
    pub tool: Tool,
    pub width: i64,
    pub color: u32,
    pub label: String,
    pub font: i64,
}

pub(super) fn font_size(width: i64) -> i64 {
    match width {
        2 => 16,
        8 => 32,
        _ => 22,
    }
}

impl Mark {
    pub fn begin(first: Sample, tool: Tool, width: i64, color: u32) -> Self {
        let [x, y, _] = first;
        Self {
            id: String::new(),
            points: vec![first],
            extent: [x, y, x, y],
            tool,
            width,
            color,
            label: String::new(),
            font: font_size(width),
        }
    }

    pub fn append(&mut self, p: Sample) {
        let [x, y, _] = p;
        let [a, b, u, v] = self.extent;
        self.extent = [a.min(x), b.min(y), u.max(x), v.max(y)];
        self.points.push(p);
    }

    // Explicit shape tools have one movable endpoint. Recompute their bounds
    // from the two final samples, excluding intermediate pointer positions.
    pub fn endpoint(&mut self, p: Sample) {
        let [x, y, _] = self.points[0];
        self.points.truncate(1);
        self.extent = [x, y, x, y];
        self.append(p);
    }

    fn read(row: &Value) -> Option<Self> {
        let tool = Tool::parse(row["tool"].as_str()?)?;
        let width = row["width"].as_i64().unwrap_or(4).clamp(1, 128);
        let color = row["color"]
            .as_str()
            .and_then(|c| c.strip_prefix('#'))
            .and_then(|c| u32::from_str_radix(c, 16).ok())
            .unwrap_or(COLORS[0]);
        let mut points = row["points"].as_array()?.iter().map(|p| {
            Some([
                p[0].as_f64()?.round_ties_even() as i64,
                p[1].as_f64()?.round_ties_even() as i64,
                p[2].as_i64().unwrap_or(0),
            ])
        });
        let mut m = Self::begin(points.next()??, tool, width, color);
        m.points.reserve(points.len());
        for point in points {
            m.append(point?);
        }
        if tool == Tool::Text {
            m.label = row["text"].as_str().unwrap_or("").replace('\0', "");
            m.font = row["font_px"]
                .as_i64()
                .unwrap_or(font_size(width))
                .clamp(1, 512);
            m.extent = read_extent(&row["extent"])
                .or_else(|| m.text_extent().ok())
                .unwrap_or(m.extent);
        }
        Some(m)
    }

    pub fn event(
        &mut self,
        surface: &str,
        ms: i64,
        view: View,
        size: (i32, i32),
        assist: bool,
    ) -> Value {
        let z = view[2];
        let [x, y, u, v] = self.extent;
        let mut raw_points = None;
        if self.tool == Tool::Pen && assist && self.rectangle(z) {
            let t0 = self.points[0][2];
            let t1 = self.points[self.points.len() - 1][2];
            self.tool = Tool::Box;
            raw_points = Some(std::mem::replace(
                &mut self.points,
                vec![[x, y, t0], [u, v, t1]],
            ));
        } else if matches!(self.tool, Tool::Box | Tool::Arrow)
            && (u as f64 - x as f64).hypot(v as f64 - y as f64) * z < 4.
        {
            self.tool = Tool::Pin;
        }
        let mut row = json!({"ms":ms,"surface":surface,"action":"draw","tool":self.tool.name(),
            "width":self.width,"color":format!("#{:06x}",self.color),"size":size,
            "points":self.points,"extent":self.extent});
        if surface == "sketch" {
            row["view"] = json!(view);
        }
        if let Some(raw) = raw_points {
            row["assisted"] = Value::Bool(true);
            row["raw_points"] = json!(raw);
        }
        if self.tool == Tool::Text {
            row["text"] = json!(self.label);
            row["font_px"] = json!(self.font);
        }
        row
    }

    // Measure closure in display pixels. Bound the work to 96 ordered
    // samples and reject shortcuts, crossed diagonals and retraced loops.
    pub fn rectangle(&self, zoom: f64) -> bool {
        let [x, y, u, v] = self.extent.map(|n| n as f64);
        let (w, h) = (u - x, v - y);
        let n = self.points.len();
        if n < 5 || w.min(h) * zoom < 26. {
            return false;
        }
        let [mut a, mut b, _] = self.points[n - 1].map(|n| n as f64);
        let [sx, sy, _] = self.points[0].map(|n| n as f64);
        if (a - sx).hypot(b - sy) > (7. / zoom).max(0.21 * w.min(h)) {
            return false;
        }
        let (mut area, mut length, mut corners) = (0., 0., 0u8);
        for i in 0..n.min(96) {
            let j = if n <= 96 {
                i
            } else {
                ((i * (n - 1)) as f64 / 95.).round_ties_even() as usize
            };
            let [px, py, _] = self.points[j].map(|n| n as f64);
            let (dx, dy) = ((px - x).min(u - px) / w, (py - y).min(v - py) / h);
            let (mx, my) = ((px + a) / 2., (py + b) / 2.);
            if dx.min(dy) > 0.14 || ((mx - x).min(u - mx) / w).min((my - y).min(v - my) / h) > 0.16
            {
                return false;
            }
            if dx <= 0.14 && dy <= 0.14 {
                corners |= 1 << ((px > x + w / 2.) as usize + 2 * (py > y + h / 2.) as usize);
            }
            area += (a - x) * (py - y) - (b - y) * (px - x);
            length += (px - a).hypot(py - b);
            (a, b) = (px, py);
        }
        corners == 15
            && (0.83..=1.08).contains(&(area.abs() / (2. * w * h)))
            && (0.88..=1.35).contains(&(length / (2. * (w + h))))
    }
}

fn read_extent(v: &Value) -> Option<[i64; 4]> {
    Some([
        v[0].as_i64()?,
        v[1].as_i64()?,
        v[2].as_i64()?,
        v[3].as_i64()?,
    ])
}

pub(super) struct Board {
    pub visible: Vec<Mark>,
    undone: Vec<Mark>,
    erased: Vec<Mark>,
    pub index: SpatialIndex,
}
impl Board {
    pub fn new() -> Self {
        Self {
            visible: Vec::new(),
            undone: Vec::new(),
            erased: Vec::new(),
            index: SpatialIndex::new(),
        }
    }
    fn push(&mut self, m: Mark) {
        self.index.push(Some(m.extent.map(|n| n as f64)));
        self.visible.push(m);
    }
    pub fn add(&mut self, mut m: Mark, counts: &mut Counts) {
        m.id = counts.id(m.tool);
        self.push(m);
        self.undone.clear();
    }
    pub fn edit(&mut self, action: &str) {
        match action {
            "undo" => {
                if let Some(m) = self.visible.pop() {
                    self.index.pop();
                    self.undone.push(m);
                }
            }
            "redo" => {
                if let Some(m) = self.undone.pop() {
                    self.push(m);
                }
            }
            "clear" => {
                self.index.clear();
                self.visible.clear();
                self.undone.clear();
                self.erased.clear();
            }
            _ => (),
        }
    }
    pub fn replay(&mut self, row: &Value, counts: &mut Counts) {
        match row["action"].as_str() {
            Some("draw") => {
                if let Some(m) = Mark::read(row) {
                    self.add(m, counts);
                }
            }
            Some(op @ ("erase" | "restore")) => {
                let apply = if op == "erase" {
                    crate::evidence::erase
                } else {
                    crate::evidence::restore
                };
                if apply(&mut self.visible, &mut self.erased, row).is_some() {
                    // Positions above this mark moved.
                    self.index.clear();
                    for m in &self.visible {
                        self.index.push(Some(m.extent.map(|n| n as f64)));
                    }
                }
            }
            Some(op) => self.edit(op),
            None => (),
        }
    }
    pub fn fit(&self, (w, h): (i32, i32), keep: bool) -> View {
        let Some([x, y, u, v]) = self.index.bounds() else {
            return HOME;
        };
        let (w, h) = (w as f64, h as f64);
        if keep && x >= 18. && y >= 18. && u <= w - 18. && v <= h - 18. {
            return HOME;
        }
        let z = 1f64.min(w / (u - x + 100.)).min(h / (v - y + 100.));
        [(x + u - w / z) / 2., (y + v - h / z) / 2., z]
    }
}
