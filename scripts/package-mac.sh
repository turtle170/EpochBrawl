#!/bin/bash
# Build dist/EpochBrawl.app. Usage: scripts/package-mac.sh [arm64|x64]
set -euo pipefail
cd "$(dirname "$0")/.."

arch="${1:-arm64}"
case "$arch" in
  arm64) rid=osx-arm64; target=aarch64-apple-darwin ;;
  x64)   rid=osx-x64;   target=x86_64-apple-darwin ;;
  *) echo "unknown architecture: $arch" >&2; exit 1 ;;
esac

export DOTNET_CLI_TELEMETRY_OPTOUT=1 AVALONIA_TELEMETRY_OPTOUT=1
# Keep local folder names out of the binary.
export RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=$PWD=/src --remap-path-prefix=$HOME=/home"
# The same for C++ (Luau), which records source paths on its own.
export CFLAGS="${CFLAGS:-} -ffile-prefix-map=$PWD=/src -ffile-prefix-map=$HOME=/home"
export CXXFLAGS="${CXXFLAGS:-} -ffile-prefix-map=$PWD=/src -ffile-prefix-map=$HOME=/home"

cargo build --release --target "$target"
publish="target/publish-$rid"
rm -rf "$publish" dist/EpochBrawl.app
dotnet publish app -c Release -r "$rid" --self-contained true \
  -p:EngineDir="$PWD/target/$target/release" -o "$publish"

app=dist/EpochBrawl.app
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp -R "$publish"/. "$app/Contents/MacOS/"
cp LICENSE NOTICE ASSETS-LICENSE.md "$app/Contents/Resources/"
python3 scripts/notices.py "$target" "$publish" "$app/Contents/Resources/THIRD-PARTY-NOTICES.txt"
icons="target/icon.iconset"
rm -rf "$icons" && mkdir -p "$icons"
for size in 16 32 128 256 512; do
  sips -z $size $size assets/graphics/icon.png --out "$icons/icon_${size}x${size}.png" >/dev/null
  sips -z $((size * 2)) $((size * 2)) assets/graphics/icon.png --out "$icons/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$icons" -o "$app/Contents/Resources/EpochBrawl.icns"
version="$(sed -n 's/^version = "\(.*\)"/\1/p' engine/Cargo.toml | head -1)"
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleName</key><string>EpochBrawl</string>
  <key>CFBundleDisplayName</key><string>EpochBrawl</string>
  <key>CFBundleIdentifier</key><string>app.epochbrawl.game</string>
  <key>CFBundleExecutable</key><string>EpochBrawl</string>
  <key>CFBundleIconFile</key><string>EpochBrawl</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>LSMinimumSystemVersion</key><string>13.0</string>
  <key>NSHighResolutionCapable</key><true/>
</dict></plist>
PLIST
# The library's recorded name would otherwise be its build folder.
install_name_tool -id @rpath/libepoch_engine.dylib "$app/Contents/MacOS/libepoch_engine.dylib"
# Never ship a build that mentions the home folder it was made in. Not checked on GitHub's
# machines: their home folder says nothing about anyone, and vendor libraries already name it.
if [ "${GITHUB_ACTIONS:-}" != true ] && grep -rqaF "$HOME" "$app"; then
  echo "error: the build contains local paths:" >&2
  grep -rlaF "$HOME" "$app" >&2
  exit 1
fi
codesign --force --deep --sign - "$app"
echo "built $app"
