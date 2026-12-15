use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::mem::zeroed;
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ACCESS_DENIED, HWND, LPARAM, LRESULT, WAIT_ABANDONED,
    WAIT_OBJECT_0, WAIT_TIMEOUT, WPARAM,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    FindWindowExW, FindWindowW, GetMessageW, GetWindowLongPtrW, GetWindowThreadProcessId, IsIconic,
    MessageBoxW, PostMessageW, PostQuitMessage, RegisterClassW, RegisterWindowMessageW,
    SendMessageTimeoutW, SetForegroundWindow, SetWindowLongPtrW, ShowWindow, TranslateMessage,
    ASFW_ANY, GWLP_USERDATA, MB_ICONERROR, MB_OK, MSG, SMTO_ABORTIFHUNG, SW_RESTORE, SW_SHOW,
    WM_APP, WM_CLOSE, WM_DESTROY, WM_ENDSESSION, WM_NCDESTROY, WM_QUERYENDSESSION, WNDCLASSW,
};

use crate::platform::instance::{
    ActivateExistingCallback, InstanceInitOutcome, ShutdownExistingCallback, SingleInstanceHandle,
};

pub const DEFAULT_INSTANCE_KEY: &str = "com.gravity.storagedetective.v1";
/// Custom Win32 message (`32811`) sent by GRAVITY's NSIS pre-install/pre-uninstall hooks
/// (`windows/hooks.nsh`) and `--shutdown-existing` CLI flag to stop a tray-resident instance
/// gracefully (checkpointing SQLite WAL and removing the tray icon) before binary replacement.
pub const WM_GRAVITY_SHUTDOWN_FOR_INSTALLER: u32 = WM_APP + 43;

/// Ensures a native Win32 top-level window is shown, unminimized, and brought to the foreground
/// even if the windowing wrapper's cached visibility state was out of sync.
pub fn force_show_and_focus_hwnd(raw_hwnd: isize) {
    if raw_hwnd == 0 {
        return;
    }
    let hwnd = raw_hwnd as HWND;
    // SAFETY: `hwnd` is obtained from Tauri's live `"main"` WebviewWindow on the main UI thread.
    unsafe {
        if IsIconic(hwnd) != 0 {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        } else {
            let _ = ShowWindow(hwnd, SW_SHOW);
        }
        let _ = SetForegroundWindow(hwnd);
    }
}

const INSTANCE_WINDOW_CLASS: &str = "GravitySingleInstanceIPCWindow";
const ACTIVATE_MESSAGE_NAME: &str = "GRAVITY_WM_ACTIVATE_EXISTING_INSTANCE_V1";
const FALLBACK_ACTIVATE_MSG: u32 = WM_APP + 42;
const ACTIVATE_ACK_ACCEPTED: usize = 1;
const MAX_HANDOFF_ATTEMPTS: usize = 20;
const HANDOFF_RETRY_SLEEP_MS: u64 = 50;

struct SharedInstanceState {
    activate_msg: u32,
    activate_cb: Option<ActivateExistingCallback>,
    shutdown_cb: Option<ShutdownExistingCallback>,
    pending_activation: bool,
    pending_external_shutdown: bool,
    self_initiated_close: bool,
    shutting_down: bool,
}

enum WorkerInitSignal {
    AcquiredPrimary,
    OwnedByOther,
    OsError(io::Error),
}

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn mutex_name_for_key(instance_key: &str) -> String {
    format!("Local\\{instance_key}.SingleInstanceMutex")
}

fn window_title_for_key(instance_key: &str) -> String {
    format!("GRAVITY_SINGLE_INSTANCE_{instance_key}")
}

fn resolve_activate_message_id() -> u32 {
    let msg_w = to_wide_null(ACTIVATE_MESSAGE_NAME);
    // SAFETY: RegisterWindowMessageW accepts a NUL-terminated UTF-16 string and returns a
    // session-wide message identifier (or 0 on failure).
    let id = unsafe { RegisterWindowMessageW(msg_w.as_ptr()) };
    if id != 0 {
        id
    } else {
        FALLBACK_ACTIVATE_MSG
    }
}

unsafe extern "system" fn instance_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: GWLP_USERDATA holds either 0 or a valid pointer to `Arc<Mutex<SharedInstanceState>>`
    // allocated after CreateWindowExW and freed during WM_NCDESTROY on this same thread.
    let user_ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) };

    if msg == WM_NCDESTROY {
        if user_ptr != 0 {
            // SAFETY: Reclaiming the per-HWND heap allocation once during final window teardown.
            unsafe {
                let _ = SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                drop(Box::from_raw(
                    user_ptr as *mut Arc<Mutex<SharedInstanceState>>,
                ));
            }
        }
        // SAFETY: Default window procedure for final teardown.
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }

    if user_ptr != 0 {
        // SAFETY: `user_ptr` remains valid until WM_NCDESTROY runs on this owning thread.
        let shared = unsafe { &*(user_ptr as *const Arc<Mutex<SharedInstanceState>>) };

        let activate_msg = shared.lock().ok().map(|g| g.activate_msg).unwrap_or(0);
        if activate_msg != 0 && msg == activate_msg {
            let maybe_cb = match shared.lock() {
                Ok(mut guard) => {
                    if guard.shutting_down {
                        return 0;
                    }
                    if let Some(ref cb) = guard.activate_cb {
                        Some(Arc::clone(cb))
                    } else {
                        guard.pending_activation = true;
                        None
                    }
                }
                Err(_) => return 0,
            };

            if let Some(cb) = maybe_cb {
                cb();
            }
            return ACTIVATE_ACK_ACCEPTED as LRESULT;
        }

        if msg == WM_GRAVITY_SHUTDOWN_FOR_INSTALLER {
            let maybe_shutdown_cb = match shared.lock() {
                Ok(mut guard) => {
                    if guard.shutting_down {
                        return ACTIVATE_ACK_ACCEPTED as LRESULT;
                    }
                    guard.shutting_down = true;
                    guard.pending_activation = false;
                    if let Some(ref cb) = guard.shutdown_cb {
                        Some(Arc::clone(cb))
                    } else {
                        guard.pending_external_shutdown = true;
                        None
                    }
                }
                Err(_) => return 0,
            };
            if let Some(cb) = maybe_shutdown_cb {
                cb();
            }
            return ACTIVATE_ACK_ACCEPTED as LRESULT;
        }
    }

    match msg {
        WM_QUERYENDSESSION => 1,
        WM_ENDSESSION => {
            if wparam != 0 && user_ptr != 0 {
                // SAFETY: `user_ptr` remains valid until WM_NCDESTROY.
                let shared = unsafe { &*(user_ptr as *const Arc<Mutex<SharedInstanceState>>) };
                let maybe_shutdown_cb = shared.lock().ok().and_then(|mut guard| {
                    if guard.shutting_down {
                        return None;
                    }
                    guard.shutting_down = true;
                    guard.pending_activation = false;
                    guard.shutdown_cb.as_ref().map(Arc::clone)
                });
                if let Some(cb) = maybe_shutdown_cb {
                    cb();
                }
            }
            0
        }
        WM_CLOSE => {
            let mut external_shutdown_cb: Option<ShutdownExistingCallback> = None;
            if user_ptr != 0 {
                // SAFETY: `user_ptr` is valid prior to WM_NCDESTROY.
                let shared = unsafe { &*(user_ptr as *const Arc<Mutex<SharedInstanceState>>) };
                if let Ok(mut guard) = shared.lock() {
                    let was_self = guard.self_initiated_close;
                    let already_shutting_down = guard.shutting_down;
                    guard.shutting_down = true;
                    guard.pending_activation = false;
                    if !was_self && !already_shutting_down {
                        if let Some(ref cb) = guard.shutdown_cb {
                            external_shutdown_cb = Some(Arc::clone(cb));
                        } else {
                            guard.pending_external_shutdown = true;
                        }
                    }
                }
            }
            if let Some(cb) = external_shutdown_cb {
                cb();
            }
            // SAFETY: DestroyWindow runs on the owning Win32 thread.
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            0
        }
        WM_DESTROY => {
            // SAFETY: Exits the GetMessageW loop on this dedicated IPC thread.
            unsafe {
                PostQuitMessage(0);
            }
            0
        }
        // SAFETY: Delegate standard messages to DefWindowProcW.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn try_signal_existing_primary(instance_key: &str, activate_msg: u32, force_post: bool) -> bool {
    let class_w = to_wide_null(INSTANCE_WINDOW_CLASS);
    let title_w = to_wide_null(&window_title_for_key(instance_key));

    // SAFETY: FindWindowExW searches top-level windows matching exact NUL-terminated class and title.
    let hwnd = unsafe { FindWindowExW(null_mut(), null_mut(), class_w.as_ptr(), title_w.as_ptr()) };
    if hwnd.is_null() {
        return false;
    }

    // Grant foreground activation permission to the running primary process so Windows 10/11
    // allows it to bring its restored main window to the front from the system tray.
    // SAFETY: GetWindowThreadProcessId writes the owning PID of `hwnd` into `primary_pid`.
    unsafe {
        let mut primary_pid: u32 = 0;
        let _ = GetWindowThreadProcessId(hwnd, &mut primary_pid);
        if primary_pid != 0 {
            let _ = AllowSetForegroundWindow(primary_pid);
        } else {
            let _ = AllowSetForegroundWindow(ASFW_ANY);
        }
    }

    let mut ack: usize = 0;
    // SAFETY: SendMessageTimeoutW delivers `activate_msg` with a bounded 1.5s timeout so a busy target
    // cannot hang the secondary launcher.
    let sent =
        unsafe { SendMessageTimeoutW(hwnd, activate_msg, 0, 0, SMTO_ABORTIFHUNG, 1_500, &mut ack) };
    if sent != 0 && ack == ACTIVATE_ACK_ACCEPTED {
        return true;
    }

    if force_post {
        // SAFETY: Best-effort asynchronous activation message when timeout expired.
        unsafe {
            let _ = PostMessageW(hwnd, activate_msg, 0, 0);
        }
        return true;
    }

    false
}

/// Logs a fatal single-instance initialization error to `<LOCALAPPDATA>\com.gravity.storagedetective\logs\startup-error.log`
/// and displays a native error box ONLY if an interactive Explorer shell desktop (`Shell_TrayWnd`) is present,
/// allowing the caller to fail closed before opening SQLite or file-move subsystems.
pub fn report_fatal_single_instance_failure(err: &io::Error) {
    let msg = format!(
        "GRAVITY could not acquire or verify its single-instance lock ({err}). \
Startup was aborted to protect local database and quarantine integrity."
    );

    if let Some(local_app_data) = std::env::var_os("LOCALAPPDATA") {
        let log_dir = PathBuf::from(local_app_data)
            .join("com.gravity.storagedetective")
            .join("logs");
        if fs::create_dir_all(&log_dir).is_ok() {
            if let Ok(mut file) = OpenOptions::new()
                .create(true)
                .append(true)
                .open(log_dir.join("startup-error.log"))
            {
                let ts = chrono::Utc::now().to_rfc3339();
                let _ = writeln!(file, "[{ts}] [FATAL] [startup.instance] {msg}");
            }
        }
    }

    let tray_cls = to_wide_null("Shell_TrayWnd");
    // SAFETY: Probes whether the current desktop hosts an interactive Explorer taskbar before showing MessageBoxW
    // so headless/CI desktops never block on a modal dialog.
    let has_interactive_shell = unsafe { !FindWindowW(tray_cls.as_ptr(), null()).is_null() };
    if has_interactive_shell {
        let title_w = to_wide_null("GRAVITY — Startup Aborted");
        let body_w = to_wide_null(&msg);
        // SAFETY: Both UTF-16 buffers are NUL-terminated and live for the synchronous MessageBoxW call.
        unsafe {
            let _ = MessageBoxW(
                null_mut(),
                body_w.as_ptr(),
                title_w.as_ptr(),
                MB_OK | MB_ICONERROR,
            );
        }
    }
}

pub struct WindowsSingleInstance {
    hwnd_raw: Arc<AtomicIsize>,
    owns_lock: Arc<AtomicBool>,
    shared: Arc<Mutex<SharedInstanceState>>,
    worker: Mutex<Option<JoinHandle<()>>>,
}

impl WindowsSingleInstance {
    /// Ensures at most one GRAVITY instance owns the per-session lock for `instance_key`.
    /// If another instance is already active, signals it to restore and focus its window and
    /// returns `InstanceInitOutcome::SecondaryActivated` before opening SQLite, monitoring, or tray.
    pub fn acquire_or_activate(instance_key: &str) -> io::Result<InstanceInitOutcome> {
        let activate_msg = resolve_activate_message_id();

        for attempt in 0..MAX_HANDOFF_ATTEMPTS {
            let shared = Arc::new(Mutex::new(SharedInstanceState {
                activate_msg,
                activate_cb: None,
                shutdown_cb: None,
                pending_activation: false,
                pending_external_shutdown: false,
                self_initiated_close: false,
                shutting_down: false,
            }));
            let hwnd_raw = Arc::new(AtomicIsize::new(0));
            let owns_lock = Arc::new(AtomicBool::new(false));
            let (init_tx, init_rx) = mpsc::sync_channel::<WorkerInitSignal>(1);

            let key_owned = instance_key.to_string();
            let shared_for_thread = Arc::clone(&shared);
            let hwnd_for_thread = Arc::clone(&hwnd_raw);
            let owns_for_thread = Arc::clone(&owns_lock);

            let handle = thread::Builder::new()
                .name("gravity-single-instance".into())
                .spawn(move || {
                    let mutex_w = to_wide_null(&mutex_name_for_key(&key_owned));
                    let class_w = to_wide_null(INSTANCE_WINDOW_CLASS);
                    let title_w = to_wide_null(&window_title_for_key(&key_owned));

                    // Acquire AND release the Win32 kernel mutex on this dedicated thread so
                    // Win32 thread-affinity rules for `ReleaseMutex` hold both in production and tests.
                    // SAFETY: CreateMutexW with null security attributes and NUL-terminated UTF-16 name.
                    let mutex_handle = unsafe { CreateMutexW(null(), 0, mutex_w.as_ptr()) };
                    if mutex_handle.is_null() {
                        // SAFETY: GetLastError reads the calling thread's Win32 error code.
                        let code = unsafe { GetLastError() };
                        if code == ERROR_ACCESS_DENIED {
                            let _ = init_tx.send(WorkerInitSignal::OwnedByOther);
                        } else {
                            let _ = init_tx.send(WorkerInitSignal::OsError(
                                io::Error::from_raw_os_error(code as i32),
                            ));
                        }
                        return;
                    }

                    // SAFETY: Zero-timeout probe acquires ownership immediately if unowned or abandoned.
                    let wait_rc = unsafe { WaitForSingleObject(mutex_handle, 0) };
                    if wait_rc == WAIT_TIMEOUT {
                        // SAFETY: Closing our unowned handle reference immediately.
                        unsafe {
                            let _ = CloseHandle(mutex_handle);
                        }
                        let _ = init_tx.send(WorkerInitSignal::OwnedByOther);
                        return;
                    }

                    if wait_rc != WAIT_OBJECT_0 && wait_rc != WAIT_ABANDONED {
                        let err = io::Error::last_os_error();
                        // SAFETY: Closing handle on unexpected wait failure.
                        unsafe {
                            let _ = CloseHandle(mutex_handle);
                        }
                        let _ = init_tx.send(WorkerInitSignal::OsError(err));
                        return;
                    }

                    // We now own `mutex_handle` on this thread. Create the hidden IPC window before
                    // signaling readiness to the caller so handoff messages are immediately deliverable.
                    // SAFETY: Standard Win32 window class registration, hidden window creation, and
                    // message loop confined to this owning thread.
                    unsafe {
                        let hinstance = GetModuleHandleW(null());
                        let mut wc: WNDCLASSW = zeroed();
                        wc.lpfnWndProc = Some(instance_wnd_proc);
                        wc.hInstance = hinstance;
                        wc.lpszClassName = class_w.as_ptr();
                        let _ = RegisterClassW(&wc);

                        let hwnd = CreateWindowExW(
                            0,
                            class_w.as_ptr(),
                            title_w.as_ptr(),
                            0,
                            0,
                            0,
                            0,
                            0,
                            null_mut(),
                            null_mut(),
                            hinstance,
                            null(),
                        );
                        if hwnd.is_null() {
                            let err = io::Error::last_os_error();
                            let _ = ReleaseMutex(mutex_handle);
                            let _ = CloseHandle(mutex_handle);
                            let _ = init_tx.send(WorkerInitSignal::OsError(err));
                            return;
                        }

                        let user_box = Box::new(Arc::clone(&shared_for_thread));
                        let _ = SetWindowLongPtrW(
                            hwnd,
                            GWLP_USERDATA,
                            Box::into_raw(user_box) as isize,
                        );
                        hwnd_for_thread.store(hwnd as isize, Ordering::Release);
                        owns_for_thread.store(true, Ordering::Release);

                        if init_tx.send(WorkerInitSignal::AcquiredPrimary).is_err() {
                            owns_for_thread.store(false, Ordering::Release);
                            let _ = DestroyWindow(hwnd);
                            hwnd_for_thread.store(0, Ordering::Release);
                            let _ = ReleaseMutex(mutex_handle);
                            let _ = CloseHandle(mutex_handle);
                            return;
                        }

                        let mut msg: MSG = zeroed();
                        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                            let _ = TranslateMessage(&msg);
                            DispatchMessageW(&msg);
                        }

                        owns_for_thread.store(false, Ordering::Release);
                        hwnd_for_thread.store(0, Ordering::Release);
                        let _ = ReleaseMutex(mutex_handle);
                        let _ = CloseHandle(mutex_handle);
                    }
                })?;

            match init_rx.recv_timeout(Duration::from_secs(2)) {
                Ok(WorkerInitSignal::AcquiredPrimary) => {
                    let instance = Arc::new(Self {
                        hwnd_raw,
                        owns_lock,
                        shared,
                        worker: Mutex::new(Some(handle)),
                    });
                    return Ok(InstanceInitOutcome::Primary(instance));
                }
                Ok(WorkerInitSignal::OwnedByOther) => {
                    let _ = handle.join();
                    if try_signal_existing_primary(instance_key, activate_msg, false) {
                        return Ok(InstanceInitOutcome::SecondaryActivated);
                    }
                    if attempt + 1 < MAX_HANDOFF_ATTEMPTS {
                        thread::sleep(Duration::from_millis(HANDOFF_RETRY_SLEEP_MS));
                    }
                }
                Ok(WorkerInitSignal::OsError(err)) => {
                    let _ = handle.join();
                    return Err(err);
                }
                Err(_) => {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "Timed out initializing GRAVITY single-instance IPC listener.",
                    ));
                }
            }
        }

        // Another GRAVITY instance kept ownership across all retries; post best-effort activation
        // and refuse to start a duplicate database, monitor, or tray icon.
        let _ = try_signal_existing_primary(instance_key, activate_msg, true);
        Ok(InstanceInitOutcome::SecondaryActivated)
    }

    /// Probes whether the per-session kernel mutex for `instance_key` is currently unowned.
    fn is_instance_mutex_free(instance_key: &str) -> bool {
        let mutex_w = to_wide_null(&mutex_name_for_key(instance_key));
        // SAFETY: CreateMutexW opens or creates the named mutex; WaitForSingleObject(..., 0)
        // immediately releases + closes if acquired so no ownership is retained.
        unsafe {
            let handle = CreateMutexW(null(), 0, mutex_w.as_ptr());
            if handle.is_null() {
                return false;
            }
            let rc = WaitForSingleObject(handle, 0);
            if rc == WAIT_OBJECT_0 || rc == WAIT_ABANDONED {
                let _ = ReleaseMutex(handle);
                let _ = CloseHandle(handle);
                true
            } else {
                let _ = CloseHandle(handle);
                false
            }
        }
    }

    /// Signals a running (including tray-hidden) GRAVITY instance for `instance_key` to flush its
    /// SQLite WAL, remove its tray icon, and exit cleanly, polling up to `timeout` for lock release.
    /// Returns `Ok(false)` when no instance was running and `Ok(true)` once the existing instance exited.
    pub fn signal_existing_instance_shutdown(
        instance_key: &str,
        timeout: Duration,
    ) -> io::Result<bool> {
        let class_w = to_wide_null(INSTANCE_WINDOW_CLASS);
        let title_w = to_wide_null(&window_title_for_key(instance_key));

        // SAFETY: FindWindowExW searches top-level windows matching exact NUL-terminated class and title.
        let hwnd =
            unsafe { FindWindowExW(null_mut(), null_mut(), class_w.as_ptr(), title_w.as_ptr()) };
        if hwnd.is_null() && Self::is_instance_mutex_free(instance_key) {
            return Ok(false);
        }

        if !hwnd.is_null() {
            let mut ack: usize = 0;
            // SAFETY: Bounded SendMessageTimeoutW prevents blocking if target UI thread is busy.
            let sent = unsafe {
                SendMessageTimeoutW(
                    hwnd,
                    WM_GRAVITY_SHUTDOWN_FOR_INSTALLER,
                    0,
                    0,
                    SMTO_ABORTIFHUNG,
                    2_500,
                    &mut ack,
                )
            };
            if sent == 0 {
                // SAFETY: Asynchronous fallback wake for the target IPC window.
                unsafe {
                    let _ = PostMessageW(hwnd, WM_GRAVITY_SHUTDOWN_FOR_INSTALLER, 0, 0);
                }
            }
        }

        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            // SAFETY: Checks whether the hidden IPC window has been destroyed.
            let still_hwnd = unsafe {
                FindWindowExW(null_mut(), null_mut(), class_w.as_ptr(), title_w.as_ptr())
            };
            if still_hwnd.is_null() && Self::is_instance_mutex_free(instance_key) {
                return Ok(true);
            }
            thread::sleep(Duration::from_millis(40));
        }

        Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "Timed out waiting for existing GRAVITY instance to complete graceful shutdown.",
        ))
    }
}

impl SingleInstanceHandle for WindowsSingleInstance {
    fn is_exclusive_owner(&self) -> bool {
        self.owns_lock.load(Ordering::Acquire)
    }

    fn set_activate_callback(&self, cb: ActivateExistingCallback) {
        let fire_pending = if let Ok(mut guard) = self.shared.lock() {
            let pending = guard.pending_activation && !guard.shutting_down;
            guard.pending_activation = false;
            guard.activate_cb = Some(Arc::clone(&cb));
            pending
        } else {
            false
        };

        if fire_pending {
            cb();
        }
    }

    fn set_shutdown_callback(&self, cb: ShutdownExistingCallback) {
        let fire_pending = if let Ok(mut guard) = self.shared.lock() {
            let pending = guard.pending_external_shutdown;
            guard.pending_external_shutdown = false;
            guard.shutdown_cb = Some(Arc::clone(&cb));
            pending
        } else {
            false
        };

        if fire_pending {
            cb();
        }
    }

    fn shutdown(&self) {
        self.owns_lock.store(false, Ordering::Release);
        if let Ok(mut guard) = self.shared.lock() {
            guard.self_initiated_close = true;
            guard.shutting_down = true;
            guard.activate_cb = None;
            guard.shutdown_cb = None;
            guard.pending_activation = false;
            guard.pending_external_shutdown = false;
        }
        let raw = self.hwnd_raw.swap(0, Ordering::AcqRel);
        if raw != 0 {
            // SAFETY: PostMessageW safely wakes the owning IPC thread to destroy `hwnd` and release its mutex.
            unsafe {
                let _ = PostMessageW(raw as HWND, WM_CLOSE, 0, 0);
            }
        }
        if let Ok(mut guard) = self.worker.lock() {
            if let Some(handle) = guard.take() {
                if handle.thread().id() != thread::current().id() {
                    let _ = handle.join();
                }
            }
        }
    }
}

impl Drop for WindowsSingleInstance {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn enforces_single_primary_instance_and_restores_existing_window_on_secondary_launch() {
        let key = format!("com.gravity.test.single_instance.{}", std::process::id());

        let primary = match WindowsSingleInstance::acquire_or_activate(&key)
            .expect("acquire primary instance")
        {
            InstanceInitOutcome::Primary(handle) => handle,
            InstanceInitOutcome::SecondaryActivated => {
                panic!("expected first launch to become primary instance")
            }
        };

        // Secondary launch arriving BEFORE set_activate_callback is wired must still activate
        // the primary instance without starting a duplicate primary, firing as soon as callback wires.
        let early_second =
            WindowsSingleInstance::acquire_or_activate(&key).expect("early secondary launch");
        assert!(matches!(
            early_second,
            InstanceInitOutcome::SecondaryActivated
        ));

        let restore_calls = Arc::new(AtomicUsize::new(0));
        let restore_for_cb = Arc::clone(&restore_calls);
        primary.set_activate_callback(Arc::new(move || {
            restore_for_cb.fetch_add(1, Ordering::SeqCst);
        }));
        assert_eq!(
            restore_calls.load(Ordering::SeqCst),
            1,
            "buffered early secondary launch must trigger restore immediately upon callback registration"
        );

        // Subsequent secondary launch while running in tray triggers restore callback synchronously
        // and returns SecondaryActivated.
        let tray_relaunch =
            WindowsSingleInstance::acquire_or_activate(&key).expect("tray secondary launch");
        assert!(matches!(
            tray_relaunch,
            InstanceInitOutcome::SecondaryActivated
        ));
        assert_eq!(restore_calls.load(Ordering::SeqCst), 2);

        assert!(primary.is_exclusive_owner());

        // Shutting down primary ("Quit GRAVITY") releases the mutex so a fresh launch succeeds as Primary.
        primary.shutdown();
        assert!(!primary.is_exclusive_owner());

        let next_primary = WindowsSingleInstance::acquire_or_activate(&key)
            .expect("relaunch after quit must acquire primary");
        match next_primary {
            InstanceInitOutcome::Primary(handle) => handle.shutdown(),
            InstanceInitOutcome::SecondaryActivated => {
                panic!("expected relaunch after Quit GRAVITY to become primary instance")
            }
        }
    }

    #[test]
    fn installer_shutdown_signal_invokes_callback_and_releases_primary_lock() {
        let key = format!("com.gravity.test.installer_shutdown.{}", std::process::id());

        // When no instance is running, signaling shutdown is a clean no-op returning Ok(false).
        let none_running =
            WindowsSingleInstance::signal_existing_instance_shutdown(&key, Duration::from_secs(1))
                .expect("probe non-existent instance");
        assert!(!none_running);

        let primary = match WindowsSingleInstance::acquire_or_activate(&key)
            .expect("acquire primary for upgrade simulation")
        {
            InstanceInitOutcome::Primary(handle) => handle,
            InstanceInitOutcome::SecondaryActivated => {
                panic!("expected primary acquisition")
            }
        };

        let shutdown_calls = Arc::new(AtomicUsize::new(0));
        let calls_for_cb = Arc::clone(&shutdown_calls);
        let primary_for_cb = Arc::clone(&primary);
        primary.set_shutdown_callback(Arc::new(move || {
            calls_for_cb.fetch_add(1, Ordering::SeqCst);
            let guard = Arc::clone(&primary_for_cb);
            let _ = thread::spawn(move || {
                guard.shutdown();
            });
        }));

        let stopped =
            WindowsSingleInstance::signal_existing_instance_shutdown(&key, Duration::from_secs(3))
                .expect("signal running tray instance to shut down for installer");
        assert!(stopped, "expected running primary to acknowledge and exit");
        assert_eq!(shutdown_calls.load(Ordering::SeqCst), 1);
        assert!(!primary.is_exclusive_owner());

        // Upgraded binary launching immediately afterwards must acquire Primary cleanly.
        let upgraded = WindowsSingleInstance::acquire_or_activate(&key)
            .expect("upgraded launch after installer shutdown");
        match upgraded {
            InstanceInitOutcome::Primary(handle) => handle.shutdown(),
            InstanceInitOutcome::SecondaryActivated => {
                panic!("expected upgraded binary to acquire primary ownership")
            }
        }
    }
}
