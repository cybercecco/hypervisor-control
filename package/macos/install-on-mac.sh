#!/usr/bin/env bash
# Install inXpire Hypervisor Control on the build Mac over SSH.
#
#   install-on-mac.sh <version>          install the DMG already built on the Mac
#   install-on-mac.sh --build [version]  send these sources, build the DMG on the
#                                        Mac, then install it (one SSH session,
#                                        so one sign-in)
#
# The Mac is MAC_HOST (user@host), or the first line of ~/.config/ihc/mac-host.
# Sources go to ~/inxpire-xcp-control on the Mac; the DMG lands in its
# target/macos folder.
set -euo pipefail
BUILD=0
if [ "${1:-}" = "--build" ]; then BUILD=1; shift; fi
SRC="$(cd "$(dirname "$0")/../.." && pwd)"
VER="${1:-$(grep -m1 '^version' "$SRC/Cargo.toml" | cut -d'"' -f2)}"
M="${MAC_HOST:-$(head -n1 ~/.config/ihc/mac-host 2>/dev/null || true)}"
[ -n "$M" ] || { echo "Set MAC_HOST=user@host or write it in ~/.config/ihc/mac-host"; exit 1; }

REMOTE='
set -e
cd ~/inxpire-xcp-control
if [ "$BUILD" = 1 ]; then
  # Replace the sources but keep target/ (the build cache).
  find . -mindepth 1 -maxdepth 1 ! -name target -exec rm -rf {} +
  tar -xzf - 2>/dev/null
  echo "Building $VER on the Mac..."
  bash -lc "bash package/macos/build-macos.sh" 2>&1 | grep -E "^error|Signing|Successfully generated" || true
fi
if pgrep -x inxpire-xcp-control >/dev/null; then echo "STILL_RUNNING pid $(pgrep -x inxpire-xcp-control): quit the app first"; exit 1; fi
DMG=~/inxpire-xcp-control/target/macos/inXpire-Hypervisor-Control-$VER.dmg
[ -f "$DMG" ] || { echo "Missing $DMG"; exit 1; }
MNT=$(mktemp -d /tmp/ihc.XXXX)
hdiutil attach -nobrowse -readonly -mountpoint "$MNT" "$DMG" >/dev/null 2>&1
APP="/Applications/inXpire Hypervisor Control.app"; NEW="/Applications/.inXpire Hypervisor Control.app.new"
rm -rf "$NEW"; ditto "$MNT/inXpire Hypervisor Control.app" "$NEW"
hdiutil detach "$MNT" >/dev/null 2>&1; rmdir "$MNT"
rm -rf "$APP.old"; mv "$APP" "$APP.old"; mv "$NEW" "$APP"; rm -rf "$APP.old"
echo "Installed $(/usr/libexec/PlistBuddy -c "Print :CFBundleShortVersionString" "$APP/Contents/Info.plist")"
codesign -v "$APP" && echo "Signature OK"
'

SSH=(ssh -o ControlMaster=no -o ControlPath=none -o ConnectTimeout=300 "$M")
if [ "$BUILD" = 1 ]; then
  # The archive includes oauth-clients.env: the build embeds the OAuth client
  # IDs from it. It goes only to the build Mac, as the earlier rsync did.
  tar -czf - -C "$SRC" --exclude=./target --exclude=./.git . \
    | "${SSH[@]}" "mkdir -p ~/inxpire-xcp-control && BUILD=1 VER=$VER bash -c '$REMOTE'"
else
  "${SSH[@]}" "BUILD=0 VER=$VER bash -c '$REMOTE'" </dev/null
fi
