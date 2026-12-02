#!/usr/bin/env bash
# ==============================================================================
# inXpire Hypervisor Control - Debian (.deb) Package Builder
# Builds a standard Debian/Ubuntu binary package for amd64 architecture.
# ==============================================================================

set -euo pipefail
# dpkg-deb requires 0755 directories / 0644 files regardless of the user's umask
umask 022

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
APP_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd)"
# Single source of truth: the version in Cargo.toml
VERSION="$(sed -n 's/^version *= *"\(.*\)"/\1/p' "${APP_ROOT}/Cargo.toml" | head -1)"
PACKAGE_NAME="inxpire-xcp-control"
ARCH="amd64"
DEB_NAME="${PACKAGE_NAME}_${VERSION}_${ARCH}.deb"
OUTPUT_DIR="${APP_ROOT}/target/debian"
STAGING_DIR="${OUTPUT_DIR}/staging"

echo "=== Building inXpire Hypervisor Control Debian Package (${DEB_NAME}) ==="

# 1. Compile release binary (always: cargo is incremental, and a stale binary
#    would ship with an old version number)
BINARY_SOURCE="${APP_ROOT}/target/release/inxpire-xcp-control"
echo "Compiling release binary..."
(cd "${APP_ROOT}" && cargo build --release --bin inxpire-xcp-control)

# 2. Prepare staging tree
echo "Preparing package staging directory..."
rm -rf "${OUTPUT_DIR}"
mkdir -p "${STAGING_DIR}/DEBIAN"
mkdir -p "${STAGING_DIR}/usr/bin"
mkdir -p "${STAGING_DIR}/usr/share/applications"
mkdir -p "${STAGING_DIR}/usr/share/pixmaps"
mkdir -p "${STAGING_DIR}/usr/share/doc/${PACKAGE_NAME}"

# 3. Copy control files
sed "s/^Version:.*/Version: ${VERSION}/" "${SCRIPT_DIR}/control" > "${STAGING_DIR}/DEBIAN/control"
if [[ -f "${SCRIPT_DIR}/postinst" ]]; then
    cp "${SCRIPT_DIR}/postinst" "${STAGING_DIR}/DEBIAN/postinst"
    chmod 755 "${STAGING_DIR}/DEBIAN/postinst"
fi
if [[ -f "${SCRIPT_DIR}/postrm" ]]; then
    cp "${SCRIPT_DIR}/postrm" "${STAGING_DIR}/DEBIAN/postrm"
    chmod 755 "${STAGING_DIR}/DEBIAN/postrm"
fi

# 4. Copy executable and strip symbols
echo "Installing binary..."
cp "${BINARY_SOURCE}" "${STAGING_DIR}/usr/bin/${PACKAGE_NAME}"
chmod 755 "${STAGING_DIR}/usr/bin/${PACKAGE_NAME}"
if command -v strip >/dev/null 2>&1; then
    strip "${STAGING_DIR}/usr/bin/${PACKAGE_NAME}" || true
fi

# 5. Copy desktop entry and icon
echo "Installing desktop launcher..."
cp "${SCRIPT_DIR}/inxpire-xcp-control.desktop" "${STAGING_DIR}/usr/share/applications/"
chmod 644 "${STAGING_DIR}/usr/share/applications/inxpire-xcp-control.desktop"

# inXpire icons (hicolor theme + legacy pixmap)
for size in 16 32 48 64 128 256 512; do
    install -Dm644 "${APP_ROOT}/assets/icon-${size}.png" \
        "${STAGING_DIR}/usr/share/icons/hicolor/${size}x${size}/apps/${PACKAGE_NAME}.png"
done
install -Dm644 "${APP_ROOT}/assets/icon-256.png" "${STAGING_DIR}/usr/share/pixmaps/${PACKAGE_NAME}.png"

# 6. Documentation and copyright
{
cat << 'COPYRIGHT_EOF'
Format: https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/
Upstream-Name: inxpire-xcp-control
Upstream-Contact: inXpire S.r.l. <https://www.inxpire.it>

Files: *
Copyright: 2026 inXpire S.r.l.
           2023 XCP-ng Project
           Cloud Software Group, Inc.
           Citrix Systems, Inc.
License: BSD-2-Clause
 inXpire Hypervisor Control is distributed under the BSD-2-Clause license
 (Copyright (c) 2026 inXpire S.r.l.). It is derived from XCP-ng Center /
 XenAdmin, whose notices follow.
 .
COPYRIGHT_EOF
sed 's/^$/./; s/^/ /' "${APP_ROOT}/LICENSES/XenAdmin-BSD-2-Clause.txt"
cat << 'COPYRIGHT_EOF'

Files: vendor/egui-winit/*
Copyright: 2018-2021 Emil Ernerfeldt
License: MIT
 See /usr/share/doc/inxpire-xcp-control/THIRD-PARTY-NOTICES.md for every
 bundled Rust crate and its license.
COPYRIGHT_EOF
} > "${STAGING_DIR}/usr/share/doc/${PACKAGE_NAME}/copyright"
install -m644 "${APP_ROOT}/LICENSE" "${STAGING_DIR}/usr/share/doc/${PACKAGE_NAME}/LICENSE"
install -m644 "${APP_ROOT}/THIRD-PARTY-NOTICES.md" "${STAGING_DIR}/usr/share/doc/${PACKAGE_NAME}/THIRD-PARTY-NOTICES.md"
install -m644 "${APP_ROOT}/CREDITS.md" "${STAGING_DIR}/usr/share/doc/${PACKAGE_NAME}/CREDITS.md"
chmod 644 "${STAGING_DIR}/usr/share/doc/${PACKAGE_NAME}/copyright"

# 7. Build .deb package
echo "Running dpkg-deb to generate ${DEB_NAME}..."
if command -v dpkg-deb >/dev/null 2>&1; then
    # Default ACLs on the build directory can override umask: normalize modes
    setfacl -R -b "${STAGING_DIR}" 2>/dev/null || true
    chmod -R u=rwX,go=rX "${STAGING_DIR}"
    chmod 755 "${STAGING_DIR}/usr/bin/${PACKAGE_NAME}" "${STAGING_DIR}"/DEBIAN/post* 2>/dev/null || true
    dpkg-deb --build --root-owner-group "${STAGING_DIR}" "${OUTPUT_DIR}/${DEB_NAME}"
    echo "✓ Successfully built: ${OUTPUT_DIR}/${DEB_NAME}"
    dpkg-deb --contents "${OUTPUT_DIR}/${DEB_NAME}"
else
    echo "Notice: 'dpkg-deb' utility not found on this host system."
    echo "The complete package directory structure has been prepared at:"
    echo "  ${STAGING_DIR}"
    echo "To assemble the .deb on a Debian/Ubuntu system, execute:"
    echo "  dpkg-deb --build --root-owner-group \"${STAGING_DIR}\" \"${OUTPUT_DIR}/${DEB_NAME}\""
fi
