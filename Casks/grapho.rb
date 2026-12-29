cask "grapho" do
  version "1.0.0"
  sha256 "4b51fa5d42723407de19b02e78d0cbd61f46d4185a5ed86898d040d41f7d1f48"

  url "https://github.com/kalanpeace/grapho/releases/download/v#{version}/Grapho-macOS-arm64.zip",
      verified: "github.com/kalanpeace/grapho/"
  name "Grapho"
  desc "Whiteboard for you and your AI agent"
  homepage "https://grapho.pages.dev/"

  depends_on arch: :arm64
  depends_on macos: :tahoe

  app "Grapho-macOS-arm64/Grapho.app"
  binary "#{appdir}/Grapho.app/Contents/Resources/voice-sketch-mac", target: "grapho"

  caveats <<~EOS
    Grapho is not notarized by Apple yet, so macOS blocks it the first time.
    Open it once, then choose Open Anyway in System Settings > Privacy & Security.
    Finish or close an open board before upgrading.
  EOS
end
