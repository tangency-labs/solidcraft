<#
.SYNOPSIS
  Build and package SolidCraft for Windows.

.DESCRIPTION
  Produces, in $env:DIST (default: dist/release):
    solidcraft-<version>-windows-<arch>.msi            installer (WiX v5): all users, or just for me
    solidcraft-<version>-windows-<arch>-portable.zip   solidcraft.exe + solidcraft-cli.exe + licences
    solidcraft-cli-<version>-windows-<arch>.zip        the real CLI alone (the CLI-only download the
                                                       Python client fetches)
    solidcraft-<version>-windows-policy-templates.zip  solidcraft.admx + en-US/solidcraft.adml for
                                                       Intune and Group Policy (x64 job only; the
                                                       templates are the same for every arch)

  The binaries link the C runtime statically (+crt-static), so nothing else needs installing.
  The MSI and the portable zip hold one engine: their solidcraft-cli.exe is a small launcher that
  starts `solidcraft.exe --cli` (apps/solidcraft-cli/src/bundle_stub.rs), as on macOS and Linux.
  solidcraft.exe delay-loads opengl32.dll, so that also runs on Server Core, which has none.
  The icon comes from $env:SOLIDCRAFT_ICONS (solidcraft.ico, made by `solidcraft-cli icon`), or
  is drawn by the CLI just built when this machine can run it.

  Signing happens outside this script (the release workflow sends files to SignPath), so the work
  can be split in two phases with signing in between:
    -Phase stage     build, check, and copy the .exe files to the staging folder, then stop
    -Phase package   make the MSI and portable zip from the staging folder as it is
                     now (holding the signed .exe files), without building again
  -Phase all (the default) does both, unsigned, as before.

  Needs: Rust (MSVC toolchain + the target) and WiX v5:
    dotnet tool install --global wix --version 5.0.2
    wix extension add -g WixToolset.UI.wixext/5.0.2 WixToolset.Util.wixext/5.0.2

  Adapted from PhotoCraft's packaging (storytold/photocraft, Apache-2.0; see ATTRIBUTION.md).

.EXAMPLE
  pwsh packaging/windows/package.ps1 -Arch x64
  pwsh packaging/windows/package.ps1 -Arch arm64     # cross-compiled; needs the MSVC ARM64 build tools
  pwsh packaging/windows/package.ps1 -Arch x64 -Phase stage     # then sign target/windows-package/x64/*.exe
  pwsh packaging/windows/package.ps1 -Arch x64 -Phase package
#>
param(
  [ValidateSet('x64', 'x86', 'arm64')] [string] $Arch = 'x64',
  [switch] $SkipBuild,
  [ValidateSet('all', 'stage', 'package')] [string] $Phase = 'all',
  # Only the portable zip (solidcraft.exe + the CLI): no MSI. For test builds.
  [switch] $PortableOnly
)
$ErrorActionPreference = 'Stop'
$Root = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path

function Invoke-Native([string] $What, [scriptblock] $Block) {
  Write-Output "==> $What"
  & $Block
  if ($LASTEXITCODE -ne 0) { throw "$What failed with exit code $LASTEXITCODE" }
}

# The version lives in one place: [workspace.package] version in the root Cargo.toml.
$Version = $env:SOLIDCRAFT_VERSION
if (-not $Version) {
  $inPkg = $false
  foreach ($line in Get-Content (Join-Path $Root 'Cargo.toml')) {
    if ($line -match '^\s*\[') { $inPkg = ($line.Trim() -eq '[workspace.package]'); continue }
    if ($inPkg -and $line -match '^\s*version\s*=\s*"([^"]+)"') { $Version = $Matches[1]; break }
  }
}
if (-not $Version) { throw 'could not read [workspace.package] version from Cargo.toml' }
# MSI ProductVersion is numeric (major.minor.build); pre-release tags are dropped there.
$MsiVersion = ($Version -split '-')[0]
# The same, each part zero-padded, so the installer can compare versions as strings.
$SortableVersion = (($MsiVersion -split '\.') | ForEach-Object { $_.PadLeft(5, '0') }) -join '.'

$Target = switch ($Arch) { 'x64' { 'x86_64-pc-windows-msvc' } 'x86' { 'i686-pc-windows-msvc' } 'arm64' { 'aarch64-pc-windows-msvc' } }
$Dist = if ($env:DIST) { $env:DIST } else { Join-Path $Root 'dist\release' }
$TargetDir = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $Root 'target' }
New-Item -ItemType Directory -Force -Path $Dist | Out-Null

Write-Output "SolidCraft $Version for Windows $Arch ($Target)"

if (-not $SkipBuild -and $Phase -ne 'package') {
  # Static CRT: no VC++ redistributable needed. Scoped to the target so host build scripts and
  # proc-macros are unaffected. One optimisation step is off, as in packaging/env.sh.
  $flagVar = 'CARGO_TARGET_' + ($Target.ToUpper() -replace '-', '_') + '_RUSTFLAGS'
  [Environment]::SetEnvironmentVariable($flagVar, '-C target-feature=+crt-static -C no-vectorize-slp')
  # One invocation for the app, the real CLI and its launcher (solidcraft-cli-bundle). Cargo unifies
  # features per invocation, so the app's eframe turns on wgpu's GL backend in the CLI too; both
  # delay-load opengl32.dll (their build.rs), which the import check below holds them to. Building
  # the CLI in a second invocation without the app compiled most of the workspace again: 20 of the
  # x64 release job's 53 minutes (0.59).
  Invoke-Native "cargo build app, CLI and launcher ($Target)" { cargo build --release --locked -p solidcraft -p solidcraft-cli --bins --target $Target }
}
$Bin = Join-Path $TargetDir "$Target\release"
$Stage = Join-Path $TargetDir "windows-package\$Arch"
# The staging folder: what gets signed and packed. solidcraft-cli.exe there is the launcher; the
# real CLI waits as solidcraft-cli-full.exe for its own zip. -Phase package finds it as it is (by
# then signed); the checks below always read the staged files.
if ($Phase -ne 'package') {
  Remove-Item -Recurse -Force $Stage -ErrorAction SilentlyContinue
  New-Item -ItemType Directory -Force -Path $Stage | Out-Null
  Copy-Item (Join-Path $Bin 'solidcraft.exe') $Stage
  Copy-Item (Join-Path $Bin 'solidcraft-cli-bundle.exe') (Join-Path $Stage 'solidcraft-cli.exe')
  Copy-Item (Join-Path $Bin 'solidcraft-cli.exe') (Join-Path $Stage 'solidcraft-cli-full.exe')
  foreach ($f in 'LICENSE-MIT', 'LICENSE-APACHE', 'NOTICE', 'THIRD-PARTY-LICENSES.txt') { Copy-Item (Join-Path $Root $f) $Stage }
  # The file types' document icons (solidcraft.wxs installs them in the icons folder).
  New-Item -ItemType Directory -Force -Path (Join-Path $Stage 'icons') | Out-Null
  foreach ($kind in 'part', 'assembly', 'drawing', 'drawing-template') {
    Copy-Item (Join-Path $Root "assets/icons/documents/windows/exports/$kind.ico") (Join-Path $Stage 'icons')
  }
}
$CheckDir = $Stage

# Check both binaries' PE headers: Machine must match -Arch; Subsystem 2 = GUI (the app opens no
# console window), 3 = console (the CLI's output reaches the terminal).
function Get-PeHeader([string] $Path) {
  $bytes = [System.IO.File]::ReadAllBytes($Path)
  $pe = [BitConverter]::ToInt32($bytes, 0x3C)
  return @{ Machine = [BitConverter]::ToUInt16($bytes, $pe + 4); Subsystem = [BitConverter]::ToUInt16($bytes, $pe + 0x5C) }
}
$Machine = switch ($Arch) { 'x64' { 0x8664 } 'x86' { 0x14C } 'arm64' { 0xAA64 } }
foreach ($check in @(@('solidcraft.exe', 2), @('solidcraft-cli.exe', 3), @('solidcraft-cli-full.exe', 3))) {
  $h = Get-PeHeader (Join-Path $CheckDir $check[0])
  if ($h.Machine -ne $Machine) { throw "$($check[0]) is for machine 0x$('{0:X}' -f $h.Machine), expected 0x$('{0:X}' -f $Machine) ($Arch)" }
  if ($h.Subsystem -ne $check[1]) { throw "$($check[0]) has PE subsystem $($h.Subsystem), expected $($check[1])" }
  Write-Output "ok $($check[0]): $Arch, PE subsystem $($h.Subsystem)"
}
& (Join-Path $PSScriptRoot 'check-icon.ps1') -Path (Join-Path $CheckDir 'solidcraft.exe')

# Nothing that runs the CLI may import opengl32.dll at load time: Windows Server Core has none, and
# the loader then refuses to start the program at all (0xC0000135, no output; #14971). The app and
# the real CLI delay-load it (apps/solidcraft/build.rs, apps/solidcraft-cli/build.rs), so it loads
# only when a window draws with OpenGL, and the launcher starts the app as the CLI.
function Get-DllImports([string] $Path) {
  # Load-time imports only: the listing stops where the delay-loaded ones begin.
  $objdump = Get-Command llvm-objdump -ErrorAction SilentlyContinue
  if ($objdump) {
    $lines = & $objdump.Source -p $Path
    # "Delay Import Table(s)", not the header's "Delay Import Directory" data-directory line.
    $cut = @($lines | Select-String 'Delay Import Table' | Select-Object -First 1)
    if ($cut.Count -gt 0) { $lines = $lines[0..($cut[0].LineNumber - 2)] }
    return $lines | Select-String '^\s*DLL Name:\s*(\S+)' | ForEach-Object { $_.Matches[0].Groups[1].Value }
  }
  $vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
  $vs = if (Test-Path $vswhere) { & $vswhere -latest -products * -property installationPath }
  $dumpbin = if ($vs) { Get-ChildItem (Join-Path $vs 'VC\Tools\MSVC\*\bin\Hostx64\x64\dumpbin.exe') -ErrorAction SilentlyContinue | Select-Object -Last 1 }
  if (-not $dumpbin) { throw 'cannot check the CLI imports: neither llvm-objdump nor dumpbin was found' }
  $lines = & $dumpbin.FullName /nologo /dependents $Path
  $cut = @($lines | Select-String -SimpleMatch 'delay load dependencies' | Select-Object -First 1)
  if ($cut.Count -gt 0) { $lines = $lines[0..($cut[0].LineNumber - 2)] }
  return $lines | Select-String '^\s+(\S+\.dll)\s*$' | ForEach-Object { $_.Matches[0].Groups[1].Value }
}
foreach ($exe in 'solidcraft.exe', 'solidcraft-cli.exe', 'solidcraft-cli-full.exe') {
  $imports = @(Get-DllImports (Join-Path $CheckDir $exe))
  if ($imports.Count -eq 0) { throw "could not read the DLL imports of $exe" }
  if ($imports -contains 'opengl32.dll') {
    throw "$exe imports opengl32.dll at load time, so it will not start on Windows Server Core (0xC0000135). The app and the CLI must keep /DELAYLOAD:opengl32.dll (apps/solidcraft/build.rs, apps/solidcraft-cli/build.rs)."
  }
  Write-Output "ok ${exe}: no load-time opengl32.dll import ($($imports.Count) DLLs)"
}
& (Join-Path $PSScriptRoot 'check-shortcuts.ps1') -Path (Join-Path $Root 'assets/platforms/windows/solidcraft.wxs')
if ($Phase -eq 'stage') {
  Write-Output "staged for signing: $Stage"
  exit 0
}

$Icon = if ($env:SOLIDCRAFT_ICONS) { Join-Path $env:SOLIDCRAFT_ICONS 'solidcraft.ico' } else { Join-Path $Root 'assets/icons/app/windows/exports/solidcraft.ico' }
if (-not (Test-Path $Icon)) { throw "Missing package icon: $Icon" }

# ---- MSI ---------------------------------------------------------------------------------------
$Msi = Join-Path $Dist "solidcraft-$Version-windows-$Arch.msi"
if (-not $PortableOnly) {
Invoke-Native 'wix build' {
  wix build (Join-Path $Root 'assets/platforms/windows/solidcraft.wxs') -arch $Arch `
    -ext WixToolset.UI.wixext -ext WixToolset.Util.wixext `
    -culture en-US -loc (Join-Path $Root 'assets/platforms/windows/solidcraft.en-us.wxl') `
    -d "Version=$MsiVersion" -d "DisplayVersion=$Version" -d "SortableVersion=$SortableVersion" -d "BinDir=$Stage" -d "IconPath=$Icon" `
    -o $Msi
}
Invoke-Native 'MSI shortcut icon validation (ICE50)' {
  wix msi validate $Msi -ice ICE50 -intermediateFolder (Join-Path $Stage 'msi-validation')
}
# wix writes its debug symbols (.wixpdb) next to the MSI; keep them out of the release assets.
Remove-Item -Force -ErrorAction SilentlyContinue ([IO.Path]::ChangeExtension($Msi, '.wixpdb'))
}

# ---- portable zip ------------------------------------------------------------------------------
$Portable = Join-Path $TargetDir "windows-package\solidcraft-$Version-windows-$Arch-portable"
Remove-Item -Recurse -Force $Portable -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force -Path $Portable | Out-Null
Copy-Item (Join-Path $Stage 'solidcraft.exe'), (Join-Path $Stage 'solidcraft-cli.exe') $Portable
foreach ($f in 'README.md', 'LICENSE-MIT', 'LICENSE-APACHE', 'NOTICE', 'THIRD-PARTY-LICENSES.txt') { Copy-Item (Join-Path $Root $f) $Portable }
$Zip = Join-Path $Dist "solidcraft-$Version-windows-$Arch-portable.zip"
Remove-Item -Force $Zip -ErrorAction SilentlyContinue
Compress-Archive -Path $Portable -DestinationPath $Zip

# ---- the real CLI alone (the CLI-only download) -------------------------------------------------
# The Python client downloads it (packaging/python/wheels.sh copies it); it starts on Server Core
# without the app. Same layout as the other platforms' CLI archives: one folder, the CLI as
# solidcraft-cli.exe, the licences.
$CliName = "solidcraft-cli-$Version-windows-$Arch"
$CliDir = Join-Path $TargetDir "windows-package\$CliName"
Remove-Item -Recurse -Force $CliDir -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force -Path $CliDir | Out-Null
Copy-Item (Join-Path $Stage 'solidcraft-cli-full.exe') (Join-Path $CliDir 'solidcraft-cli.exe')
foreach ($f in 'LICENSE-MIT', 'LICENSE-APACHE', 'NOTICE', 'THIRD-PARTY-LICENSES.txt') { Copy-Item (Join-Path $Root $f) $CliDir }
$CliZip = Join-Path $Dist "$CliName.zip"
Remove-Item -Force $CliZip -ErrorAction SilentlyContinue
Compress-Archive -Path $CliDir -DestinationPath $CliZip

# ---- debug symbols (separate asset) ------------------------------------------------------------
# solidcraft.pdb (profile.release debug = "line-tables-only") maps crash offsets to file and line.
# It is not in the MSI or the portable zip, so those downloads stay small.
$Outputs = @()
if (-not $PortableOnly) {
  $Pdb = Join-Path $Bin 'solidcraft.pdb'
  if (-not (Test-Path $Pdb)) { throw "Missing debug symbols: $Pdb" }
  $PdbZip = Join-Path $Dist "solidcraft-$Version-windows-$Arch.pdb.zip"
  Remove-Item -Force $PdbZip -ErrorAction SilentlyContinue
  # Not Compress-Archive: it holds the packed file's contents in memory and fails from 2 GiB on
  # ("Stream was too long"). This copies from disk to disk.
  Add-Type -AssemblyName System.IO.Compression, System.IO.Compression.FileSystem
  $PdbArchive = [IO.Compression.ZipFile]::Open($PdbZip, 'Create')
  try { $null = [IO.Compression.ZipFileExtensions]::CreateEntryFromFile($PdbArchive, $Pdb, 'solidcraft.pdb', 'Optimal') }
  finally { $PdbArchive.Dispose() }
  $Outputs += $PdbZip
}

# No raw SolidCraft-<version>-windows-x64.exe since 0.58: standalone .exe installs update from the
# portable zip's solidcraft.exe (docs/releasing.md).
$Outputs += if ($PortableOnly) { @($Zip, $CliZip) } else { @($Msi, $Zip, $CliZip) }

# ---- administrative templates (x64) ------------------------------------------------------------
# packaging/windows/policies as it is: the .admx at the top and en-US\solidcraft.adml, the layout
# PolicyDefinitions uses, so an admin copies the zip's contents in or uploads both files to Intune.
if ($Arch -eq 'x64' -and -not $PortableOnly) {
  $Policies = Join-Path $Root 'packaging\windows\policies'
  $Templates = Join-Path $Dist "solidcraft-$Version-windows-policy-templates.zip"
  Remove-Item -Force $Templates -ErrorAction SilentlyContinue
  # Entries written one by one with '/' in their names: Compress-Archive in Windows PowerShell 5.1
  # (Archive module before 1.2.3) stores 'en-US\solidcraft.adml', which other unzip tools take as
  # one file name with a backslash in it.
  $Names = 'solidcraft.admx', 'en-US/solidcraft.adml'
  Add-Type -AssemblyName System.IO.Compression, System.IO.Compression.FileSystem
  $zip = [IO.Compression.ZipFile]::Open($Templates, 'Create')
  try {
    foreach ($name in $Names) { $null = [IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, (Join-Path $Policies $name), $name) }
  } finally { $zip.Dispose() }
  $zip = [IO.Compression.ZipFile]::OpenRead($Templates)
  try { $entries = @($zip.Entries | ForEach-Object { $_.FullName }) }
  finally { $zip.Dispose() }
  if (($entries -join '|') -cne ($Names -join '|')) { throw "$Templates holds $($entries -join ', '), expected $($Names -join ', ')" }
  Write-Output "ok $(Split-Path -Leaf $Templates): $($entries -join ', ')"
  $Outputs += $Templates
}

# The CLI runs where the machine can run its build: an x64 machine runs x64 and x86, an Arm64 one
# (Windows 11's emulation) all three. A machine whose architecture can't be read fails the job
# rather than skip the check (#22444).
$HostArch = "$([System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture)".ToLowerInvariant()
if (-not $HostArch) { $HostArch = "$env:PROCESSOR_ARCHITECTURE".ToLowerInvariant() -replace '^amd64$', 'x64' }
$CanRun = switch ($HostArch) {
  'arm64' { $true }
  'x64' { $Arch -ne 'arm64' }
  'x86' { $Arch -eq 'x86' }
  default { throw "cannot tell this machine's architecture ('$HostArch'), so cannot decide whether to run solidcraft-cli --version" }
}

if ($CanRun) {
  # The launcher (it starts solidcraft.exe --cli) and the real CLI.
  Invoke-Native 'solidcraft-cli --version' { & (Join-Path $Stage 'solidcraft-cli.exe') --version }
  Invoke-Native 'solidcraft-cli --version (the real CLI)' { & (Join-Path $Stage 'solidcraft-cli-full.exe') --version }
} else {
  Write-Output "skipping solidcraft-cli --version: an $Arch build doesn't run on this $HostArch machine"
}
Get-Item $Outputs | Format-Table Name, Length
