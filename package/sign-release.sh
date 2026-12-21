#!/usr/bin/env bash
# Sign the release checksum list for the self-updater (see src/updater.rs).
#
#   package/sign-release.sh [target/dist]
#
# Writes SHA256SUMS.txt.sig (raw 64-byte Ed25519 signature) next to
# SHA256SUMS.txt and checks it with the public key. Upload BOTH files to the
# GitHub release: apps from 0.9.37 refuse an update without a valid signature.
# The private key lives only on the maintainer's PC (back it up offline):
#   ~/.config/ihc/update-signing.key   (or IHC_UPDATE_KEY=/path/to/key)
set -euo pipefail
DIST="${1:-$(cd "$(dirname "$0")/.." && pwd)/target/dist}"
KEY="${IHC_UPDATE_KEY:-$HOME/.config/ihc/update-signing.key}"
SUMS="$DIST/SHA256SUMS.txt"
[ -f "$KEY" ] || { echo "Missing signing key $KEY" >&2; exit 1; }
[ -f "$SUMS" ] || { echo "Missing $SUMS (run sha256sum first)" >&2; exit 1; }
openssl pkeyutl -sign -inkey "$KEY" -rawin -in "$SUMS" -out "$SUMS.sig"
PUB=$(mktemp); trap 'rm -f "$PUB"' EXIT
openssl pkey -in "$KEY" -pubout -out "$PUB"
openssl pkeyutl -verify -pubin -inkey "$PUB" -rawin -in "$SUMS" -sigfile "$SUMS.sig" >/dev/null
# The public key built into the app must be this key
WANT=$(grep -o 'hex32("[0-9a-f]\{64\}")' "$(dirname "$0")/../src/updater.rs" | head -1 | cut -d'"' -f2)
GOT=$(openssl pkey -in "$KEY" -pubout -outform DER | tail -c 32 | od -An -tx1 | tr -d ' \n')
[ "$WANT" = "$GOT" ] || { echo "The key does not match UPDATE_PUBLIC_KEY in src/updater.rs" >&2; exit 1; }
echo "Signed: $SUMS.sig ($(stat -c %s "$SUMS.sig") bytes), verified with the app's public key"
