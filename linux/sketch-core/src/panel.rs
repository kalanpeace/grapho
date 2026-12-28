//! GTK process launched by voice-sketch board. It owns the private draft.
use _sketch_linux::{paths, record, render, session};
mod window;
fn run(args: &[String]) -> paths::Res<()> {
    if args == ["--version"] {
        println!("Grapho {} (Linux Rust)", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    if args.is_empty() {
        return window::open(None);
    }
    if args.len() == 2 && args[0] == "--dictation-start" {
        let start = args[1].parse::<f64>().map_err(|_| "Invalid start time")?;
        if !(0.0..=430.0).contains(&(paths::monotonic() - start))
            || paths::dictation() != "recording"
        {
            return Err("No matching dictation in progress".into());
        }
        return window::open(Some(start));
    }
    Err("Usage: voice-sketch board".into())
}
fn main() -> std::process::ExitCode {
    unsafe {
        libc::umask(0o077);
    }
    if let Err(e) = run(&std::env::args().skip(1).collect::<Vec<_>>()) {
        eprintln!("Grapho: {e}");
        std::process::ExitCode::FAILURE
    } else {
        std::process::ExitCode::SUCCESS
    }
}
