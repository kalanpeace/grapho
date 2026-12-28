//! Keep geometry off the Python per-sample path. Cairo still paints the exact same segments.
use pyo3::prelude::*;
use pyo3::types::PyList;

type PixelRect = (i64, i64, i64, i64);

#[pyclass]
pub struct Pen {
    last: (i64, i64),
    bounds: [i64; 4],
}

#[pymethods]
impl Pen {
    #[new]
    fn new(x: i64, y: i64) -> Self {
        Self {
            last: (x, y),
            bounds: [x, y, x, y],
        }
    }

    #[getter]
    fn extent(&self) -> (i64, i64, i64, i64) {
        let [x, y, u, v] = self.bounds;
        (x, y, u, v)
    }

    fn sample(
        &mut self,
        points: &Bound<'_, PyList>,
        xy: (f64, f64),
        ms: u64,
        area: (f64, f64, f64, f64),
        view: (f64, f64, f64),
        width: f64,
    ) -> PyResult<Option<PixelRect>> {
        let (a, b, w, h) = area;
        let (left, top, z) = view;
        let (x, y) = xy;
        if !x.is_finite() || !y.is_finite() || !z.is_finite() || z <= 0.0 || ms > i64::MAX as u64 {
            return Err(pyo3::exceptions::PyValueError::new_err("Invalid point"));
        }
        // Python round() uses ties-to-even, including for negative world coordinates.
        let px = (left + (x - a).min(w).max(0.) / z).round_ties_even() as i64;
        let py = (top + (y - b).min(h).max(0.) / z).round_ties_even() as i64;
        let (i, j) = self.last;
        if (px, py) == self.last {
            return Ok(None);
        }
        points.append(PyList::new(points.py(), [px, py, ms as i64])?)?;
        self.last = (px, py);
        let [x, y, u, v] = self.bounds;
        self.bounds = [x.min(px), y.min(py), u.max(px), v.max(py)];
        let (x, y) = (a + (i as f64 - left) * z, b + (j as f64 - top) * z);
        let (u, v) = (a + (px as f64 - left) * z, b + (py as f64 - top) * z);
        let pad = width * z + 8.;
        Ok(Some((
            (x.min(u) - pad) as i64,
            (y.min(v) - pad) as i64,
            (((u - x).abs() + 2. * pad) as i64).saturating_add(1),
            (((v - y).abs() + 2. * pad) as i64).saturating_add(1),
        )))
    }
}
