# Installs the example plugins of this folder where Windows hosts look, for
# the current user only, and removes them with -Uninstall.
#
#   powershell -ExecutionPolicy Bypass -File install-windows.ps1
#   powershell -ExecutionPolicy Bypass -File install-windows.ps1 -Uninstall
#
# Close REAPER first: a plugin it has loaded cannot be replaced (the
# installed copies were once held open by a running REAPER, TECH_DEBT item 56).
param([switch]$Uninstall)

$ErrorActionPreference = 'Stop'
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$clapDir = Join-Path $env:LOCALAPPDATA 'Programs\Common\CLAP'
$vst3Dir = Join-Path $env:LOCALAPPDATA 'Programs\Common\VST3'

if (Get-Process -Name reaper -ErrorAction SilentlyContinue) {
    Write-Error 'REAPER is running. Close it, then run this again.'
}

foreach ($dir in @($clapDir, $vst3Dir)) { New-Item -ItemType Directory -Force -Path $dir | Out-Null }

$names = Get-ChildItem -Path (Join-Path $here 'plugins') -Filter 'Mangue*' -ErrorAction SilentlyContinue |
    Select-Object -ExpandProperty Name
if (-not $Uninstall -and -not $names) { Write-Error "No plugins found in $here\plugins" }

foreach ($item in Get-ChildItem -Path (Join-Path $here 'plugins')) {
    $target = if ($item.Name -like '*.clap') { Join-Path $clapDir $item.Name }
              elseif ($item.Name -like '*.vst3') { Join-Path $vst3Dir $item.Name }
              else { continue }
    if (Test-Path $target) { Remove-Item -Recurse -Force $target }
    if ($Uninstall) { Write-Host "removed  $target"; continue }
    Copy-Item -Recurse -Force $item.FullName $target
    Write-Host "installed $target"
}
if (-not $Uninstall) {
    Write-Host ''
    Write-Host 'Next, in REAPER: Preferences > Plug-ins > CLAP and VST: "Clear cache and re-scan".'
    Write-Host "CLAP folder: $clapDir"
    Write-Host "VST3 folder: $vst3Dir  (add it to REAPER's VST paths if it is not listed)"
}
