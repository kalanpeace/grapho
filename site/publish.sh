#!/bin/sh
# Put the page online at grapho.pages.dev. Run it after editing the page.
# Only the files a visitor needs are uploaded, never film/ or this repository.
set -eu
cd "$(dirname "$0")"
for file in demos.js page.js; do node --check "$file"; done
# The page says anyone can read the source and install Grapho. Publish it only once both work.
# --before-release skips only this check, for a page Kalan wants online ahead of the repository.
case "${1:-}" in
    '') early= ;;
    --before-release) early=1; echo 'Publishing early. The GitHub links and install commands on the page may not work yet.' >&2 ;;
    *) echo 'Usage: site/publish.sh [--before-release]' >&2; exit 1 ;;
esac
[ -n "$early" ] || for url in https://github.com/kalanpeace/grapho \
    https://github.com/kalanpeace/grapho/releases/latest/download/Grapho-macOS-arm64.zip; do
    curl -fsIL -o /dev/null "$url" 2>/dev/null || { echo "Visitors can't open $url yet. Nothing was published." >&2; exit 1; }
done
out=$(mktemp -d "${TMPDIR:-/tmp}/grapho-site.XXXXXXXX")
trap 'rm -rf "$out"' EXIT
trap 'exit 1' HUP INT TERM
mkdir "$out/site"
cp -R index.html style.css page.js demos.js logo.svg media "$out/site/"
if grep -q 'before the last changes' "$out/site/index.html"; then
    echo 'Measure the numbers on the release build first. See README.md. Nothing was published.' >&2; exit 1
fi
if grep -rIhoE '~/[A-Za-z0-9._/-]+' "$out/site" | grep -qvE '^~/[.]local/share/local-voice(/|$)'; then
    echo 'A private folder path is on the page. Nothing was published.' >&2; exit 1
fi
if grep -rlE '/Users/|/home/|/root/|/private/|/Volumes/|BEGIN [A-Z ]*PRIVATE KEY|gh[pous]_[A-Za-z0-9]{20}|sk-[A-Za-z0-9_-]{20}' "$out/site"; then
    echo 'These files hold a local path or a key. Nothing was published.' >&2; exit 1
fi
cd "$out"
export WRANGLER_SEND_METRICS=false
if [ -n "${WRANGLER:-}" ]; then set -- node "$WRANGLER"; else set -- npx --yes wrangler@4; fi
"$@" pages deploy site --project-name grapho --branch main --commit-message 'Update the page' --commit-dirty=true
# Cloudflare needs a moment to switch over. Wait until visitors get these files.
tries=0
until (cd site && find . -type f ! -name index.html | while read -r f; do curl -fsS "https://grapho.pages.dev/${f#./}" | cmp -s - "$f" || exit 1; done) &&
    curl -fsS https://grapho.pages.dev/ | cmp -s - site/index.html; do
    tries=$((tries + 1))
    [ "$tries" -lt 20 ] || { echo 'Uploaded, but visitors may still see the old page. Check it in a minute.' >&2; exit 1; }
    sleep 3
done
echo "Live at https://grapho.pages.dev"
