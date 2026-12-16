#!/bin/sh
# Installs review-base's `rb` command from the latest release, checks it
# against the release's SHA256SUMS, then runs `rb install` to set up the
# VS Code extension, the Neovim plugin and the MCP server it finds a home
# for. Over SSH, run it on the remote computer.
#
#   curl -fsSL https://raw.githubusercontent.com/uhvesta/knowledge-base/main/scripts/install-rb.sh | sh
#   curl -fsSL .../install-rb.sh | sh -s -- vscode     only the VS Code extension
#   curl -fsSL .../install-rb.sh | RB_SETUP=0 sh       only the rb command
#
# RB_INSTALL_DIR picks where rb goes (~/.local/bin by default) and
# RB_VERSION a release other than the latest.
set -eu

repo=https://github.com/uhvesta/knowledge-base
dir=${RB_INSTALL_DIR:-$HOME/.local/bin}

case "$(uname -s)" in
  Linux) os=unknown-linux-gnu ;;
  Darwin) os=apple-darwin ;;
  *) echo "install-rb: on $(uname -s), download rb from $repo/releases" >&2; exit 1 ;;
esac
case "$(uname -m)" in
  x86_64 | amd64) arch=x86_64 ;;
  arm64 | aarch64) arch=aarch64 ;;
  *) echo "install-rb: there's no rb for $(uname -m) yet" >&2; exit 1 ;;
esac

version=${RB_VERSION:-}
if [ -z "$version" ]; then
  # /releases/latest redirects to the latest tag.
  url=$(curl -fsSLI -o /dev/null -w '%{url_effective}' "$repo/releases/latest")
  version=${url##*/v}
fi
name=rb-$version-$arch-$os.tar.gz

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
echo "install-rb: downloading rb $version for $arch-$os"
curl -fsSL -o "$tmp/$name" "$repo/releases/download/v$version/$name"
curl -fsSL -o "$tmp/SHA256SUMS" "$repo/releases/download/v$version/SHA256SUMS"
(
  cd "$tmp"
  grep " $name\$" SHA256SUMS > sum || { echo "install-rb: $name isn't in SHA256SUMS" >&2; exit 1; }
  if command -v sha256sum > /dev/null; then sha256sum -c sum > /dev/null; else shasum -a 256 -c sum > /dev/null; fi
) || { echo "install-rb: the download doesn't match its checksum" >&2; exit 1; }

mkdir -p "$tmp/rb" "$dir"
tar -xzf "$tmp/$name" -C "$tmp/rb"
cp "$tmp/rb/rb" "$dir/rb"
chmod 755 "$dir/rb"
echo "install-rb: installed $("$dir/rb" --version) in $dir"
case ":$PATH:" in
  *":$dir:"*) ;;
  *) echo "install-rb: add $dir to your PATH, as in: export PATH=\"$dir:\$PATH\"" ;;
esac

if [ "${RB_SETUP:-1}" != 0 ]; then
  "$dir/rb" install "$@"
fi
