//! Long-lived processes that can render previews. The UI calls this directly.
use core_sketch::evidence;
use voice_sketch_mac::{paths, reader, serve_agent};
#[path = "../board.rs"]
mod board;
#[path = "../render.rs"]
mod drawing;

mod render {
    pub use crate::drawing::{main_view, paper};
    use serde_json::Value;
    pub fn preview(rows: &[Value]) -> Result<Vec<u8>, String> {
        let shown: Vec<_> = crate::board::visible(rows)
            .into_iter()
            .map(|(_, mark)| mark)
            .collect();
        if shown.is_empty() {
            return Ok(Vec::new());
        }
        let viewport = rows.iter().rev().find(|e| {
            matches!(e["action"].as_str(), Some("draw" | "view")) && e["size"].is_array()
        });
        crate::drawing::preview(&shown, viewport).map_err(|e| e.to_string())
    }
}

fn main() {
    unsafe {
        libc::umask(0o077);
    }
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    let result = match args.as_slice() {
        [op] if op == "--native" => board::serve().map_err(|e| e.to_string()),
        [op] if op == "mcp" => serve_agent(render::preview),
        _ => Err("Use the voice-sketch command.".to_string()),
    };
    if let Err(e) = result {
        eprintln!("{e}");
        std::process::exit(2)
    }
}
