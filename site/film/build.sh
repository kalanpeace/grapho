#!/bin/sh
# Make the filming copy of an already built Grapho in the folder given.
set -eu
out=$1
cd "$(dirname "$0")/../../macos/VoiceSketch"
rm -rf "$out/Film.app"
cp -Rc build/Grapho.app "$out/Film.app"
plutil -replace CFBundleIdentifier -string com.kalanpeace.VoiceSketch.film "$out/Film.app/Contents/Info.plist"
swiftc -O -swift-version 5 -D FILM -module-name VoiceSketch -target "$(uname -m)-apple-macosx26.0" \
    ./*.swift ../../site/film/Film.swift -o "$out/Film.app/Contents/MacOS/VoiceSketch"
codesign --force --sign - --timestamp=none "$out/Film.app"
