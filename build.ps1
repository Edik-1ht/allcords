param(
    [string] $OutputPath = $PSScriptRoot,
    [switch] $Offline
)

$ErrorActionPreference = 'Stop'
$rust = Join-Path $PSScriptRoot 'rust'
$manifest = Join-Path $rust 'Cargo.toml'
$target = Join-Path $rust 'target'
$arguments = @('build', '--locked', '--release', '--manifest-path', $manifest, '--target-dir', $target)
if ($Offline) { $arguments += '--offline' }

& cargo @arguments
if ($LASTEXITCODE -ne 0) { throw 'La compilation Rust a échoué.' }

$output = (New-Item -ItemType Directory -Force -Path $OutputPath).FullName
Copy-Item -LiteralPath (Join-Path $target 'release\allcords.exe') -Destination (Join-Path $output 'Allcords.exe') -Force
