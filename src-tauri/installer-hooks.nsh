; Dépendances installées avec Clippy. WebView2 est déjà géré par l'installeur Tauri.
!macro NSIS_HOOK_POSTINSTALL
  ; ffmpeg (capture et encodage) : par winget s'il n'est ni dans le PATH ni déjà installé par winget.
  nsExec::ExecToStack 'cmd /c where ffmpeg'
  Pop $0
  Pop $1
  StrCmp $0 "0" clippy_ffmpeg_ok
  IfFileExists "$LOCALAPPDATA\Microsoft\WinGet\Links\ffmpeg.exe" clippy_ffmpeg_ok
  DetailPrint "Installation de ffmpeg (winget, environ 1 min)..."
  nsExec::ExecToLog 'winget install -e --id Gyan.FFmpeg --silent --accept-source-agreements --accept-package-agreements'
  Pop $0
  clippy_ffmpeg_ok:
!macroend
