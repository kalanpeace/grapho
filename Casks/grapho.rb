cask "grapho" do
  version "1.0.0"
  sha256 "9aa66c459df37e6e1cc542b6a123b049af8f52166e70248482707c1ab5a16865"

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
