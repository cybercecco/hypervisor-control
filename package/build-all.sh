#!/usr/bin/env bash
# ==============================================================================
# inXpire Hypervisor Control - Multiplatform Packaging Automation
# Detects host OS and dispatches packaging for Debian (.deb) or macOS (.dmg)
# ==============================================================================

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

OS="$(uname -s)"
echo "=== Detected Host Platform: ${OS} ==="

case "${OS}" in
    Linux*)
        echo "Building Debian package..."
        bash "${SCRIPT_DIR}/debian/build-deb.sh"
        ;;
    Darwin*)
        echo "Building macOS application bundle and DMG..."
        bash "${SCRIPT_DIR}/macos/build-macos.sh"
        ;;
    MINGW*|MSYS*|CYGWIN*)
        echo "Windows environment detected."
        echo "For Windows, execute 'cargo build --release' to generate the native .exe."
        echo "Preparing staging templates for Debian and macOS..."
        bash "${SCRIPT_DIR}/debian/build-deb.sh" || true
        bash "${SCRIPT_DIR}/macos/build-macos.sh" || true
        ;;
    *)
        echo "Unsupported host platform: ${OS}"
        exit 1
        ;;
esac
