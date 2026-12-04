#!/usr/bin/env bash
# Install the DMG already built on the Mac (~/inxpire-xcp-control/target/macos)
# into /Applications over SSH. Usage: install-on-mac.sh <version>
# The Mac is MAC_HOST (user@host), or the first line of ~/.config/ihc/mac-host.
set -euo pipefail
VER="${1:?version, e.g. 0.9.26}"
M="${MAC_HOST:-$(head -n1 ~/.config/ihc/mac-host 2>/dev/null || true)}"
[ -n "$M" ] || { echo "Set MAC_HOST=user@host or write it in ~/.config/ihc/mac-host"; exit 1; }
ssh -o ControlMaster=no -o ControlPath=none -o ConnectTimeout=300 "$M" "VER=$VER bash -s" <<'EOF'
set -e
if pgrep -x inxpire-xcp-control >/dev/null; then echo "STILL_RUNNING pid $(pgrep -x inxpire-xcp-control): quit the app first"; exit 1; fi
DMG=~/inxpire-xcp-control/target/macos/inXpire-Hypervisor-Control-$VER.dmg
MNT=$(mktemp -d /tmp/ihc.XXXX)
hdiutil attach -nobrowse -readonly -mountpoint "$MNT" "$DMG" >/dev/null 2>&1
APP="/Applications/inXpire Hypervisor Control.app"; NEW="/Applications/.inXpire Hypervisor Control.app.new"
rm -rf "$NEW"; ditto "$MNT/inXpire Hypervisor Control.app" "$NEW"
hdiutil detach "$MNT" >/dev/null 2>&1; rmdir "$MNT"
rm -rf "$APP.old"; mv "$APP" "$APP.old"; mv "$NEW" "$APP"; rm -rf "$APP.old"
echo "Installed $(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$APP/Contents/Info.plist")"
codesign -v "$APP" && echo "Signature OK"
EOF
