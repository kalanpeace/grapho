# Release Grapho

Kalan has to say yes to each step marked **Kalan**. Everything is in this one repository: the code, the download and the Homebrew cask.

## Make the release

1. On the Mac, check out the final commit of `main`, with no other changes. Put it through [the five checks](../.claude/skills/grapho-build/SKILL.md), so `tools/check.sh status` says `PASS` on every line.
2. Repeat the source, license and network checks in [the page notes](../site/README.md#what-fully-local-fully-open-source-rests-on).
3. Build, test and pack the app. This leaves the ZIP at `macos/VoiceSketch/build/Grapho-macOS-arm64.zip`.

   ```sh
   ./macos/VoiceSketch/build-app.sh &&
   ./macos/VoiceSketch/test.sh &&
   ./macos/VoiceSketch/package.sh
   ```

4. Run `python3 tools/release.py macos/VoiceSketch/build/Grapho-macOS-arm64.zip`. It refuses a damaged ZIP, another version, or an app built from another commit. Otherwise it puts the checksum in the cask, and switches the README, the guide and the Mac guide from building to installing. After the first release only the checksum changes.
5. Open a pull request with those changes. Keep the ZIP. Building again gives a different checksum.
6. **Kalan:** merge it, then publish the release. For the first one, do that while the repository is still private. Use the version from `Info.plist`.

   ```sh
   gh release create v1.0.0 macos/VoiceSketch/build/Grapho-macOS-arm64.zip --repo kalanpeace/grapho \
     --target main --title 'Grapho 1.0.0' --notes 'Draw on your Mac, and your AI agent can read it and draw back.'
   ```

7. **Kalan:** for the first release, make the repository public. The download works from that moment.
8. Install it with the README’s commands, on a Mac or user account that never had Grapho. Open it, draw, and connect an agent. This is the first real test of the Homebrew commands.
9. Measure [the numbers on the page](../site/README.md#where-the-numbers-come-from) again on the release build. Correct the page and merge that before the next step.
10. **Kalan:** run `site/publish.sh`. It refuses until the source and the download are public and the page has no private path or key. `--before-release` skips only the check that both are public.

## Notarization

Without notarization, macOS blocks the first launch and people have to choose **Open Anyway**. Notarization needs a paid [Apple Developer Program](https://developer.apple.com/programs/) membership and a Developer ID certificate, which only Kalan can get. The build also needs a change: `build-app.sh` signs without an identity today. It would need Developer ID signing with the hardened runtime, a microphone entitlement, and a step that sends the app to Apple and staples the result before the ZIP is made.

If the app gets notarized, take the **Open Anyway** wording out of `README.md`, `Casks/grapho.rb` and `site/index.html`.

`cmd/brew-grapho-install` can install a release while the repository is still private, through a GitHub sign-in. Nobody needs it once the repository is public.
