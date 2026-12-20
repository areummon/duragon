cask "duragon" do
  arch arm: "aarch64", intel: "x86_64"

  version "0.4.1"
  sha256 arm:   "94e806ca02014f1f868efd979cff8dcbdae44e4ed3ed0ee69183ea21794f138c",
         intel: "PLACEHOLDER_SHA256"

  url "https://github.com/areummon/duragon/releases/download/v#{version}/duragon-v#{version}-#{arch}-apple-darwin.tar.gz"
  name "Duragon"
  desc "Distraction-free local-first notes app with an AI companion"
  homepage "https://github.com/areummon/duragon"

  livecheck do
    url :url
    strategy :github_latest
  end

  binary "duragon"
  binary "duragon-voice"

  # The release builds are unsigned, so clear the quarantine flag that would make Gatekeeper block them.
  postflight do
    system_command "/usr/bin/xattr",
                   args: ["-dr", "com.apple.quarantine", "#{staged_path}"]
  end

  zap trash: "~/Library/Application Support/dev.duragon.app"
end
