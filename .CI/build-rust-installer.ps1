# Builds the installer and the portable zip for the Rust rebuild, from a
# folder `ChatterinoRust` holding chatterino.exe. Ported from
# build-installer.ps1: a tagged release (rust-v*) writes an empty `modes`
# file, anything else is a nightly.

if (-not (Test-Path -PathType Container ChatterinoRust)) {
    Write-Error "Couldn't find a folder called 'ChatterinoRust' in the current directory.";
    exit 1
}

$version = (Select-String -Path "$PSScriptRoot\..\Cargo.toml" -Pattern '^version = "(.+)"' |
    Select-Object -First 1).Matches.Groups[1].Value;

# In CI the triggering ref decides (a nightly build of a commit that also
# carries a release tag stays a nightly); locally, a rust-v* tag on HEAD.
if ($Env:GITHUB_REF) {
    $isTagged = $Env:GITHUB_REF -like 'refs/tags/rust-v*';
}
else {
    $OldErrorActionPref = $ErrorActionPreference;
    $ErrorActionPreference = 'Continue';
    git describe --tags --exact-match --match 'rust-v*' *> $null;
    $isTagged = $?;
    $ErrorActionPreference = $OldErrorActionPref;
}

$defines = $null;
if ($isTagged) {
    Write-Output "" | Out-File ChatterinoRust/modes -Encoding ASCII;
    $baseName = "Chatterino.Rust";
}
else {
    Write-Output nightly | Out-File ChatterinoRust/modes -Encoding ASCII;
    $defines = "/DIS_NIGHTLY=1";
    $baseName = "Chatterino.Rust.Nightly";
}

# Portable: the same files, with `portable` in `modes` (common/Modes.cpp).
$portable = "ChatterinoRust-portable";
if (Test-Path $portable) { Remove-Item -Recurse -Force $portable }
Copy-Item -Recurse ChatterinoRust $portable;
Add-Content -Path "$portable/modes" -Value "portable" -Encoding ASCII;
Compress-Archive -Force -Path "$portable\*" -DestinationPath "$baseName.Portable.zip";

ISCC `
    /DWORKING_DIR="$($pwd.Path)\" `
    /DINSTALLER_BASE_NAME="$baseName.Installer" `
    /DMyAppVersion="$version" `
    $defines `
    /O. `
    "$PSScriptRoot\chatterino-rust-installer.iss";
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

if ($Env:GITHUB_OUTPUT) {
    "BASE_NAME=$baseName" >> "$Env:GITHUB_OUTPUT"
}
