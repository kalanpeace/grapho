//! What is on the active surface now: boxes, arrows, rings, notes and empty
//! space. Agents read it as a map and place new ink by name. Geometry and
//! words only, never what a drawing means. Built from ink the live reader can
//! already return, and only from marks that are still visible.
use crate::{
    evidence::{self, Ink},
    paths,
};
use serde_json::{json, Map, Value};
use std::io::Read;

pub type Point = [f64; 2];
/// Left, top, right, bottom.
type Rect = [f64; 4];

const MAX_LOG: u64 = 32 * 1024 * 1024;
const MAX_ROWS: usize = 80;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Box,
    Text,
    Ring,
    Arrow,
    Line,
    /// A tick, a letter or anything else that was not recognized.
    Other,
    /// Belongs to another mark, such as the head of a drawn arrow.
    Part,
}

#[derive(Clone, Debug)]
struct Item {
    id: String,
    kind: Kind,
    rect: Rect,
    text: String,
    color: &'static str,
    agent: bool,
    /// An arrow with a head at each end.
    both: bool,
    /// Highlighter ink.
    marker: bool,
    /// One screen point when it was drawn. Judging a mark by the zoom at which
    /// it was made keeps the map the same while the person zooms around.
    unit: f64,
    line: Vec<Point>,
    /// Items inside a ring, or the box that holds a text.
    holds: Vec<usize>,
    inside: Option<usize>,
    /// The ring around this one item.
    ring: Option<usize>,
}

#[derive(Default)]
pub struct Scene {
    items: Vec<Item>,
    /// Screen points to paper units. Zooming out makes this larger.
    unit: f64,
    view: Rect,
    covered: Vec<Rect>,
}

fn list(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
fn four(v: &Value) -> Option<Rect> {
    let n: Vec<f64> = list(v).iter().filter_map(Value::as_f64).collect();
    n.try_into().ok()
}
fn corners(v: &Value) -> Option<Rect> {
    four(v).map(|[x, y, w, h]| [x, y, x + w, y + h])
}
fn grow(r: Rect, by: f64) -> Rect {
    [r[0] - by, r[1] - by, r[2] + by, r[3] + by]
}
fn center(r: Rect) -> Point {
    [(r[0] + r[2]) / 2., (r[1] + r[3]) / 2.]
}
fn area(r: Rect) -> f64 {
    (r[2] - r[0]).max(0.) * (r[3] - r[1]).max(0.)
}
fn has(r: Rect, p: Point) -> bool {
    r[0] <= p[0] && p[0] <= r[2] && r[1] <= p[1] && p[1] <= r[3]
}
fn within(outer: Rect, r: Rect) -> bool {
    outer[0] <= r[0] && outer[1] <= r[1] && outer[2] >= r[2] && outer[3] >= r[3]
}
fn meets(a: Rect, b: Rect) -> bool {
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}
/// Like `meets`, but a flat line on the edge counts.
fn gapless(a: Rect, b: Rect) -> bool {
    a[0] <= b[2] && b[0] <= a[2] && a[1] <= b[3] && b[1] <= a[3]
}
fn far(a: Point, b: Point) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}
fn gap(r: Rect, p: Point) -> f64 {
    let x = (r[0] - p[0]).max(p[0] - r[2]).max(0.);
    let y = (r[1] - p[1]).max(p[1] - r[3]).max(0.);
    x.hypot(y)
}
fn between(a: Rect, b: Rect) -> f64 {
    let x = (a[0] - b[2]).max(b[0] - a[2]).max(0.);
    let y = (a[1] - b[3]).max(b[1] - a[3]).max(0.);
    x.hypot(y)
}
fn bounds(line: &[Point]) -> Rect {
    line.iter()
        .fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |r, p| {
            [
                r[0].min(p[0]),
                r[1].min(p[1]),
                r[2].max(p[0]),
                r[3].max(p[1]),
            ]
        })
}
fn length(line: &[Point]) -> f64 {
    line.windows(2).map(|w| far(w[0], w[1])).sum()
}
/// Liang–Barsky. Does the segment touch the rectangle?
fn cuts(a: Point, b: Point, r: Rect) -> bool {
    let (mut lo, mut hi) = (0f64, 1f64);
    for i in 0..2 {
        let d = b[i] - a[i];
        if d.abs() < 1e-9 {
            if a[i] < r[i] || a[i] > r[i + 2] {
                return false;
            }
            continue;
        }
        let (s, t) = ((r[i] - a[i]) / d, (r[i + 2] - a[i]) / d);
        lo = lo.max(s.min(t));
        hi = hi.min(s.max(t));
    }
    lo <= hi
}
fn crosses(a: Point, b: Point, c: Point, d: Point) -> bool {
    let turn = |p: Point, q: Point, r: Point| {
        (q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0])
    };
    turn(a, b, c) * turn(a, b, d) < 0. && turn(c, d, a) * turn(c, d, b) < 0.
}
/// Do two segments run on top of each other?
fn along(a: Point, b: Point, c: Point, d: Point, by: f64) -> bool {
    let size = far(a, b).max(1e-6);
    let v = [(b[0] - a[0]) / size, (b[1] - a[1]) / size];
    let side = |p: Point| ((p[0] - a[0]) * v[1] - (p[1] - a[1]) * v[0]).abs();
    let on = |p: Point| (p[0] - a[0]) * v[0] + (p[1] - a[1]) * v[1];
    let (s, t) = (on(c), on(d));
    side(c) < by && side(d) < by && s.max(t).min(size) - s.min(t).max(0.) > 2. * by
}
fn surrounds(line: &[Point], p: Point) -> bool {
    let mut inside = false;
    let mut a = line[line.len() - 1];
    for &b in line {
        if (a[1] > p[1]) != (b[1] > p[1])
            && p[0] < a[0] + (p[1] - a[1]) * (b[0] - a[0]) / (b[1] - a[1])
        {
            inside = !inside;
        }
        a = b;
    }
    inside
}
/// The same closure, area and travel test as the app's own circle check.
fn closed(line: &[Point], r: Rect, unit: f64) -> bool {
    let (w, h) = (r[2] - r[0], r[3] - r[1]);
    let (short, last) = (w.min(h), line[line.len() - 1]);
    if line.len() < 8
        || short < 10. * unit
        || (far(line[0], last) > (10. * unit).max(short * 0.42)
            && ((last[0] - line[0][0]) / w).hypot((last[1] - line[0][1]) / h) > 0.32)
    {
        return false;
    }
    let mut twice = 0.;
    let mut a = last;
    for &p in line {
        twice += (p[0] - a[0]) * (p[1] + a[1]);
        a = p;
    }
    twice.abs() / 2. >= w * h * 0.42 && length(line) <= (w + h) * 2.6
}

/// Label width in ems at the app's system font, for space to ~ and rounded up.
const WIDTHS: [u8; 95] = [
    23, 28, 43, 61, 61, 86, 68, 27, 34, 34, 43, 61, 25, 44, 25, 28, 61, 45, 58, 60, 62, 59, 62, 55,
    61, 62, 25, 25, 61, 61, 61, 49, 89, 65, 62, 69, 69, 57, 54, 72, 71, 24, 51, 62, 54, 84, 71, 74,
    60, 74, 62, 61, 60, 71, 64, 94, 65, 63, 63, 34, 28, 34, 61, 55, 49, 52, 58, 52, 58, 53, 32, 57,
    56, 22, 22, 51, 22, 83, 55, 55, 57, 57, 34, 49, 32, 55, 50, 74, 49, 51, 49, 34, 23, 34, 61,
];
/// Too wide is safe. Other scripts and emoji get a full em or more.
fn wide(text: &str) -> f64 {
    let em = |c: char| match (c as usize).checked_sub(32).and_then(|i| WIDTHS.get(i)) {
        Some(&n) => f64::from(n) / 100.,
        None if c.is_alphabetic() && (c as u32) < 0x250 => 0.8,
        None => 1.3,
    };
    text.chars().map(em).sum::<f64>() * 22.
}
/// Scripts without spaces, and long addresses, break where they have to.
fn broken(word: &str, limit: f64) -> Vec<String> {
    let mut parts = vec![String::new()];
    let mut size = 0.;
    for c in word.chars() {
        let w = wide(c.encode_utf8(&mut [0; 4]));
        if size + w > limit && size > 0. {
            parts.push(String::new());
            size = 0.;
        }
        size += w;
        parts.last_mut().unwrap().push(c);
    }
    parts
}
fn wrap(text: &str, limit: f64) -> Vec<String> {
    let mut lines: Vec<String> = vec![];
    for word in text.split_whitespace().flat_map(|w| broken(w, limit)) {
        let word = word.as_str();
        match lines.last_mut() {
            Some(l) if wide(l) + wide(word) + 5. <= limit => {
                l.push(' ');
                l.push_str(word);
            }
            _ => lines.push(word.into()),
        }
    }
    lines
}

fn color(v: &Value) -> &'static str {
    match v.as_str().unwrap_or_default().to_ascii_uppercase().as_str() {
        "#2068D6" => "blue",
        "#D04535" => "red",
        "#147A63" => "green",
        "#20242A" => "black",
        _ => "other",
    }
}

/// The visible marks of one surface, with the ids that the live reader uses.
fn visible(rows: &[Value], surface: &str) -> Vec<(String, Value)> {
    let mut ink = Ink::new();
    let (mut shown, mut removed, mut erased) = (vec![], vec![], vec![]);
    let mut marks: Vec<Value> = vec![];
    for row in rows {
        ink.append(row);
        if row["surface"] != surface {
            continue;
        }
        match row["action"].as_str().unwrap_or_default() {
            "draw" if !list(&row["points"]).is_empty() => {
                evidence::place(&mut shown, marks.len(), row);
                marks.push(row.clone());
                removed.clear();
            }
            "undo" => removed.extend(shown.pop()),
            "redo" => shown.extend(removed.pop()),
            "erase" => {
                evidence::erase(&mut shown, &mut erased, row);
            }
            "restore" => {
                evidence::restore(&mut shown, &mut erased, row);
            }
            "move" | "edit" => {
                if let Some(i) = evidence::changed(&shown, row) {
                    evidence::amend(&mut marks[i], row);
                }
            }
            "clear" => {
                shown.clear();
                removed.clear();
                erased.clear();
            }
            _ => {}
        }
    }
    let ids = ink.visible_ids();
    list(&ids[surface])
        .iter()
        .filter_map(Value::as_str)
        .zip(shown)
        .map(|(id, i)| (id.to_owned(), std::mem::take(&mut marks[i])))
        .collect()
}

impl Scene {
    /// Read the open board. `canvas` is the app's current state.
    pub fn open(canvas: &Value) -> Option<Self> {
        Self::read(&paths::live(true)?.0, canvas)
    }

    /// The same, but only while the open board is still the one named by `key`.
    pub fn draft(key: &str, canvas: &Value) -> Option<Self> {
        let (folder, _) = paths::live(true)?;
        let open = folder.file_name()?.to_str()?.strip_prefix(".draft-")?;
        (open == key).then(|| Self::read(&folder, canvas)).flatten()
    }

    fn read(folder: &std::path::Path, canvas: &Value) -> Option<Self> {
        let mut text = String::new();
        match paths::owned(&folder.join("timeline.jsonl")) {
            Ok(file) => {
                let size = file.take(MAX_LOG + 1).read_to_string(&mut text).ok()?;
                if size as u64 > MAX_LOG {
                    return None;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return None,
        }
        // The app may be adding the last line right now.
        let end = text.rfind('\n').map_or(0, |i| i + 1);
        let rows: Vec<Value> = text[..end]
            .lines()
            .map(serde_json::from_str)
            .collect::<Result<_, _>>()
            .ok()?;
        Self::new(&rows, canvas)
    }

    pub fn new(rows: &[Value], canvas: &Value) -> Option<Self> {
        let unit = (canvas["font_px"].as_f64()? / 22.).clamp(0.05, 50.);
        let mut scene = Self {
            unit,
            view: corners(&canvas["viewport"])?,
            covered: list(&canvas["covered"])
                .iter()
                .chain(canvas.get("avoid"))
                .filter_map(corners)
                .chain(list(&canvas["proposed_marks"]).iter().filter_map(|m| {
                    // A suggestion still waiting for the person has its place too.
                    let n = |k: &str| m[k].as_f64();
                    let (x, y) = (n("x")?, n("y")?);
                    match m["kind"].as_str()? {
                        "box" => Some(bounds(&[[x, y], [n("x2")?, n("y2")?]])),
                        "label" => {
                            let w = wide(m["text"].as_str()?) * unit;
                            Some([x, y, x + w, y + 26. * unit])
                        }
                        _ => None,
                    }
                }))
                .collect(),
            ..Self::default()
        };
        for (id, row) in visible(rows, canvas["surface"].as_str()?) {
            scene.add(id, &row);
        }
        scene.recognize();
        Some(scene)
    }

    fn add(&mut self, id: String, row: &Value) {
        let zoom = row["view"][2].as_f64().filter(|z| (0.02..=20.).contains(z));
        let line: Vec<Point> = list(&row["points"])
            .iter()
            .filter_map(|p| Some([p[0].as_f64()?, p[1].as_f64()?]))
            .collect();
        if line.is_empty() {
            return;
        }
        let mut rect = bounds(&line);
        let kind = match row["tool"].as_str() {
            Some("box") => Kind::Box,
            Some("arrow") => Kind::Arrow,
            Some("text") => {
                rect = four(&row["extent"]).unwrap_or(rect);
                Kind::Text
            }
            _ => Kind::Other,
        };
        self.items.push(Item {
            id,
            kind,
            rect,
            text: row["text"].as_str().unwrap_or_default().replace('\n', " "),
            color: color(&row["color"]),
            agent: row["source"] == "agent",
            both: false,
            marker: row["marker"] == true,
            unit: zoom.map_or(self.unit, |z| 1. / z),
            line: if kind == Kind::Text { vec![] } else { line },
            holds: vec![],
            inside: None,
            ring: None,
        });
    }

    fn of(&self, kind: Kind) -> impl Iterator<Item = usize> + '_ {
        (0..self.items.len()).filter(move |&i| self.items[i].kind == kind)
    }

    /// The smallest box around a point.
    fn holder(&self, p: Point, not: usize) -> Option<usize> {
        self.of(Kind::Box)
            .filter(|&i| i != not && has(self.items[i].rect, p))
            .min_by(|&a, &b| area(self.items[a].rect).total_cmp(&area(self.items[b].rect)))
    }

    fn recognize(&mut self) {
        self.join_bends();
        self.find_drawn_boxes();
        self.join_sides();
        for i in 0..self.items.len() {
            if self.items[i].kind == Kind::Text {
                self.items[i].inside = self.holder(center(self.items[i].rect), i);
            } else if self.items[i].kind == Kind::Box {
                let r = self.items[i].rect;
                self.items[i].inside = self
                    .holder(center(r), i)
                    .filter(|&b| within(self.items[b].rect, r));
            }
        }
        self.free_loose_words();
        for i in 0..self.items.len() {
            if self.items[i].kind != Kind::Other {
                continue;
            }
            let (line, r) = (self.items[i].line.clone(), self.items[i].rect);
            let u = self.items[i].unit;
            // A slim loop around two things far apart fills little of its bounds.
            let group = self.group_loop(i);
            if closed(&line, r, u) || group {
                let outer = self.circled(&line, r);
                if !outer.is_empty() {
                    self.items[i].kind = Kind::Ring;
                    // A group ring can go around handwriting too, far from the
                    // one box in it, so it is not the edge of that box.
                    if let ([one], false) = (&outer[..], group) {
                        self.items[*one].ring.get_or_insert(i);
                    }
                    self.items[i].holds = outer;
                }
            } else if let Some(tip) = barb(&line, u) {
                self.items[i].kind = Kind::Arrow;
                self.items[i].line = vec![line[0], tip];
            } else if far(line[0], line[line.len() - 1]) > 0.75 * length(&line)
                && length(&line) >= 24. * u
            {
                self.items[i].kind = Kind::Line;
            }
        }
        self.join_heads();
        for i in 0..self.items.len() {
            if self.items[i].kind == Kind::Line {
                let line = &self.items[i].line;
                self.items[i].line = vec![line[0], line[line.len() - 1]];
            }
        }
    }

    /// Grapho draws a bent arrow as a pen stroke and a last leg. Read it as one.
    fn join_bends(&mut self) {
        for i in 1..self.items.len() {
            let (a, b) = (&self.items[i - 1], &self.items[i]);
            if !(a.agent == b.agent && a.kind == Kind::Other && b.kind == Kind::Arrow)
                || a.color != b.color
                || far(a.line[a.line.len() - 1], b.line[0]) > 1.5 * b.unit
            {
                continue;
            }
            let mut line = a.line.clone();
            line.extend(&b.line);
            self.items[i].rect = bounds(&line);
            self.items[i].line = line;
            self.items[i - 1].kind = Kind::Part;
        }
    }

    /// A loop Grapho drew around a group.
    fn group_loop(&self, i: usize) -> bool {
        let item = &self.items[i];
        item.agent && from_loop_around(&item.line, item.unit)
    }

    /// A closed pen stroke that reaches the corners of its bounds is a box. One
    /// in another color around existing boxes is still a ring. So is the
    /// loop Grapho draws around a group.
    fn find_drawn_boxes(&mut self) {
        for i in 0..self.items.len() {
            let item = &self.items[i];
            let r = item.rect;
            if item.kind != Kind::Other || !closed(&item.line, r, item.unit) {
                continue;
            }
            let near = 0.18 * (r[2] - r[0]).min(r[3] - r[1]);
            let square = [[r[0], r[1]], [r[2], r[1]], [r[0], r[3]], [r[2], r[3]]]
                .iter()
                .filter(|c| item.line.iter().any(|p| far(*p, **c) <= near))
                .count();
            let marks = item.color != "black"
                && self
                    .of(Kind::Box)
                    .any(|b| surrounds(&item.line, center(self.items[b].rect)));
            let group = self.group_loop(i);
            if square >= 3 && !marks && !group {
                self.items[i].kind = Kind::Box;
            }
        }
    }

    /// Many people draw a box as two to four strokes, one after the other.
    fn join_sides(&mut self) {
        for i in 0..self.items.len() {
            for n in (2..=4).rev() {
                let Some(sides) = self.items.get(i..i + n) else {
                    continue;
                };
                let u = sides[0].unit;
                let whole = |s: &Item| s.kind == Kind::Other && !closed(&s.line, s.rect, u);
                if !sides.iter().all(whole) || sides.iter().any(|s| s.color != sides[0].color) {
                    continue;
                }
                let points: Vec<Point> = sides.iter().flat_map(|s| s.line.clone()).collect();
                let r = bounds(&points);
                let (w, h) = (r[2] - r[0], r[3] - r[1]);
                if w < 40. * u || h < 28. * u {
                    continue;
                }
                // Every point is on the frame, and all four sides are drawn.
                let near = 5. * u + 0.08 * w.min(h);
                let inner = grow(r, -near);
                if points.iter().any(|p| has(inner, *p)) {
                    continue;
                }
                let drawn = |k: usize| {
                    let along = 1 - k % 2;
                    let on = |l: &&[Point]| l.iter().all(|p| (p[k % 2] - r[k]).abs() <= near);
                    let inked: f64 = sides
                        .iter()
                        .flat_map(|s| s.line.windows(2))
                        .filter(on)
                        .map(|l| (l[0][along] - l[1][along]).abs())
                        .sum();
                    inked >= 0.75 * [w, h][along]
                };
                if (0..4).all(drawn) {
                    self.items[i].kind = Kind::Box;
                    self.items[i].rect = r;
                    self.items[i].line = points;
                    for part in &mut self.items[i + 1..i + n] {
                        part.kind = Kind::Part;
                    }
                    break;
                }
            }
        }
    }

    /// What a loop goes around. The words of a box stand for the box.
    fn circled(&self, line: &[Point], r: Rect) -> Vec<usize> {
        let holds: Vec<usize> = (0..self.items.len())
            .filter(|&k| {
                let other = &self.items[k];
                matches!(other.kind, Kind::Box | Kind::Text)
                    && surrounds(line, center(other.rect))
                    && between(other.rect, r) == 0.
                    && area(other.rect) < area(r) * 1.3
            })
            .collect();
        let mut outer: Vec<usize> = vec![];
        for &k in &holds {
            let up = self.items[k].inside;
            if up.is_some_and(|b| holds.contains(&b)) {
                continue;
            }
            let k = up.filter(|_| self.items[k].kind == Kind::Text).unwrap_or(k);
            if !outer.contains(&k) {
                outer.push(k);
            }
        }
        outer
    }

    fn groups(&self, i: usize) -> bool {
        self.of(Kind::Box).any(|b| self.items[b].inside == Some(i))
    }

    /// A box around other boxes is named by the words at its top. Anything
    /// else in there is a note about its contents.
    fn free_loose_words(&mut self) {
        let boxes: Vec<_> = self.of(Kind::Box).filter(|&i| self.groups(i)).collect();
        for b in boxes {
            let limit = self.items[b].rect[1] + 48. * self.items[b].unit;
            let title = self
                .of(Kind::Text)
                .filter(|&t| self.items[t].inside == Some(b) && self.items[t].rect[1] < limit)
                .min_by(|&x, &y| self.items[x].rect[1].total_cmp(&self.items[y].rect[1]));
            for item in &mut self.items {
                if item.kind == Kind::Text && item.inside == Some(b) {
                    item.inside = None;
                }
            }
            if let Some(t) = title {
                self.items[t].inside = Some(b);
            }
        }
    }

    /// People often draw the head of an arrow as its own short stroke or two.
    /// Both sides have to lean back along the shaft, so a letter T is not one.
    fn join_heads(&mut self) {
        for i in 0..self.items.len() {
            if self.items[i].kind != Kind::Line {
                continue;
            }
            let u = self.items[i].unit;
            let ends = [self.items[i].line[0], *self.items[i].line.last().unwrap()];
            let size = far(ends[0], ends[1]);
            let mut sides = [0; 2];
            let mut parts: [Vec<usize>; 2] = Default::default();
            for k in i + 1..self.items.len().min(i + 5) {
                let part = &self.items[k];
                let r = part.rect;
                if !matches!(part.kind, Kind::Other | Kind::Line)
                    || part.color != self.items[i].color
                    || (r[2] - r[0]).max(r[3] - r[1]) > (36. * u).min(size * 0.7)
                {
                    break;
                }
                let (a, b) = (part.line[0], *part.line.last().unwrap());
                let leans = |end: usize, p: Point, tip: Point| {
                    let (x, y) = (p[0] - tip[0], p[1] - tip[1]);
                    let o = ends[1 - end];
                    let (v, w) = (o[0] - ends[end][0], o[1] - ends[end][1]);
                    let cos = (x * v + y * w) / (x.hypot(y) * size).max(1e-6);
                    (0.2..0.99).contains(&cos)
                };
                let near = |p: Point| ends.iter().position(|e| far(*e, p) <= 12. * u);
                let found = match corner(&part.line) {
                    Some(tip) => near(tip)
                        .filter(|&e| leans(e, a, tip) && leans(e, b, tip))
                        .map(|e| (e, 2)),
                    None => [(a, b), (b, a)].into_iter().find_map(|(tip, tail)| {
                        near(tip).filter(|&e| leans(e, tail, tip)).map(|e| (e, 1))
                    }),
                };
                let Some((end, count)) = found else {
                    break;
                };
                sides[end] += count;
                parts[end].push(k);
            }
            let heads = sides.map(|n| n >= 2);
            for end in 0..2 {
                if heads[end] {
                    for &k in &parts[end] {
                        self.items[k].kind = Kind::Part;
                    }
                }
            }
            if heads[0] && !heads[1] {
                self.items[i].line.reverse();
            }
            if heads[0] || heads[1] {
                self.items[i].kind = Kind::Arrow;
                self.items[i].both = heads[0] && heads[1];
            }
        }
    }

    /// Where an arrow end points: a sure match, or near misses to look at.
    /// `end` is 0 for the tail and 1 for the tip.
    fn target(&self, arrow: usize, end: usize) -> (Option<usize>, Vec<usize>) {
        let item = &self.items[arrow];
        let u = item.unit;
        let mut line = item.line.clone();
        if end == 0 {
            line.reverse();
        }
        let (p, from) = (line[line.len() - 1], line[0]);
        // The last stretch shows where it is heading.
        let back = line
            .iter()
            .rev()
            .copied()
            .find(|q| far(*q, p) > 14. * u)
            .unwrap_or(from);
        let size = far(p, back).max(1e-6);
        let ahead = [0, 1].map(|k| p[k] + (p[k] - back[k]) / size * 60. * u);
        let mut close: Vec<(f64, usize)> = self
            .of(Kind::Box)
            .chain(
                self.of(Kind::Text)
                    .filter(|&i| self.items[i].inside.is_none()),
            )
            // A box around the whole arrow is not what it points at.
            .filter(|&i| !(self.items[i].kind == Kind::Box && has(self.items[i].rect, from)))
            .map(|i| {
                let extra = if self.items[i].kind == Kind::Text {
                    8. * u
                } else {
                    0.
                };
                // Ours stop outside the ring around a box.
                (gap(self.edge(i), p) + extra, i)
            })
            .filter(|(d, _)| *d <= 60. * u)
            .collect();
        close.sort_by(|a, b| {
            (a.0.total_cmp(&b.0))
                .then(area(self.items[a.1].rect).total_cmp(&area(self.items[b.1].rect)))
        });
        // Passing close by a box is not pointing at it.
        let faces = |i: usize| cuts(p, ahead, grow(self.edge(i), 12. * u));
        match close[..] {
            [(d, i), ..] if d <= 20. * u && faces(i) => {
                // An arrow that enters a group points at the box it reaches there.
                let deeper = close.iter().find(|(d, k)| {
                    *d <= 20. * u
                        && has(self.items[i].rect, p)
                        && self.items[*k].kind == Kind::Box
                        && self.items[*k].inside == Some(i)
                });
                (Some(deeper.map_or(i, |c| c.1)), vec![])
            }
            _ => (None, close.iter().take(2).map(|c| c.1).collect()),
        }
    }

    /// The text that a level line runs through or under, and whether it is through.
    fn marked(&self, line: usize) -> Option<(usize, bool)> {
        let item = &self.items[line];
        let (a, b) = (item.line[0], *item.line.last().unwrap());
        if (b[1] - a[1]).abs() > (b[0] - a[0]).abs() * 0.3 {
            return None;
        }
        let (lo, hi, y) = (a[0].min(b[0]), a[0].max(b[0]), a[1].midpoint(b[1]));
        self.of(Kind::Text)
            .filter_map(|t| {
                let r = self.items[t].rect;
                let shared = hi.min(r[2]) - lo.max(r[0]);
                let at = (y - r[1]) / (r[3] - r[1]).max(1e-6);
                let far = (at - 0.55).abs();
                (shared >= 0.5 * (r[2] - r[0]).min(hi - lo) && shared >= 0.35 * (hi - lo))
                    .then_some((far, t, at))
                    .filter(|_| (0.25..1.35).contains(&at))
            })
            .min_by(|x, y| x.0.total_cmp(&y.0))
            .map(|(_, t, at)| (t, at < 0.78))
    }

    fn ring_of(&self, i: usize) -> Option<usize> {
        self.items[i].ring
    }

    /// Labels typed inside a box are its name.
    fn name(&self, i: usize) -> String {
        if self.items[i].kind != Kind::Box {
            return self.items[i].text.clone();
        }
        let mut words: Vec<usize> = self
            .of(Kind::Text)
            .filter(|&t| self.items[t].inside == Some(i))
            .collect();
        if words.is_empty() {
            return String::new();
        }
        words.sort_by(|&a, &b| self.items[a].rect[1].total_cmp(&self.items[b].rect[1]));
        // Words side by side read from left to right.
        let mut from = 0;
        for k in 1..=words.len() {
            let top = self.items[words[from]].rect;
            let level = |t: usize| self.items[t].rect[1] - top[1] < (top[3] - top[1]) * 0.5;
            if k == words.len() || !level(words[k]) {
                words[from..k]
                    .sort_by(|&a, &b| self.items[a].rect[0].total_cmp(&self.items[b].rect[0]));
                from = k;
            }
        }
        let words: Vec<_> = words.iter().map(|&t| self.items[t].text.as_str()).collect();
        words.join(" ")
    }

    pub fn map(&self) -> Value {
        self.list(MAX_ROWS)
    }

    /// Everything on the surface, for a caller that has its own size limit.
    pub fn everything(&self) -> Value {
        self.list(usize::MAX)
    }

    fn list(&self, most: usize) -> Value {
        let round = |r: Rect| json!(r.map(|n| n.round() as i64));
        let id = |i: usize| self.items[i].id.as_str();
        let mut left_out = 0;
        let mut out = Map::new();
        out.insert(
            "draw".into(),
            json!(
                "Place ink by id, such as `box WORDS | below b4 | to b4`. rects are x1,y1,x2,y2."
            ),
        );
        let mut put = |key: &str, rows: Vec<Value>| {
            // The newest marks matter most.
            let old = rows.len().saturating_sub(most);
            left_out += old;
            if !rows.is_empty() {
                let rows: Vec<_> = rows.into_iter().skip(old).collect();
                out.insert(key.into(), json!(rows));
            }
        };
        let row = |i: usize| {
            let item = &self.items[i];
            let mut v = json!({"id":item.id});
            if item.color != "black" {
                v["color"] = json!(item.color);
            }
            if item.agent {
                v["by"] = json!("agent");
            }
            v
        };
        let cut = |s: String| match s.char_indices().nth(120) {
            Some((n, _)) => format!("{}…", &s[..n]),
            None => s,
        };
        put(
            "boxes",
            self.of(Kind::Box)
                .map(|i| {
                    let mut v = row(i);
                    let name = self.name(i);
                    if !name.is_empty() {
                        v["label"] = json!(cut(name));
                    }
                    v["rect"] = round(self.items[i].rect);
                    if let Some(b) = self.items[i].inside {
                        v["in"] = json!(id(b));
                    }
                    v
                })
                .collect(),
        );
        let mut arrows = vec![];
        let mut lines = vec![];
        for i in 0..self.items.len() {
            let item = &self.items[i];
            if !matches!(item.kind, Kind::Arrow | Kind::Line) {
                continue;
            }
            let mut v = row(i);
            let hits = [self.target(i, 0), self.target(i, 1)];
            if item.kind == Kind::Line {
                let marked = self.marked(i);
                let solid = |k: usize| self.items[k].kind == Kind::Box;
                match (hits[0].0, hits[1].0, marked) {
                    // In a list, a line under one item also ends near the next.
                    (Some(p), Some(q), _)
                        if p != q && (marked.is_none() || (solid(p) && solid(q))) =>
                    {
                        v["joins"] = json!([id(p), id(q)]);
                        lines.push(v);
                    }
                    (_, _, Some((t, through))) => {
                        // The words of a box are named by the box.
                        let named = self.items[t].inside.unwrap_or(t);
                        let how = match (item.marker, through) {
                            (true, _) => "highlights",
                            (_, true) => "strikes",
                            _ => "underlines",
                        };
                        v[how] = json!(id(named));
                        lines.push(v);
                    }
                    _ => {}
                }
                continue;
            }
            if item.both {
                v["both_ways"] = json!(true);
            }
            let ends = [("from", item.line[0]), ("to", *item.line.last().unwrap())];
            for ((key, p), (sure, maybe)) in ends.into_iter().zip(hits) {
                v[key] = sure.map_or(Value::Null, |k| json!(id(k)));
                if sure.is_none() {
                    v[format!("{key}_at")] = json!(p.map(|n| n.round() as i64));
                    if !maybe.is_empty() {
                        v[format!("{key}_maybe")] =
                            json!(maybe.iter().map(|&k| id(k)).collect::<Vec<_>>());
                    }
                }
            }
            arrows.push(v);
        }
        put("arrows", arrows);
        put("lines", lines);
        put(
            "rings",
            self.of(Kind::Ring)
                .map(|i| {
                    let mut v = row(i);
                    let holds = &self.items[i].holds;
                    v["around"] = json!(holds.iter().map(|&k| id(k)).collect::<Vec<_>>());
                    v["rect"] = round(self.items[i].rect);
                    v
                })
                .collect(),
        );
        put(
            "notes",
            self.of(Kind::Text)
                .filter(|&i| self.items[i].inside.is_none())
                .map(|i| {
                    let mut v = row(i);
                    v["text"] = json!(cut(self.items[i].text.clone()));
                    v["rect"] = round(self.items[i].rect);
                    if let Some(k) = self.beside(i) {
                        v["near"] = json!(id(k));
                    }
                    v
                })
                .collect(),
        );
        put("unread", self.clusters(&self.unread()));
        out.insert(
            "free".into(),
            json!(self.free().into_iter().map(round).collect::<Vec<_>>()),
        );
        if left_out > 0 {
            out.insert("left_out".into(), json!(left_out));
        }
        Value::Object(out)
    }

    /// How far a note is from the ink of a line, at normal zoom. The bounds of a
    /// line can cover half the page.
    fn off_line(&self, note: usize, line: usize) -> f64 {
        let r = self.items[note].rect;
        self.items[line]
            .line
            .windows(2)
            .flat_map(|w| (0..=12).map(move |i| (w[0], w[1], f64::from(i) / 12.)))
            .map(|(a, b, t)| gap(r, [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]))
            .fold(f64::MAX, f64::min)
            / self.items[note].unit
    }

    /// The nearest thing to a loose note. A shared color counts for a little.
    fn beside(&self, note: usize) -> Option<usize> {
        let (r, u) = (self.items[note].rect, self.items[note].unit);
        (0..self.items.len())
            .filter(|&k| matches!(self.items[k].kind, Kind::Box | Kind::Ring | Kind::Arrow))
            // Inside a group, the group itself says nothing about a note.
            .filter(|&k| !(within(self.items[k].rect, r) && self.groups(k)))
            .map(|k| {
                let item = &self.items[k];
                let d = if item.kind == Kind::Box {
                    between(r, item.rect)
                } else {
                    self.off_line(note, k) * u
                };
                // Words beside an arrow usually belong to it.
                let d = if item.kind == Kind::Arrow {
                    d - 6. * u
                } else {
                    d
                };
                let same = item.color == self.items[note].color && item.color != "black";
                (d - if same { 16. * u } else { 0. }, k)
            })
            .filter(|(d, _)| *d <= 60. * u)
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, k)| k)
    }

    /// Handwriting is many small strokes. Report each patch once.
    fn clusters(&self, ids: &[usize]) -> Vec<Value> {
        self.piles(ids)
            .iter()
            .map(|(r, all)| {
                let first = &self.items[all[0]];
                let mut v = json!({"id":first.id,"strokes":all.len(),"color":first.color,"rect":r.map(|n| n.round() as i64)});
                if let Some(b) = self.holder(center(*r), all[0]) {
                    v["in"] = json!(self.items[b].id);
                }
                v
            })
            .collect()
    }

    /// Strokes that look like one word or shape: one color, close together
    /// along a line of writing, and in the same box. A long flat stroke is a
    /// rule or a strike, not a letter.
    fn piles(&self, ids: &[usize]) -> Vec<(Rect, Vec<usize>)> {
        let mut groups: Vec<(Rect, Vec<usize>)> = vec![];
        let rule = |i: usize| {
            let r = self.items[i].rect;
            r[2] - r[0] > 36. * self.unit && r[3] - r[1] < 9. * self.unit
        };
        for &i in ids {
            let mut r = self.items[i].rect;
            let mut all = vec![i];
            if rule(i) {
                groups.push((r, all));
                continue;
            }
            let home = self.holder(center(r), i);
            // A longer stroke can join two groups that were apart.
            loop {
                let before = groups.len();
                groups.retain(|(g, members)| {
                    let gap = |k: usize| (g[k] - r[k + 2]).max(r[k] - g[k + 2]);
                    let u = self.unit;
                    let one = &self.items[members[0]];
                    let touch = !(members.len() == 1 && rule(members[0]))
                        && gap(0) <= 26. * u
                        && gap(1) <= 8. * u
                        && one.color == self.items[i].color
                        && self.holder(center(one.rect), members[0]) == home;
                    if touch {
                        r = [
                            r[0].min(g[0]),
                            r[1].min(g[1]),
                            r[2].max(g[2]),
                            r[3].max(g[3]),
                        ];
                        all.extend(members);
                    }
                    !touch
                });
                if groups.len() == before {
                    break;
                }
            }
            all.sort_unstable();
            groups.push((r, all));
        }
        groups
    }

    /// Marks that are not a known shape, and lines that touch nothing.
    fn unread(&self) -> Vec<usize> {
        let solid = |k: usize| self.items[k].kind == Kind::Box;
        (0..self.items.len())
            .filter(|&i| match self.items[i].kind {
                Kind::Other => true,
                Kind::Line => {
                    let marked = self.marked(i);
                    let joined = match (self.target(i, 0).0, self.target(i, 1).0) {
                        (Some(p), Some(q)) => {
                            p != q && (marked.is_none() || (solid(p) && solid(q)))
                        }
                        _ => false,
                    };
                    !joined && marked.is_none()
                }
                _ => false,
            })
            .collect()
    }

    /// Whether these planned lines run through the person's handwriting. That is
    /// the last resort, when there is no way around.
    pub fn crosses_ink(&self, marks: &[Value]) -> bool {
        let piles = self.piles(&self.scrawl());
        marks.iter().any(|mark| {
            let line: Vec<Point> = match mark["kind"].as_str() {
                Some("arrow") => vec![["x", "y"], ["x2", "y2"]]
                    .into_iter()
                    .filter_map(|[x, y]| Some([mark[x].as_f64()?, mark[y].as_f64()?]))
                    .collect(),
                Some("pen") => serde_json::from_value(mark["points"].clone()).unwrap_or_default(),
                _ => vec![],
            };
            line.windows(2)
                .any(|l| piles.iter().any(|(r, _)| cuts(l[0], l[1], *r)))
        })
    }

    /// The visible page, and the area for a picture of it. The area grows to
    /// take in nearby handwriting that runs off the page, since that can only
    /// be read from the picture.
    pub fn pictured(&self) -> (Rect, Rect) {
        let page = self.view;
        let mut off: Vec<Rect> = self
            .piles(&self.unread())
            .into_iter()
            .map(|(r, _)| r)
            .filter(|r| !within(page, *r))
            .collect();
        off.sort_by(|a, b| between(*a, page).total_cmp(&between(*b, page)));
        let mut area = page;
        for r in off.into_iter().map(|r| grow(r, 12. * self.unit)) {
            let wide = [
                area[0].min(r[0]),
                area[1].min(r[1]),
                area[2].max(r[2]),
                area[3].max(r[3]),
            ];
            // Any wider and the writing gets too small to read.
            if (0..2).all(|k| wide[k + 2] - wide[k] <= 2. * (page[k + 2] - page[k])) {
                area = wide;
            }
        }
        (page, area)
    }

    /// Where a named thing is. The id of a handwritten word means all of it.
    fn extent(&self, i: usize) -> Rect {
        let item = &self.items[i];
        if !matches!(item.kind, Kind::Other | Kind::Line) {
            return item.rect;
        }
        self.piles(&self.unread())
            .into_iter()
            .find(|(_, all)| all[0] == i)
            .map_or(item.rect, |(r, _)| r)
    }

    /// The largest empty rectangles in view, best first.
    fn free(&self) -> Vec<Rect> {
        const N: usize = 32;
        let v = grow(self.view, -12. * self.unit);
        let (w, h) = ((v[2] - v[0]) / N as f64, (v[3] - v[1]) / N as f64);
        if w <= 0. || h <= 0. {
            return vec![];
        }
        // The room inside a frame or a group is free too.
        let open: Vec<usize> = self
            .of(Kind::Box)
            .filter(|&i| self.groups(i) || area(self.items[i].rect) > 0.4 * area(self.view))
            .collect();
        let mut full = [[false; N]; N];
        for (j, row) in full.iter_mut().enumerate() {
            for (i, cell) in row.iter_mut().enumerate() {
                let (x, y) = (v[0] + w * i as f64, v[1] + h * j as f64);
                *cell = !self.clear([x, y, x + w, y + h], 6. * self.unit, &open);
            }
        }
        let mut found = vec![];
        for _ in 0..3 {
            // Largest rectangle under a histogram, one row at a time.
            let mut best = (0, [0; 4]);
            let mut tall = [0usize; N];
            for (j, row) in full.iter().enumerate() {
                for i in 0..N {
                    tall[i] = if row[i] { 0 } else { tall[i] + 1 };
                }
                for a in 0..N {
                    let mut low = usize::MAX;
                    for (b, &t) in tall.iter().enumerate().skip(a) {
                        low = low.min(t);
                        let size = low * (b - a + 1);
                        if size > best.0 {
                            best = (size, [a, j + 1 - low, b + 1, j + 1]);
                        }
                    }
                }
            }
            let [a, b, c, d] = best.1;
            let r = [
                v[0] + w * a as f64,
                v[1] + h * b as f64,
                v[0] + w * c as f64,
                v[1] + h * d as f64,
            ];
            if r[2] - r[0] < 80. * self.unit || r[3] - r[1] < 30. * self.unit {
                break;
            }
            found.push(r);
            for row in &mut full[b..d] {
                row[a..c].fill(true);
            }
        }
        found
    }

    /// Is this place empty? Only the border of an `open` box is in the way.
    fn clear(&self, r: Rect, pad: f64, open: &[usize]) -> bool {
        let r = grow(r, pad);
        !self.covered.iter().any(|c| meets(*c, r))
            && !self.items.iter().enumerate().any(|(i, item)| {
                gapless(item.rect, r)
                    && match item.kind {
                        Kind::Box if within(item.rect, r) => !open.contains(&i),
                        Kind::Box | Kind::Text => true,
                        _ if item.line.len() == 1 => has(r, item.line[0]),
                        _ => item.line.windows(2).any(|w| cuts(w[0], w[1], r)),
                    }
            })
    }

    /// Groups that this place is already inside of.
    fn homes(&self, r: Rect) -> Vec<usize> {
        self.of(Kind::Box)
            .filter(|&i| {
                let o = self.items[i].rect;
                within(o, r) && area(o) > area(r) * 1.05 && self.groups(i)
            })
            .collect()
    }

    // Placing new ink by name.

    /// An id as the map shows it, a visible label, or words from this drawing.
    /// The thing to draw beside or connect. For the words of a box, the box.
    fn whole(&self, name: &str) -> Result<usize, String> {
        let i = self.find(name)?;
        Ok(match self.items[i].kind {
            Kind::Text => self.items[i].inside.unwrap_or(i),
            _ => i,
        })
    }

    fn find(&self, name: &str) -> Result<usize, String> {
        let i = self.named(name)?;
        if !meets(grow(self.items[i].rect, 0.5), self.view) {
            return Err(format!(
                "{name:?} is off screen. Ask the user to scroll to it."
            ));
        }
        Ok(i)
    }

    fn named(&self, name: &str) -> Result<usize, String> {
        let name = name.trim();
        let quoted = name
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .filter(|s| !s.is_empty());
        let usable = |i: &usize| !matches!(self.items[*i].kind, Kind::Part);
        if quoted.is_none() {
            if name == "last" {
                return (0..self.items.len())
                    .rev()
                    .filter(usable)
                    .find(|&i| !self.items[i].agent)
                    .ok_or_else(|| "The user has not drawn anything here yet.".into());
            }
            if let Some(i) = (0..self.items.len())
                .filter(usable)
                .find(|&i| self.items[i].id == name)
            {
                return Ok(i);
            }
        }
        let flat = |s: &str| {
            s.split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .to_lowercase()
        };
        let want = flat(quoted.unwrap_or(name));
        let mut named: Vec<usize> = (0..self.items.len())
            .filter(|&i| match self.items[i].kind {
                Kind::Box => true,
                Kind::Text => self.items[i].inside.is_none(),
                _ => false,
            })
            .filter(|&i| !want.is_empty() && flat(&self.name(i)) == want)
            .collect();
        // "Cache" may mean "Cache (Redis)", if only one label starts that way.
        if named.is_empty() && quoted.is_none() && want.len() > 2 {
            named = self
                .of(Kind::Box)
                .filter(|&i| {
                    flat(&self.name(i))
                        .strip_prefix(&want)
                        .is_some_and(|more| !more.starts_with(char::is_alphanumeric))
                })
                .collect();
        }
        let show = |ids: &[usize]| {
            ids.iter()
                .take(8)
                .map(|&i| {
                    let label: String = self.name(i).chars().take(30).collect();
                    match self.items[i].id.as_str() {
                        "" => format!("{label:?}"),
                        id => format!("{id} {label:?}"),
                    }
                })
                .collect::<Vec<_>>()
                .join(", ")
        };
        match named[..] {
            [one] => Ok(one),
            [] => {
                let all: Vec<usize> = self
                    .of(Kind::Box)
                    .filter(|&i| !self.name(i).is_empty())
                    .collect();
                Err(format!(
                    "Nothing here is named {name:?}. Boxes: {}.",
                    show(&all)
                ))
            }
            _ => Err(format!(
                "Several match {name:?}. Use an id: {}.",
                show(&named)
            )),
        }
    }

    /// A ringed box is kept clear out to its ring, so arrows stop outside it.
    fn edge(&self, i: usize) -> Rect {
        let r = self.extent(i);
        match self.ring_of(i) {
            Some(k) => {
                let o = self.items[k].rect;
                [
                    r[0].min(o[0]),
                    r[1].min(o[1]),
                    r[2].max(o[2]),
                    r[3].max(o[3]),
                ]
            }
            None => r,
        }
    }

    /// What an arrow between these two has to go around.
    fn blocks(&self, a: Rect, b: Rect, skip: &[usize]) -> Vec<Rect> {
        let u = self.unit;
        (0..self.items.len())
            .filter(|&i| {
                let item = &self.items[i];
                let own = |k: &usize| *k == i || item.inside == Some(*k);
                match item.kind {
                    // Boxes that hold either end are not in the way.
                    Kind::Box => {
                        !skip.iter().any(own) && !within(item.rect, a) && !within(item.rect, b)
                    }
                    Kind::Text => !skip.iter().any(own),
                    _ => false,
                }
            })
            .map(|i| grow(self.items[i].rect, 3. * u))
            // Room for the line and an arrowhead, which the app also keeps clear.
            .chain(self.covered.iter().map(|r| grow(*r, 12. * u)))
            .collect()
    }

    /// How many drawn lines this stretch runs across.
    fn over(&self, a: Point, b: Point, rings: &[usize]) -> usize {
        let r = bounds(&[a, b]);
        self.items
            .iter()
            .enumerate()
            .filter(|(i, item)| {
                !matches!(item.kind, Kind::Box | Kind::Text)
                    && gapless(item.rect, r)
                    && !rings.contains(i)
            })
            .flat_map(|(_, item)| item.line.windows(2))
            .filter(|l| crosses(a, b, l[0], l[1]) || along(a, b, l[0], l[1], 5. * self.unit))
            .count()
            .min(3)
    }

    /// A path for the final arrow, however many turns it needs.
    fn path(&self, a: Rect, b: Rect, skip: &[usize]) -> Option<Vec<Point>> {
        // Go around handwriting where there is a way, or else through it.
        let words = self.words(a, b);
        let around = |words: &[Rect]| {
            self.route(a, b, skip, words)
                .map(|r| r.1)
                .or_else(|| self.maze(a, b, skip, words))
        };
        (!words.is_empty())
            .then(|| around(&words))
            .flatten()
            .or_else(|| around(&[]))
    }

    /// The person's handwriting, apart from any that touches either end.
    fn words(&self, a: Rect, b: Rect) -> Vec<Rect> {
        self.piles(&self.scrawl())
            .into_iter()
            .map(|(r, _)| grow(r, 3. * self.unit))
            .filter(|r| !meets(*r, a) && !meets(*r, b))
            .collect()
    }

    fn scrawl(&self) -> Vec<usize> {
        let mut ids = self.unread();
        ids.retain(|&i| !self.items[i].agent);
        ids
    }

    /// Search the lanes beside every box. Slower, so only when the simple
    /// shapes in `route` all fail.
    fn maze(&self, a: Rect, b: Rect, skip: &[usize], words: &[Rect]) -> Option<Vec<Point>> {
        let u = self.unit;
        let view = grow(self.view, -4. * u);
        let mut blocks = self.blocks(a, b, skip);
        blocks.extend(words);
        let lanes = |k: usize| {
            let mut n: Vec<f64> = blocks
                .iter()
                .chain([&a, &b])
                .flat_map(|r| [r[k] - 14. * u, r[k + 2] + 14. * u])
                .chain([a, b].into_iter().flat_map(|r| {
                    let m = center(r)[k];
                    [m, r[k] - 30. * u, r[k + 2] + 30. * u]
                }))
                .filter(|n| (view[k]..=view[k + 2]).contains(n))
                .collect();
            n.sort_by(f64::total_cmp);
            n.dedup_by(|x, y| (*x - *y).abs() < 0.5 * u);
            n
        };
        let (xs, ys) = (lanes(0), lanes(1));
        blocks.extend([a, b].map(|r| grow(r, 2. * u)));
        let free = |p: Point, q: Point| !blocks.iter().any(|r| cuts(p, q, *r));
        let find = |n: &[f64], v: f64| n.iter().position(|x| (x - v).abs() < 0.6 * u);
        // Directions: left, up, right, down. A door is where a leg meets a box.
        let steps = [(-1i32, 0i32), (0, -1), (1, 0), (0, 1)];
        let door = |r: Rect, d: usize, by: f64| {
            let mut p = center(r);
            p[d % 2] = if d < 2 { r[d] - by } else { r[d] + by };
            p
        };
        let cell = |p: Point| Some((find(&xs, p[0])?, find(&ys, p[1])?));
        let at = |(x, y): (usize, usize)| [xs[x], ys[y]];
        let rings: Vec<usize> = skip.iter().filter_map(|&i| self.ring_of(i)).collect();
        let key = |(x, y): (usize, usize), d: usize| (y * xs.len() + x) * 4 + d;
        let mut cost = vec![f64::MAX; xs.len() * ys.len() * 4];
        let mut came = vec![usize::MAX; cost.len()];
        // Ordered by cost. Bits of a positive float sort like the number.
        let mut queue = std::collections::BTreeSet::new();
        for d in 0..4 {
            if let Some(c) = cell(door(a, d, 14. * u)) {
                if free(door(a, d, 4. * u), at(c)) {
                    cost[key(c, d)] = 0.;
                    queue.insert((0u64, key(c, d)));
                }
            }
        }
        let goals: Vec<(usize, usize)> = (0..4)
            .filter_map(|d| {
                let c = cell(door(b, d, 30. * u))?;
                free(door(b, d, 7. * u), at(c)).then_some((key(c, (d + 2) % 4), d))
            })
            .collect();
        while let Some((_, k)) = queue.pop_first() {
            if let Some(&(_, side)) = goals.iter().find(|g| g.0 == k) {
                let mut path = vec![door(b, side, 7. * u)];
                let (mut k, mut first) = (k, k);
                while k != usize::MAX {
                    path.push(at((k / 4 % xs.len(), k / 4 / xs.len())));
                    first = k;
                    k = came[k];
                }
                path.push(door(a, first % 4, 4. * u));
                path.reverse();
                // Keep the ends and the turns.
                let mut turns: Vec<Point> = vec![];
                for p in path {
                    if let [.., x, y] = turns[..] {
                        let flat = |i: usize| (x[i] - y[i]).abs() < u && (y[i] - p[i]).abs() < u;
                        if flat(0) || flat(1) {
                            turns.pop();
                        }
                    }
                    turns.push(p);
                }
                return Some(turns);
            }
            let (c, d) = ((k / 4 % xs.len(), k / 4 / xs.len()), k % 4);
            for (e, (i, j)) in steps.iter().enumerate() {
                let next = (
                    c.0.wrapping_add_signed(*i as isize),
                    c.1.wrapping_add_signed(*j as isize),
                );
                if e == (d + 2) % 4 || next.0 >= xs.len() || next.1 >= ys.len() {
                    continue;
                }
                let (p, q) = (at(c), at(next));
                let more = cost[k]
                    + far(p, q)
                    + if e == d { 0. } else { 70. * u }
                    + 90. * u * self.over(p, q, &rings) as f64;
                let n = key(next, e);
                if more < cost[n] && free(p, q) {
                    queue.remove(&(cost[n].to_bits(), n));
                    cost[n] = more;
                    came[n] = k;
                    queue.insert((more.to_bits(), n));
                }
            }
        }
        None
    }

    /// Straight if possible, then one bend, then two. Lower cost is better.
    fn route(&self, a: Rect, b: Rect, skip: &[usize], words: &[Rect]) -> Option<(f64, Vec<Point>)> {
        let u = self.unit;
        let (tail, tip) = (4. * u, 7. * u);
        let mut blocks = self.blocks(a, b, skip);
        blocks.extend(words);
        let mut tries: Vec<Vec<Point>> = vec![];
        let steps = [0.5, 0.3, 0.7, 0.15, 0.85];
        // Facing edges: a level or upright arrow.
        for axis in 0..2 {
            let (lo, hi) = (a[1 - axis].max(b[1 - axis]), a[3 - axis].min(b[3 - axis]));
            let forward = b[axis] >= a[axis + 2];
            if hi - lo < 12. * u || !(forward || a[axis] >= b[axis + 2]) {
                continue;
            }
            let (from, to) = if forward {
                (a[axis + 2] + tail, b[axis] - tip)
            } else {
                (a[axis] - tail, b[axis + 2] + tip)
            };
            for t in steps {
                let side = lo + (hi - lo) * t;
                let p = |n: f64| if axis == 0 { [n, side] } else { [side, n] };
                tries.push(vec![p(from), p(to)]);
            }
        }
        // Center to center, trimmed to both edges.
        let (p, q) = (center(a), center(b));
        if !meets(grow(a, tail), grow(b, tip)) {
            let leave = |r: Rect, from: Point, to: Point, by: f64| {
                let r = grow(r, by);
                let t = (0..2)
                    .filter(|&i| (to[i] - from[i]).abs() > 1e-9)
                    .map(|i| {
                        let edge = if to[i] > from[i] { r[i + 2] } else { r[i] };
                        (edge - from[i]) / (to[i] - from[i])
                    })
                    .fold(1., f64::min);
                [
                    from[0] + (to[0] - from[0]) * t,
                    from[1] + (to[1] - from[1]) * t,
                ]
            };
            tries.push(vec![leave(a, p, q, tail), leave(b, q, p, tip)]);
            // Out of one side, then into another.
            for t in steps {
                for s in steps {
                    let at = |r: Rect, i: usize, t: f64| r[i] + (r[i + 2] - r[i]) * t;
                    let out = |r: Rect, i: usize, to: f64, by: f64| {
                        if to > r[i + 2] {
                            r[i + 2] + by
                        } else {
                            r[i] - by
                        }
                    };
                    let (x, y) = (at(b, 0, s), at(a, 1, t));
                    if !(a[0] - 14. * u..=a[2] + 14. * u).contains(&x)
                        && !(b[1] - 14. * u..=b[3] + 14. * u).contains(&y)
                    {
                        tries.push(vec![
                            [out(a, 0, x, tail), y],
                            [x, y],
                            [x, out(b, 1, y, tip)],
                        ]);
                    }
                    let (x, y) = (at(a, 0, t), at(b, 1, s));
                    if !(b[0] - 14. * u..=b[2] + 14. * u).contains(&x)
                        && !(a[1] - 14. * u..=a[3] + 14. * u).contains(&y)
                    {
                        tries.push(vec![
                            [x, out(a, 1, y, tail)],
                            [x, y],
                            [out(b, 0, x, tip), y],
                        ]);
                    }
                }
            }
            // Around the outside, on each of the four sides.
            for off in [26. * u, 52. * u, 84. * u] {
                for axis in 0..2 {
                    for high in [false, true] {
                        let lane = if high {
                            a[axis + 2].max(b[axis + 2]) + off
                        } else {
                            a[axis].min(b[axis]) - off
                        };
                        let edge =
                            |r: Rect, by: f64| if high { r[axis + 2] + by } else { r[axis] - by };
                        let p = |main: f64, side: f64| {
                            if axis == 0 {
                                [main, side]
                            } else {
                                [side, main]
                            }
                        };
                        let (s, t) = (center(a)[1 - axis], center(b)[1 - axis]);
                        tries.push(vec![
                            p(edge(a, tail), s),
                            p(lane, s),
                            p(lane, t),
                            p(edge(b, tip), t),
                        ]);
                    }
                }
            }
        }
        let rings: Vec<usize> = skip.iter().filter_map(|&i| self.ring_of(i)).collect();
        tries
            .into_iter()
            .filter(|path| {
                length(path) > 14. * u
                    && path.windows(2).all(|w| far(w[0], w[1]) >= 12. * u)
                    && (path.len() == 2
                        || far(path[path.len() - 2], path[path.len() - 1]) >= 28. * u)
                    && path.iter().all(|p| has(grow(self.view, -4. * u), *p))
                    // Only the first and last leg may touch their own box.
                    && !path[1..].windows(2).any(|w| cuts(w[0], w[1], a))
                    && !path[..path.len() - 1].windows(2).any(|w| cuts(w[0], w[1], b))
                    && !path
                        .windows(2)
                        .any(|w| blocks.iter().any(|r| cuts(w[0], w[1], *r)))
            })
            .map(|path| {
                let over: usize = path.windows(2).map(|w| self.over(w[0], w[1], &rings)).sum();
                let bends = path.len() - 2;
                // An arrow needs a visible shaft.
                let stub = 3. * (40. * u - length(&path)).max(0.);
                let off = if bends == 0 {
                    // Prefer the middle of a facing edge.
                    far(path[1], center(b)) * 0.02
                } else {
                    0.
                };
                (
                    length(&path) + off + stub + 70. * u * bends as f64 + 90. * u * over as f64,
                    path,
                )
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
    }

    /// Boxes that this one points to, or with `into`, that point to it.
    fn kin(&self, i: usize, into: bool) -> Vec<Rect> {
        self.of(Kind::Arrow)
            .filter_map(|a| match (self.target(a, 0).0, self.target(a, 1).0) {
                (Some(p), Some(q)) if p == i && !into => Some(q),
                (Some(p), Some(q)) if q == i && into => Some(p),
                _ => None,
            })
            .filter(|&k| self.items[k].kind == Kind::Box && !self.groups(k))
            .map(|k| self.items[k].rect)
            .collect()
    }

    #[allow(clippy::too_many_arguments)]
    /// The best clear spot for a mark of this size. Returns the side it used.
    fn spot(
        &self,
        size: Point,
        anchor: Rect,
        side: Option<usize>,
        loyal: f64,
        start: f64,
        joins: &[(Rect, usize)],
        into: Option<bool>,
    ) -> Option<(f64, Rect, Option<usize>)> {
        let u = self.unit;
        let [w, h] = size;
        let view = grow(self.view, -10. * u);
        let [x, y] = center(anchor);
        let homes = self.homes(anchor);
        let mut best: Option<(f64, Rect, Option<usize>)> = None;
        let mut consider = |r: Rect, cost: f64, used: Option<usize>| {
            if best.as_ref().is_some_and(|b| b.0 <= cost)
                || !within(view, r)
                || !self.clear(r, 8. * u, &homes)
            {
                return;
            }
            // A long or bent arrow costs more than a small slide.
            let mut cost = cost;
            for (to, i) in joins {
                match self.route(r, *to, &[*i], &[]) {
                    Some((c, _)) => cost += c * 0.6,
                    None => return,
                }
            }
            if best.as_ref().is_none_or(|b| cost < b.0) {
                best = Some((cost, r, used));
            }
        };
        // Beside what already hangs off the same box, in line with it.
        if let (Some((to, i)), Some(into)) = (joins.first(), into) {
            for o in self.kin(*i, into) {
                let level = o[1] >= to[3] || o[3] <= to[1];
                for by in [24. * u, 14. * u] {
                    let spots = if level {
                        [[o[2] + by, o[1]], [o[0] - by - w, o[1]]]
                    } else {
                        [[o[0], o[3] + by], [o[0], o[1] - by - h]]
                    };
                    for [left, top] in spots {
                        let r = [left, top, left + w, top + h];
                        // "Below" means under it, not just further down.
                        let over = |k: usize| r[k] < anchor[k + 2] && r[k + 2] > anchor[k];
                        let used = [
                            over(0) && r[3] <= anchor[1],
                            over(0) && r[1] >= anchor[3],
                            over(1) && r[2] <= anchor[0],
                            over(1) && r[0] >= anchor[2],
                        ];
                        let miss = match side {
                            Some(k) if !used[k] => loyal * u,
                            _ => 0.,
                        };
                        let used = side.filter(|k| used[*k]).or(used.iter().position(|b| *b));
                        consider(r, miss - 80. * u, used);
                    }
                }
            }
        }
        for s in 0..4 {
            // Above, below, left, right.
            let miss = if side.is_some_and(|k| k != s) {
                loyal * u
            } else {
                0.
            };
            // A tight fit on the side they asked for beats another side.
            let tight = ((start - 28. * u) / (14. * u)).floor().max(0.) as i32;
            for step in -tight..20 {
                let by = if step < 0 { 14. } else { 12. };
                let d = start + by * u * f64::from(step);
                for slide in -14..=14 {
                    let z = 14. * u * f64::from(slide);
                    let (left, top) = match s {
                        0 => (x - w / 2. + z, anchor[1] - d - h),
                        1 => (x - w / 2. + z, anchor[3] + d),
                        2 => (anchor[0] - d - w, y - h / 2. + z),
                        _ => (anchor[2] + d, y - h / 2. + z),
                    };
                    let cost =
                        miss + (d - start).abs() * if step < 0 { 2. } else { 1. } + z.abs() * 0.8;
                    consider([left, top, left + w, top + h], cost, Some(s));
                }
            }
        }
        if best.is_none() {
            for r in self.free() {
                if r[2] - r[0] >= w + 4. * u && r[3] - r[1] >= h + 4. * u {
                    let left = (x - w / 2.).clamp(r[0] + 2. * u, r[2] - w - 2. * u);
                    let top = (y - h / 2.).clamp(r[1] + 2. * u, r[3] - h - 2. * u);
                    let r = [left, top, left + w, top + h];
                    let cost = between(r, anchor) + 600. * u;
                    // Room matters more than an arrow here.
                    if best.as_ref().is_none_or(|b| cost < b.0) {
                        best = Some((cost, r, None));
                    }
                }
            }
        }
        best
    }

    /// A clear place inside a box, close to what is already in there and in
    /// line with it if possible.
    fn nook(&self, size: Point, home: Rect) -> Option<(f64, Rect, Option<usize>)> {
        let u = self.unit;
        let [w, h] = size;
        let mut open = self.homes(home);
        open.extend(self.of(Kind::Box).filter(|&i| self.items[i].rect == home));
        let held = |kind| -> Vec<Rect> {
            self.of(kind)
                .map(|i| self.items[i].rect)
                .filter(|r| *r != home && within(home, *r))
                .collect()
        };
        let mut near = held(Kind::Box);
        if near.is_empty() {
            near = held(Kind::Text);
        }
        let room = grow(home, -8. * u);
        let mut spots = [vec![], vec![]];
        for k in 0..2 {
            let size = [w, h][k];
            let steps = ((room[k + 2] - room[k] - size) / (10. * u)).floor();
            if !(0. ..500.).contains(&steps) {
                return None;
            }
            spots[k].extend((0..=steps as usize).map(|n| room[k] + 10. * u * n as f64));
            // Lined up with a neighbor.
            spots[k].extend(
                near.iter()
                    .map(|r| r[k])
                    .filter(|n| n + size <= room[k + 2]),
            );
        }
        let mut best: Option<(f64, Rect, Option<usize>)> = None;
        for &x in &spots[0] {
            for &y in &spots[1] {
                let r = [x, y, x + w, y + h];
                let apart = near.iter().map(|o| between(r, *o)).fold(f64::MAX, f64::min);
                let apart = if near.is_empty() {
                    0.
                } else {
                    (apart - 24. * u).abs()
                };
                let lined = near
                    .iter()
                    .any(|o| (o[0] - x).abs() < u || (o[1] - y).abs() < u);
                let cost =
                    apart + if lined { 0. } else { 30. * u } + 0.1 * (x - home[0] + y - home[1]);
                if best.as_ref().is_none_or(|b| cost < b.0)
                    && within(grow(self.view, -10. * u), r)
                    && self.clear(r, 6. * u, &open)
                {
                    best = Some((cost, r, None));
                }
            }
        }
        best
    }

    /// Later lines of the same drawing can use and avoid this mark.
    pub fn drew(&mut self, mark: &Value) {
        let num = |k: &str| mark[k].as_f64();
        let words = mark["text"].as_str().unwrap_or_default();
        let (kind, line, rect) = if let (Some(x), Some(y)) = (num("x"), num("y")) {
            match (mark["kind"].as_str(), num("x2"), num("y2")) {
                (Some("box"), Some(u), Some(v)) => {
                    let r = bounds(&[[x, y], [u, v]]);
                    (Kind::Box, vec![[x, y], [u, v]], r)
                }
                (Some("arrow"), Some(u), Some(v)) => {
                    let l = vec![[x, y], [u, v]];
                    let r = bounds(&l);
                    (Kind::Arrow, l, r)
                }
                _ => {
                    let size = [wide(words) * self.unit, 26. * self.unit];
                    (Kind::Text, vec![], [x, y, x + size[0], y + size[1]])
                }
            }
        } else {
            let l: Vec<Point> = serde_json::from_value(mark["points"].clone()).unwrap_or_default();
            if l.is_empty() {
                return;
            }
            let r = bounds(&l);
            (Kind::Other, l, r)
        };
        let at = self.items.len();
        let mut item = Item {
            id: String::new(),
            kind,
            rect,
            text: if kind == Kind::Text {
                words.into()
            } else {
                String::new()
            },
            color: "other",
            agent: true,
            both: false,
            marker: false,
            unit: self.unit,
            line,
            holds: vec![],
            inside: None,
            ring: None,
        };
        if kind == Kind::Text {
            item.inside = self.holder(center(rect), at);
        }
        self.items.push(item.clone());
        if kind == Kind::Box && !words.is_empty() {
            let [x, y] = center(rect);
            let (w, h) = (wide(words) * self.unit / 2., 13. * self.unit);
            item.kind = Kind::Text;
            item.text = words.into();
            item.rect = [x - w, y - h, x + w, y + h];
            item.line = vec![];
            item.inside = Some(at);
            self.items.push(item);
        }
    }

    /// Turn one named command into marks. Nothing is recorded here, so a mark
    /// that the app refuses never becomes a place to point at.
    pub fn plan(&self, order: &Order) -> Result<Plan, String> {
        if let Order::Box { words, .. } | Order::Text { words, .. } = order {
            if words.is_empty() {
                return Err("Add the words to write.".into());
            }
        }
        let u = self.unit;
        let mut marks = vec![];
        let mut moved = None;
        let mut caught = Caught::default();
        match order {
            Order::Box {
                words,
                place,
                links,
                note,
            } => {
                let lines = wrap(words, 230.);
                let widest = lines.iter().map(|l| wide(l)).fold(0., f64::max);
                let size = [
                    (widest + 32.).max(90.) * u,
                    (26. * lines.len() as f64 + 30.) * u,
                ];
                let ends: Vec<(usize, bool)> = links
                    .iter()
                    .map(|(name, out)| Ok((self.whole(name)?, *out)))
                    .collect::<Result<_, String>>()?;
                let (anchor, side, held) =
                    self.anchor(place.as_ref(), ends.first().map(|e| e.0))?;
                // `between` already joins its two ends.
                let ends: Vec<_> = ends.into_iter().filter(|e| !held.contains(&e.0)).collect();
                let joins: Vec<_> = ends
                    .iter()
                    .map(|e| e.0)
                    .chain(held.iter().copied())
                    .map(|i| (self.edge(i), i))
                    .collect();
                // Two boxes have to fit an arrow between them.
                let beside = ends.iter().any(|e| self.edge(e.0) == anchor);
                let start = if beside || !held.is_empty() { 56. } else { 24. } * u;
                // The same height as its neighbor looks like part of the drawing.
                let tall = anchor[3] - anchor[1];
                let near = self.of(Kind::Box).any(|i| self.items[i].rect == anchor);
                let mut size = size;
                if near && lines.len() == 1 && (44. * u..80. * u).contains(&tall) {
                    size[1] = tall;
                }
                let mut scratch = self.copy();
                let into = ends.first().map(|e| e.1);
                let find = |size| match place {
                    Some(Place::Inside(_)) => self.nook(size, anchor),
                    _ => self.spot(size, anchor, side, 260., start, &joins, into),
                };
                let mut found = find(size);
                // Trim the box a little if that keeps it where they asked.
                let slim = [(widest + 20.).max(80.) * u, size[1]];
                if slim[0] < size[0]
                    && (found.is_none()
                        || side.is_some_and(|k| found.is_some_and(|f| f.2 != Some(k))))
                {
                    if let Some(tight) = find(slim) {
                        if found.is_none() || tight.2 == side {
                            found = Some(tight);
                        }
                    }
                }
                let (_, r, used) = found.ok_or_else(|| self.crowded())?;
                if side.is_some() && used != side {
                    moved = Some(used.map_or("elsewhere", |s| SIDES[s]));
                } else if (place.is_some() || !ends.is_empty()) && between(r, anchor) > FAR * u {
                    moved = Some("farther away");
                }
                let mut put = |mark: Value, scratch: &mut Self| {
                    scratch.drew(&mark);
                    marks.push(mark);
                };
                let mut frame = json!({"kind":"box","x":tidy(r[0]),"y":tidy(r[1]),"x2":tidy(r[2]),"y2":tidy(r[3])});
                if let [one] = &lines[..] {
                    frame["text"] = json!(one);
                }
                put(frame, &mut scratch);
                if lines.len() > 1 {
                    for (n, l) in lines.iter().enumerate() {
                        let x = center(r)[0] - wide(l) * u / 2.;
                        let y = r[1] + (15. + 26. * n as f64) * u;
                        put(label([x, y], l), &mut scratch);
                    }
                }
                let new = self.items.len();
                for (i, out) in ends {
                    let to = self.edge(i);
                    let (p, q) = if out { (r, to) } else { (to, r) };
                    let path = scratch
                        .path(p, q, &[i, new])
                        .ok_or_else(|| self.crowded())?;
                    for m in arrow(&path) {
                        put(m, &mut scratch);
                    }
                }
                if let [a, b] = held[..] {
                    // Inserted between two things: one arrow in, one arrow out.
                    for (p, q, skip) in [(self.edge(a), r, [a, new]), (r, self.edge(b), [b, new])] {
                        let path = scratch.path(p, q, &skip).ok_or_else(|| self.crowded())?;
                        for m in arrow(&path) {
                            put(m, &mut scratch);
                        }
                    }
                }
                if let Some(note) = note {
                    let rows = scratch.write(note, r, Some(1), 40., 8. * u, false)?.0;
                    if strays(&rows, r, u) {
                        moved = moved.or(Some("its note farther away"));
                    }
                    for m in rows {
                        put(m, &mut scratch);
                    }
                }
            }
            Order::Text { words, place } => {
                let (anchor, side, _) = self.anchor(Some(place), None)?;
                let inside = matches!(place, Place::Inside(_));
                let write = |inside| self.write(words, anchor, side, 260., 10. * u, inside);
                // With no room in there, words beside the box say more than nothing.
                let (rows, used) = match write(inside) {
                    Err(_) if inside => {
                        moved = Some("beside it, with no clear room inside");
                        write(false)?
                    }
                    found => found?,
                };
                if side.is_some() && used != side {
                    moved = Some(used.map_or("elsewhere", |s| SIDES[s]));
                } else if strays(&rows, anchor, u) {
                    moved = Some("farther away");
                }
                marks = rows;
            }
            Order::Arrow { from, to, words } => {
                let (a, b) = (self.whole(from)?, self.whole(to)?);
                if a == b {
                    return Err("Use two different ends.".into());
                }
                let path = self
                    .path(self.edge(a), self.edge(b), &[a, b])
                    .ok_or("No clear way between those two. Draw it with arrow X Y X2 Y2.")?;
                marks.extend(arrow(&path));
                if let Some(words) = words {
                    let mut scratch = self.copy();
                    marks.iter().for_each(|m| scratch.drew(m));
                    // Beside the longest stretch of the arrow.
                    let w = path
                        .windows(2)
                        .max_by(|a, b| far(a[0], a[1]).total_cmp(&far(b[0], b[1])))
                        .unwrap();
                    let p = [w[0][0].midpoint(w[1][0]), w[0][1].midpoint(w[1][1])];
                    let at = [p[0], p[1], p[0], p[1]];
                    let rows = scratch.write(words, at, None, 0., 10. * u, false)?.0;
                    if strays(&rows, at, u) {
                        moved = Some("its words farther away");
                    }
                    marks.extend(rows);
                }
            }
            Order::Labeled { line, words } => {
                let [a, b] = *line;
                let mark = json!({"kind":"arrow","x":a[0],"y":a[1],"x2":b[0],"y2":b[1]});
                let mut scratch = self.copy();
                scratch.drew(&mark);
                marks.push(mark);
                // The tail is where a note on a timeline or a pointer belongs.
                let at = [a[0], a[1], a[0], a[1]];
                let side = if (b[1] - a[1]).abs() >= (b[0] - a[0]).abs() {
                    usize::from(b[1] < a[1])
                } else {
                    2 + usize::from(b[0] < a[0])
                };
                let rows = scratch.write(words, at, Some(side), 260., 6. * u, false)?.0;
                if strays(&rows, at, u) {
                    moved = Some("its words farther away");
                }
                marks.extend(rows);
            }
            Order::Around { word, name } if word == "ring" && self.named(name).is_err() => {
                let names = several(name);
                if names.len() < 2 {
                    self.find(name)?;
                }
                let named = names
                    .iter()
                    .map(|n| self.find(n))
                    .collect::<Result<Vec<_>, String>>()?;
                let mut rects: Vec<Rect> = named.iter().map(|&i| self.extent(i)).collect();
                let words = self.words_of(&named);
                rects.extend(words.iter().map(|&t| self.items[t].rect));
                // Draw it tighter before it runs into what is around it.
                let tries = PADS.map(|pad| {
                    let points = loop_around(&rects, pad * u);
                    self.around_others(&points, &named, &rects)
                        .map(|found| (points, found))
                });
                let clear = tries
                    .iter()
                    .position(|t| matches!(t, Ok((_, found)) if found.crosses.is_empty()));
                let best = clear.or(tries.iter().position(Result::is_ok)).unwrap_or(0);
                let (points, found);
                (points, found) = tries.into_iter().nth(best).ok_or("No room for a ring.")??;
                caught = found;
                // Nobody named the words on an arrow, so say they went in.
                caught
                    .holds
                    .extend(words.iter().filter_map(|&t| match self.items[t].inside {
                        None => Some(self.shown(t)),
                        _ => None,
                    }));
                marks.push(json!({"kind":"pen","points":points}));
            }
            Order::Around { word, name } => {
                let r = self.extent(self.find(name)?);
                return Ok(Plan {
                    marks: vec![],
                    moved: None,
                    caught: Caught::default(),
                    around: Some((word.clone(), r)),
                });
            }
        }
        Ok(Plan {
            marks,
            moved,
            caught,
            around: None,
        })
    }

    /// Words that go with these things: a label, which can be longer than its box,
    /// and the words close to an arrow that joins two of them. The title of a box
    /// around them all is neither.
    fn words_of(&self, named: &[usize]) -> Vec<usize> {
        let joins = |arrow: usize| {
            let ends = [self.target(arrow, 0).0, self.target(arrow, 1).0];
            ends.iter().all(|e| e.is_some_and(|i| named.contains(&i)))
        };
        self.of(Kind::Text)
            .filter(|t| !named.contains(t))
            .filter(|&t| match self.items[t].inside {
                Some(b) => named.contains(&b),
                None => self.beside(t).is_some_and(|k| {
                    self.items[k].kind == Kind::Arrow && self.off_line(t, k) <= WORDS && joins(k)
                }),
            })
            .collect()
    }

    /// An id and the start of its words, for a reply.
    fn shown(&self, i: usize) -> String {
        let label: String = self.name(i).chars().take(30).collect();
        format!("{} {label:?}", self.items[i].id)
    }

    /// A ring around a group must not claim a box or a note that was not named.
    /// Handwriting may be an arrow or a stray mark, so it is only reported. So is
    /// the title or the border of a box that holds the whole group.
    fn around_others(
        &self,
        points: &[Point],
        named: &[usize],
        rects: &[Rect],
    ) -> Result<Caught, String> {
        let over = |r: Rect| points.windows(2).any(|l| cuts(l[0], l[1], r));
        let part = |r: Rect| rects.iter().any(|n| within(grow(*n, 0.5), r));
        let around_all = |i: usize| rects.iter().all(|r| within(self.items[i].rect, *r));
        let mut taken = vec![];
        let mut caught = Caught::default();
        for i in (0..self.items.len()).filter(|i| !named.contains(i)) {
            let item = &self.items[i];
            let r = item.rect;
            let inside = surrounds(points, center(r));
            let shown = || self.shown(i);
            match item.kind {
                Kind::Box if around_all(i) => {
                    if points.iter().any(|p| !has(r, *p)) {
                        caught.crosses.push(shown());
                    }
                }
                Kind::Box if !part(r) && (inside || over(r)) => taken.push(shown()),
                // The words in another box go with that box.
                Kind::Text if item.inside.is_none_or(around_all) && !part(r) => {
                    let title = item.inside.is_some();
                    if inside || (over(r) && !title) {
                        taken.push(shown());
                    } else if over(r) {
                        caught.crosses.push(shown());
                    }
                }
                _ => {}
            }
        }
        if !taken.is_empty() {
            let more = taken.len().saturating_sub(8);
            taken.truncate(8);
            let more = if more > 0 {
                format!(" and {more} more")
            } else {
                String::new()
            };
            return Err(format!(
                "That loop would also take in {}{more}. Ring them one at a time, or name those too.",
                taken.join(", ")
            ));
        }
        // An earlier ring in the same color must not hide the writing in it.
        let mut unread = self.unread();
        unread.retain(|&i| !self.group_loop(i));
        caught.holds = self
            .piles(&unread)
            .into_iter()
            .filter(|(r, all)| {
                !all.iter().any(|i| named.contains(i)) && !part(*r) && surrounds(points, center(*r))
            })
            .map(|(_, all)| self.items[all[0]].id.clone())
            .collect();
        Ok(caught)
    }

    fn copy(&self) -> Self {
        Self {
            items: self.items.clone(),
            unit: self.unit,
            view: self.view,
            covered: self.covered.clone(),
        }
    }

    fn crowded(&self) -> String {
        match self.free().first() {
            Some(r) => format!(
                "No clear room there. The largest empty space is {:?}.",
                r.map(|n| n.round() as i64)
            ),
            None => "No clear room in view. Ask the user to scroll or start a new page.".into(),
        }
    }

    #[allow(clippy::type_complexity)]
    fn anchor(
        &self,
        place: Option<&Place>,
        join: Option<usize>,
    ) -> Result<(Rect, Option<usize>, Vec<usize>), String> {
        match place {
            Some(Place::Beside(side, name)) => Ok((self.edge(self.whole(name)?), *side, vec![])),
            Some(Place::Inside(name)) => Ok((self.items[self.whole(name)?].rect, None, vec![])),
            Some(Place::Between(a, b)) => {
                let (a, b) = (self.whole(a)?, self.whole(b)?);
                if a == b {
                    return Err("Use two different ends.".into());
                }
                let (p, q) = (center(self.extent(a)), center(self.extent(b)));
                let m = [p[0].midpoint(q[0]), p[1].midpoint(q[1])];
                Ok(([m[0], m[1], m[0], m[1]], None, vec![a, b]))
            }
            None => match (join, self.free().first()) {
                (Some(i), _) => Ok((self.edge(i), None, vec![])),
                (None, Some(r)) => {
                    let p = [r[0], r[1], r[0], r[1]];
                    Ok((p, None, vec![]))
                }
                _ => Err(self.crowded()),
            },
        }
    }

    fn write(
        &self,
        words: &str,
        anchor: Rect,
        side: Option<usize>,
        loyal: f64,
        start: f64,
        inside: bool,
    ) -> Result<(Vec<Value>, Option<usize>), String> {
        let u = self.unit;
        // Stay close. A wrapped note beside its subject beats a long one far away.
        let mut best: Option<(f64, Vec<Value>, Option<usize>)> = None;
        for limit in [420., 260., 180.] {
            let lines = wrap(words, limit);
            let widest = lines.iter().map(|l| wide(l)).fold(0., f64::max);
            let size = [widest * u, 26. * lines.len() as f64 * u];
            let spot = if inside {
                self.nook(size, anchor)
            } else {
                self.spot(size, anchor, side, loyal, start, &[], None)
            };
            let Some((cost, r, used)) = spot else {
                continue;
            };
            let cost = cost + 14. * u * lines.len() as f64;
            if best.as_ref().is_none_or(|b| cost < b.0) {
                let rows = lines
                    .iter()
                    .enumerate()
                    .map(|(n, l)| label([r[0], r[1] + 26. * n as f64 * u], l))
                    .collect();
                best = Some((cost, rows, used));
            }
        }
        best.map(|(_, rows, used)| (rows, used))
            .ok_or_else(|| self.crowded())
    }
}

/// What a group ring runs into, although nobody named it.
#[derive(Default)]
pub struct Caught {
    /// Handwriting, or the words on an arrow, inside it.
    pub holds: Vec<String>,
    /// A title or a border that its line runs over.
    pub crosses: Vec<String>,
}

pub struct Plan {
    pub marks: Vec<Value>,
    pub moved: Option<&'static str>,
    pub caught: Caught,
    pub around: Option<(String, Rect)>,
}

/// Past this many points, a mark no longer looks like it belongs to its target.
const FAR: f64 = 120.;
fn strays(rows: &[Value], target: Rect, u: f64) -> bool {
    rows.first().is_some_and(|m| {
        let at = |k: &str| m[k].as_f64().unwrap_or(0.);
        let w = wide(m["text"].as_str().unwrap_or("")) * u;
        between([at("x"), at("y"), at("x") + w, at("y") + 26. * u], target) > FAR * u
    })
}

const SIDES: [&str; 4] = ["above", "below", "left", "right"];

#[derive(Clone, Debug, PartialEq)]
pub enum Place {
    Beside(Option<usize>, String),
    Between(String, String),
    Inside(String),
}
#[derive(Clone, Debug, PartialEq)]
pub enum Order {
    Box {
        words: String,
        place: Option<Place>,
        /// The other ends, and whether each arrow points at it.
        links: Vec<(String, bool)>,
        note: Option<String>,
    },
    Text {
        words: String,
        place: Place,
    },
    Arrow {
        from: String,
        to: String,
        words: Option<String>,
    },
    /// An arrow drawn by points, with words at its tail.
    Labeled {
        line: [Point; 2],
        words: String,
    },
    Around {
        word: String,
        name: String,
    },
}

fn tidy(n: f64) -> f64 {
    (n * 100.).round() / 100.
}
fn label(at: Point, words: &str) -> Value {
    json!({"kind":"label","x":tidy(at[0]),"y":tidy(at[1]),"text":words})
}
/// A bent arrow is one pen stroke up to its last leg, then a real arrow.
fn arrow(path: &[Point]) -> Vec<Value> {
    let n = path.len();
    let (a, b) = (path[n - 2], path[n - 1]);
    let head =
        json!({"kind":"arrow","x":tidy(a[0]),"y":tidy(a[1]),"x2":tidy(b[0]),"y2":tidy(b[1])});
    if n == 2 {
        return vec![head];
    }
    // Points close to each bend keep the pen's smoothing from rounding it off.
    let mut points: Vec<Point> = vec![];
    for w in path[..n - 1].windows(2) {
        let d = far(w[0], w[1]).max(1.);
        let near = (6. / d).min(0.3);
        for t in [0., near, 0.5, 1. - near] {
            points.push([0, 1].map(|k| tidy(w[0][k] + (w[1][k] - w[0][k]) * t)));
        }
    }
    points.push(a.map(tidy));
    vec![json!({"kind":"pen","points":points}), head]
}

/// A corner that clearly leaves the straight line between both ends.
fn corner(line: &[Point]) -> Option<Point> {
    let (a, b) = (line[0], line[line.len() - 1]);
    let size = far(a, b).max(1e-6);
    let off =
        |p: &Point| ((b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0])).abs() / size;
    line.iter()
        .copied()
        .max_by(|p, q| off(p).total_cmp(&off(q)))
        .filter(|p| off(p) > 0.25 * size)
}

/// An arrow in one stroke doubles back at its tip. Returns that tip.
fn barb(line: &[Point], unit: f64) -> Option<Point> {
    let start = line[0];
    // The pen can pass the tip twice. The shaft ends at the first time.
    let reach = line.iter().map(|p| far(*p, start)).fold(0., f64::max);
    let at = line
        .iter()
        .position(|p| far(*p, start) >= reach - 2. * unit)?;
    let (tip, tail) = (line[at], &line[at..]);
    let straight = length(&line[..=at]) < reach * 1.25;
    let back = length(tail);
    (straight
        && reach >= 30. * unit
        && back >= 7. * unit
        && back <= (90. * unit).min(reach * 1.5)
        && tail
            .iter()
            .all(|p| far(*p, tip) <= (34. * unit).min(reach * 0.6)))
    .then_some(tip)
}

/// Split on a separator, but never inside quotes.
fn split<'a>(text: &'a str, mark: char) -> Vec<&'a str> {
    let mut parts: Vec<&'a str> = vec![];
    // An odd quote is an inch mark or a typo, not a pair.
    let pairs = text.matches('"').count().is_multiple_of(2);
    let (mut from, mut quoted) = (0, false);
    for (i, c) in text.char_indices() {
        if c == '"' && pairs {
            quoted = !quoted;
        } else if c == mark && !quoted {
            parts.push(text[from..i].trim());
            from = i + c.len_utf8();
        }
    }
    parts.push(text[from..].trim());
    parts
}
/// Two names: `A > B`, `"A" "B"` or `b2 b3`.
fn two(text: &str) -> Option<(String, String)> {
    let text = &text.replace('→', ">");
    let parts = match split(text, '>')[..] {
        // `A -> B` is as common as `A > B`.
        [a, b] => vec![a.trim_end_matches(['-', '=']).trim(), b],
        _ => split(text, ' ')
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect(),
    };
    match parts[..] {
        [a, b] if !a.is_empty() && !b.is_empty() => Some((a.into(), b.into())),
        _ => None,
    }
}
/// The names in `b2 + b4 + b5`. A label such as C++ keeps its own signs, so only
/// a plus with space around it separates names. Plain ids need no space.
fn several(text: &str) -> Vec<&str> {
    let mut parts = vec![];
    let (mut from, mut quoted) = (0, false);
    for (i, c) in text.char_indices() {
        if c == '"' {
            quoted = !quoted;
        } else if c == '+'
            && !quoted
            && text[..i].ends_with(char::is_whitespace)
            && text[i + 1..].starts_with(char::is_whitespace)
        {
            parts.push(text[from..i].trim());
            from = i + 1;
        }
    }
    parts.push(text[from..].trim());
    if parts.len() > 1 {
        return parts.into_iter().filter(|s| !s.is_empty()).collect();
    }
    let ids: Vec<&str> = text
        .split(|c: char| matches!(c, ',' | '+') || c.is_whitespace())
        .filter(|s| !s.is_empty())
        .collect();
    let id = |s: &&str| {
        s.strip_prefix(|c: char| c.is_ascii_lowercase())
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    };
    if ids.iter().all(id) {
        ids
    } else {
        vec![]
    }
}

/// Words this close to an arrow go into a group ring with it, at normal zoom.
const WORDS: f64 = 24.;

/// How far a group ring stays from what it holds, at normal zoom.
const PADS: [f64; 3] = [12., 8., 5.];
/// Points on each full turn of its corners.
const TURN: u32 = 24;

/// Its corners are one circle in equal steps, whatever it goes around. No other
/// outline has that, so those are read as before.
fn from_loop_around(line: &[Point], unit: f64) -> bool {
    let steps: Vec<f64> = line.windows(2).map(|l| far(l[0], l[1])).collect();
    PADS.iter().any(|pad| {
        let step = 2. * pad * unit * (std::f64::consts::PI / f64::from(TURN)).sin();
        let same = |d: &&f64| (**d - step).abs() < 0.03 * step + 0.02;
        // Two of them can fall on a slanted side.
        steps.iter().filter(same).count() >= TURN as usize - 2
            && steps.iter().all(|d| *d > 0.9 * step)
    })
}

/// A rounded loop that hugs all of these, instead of an oval that also takes in
/// what sits between their corners.
fn loop_around(rects: &[Rect], pad: f64) -> Vec<Point> {
    let mut points: Vec<Point> = vec![];
    for r in rects {
        for (x, y) in [(r[0], r[1]), (r[2], r[1]), (r[2], r[3]), (r[0], r[3])] {
            points.extend((0..TURN).map(|i| {
                let (sin, cos) = (f64::from(i) * std::f64::consts::TAU / f64::from(TURN)).sin_cos();
                [x + pad * cos, y + pad * sin]
            }));
        }
    }
    points.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    let turn = |a: Point, b: Point, c: Point| {
        (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
    };
    let half = |points: &mut dyn Iterator<Item = Point>| {
        let mut out: Vec<Point> = vec![];
        for p in points {
            while out.len() > 1 && turn(out[out.len() - 2], out[out.len() - 1], p) <= 1e-9 {
                out.pop();
            }
            out.push(p);
        }
        out.pop();
        out
    };
    let mut hull = half(&mut points.iter().copied());
    hull.extend(half(&mut points.iter().rev().copied()));
    hull.push(hull[0]);
    hull.iter().map(|p| [tidy(p[0]), tidy(p[1])]).collect()
}

pub fn bare(text: &str) -> String {
    text.strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(text)
        .trim()
        .into()
}

pub const NAMED: &str = "By name. NAME is an id from the map (b4), or a visible label. Grapho finds clear space, sizes boxes and routes arrows.
  box WORDS | below NAME | to NAME | note WORDS     sides: above below left right near inside. Each part is optional. `to` and `from` each add an arrow
  box WORDS | between NAME > NAME     adds an arrow in and an arrow out
  text WORDS | right NAME             arrow NAME > NAME | WORDS             ring NAME             underline NAME
  ring NAME + NAME + NAME             one loop around those. Words close to an arrow between them go inside too. Not drawn if another box or typed note would be inside, or if the line would cut through one. The reply lists arrow words and handwriting inside";

/// Is this part an instruction, such as `to b4` or `below Checkout`?
pub fn directs(part: &str) -> bool {
    let (key, value) = part.split_once(char::is_whitespace).unwrap_or((part, ""));
    !value.trim().is_empty()
        && (SIDES.contains(&key)
            || matches!(
                key,
                "near" | "inside" | "in" | "between" | "to" | "from" | "note"
            ))
}

/// Does this end in something like `| below b4`? Then a leading number is a word.
pub fn placed(word: &str, rest: &str) -> bool {
    (word == "arrow" && rest.contains('>'))
        || split(rest, '|')[1..].iter().any(|part| {
            let key = part.split_whitespace().next().unwrap_or_default();
            SIDES.contains(&key)
                || ["near", "inside", "in", "between", "to", "from", "note"].contains(&key)
        })
}

/// A command that uses names. `None` means the numeric form should handle it.
pub fn order(word: &str, rest: &str) -> Option<Result<Order, String>> {
    let parts = split(rest, '|');
    let first = parts[0];
    let help = || Err(format!("Not understood. {NAMED}"));
    let numbers = |s: &&str| s.parse::<f64>().is_ok_and(f64::is_finite);
    let split_at = |c: char| c == ',' || c.is_whitespace();
    if word == "box"
        && first
            .split(split_at)
            .filter(|s| !s.is_empty())
            .take_while(numbers)
            .count()
            >= 4
    {
        return Some(Err(
            "Give a box coordinates or a place by name, not both. Draw it by coordinates, then add `arrow NAME > NAME`.".into(),
        ));
    }
    let place = |part: &str| -> Option<Place> {
        let (side, name) = part.split_once(char::is_whitespace)?;
        let name = name.trim().strip_prefix("of ").unwrap_or(name.trim());
        if side == "inside" || side == "in" {
            return (!name.is_empty()).then(|| Place::Inside(name.into()));
        }
        if side == "between" {
            return two(name).map(|(a, b)| Place::Between(a, b));
        }
        let side = match side {
            "near" => None,
            side => Some(SIDES.iter().position(|s| *s == side)?),
        };
        (!name.is_empty()).then(|| Place::Beside(side, name.into()))
    };
    match word {
        "ring" | "underline" if parts.len() == 1 && !first.is_empty() => Some(Ok(Order::Around {
            word: word.into(),
            name: first.into(),
        })),
        "arrow" if parts.len() <= 2 => {
            let (from, to) = two(first)?;
            let words = parts.get(1).filter(|w| !w.is_empty()).map(|w| bare(w));
            Some(Ok(Order::Arrow { from, to, words }))
        }
        "text" | "note" if parts.len() == 2 && !first.is_empty() => Some(match place(parts[1]) {
            Some(place) => Ok(Order::Text {
                words: bare(first),
                place,
            }),
            None => help(),
        }),
        "box" if !first.is_empty() => {
            let (mut at, mut links, mut note) = (None, vec![], None);
            for part in &parts[1..] {
                let (key, value) = part.split_once(char::is_whitespace).unwrap_or((part, ""));
                let value = value.trim();
                match key {
                    "to" | "from" if links.len() < 4 && !value.is_empty() => {
                        links.push((value.into(), key == "to"));
                    }
                    "note" if note.is_none() && !value.is_empty() => note = Some(bare(value)),
                    _ if at.is_none() => match place(part) {
                        Some(p) => at = Some(p),
                        None => return Some(help()),
                    },
                    _ => return Some(help()),
                }
            }
            Some(Ok(Order::Box {
                words: bare(first),
                place: at,
                links,
                note,
            }))
        }
        _ => None,
    }
}

#[cfg(test)]
#[path = "scene_tests.rs"]
mod tests;
