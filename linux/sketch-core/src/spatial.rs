use std::collections::HashMap;
type Extent = [f64; 4];
// Oversize marks have their own list. A zoomed-out view scans the contiguous
// extents once instead of materializing all cells in an unbounded rectangle.
type Cell = (i64, i64);
fn cells([x, y, u, v]: Extent) -> Option<impl Iterator<Item = Cell>> {
    let [x, y, u, v] = [x, y, u, v].map(|n| (n / 512.).floor() as i64);
    if u < x || v < y || (u as i128 - x as i128 + 1).saturating_mul(v as i128 - y as i128 + 1) > 128
    {
        return None;
    }
    Some((x..=u).flat_map(move |i| (y..=v).map(move |j| (i, j))))
}
#[derive(Default)]
pub struct SpatialIndex {
    rects: Vec<Option<Extent>>,
    cumulative: Vec<Option<Extent>>,
    grid: HashMap<Cell, Vec<usize>>,
    large: Vec<usize>,
}
impl SpatialIndex {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn push(&mut self, rect: Option<Extent>) {
        let idx = self.rects.len();
        let union = match (self.cumulative.last(), rect) {
            (None, r) => r,
            (Some(Some([a, b, c, d])), Some([x, y, u, v])) => {
                Some([a.min(x), b.min(y), c.max(u), d.max(v)])
            }
            _ => None,
        };
        self.rects.push(rect);
        self.cumulative.push(union);
        if let Some(it) = rect.and_then(cells) {
            for cell in it {
                self.grid.entry(cell).or_default().push(idx);
            }
        } else {
            self.large.push(idx);
        }
    }

    pub fn pop(&mut self) {
        let Some(rect) = self.rects.pop() else { return };
        self.cumulative.pop();
        if let Some(it) = rect.and_then(cells) {
            for cell in it {
                if let Some(ids) = self.grid.get_mut(&cell) {
                    ids.pop();
                    if ids.is_empty() {
                        self.grid.remove(&cell);
                    }
                }
            }
        } else {
            self.large.pop();
        }
    }
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn bounds(&self) -> Option<Extent> {
        self.cumulative.last().copied().flatten()
    }

    pub fn positions(&self, view: Extent, newest: bool, limit: usize) -> Vec<usize> {
        let [x, y, u, v] = view;
        let visible = |i: &usize| match self.rects[*i] {
            Some([a, b, c, d]) => c >= x && d >= y && a <= u && b <= v,
            None => true,
        };
        if let Some(it) = cells(view).filter(|_| self.rects.len() >= 128 && !self.grid.is_empty()) {
            // Most word links ask for only the newest six, even on very dense paper.
            // At most 'limit' visible items per bucket can enter the final result.
            let mut hits = Vec::new();
            let mut scan = |bucket: &[usize]| {
                if newest {
                    hits.extend(bucket.iter().rev().copied().filter(visible).take(limit));
                } else {
                    hits.extend(bucket.iter().copied().filter(visible).take(limit));
                }
            };
            scan(&self.large);
            for key in it {
                if let Some(ids) = self.grid.get(&key) {
                    scan(ids);
                }
            }
            hits.sort_unstable();
            hits.dedup();
            if newest {
                hits.reverse();
            }
            hits.truncate(limit);
            hits
        } else if newest {
            (0..self.rects.len())
                .rev()
                .filter(visible)
                .take(limit)
                .collect()
        } else {
            (0..self.rects.len()).filter(visible).take(limit).collect()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::SpatialIndex;
    #[test]
    fn sparse_queries_preserve_order_through_edits() {
        let mut idx = SpatialIndex::new();
        for i in 0..2048 {
            let x = f64::from(i) - 1300.0;
            idx.push(Some([x, 0., x + 100., 5.]));
        }
        let view = [0., 0., 50., 5.];
        assert_eq!(
            idx.positions(view, true, 6),
            vec![1350, 1349, 1348, 1347, 1346, 1345]
        );
        idx.push(None);
        assert_eq!(idx.positions(view, true, 1), vec![2048]);
        assert!(idx.bounds().is_none());
        idx.pop();
        assert_eq!(idx.bounds(), Some([-1300., 0., 847., 5.]));
        idx.clear();
        assert!(idx.positions(view, false, 6).is_empty());
    }
}
