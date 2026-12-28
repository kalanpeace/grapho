"""The fast checks: features kept, docs true, app private. Standard library only."""
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
LIST = "tools/features.tsv"


def git(*args):
    return subprocess.run(["git", *args], cwd=ROOT, capture_output=True, text=True)


def tracked(*globs):
    return git("ls-files", "--", *globs).stdout.splitlines()


def features(text):
    rows = [line.split("\t") for line in text.splitlines() if line and not line.startswith("#")]
    return {row[0]: tuple(row[1:]) for row in rows}


def kept(base):
    """Every feature listed here or in the base commit is still in the code."""
    now = features((ROOT/LIST).read_text())
    old = git("show", f"{base}:{LIST}")
    problems = []
    if git("rev-parse", "--verify", f"{base}^{{commit}}").returncode:
        return [f"No commit named {base} to compare with."]
    before = features(old.stdout) if old.returncode == 0 else {}
    for name, where in before.items():
        if now.get(name) != where:
            problems.append(f"'{name}' was removed or changed in {LIST}. Kalan has to agree.")
    for name, (file, text) in {**before, **now}.items():
        path = ROOT/file
        if not path.is_file() or text not in path.read_text():
            problems.append(f"'{name}' is gone: {file} no longer has {text!r}.")
    return problems


def slug(heading):
    return re.sub(r"[^\w\- ]", "", heading.lower()).strip().replace(" ", "-")


def versions():
    """The app, both Rust packages, their lock files and the cask share one version."""
    plist = (ROOT/"macos/VoiceSketch/Info.plist").read_text()
    app = re.search(r"CFBundleShortVersionString</key><string>([^<]+)<", plist)[1]
    package = r'^name = "voice-sketch-(?:mac|linux)"\nversion = "([^"]+)"'
    places = {name: package for name in tracked("*Cargo.toml", "*Cargo.lock")}
    places |= {name: r'^  version "([^"]+)"' for name in tracked("*Casks/grapho.rb")}
    problems = []
    for name, pattern in places.items():
        found = re.findall(pattern, (ROOT/name).read_text(), re.M)
        if not found or set(found) != {app}:
            problems.append(f"{name}: version {', '.join(found) or 'missing'}, but the app is {app}.")
    return problems


def docs(_):
    """One version everywhere. Links, anchors and files named in the docs exist."""
    problems = versions()
    for name in tracked("*.md"):
        page = ROOT/name
        text = page.read_text()
        for match in re.finditer(r'\]\(([^)\s]+)\)|(?:src|srcset|href)="([^"]+)"', text):
            link = match[1] or match[2]
            if re.match(r"[a-z]+:", link):
                continue
            file, _, anchor = link.partition("#")
            target = (page.parent/file).resolve() if file else page
            if not target.exists():
                problems.append(f"{name}: {link} does not exist.")
            elif anchor and target.suffix == ".md":
                heads = re.findall(r"^#+ (.+)$", target.read_text(), re.M)
                if anchor not in map(slug, heads):
                    problems.append(f"{name}: {link} has no such heading.")
        # Commands and paths that start at the top of this repository.
        for path in re.findall(r"(?<![\w/.~-])(?:\./)?((?:benchmarks|macos|linux|tests|tools|site|docs|skills)/[\w./-]*\w)", text):
            if "/build/" not in path and not (ROOT/path).exists() and not (page.parent/path).exists():
                problems.append(f"{name}: {path} does not exist.")
    return sorted(set(problems))


NETWORK = re.compile(
    r"URLSession|NWConnection|NWListener|import Network\b|import WebKit|CFSocket|CFStream|"
    r"\bAF_INET6?\b|TcpStream|TcpListener|UdpSocket|https?://")
CRATES = {"reqwest", "hyper", "ureq", "curl", "isahc", "tokio", "mio", "socket2", "rustls",
          "native-tls", "openssl", "tungstenite", "quinn", "sentry"}
# The dead placeholder that switches off a drawing agent's other tools.
# Then an XML namespace, which is a name and never opened, and a label that a
# test expects Grapho to refuse. Add only exact text that is never contacted.
ALLOWED = ('url="http://127.0.0.1:1"', 'xmlns="http://www.w3.org/2003/InkML"', '"https://foo"')


def private(_):
    """No known network code, and nobody's home folder is in the repo.

    This can't see data shared through the agent tools, a new permission or a
    program the app starts. The privacy reviewer covers those.
    """
    problems = []
    for name in tracked("macos/*.swift", "macos/*.rs", "linux/*.rs"):
        for number, line in enumerate((ROOT/name).read_text().splitlines(), 1):
            for known in ALLOWED:
                line = line.replace(known, "")
            if NETWORK.search(line):
                problems.append(f"{name}:{number}: network code or address: {line.strip()[:90]}")
    lock = (ROOT/"macos/VoiceSketch/native/Cargo.lock").read_text()
    for crate in sorted(CRATES & set(re.findall(r'^name = "(.+)"$', lock, re.M))):
        problems.append(f"Cargo.lock: network crate {crate}.")
    found = git("grep", "-nIE", r"/Users/[a-z][a-z0-9_-]+/", "--", ".", ":!tools/check_repo.py")
    problems += [f"Home folder path: {line[:120]}" for line in found.stdout.splitlines()]
    return problems


if __name__ == "__main__":
    checks = {"kept": kept, "docs": docs, "private": private}
    if len(sys.argv) != 3 or sys.argv[1] not in checks:
        sys.exit("Usage: check_repo.py kept|docs|private BASE")
    failures = checks[sys.argv[1]](sys.argv[2])
    print("\n".join(failures) or "PASS")
    sys.exit(bool(failures))
