<#
.SYNOPSIS
  Authenticode-sign Windows files with SSL.com eSigner (cloud signing) and verify each signature.

.DESCRIPTION
  The release workflow's Windows jobs call this when the ES_CREDENTIAL_ID secret exists
  (docs/releasing.md, "Windows signing"). It downloads SSL.com's CodeSignTool at the pinned version
  below (its SHA-256 is checked before anything runs), signs every file in -Files with the eSigner
  certificate (SHA-256 digest, RFC 3161 timestamp from ts.ssl.com), writes the signed copies to
  -OutDir under the same names, and checks each one with `signtool verify /pa`: the signature must
  be valid, use SHA-256 and carry a timestamp.

  Credentials come from the environment, never from arguments:
    ES_USERNAME, ES_PASSWORD     the SSL.com account that owns the eSigner certificate
    ES_CREDENTIAL_ID             the certificate's eSigner credential ID
    ES_TOTP_SECRET               the eSigner TOTP secret (base64), so no one types a one-time code

  CodeSignTool exits 0 even when it fails, so success is judged from its output and, above all,
  from the signatures the files come back with.

.EXAMPLE
  pwsh packaging/windows/esigner-sign.ps1 -Files target/windows-package/x64/solidcraft.exe -OutDir signed
#>
param(
  [Parameter(Mandatory)] [string[]] $Files,
  [Parameter(Mandatory)] [string] $OutDir,
  # Shown in the MSI's UAC prompt as the program's name.
  [string] $ProgramName = 'SolidCraft'
)
$ErrorActionPreference = 'Stop'

# SSL.com's official release (github.com/SSLcom/CodeSignTool). The Windows zip bundles its own JDK.
# To update: download the new zip, check it against SSL.com's download page, and replace all three.
$ToolVersion = '1.3.2'
$ToolUrl = "https://github.com/SSLcom/CodeSignTool/releases/download/v$ToolVersion/CodeSignTool-v$ToolVersion-windows.zip"
$ToolSha256 = '4afc32e8b7f79bbe1de7e4e7049aaad4e0f754357613b9bbec0e3052f06fd36b'

foreach ($name in 'ES_USERNAME', 'ES_PASSWORD', 'ES_CREDENTIAL_ID', 'ES_TOTP_SECRET') {
  if (-not [Environment]::GetEnvironmentVariable($name)) { throw "$name is not set" }
}

$Temp = if ($env:RUNNER_TEMP) { $env:RUNNER_TEMP } else { [IO.Path]::GetTempPath() }
$Tool = Join-Path $Temp "codesigntool-$ToolVersion"
$Java = Join-Path $Tool 'jdk-11.0.2\bin\java.exe'
$Jar = Join-Path $Tool "jar\code_sign_tool-$ToolVersion.jar"
if (-not (Test-Path $Jar)) {
  $zip = Join-Path $Temp "CodeSignTool-v$ToolVersion-windows.zip"
  Invoke-WebRequest -Uri $ToolUrl -OutFile $zip -UseBasicParsing
  $sha = (Get-FileHash -Algorithm SHA256 $zip).Hash.ToLowerInvariant()
  if ($sha -ne $ToolSha256) { throw "CodeSignTool zip has SHA-256 $sha, expected $ToolSha256" }
  Expand-Archive -Path $zip -DestinationPath $Tool -Force
  if (-not (Test-Path $Jar) -or -not (Test-Path $Java)) { throw "CodeSignTool $ToolVersion is not laid out as expected in $Tool" }
}

# signtool from the newest Windows SDK on the runner.
$SignTool = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\*\x64\signtool.exe" -ErrorAction SilentlyContinue |
  Sort-Object FullName | Select-Object -Last 1
if (-not $SignTool) { throw 'signtool.exe not found (Windows SDK)' }

New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
$OutDir = (Resolve-Path $OutDir).Path

foreach ($file in $Files) {
  $file = (Resolve-Path $file).Path
  $name = Split-Path $file -Leaf
  $signed = Join-Path $OutDir $name
  if (Test-Path $signed) { Remove-Item -Force $signed }

  # The three Windows jobs sign at once with the same TOTP secret, and the service can refuse a
  # one-time code that was just used, so retry after the next 30-second code window.
  $ok = $false
  for ($attempt = 1; $attempt -le 4 -and -not $ok; $attempt++) {
    if ($attempt -gt 1) { Start-Sleep -Seconds (30 + (Get-Random -Maximum 15)) }
    $toolArgs = @(
      '-jar', $Jar, 'sign',
      "-username=$env:ES_USERNAME",
      "-password=$env:ES_PASSWORD",
      "-credential_id=$env:ES_CREDENTIAL_ID",
      "-totp_secret=$env:ES_TOTP_SECRET",
      "-input_file_path=$file",
      "-output_dir_path=$OutDir"
    )
    if ($name -like '*.msi') { $toolArgs += "-program_name=$ProgramName" }
    # CodeSignTool reads conf\code_sign_tool.properties relative to the working directory.
    Push-Location $Tool
    try { $output = (& $Java @toolArgs 2>&1 | Out-String) } finally { Pop-Location }
    $ok = ($output -notmatch '(?m)^\s*Error') -and (Test-Path $signed)
    if (-not $ok) { Write-Warning "eSigner attempt $attempt for $name failed: $($output.Trim())" }
  }
  if (-not $ok) { throw "eSigner could not sign $name" }

  # The check that counts: a valid signature chaining to a trusted root (/pa: the default
  # Authenticode policy), a SHA-256 file digest, and an RFC 3161 timestamp.
  $verify = (& $SignTool.FullName verify /pa /all /v $signed 2>&1 | Out-String)
  if ($LASTEXITCODE -ne 0) { throw "signtool verify failed for ${name}:`n$verify" }
  if ($verify -notmatch 'Hash of file \(sha256\)') { throw "$name is not signed with a SHA-256 digest:`n$verify" }
  if ($verify -notmatch 'The signature is timestamped') { throw "$name carries no timestamp:`n$verify" }
  $sig = Get-AuthenticodeSignature $signed
  if ($sig.Status -ne 'Valid' -or -not $sig.TimeStamperCertificate) { throw "$name signature status: $($sig.Status)" }
  Write-Output "$name signed by $($sig.SignerCertificate.Subject), timestamped by $($sig.TimeStamperCertificate.Subject)"
}

exit 0
