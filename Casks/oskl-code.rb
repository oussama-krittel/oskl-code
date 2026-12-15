# Homebrew cask: this repo doubles as its own tap.
#   brew tap oussama-krittel/oskl-code https://github.com/oussama-krittel/oskl-code
#   brew install --cask oskl-code
# It always installs the latest release, so there's nothing to update here when you ship one.
cask "oskl-code" do
  version :latest
  sha256 :no_check

  url "https://github.com/oussama-krittel/oskl-code/releases/latest/download/OSKL-Code-macOS.dmg"
  name "OSKL Code"
  desc "Lightweight, git-first code editor"
  homepage "https://github.com/oussama-krittel/oskl-code"

  depends_on macos: ">= :ventura"

  app "OSKL Code.app"

  # The app is signed ad hoc, not notarized by Apple, so macOS would block the first launch.
  postflight do
    system_command "/usr/bin/xattr",
                   args: ["-dr", "com.apple.quarantine", "#{appdir}/OSKL Code.app"]
  end

  zap trash: "~/.config/oskl"
end
