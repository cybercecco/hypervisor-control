#!/usr/bin/env bash
# Build / install inXpire Hypervisor Control on the build Mac over SSH, and
# copy the DMG back to target/dist (for the release).
#
#   install-on-mac.sh <version>          install the DMG already built on the Mac
#   install-on-mac.sh --build [version]  send these sources, build the DMG on the
#                                        Mac, then install it
#
# Everything runs in one SSH session, so one sign-in. The DMG always comes
# back to target/dist. If the app is open on the Mac the install is skipped
# (the DMG is still copied).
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
DIST="$SRC/target/dist"
NAME="inXpire-Hypervisor-Control-$VER.dmg"
mkdir -p "$DIST"

# On the Mac: messages go to stderr, the DMG itself is the only stdout.
REMOTE='
set -e
cd ~/inxpire-xcp-control
if [ "$BUILD" = 1 ]; then
  # Replace the sources but keep target/ (the build cache).
  find . -mindepth 1 -maxdepth 1 ! -name target -exec rm -rf {} +
  tar -xzf - 2>/dev/null
  echo "Building $VER on the Mac..." >&2
  bash -lc "bash package/macos/build-macos.sh" 2>&1 | grep -iE "^error|failed|errSec|codesign:|security:|no space|busy|Signing|Successfully generated" >&2 || true
fi
DMG=~/inxpire-xcp-control/target/macos/inXpire-Hypervisor-Control-$VER.dmg
[ -f "$DMG" ] || { echo "Missing $DMG" >&2; exit 1; }
if pgrep -x inxpire-xcp-control >/dev/null; then
  echo "App open on the Mac (pid $(pgrep -x inxpire-xcp-control)): install skipped, quit it and run without --build" >&2
else
  MNT=$(mktemp -d /tmp/ihc.XXXX)
  hdiutil attach -nobrowse -readonly -mountpoint "$MNT" "$DMG" >/dev/null 2>&1
  APP="/Applications/inXpire Hypervisor Control.app"; NEW="/Applications/.inXpire Hypervisor Control.app.new"
  rm -rf "$NEW"; ditto "$MNT/inXpire Hypervisor Control.app" "$NEW"
  hdiutil detach "$MNT" >/dev/null 2>&1; rmdir "$MNT"
  rm -rf "$APP.old"; mv "$APP" "$APP.old"; mv "$NEW" "$APP"; rm -rf "$APP.old"
  echo "Installed $(/usr/libexec/PlistBuddy -c "Print :CFBundleShortVersionString" "$APP/Contents/Info.plist")" >&2
  codesign -v "$APP" >&2 && echo "Signature OK" >&2
fi
cat "$DMG"
'

SSH=(ssh -o ControlMaster=no -o ControlPath=none -o ConnectTimeout=300 "$M")
TMP="$DIST/.$NAME.part"
trap 'rm -f "$TMP"' EXIT
if [ "$BUILD" = 1 ]; then
  # The OAuth client IDs live outside the repo, in ~/.config/ihc/oauth-clients.env
  # (or the file named by IHC_OAUTH_ENV). It is added to the same tar stream as
  # oauth-clients.env at the archive root, so on the Mac it lands in
  # ~/inxpire-xcp-control/oauth-clients.env and build.rs embeds the IDs from it.
  # It goes only to the build Mac, inside the single SSH session (one sign-in).
  # A stale oauth-clients.env left in the sources is never sent.
  OAUTH_ENV="${IHC_OAUTH_ENV:-$HOME/.config/ihc/oauth-clients.env}"
  OAUTH_ARGS=()
  if [ -f "$OAUTH_ENV" ]; then
    OAUTH_ARGS=(-C "$(dirname "$OAUTH_ENV")" --transform "s|^$(basename "$OAUTH_ENV")\$|oauth-clients.env|" "$(basename "$OAUTH_ENV")")
  else
    echo "Warning: $OAUTH_ENV not found: the Mac build will have no cloud sync logins" >&2
  fi
  tar -czf - -C "$SRC" --exclude=./target --exclude=./.git --exclude=./oauth-clients.env . "${OAUTH_ARGS[@]}" \
    | "${SSH[@]}" "mkdir -p ~/inxpire-xcp-control && BUILD=1 VER=$VER bash -c '$REMOTE'" >"$TMP"
else
  "${SSH[@]}" "BUILD=0 VER=$VER bash -c '$REMOTE'" </dev/null >"$TMP"
fi
if [ -s "$TMP" ]; then
  mv -f "$TMP" "$DIST/$NAME"
  echo "DMG copied: $DIST/$NAME ($(du -h "$DIST/$NAME" | cut -f1))"
else
  rm -f "$TMP"
  echo "DMG not copied"
  exit 1
fi
