<#
.SYNOPSIS
  Build, self-test and package RockyPet for Windows: RockyPet.exe, RockyPet-Setup.exe,
  SHA256 files and (for a tag) the filled winget manifest. Used by CI and the release
  workflow; runs the same on a Windows dev machine with Rust and Inno Setup 6.

.DESCRIPTION
  1. cargo build --release -p rocky-pet --target x86_64-pc-windows-msvc, static CRT
     (no VC++ redistributable needed on the user's machine). With -Tag the exe knows that
     it is that release; without, it is a developer build that never updates itself.
  2. RockyPet.exe --selftest: every Win32 subsystem the app uses, plus the core, in one
     run; a non-zero exit fails the build.
  3. iscc installer\RockyPet.iss -> RockyPet-Setup.exe.
  4. Installer smoke test: silent per-user install with the startup task, check the
     files, the Start menu shortcut, the HKCU Run value and `--version`, then a silent
     uninstall that must remove all three. Skipped with -SkipInstallerTest.
  5. <file>.sha256 next to each binary (sha256sum format), and with -Tag the winget
     manifest installer\winget\AnujCtrl.RockyPet.yaml filled for that release.

.EXAMPLE
  pwsh installer/build.ps1
.EXAMPLE
  pwsh installer/build.ps1 -OutDir dist -Tag v0.2.0
#>
[CmdletBinding()]
param(
  # Where the binaries, checksums and reports go (relative to the repository root).
  [string] $OutDir = 'dist',
  # Release tag (v<version>). Must match the crate version; becomes the version the exe
  # reports and compares with newer releases, and fills the winget manifest.
  [string] $Tag = '',
  # Skip the silent install / uninstall round trip.
  [switch] $SkipInstallerTest
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$Target = 'x86_64-pc-windows-msvc'
$Repo = if ($env:GITHUB_REPOSITORY) { $env:GITHUB_REPOSITORY } else { 'AnujCtrl/rocky-pet' }
$Root = Split-Path -Parent $PSScriptRoot
Set-Location -LiteralPath $Root
$Out = Join-Path $Root $OutDir
New-Item -ItemType Directory -Force -Path $Out | Out-Null

function Write-Step([string] $Message) {
  Write-Host ''
  Write-Host "==> $Message" -ForegroundColor Cyan
}

# Run a native command; throw on a non-zero exit code.
function Invoke-Checked([string] $Exe, [string[]] $Arguments) {
  & $Exe @Arguments
  if ($LASTEXITCODE -ne 0) { throw "$Exe $($Arguments -join ' ') exited with $LASTEXITCODE" }
}

function Add-Summary([string] $Markdown) {
  if ($env:GITHUB_STEP_SUMMARY) { Add-Content -LiteralPath $env:GITHUB_STEP_SUMMARY -Value $Markdown }
}

# The crate version (workspace.package.version).
function Get-CrateVersion {
  $json = & cargo metadata --no-deps --format-version 1 --locked
  if ($LASTEXITCODE -ne 0) { throw "cargo metadata exited with $LASTEXITCODE" }
  # -AsHashtable: feature maps may hold keys that differ only in case.
  $meta = ($json -join "`n") | ConvertFrom-Json -AsHashtable
  $pkg = $meta['packages'] | Where-Object { $_['name'] -eq 'rocky-pet' } | Select-Object -First 1
  if (-not $pkg) { throw 'rocky-pet is not in the workspace' }
  return [string] $pkg['version']
}

# v1.2.3 or v1.2.3-rc.1 for crate version 1.2.3; anything else is a mistake.
function Resolve-Version([string] $CrateVersion, [string] $ReleaseTag) {
  if (-not $ReleaseTag) { return $CrateVersion }
  if ($ReleaseTag -notmatch '^v[0-9][0-9A-Za-z.+-]*$') { throw "'$ReleaseTag' is not a release tag (v<version>)" }
  $tagVersion = $ReleaseTag.Substring(1)
  if ($tagVersion -ne $CrateVersion -and -not $tagVersion.StartsWith("$CrateVersion-")) {
    throw "Tag $ReleaseTag does not match the crate version $CrateVersion (Cargo.toml [workspace.package] version)."
  }
  return $tagVersion
}

function Find-Iscc {
  $cmd = Get-Command iscc.exe -ErrorAction SilentlyContinue
  if ($cmd) { return $cmd.Source }
  foreach ($dir in @(${env:ProgramFiles(x86)}, $env:ProgramFiles, (Join-Path $env:LOCALAPPDATA 'Programs'))) {
    if (-not $dir) { continue }
    $hit = Get-Item -Path (Join-Path $dir 'Inno Setup*\ISCC.exe') -ErrorAction SilentlyContinue |
      Sort-Object FullName -Descending | Select-Object -First 1
    if ($hit) { return $hit.FullName }
  }
  return $null
}

function Write-Sha256([string] $Path) {
  $name = Split-Path -Leaf $Path
  $hash = (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
  # sha256sum format, LF, no BOM: `sha256sum -c RockyPet.exe.sha256` works.
  [System.IO.File]::WriteAllText("$Path.sha256", "$hash  $name`n")
  return $hash
}

function Write-WingetManifest([string] $Version, [string] $ReleaseTag, [string] $SetupSha256) {
  $template = Join-Path $Root 'installer/winget/AnujCtrl.RockyPet.yaml'
  $url = "https://github.com/$Repo/releases/download/$ReleaseTag/RockyPet-Setup.exe"
  $text = [System.IO.File]::ReadAllText($template)
  # [^\r\n]* rather than .*: a Windows checkout has CRLF line ends, keep them intact.
  $fields = [ordered]@{
    '(?m)^PackageVersion: [^\r\n]*'         = "PackageVersion: $Version"
    '(?m)^([ \t]+)InstallerUrl: [^\r\n]*'    = "`${1}InstallerUrl: $url"
    '(?m)^([ \t]+)InstallerSha256: [^\r\n]*' = "`${1}InstallerSha256: $($SetupSha256.ToUpperInvariant())"
  }
  foreach ($pattern in $fields.Keys) {
    if (([regex]::Matches($text, $pattern)).Count -ne 1) { throw "winget template: expected one match for $pattern" }
    $text = [regex]::Replace($text, $pattern, $fields[$pattern])
  }
  $dest = Join-Path $Out 'AnujCtrl.RockyPet.yaml'
  [System.IO.File]::WriteAllText($dest, $text)
  return $dest
}

function Wait-Until([scriptblock] $Condition, [int] $Seconds, [string] $What) {
  $deadline = (Get-Date).AddSeconds($Seconds)
  while (-not (& $Condition)) {
    if ((Get-Date) -gt $deadline) { throw "Timed out after $Seconds s waiting for: $What" }
    Start-Sleep -Milliseconds 500
  }
}

# HKCU\...\Run\RockyPet (what autostart.rs and the installer's startup task write), or $null.
function Get-RunValue {
  $key = Get-Item -LiteralPath 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run' -ErrorAction SilentlyContinue
  if (-not $key) { return $null }
  return $key.GetValue('RockyPet', $null)
}

# What RockyPet.exe --version prints has to be exact: the updater of the version before asks
# a downloaded exe the same question and rejects any other answer.
function Assert-Identity([string] $Exe, [string] $Identity) {
  $reported = (& $Exe --version | Out-String).Trim()
  if ($LASTEXITCODE -ne 0 -or $reported -ne "RockyPet $Identity") {
    throw "$Exe --version printed '$reported' (exit $LASTEXITCODE), expected 'RockyPet $Identity'"
  }
  return $reported
}

function Test-Installer([string] $Setup, [string] $Identity) {
  $installDir = Join-Path $env:LOCALAPPDATA 'Programs\RockyPet'
  $installed = Join-Path $installDir 'RockyPet.exe'
  $shortcut = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs\Rocky Pet.lnk'
  $log = Join-Path $Out 'install.log'

  $p = Start-Process -FilePath $Setup -Wait -PassThru -ArgumentList @(
    '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', '/TASKS=startup', "/LOG=`"$log`"")
  if ($p.ExitCode -ne 0) {
    Get-Content -LiteralPath $log -ErrorAction SilentlyContinue | Out-Host
    throw "RockyPet-Setup.exe exited with $($p.ExitCode)"
  }
  if (-not (Test-Path -LiteralPath $installed)) { throw "not installed: $installed" }
  if (-not (Test-Path -LiteralPath $shortcut)) { throw "no Start menu shortcut: $shortcut" }
  $expected = "`"$installed`" --autostart"
  $actual = Get-RunValue
  if ($actual -ne $expected) { throw "HKCU Run\RockyPet is '$actual', expected '$expected'" }
  $reported = Assert-Identity $installed $Identity
  Write-Host "installed: $installed ($reported), Run = $actual"

  # What a waiting update leaves next to the exe has to go with it.
  $updateDir = "$installed.update"
  New-Item -ItemType Directory -Force -Path $updateDir | Out-Null
  Set-Content -LiteralPath (Join-Path $updateDir 'new.exe') -Value 'a waiting update'

  $uninstaller = Join-Path $installDir 'unins000.exe'
  Start-Process -FilePath $uninstaller -Wait -ArgumentList @('/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART')
  # unins000.exe re-launches itself from %TEMP% and returns at once: wait for its work.
  Wait-Until { -not (Test-Path -LiteralPath $installed) } 90 'RockyPet.exe to be uninstalled'
  Wait-Until { -not (Test-Path -LiteralPath $updateDir) } 30 'the update folder to go'
  Wait-Until { -not (Test-Path -LiteralPath $shortcut) } 30 'the Start menu shortcut to go'
  Wait-Until { -not (Get-RunValue) } 30 'the HKCU Run value to go'
  Write-Host 'uninstalled: files, shortcut and Run value removed'
}

$crateVersion = Get-CrateVersion
$version = Resolve-Version $crateVersion $Tag
$numeric = ($version -split '[-+]')[0]
# See crates/rocky-pet/build.rs: an exe without a tag is not a release.
$identity = if ($Tag) { $version } else { "$crateVersion+dev" }
$exeOut = Join-Path $Out 'RockyPet.exe'
$setupOut = Join-Path $Out 'RockyPet-Setup.exe'
Write-Host "RockyPet $version (crate $crateVersion, file version $numeric, exe $identity) -> $Out"

Write-Step "cargo build --release -p rocky-pet --target $Target (static CRT)"
$saved = $env:RUSTFLAGS
$savedTag = $env:ROCKYPET_RELEASE_TAG
$savedPort = $env:ROCKYPET_UPDATE_TEST_PORT
$env:RUSTFLAGS = '-C target-feature=+crt-static'
$env:ROCKYPET_RELEASE_TAG = $Tag
# Never package an exe that takes its updates from the test server.
$env:ROCKYPET_UPDATE_TEST_PORT = ''
try {
  Invoke-Checked cargo @('build', '--release', '--locked', '-p', 'rocky-pet', '--target', $Target)
} finally {
  $env:RUSTFLAGS = $saved
  $env:ROCKYPET_RELEASE_TAG = $savedTag
  $env:ROCKYPET_UPDATE_TEST_PORT = $savedPort
}
Copy-Item -LiteralPath (Join-Path $Root "target/$Target/release/RockyPet.exe") -Destination $exeOut -Force
Write-Host "built: $(Assert-Identity $exeOut $identity)"

Write-Step 'RockyPet.exe --selftest'
# RockyPet.exe is a GUI-subsystem exe, and PowerShell does not wait for one it merely
# captures: on the first CI run `@(& $exeOut --selftest)` returned at once with no output
# and a stale exit code, and the installer then found Rocky "currently running".
# Start-Process -Wait blocks until the exe and the probes it starts have all exited.
$selftestOut = Join-Path $Out 'selftest.txt'
$selftestErr = Join-Path $Out 'selftest.stderr.txt'
$p = Start-Process -FilePath $exeOut -ArgumentList '--selftest' -Wait -PassThru `
  -RedirectStandardOutput $selftestOut -RedirectStandardError $selftestErr
$selftestExit = $p.ExitCode
$report = @(Get-Content -LiteralPath $selftestOut -ErrorAction SilentlyContinue)
$report | Out-Host
Get-Content -LiteralPath $selftestErr -ErrorAction SilentlyContinue | Out-Host
$verdict = ($report | Where-Object { $_ -like 'selftest: RockyPet *' } | Select-Object -Last 1)
# No verdict line means the selftest never really ran; never package on that.
if (-not $verdict) { throw "RockyPet.exe --selftest printed no verdict (exit $selftestExit)" }
Add-Summary "### RockyPet $version`n`n**--selftest** (exit $selftestExit): ``$verdict```n`n<details><summary>report</summary>`n`n``````text`n$($report -join "`n")`n```````n`n</details>`n"
if ($selftestExit -ne 0) { throw "RockyPet.exe --selftest exited with $selftestExit" }

Write-Step 'iscc installer\RockyPet.iss'
$iscc = Find-Iscc
if (-not $iscc -and $env:CI) {
  Invoke-Checked choco @('install', 'innosetup', '-y', '--no-progress')
  $iscc = Find-Iscc
}
if (-not $iscc) { throw 'Inno Setup 6 not found: winget install JRSoftware.InnoSetup' }
Invoke-Checked $iscc @('/Qp', "/DAppVersion=$version", "/DAppVersionNumeric=$numeric",
  "/DSourceExe=$exeOut", "/DOutputDir=$Out", (Join-Path $Root 'installer/RockyPet.iss'))

if (-not $SkipInstallerTest) {
  Write-Step 'installer round trip (silent install, checks, silent uninstall)'
  Test-Installer $setupOut $identity
}

Write-Step 'checksums'
$lines = foreach ($file in @($exeOut, $setupOut)) {
  if (-not (Test-Path -LiteralPath $file)) { throw "missing $file" }
  $hash = Write-Sha256 $file
  $mib = [math]::Round((Get-Item -LiteralPath $file).Length / 1MB, 2)
  $line = "| ``$(Split-Path -Leaf $file)`` | $mib MiB | ``$hash`` |"
  Write-Host "$(Split-Path -Leaf $file)  $mib MiB  $hash"
  $line
}
Add-Summary "| File | Size | SHA256 |`n|---|---|---|`n$($lines -join "`n")`n"

if ($Tag) {
  $setupHash = (Get-FileHash -LiteralPath $setupOut -Algorithm SHA256).Hash
  $manifest = Write-WingetManifest $version $Tag $setupHash
  Write-Host "winget manifest: $manifest"
}
