#!/usr/bin/env bash
# Writes the Homebrew formulas for kb and rb, and the casks for the desktop app and
# Workbase, for
# one release, into a checkout of uhvesta/homebrew-tap.
#
#   scripts/homebrew.sh VERSION SHA256SUMS TAP_DIR
#
# SHA256SUMS is the release's own checksum file. The release job runs this
# after each release, so `brew install uhvesta/tap/kb` keeps up with CI.
set -euo pipefail

if [ $# -ne 3 ]; then
  sed -n '2,9p' "$0" >&2
  exit 1
fi
version=$1 sums=$2 tap=$3
base="https://github.com/uhvesta/knowledge-base/releases/download/v$version"

sum() {
  local found
  found=$(awk -v f="$1" '$2 == f || $2 == "*" f { print $1 }' "$sums")
  if [ -z "$found" ]; then
    echo "homebrew: $1 isn't in $sums" >&2
    exit 1
  fi
  echo "$found"
}

mkdir -p "$tap/Formula" "$tap/Casks"

cat > "$tap/Formula/kb.rb" <<RUBY
class Kb < Formula
  desc "Structured markdown knowledge base with statuses, links, history and a web UI"
  homepage "https://github.com/uhvesta/knowledge-base"
  version "$version"
  license "Apache-2.0"

  on_macos do
    on_arm do
      url "$base/kb-$version-aarch64-apple-darwin.tar.gz"
      sha256 "$(sum "kb-$version-aarch64-apple-darwin.tar.gz")"
    end

    on_intel do
      url "$base/kb-$version-x86_64-apple-darwin.tar.gz"
      sha256 "$(sum "kb-$version-x86_64-apple-darwin.tar.gz")"
    end
  end

  on_linux do
    on_arm do
      url "$base/kb-$version-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "$(sum "kb-$version-aarch64-unknown-linux-gnu.tar.gz")"
    end

    on_intel do
      url "$base/kb-$version-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "$(sum "kb-$version-x86_64-unknown-linux-gnu.tar.gz")"
    end
  end

  def install
    bin.install "kb"
  end

  test do
    assert_match "kb #{version}", shell_output("#{bin}/kb --version")
  end
end
RUBY

cat > "$tap/Formula/rb.rb" <<RUBY
class Rb < Formula
  desc "Review pull requests in the editor you already use, many checkouts at once"
  homepage "https://github.com/uhvesta/knowledge-base/tree/main/crates/rb"
  version "$version"
  license "Apache-2.0"

  depends_on "git"

  on_macos do
    on_arm do
      url "$base/rb-$version-aarch64-apple-darwin.tar.gz"
      sha256 "$(sum "rb-$version-aarch64-apple-darwin.tar.gz")"
    end

    on_intel do
      url "$base/rb-$version-x86_64-apple-darwin.tar.gz"
      sha256 "$(sum "rb-$version-x86_64-apple-darwin.tar.gz")"
    end
  end

  on_linux do
    on_arm do
      url "$base/rb-$version-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "$(sum "rb-$version-aarch64-unknown-linux-gnu.tar.gz")"
    end

    on_intel do
      url "$base/rb-$version-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "$(sum "rb-$version-x86_64-unknown-linux-gnu.tar.gz")"
    end
  end

  def install
    bin.install "rb"
  end

  def caveats
    <<~EOS
      To set rb up in VS Code, Neovim and your coding agents, run:
        rb install
      Run it again after an upgrade, so the editors match rb.
    EOS
  end

  test do
    assert_match "rb #{version}", shell_output("#{bin}/rb --version")
  end
end
RUBY

cat > "$tap/Casks/knowledge-base.rb" <<RUBY
cask "knowledge-base" do
  version "$version"
  sha256 "$(sum "Knowledge-Base-$version-macos.zip")"

  url "https://github.com/uhvesta/knowledge-base/releases/download/v#{version}/Knowledge-Base-#{version}-macos.zip"
  name "Knowledge Base"
  desc "Desktop app for a structured markdown knowledge base"
  homepage "https://github.com/uhvesta/knowledge-base"

  app "Knowledge Base.app"

  # The app is signed ad hoc, not with a developer ID, so macOS would refuse
  # to open it from a download until the quarantine mark comes off.
  postflight do
    system_command "/usr/bin/xattr",
                   args: ["-dr", "com.apple.quarantine", "#{appdir}/Knowledge Base.app"]
  end
end
RUBY

cat > "$tap/Casks/workbase.rb" <<RUBY
cask "workbase" do
  version "$version"
  sha256 "$(sum "Workbase-$version-macos.zip")"

  url "https://github.com/uhvesta/knowledge-base/releases/download/v#{version}/Workbase-#{version}-macos.zip"
  name "Workbase"
  desc "Notes and code reviews in one window, with GitHub Copilot beside them"
  homepage "https://github.com/uhvesta/knowledge-base/blob/main/docs/workbase.md"

  app "Workbase.app"

  # Signed ad hoc, like Knowledge Base.app: the quarantine mark comes off.
  postflight do
    system_command "/usr/bin/xattr",
                   args: ["-dr", "com.apple.quarantine", "#{appdir}/Workbase.app"]
  end

  caveats <<~EOS
    Workbase's agent is the Copilot CLI you have signed in to:
      npm install -g @github/copilot && copilot login
    Its reviews come from rb: brew install uhvesta/tap/rb
    Check both with: /Applications/Workbase.app/Contents/MacOS/workbase --check
  EOS
end
RUBY

echo "homebrew: kb, rb, knowledge-base and workbase $version written to $tap"
