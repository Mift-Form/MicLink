# Builds MicLink-Setup-<version>.exe. Needs: Rust, Inno Setup 6 (winget install JRSoftware.InnoSetup).
param([string]$Version = "")
$ErrorActionPreference = "Stop"
if ($Version) { $env:MICLINK_VERSION = $Version }
$here = $PSScriptRoot; $root = Split-Path $here
$vendor = Join-Path $here "vendor"; New-Item -ItemType Directory -Force $vendor | Out-Null

# Third-party packages, pinned by version and SHA-256 (verify again when bumping versions).
$pkgs = @(
  @{ file = "USBip-0.9.8.1-x64.exe"; url = "https://github.com/vadimgrn/usbip-win2/releases/download/v.0.9.8.1/USBip-0.9.8.1-x64.exe"; sha = "38cad6d4432b52d5bb9409d9ad03b72fdffc4ada4cd3a48fbeca1a2752a8518a"; signed = $true },
  @{ file = "virtualcables-v2.1.0-windows-x64.zip"; url = "https://github.com/Tom56785/virtual-cables/releases/download/v2.1.0/virtualcables-v2.1.0-windows-x64.zip"; sha = "8a94bf9d66287e2cbc1d569b188d40c05690491b0dee8e9b005c91a51905efa1"; signed = $false }
)
foreach ($p in $pkgs) {
  $f = Join-Path $vendor $p.file
  if (-not (Test-Path $f)) { Write-Host "downloading $($p.file)"; Invoke-WebRequest $p.url -OutFile $f }
  $h = (Get-FileHash $f -Algorithm SHA256).Hash.ToLower()
  if ($h -ne $p.sha) { throw "SHA-256 mismatch for $($p.file): $h" }
  if ($p.signed) { $s = Get-AuthenticodeSignature $f; if ($s.Status -ne "Valid") { throw "bad signature on $($p.file): $($s.Status)" } }
}
$vcDir = Join-Path $vendor "vc_extract"
if (-not (Test-Path $vcDir)) { Expand-Archive (Join-Path $vendor $pkgs[1].file) $vcDir }

# the folder of whoever builds this (and with it their user name) stays out of the programs: Rust code, then C code
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { "$env:USERPROFILE\.cargo" }
if ($cargoHome -notmatch ' ') {
  if (-not $env:RUSTFLAGS) { $env:RUSTFLAGS = "--remap-path-prefix=$cargoHome=cargo" }
  # some C code is built through its short 8.3 path
  $short = (New-Object -ComObject Scripting.FileSystemObject).GetFolder($cargoHome).ShortPath
  if (-not $env:CL) { $env:CL = "/d1trimfile:$cargoHome\ /d1trimfile:$short\" }
}
Push-Location $root; cargo build --release -p miclink-app -p miclink-cli; if ($LASTEXITCODE) { throw "cargo failed" }; Pop-Location

$iscc = @("$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe","${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe","$env:ProgramFiles\Inno Setup 6\ISCC.exe") | ? { Test-Path $_ } | select -First 1
if (-not $iscc) { throw "Inno Setup 6 not found" }
$isccArgs = @(); if ($Version) { $isccArgs += "/DAppVersion=$Version" }
& $iscc @isccArgs (Join-Path $here "miclink.iss"); if ($LASTEXITCODE) { throw "ISCC failed" }
Get-Item (Join-Path $here "output\MicLink-Setup-*.exe") | select Name, @{n="MB";e={[math]::Round($_.Length/1MB,1)}}

# portable zip used by the in-app updater (no admin needed to apply it)
$ver = if ($Version) { $Version } else { (Select-String -Path (Join-Path $root "Cargo.toml") -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value }
$zip = Join-Path $here "output\MicLink-portable-$ver-x64.zip"
Remove-Item $zip -ErrorAction SilentlyContinue
Compress-Archive -Path (Join-Path $root "target\release\miclink-app.exe"), (Join-Path $root "target\release\miclink.exe") -DestinationPath $zip
Get-Item $zip | select Name, @{n="MB";e={[math]::Round($_.Length/1MB,1)}}
