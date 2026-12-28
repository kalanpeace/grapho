//! Keep command-line reads independent of the paper renderer.
use std::{env, os::unix::process::CommandExt, process::Command};
use voice_sketch_mac::reader;

fn err(e: std::io::Error) -> String {
    e.to_string()
}

const HELP: &str = "Grapho for Mac
  grapho [board]
  grapho captions [--share] [--from-now | --offset-ms MS]
  grapho sketches [list|live|latest|ID] [--search TEXT] [--limit N] [--cursor C] [--wait-ms MS]
      [--find TEXT | --focus [PHRASE] | --references | --brief | --notation | --inkml |
       --drawing | --at SECONDS | --json | --crop ID | --changes |
       --frames ID_OR_SECONDS | --burst ID_OR_SECONDS]
  grapho map [--hook]    What is on the open page: boxes, arrows, rings, notes and free space.
                         --hook is for a Claude Code prompt hook. See the Mac guide
  grapho canvas [add]    Read the Co-draw viewport or propose a JSON batch from stdin
  grapho canvas cue      Propose a pointer from a final, user-issued voice cue on stdin
  grapho pen ['COMMAND' ...]    Draw real ink now, from arguments or lines on stdin. See --help.
  grapho feed [--once]  Stream local ink and shared words as JSON lines until Co-draw ends
  grapho watch ['instruction']   Codex follows new ink on this page. Ctrl-C stops.
  grapho draw ['instruction']    Ask Codex for one blue reply to current ink.
  Both send recent marks and labels to Codex without audio, captions or pixels.
  They include circled control names only if you share them on Screen.
  grapho pair codex|claude 'instruction'   Request one blue suggestion
  grapho pair codex|claude --watch ['instruction']   Follow new shared finals. Ctrl-C stops.
  grapho pair codex|claude --follow   Follow new shared finals, and answer when you pause after drawing or typing. Sends the labels and layout of everything drawn on this surface. Ctrl-C stops.
  grapho pair codex|claude --watch-ink 'instruction'   Follow new marks, without captions or audio. Ctrl-C stops.
  grapho mcp";

// macOS can return the invocation symlink in a Homebrew or user bin directory.
// Locate both the worker and the app relative to the real bundle.
fn launcher() -> Result<std::path::PathBuf, String> {
    env::current_exe()
        .and_then(|path| path.canonicalize())
        .map_err(err)
}

fn cli(args: &[String]) -> Result<(), String> {
    let (cmd, args) = args
        .split_first()
        .map(|(c, a)| (c.as_str(), a))
        .unwrap_or(("board", &[]));
    match cmd {
        "--native" | "mcp" if args.is_empty() => {
            let helper = launcher()?.with_file_name("voice-sketch-worker");
            return Err(Command::new(helper).arg(cmd).exec().to_string());
        }
        "board" if args.is_empty() => return voice_sketch_mac::canvas::open_board(),
        "feed" => return reader::feed(args),
        "watch" | "draw" => {
            let flag = if cmd == "watch" {
                "--watch-ink"
            } else {
                "--draw-ink"
            };
            let instruction = match args {
                [] => {
                    r#"Use last_user_mark. If loop is true, point to that circle with {"point":true}. Otherwise add one related pen stroke beside the mark, 3 to 7 points, no text or boxes. Skip if there is no human mark."#
                }
                [prompt] => prompt,
                _ => return Err(HELP.into()),
            };
            return reader::pair(&["codex".into(), flag.into(), instruction.into()]);
        }
        "pair" => return reader::pair(args),
        "pen" => return voice_sketch_mac::pen::cli(args),
        "map" if args == ["--hook"] => voice_sketch_mac::canvas::hook(),
        "map" if args.is_empty() => return voice_sketch_mac::canvas::map(),
        "canvas" => return voice_sketch_mac::canvas::cli(args),
        "captions" => return reader::captions(args),
        "sketches" => return reader::sketches(args),
        "--version" if args.is_empty() => {
            println!("Grapho {} (Mac Swift + Rust)", env!("CARGO_PKG_VERSION"))
        }
        "--help" | "-h" => println!("{HELP}"),
        "install" => return Err("Run macos/VoiceSketch/install.sh from a checkout.".into()),
        _ => return Err(HELP.into()),
    }
    Ok(())
}
fn main() {
    unsafe {
        libc::umask(0o077);
    }
    if let Err(e) = cli(&env::args().skip(1).collect::<Vec<_>>()) {
        eprintln!("{e}");
        std::process::exit(2);
    }
}
