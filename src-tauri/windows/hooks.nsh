; GRAVITY — Graceful Tray & Background Monitor Shutdown Hooks for NSIS
; Signals a running or tray-hidden GRAVITY instance via GravitySingleInstanceIPCWindow
; (WM_GRAVITY_SHUTDOWN_FOR_INSTALLER = WM_APP + 43 = 32811) to stop background monitoring,
; cancel active scans/cleanup, run PRAGMA wal_checkpoint(TRUNCATE) on gravity.db, remove
; the system tray icon, and release the single-instance lock before files are modified.

!macro _GRAVITY_STOP_RUNNING_INSTANCE _LABEL_PREFIX
  Push $R0
  Push $R1

  FindWindow $R0 "GravitySingleInstanceIPCWindow" "GRAVITY_SINGLE_INSTANCE_com.gravity.storagedetective.v1"
  IntCmp $R0 0 _gravity_${_LABEL_PREFIX}_done

  DetailPrint "Stopping running GRAVITY background monitor and tray instance..."
  SendMessage $R0 32811 0 0 /TIMEOUT=5000

  StrCpy $R1 0
_gravity_${_LABEL_PREFIX}_wait_loop:
  FindWindow $R0 "GravitySingleInstanceIPCWindow" "GRAVITY_SINGLE_INSTANCE_com.gravity.storagedetective.v1"
  IntCmp $R0 0 _gravity_${_LABEL_PREFIX}_settled
  IntOp $R1 $R1 + 1
  IntCmp $R1 25 _gravity_${_LABEL_PREFIX}_done _gravity_${_LABEL_PREFIX}_sleep _gravity_${_LABEL_PREFIX}_done
_gravity_${_LABEL_PREFIX}_sleep:
  Sleep 200
  Goto _gravity_${_LABEL_PREFIX}_wait_loop

_gravity_${_LABEL_PREFIX}_settled:
  Sleep 350

_gravity_${_LABEL_PREFIX}_done:
  Pop $R1
  Pop $R0
!macroend

!macro NSIS_HOOK_PREINSTALL
  !insertmacro _GRAVITY_STOP_RUNNING_INSTANCE "preinstall"
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  !insertmacro _GRAVITY_STOP_RUNNING_INSTANCE "preuninstall"
!macroend
