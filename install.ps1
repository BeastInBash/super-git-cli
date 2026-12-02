# Installs super-git from this repository on Windows, along with anything it
# needs: the MSVC build tools, the Rust toolchain (via rustup) and the GitHub
# CLI (gh).
#
# Usage (from the repository folder, in PowerShell):
#   powershell -ExecutionPolicy Bypass -File .\install.ps1 [-Yes] [-NoAuth]

[CmdletBinding()]
param(
    # Install missing dependencies without asking.
    [switch]$Yes,
    # Skip the GitHub login step.
    [switch]$NoAuth
)

$ErrorActionPreference = 'Stop'
$MinRust = [version]'1.88.0'
$RepoDir = $PSScriptRoot
$Installed = New-Object System.Collections.Generic.List[string]

function Step($Text) { Write-Host "`n==> $Text" -ForegroundColor Cyan }
function Ok($Text) { Write-Host "  [ok] $Text" -ForegroundColor Green }
function Info($Text) { Write-Host "  $Text" }
function Warn($Text) { Write-Host "  [!] $Text" -ForegroundColor Yellow }
function Fail($Text) { Write-Host "`n[x] $Text" -ForegroundColor Red; exit 1 }

function Has($Name) { [bool](Get-Command $Name -ErrorAction SilentlyContinue) }

function Confirm-Step($Question) {
    if ($Yes) { return $true }
    $answer = Read-Host "  $Question [Y/n]"
    return ($answer -eq '' -or $answer -match '^[Yy]')
}

# Picks up PATH changes made by installers without opening a new terminal.
function Update-SessionPath {
    $machine = [Environment]::GetEnvironmentVariable('Path', 'Machine')
    $user = [Environment]::GetEnvironmentVariable('Path', 'User')
    $cargoBin = Join-Path $env:USERPROFILE '.cargo\bin'
    $env:Path = "$machine;$user;$cargoBin"
}

function Install-WithWinget($Id) {
    winget install --id $Id --exact --silent --accept-source-agreements --accept-package-agreements
    if ($LASTEXITCODE -ne 0) { Fail "winget could not install $Id (exit code $LASTEXITCODE)." }
}

function Test-MsvcTools {
    $vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
    if (-not (Test-Path $vswhere)) { return $false }
    $found = & $vswhere -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
    return [bool]$found
}

Write-Host "Installing super-git from $RepoDir" -ForegroundColor White
$HasWinget = Has 'winget'

# -- Build tools -----------------------------------------------------------
Step 'Checking the C++ build tools (needed to build Rust programs)'
if (Test-MsvcTools) {
    Ok 'Visual Studio C++ build tools found'
} else {
    Info 'Rust on Windows needs the Microsoft C++ build tools (about 2 GB).'
    if (-not $HasWinget) { Fail 'Install "Build Tools for Visual Studio" with the C++ workload from https://visualstudio.microsoft.com/visual-cpp-build-tools/, then re-run.' }
    if (-not (Confirm-Step 'Install the C++ build tools?')) { Fail 'The C++ build tools are required.' }
    winget install --id Microsoft.VisualStudio.2022.BuildTools --exact --silent --accept-source-agreements --accept-package-agreements `
        --override '--quiet --wait --norestart --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended'
    if (-not (Test-MsvcTools)) { Fail 'The build tools did not finish installing. Restart your computer if asked, then re-run.' }
    $Installed.Add('C++ build tools')
    Ok 'C++ build tools installed'
}

# -- Rust ------------------------------------------------------------------
Step 'Checking Rust'
Update-SessionPath
if (-not (Has 'cargo')) {
    Info 'Rust is not installed. It will be installed with rustup (https://rustup.rs).'
    if (-not (Confirm-Step 'Install Rust?')) { Fail 'Rust is required to build super-git.' }
    $rustupInit = Join-Path $env:TEMP 'rustup-init.exe'
    $arch = if ($env:PROCESSOR_ARCHITECTURE -eq 'ARM64') { 'aarch64' } else { 'x86_64' }
    Invoke-WebRequest "https://static.rust-lang.org/rustup/dist/$arch-pc-windows-msvc/rustup-init.exe" -OutFile $rustupInit -UseBasicParsing
    & $rustupInit -y --profile minimal
    if ($LASTEXITCODE -ne 0) { Fail "rustup-init failed (exit code $LASTEXITCODE)." }
    Remove-Item $rustupInit -ErrorAction SilentlyContinue
    Update-SessionPath
    if (-not (Has 'cargo')) { Fail 'Rust was installed but cargo is not on PATH; open a new terminal and re-run.' }
    $Installed.Add('Rust')
}
$rustVersion = [version](((rustc --version) -split ' ')[1] -replace '-.*', '')
if ($rustVersion -lt $MinRust) {
    if (Has 'rustup') {
        Info "Rust $rustVersion is older than the required $MinRust; updating."
        rustup update stable --no-self-update | Out-Null
        $rustVersion = [version](((rustc --version) -split ' ')[1] -replace '-.*', '')
    } else {
        Fail "Rust $rustVersion is too old (need $MinRust+). Please update it."
    }
}
Ok "Rust $rustVersion"

# -- GitHub CLI ------------------------------------------------------------
Step 'Checking the GitHub CLI (gh)'
if (-not (Has 'gh')) {
    Info 'super-git drives the GitHub CLI, which is not installed.'
    if (-not (Confirm-Step 'Install gh?')) { Fail 'gh is required. See https://cli.github.com for install options.' }
    if ($HasWinget) { Install-WithWinget 'GitHub.cli' }
    elseif (Has 'scoop') { scoop install gh }
    elseif (Has 'choco') { choco install gh -y }
    else { Fail 'Install gh from https://cli.github.com, then re-run.' }
    Update-SessionPath
    if (-not (Has 'gh')) { Fail 'gh was installed but is not on PATH; open a new terminal and re-run.' }
    $Installed.Add('GitHub CLI')
}
Ok ((gh --version | Select-Object -First 1))

# -- super-git -------------------------------------------------------------
Step 'Building and installing super-git (the first build takes a minute or two)'
cargo install --path $RepoDir --locked --force
if ($LASTEXITCODE -ne 0) { Fail 'cargo install failed; see the errors above.' }
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
$binDir = if ($env:CARGO_INSTALL_ROOT) { Join-Path $env:CARGO_INSTALL_ROOT 'bin' } else { Join-Path $cargoHome 'bin' }
$exe = Join-Path $binDir 'super-git.exe'
if (-not (Test-Path $exe)) { Fail "Build finished but $exe is missing." }
Ok "$(& $exe --version) -> $exe"

# -- Login -----------------------------------------------------------------
$authOk = $false
gh auth status *> $null
if ($LASTEXITCODE -eq 0) {
    $authOk = $true
    if (-not $NoAuth) { Step 'Checking your GitHub login'; Ok 'Logged in to GitHub' }
} elseif (-not $NoAuth) {
    Step 'Checking your GitHub login'
    if (Confirm-Step 'You are not logged in to GitHub. Log in now?') {
        gh auth login
        $authOk = ($LASTEXITCODE -eq 0)
    } else {
        Warn "Skipped. Run 'gh auth login' before using super-git."
    }
}

# -- Summary ---------------------------------------------------------------
$line = '-' * 60
Write-Host "`n$line" -ForegroundColor Green
Write-Host '  super-git is installed!' -ForegroundColor Green
Write-Host $line -ForegroundColor Green
if ($Installed.Count -gt 0) { Write-Host "`n  Also installed: $($Installed -join ', ')" }

$userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
if (-not (($userPath -split ';') -contains $binDir)) {
    Write-Host "`n  Add super-git to your PATH (then open a new terminal):" -ForegroundColor Yellow
    Write-Host "    [Environment]::SetEnvironmentVariable('Path', `"$binDir;`" + [Environment]::GetEnvironmentVariable('Path', 'User'), 'User')"
} elseif ($Installed.Count -gt 0) {
    Write-Host "`n  Open a new terminal so the new PATH takes effect." -ForegroundColor Yellow
}
if (-not $authOk) { Write-Host "`n  Log in to GitHub first:`n    gh auth login" -ForegroundColor Yellow }

Write-Host @'

  Get started (inside any GitHub repository):
    super-git              # open the pull request dashboard
    super-git pr new       # open a PR, step by step
    super-git pr checkout  # pick a PR and check it out
    super-git doctor       # check your setup
    super-git --help       # everything else

  Update: git pull; .\install.ps1    Uninstall: cargo uninstall super-git

'@
