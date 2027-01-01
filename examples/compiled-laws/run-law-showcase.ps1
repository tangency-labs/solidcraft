[CmdletBinding()]
param(
    [ValidateSet("Headless", "Live", "Prepare", "Pair")]
    [string]$Mode = "Headless",
    [string]$OutputDirectory,
    [string]$Case,
    [string]$BinaryDirectory,
    [string]$Python = "py"
)

$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '../..')).Path
if (-not $OutputDirectory) {
    $OutputDirectory = Join-Path (Split-Path $root) ("law-showcase-" + (Get-Date -Format 'yyyyMMdd-HHmmss-fff'))
}
$parameters = @('-B', (Join-Path $PSScriptRoot 'showcase.py'), $OutputDirectory)
if ($Case) { $parameters += @('--case', $Case) }
if ($Mode -eq 'Prepare') {
    $parameters += '--prepare-only'
} else {
    if (-not $BinaryDirectory) {
        $target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $root 'target' }
        $BinaryDirectory = Join-Path $target 'debug'
    }
    $cli = (Resolve-Path -LiteralPath (Join-Path $BinaryDirectory 'solidcraft-cli.exe')).Path
    $parameters += @('--cli', $cli)
    if ($Mode -eq 'Pair') { $parameters += '--pair' }
    if ($Mode -eq 'Live') {
        $desktop = (Resolve-Path -LiteralPath (Join-Path $BinaryDirectory 'solidcraft.exe')).Path
        $parameters = @('-i') + $parameters + @('--desktop', $desktop)
    }
}
& $Python @parameters
if ($LASTEXITCODE -ne 0) { throw "Law showcase failed with exit code $LASTEXITCODE" }
