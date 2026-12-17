# Récupère GitHub, recompile Clippy depuis ce dépôt, l'installe et le relance. Lancé par le bouton « Mettre à jour » des Réglages
# ou tout seul par Clippy quand le code a changé (auto_update dans main.rs).
$ErrorActionPreference = 'Stop'
$repo = Split-Path $PSScriptRoot -Parent
$exe = "$env:LOCALAPPDATA\Clippy\clippy.exe"
$Host.UI.RawUI.WindowTitle = 'Mise à jour de Clippy'

Wait-Process clippy -Timeout 30 -ErrorAction SilentlyContinue
try {
    git -C $repo pull --rebase --autostash
    if ($LASTEXITCODE) { throw "Récupération depuis GitHub impossible (conflit ?) : à régler avec Claude." }
    Push-Location "$repo\src-tauri"
    # Sans installeur : Clippy est déjà installé, on remplace juste l'exe (l'installeur ne sert qu'à la 1re installation).
    cargo tauri build --no-bundle
    if ($LASTEXITCODE) { throw "La compilation a échoué (code $LASTEXITCODE)." }
    Pop-Location
    $built = "$repo\src-tauri\target\release\clippy.exe"
    New-Item -ItemType Directory -Force "$repo\dist" | Out-Null
    Copy-Item $built "$repo\dist" -Force
    if (Test-Path $exe) { Copy-Item $built $exe -Force }
    else {
        cargo tauri build  # 1re installation sur ce PC : il faut l'installeur
        $setup = Get-ChildItem "$repo\src-tauri\target\release\bundle\nsis\*-setup.exe" | Sort-Object LastWriteTime | Select-Object -Last 1
        Copy-Item $setup.FullName "$repo\dist" -Force
        Start-Process $setup.FullName -ArgumentList '/S' -Wait
    }
    Start-Process $exe
} catch {
    Write-Host $_ -ForegroundColor Red
    Start-Process $exe  # relance l'ancienne version
    Read-Host 'Entrée pour fermer'
}
