[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)]
    [string]$XtPath,

    [Parameter(Mandatory = $false)]
    [string]$SchemaCatalogPath
)

$ErrorActionPreference = "Stop"

function Find-SchemaCatalog {
    param([string]$RequestedPath)

    if ($RequestedPath) {
        $resolved = (Resolve-Path -LiteralPath $RequestedPath).Path
        if ([IO.Path]::GetFileName($resolved) -ine "sch_100040.sch_txt") {
            throw "This fixture requires sch_100040.sch_txt; the supplied file is '$resolved'."
        }
        return $resolved
    }

    $programFiles86 = [Environment]::GetEnvironmentVariable("ProgramFiles(x86)")
    $roots = @(
        (Join-Path $env:ProgramFiles "SOLIDWORKS Corp"),
        (Join-Path $env:ProgramFiles "Dassault Systemes")
    )
    if ($programFiles86) {
        $roots += Join-Path $programFiles86 "SOLIDWORKS Corp"
    }
    $roots = @($roots | Where-Object { Test-Path -LiteralPath $_ })

    if ($roots.Count -eq 0) {
        return $null
    }

    $matches = @(
        Get-ChildItem -Path $roots -Filter "sch_100040.sch_txt" -File -Recurse -ErrorAction SilentlyContinue |
            Select-Object -ExpandProperty FullName -Unique
    )
    if ($matches.Count -eq 0) {
        return $null
    }
    if ($matches.Count -gt 1) {
        $matches | ForEach-Object { Write-Host $_ }
        throw "More than one matching schema catalog was found. Select the catalog matching the installed Parasolid/SOLIDWORKS version with -SchemaCatalogPath."
    }
    return $matches[0]
}

$xt = (Resolve-Path -LiteralPath $XtPath).Path
if ([IO.Path]::GetExtension($xt) -ine ".x_t") {
    throw "This probe expects an X_T text transmit file: $xt"
}
$schema = Find-SchemaCatalog -RequestedPath $SchemaCatalogPath

if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
    throw "Cargo was not found. Install the Rust toolchain required by SolidCraft 0.53.0 (Rust 1.95) and retry."
}

$repoRoot = Split-Path -Parent $PSScriptRoot
$oldXt = $env:SOLIDCRAFT_PARASOLID_XT
$oldSchema = $env:SOLIDCRAFT_PARASOLID_SCHEMA

try {
    $env:SOLIDCRAFT_PARASOLID_XT = $xt
    Push-Location $repoRoot
    try {
        Write-Host "X_T fixture: $xt"
        if ($schema) {
            $env:SOLIDCRAFT_PARASOLID_SCHEMA = $schema
            Write-Host "Schema catalog: $schema"
            Write-Host "Running the schema-catalog source-B-rep gate..."
            cargo test -p solidcraft-io --lib parasolid::tests::real_xt_fixture_maps_auditable_source_brep -- --ignored --nocapture
        }
        else {
            Remove-Item Env:SOLIDCRAFT_PARASOLID_SCHEMA -ErrorAction SilentlyContinue
            Write-Warning "sch_100040.sch_txt was not found. Using the EXPERIMENTAL V10/13006 fallback; it is not release-qualified."
            cargo test -p solidcraft-io --lib parasolid::tests::real_xt_fixture_uses_experimental_v10_100040_profile -- --ignored --nocapture
        }
        if ($LASTEXITCODE -ne 0) {
            throw "Parasolid preflight test failed (cargo exit code $LASTEXITCODE)."
        }
    }
    finally {
        Pop-Location
    }
}
finally {
    $env:SOLIDCRAFT_PARASOLID_XT = $oldXt
    $env:SOLIDCRAFT_PARASOLID_SCHEMA = $oldSchema
}
