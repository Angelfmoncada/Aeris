# Aeris development environment for PowerShell (Windows PowerShell 5.1 and PowerShell 7+).
#
# Dot-source it (running it as a normal script would not change your session):
#     . .\scripts\dev-env.ps1
#
# The repository lives in OneDrive, where hard links fail (os error 396), so virtual environments,
# Cargo output and node_modules are kept outside of it, under <base>:
#     UV_LINK_MODE           = copy
#     UV_PROJECT_ENVIRONMENT = <base>\engine-venv
#     CARGO_TARGET_DIR       = <base>\target
#     PATH                   = <cargo home>\bin added once, when it exists
#     desktop\node_modules   = junction to <base>\desktop-node_modules (Windows only; an existing
#                              real folder or a link that points elsewhere is never touched)
# <base> is $env:AERIS_DEV_HOME when set, otherwise %LOCALAPPDATA%\Aeris-dev on Windows,
# ~/Library/Caches/Aeris-dev on macOS and $XDG_CACHE_HOME/Aeris-dev (or ~/.cache) on Linux.
# Running it again changes nothing. Set $env:AERIS_DEV_QUIET = '1' to hide the summary.
#
# If script execution is disabled: Set-ExecutionPolicy -Scope CurrentUser RemoteSigned

function Initialize-AerisDevEnv {
    [CmdletBinding()]
    param([Parameter(Mandatory = $true)][string]$RepoRoot)

    $onWindows = $true
    if ($PSVersionTable.PSEdition -eq 'Core') {
        $onWindows = [bool](Get-Variable -Name IsWindows -ValueOnly -ErrorAction SilentlyContinue)
    }
    $onMac = [bool](Get-Variable -Name IsMacOS -ValueOnly -ErrorAction SilentlyContinue)

    if ($env:AERIS_DEV_HOME) {
        $base = $env:AERIS_DEV_HOME
    } elseif ($onWindows) {
        $local = $env:LOCALAPPDATA
        if (-not $local) { $local = Join-Path $HOME 'AppData\Local' }
        $base = Join-Path $local 'Aeris-dev'
    } elseif ($onMac) {
        $base = Join-Path $HOME 'Library/Caches/Aeris-dev'
    } else {
        $cache = $env:XDG_CACHE_HOME
        if (-not $cache) { $cache = Join-Path $HOME '.cache' }
        $base = Join-Path $cache 'Aeris-dev'
    }
    $base = [System.IO.Path]::GetFullPath($base)
    if (-not (Test-Path -LiteralPath $base -PathType Container)) {
        New-Item -ItemType Directory -Force -Path $base | Out-Null
    }

    $env:UV_LINK_MODE = 'copy'
    $env:UV_PROJECT_ENVIRONMENT = Join-Path $base 'engine-venv'
    $env:CARGO_TARGET_DIR = Join-Path $base 'target'

    $cargoHome = $env:CARGO_HOME
    if (-not $cargoHome) { $cargoHome = Join-Path $HOME '.cargo' }
    $cargoBin = Join-Path $cargoHome 'bin'
    $cargoState = 'not found (install Rust with rustup)'
    if (Test-Path -LiteralPath $cargoBin -PathType Container) {
        $separator = [System.IO.Path]::PathSeparator
        $entries = @($env:PATH -split [regex]::Escape([string]$separator) | ForEach-Object { $_.TrimEnd('\', '/') })
        if ($entries -contains $cargoBin.TrimEnd('\', '/')) {
            $cargoState = 'already on PATH'
        } else {
            $env:PATH = $cargoBin + $separator + $env:PATH
            $cargoState = 'added to PATH'
        }
    }

    $linkState = 'not needed on this platform'
    if ($onWindows) {
        $linkState = Set-AerisNodeModulesLink -RepoRoot $RepoRoot -Target (Join-Path $base 'desktop-node_modules')
    }

    if ($env:AERIS_DEV_QUIET -ne '1') {
        Write-Host 'Aeris dev environment'
        Write-Host ('  UV_LINK_MODE           = ' + $env:UV_LINK_MODE)
        Write-Host ('  UV_PROJECT_ENVIRONMENT = ' + $env:UV_PROJECT_ENVIRONMENT)
        Write-Host ('  CARGO_TARGET_DIR       = ' + $env:CARGO_TARGET_DIR)
        Write-Host ('  cargo bin              = ' + $cargoBin + ' (' + $cargoState + ')')
        Write-Host ('  desktop\node_modules   = ' + $linkState)
    }
}

function Set-AerisNodeModulesLink {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory = $true)][string]$RepoRoot,
        [Parameter(Mandatory = $true)][string]$Target
    )

    $desktop = Join-Path $RepoRoot 'desktop'
    if (-not (Test-Path -LiteralPath $desktop -PathType Container)) {
        return 'skipped (no desktop folder)'
    }
    $link = Join-Path $desktop 'node_modules'
    $item = Get-Item -LiteralPath $link -Force -ErrorAction SilentlyContinue
    if ($null -eq $item) {
        if (-not (Test-Path -LiteralPath $Target -PathType Container)) {
            New-Item -ItemType Directory -Force -Path $Target | Out-Null
        }
        New-Item -ItemType Junction -Path $link -Target $Target | Out-Null
        return ('junction created -> ' + $Target)
    }
    if ($item.LinkType -eq 'Junction' -or $item.LinkType -eq 'SymbolicLink') {
        $current = [string](@($item.Target)[0])
        $wanted = [System.IO.Path]::GetFullPath($Target).TrimEnd('\')
        if ($current -and ([System.IO.Path]::GetFullPath($current).TrimEnd('\') -eq $wanted)) {
            if (-not (Test-Path -LiteralPath $Target -PathType Container)) {
                New-Item -ItemType Directory -Force -Path $Target | Out-Null
            }
            return ('junction ok -> ' + $Target)
        }
        Write-Warning ('desktop\node_modules links to "' + $current + '", not "' + $Target + '": left unchanged.')
        return 'left unchanged (links elsewhere)'
    }
    Write-Warning ('desktop\node_modules is a real folder inside the repository: left unchanged. ' +
        'To keep it out of OneDrive, delete it and dot-source this script again.')
    return 'left unchanged (real folder)'
}

Initialize-AerisDevEnv -RepoRoot (Split-Path -Parent $PSScriptRoot)
Remove-Item -Path Function:\Initialize-AerisDevEnv, Function:\Set-AerisNodeModulesLink -ErrorAction SilentlyContinue
