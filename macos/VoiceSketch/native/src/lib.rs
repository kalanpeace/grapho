//! macOS runtime, shared by the signed app, command line and the live agent tools.
use core_sketch::evidence;

mod agent;
pub mod canvas;
mod media;
pub mod paths;
pub mod pen;
#[path = "../../../../linux/sketch-core/src/reader.rs"]
pub mod reader;
mod scene;

// Only the worker links the renderer. The stdio server owns one renderer for its lifetime.
mod render {
    use serde_json::Value;
    pub type Preview = fn(&[Value]) -> Result<Vec<u8>, String>;
    pub static PREVIEW: std::sync::OnceLock<Preview> = std::sync::OnceLock::new();
    pub fn preview(rows: &[Value]) -> Result<Vec<u8>, String> {
        let provider = PREVIEW.get().ok_or("No renderer available.")?;
        provider(rows)
    }
}
pub fn serve_agent(preview: render::Preview) -> Result<(), String> {
    render::PREVIEW
        .set(preview)
        .map_err(|_| "Renderer already set.")?;
    reader::serve()
}

mod mac_media {
    use crate::media::run;
    pub use crate::media::seconds_ms as seconds;
    use serde_json::Value;
    use std::path::Path;
    pub fn crop(folder: &Path, meta: &Value, _: &Value, id: &str) -> Result<Value, String> {
        run(folder, meta, "--crop", id, 1).map_err(|e| e.to_string())
    }
    pub fn frames(
        folder: &Path,
        meta: &Value,
        _: &Value,
        target: &str,
        native: bool,
    ) -> Result<Value, String> {
        run(
            folder,
            meta,
            if native { "--burst" } else { "--frames" },
            target,
            1,
        )
        .map_err(|e| e.to_string())
    }
    pub fn changes(folder: &Path, meta: &Value, limit: usize) -> Result<Value, String> {
        run(folder, meta, "--changes", "", limit).map_err(|e| e.to_string())
    }
}
