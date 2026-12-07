#!/bin/bash
# EpochBrawl installer for macOS: downloads the latest release, checks it, puts it in
# ~/Applications and signs it on this Mac. Needs no administrator rights.
set -euo pipefail

die() {
  echo "EpochBrawl: $*" >&2
  exit 1
}

# Everything runs from main, so a half-downloaded script does nothing.
main() {
  # The release workflow fills in the repository.
  local repo="${EPOCHBRAWL_REPO:-__REPO__}"
  local base="${EPOCHBRAWL_BASE:-https://github.com/$repo/releases/latest/download}"
  local apps="${EPOCHBRAWL_APPS:-$HOME/Applications}"
  local app="$apps/EpochBrawl.app"

  [ "$(uname -s)" = Darwin ] || die "this installer is for macOS."
  [ "$(sw_vers -productVersion | cut -d. -f1)" -ge 13 ] || die "macOS 13 or newer is needed."
  # uname reports x64 inside Rosetta, so ask the hardware.
  local arch=x64
  [ "$(sysctl -n hw.optional.arm64 2>/dev/null)" = 1 ] && arch=arm64
  if pgrep -f "$app/Contents/MacOS/EpochBrawl" >/dev/null; then
    die "close the game first, then run this again."
  fi

  local zip="EpochBrawl-macos-$arch.zip"
  work="$(mktemp -d)"
  trap 'rm -rf "$work"' EXIT

  echo "Downloading EpochBrawl ($arch)..."
  curl -fSL --progress-bar --proto-redir '=https' "$base/$zip" -o "$work/$zip" || die "download failed."
  curl -fsSL --proto-redir '=https' "$base/SHA256SUMS" -o "$work/SHA256SUMS" || die "download failed."
  (cd "$work" && grep " $zip\$" SHA256SUMS | shasum -a 256 -c - >/dev/null) ||
    die "the download does not match its checksum. Nothing was installed."

  ditto -x -k "$work/$zip" "$work/new"
  [ -d "$work/new/EpochBrawl.app" ] || die "the download holds no app. Nothing was installed."
  xattr -dr com.apple.quarantine "$work/new/EpochBrawl.app" 2>/dev/null || true
  codesign --force --deep --sign - "$work/new/EpochBrawl.app" 2>/dev/null || die "signing failed."
  codesign --verify --deep --strict "$work/new/EpochBrawl.app" || die "signing failed."

  # Replace the old copy only now that the new one is ready.
  mkdir -p "$apps"
  if [ -e "$app" ]; then mv "$app" "$work/old"; fi
  if ! mv "$work/new/EpochBrawl.app" "$app"; then
    [ -e "$work/old" ] && mv "$work/old" "$app"
    die "could not write to $apps."
  fi
  echo "Installed to $app"
  echo "Open it from Finder, or run: open \"$app\""
}

main "$@"
