; bundled-git.nsh - what GitGud adds to the installer: closing its other
; programs before files are replaced, and the optional bundled Git for
; Windows install step (Phase 6 part 6n).
;
; Wired through `bundle > windows > nsis > installerHooks` in
; tauri.conf.json (path relative to the Tauri directory - the bundler
; cwd, tauri-cli bundle.rs:149). The installer template includes this
; file before its own definitions, so a hook may only rely on TAURIDIR
; plus the includes the template loads above it (MUI2, LogicLib,
; FileFunc, StrFunc) - everything here is self-contained.
;
; PREINSTALL, and the start of PREUNINSTALL: the template closes only
; gitgud.exe. Any other program of ours that runs keeps its file locked.
; A silent installer then skips that file and still ends with 0, so an
; old program would stay next to new ones. CheckIfAppIsRunning is the
; template's own check: silent and passive installers close the program,
; others ask first.
;
; POSTINSTALL (runs after the template copied the resources, so
; gud-unzip.exe is already at $INSTDIR):
;   1. /NOBUNDLEDGIT (any mode) - skip; system git only.
;   2. ${Silent} - install without asking (deterministic for scripted
;      deploys; a silent installer cannot show a prompt;
;      /NOBUNDLEDGIT is the opt-out).
;   3. /UPDATE (the app updating itself) - refresh the bundled copy when
;      there is one, never ask: the user decided at the first install.
;   4. GUI (incl. passive) - ask, default yes (MB_DEFBUTTON1).
; The pinned zip is staged into $PLUGINSDIR (auto-cleaned) and
; extracted by gud-unzip.exe into $INSTDIR\git.new, which then takes
; the place of $INSTDIR\git. The copy that is there stays in git.old
; until that worked: an update that cannot unpack or replace it must
; not leave the user without Git. Any failure is non-fatal: the app
; resolves a system git first and only falls back to the bundled copy,
; so a bundled-git problem must not kill the install (no Abort).
;
; PREUNINSTALL, after closing: the template deletes only files it
; installed itself, so the untracked $INSTDIR\git tree, and what a
; stopped update left of git.new and git.old, is removed here - before
; its `RMDir "$INSTDIR"` (no /r) - so the install dir still removes
; cleanly.
;
; Prompt strings are English-only on purpose: the installer UI sits
; outside the app's i18n system.

!ifndef GITGUD_BUNDLED_GIT_NSH_INCLUDED
!define GITGUD_BUNDLED_GIT_NSH_INCLUDED

; Pinned archive name - keep in sync with tools/fetch-bundled-git.ps1.
; A missing file fails makensis with a clear "file not found"; the
; fetch script is the documented build prerequisite.
!define BUNDLED_GIT_ZIP_NAME "MinGit-2.56.1.2-64-bit.zip"

Var BundledGitArgs        ; scratch: raw command-line parameters
Var BundledGitFlagValue   ; scratch: /NOBUNDLEDGIT value
Var BundledGitSkip        ; 1 = do not install bundled git
Var BundledGitExit        ; scratch: gud-unzip exit code
Var BundledGitTry         ; scratch: attempts to rename git.new

; A program added to the installer has to be added here. gitgud-native.exe
; is not part of it yet, but a newer version may have left one.
!macro GITGUD_CLOSE exe
  ${If} ${FileExists} "$INSTDIR\${exe}"
    !insertmacro CheckIfAppIsRunning "$INSTDIR\${exe}" "${PRODUCTNAME}"
  ${EndIf}
!macroend

!macro GITGUD_CLOSE_ALL
  !insertmacro GITGUD_CLOSE "gitgud-native.exe"
  !insertmacro GITGUD_CLOSE "gud-askpass.exe"
  !insertmacro GITGUD_CLOSE "gud-seqeditor.exe"
  !insertmacro GITGUD_CLOSE "gud-editor.exe"
  !insertmacro GITGUD_CLOSE "gud-unzip.exe"
!macroend

!macro NSIS_HOOK_PREINSTALL
  !insertmacro GITGUD_CLOSE_ALL
!macroend

!macro NSIS_HOOK_POSTINSTALL
  StrCpy $BundledGitSkip 0

  ; An installer that was stopped between the two renames below leaves
  ; the only copy in git.old: put it back. That fails while a program
  ; has a file in it open; git.old then stays for the next installer,
  ; because RMDir /r would delete every file but the open one.
  ${IfNot} ${FileExists} "$INSTDIR\git\*.*"
    Rename "$INSTDIR\git.old" "$INSTDIR\git"
  ${EndIf}
  ${If} ${FileExists} "$INSTDIR\git\*.*"
    RMDir /r "$INSTDIR\git.old"
  ${EndIf}
  RMDir /r "$INSTDIR\git.new"

  ; 1. /NOBUNDLEDGIT wins over everything. The hook parses
  ;    its own flag: GetOptions leaves the error flag set when the
  ;    option is absent, so ${IfNot} ${Errors} is the presence test
  ;    (the template itself re-parses its args the same way).
  ClearErrors
  ${GetParameters} $BundledGitArgs
  ${GetOptions} $BundledGitArgs "/NOBUNDLEDGIT" $BundledGitFlagValue
  ${IfNot} ${Errors}
    StrCpy $BundledGitSkip 1
  ${EndIf}

  ${If} $BundledGitSkip == 1
    Goto BundledGitDone
  ${EndIf}

  ; 3. An update keeps the choice made at the first install.
  ClearErrors
  ${GetOptions} $BundledGitArgs "/UPDATE" $BundledGitFlagValue
  ${IfNot} ${Errors}
    ${If} ${FileExists} "$INSTDIR\git\cmd\git.exe"
      Goto BundledGitInstall
    ${EndIf}
    Goto BundledGitDone
  ${EndIf}

  ; 2. Silent: install without asking.
  ${If} ${Silent}
    Goto BundledGitInstall
  ; 4. GUI (incl. passive): ask. Default yes; NO jumps past the
  ;    install, YES falls through to it.
  ${Else}
    MessageBox MB_YESNO|MB_DEFBUTTON1|MB_ICONQUESTION "GitGud can install a minimal copy of Git for Windows next to the app (~130 MB of disk space). An existing system Git installation takes precedence.$\n$\nInstall the bundled copy of Git?" IDNO BundledGitDone
  ${EndIf}

  BundledGitInstall:
    ; Stage the pinned zip into the plugin dir (auto-cleaned on exit).
    ; InitPluginsDir first: $PLUGINSDIR is not initialized unless a
    ; macro asks for it (the InstallOptions pattern), and an empty
    ; $PLUGINSDIR would silently re-target the File below at the
    ; current outpath.
    InitPluginsDir
    File "/oname=$PLUGINSDIR\mingit.zip" "${TAURIDIR}\bundled-git\${BUNDLED_GIT_ZIP_NAME}"

    ; Extract through the gud-unzip helper (a resource, copied by the
    ; template before this hook runs), next to the copy in use. A
    ; non-zero exit leaves that copy alone. Never Abort the install
    ; over this.
    ExecWait '"$INSTDIR\gud-unzip.exe" "$PLUGINSDIR\mingit.zip" "$INSTDIR\git.new"' $BundledGitExit
    ${If} $BundledGitExit == 0
      ; The whole folder changes places, so no file of an older MinGit
      ; lingers. Renaming fails while a program has a file in it open.
      ClearErrors
      ${If} ${FileExists} "$INSTDIR\git\*.*"
        Rename "$INSTDIR\git" "$INSTDIR\git.old"
      ${EndIf}
      ${If} ${Errors}
        DetailPrint "The bundled Git is in use; keeping the copy that is there."
      ${Else}
        ; A virus scanner may still be reading the new files: try for
        ; five seconds.
        ${For} $BundledGitTry 1 20
          Rename "$INSTDIR\git.new" "$INSTDIR\git"
          ${If} ${FileExists} "$INSTDIR\git\*.*"
            ${ExitFor}
          ${EndIf}
          Sleep 250
        ${Next}
        ${If} ${FileExists} "$INSTDIR\git\*.*"
          DetailPrint "Bundled Git installed."
          RMDir /r "$INSTDIR\git.old"
        ${Else}
          DetailPrint "The new bundled Git could not be put in place; keeping the copy from before, if there was one."
          Rename "$INSTDIR\git.old" "$INSTDIR\git"
        ${EndIf}
      ${EndIf}
    ${Else}
      DetailPrint "The bundled Git could not be unpacked (exit code $BundledGitExit); keeping the copy from before, if there was one."
    ${EndIf}
    RMDir /r "$INSTDIR\git.new"

  BundledGitDone:
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  !insertmacro GITGUD_CLOSE_ALL

  ; The template deletes only what it installed itself; these trees
  ; are untracked. Remove them before its `RMDir "$INSTDIR"` (no /r)
  ; so the install directory still removes cleanly.
  RMDir /r "$INSTDIR\git"
  RMDir /r "$INSTDIR\git.new"
  RMDir /r "$INSTDIR\git.old"
!macroend

!endif