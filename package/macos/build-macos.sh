#!/usr/bin/env bash
# ==============================================================================
# inXpire Hypervisor Control - macOS Application Bundle (.app) & DMG Builder
# Packages the Rust application into a native macOS bundle and distributable DMG.
# ==============================================================================

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
APP_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd)"
# Single source of truth: the version in Cargo.toml
VERSION="$(sed -n 's/^version *= *"\(.*\)"/\1/p' "${SCRIPT_DIR}/../../Cargo.toml" | head -1)"
BUNDLE_NAME="inXpire Hypervisor Control.app"
DMG_NAME="inXpire-Hypervisor-Control-${VERSION}.dmg"
OUTPUT_DIR="${APP_ROOT}/target/macos"
BUNDLE_DIR="${OUTPUT_DIR}/${BUNDLE_NAME}"
DMG_STAGING="${OUTPUT_DIR}/dmg_staging"

echo "=== Building inXpire Hypervisor Control macOS Application Bundle ==="

# 1. Compile a universal (Apple Silicon + Intel) release binary
#    Requires: rustup target add aarch64-apple-darwin x86_64-apple-darwin
export PATH="${HOME}/.cargo/bin:${PATH}"
export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-11.0}"
cd "${APP_ROOT}"
BINARY_SOURCE="${APP_ROOT}/target/universal-apple-darwin/release/inxpire-xcp-control"
if [[ "$(uname -s)" == "Darwin" ]] && command -v lipo >/dev/null 2>&1; then
    for t in aarch64-apple-darwin x86_64-apple-darwin; do
        echo "Compiling release binary for ${t}..."
        cargo build --release --bin inxpire-xcp-control --target "${t}"
    done
    mkdir -p "$(dirname "${BINARY_SOURCE}")"
    lipo -create -output "${BINARY_SOURCE}" \
        "target/aarch64-apple-darwin/release/inxpire-xcp-control" \
        "target/x86_64-apple-darwin/release/inxpire-xcp-control"
    lipo -info "${BINARY_SOURCE}"
else
    BINARY_SOURCE="${APP_ROOT}/target/release/inxpire-xcp-control"
    echo "Compiling native release binary..."
    cargo build --release --bin inxpire-xcp-control
fi

# 2. Prepare .app directory structure
echo "Creating bundle layout at: ${BUNDLE_DIR}"
rm -rf "${OUTPUT_DIR}"
mkdir -p "${BUNDLE_DIR}/Contents/MacOS"
mkdir -p "${BUNDLE_DIR}/Contents/Resources"

# 3. Copy executable
cp "${BINARY_SOURCE}" "${BUNDLE_DIR}/Contents/MacOS/inxpire-xcp-control"
chmod 755 "${BUNDLE_DIR}/Contents/MacOS/inxpire-xcp-control"

# License notices inside the bundle (XenAdmin's BSD-2-Clause requires them in binary distributions)
mkdir -p "${BUNDLE_DIR}/Contents/Resources"
cp "${SCRIPT_DIR}/../../LICENSE" "${SCRIPT_DIR}/../../LICENSES/XenAdmin-BSD-2-Clause.txt" "${SCRIPT_DIR}/../../THIRD-PARTY-NOTICES.md" "${SCRIPT_DIR}/../../CREDITS.md" "${BUNDLE_DIR}/Contents/Resources/"

# 4. Copy Info.plist and PkgInfo
sed "s#<string>0\.[0-9.]*</string><!--version-->#<string>${VERSION}</string>#" "${SCRIPT_DIR}/Info.plist" > "${BUNDLE_DIR}/Contents/Info.plist"
cp "${SCRIPT_DIR}/PkgInfo" "${BUNDLE_DIR}/Contents/PkgInfo"

# 5. Icon handling
if [[ -f "${SCRIPT_DIR}/AppIcon.icns" ]]; then
    cp "${SCRIPT_DIR}/AppIcon.icns" "${BUNDLE_DIR}/Contents/Resources/AppIcon.icns"
fi

# 6. Code signature
#    INXPIRE_MAC_SIGN_IDENTITY="Developer ID Application: inXpire S.r.l. (TEAMID)"
#    -> Developer ID signature with hardened runtime and secure timestamp (required
#       for notarization). Without it: ad-hoc signature (Gatekeeper warns).
#    Otherwise, if ~/.ihc-signing holds a local self-signed identity (see below),
#    that one is used. Last resort: ad-hoc signature.
LOCAL_SIGN_DIR="${INXPIRE_MAC_LOCAL_SIGN_DIR:-${HOME}/.ihc-signing}"
LOCAL_SIGN_KEYCHAIN="${HOME}/Library/Keychains/ihc-signing.keychain-db"
if command -v codesign >/dev/null 2>&1; then
    if [[ -n "${INXPIRE_MAC_SIGN_IDENTITY:-}" ]]; then
        echo "Signing with Developer ID: ${INXPIRE_MAC_SIGN_IDENTITY}"
        codesign --force --options runtime --timestamp \
            --sign "${INXPIRE_MAC_SIGN_IDENTITY}" "${BUNDLE_DIR}/Contents/MacOS/inxpire-xcp-control"
        codesign --force --options runtime --timestamp \
            --sign "${INXPIRE_MAC_SIGN_IDENTITY}" "${BUNDLE_DIR}"
        codesign --verify --strict --verbose=2 "${BUNDLE_DIR}"
    elif [[ -f "${LOCAL_SIGN_KEYCHAIN}" && -s "${LOCAL_SIGN_DIR}/identity" && -s "${LOCAL_SIGN_DIR}/pass" ]]; then
        # Self-signed certificate kept in a dedicated keychain on the build Mac.
        # Not trusted by Gatekeeper, but its designated requirement
        # ("certificate leaf = H...") is the same for every build, so macOS keychain
        # permissions granted with "Always Allow" survive updates (ad-hoc
        # signatures change with every build and trigger a new prompt).
        LOCAL_SIGN_ID="$(cat "${LOCAL_SIGN_DIR}/identity")"
        echo "Signing with local certificate ${LOCAL_SIGN_ID}..."
        security unlock-keychain -p "$(cat "${LOCAL_SIGN_DIR}/pass")" "${LOCAL_SIGN_KEYCHAIN}"
        codesign --force --deep --sign "${LOCAL_SIGN_ID}" --keychain "${LOCAL_SIGN_KEYCHAIN}" "${BUNDLE_DIR}"
        codesign --verify --verbose=2 "${BUNDLE_DIR}"
    else
        echo "Applying ad-hoc code signature (set INXPIRE_MAC_SIGN_IDENTITY for Developer ID)..."
        codesign --force --deep --sign - "${BUNDLE_DIR}"
    fi
fi

echo "✓ Successfully prepared bundle: ${BUNDLE_DIR}"

# 7. Package DMG image if hdiutil is present
if command -v hdiutil >/dev/null 2>&1; then
    echo "Creating distributable DMG installer: ${OUTPUT_DIR}/${DMG_NAME}..."
    rm -rf "${DMG_STAGING}" # left behind by a failed run
    mkdir -p "${DMG_STAGING}"
    cp -R "${BUNDLE_DIR}" "${DMG_STAGING}/"
    ln -s /Applications "${DMG_STAGING}/Applications"

    # hdiutil fails now and then with "Resource busy" (Spotlight, antivirus): try again
    for attempt in 1 2 3 4; do
        if hdiutil create \
            -volname "inXpire Hypervisor Control" \
            -srcfolder "${DMG_STAGING}" \
            -ov \
            -format UDZO \
            "${OUTPUT_DIR}/${DMG_NAME}"; then
            break
        fi
        if [[ "${attempt}" == 4 ]]; then
            echo "error: hdiutil could not create the DMG"
            df -h "${OUTPUT_DIR}" | sed "s/^/error: disk: /"
            exit 1
        fi
        sleep 5
    done

    rm -rf "${DMG_STAGING}"
    echo "✓ Successfully generated macOS disk image: ${OUTPUT_DIR}/${DMG_NAME}"

    # 8. Notarization (needs the Developer ID signature above)
    #    One-time setup: xcrun notarytool store-credentials inxpire-notary \
    #        --apple-id <id> --team-id <TEAMID> --password <app-specific password>
    #    then: INXPIRE_NOTARY_PROFILE=inxpire-notary
    if [[ -n "${INXPIRE_MAC_SIGN_IDENTITY:-}" && -n "${INXPIRE_NOTARY_PROFILE:-}" ]]; then
        codesign --force --timestamp --sign "${INXPIRE_MAC_SIGN_IDENTITY}" "${OUTPUT_DIR}/${DMG_NAME}"
        echo "Submitting ${DMG_NAME} for notarization..."
        xcrun notarytool submit "${OUTPUT_DIR}/${DMG_NAME}" --keychain-profile "${INXPIRE_NOTARY_PROFILE}" --wait
        xcrun stapler staple "${OUTPUT_DIR}/${DMG_NAME}"
        spctl -a -t open --context context:primary-signature -vv "${OUTPUT_DIR}/${DMG_NAME}" || true
        echo "✓ Notarized and stapled: ${OUTPUT_DIR}/${DMG_NAME}"
    fi
else
    echo "Notice: 'hdiutil' command not available (non-macOS host)."
    echo "Compressing bundle into zip archive: ${OUTPUT_DIR}/inXpire-Hypervisor-Control-${VERSION}-macos.zip"
    cd "${OUTPUT_DIR}"
    if command -v zip >/dev/null 2>&1; then
        zip -r "inXpire-Hypervisor-Control-${VERSION}-macos.zip" "${BUNDLE_NAME}"
    else
        tar -czf "inXpire-Hypervisor-Control-${VERSION}-macos.tar.gz" "${BUNDLE_NAME}"
    fi
fi
