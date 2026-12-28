"""tools/release.py takes the right ZIP, and leaves every file alone for a wrong one.

Uses made-up ZIPs in a throwaway clone of HEAD. Standard library and Git only.
"""
import hashlib
import plistlib
import subprocess
import sys
import tempfile
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
FOLDER = "Grapho-macOS-arm64"


def git(repo, *args):
    return subprocess.run(["git", "-C", repo, *args], check=True, capture_output=True, text=True).stdout.strip()


def make(file, info, leave_out=()):
    with zipfile.ZipFile(file, "w", zipfile.ZIP_DEFLATED) as archive:
        for part in ("Info.plist", "MacOS/VoiceSketch", "Resources/voice-sketch-mac", "Resources/voice-sketch-worker"):
            if part not in leave_out:
                body = plistlib.dumps(info) if part == "Info.plist" else b"synthetic program"
                archive.writestr(f"{FOLDER}/Grapho.app/Contents/{part}", body)


with tempfile.TemporaryDirectory() as folder:
    repo, file = Path(folder)/"repo", Path(folder)/f"{FOLDER}.zip"
    git(ROOT, "clone", "-q", str(ROOT), str(repo))
    info = plistlib.loads((repo/"macos/VoiceSketch/Info.plist").read_bytes()) | {"GraphoCommit": git(repo, "rev-parse", "HEAD")}

    def release():
        return subprocess.run([sys.executable, str(repo/"tools/release.py"), str(file)], capture_output=True, text=True)

    def refused(why):
        result = release()
        assert result.returncode and why in result.stderr, (why, result)
        assert not git(repo, "status", "--porcelain"), why

    file.write_bytes(b"not a ZIP")
    refused("Cannot read")
    make(file, info, ["Resources/voice-sketch-worker"])
    refused("has no Resources/voice-sketch-worker")
    make(file, info)
    with zipfile.ZipFile(file) as archive:
        entry = archive.getinfo(f"{FOLDER}/Grapho.app/Contents/Resources/voice-sketch-worker")
    data = bytearray(file.read_bytes())
    start = entry.header_offset + 30 + len(entry.filename)
    data[start:start + 8] = b"\xff"*8
    file.write_bytes(data)
    refused("Cannot read")
    make(file, info | {"CFBundleShortVersionString": "0.0.1"})
    refused("CFBundleShortVersionString 0.0.1")
    for commit in ("0"*40, info["GraphoCommit"] + "-changed"):
        make(file, info | {"GraphoCommit": commit})
        refused("built from")

    make(file, info)
    readme = repo/"README.md"
    good = readme.read_text()
    readme.write_text(good + "<!-- now -->\n")
    result = release()
    assert result.returncode and "README.md has a broken release marker" in result.stderr, result
    assert git(repo, "status", "--porcelain") == "M README.md"
    readme.write_text(good)
    # Twice, because a rebuild or the next version starts from the switched pages.
    for build in (b"first", b"second"):
        with zipfile.ZipFile(file, "a") as archive:
            archive.writestr(f"{FOLDER}/{build.decode()}", build)
        result = release()
        assert not result.returncode, result
        assert hashlib.sha256(file.read_bytes()).hexdigest() in (repo/"Casks/grapho.rb").read_text()
        for page in ("README.md", "docs/guide.md", "docs/voice-sketch-mac.md"):
            assert "<!--" not in (repo/page).read_text(), page
        assert "brew install --cask" in readme.read_text()
        assert "/opt/homebrew/bin/grapho mcp" in (repo/"docs/guide.md").read_text()
print("Verified the release step with six wrong ZIPs and two right ones.")
