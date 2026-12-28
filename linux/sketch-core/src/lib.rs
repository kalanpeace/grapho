//! Shared drawing data and spatial lookups. No Python or GTK in the portable build.
#[cfg(feature = "portable")]
pub mod evidence;
pub mod spatial;

#[cfg(any(feature = "desktop", all(feature = "python", target_os = "linux")))]
mod capture;
#[cfg(all(feature = "python", target_os = "linux"))]
mod ink;
#[cfg(all(feature = "python", target_os = "linux"))]
mod mcp;
#[cfg(feature = "desktop")]
pub mod paths;
#[cfg(feature = "desktop")]
pub mod reader;
#[cfg(feature = "desktop")]
pub mod record;
#[cfg(feature = "desktop")]
pub mod render;
#[cfg(feature = "desktop")]
pub mod session;
#[cfg(all(feature = "python", target_os = "linux"))]
mod bindings {
    use super::{capture, ink, mcp, spatial};
    use pyo3::prelude::*;

    #[pymodule]
    fn _sketch_linux(m: &Bound<'_, PyModule>) -> PyResult<()> {
        m.add("ABI", 1)?;
        m.add_class::<capture::Capture>()?;
        m.add_class::<ink::Pen>()?;
        m.add_class::<PySpatial>()?;
        m.add_class::<mcp::Head>()?;
        m.add_function(wrap_pyfunction!(mcp::serve, m)?)?;
        Ok(())
    }

    #[pyclass(name = "SpatialIndex")]
    struct PySpatial(spatial::SpatialIndex);
    #[pymethods]
    impl PySpatial {
        #[new]
        fn new() -> Self {
            Self(spatial::SpatialIndex::new())
        }
        #[pyo3(signature=(rect))]
        fn push(&mut self, rect: Option<[f64; 4]>) {
            self.0.push(rect)
        }
        fn pop(&mut self) {
            self.0.pop()
        }
        fn clear(&mut self) {
            self.0.clear()
        }
        fn positions(&self, view: [f64; 4], newest: bool, limit: usize) -> Vec<usize> {
            self.0.positions(view, newest, limit)
        }
        fn bounds(&self) -> Option<[f64; 4]> {
            self.0.bounds()
        }
    }
}
