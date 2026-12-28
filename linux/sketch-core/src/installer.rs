//! Per-user Grapho package. Each process opens its panel next to its own
//! executable, so switching the active pair never mixes two installations.
use _sketch_linux::paths::{self, err, Res};
use std::env;
use std::fs::{self, File};
use std::io::{self, Read};
use std::os::unix::fs::{symlink, DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;

pub const VERSION: &str = concat!("Grapho ", env!("CARGO_PKG_VERSION"), " (Linux Rust)");

fn absolute(variable: &str, fallback: &str) -> Res<PathBuf> {
    let dir = env::var_os(variable)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| paths::home().join(fallback));
    if !dir.is_absolute() {
        return Err(format!("{variable} must be an absolute path"));
    }
    Ok(dir)
}

fn desktop(exe: &Path) -> Res<String> {
    // Desktop entry string parsing consumes the first layer of escapes.
    // A second layer protects the quoted Exec argument. No shell is used.
    let mut text = String::new();
    for c in exe.to_str().ok_or("Launcher path must be UTF-8")?.chars() {
        match c {
            '%' => text.push_str("%%"),
            '\\' => text.push_str(r"\\\\"),
            '"' | '$' | '`' => {
                text.push_str(r"\\");
                text.push(c)
            }
            '=' => return Err("The desktop launcher path cannot contain an equals sign".into()),
            c if c.is_control() => return Err("Invalid control character in launcher path".into()),
            c => text.push(c),
        }
    }
    // GLib checks the executable before it expands %% in desktop entries.
    // Keep the escaped path in an argument for these uncommon directories.
    let prefix = if text.contains('%') {
        "/usr/bin/env -- "
    } else {
        ""
    };
    Ok(format!("[Desktop Entry]\nType=Application\nName=Grapho\nComment=Sketch and share a drawing with an agent\nExec={prefix}\"{text}\"\nIcon=applications-graphics\nTerminal=false\nStartupWMClass=local-voice-sketch\nCategories=Graphics;2DGraphics;\nKeywords=sketch;ink;whiteboard;voice;\n"))
}

// Return whether the link is missing. Never take over a foreign command,
// desktop file or dangling symlink, even when its target has disappeared.
fn needs_link(path: &Path, target: &Path) -> Res<bool> {
    match fs::read_link(path) {
        Ok(current) if current == target => Ok(false),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(true),
        _ => Err(format!("Will not replace {}", path.display())),
    }
}

fn active(dir: &Path) -> Res<Option<PathBuf>> {
    let path = dir.join("current");
    let link = match fs::read_link(&path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Ok(link) => link,
        _ => return Err(format!("Will not replace {}", path.display())),
    };
    let id = link.to_str().and_then(|s| s.strip_prefix("release-"));
    if !id.is_some_and(|s| s.len() == 20 && s.bytes().all(|b| b.is_ascii_hexdigit())) {
        return Err("Unrecognized Grapho installation. Existing files left intact.".into());
    }
    let release = dir.join(link);
    if !release.symlink_metadata().is_ok_and(|m| m.is_dir())
        || paths::string(&release.join(".grapho")).as_deref() != Some("grapho-linux/1\n")
    {
        return Err("Cannot verify the current Grapho installation.".into());
    }
    Ok(Some(release))
}

fn unchanged(source: &Path, dest: &Path) -> bool {
    let compare = || -> io::Result<bool> {
        let mut a = File::open(source)?;
        let mut b = paths::owned(dest)?;
        let mut x = [0; 16384];
        let mut y = [0; 16384];
        if a.metadata()?.len() != b.metadata()?.len() {
            return Ok(false);
        }
        loop {
            let n = a.read(&mut x)?;
            if n == 0 {
                return Ok(true);
            }
            b.read_exact(&mut y[..n])?;
            if x[..n] != y[..n] {
                return Ok(false);
            }
        }
    };
    compare().unwrap_or(false)
}

fn check_panel(path: &Path) -> Res<()> {
    let probe = Command::new(path).arg("--version").output().map_err(|e| {
        format!(
            "Cannot start the Grapho panel at {} ({e}). Keep both executables together.",
            path.display()
        )
    })?;
    if !probe.status.success() {
        return Err(format!(
            "Grapho needs GTK 3 and Cairo. {}",
            String::from_utf8_lossy(&probe.stderr).trim()
        ));
    }
    if String::from_utf8_lossy(&probe.stdout).trim() != VERSION {
        return Err("The Grapho command and panel versions differ.".into());
    }
    Ok(())
}

pub fn install(exe: &Path) -> Res<()> {
    let bin = absolute("XDG_BIN_HOME", ".local/bin")?;
    let data = absolute("XDG_DATA_HOME", ".local/share")?;
    let base = data.join("grapho");
    let apps = data.join("applications");
    let command = bin.join("grapho");
    let entry = apps.join("grapho.desktop");
    let shortcut = desktop(&command)?;
    let dir = exe.parent().ok_or("Cannot locate package")?;
    let panel = super::panel_path(exe);
    check_panel(&panel)?;
    for folder in [&base, &bin, &apps] {
        paths::mkdir(folder)?;
    }
    let current = base.join("current");
    let cli = current.join("grapho");
    let menu = current.join("grapho.desktop");
    let add_cmd = needs_link(&command, &cli)?;
    let add_menu = needs_link(&entry, &menu)?;
    let mut files = vec![
        (exe.to_owned(), "grapho", 0o700),
        (panel, "grapho-panel", 0o700),
    ];
    {
        for name in ["LICENSE", "THIRD-PARTY.txt"] {
            let path = dir.join(name);
            if !path.symlink_metadata().is_ok_and(|m| m.is_file()) {
                return Err(format!(
                    "Missing {name}. Extract the complete Grapho package."
                ));
            }
            files.push((path, name, 0o600));
        }
    }
    let previous = active(&base)?;
    let same = previous.as_ref().is_some_and(|prev| {
        paths::string(&prev.join("grapho.desktop")).as_ref() == Some(&shortcut)
            && files
                .iter()
                .all(|(src, name, _)| unchanged(src, &prev.join(name)))
    });
    if !same {
        let id = paths::nonce()?;
        let generation = format!("release-{id}");
        let dest = base.join(&generation);
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&dest)
            .map_err(err)?;
        for (source, name, mode) in files {
            let copy = dest.join(name);
            fs::copy(&source, &copy).map_err(err)?;
            fs::set_permissions(&copy, fs::Permissions::from_mode(mode)).map_err(err)?;
        }
        check_panel(&dest.join("grapho-panel"))?;
        paths::atomic(&dest.join("grapho.desktop"), shortcut.as_bytes())?;
        paths::atomic(&dest.join(".grapho"), b"grapho-linux/1\n")?;
        let next = base.join(format!(".next-{id}"));
        symlink(&generation, &next).map_err(err)?;
        if active(&base)? != previous {
            return Err("A concurrent installation changed Grapho.".into());
        }
        fs::rename(&next, &current).map_err(err)?;
    }
    if add_cmd {
        symlink(&cli, &command).map_err(err)?;
    }
    if add_menu {
        symlink(&menu, &entry).map_err(err)?;
    }
    let alias = bin.join("voice-sketch");
    match needs_link(&alias, &cli) {
        Ok(true) => symlink(&cli, &alias).map_err(err)?,
        Ok(false) => (),
        Err(_) => eprintln!(
            "Kept the existing {}. Use grapho for this installation.",
            alias.display()
        ),
    }
    println!(
        "{VERSION}\nOpen Grapho from Applications or run {}",
        command.display()
    );
    Ok(())
}
