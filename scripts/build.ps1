<#
.SYNOPSIS
    Builds native Windows packages for Pokémon RPG Studio into .\dist.
.DESCRIPTION
    Runs workspace tests unless -SkipTests is supplied, builds the app package with
    Cargo, and produces a versioned folder and ZIP. When Inno Setup is installed,
    a setup executable is also produced unless -NoInstaller is supplied.
    Run this script on Windows with a native Windows Rust toolchain.
.PARAMETER Configuration
    Release (default) or Debug.
.PARAMETER SkipTests
    Don't run workspace tests first.
.PARAMETER Offline
    Pass --offline to Cargo.
.PARAMETER NoInstaller
    Don't build the Inno Setup installer even when Inno Setup is installed.
.EXAMPLE
    powershell -ExecutionPolicy Bypass -File scripts\build.ps1
    powershell -ExecutionPolicy Bypass -File scripts\build.ps1 -Configuration Debug -SkipTests
#>
[CmdletBinding()]
param(
    [ValidateSet('Release', 'Debug')][string]$Configuration = 'Release',
    [switch]$SkipTests,
    [switch]$Offline,
    [switch]$NoInstaller
)

$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\common.ps1"

if ($env:OS -ne 'Windows_NT') {
    Fail 'build.ps1 must run natively on Windows. Use scripts/build.sh for Linux packages.'
}

$rust = Require-Rust
$cargo = $rust.Cargo
if ($rust.Host -like 'x86_64*windows*') { $Arch = 'x64' }
elseif ($rust.Host -like 'aarch64*windows*') { $Arch = 'arm64' }
else { Fail "Unsupported native Rust host '$($rust.Host)'. Use an x86_64 or aarch64 Windows toolchain." }

Write-Ok "Cargo $($rust.CargoVersion) found: $cargo"
Write-Ok "rustc $($rust.RustcVersion) found: $($rust.Rustc); native host: $($rust.Host)"
New-Item -ItemType Directory -Force -Path $DistDir | Out-Null

$cargoOptions = @()
if ($Offline) {
    $cargoOptions = @('--offline')
    Write-Info 'Offline mode: Cargo will use locally cached dependencies'
}

Push-Location $ProjectRoot
try {
    if (-not $SkipTests) {
        Write-Info 'Running workspace tests'
        $arguments = @($cargoOptions) + @('test', '--workspace')
        & $cargo @arguments
        if ($LASTEXITCODE -ne 0) { Fail 'Workspace tests failed.' }
        Write-Ok 'Tests passed'
    }
    else {
        Write-Info 'Skipping workspace tests (-SkipTests)'
    }

    $profileDir = 'debug'
    $buildArguments = @('build', '-p', $AppPackage)
    if ($Configuration -eq 'Release') {
        $profileDir = 'release'
        $buildArguments = @('build', '--release', '-p', $AppPackage)
    }
    Write-Info "Building $AppPackage with Cargo's $Configuration profile"
    $arguments = @($cargoOptions) + $buildArguments
    & $cargo @arguments
    if ($LASTEXITCODE -ne 0) { Fail 'Cargo build failed.' }
}
finally {
    Pop-Location
}

$targetDir = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $ProjectRoot 'target' }
if (-not ([IO.Path]::IsPathRooted($targetDir))) { $targetDir = Join-Path $ProjectRoot $targetDir }
$targetDir = [IO.Path]::GetFullPath($targetDir)
$binary = Join-Path (Join-Path $targetDir $profileDir) "$AppName.exe"
if (-not (Test-Path -LiteralPath $binary -PathType Leaf)) { Fail "Expected binary was not produced: $binary" }

function Copy-GameData([string]$PackageDir, [hashtable]$Paths) {
    $defaults = Join-Path $PackageDir 'DefaultData'
    $dataDir = $Paths.Data
    $imagesDir = $Paths.Images
    $copied = 0
    $missing = @()

    if (Test-Path -LiteralPath $dataDir -PathType Container) {
        New-Item -ItemType Directory -Force -Path $defaults | Out-Null
        foreach ($file in 'pokemon.json', 'moves.json', 'abilities.json', 'type_chart.json') {
            $source = Join-Path $dataDir $file
            if (Test-Path -LiteralPath $source -PathType Leaf) {
                Copy-Item -Force -LiteralPath $source -Destination (Join-Path $defaults $file)
                $copied++
            }
            elseif ($file -ne 'type_chart.json') {
                $missing += $file
            }
        }
    }
    else {
        $missing += $dataDir
    }

    if (Test-Path -LiteralPath $imagesDir -PathType Container) {
        $images = @(Get-ChildItem -LiteralPath $imagesDir -File |
            Where-Object { $_.Extension -in '.png', '.jpg', '.jpeg', '.webp' })
        foreach ($image in $images) {
            $imagePath = $image.FullName
            $imageName = $image.Name
            $imageDefaults = Join-Path $defaults 'images'
            New-Item -ItemType Directory -Force -Path $imageDefaults | Out-Null
            Copy-Item -Force -LiteralPath $imagePath -Destination (Join-Path $imageDefaults $imageName)
            $copied++
        }
    }
    else {
        $missing += $imagesDir
    }

    if ($copied -eq 0) {
        Write-Warn "No optional game data files found; packaging without DefaultData. Add your data to the stable source folders $dataDir and $imagesDir (override with POKEMON_DATA_DIR or POKEMON_IMAGES_DIR); files inside dist are regenerated on every build."
        if (Test-Path -LiteralPath $defaults) { Remove-DistPath $defaults }
        return
    }
    if ($missing.Count -gt 0) {
        Write-Warn "Optional game data is incomplete ($($missing -join ', ')); packaging the available files only."
    }

    Write-DataVersion $PackageDir
    Write-Ok "DefaultData copied from the stable source ($dataDir, $imagesDir) with SHA-256 hashes in data-version.txt"
}

$winDir = Join-Path $DistDir "$AppName-$AppVersion-win-$Arch"
Write-Info "Assembling $(Split-Path $winDir -Leaf)"
Protect-PackagedDataEdits $winDir
Remove-DistPath $winDir
New-Item -ItemType Directory -Force -Path $winDir | Out-Null
Copy-Item -LiteralPath $binary -Destination (Join-Path $winDir "$AppName.exe")
Copy-Item -LiteralPath (Join-Path $ProjectRoot 'README.md') -Destination (Join-Path $winDir 'README.md')
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'install.ps1') -Destination (Join-Path $winDir 'install.ps1')
Copy-Item -LiteralPath (Join-Path $ProjectRoot 'packaging\windows\app-icon.ico') -Destination (Join-Path $winDir 'app-icon.ico')
Set-Content -LiteralPath (Join-Path $winDir 'app-version.txt') -Value $AppVersion -Encoding ASCII
$gameData = Get-GameDataPaths
Copy-GameData -PackageDir $winDir -Paths $gameData

$zip = "$winDir.zip"
Remove-DistPath $zip
Compress-Archive -Path $winDir -DestinationPath $zip
Write-Ok "Windows build: dist\$(Split-Path $winDir -Leaf)\ and dist\$(Split-Path $zip -Leaf)"

$iscc = $null
if (-not $NoInstaller) { $iscc = Find-InnoSetup }
if ($iscc) {
    Write-Info 'Building the setup executable with Inno Setup'
    $installerScript = Join-Path $ProjectRoot 'packaging\windows\installer.iss'
    & $iscc /Q "/DAppVersion=$AppVersion" "/DSourceDir=$winDir" "/DOutputDir=$DistDir" "/DArch=$Arch" $installerScript
    if ($LASTEXITCODE -ne 0) { Fail 'Inno Setup failed.' }
    Write-Ok "Installer: dist\$AppName-$AppVersion-win-$Arch-setup.exe"
}
elseif (-not $NoInstaller) {
    Write-Warn 'Inno Setup not found: no setup executable built. Install it from https://jrsoftware.org/isdl.php; the folder, ZIP, and install.ps1 remain available.'
}

Write-Ok "Done. Packages are in $DistDir"
