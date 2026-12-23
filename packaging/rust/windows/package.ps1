param([string]$Version = "")

$ErrorActionPreference = "Stop"
$Root = (Resolve-Path (Join-Path $PSScriptRoot "../../..")).Path
Set-Location $Root

if (-not $Version) {
  $match = Select-String -Path "crates/open-pencil-app/Cargo.toml" -Pattern '^version = "(.+)"$' | Select-Object -First 1
  if (-not $match) { throw "Cannot read the open-pencil-app version from crates/open-pencil-app/Cargo.toml" }
  $Version = $match.Matches[0].Groups[1].Value
}

$Desktop = Join-Path $Root "target/release/open-pencil-desktop.exe"
$Cli = Join-Path $Root "target/release/open-pencil.exe"
$IconDir = Join-Path $Root "desktop/icons"
foreach ($path in @($Desktop, $Cli, (Join-Path $IconDir "icon.ico"))) {
  if (-not (Test-Path $path)) {
    throw "Missing $path; build the release binaries and run bun run generate:icons --target desktop first."
  }
}

$Arch = if ($env:PROCESSOR_ARCHITECTURE -eq "ARM64") { "arm64" } else { "x64" }
$Name = "OpenPencil-$Version-windows-$Arch"
$OutDir = Join-Path $Root "target/package"
$Stage = Join-Path $OutDir $Name
$Zip = Join-Path $OutDir "$Name.zip"

New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
if (Test-Path $Stage) { Remove-Item -Recurse -Force $Stage }
New-Item -ItemType Directory -Force -Path $Stage | Out-Null

Copy-Item $Desktop $Stage
Copy-Item $Cli $Stage
Copy-Item (Join-Path $IconDir "icon.ico") $Stage
Copy-Item (Join-Path $Root "LICENSE") $Stage
Copy-Item (Join-Path $Root "LICENSES") (Join-Path $Stage "LICENSES") -Recurse
Copy-Item (Join-Path $Root "crates/open-pencil-app/docs/user-guide.md") $Stage

if (Test-Path $Zip) { Remove-Item -Force $Zip }
Compress-Archive -Path (Join-Path $Stage "*") -DestinationPath $Zip
Write-Output "Wrote $Zip"
