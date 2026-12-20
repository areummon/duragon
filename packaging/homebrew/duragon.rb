cask "duragon" do
  arch arm: "aarch64", intel: "x86_64"

  version "0.5.0"
  sha256 arm:   "709f38d5b8485793b828023f3908ce32b434a003c658955817c0ca0f320d1e37",
         intel: "d1cda9c8bf084e25b0e0c602e1be2489452a2dda1232d4d168f227fd5163a569"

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
