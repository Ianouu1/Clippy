# Recompile Clippy depuis ce dépôt, l'installe et le relance. Lancé par le bouton « Mettre à jour » des Réglages.
$ErrorActionPreference = 'Stop'
$repo = Split-Path $PSScriptRoot -Parent
$exe = "$env:LOCALAPPDATA\Clippy\clippy.exe"
$Host.UI.RawUI.WindowTitle = 'Mise à jour de Clippy'

Wait-Process clippy -Timeout 30 -ErrorAction SilentlyContinue
try {
    Push-Location "$repo\src-tauri"
    cargo tauri build
    if ($LASTEXITCODE) { throw "La compilation a échoué (code $LASTEXITCODE)." }
    Pop-Location
    $setup = Get-ChildItem "$repo\src-tauri\target\release\bundle\nsis\*-setup.exe" | Sort-Object LastWriteTime | Select-Object -Last 1
    New-Item -ItemType Directory -Force "$repo\dist" | Out-Null
    Copy-Item "$repo\src-tauri\target\release\clippy.exe", $setup.FullName "$repo\dist" -Force
    Start-Process $setup.FullName -ArgumentList '/S' -Wait
    Start-Process $exe
} catch {
    Write-Host $_ -ForegroundColor Red
    Start-Process $exe  # relance l'ancienne version
    Read-Host 'Entrée pour fermer'
}
