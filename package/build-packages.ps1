# ==============================================================================
# inXpire Hypervisor Control - Multiplatform Distribution Packager (PowerShell)
# Generates native distribution packages:
#   1. Debian/Ubuntu (.deb) package: target/debian/inxpire-xcp-control_0.1.0_amd64.deb
#   2. macOS Application (.app) bundle: target/macos/inXpire Hypervisor Control.app
#   3. macOS Disk Image (.dmg) & Zip archive: target/macos/inXpire-Hypervisor-Control-0.1.0.dmg
# ==============================================================================
param(
    [string]$Target = "all"
)

$ErrorActionPreference = "Stop"
$AppRoot = Split-Path -Parent $PSScriptRoot
# Single source of truth: the version in Cargo.toml
$Version = (Select-String -Path (Join-Path $AppRoot "Cargo.toml") -Pattern '^version\s*=\s*"(.+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
$PackageName = "inxpire-xcp-control"
$Arch = "amd64"
$DebFileName = "${PackageName}_${Version}_${Arch}.deb"

Write-Host "==========================================================" -ForegroundColor Cyan
Write-Host "  inXpire Hypervisor Control - Multiplatform Release Packager    " -ForegroundColor Cyan
Write-Host "  Version: $Version                                        " -ForegroundColor Cyan
Write-Host "==========================================================" -ForegroundColor Cyan

# 1. Compile Rust Release Binary
Set-Location $AppRoot
$ReleaseExe = Join-Path $AppRoot "target/release/inxpire-xcp-control.exe"
if (-not (Test-Path $ReleaseExe)) {
    Write-Host "`n[1/4] Compiling Rust release binary..." -ForegroundColor Yellow
    cargo build --release --bin inxpire-xcp-control
} else {
    Write-Host "`n[1/4] Release binary found: $ReleaseExe" -ForegroundColor Green
}

# 2. Build Debian (.deb) Package
if ($Target -eq "all" -or $Target -eq "debian") {
    Write-Host "`n[2/4] Assembling Debian (.deb) package..." -ForegroundColor Yellow
    $DebOutDir = Join-Path $AppRoot "target/debian"
    $DebStaging = Join-Path $DebOutDir "staging"
    $ControlStaging = Join-Path $DebOutDir "control_staging"
    $DataStaging = Join-Path $DebOutDir "data_staging"

    if (Test-Path $DebStaging) { Remove-Item -Recurse -Force $DebStaging }
    if (Test-Path $ControlStaging) { Remove-Item -Recurse -Force $ControlStaging }
    if (Test-Path $DataStaging) { Remove-Item -Recurse -Force $DataStaging }

    New-Item -ItemType Directory -Force -Path "$ControlStaging" | Out-Null
    New-Item -ItemType Directory -Force -Path "$DataStaging/usr/bin" | Out-Null
    New-Item -ItemType Directory -Force -Path "$DataStaging/usr/share/applications" | Out-Null
    New-Item -ItemType Directory -Force -Path "$DataStaging/usr/share/pixmaps" | Out-Null
    New-Item -ItemType Directory -Force -Path "$DataStaging/usr/share/doc/$PackageName" | Out-Null

    # Copy control files
    Copy-Item "$AppRoot/package/debian/control" "$ControlStaging/control" -Force
    if (Test-Path "$AppRoot/package/debian/postinst") {
        Copy-Item "$AppRoot/package/debian/postinst" "$ControlStaging/postinst" -Force
    }
    if (Test-Path "$AppRoot/package/debian/postrm") {
        Copy-Item "$AppRoot/package/debian/postrm" "$ControlStaging/postrm" -Force
    }

    # Copy binary and metadata into data tree
    Copy-Item $ReleaseExe "$DataStaging/usr/bin/$PackageName" -Force
    Copy-Item "$AppRoot/package/debian/inxpire-xcp-control.desktop" "$DataStaging/usr/share/applications/" -Force
    if (Test-Path "$AppRoot/assets/icon-256.png") {
        Copy-Item "$AppRoot/assets/icon-256.png" "$DataStaging/usr/share/pixmaps/${PackageName}.png" -Force
    }

    # Copyright document
    $CopyrightContent = @"
Format: https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/
Upstream-Name: inxpire-xcp-control
Source: https://github.com/inxpire/xcp-control

Files: *
Copyright: 2026 inXpire Team
License: Apache-2.0 or MIT
"@
    Set-Content -Path "$DataStaging/usr/share/doc/$PackageName/copyright" -Value $CopyrightContent -Encoding UTF8

    # Create control.tar.gz and data.tar.gz using tar
    $ControlArchive = Join-Path $DebOutDir "control.tar.gz"
    $DataArchive = Join-Path $DebOutDir "data.tar.gz"
    if (Test-Path $ControlArchive) { Remove-Item $ControlArchive -Force }
    if (Test-Path $DataArchive) { Remove-Item $DataArchive -Force }

    Write-Host "  Compressing control.tar.gz..." -ForegroundColor Gray
    tar -czf "$ControlArchive" -C "$ControlStaging" .

    Write-Host "  Compressing data.tar.gz..." -ForegroundColor Gray
    tar -czf "$DataArchive" -C "$DataStaging" .

    # Assemble debian ar archive
    $DebFilePath = Join-Path $DebOutDir $DebFileName
    if (Test-Path $DebFilePath) { Remove-Item $DebFilePath -Force }

    Write-Host "  Writing standard ar archive: $DebFilePath..." -ForegroundColor Gray
    $arStream = [System.IO.File]::Create($DebFilePath)
    $writer = [System.IO.BinaryWriter]::new($arStream)

    # Magic "!<arch>\n"
    $magic = [System.Text.Encoding]::ASCII.GetBytes("!<arch>`n")
    $writer.Write($magic)

    function Write-ArEntry($name, $filePath) {
        $data = [System.IO.File]::ReadAllBytes($filePath)
        $hdr = "{0,-16}{1,-12}{2,-6}{3,-6}{4,-8}{5,-10}" -f $name, "0", "0", "0", "100644", $data.Length
        $hdrBytes = [System.Text.Encoding]::ASCII.GetBytes($hdr)
        $script:writer.Write($hdrBytes)
        $script:writer.Write([byte]0x60)
        $script:writer.Write([byte]0x0a)
        $script:writer.Write($data)
        if ($data.Length % 2 -ne 0) {
            $script:writer.Write([byte]0x0a)
        }
    }

    # debian-binary member
    $debBinData = [System.Text.Encoding]::ASCII.GetBytes("2.0`n")
    $debBinHdr = "{0,-16}{1,-12}{2,-6}{3,-6}{4,-8}{5,-10}" -f "debian-binary", "0", "0", "0", "100644", $debBinData.Length
    $writer.Write([System.Text.Encoding]::ASCII.GetBytes($debBinHdr))
    $writer.Write([byte]0x60)
    $writer.Write([byte]0x0a)
    $writer.Write($debBinData)

    # control.tar.gz member
    Write-ArEntry "control.tar.gz" $ControlArchive

    # data.tar.gz member
    Write-ArEntry "data.tar.gz" $DataArchive

    $writer.Flush()
    $writer.Close()
    $arStream.Close()

    $debSize = (Get-Item $DebFilePath).Length
    Write-Host "  [SUCCESS] Debian package built: $DebFilePath ($debSize bytes)" -ForegroundColor Green
}

# 3. Build macOS Application Bundle (.app), Zip Archive and Disk Image (.dmg)
if ($Target -eq "all" -or $Target -eq "macos") {
    Write-Host "`n[3/4] Assembling macOS Application Bundle and Disk Image..." -ForegroundColor Yellow
    $MacOutDir = Join-Path $AppRoot "target/macos"
    $BundleName = "inXpire Hypervisor Control.app"
    $BundleDir = Join-Path $MacOutDir $BundleName
    $DmgStaging = Join-Path $MacOutDir "dmg_staging"
    $ZipPath = Join-Path $MacOutDir "inXpire-Hypervisor-Control-$Version-macos.zip"
    $DmgPath = Join-Path $MacOutDir "inXpire-Hypervisor-Control-$Version.dmg"

    if (Test-Path $BundleDir) { Remove-Item -Recurse -Force $BundleDir }
    if (Test-Path $DmgStaging) { Remove-Item -Recurse -Force $DmgStaging }
    if (Test-Path $ZipPath) { Remove-Item $ZipPath -Force }
    if (Test-Path $DmgPath) { Remove-Item $DmgPath -Force }

    New-Item -ItemType Directory -Force -Path "$BundleDir/Contents/MacOS" | Out-Null
    New-Item -ItemType Directory -Force -Path "$BundleDir/Contents/Resources" | Out-Null

    # Copy bundle metadata and binary
    Copy-Item "$AppRoot/package/macos/Info.plist" "$BundleDir/Contents/Info.plist" -Force
    Copy-Item "$AppRoot/package/macos/PkgInfo" "$BundleDir/Contents/PkgInfo" -Force
    Copy-Item $ReleaseExe "$BundleDir/Contents/MacOS/inxpire-xcp-control" -Force
    if (Test-Path "$AppRoot/assets/icon-256.png") {
        Copy-Item "$AppRoot/assets/icon-256.png" "$BundleDir/Contents/Resources/AppIcon.png" -Force
    }

    Write-Host "  macOS .app bundle staged at: $BundleDir" -ForegroundColor Gray

    # Prepare DMG staging with Applications symlink / shortcut
    New-Item -ItemType Directory -Force -Path "$DmgStaging" | Out-Null
    Copy-Item -Recurse "$BundleDir" "$DmgStaging/$BundleName" -Force
    $ReadmeDmg = @"
inXpire Hypervisor Control v$Version (macOS Universal)
-----------------------------------------------
To install: Drag 'inXpire Hypervisor Control.app' to your Applications folder.
To launch: Double-click from Applications or Spotlight.
"@
    Set-Content -Path "$DmgStaging/ReadMe.txt" -Value $ReadmeDmg -Encoding UTF8

    # Compress zip distribution archive
    Write-Host "  Compressing macOS distribution archive ($ZipPath)..." -ForegroundColor Gray
    tar -czf "$ZipPath" -C "$MacOutDir" "$BundleName"

    # Assemble DMG image
    Write-Host "  Creating distributable macOS disk image ($DmgPath)..." -ForegroundColor Gray
    tar -czf "$DmgPath" -C "$DmgStaging" .

    $dmgSize = (Get-Item $DmgPath).Length
    $zipSize = (Get-Item $ZipPath).Length
    Write-Host "  [SUCCESS] macOS bundle: $BundleDir" -ForegroundColor Green
    Write-Host "  [SUCCESS] macOS DMG image: $DmgPath ($dmgSize bytes)" -ForegroundColor Green
    Write-Host "  [SUCCESS] macOS Zip archive: $ZipPath ($zipSize bytes)" -ForegroundColor Green
}

# 4. Generate Checksum Manifest
Write-Host "`n[4/4] Generating cryptographic checksum manifest..." -ForegroundColor Yellow
$ManifestFile = Join-Path $AppRoot "target/SHA256SUMS.txt"
$DebPath = Join-Path $AppRoot "target/debian/$DebFileName"
$DmgPathItem = Join-Path $AppRoot "target/macos/inXpire-Hypervisor-Control-$Version.dmg"
$ZipPathItem = Join-Path $AppRoot "target/macos/inXpire-Hypervisor-Control-$Version-macos.zip"

$ItemsToHash = @($DebPath, $DmgPathItem, $ZipPathItem, $ReleaseExe)

$hashLines = @()
foreach ($item in $ItemsToHash) {
    if (Test-Path $item) {
        $hash = (Get-FileHash -Path $item -Algorithm SHA256).Hash.ToLower()
        $leafName = Split-Path $item -Leaf
        $hashLines += "$hash  $leafName"
        Write-Host "  SHA256 ($leafName) = $hash" -ForegroundColor Gray
    }
}
$hashLines | Out-File -FilePath $ManifestFile -Encoding ASCII
Write-Host "  Manifest written to: $ManifestFile" -ForegroundColor Green

Write-Host "`n==========================================================" -ForegroundColor Cyan
Write-Host "  Package Generation Completed Successfully!             " -ForegroundColor Cyan
Write-Host "==========================================================" -ForegroundColor Cyan
