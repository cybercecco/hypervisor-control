#!/usr/bin/env bash
# ==============================================================================
# Authenticode signature for the Windows .exe, from Linux (osslsigncode).
#
#   INXPIRE_WIN_CERT=/path/to/codesign.pfx          (PKCS#12 with the private key)
#   INXPIRE_WIN_CERT_PASS_FILE=/path/to/pass.txt    (file with the PFX password, 0600)
#   package/windows/sign-exe.sh target/dist/inxpire-xcp-control.exe
#
# The password is read from a file, never passed on the command line (visible in
# `ps`). EV certificates on a hardware token: sign on Windows with signtool instead:
#   signtool sign /fd SHA256 /tr http://timestamp.digicert.com /td SHA256 /a <exe>
# ==============================================================================
set -euo pipefail

EXE="${1:?usage: sign-exe.sh <file.exe>}"
: "${INXPIRE_WIN_CERT:?set INXPIRE_WIN_CERT to the .pfx file}"
: "${INXPIRE_WIN_CERT_PASS_FILE:?set INXPIRE_WIN_CERT_PASS_FILE to a file containing the PFX password}"
TS_URL="${INXPIRE_WIN_TIMESTAMP_URL:-http://timestamp.digicert.com}"

command -v osslsigncode >/dev/null || { echo "osslsigncode not installed (sudo apt install osslsigncode)"; exit 1; }

SIGNED="$(mktemp "${EXE%.exe}.signed.XXXXXX.exe")"
trap 'rm -f "${SIGNED}"' EXIT

osslsigncode sign \
    -pkcs12 "${INXPIRE_WIN_CERT}" \
    -readpass "${INXPIRE_WIN_CERT_PASS_FILE}" \
    -n "inXpire Hypervisor Control" \
    -i "https://www.inxpire.it" \
    -h sha256 \
    -ts "${TS_URL}" \
    -in "${EXE}" -out "${SIGNED}"

osslsigncode verify -in "${SIGNED}"
mv "${SIGNED}" "${EXE}"
trap - EXIT
echo "✓ Signed: ${EXE}"
