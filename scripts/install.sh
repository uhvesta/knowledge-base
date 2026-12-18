#!/bin/sh
# Installs Knowledge Base's `kb` and review-base's `rb` from the latest
# release, each checked against the release's SHA256SUMS, into
# ~/.local/bin. Then it sets them up for the agents it finds there:
# `rb install` and `kb install-skills`. Linux and Mac, x86_64 and arm64.
#
#   curl -fsSL https://raw.githubusercontent.com/uhvesta/knowledge-base/main/scripts/install.sh | sh
#   curl -fsSL .../install.sh | sh -s -- rb        only rb
#   curl -fsSL .../install.sh | SETUP=0 sh         only the commands
#
# INSTALL_DIR picks where they go, VERSION a release other than the latest.
# On a remote computer, `rb remote set` and `kb vaults add` then point them
# at your main one; the remote-setup skill walks through it.
set -eu

repo=https://github.com/uhvesta/knowledge-base
dir=${INSTALL_DIR:-$HOME/.local/bin}
tools=${*:-rb kb}

say() { echo "install: $*" >&2; }

for tool in $tools; do
  case "$tool" in
    rb | kb) ;;
    *) say "there's no $tool here: say rb, kb or both"; exit 1 ;;
  esac
done

case "$(uname -s)" in
  Linux) os=unknown-linux-gnu ;;
  Darwin) os=apple-darwin ;;
  *) say "on $(uname -s), download them from $repo/releases"; exit 1 ;;
esac
case "$(uname -m)" in
  x86_64 | amd64) arch=x86_64 ;;
  arm64 | aarch64) arch=aarch64 ;;
  *) say "there's no release for $(uname -m) yet"; exit 1 ;;
esac
for need in curl tar; do
  command -v "$need" > /dev/null || { say "this needs $need; install it, then run this again"; exit 1; }
done

version=${VERSION:-}
if [ -z "$version" ]; then
  # /releases/latest redirects to the latest tag.
  url=$(curl -fsSLI -o /dev/null -w '%{url_effective}' "$repo/releases/latest")
  version=${url##*/v}
fi
version=${version#v}

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
curl -fsSL -o "$tmp/SHA256SUMS" "$repo/releases/download/v$version/SHA256SUMS"
mkdir -p "$dir"
for tool in $tools; do
  name=$tool-$version-$arch-$os.tar.gz
  say "downloading $tool $version for $arch-$os"
  curl -fsSL -o "$tmp/$name" "$repo/releases/download/v$version/$name"
  (
    cd "$tmp"
    grep " $name\$" SHA256SUMS > "$name.sum" || { say "$name isn't in SHA256SUMS"; exit 1; }
    if command -v sha256sum > /dev/null; then
      sha256sum -c "$name.sum" > /dev/null
    else
      shasum -a 256 -c "$name.sum" > /dev/null
    fi
  ) || { say "$name doesn't match its checksum, so it isn't installed"; exit 1; }
  mkdir -p "$tmp/$tool"
  tar -xzf "$tmp/$name" -C "$tmp/$tool"
  cp "$tmp/$tool/$tool" "$dir/$tool.new"
  chmod 755 "$dir/$tool.new"
  mv "$dir/$tool.new" "$dir/$tool"
  say "installed $("$dir/$tool" --version) in $dir"
done

case ":$PATH:" in
  *":$dir:"*) ;;
  *) say "add $dir to your PATH, as in: export PATH=\"$dir:\$PATH\"" ;;
esac

if [ "${SETUP:-1}" != 0 ]; then
  for tool in $tools; do
    case "$tool" in
      rb) "$dir/rb" install || say "rb install didn't finish; run it again later" ;;
      kb) "$dir/kb" install-skills || say "kb install-skills didn't finish; run it again later" ;;
    esac
  done
fi
