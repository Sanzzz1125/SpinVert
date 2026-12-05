# Homebrew cask template. After a release, fill in the version and the
# SHA-256 of each .dmg (shasum -a 256 Spinvert_*.dmg), then publish it in a
# tap repo named homebrew-tap: brew install Sanzzz1125/tap/spinvert
cask "spinvert" do
  arch arm: "aarch64", intel: "x64"
  version "0.1.0"
  sha256 arm:   "REPLACE_WITH_ARM64_DMG_SHA256",
         intel: "REPLACE_WITH_X64_DMG_SHA256"

  url "https://github.com/Sanzzz1125/spinvert/releases/download/v#{version}/Spinvert_#{version}_#{arch}.dmg"
  name "Spinvert"
  desc "Offline file converter that lives on your desktop as a glass circle"
  homepage "https://github.com/Sanzzz1125/spinvert"

  depends_on macos: ">= :big_sur"
  app "Spinvert.app"

  # Unsigned build: clear the quarantine flag so it opens normally.
  postflight do
    system_command "/usr/bin/xattr", args: ["-cr", "#{appdir}/Spinvert.app"]
  end

  zap trash: "~/Library/Application Support/app.spinvert.desktop"
end
