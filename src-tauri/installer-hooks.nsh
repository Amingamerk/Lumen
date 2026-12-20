; yt-dlp now ships as the yt-dlp folder. An upgrade leaves the single-file copy
; that older versions installed, so it is removed here.
!macro NSIS_HOOK_POSTINSTALL
  Delete "$INSTDIR\yt-dlp.exe"
!macroend
