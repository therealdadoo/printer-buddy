; Before an update or removal, the running app is asked to end by itself, so that it can say goodbye to
; the printers. A program that is only stopped keeps its place at a printer for about a minute.
!macro AskAppToQuit
  Push $R0
  Push $R1
  ${If} ${FileExists} "$INSTDIR\${MAINBINARYNAME}.exe"
  ClearErrors
  ; Windows does not let a program be written to while it runs.
  FileOpen $R0 "$INSTDIR\${MAINBINARYNAME}.exe" a
  ${If} ${Errors}
    Exec '"$INSTDIR\${MAINBINARYNAME}.exe" --quit'
    ${For} $R1 1 32
      Sleep 250
      ClearErrors
      FileOpen $R0 "$INSTDIR\${MAINBINARYNAME}.exe" a
      ${IfNot} ${Errors}
        FileClose $R0
        ${ExitFor}
      ${EndIf}
    ${Next}
  ${Else}
    FileClose $R0
  ${EndIf}
  ${EndIf}
  ClearErrors
  Pop $R1
  Pop $R0
!macroend
!macro NSIS_HOOK_PREINSTALL
  !insertmacro AskAppToQuit
!macroend
!macro NSIS_HOOK_PREUNINSTALL
  !insertmacro AskAppToQuit
!macroend
; Without this, Windows may go on showing the icon of an older version on the desktop.
!macro NSIS_HOOK_POSTINSTALL
  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0x1000, p 0, p 0)'
!macroend
