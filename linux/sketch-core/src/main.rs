//! Lightweight CLI and stdio host. Only the board executable links GTK.
use _sketch_linux::{paths, reader, session};
use std::{os::unix::process::CommandExt, process::Command};

mod installer;
use std::path::Path;

fn packaged(exe: &Path) -> bool {
    exe.file_name().is_some_and(|name| name == "grapho")
}

fn panel_path(exe: &Path) -> PathBuf {
    exe.with_file_name(if packaged(exe) {
        "grapho-panel"
    } else {
        "voice-sketch-panel"
    })
}

fn board(args: &[String]) -> Res<()> {
    let panel = panel_path(&env::current_exe().map_err(err)?);
    Err(format!(
        "Cannot start the Rust panel. Build both binaries. {}",
        Command::new(panel).args(args).exec()
    ))
}
use paths::{err, Res};
use std::{env, fs, os::unix::fs::symlink, path::PathBuf, process::ExitCode};

const USAGE: &str = "Grapho • Linux
  voice-sketch [board]          Open independent paper
  voice-sketch mcp              Read the open board over stdio
  voice-sketch handoff [short|off|full]
  voice-sketch captions [--share] [--from-now | --offset-ms N]
  voice-sketch sketches [list|live|latest|ID] [--search TEXT] [--limit N] [--cursor C]
      [--find TEXT | --focus [PHRASE] | --references | --brief | --notation | --inkml |
       --drawing | --at SECONDS | --json | --crop ID | --changes |
       --frames ID_OR_SECONDS | --burst ID_OR_SECONDS]
  voice-sketch install          Add a local launcher for this executable";

fn usage() -> String {
    if env::current_exe().is_ok_and(|p| packaged(&p)) {
        USAGE.replace("voice-sketch", "grapho").replace(
            "Add a local launcher for this executable",
            "Install this package for the current user",
        )
    } else {
        USAGE.to_owned()
    }
}

fn install() -> Res<()> {
    use std::fmt::Write;
    let target = env::current_exe().map_err(err)?;
    if packaged(&target) {
        return installer::install(&target);
    }
    let bin = env::var_os("XDG_BIN_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| paths::home().join(".local/bin"));
    let desk = env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| paths::home().join(".local/share"))
        .join("applications");
    paths::mkdir(&bin)?;
    paths::mkdir(&desk)?;
    let name = bin.join("voice-sketch");
    let launcher = desk.join("local-voice-sketch.desktop");
    if name.exists() || name.is_symlink() {
        let current = fs::canonicalize(&name).map_err(err)?;
        // A checkout launcher may already be installed. It follows rebuilds.
        let checkout = target
            .ancestors()
            .nth(5)
            .filter(|_| target.ends_with("linux/sketch-core/target/release/voice-sketch"))
            .and_then(|dir| dir.join("voice-sketch").canonicalize().ok());
        if current != target && checkout.as_ref() != Some(&current) {
            return Err(format!("Will not replace {}", name.display()));
        }
    } else {
        symlink(&target, &name).map_err(err)?
    }
    if !launcher.exists() && !launcher.is_symlink() {
        let mut path = String::new();
        for c in name.to_string_lossy().chars() {
            match c {
                '\n' | '\r' => return Err("Unexpected newline in launcher path".into()),
                '%' => path.push('%'),
                '"' | '$' | '`' | '\\' => path.push('\\'),
                _ => {}
            }
            path.write_char(c).unwrap();
        }
        let text=format!("[Desktop Entry]\nType=Application\nName=Grapho\nExec=\"{path}\"\nIcon=applications-graphics\nTerminal=false\nStartupWMClass=local-voice-sketch\nCategories=Graphics;2DGraphics;\n");
        use std::io::Write as _;
        fs::File::create_new(launcher)
            .and_then(|mut f| f.write_all(text.as_bytes()))
            .map_err(err)?;
    }
    println!("{}", name.display());
    Ok(())
}
fn cli(args: &[String]) -> Res<()> {
    let Some((cmd, args)) = args.split_first() else {
        return board(&[]);
    };
    if cmd == "-h"
        || cmd == "--help"
        || (args == ["--help"] && !matches!(cmd.as_str(), "sketches" | "captions"))
    {
        println!("{}", usage());
        return Ok(());
    }
    match cmd.as_str() {
        "--version" if args.is_empty() => {
            println!("{}", installer::VERSION);
            Ok(())
        }
        "install" if args.is_empty() => install(),
        "handoff" if args.len() <= 1 => {
            println!("{}", session::preference(args.first().map(String::as_str))?);
            Ok(())
        }
        "captions" => reader::captions(args),
        "sketches" => reader::sketches(args),
        "mcp" if args.is_empty() => reader::serve(),
        "board" => board(args),
        _ => Err(usage()),
    }
}
fn main() -> ExitCode {
    // Only our own short-lived process. Never change the host's permissions or GPU settings.
    unsafe {
        libc::umask(0o077);
    }
    match cli(&env::args().skip(1).collect::<Vec<_>>()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("Grapho: {e}");
            ExitCode::FAILURE
        }
    }
}
