#!/usr/bin/env bash
# Builds and packs release downloads into dist/. Needs the web app built in
# target/web first (scripts/build-web.sh), since kb carries it.
#
#   scripts/package.sh cli <target>   kb and rb, each as a .tar.gz (a .zip for
#                                     Windows)
#   scripts/package.sh app <target>   the desktop app and Workbase for Linux
#                                     or Windows
#   scripts/package.sh macos-app      Knowledge Base.app for Apple silicon and
#                                     Intel, ad-hoc signed, as a .dmg and .zip
#   scripts/package.sh macos          on Linux: kb for both Macs,
#                                     Knowledge Base.app and Workbase.app,
#                                     built with Bazel, ad-hoc signed with
#                                     rcodesign, as .zip
#   scripts/package.sh vscode         review-base's VS Code extension, as .vsix
set -euo pipefail

cd "$(dirname "$0")/.."
root=$PWD
version=$(sed -n '/^\[workspace.package\]/,/^\[/ s/^version = "\(.*\)"/\1/p' Cargo.toml)
dist=$root/dist
mkdir -p "$dist"

if [ "${1:-}" != vscode ] && [ ! -f target/web/index.html ]; then
  echo "package: build the web app first (scripts/build-web.sh)" >&2
  exit 1
fi
export KB_WEB_DIST=$root/target/web
# rb web's editor, which scripts/build-web.sh builds too.
if [ "${1:-}" != vscode ] && [ ! -f target/web-rb/index.html.gz ]; then
  echo "package: build rb's editor first (scripts/build-web.sh)" >&2
  exit 1
fi
export RB_WEB_DIST=$root/target/web-rb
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
    build "$target" -p knowledge-base -p review-base
    stage=$(mktemp -d)
    cp "target/$target/release/$(exe "$target" kb)" README.md LICENSE "$stage/"
    pack "$target" "$stage" "kb-$version-$target"
    stage=$(mktemp -d)
    cp "target/$target/release/$(exe "$target" rb)" LICENSE "$stage/"
    cp crates/rb/README.md "$stage/README.md"
    pack "$target" "$stage" "rb-$version-$target"
    ;;

  vscode)
    # vsce wants the licence beside the extension.
    cp LICENSE editors/vscode/LICENSE
    (cd editors/vscode && npx --yes @vscode/vsce@3 package --no-dependencies \
      --out "$dist/review-base.vsix")
    rm editors/vscode/LICENSE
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

    build "$target" -p workbase --bin workbase
    stage=$(mktemp -d)
    cp "target/$target/release/$(exe "$target" workbase)" LICENSE "$stage/"
    cp docs/workbase.md "$stage/README.md"
    case "$target" in
      *linux*)
        cp crates/wb-app/bundle/workbase.desktop "$stage/"
        cp crates/kb-app/bundle/icon.png "$stage/workbase.png"
        ;;
    esac
    pack "$target" "$stage" "Workbase-$version-$target"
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

  macos)
    # Built on Linux with Bazel's hermetic LLVM and Apple's SDK (MODULE.bazel),
    # so it needs no Mac. Needs bazel (or bazelisk), rcodesign
    # (cargo install apple-codesign) and llvm-lipo.
    lipo=$(command -v llvm-lipo || ls /usr/bin/llvm-lipo-* 2>/dev/null | sort -V | tail -n 1)
    if [ -z "$lipo" ] || ! command -v rcodesign >/dev/null; then
      echo "package: needs llvm-lipo and rcodesign" >&2
      exit 1
    fi
    # kb embeds the web app from crates/kb-server/web (its BUILD.bazel).
    rm -rf crates/kb-server/web crates/rb/next
    cp -R target/web crates/kb-server/web
    # rb embeds its new editor from crates/rb/next (its BUILD.bazel).
    cp -R target/web-rb crates/rb/next
    bins=$(mktemp -d)
    for target in aarch64-apple-darwin x86_64-apple-darwin; do
      case "$target" in
        aarch64*) config=macos_arm64 ;;
        *) config=macos_x86_64 ;;
      esac
      bazel build ${BAZEL_FLAGS:-} --config="$config" //crates/kb //crates/kb-app:knowledge-base //crates/rb \
        //crates/wb-app:workbase
      mkdir -p "$bins/$target"
      cp bazel-bin/crates/kb/kb bazel-bin/crates/kb-app/knowledge-base bazel-bin/crates/rb/rb \
        bazel-bin/crates/wb-app/workbase "$bins/$target/"
      chmod u+w "$bins/$target/"*
      if ! grep -qaF "$version" "$bins/$target/kb"; then
        echo "package: $target kb doesn't carry version $version" >&2
        exit 1
      fi

      stage=$(mktemp -d)
      cp "$bins/$target/kb" README.md LICENSE "$stage/"
      rcodesign sign "$stage/kb"
      pack "$target" "$stage" "kb-$version-$target"

      stage=$(mktemp -d)
      cp "$bins/$target/rb" LICENSE "$stage/"
      cp crates/rb/README.md "$stage/README.md"
      rcodesign sign "$stage/rb"
      pack "$target" "$stage" "rb-$version-$target"
    done

    stage=$(mktemp -d)
    app="$stage/Knowledge Base.app"
    mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
    "$lipo" -create -output "$app/Contents/MacOS/knowledge-base" \
      "$bins/aarch64-apple-darwin/knowledge-base" \
      "$bins/x86_64-apple-darwin/knowledge-base"
    sed "s/VERSION/$version/g" crates/kb-app/bundle/Info.plist > "$app/Contents/Info.plist"
    cp crates/kb-app/bundle/icon.icns "$app/Contents/Resources/icon.icns"
    # Ad-hoc: signed, so it runs on Apple silicon, but by no developer ID.
    echo "package: signing $app"
    rcodesign sign "$app"
    echo "package: zipping"
    (cd "$stage" && zip -qry "$dist/Knowledge-Base-$version-macos.zip" "Knowledge Base.app")

    stage=$(mktemp -d)
    app="$stage/Workbase.app"
    mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
    "$lipo" -create -output "$app/Contents/MacOS/workbase" \
      "$bins/aarch64-apple-darwin/workbase" \
      "$bins/x86_64-apple-darwin/workbase"
    sed "s/VERSION/$version/g" crates/wb-app/bundle/Info.plist > "$app/Contents/Info.plist"
    cp crates/kb-app/bundle/icon.icns "$app/Contents/Resources/icon.icns"
    echo "package: signing $app"
    rcodesign sign "$app"
    (cd "$stage" && zip -qry "$dist/Workbase-$version-macos.zip" "Workbase.app")
    ;;

  *)
    sed -n '2,15p' "$0" >&2
    exit 1
    ;;
esac
ls -l "$dist"
