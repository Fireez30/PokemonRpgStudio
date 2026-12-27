<#
.SYNOPSIS
    Prepares a Windows machine to build Pokémon RPG Studio.
.DESCRIPTION
    Locates Cargo and rustc, requires Rust 1.95 or newer, and fetches workspace
    dependencies. Game data is optional. Inno Setup is reported when available.
    If Rust is missing, install it from https://rustup.rs/ and restart the terminal.
.EXAMPLE
    powershell -ExecutionPolicy Bypass -File scripts\setup.ps1
#>
[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\common.ps1"

$rust = Require-Rust
Write-Ok "Cargo $($rust.CargoVersion) found: $($rust.Cargo)"
Write-Ok "rustc $($rust.RustcVersion) found: $($rust.Rustc)"

Write-Info 'Fetching workspace dependencies'
$cargo = $rust.Cargo
Push-Location $ProjectRoot
try {
    & $cargo fetch
    if ($LASTEXITCODE -ne 0) { Fail 'Cargo fetch failed.' }
}
finally {
    Pop-Location
}
Write-Ok 'Workspace dependencies fetched'

$gameData = Get-GameDataPaths
$dataDir = $gameData.Data
$imagesDir = $gameData.Images
$missing = @()
foreach ($file in 'pokemon.json', 'moves.json', 'abilities.json') {
    $path = Join-Path $dataDir $file
    if (-not (Test-Path -LiteralPath $path -PathType Leaf)) { $missing += $path }
}
if (-not (Test-Path -LiteralPath $imagesDir -PathType Container)) { $missing += $imagesDir }
if ($missing.Count -gt 0) {
    Write-Warn "Optional game data is absent or incomplete ($($missing -join ', ')). Setup will continue; packaging will include available files only. Set POKEMON_DATA_DIR and POKEMON_IMAGES_DIR to override the locations."
}
else {
    Write-Ok "Game data found in $dataDir and $imagesDir"
}

if (Find-InnoSetup) {
    Write-Ok 'Inno Setup found: build.ps1 will also produce a setup executable'
}
else {
    Write-Warn 'Inno Setup not found (optional). Install it from https://jrsoftware.org/isdl.php to get a setup executable.'
}

Write-Ok 'Setup complete. Next: powershell -ExecutionPolicy Bypass -File scripts\build.ps1'
