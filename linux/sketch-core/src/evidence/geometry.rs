//! Sparse box index in world coordinates and bounded hints for loops.
use super::*;
use std::collections::BTreeSet;

fn samples(points: &[Value], limit: usize) -> impl Iterator<Item = &Value> {
    let n = points.len();
    (0..n.min(limit)).map(move |i| {
        &points[if n <= limit {
            i
        } else {
            ((i as f64) * (n - 1) as f64 / (limit - 1) as f64).round_ties_even() as usize
        }]
    })
}

pub(super) fn preview(points: &[Value]) -> String {
    let parts = samples(points, 16)
        .map(|p| format!("{} {}", p[0], p[1]))
        .collect::<Vec<_>>();
    format!("M{}", parts.join(" L"))
}

pub(super) fn bounds(points: &[Value]) -> Value {
    let first = &points[0];
    let (mut x, mut y, mut u, mut v) = (&first[0], &first[1], &first[0], &first[1]);
    for p in &points[1..] {
        if number(&p[0]) < number(x) {
            x = &p[0]
        }
        if number(&p[0]) > number(u) {
            u = &p[0]
        }
        if number(&p[1]) < number(y) {
            y = &p[1]
        }
        if number(&p[1]) > number(v) {
            v = &p[1]
        }
    }
    json!({"x":x,"y":y,"width":diff(u,x),"height":diff(v,y)})
}

type Cell = (i64, i64);
fn cell(v: f64) -> i64 {
    (v / 256.).floor() as i64
}
fn xywh(b: &Value) -> (f64, f64, f64, f64) {
    (
        number(&b["x"]),
        number(&b["y"]),
        number(&b["width"]),
        number(&b["height"]),
    )
}

fn cells(b: &Value) -> Vec<Cell> {
    let (x, y, w, h) = xywh(b);
    let (x0, y0, x1, y1) = (
        cell(x - 16.),
        cell(y - 16.),
        cell(x + w + 16.),
        cell(y + h + 16.),
    );
    if x1
        .abs_diff(x0)
        .saturating_add(1)
        .saturating_mul(y1.abs_diff(y0).saturating_add(1))
        > 64
    {
        return vec![];
    }
    (x0..=x1)
        .flat_map(|i| (y0..=y1).map(move |j| (i, j)))
        .collect()
}

#[derive(Default)]
pub(super) struct Boxes {
    grid: HashMap<Cell, Vec<usize>>,
    large: Vec<usize>,
}

impl Boxes {
    pub(super) fn change(&mut self, b: &Value, i: usize, adding: bool) {
        if kind(b) != "box" {
            return;
        }
        let cells = cells(b);
        // Undo usually touches the end of a bucket. An eraser can take any item.
        let edit = |bucket: &mut Vec<usize>| match (bucket.binary_search(&i), adding) {
            (Err(at), true) => bucket.insert(at, i),
            (Ok(at), false) => {
                bucket.remove(at);
            }
            _ => {}
        };
        if cells.is_empty() {
            edit(&mut self.large);
        }
        for c in cells {
            if adding {
                edit(self.grid.entry(c).or_default())
            } else if let Some(bucket) = self.grid.get_mut(&c) {
                edit(bucket);
                if bucket.is_empty() {
                    self.grid.remove(&c);
                }
            }
        }
    }
    pub(super) fn hits(&self, p: &Value, steps: &[Value]) -> Vec<Value> {
        let (x, y) = (number(&p[0]), number(&p[1]));
        let bucket = self
            .grid
            .get(&(cell(x), cell(y)))
            .map(Vec::as_slice)
            .unwrap_or_default();
        let mut indices: Vec<_> = bucket
            .iter()
            .chain(&self.large)
            .copied()
            .filter(|&i| {
                let (a, b, w, h) = xywh(&steps[i]);
                (a - x)
                    .max(x - a - w)
                    .max(0.)
                    .hypot((b - y).max(y - b - h).max(0.))
                    <= 16.
            })
            .collect();
        if !self.large.is_empty() {
            indices.sort_unstable()
        }
        indices
            .into_iter()
            .map(|i| steps[i]["id"].clone())
            .collect()
    }
    pub(super) fn endpoint(&self, p: &Value, steps: &[Value]) -> Value {
        let mut e = json!({"x":p[0],"y":p[1]});
        let ids = self.hits(p, steps);
        if !ids.is_empty() {
            e["near_boxes"] = Value::Array(ids)
        }
        e
    }

    pub(super) fn circled(&self, points: &[Value], bounds: &Value, steps: &[Value]) -> Vec<Value> {
        let (x, y, w, h) = xywh(bounds);
        if points.len() < 8 || self.grid.is_empty() || w.min(h) < 8. {
            return vec![];
        }
        let path: Vec<_> = samples(points, 64)
            .map(|p| (number(&p[0]), number(&p[1])))
            .collect();
        let last = path[path.len() - 1];
        let gap = ((path[0].0 - last.0) / w).hypot((path[0].1 - last.1) / h);
        if gap > 0.48 {
            return vec![];
        }
        let normalize = |(px, py): (f64, f64)| ((px - x) / w - 0.5, (py - y) / h - 0.5);
        let (ex, ey) = normalize(last);
        let (mut a, mut b) = (ex, ey);
        let (mut area, mut length) = (0f64, 0f64);
        for &sample in &path {
            let (u, v) = normalize(sample);
            if !(0.075..=0.43).contains(&(u * u + v * v)) {
                return vec![];
            }
            area += a * v - b * u;
            length += (u - a).hypot(v - b);
            (a, b) = (u, v);
        }
        if !(1.1..=1.83).contains(&area.abs()) || length > 4.4 {
            return vec![];
        }
        let (sx, sy) = normalize(path[0]);
        if gap > 0.22 && area * (sx * ey - sy * ex) <= 0. {
            return vec![];
        }

        // A partial answer would misrepresent the group. Drop crowded regions.
        let mut candidates = BTreeSet::new();
        let mut budget = 256;
        for c in cells(bounds) {
            if let Some(bucket) = self.grid.get(&c) {
                if budget < bucket.len() {
                    return vec![];
                }
                budget -= bucket.len();
                candidates.extend(bucket.iter().copied());
            }
        }
        let mut found = vec![];
        for i in candidates {
            let (bx, by, bw, bh) = xywh(&steps[i]);
            if bw > w || bh > h {
                continue;
            }
            let (cx, cy) = (bx + bw / 2., by + bh / 2.);
            if !(x < cx && cx < x + w && y < cy && cy < y + h) {
                continue;
            }
            let (mut a, mut b) = last;
            let mut inside = false;
            for &(u, v) in &path {
                if (b > cy) != (v > cy) && cx < a + (cy - b) * (u - a) / (v - b) {
                    inside = !inside
                }
                (a, b) = (u, v);
            }
            if inside {
                found.push(steps[i]["id"].clone());
                if found.len() > 12 {
                    return vec![];
                }
            }
        }
        found
    }
}
