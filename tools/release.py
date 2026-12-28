"""Put the final ZIP's checksum in the cask, and switch the docs to the release wording.

Usage: python3 tools/release.py Grapho-macOS-arm64.zip
Changes local files only. It uploads and publishes nothing. See docs/release.md.
"""
import hashlib
import plistlib
import re
import subprocess
import sys
import zipfile
import zlib
from pathlib import Path
from xml.parsers.expat import ExpatError

ROOT = Path(__file__).resolve().parents[1]
NAME = "Grapho-macOS-arm64"
DOCS = ("README.md", "docs/guide.md", "docs/voice-sketch-mac.md")
# <!--now-->What is true before the release<!--release What replaces it-->
WORDING = re.compile(r"<!--now-->\n(.*?)<!--release\n(.*?)-->\n", re.S)


APP = f"{NAME}/Grapho.app/Contents"
PARTS = ("MacOS/VoiceSketch", "Resources/voice-sketch-mac", "Resources/voice-sketch-worker")


def problem(archive, ours):
    """Why this ZIP isn't the release, or None."""
    names = set(archive.namelist())
    missing = [part for part in ("Info.plist", *PARTS) if f"{APP}/{part}" not in names]
    if missing:
        return f"The ZIP has no {', '.join(missing)}."
    damaged = archive.testzip()
    if damaged:
        return f"The ZIP is damaged at {damaged}."
    app = plistlib.loads(archive.read(f"{APP}/Info.plist"))
    for key in ("CFBundleIdentifier", "CFBundleShortVersionString", "CFBundleVersion"):
        if app.get(key) != ours[key]:
            return f"The ZIP has {key} {app.get(key)}, but this repository has {ours[key]}."
    head = subprocess.run(["git", "rev-parse", "HEAD"], cwd=ROOT, capture_output=True, text=True).stdout.strip()
    if app.get("GraphoCommit") != head:
        return f"The ZIP was built from {app.get('GraphoCommit', 'an unnamed commit')}, but this checkout is at {head}."
    return None


def main(path):
    ours = plistlib.loads((ROOT/"macos/VoiceSketch/Info.plist").read_bytes())
    try:
        with zipfile.ZipFile(path) as archive:
            wrong = problem(archive, ours)
    except (OSError, zipfile.BadZipFile, zlib.error, ValueError, ExpatError) as error:
        wrong = f"Cannot read the ZIP. {error}"
    if wrong:
        sys.exit(f"{wrong} Nothing was changed.")

    # Work everything out first, so that a problem leaves every file alone.
    digest = hashlib.sha256(path.read_bytes()).hexdigest()
    cask = ROOT/"Casks/grapho.rb"
    text, count = re.subn(r'^  sha256 "[0-9a-f]{64}"$', f'  sha256 "{digest}"', cask.read_text(), flags=re.M)
    if count != 1:
        sys.exit("Casks/grapho.rb has no single checksum line. Nothing was changed.")
    changes = {cask: text}
    for name in DOCS:
        # After the first release a page has no markers left, and stays as it is.
        page = WORDING.sub(lambda match: match[2], (ROOT/name).read_text())
        if re.search(r"<!--\s*(now|release)", page):
            sys.exit(f"{name} has a broken release marker. Nothing was changed.")
        changes[ROOT/name] = page
    for file, text in changes.items():
        file.write_text(text)

    version = ours["CFBundleShortVersionString"]
    print(f"Grapho {version}, SHA-256 {digest}\nThe cask and the docs are ready. Review them with git diff.")
    return subprocess.run([sys.executable, str(ROOT/"tools/check_repo.py"), "docs", "HEAD"]).returncode


if __name__ == "__main__":
    if len(sys.argv) != 2 or Path(sys.argv[1]).name != f"{NAME}.zip":
        sys.exit(__doc__)
    sys.exit(main(Path(sys.argv[1])))
