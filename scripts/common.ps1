# Shared helpers for the Windows scripts. Dot-sourced, not executed.

$ProjectRoot = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$DistDir = Join-Path $ProjectRoot 'dist'
$AppName = 'PokemonRpgStudio'
$AppId = 'pokemon-rpg-studio'
$AppPackage = 'pokemon-rpg-studio'
$MinimumRustRelease = '1.95'
$MinimumRustVersion = [version]'1.95.0'

function Write-Info([string]$Message) { Write-Host "==> $Message" -ForegroundColor Cyan }
function Write-Ok([string]$Message) { Write-Host "OK  $Message" -ForegroundColor Green }
function Write-Warn([string]$Message) { Write-Host "!   $Message" -ForegroundColor Yellow }
function Fail([string]$Message) { Write-Host "ERROR $Message" -ForegroundColor Red; exit 1 }

$AppVersion = $null
$inWorkspacePackage = $false
$cargoManifestLines = @(Get-Content -LiteralPath (Join-Path $ProjectRoot 'Cargo.toml'))
foreach ($line in $cargoManifestLines) {
    if ($line -match '^\s*\[([^\]]+)\]\s*$') {
        $inWorkspacePackage = ($Matches[1] -eq 'workspace.package')
        continue
    }
    if ($inWorkspacePackage -and $line -match '^\s*version\s*=\s*"([^"]+)"') {
        $AppVersion = $Matches[1]
        break
    }
}
if (-not $AppVersion) { Fail "Could not read workspace.package.version from $ProjectRoot\Cargo.toml" }

# Returns the path of Cargo on PATH, in CARGO_HOME, or in the per-user rustup directory.
function Find-Cargo {
    $candidates = @()
    $command = Get-Command cargo -ErrorAction SilentlyContinue | Select-Object -First 1
    if ($command) {
        if ($command.Source) { $candidates += $command.Source }
        elseif ($command.Path) { $candidates += $command.Path }
    }
    if ($env:CARGO_HOME) { $candidates += (Join-Path $env:CARGO_HOME 'bin\cargo.exe') }
    if ($env:USERPROFILE) { $candidates += (Join-Path $env:USERPROFILE '.cargo\bin\cargo.exe') }

    $uniqueCandidates = @($candidates | Select-Object -Unique)
    foreach ($candidate in $uniqueCandidates) {
        if ($candidate -and (Test-Path -LiteralPath $candidate -PathType Leaf)) { return $candidate }
    }
    return $null
}

function Find-Rustc([string]$CargoPath) {
    $besideCargo = Join-Path (Split-Path $CargoPath -Parent) 'rustc.exe'
    if (Test-Path -LiteralPath $besideCargo -PathType Leaf) { return $besideCargo }
    $command = Get-Command rustc -ErrorAction SilentlyContinue | Select-Object -First 1
    if ($command) {
        if ($command.Source) { return $command.Source }
        if ($command.Path) { return $command.Path }
    }
    return $null
}

function Get-RustVersion([string]$Text) {
    if ($Text -match '(\d+)\.(\d+)(?:\.(\d+))?') {
        $major = [int]$Matches[1]
        $minor = [int]$Matches[2]
        $patch = if ($Matches[3]) { [int]$Matches[3] } else { 0 }
        return [version]::Parse("$major.$minor.$patch")
    }
    return $null
}

# Locates and validates the complete Rust toolchain; never installs system packages.
function Require-Rust {
    $cargo = Find-Cargo
    if (-not $cargo) {
        Fail "Cargo was not found. Install Rust $MinimumRustRelease or newer with rustup from https://rustup.rs/, then restart your terminal."
    }
    $rustc = Find-Rustc $cargo
    if (-not $rustc) {
        Fail 'rustc was not found beside Cargo or on PATH. Repair the toolchain with rustup (https://rustup.rs/) and restart your terminal.'
    }

    $cargoBin = Split-Path $cargo -Parent
    $env:Path = "$cargoBin;$env:Path"
    $cargoOutput = & $cargo --version 2>$null
    if ($LASTEXITCODE -ne 0) { Fail "Could not run $cargo --version" }
    $rustcOutput = & $rustc --version 2>$null
    if ($LASTEXITCODE -ne 0) { Fail "Could not run $rustc --version" }

    $cargoVersion = Get-RustVersion ($cargoOutput | Out-String)
    $rustcVersion = Get-RustVersion ($rustcOutput | Out-String)
    if (-not $cargoVersion) { Fail "Could not parse Cargo version: $cargoOutput" }
    if (-not $rustcVersion) { Fail "Could not parse rustc version: $rustcOutput" }
    if ($cargoVersion -lt $MinimumRustVersion -or $rustcVersion -lt $MinimumRustVersion) {
        Fail "Rust $MinimumRustRelease or newer is required (Cargo $cargoVersion, rustc $rustcVersion). Update with rustup and restart your terminal: https://rustup.rs/"
    }

    $rustcDetails = @(& $rustc -vV 2>$null)
    if ($LASTEXITCODE -ne 0) { Fail "Could not read the rustc host triple" }
    $rustHost = ''
    foreach ($line in $rustcDetails) {
        if ($line -like 'host:*') {
            $rustHost = $line.Substring(5).Trim()
            break
        }
    }

    return @{
        Cargo = $cargo
        Rustc = $rustc
        CargoVersion = $cargoVersion
        RustcVersion = $rustcVersion
        Host = $rustHost
    }
}

function Get-GameDataPaths {
    $data = if ($env:POKEMON_DATA_DIR) { $env:POKEMON_DATA_DIR } else { Join-Path $ProjectRoot 'pokemon_data' }
    $images = if ($env:POKEMON_IMAGES_DIR) { $env:POKEMON_IMAGES_DIR } else { Join-Path $ProjectRoot 'pokemon_images' }
    return @{ Data = $data; Images = $images }
}

# Deletes a file or directory only when its full path is strictly inside dist.
function Remove-DistPath([string]$Path) {
    $root = [IO.Path]::GetFullPath($DistDir)
    $root = $root.TrimEnd([char]'\')
    $full = [IO.Path]::GetFullPath($Path)
    $prefix = $root + [char]'\'
    if (-not $full.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase)) {
        Fail "Refusing to delete outside dist: $Path"
    }
    if (Test-Path -LiteralPath $full) {
        $item = Get-Item -LiteralPath $full -Force
        if (($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
            Fail "Refusing to delete a reparse point: $full"
        }
        Remove-Item -Recurse -Force -LiteralPath $full
    }
}

# Writes DefaultData/relative/path <UPPERCASE-SHA-256>, compatible with the old stamp.
function Write-DataVersion([string]$PackageDir) {
    $defaults = Join-Path $PackageDir 'DefaultData'
    if (-not (Test-Path -LiteralPath $defaults -PathType Container)) { return }
    $defaultsPath = (Resolve-Path -LiteralPath $defaults).Path
    $defaultsPath = $defaultsPath.TrimEnd([char]'\')
    $stamp = Join-Path $defaultsPath 'data-version.txt'
    $files = @(Get-ChildItem -LiteralPath $defaultsPath -Recurse -File |
        Where-Object { $_.FullName -ne $stamp } |
        Sort-Object FullName)
    $lines = @()
    foreach ($file in $files) {
        $filePath = $file.FullName
        $relative = $filePath.Substring($defaultsPath.Length + 1).Replace('\', '/')
        $hash = (Get-FileHash -LiteralPath $filePath -Algorithm SHA256).Hash
        $lines += "DefaultData/$relative $hash"
    }
    [IO.File]::WriteAllLines($stamp, [string[]]$lines)
}

function Find-InnoSetup {
    $command = Get-Command iscc -ErrorAction SilentlyContinue | Select-Object -First 1
    if ($command) { return $command.Source }
    $directories = @()
    if ($env:ProgramFiles) { $directories += $env:ProgramFiles }
    if (${env:ProgramFiles(x86)}) { $directories += ${env:ProgramFiles(x86)} }
    foreach ($directory in $directories) {
        $path = Join-Path $directory 'Inno Setup 6\ISCC.exe'
        if (Test-Path -LiteralPath $path -PathType Leaf) { return $path }
    }
    return $null
}
