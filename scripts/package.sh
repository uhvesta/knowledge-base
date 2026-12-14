#!/usr/bin/env bash
# Builds and packs release downloads into dist/. Needs the web app built in
# target/web first (scripts/build-web.sh), since kb carries it.
#
#   scripts/package.sh cli <target>   kb, as a .tar.gz (a .zip for Windows)
#   scripts/package.sh app <target>   the desktop app for Linux or Windows
#   scripts/package.sh macos-app      Knowledge Base.app for Apple silicon and
#                                     Intel, ad-hoc signed, as a .dmg and .zip
set -euo pipefail

cd "$(dirname "$0")/.."
root=$PWD
version=$(sed -n '/^\[workspace.package\]/,/^\[/ s/^version = "\(.*\)"/\1/p' Cargo.toml)
dist=$root/dist
mkdir -p "$dist"

if [ ! -f target/web/index.html ]; then
  echo "package: build the web app first (scripts/build-web.sh)" >&2
  exit 1
fi
export KB_WEB_DIST=$root/target/web
export MACOSX_DEPLOYMENT_TARGET=11.0

exe() { case "$1" in *windows*) echo "$2.exe" ;; *) echo "$2" ;; esac; }

# Packs a folder's contents as <name>.zip on Windows, <name>.tar.gz elsewhere.
pack() {
  local target=$1 dir=$2 name=$3
  case "$target" in
    *windows*) (cd "$dir" && 7z a -tzip -bso0 "$dist/$name.zip" .) ;;
    *) tar -C "$dir" -czf "$dist/$name.tar.gz" . ;;
  esac
}

build() {
  cargo build --release --locked --target "$1" "${@:2}"
}

case "${1:-}" in
  cli)
    target=${2:?usage: scripts/package.sh cli <target>}
    build "$target" -p knowledge-base
    stage=$(mktemp -d)
    cp "target/$target/release/$(exe "$target" kb)" README.md LICENSE "$stage/"
    pack "$target" "$stage" "kb-$version-$target"
    ;;

  app)
    target=${2:?usage: scripts/package.sh app <target>}
    build "$target" -p knowledge-base-app --bin knowledge-base
    stage=$(mktemp -d)
    cp "target/$target/release/$(exe "$target" knowledge-base)" README.md LICENSE "$stage/"
    case "$target" in
      *linux*)
        cp crates/kb-app/bundle/knowledge-base.desktop "$stage/"
        cp crates/kb-app/bundle/icon.png "$stage/knowledge-base.png"
        ;;
    esac
    pack "$target" "$stage" "Knowledge-Base-$version-$target"
    ;;

  macos-app)
    for target in aarch64-apple-darwin x86_64-apple-darwin; do
      build "$target" -p knowledge-base-app --bin knowledge-base
    done
    stage=$(mktemp -d)
    app="$stage/Knowledge Base.app"
    mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
    lipo -create -output "$app/Contents/MacOS/knowledge-base" \
      target/aarch64-apple-darwin/release/knowledge-base \
      target/x86_64-apple-darwin/release/knowledge-base
    sed "s/VERSION/$version/g" crates/kb-app/bundle/Info.plist > "$app/Contents/Info.plist"
    cp crates/kb-app/bundle/icon.icns "$app/Contents/Resources/icon.icns"
    # Ad-hoc: signed, so it runs on Apple silicon, but by no developer ID.
    echo "package: signing $app"
    codesign --force --deep --sign - "$app"
    codesign --verify --deep --strict --verbose=2 "$app"
    echo "package: zipping"
    ditto -c -k --keepParent "$app" "$dist/Knowledge-Base-$version-macos.zip"
    ln -s /Applications "$stage/Applications"
    # hdiutil can fail with "Resource busy" while the system scans the new
    # files, so it gets a few tries. Its own messages say why it failed.
    echo "package: making the disk image"
    for try in 1 2 3; do
      if hdiutil create -volname "Knowledge Base" -srcfolder "$stage" -ov -format UDZO \
        "$dist/Knowledge-Base-$version-macos.dmg"; then
        break
      fi
      if [ "$try" = 3 ]; then
        exit 1
      fi
      sleep 5
    done
    ;;

  *)
    sed -n '2,9p' "$0" >&2
    exit 1
    ;;
esac
ls -l "$dist"
