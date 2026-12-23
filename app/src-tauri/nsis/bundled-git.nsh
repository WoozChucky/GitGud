; bundled-git.nsh - optional bundled Git for Windows install step
; (Phase 6 part 6n).
;
; Wired through `bundle > windows > nsis > installerHooks` in
; tauri.conf.json (path relative to the Tauri directory - the bundler
; cwd, tauri-cli bundle.rs:149). The installer template includes this
; file before its own definitions, so a hook may only rely on TAURIDIR
; plus the includes the template loads above it (MUI2, LogicLib,
; FileFunc, StrFunc) - everything here is self-contained.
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
; extracted by gud-unzip.exe into $INSTDIR\git. Any failure is
; non-fatal: the app resolves a system git first and only falls back
; to the bundled copy, so a bundled-git problem must not kill the
; install (no Abort).
;
; PREUNINSTALL: the template deletes only files it installed itself,
; so the untracked $INSTDIR\git tree is removed here - before its
; `RMDir "$INSTDIR"` (no /r) - so the install dir still removes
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

!macro NSIS_HOOK_POSTINSTALL
  StrCpy $BundledGitSkip 0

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
    ; Clean upgrade: the template never clears $INSTDIR, so stale
    ; files from an older MinGit would otherwise linger.
    RMDir /r "$INSTDIR\git"

    ; Stage the pinned zip into the plugin dir (auto-cleaned on exit).
    ; InitPluginsDir first: $PLUGINSDIR is not initialized unless a
    ; macro asks for it (the InstallOptions pattern), and an empty
    ; $PLUGINSDIR would silently re-target the File below at the
    ; current outpath.
    InitPluginsDir
    File "/oname=$PLUGINSDIR\mingit.zip" "${TAURIDIR}\bundled-git\${BUNDLED_GIT_ZIP_NAME}"

    ; Extract through the gud-unzip helper (a resource, copied by the
    ; template before this hook runs). A non-zero exit means "bundled
    ; git unavailable": drop any partial tree and carry on - the app
    ; falls back to a system git. Never Abort the install over this.
    ExecWait '"$INSTDIR\gud-unzip.exe" "$PLUGINSDIR\mingit.zip" "$INSTDIR\git"' $BundledGitExit
    ${If} $BundledGitExit == 0
      DetailPrint "Bundled Git installed."
    ${Else}
      DetailPrint "Bundled Git installation failed (exit code $BundledGitExit); the app will use a system Git."
      RMDir /r "$INSTDIR\git"
    ${EndIf}

  BundledGitDone:
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  ; The template deletes only what it installed itself; the git tree
  ; is untracked. Remove it before its `RMDir "$INSTDIR"` (no /r) so
  ; the install directory still removes cleanly.
  RMDir /r "$INSTDIR\git"
!macroend

!endif