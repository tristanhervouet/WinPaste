; Lance WinPaste automatiquement à la fin de l'installation, sans demander.
; RunAsUser démarre l'application avec les droits de l'utilisateur, pas ceux de l'installateur.
!macro NSIS_HOOK_POSTINSTALL
  nsis_tauri_utils::RunAsUser "$INSTDIR\${MAINBINARYNAME}.exe" "--show"
!macroend
