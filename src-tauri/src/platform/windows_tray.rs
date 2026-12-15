use std::collections::VecDeque;
use std::mem::zeroed;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP,
    NIIF_RESPECT_QUIET_TIME, NIIF_WARNING, NIM_ADD, NIM_DELETE, NIM_MODIFY, NIM_SETVERSION,
    NIN_BALLOONUSERCLICK, NIN_SELECT, NOTIFYICONDATAW, NOTIFYICON_VERSION_4,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    DispatchMessageW, GetCursorPos, GetMessageW, GetWindowLongPtrW, LoadIconW, LoadImageW,
    PostMessageW, PostQuitMessage, RegisterClassW, RegisterWindowMessageW, SetForegroundWindow,
    SetWindowLongPtrW, TrackPopupMenu, TranslateMessage, GWLP_USERDATA, HICON, IDI_APPLICATION,
    IMAGE_ICON, LR_DEFAULTSIZE, LR_SHARED, MF_DISABLED, MF_GRAYED, MF_SEPARATOR, MF_STRING, MSG,
    TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_APP, WM_CLOSE,
    WM_CONTEXTMENU, WM_DESTROY, WM_LBUTTONUP, WM_NCDESTROY, WM_NULL, WM_RBUTTONUP, WNDCLASSW,
};

use crate::domain::monitoring::{StorageDropAlert, TrayMenuState};
use crate::logging::BoundedLogger;
use crate::platform::tray::{TrayAction, TrayBridge};

const TRAY_ICON_UID: u32 = 1;
const WIN32_NIN_KEYSELECT: u32 = NIN_SELECT | 1;
const WM_TRAY_CALLBACK: u32 = WM_APP + 1;
const WM_TRAY_SYNC: u32 = WM_APP + 2;
const WM_TRAY_NOTIFY: u32 = WM_APP + 3;

const ID_OPEN_APP: usize = 1001;
const ID_OPEN_ALERT: usize = 1002;
const ID_CHECK_NOW: usize = 1003;
const ID_TOGGLE_PAUSE: usize = 1004;
const ID_QUIT_APP: usize = 1005;

pub(crate) trait TrayShellOps: Send + Sync {
    unsafe fn register_or_modify(
        &self,
        hwnd: HWND,
        hicon: HICON,
        tooltip: &str,
        add_new: bool,
    ) -> (bool, bool);
    unsafe fn show_toast(&self, hwnd: HWND, hicon: HICON, tooltip: &str, title: &str, body: &str);
    unsafe fn delete(&self, hwnd: HWND);
}

struct Win32TrayShellOps;

impl TrayShellOps for Win32TrayShellOps {
    unsafe fn register_or_modify(
        &self,
        hwnd: HWND,
        hicon: HICON,
        tooltip: &str,
        add_new: bool,
    ) -> (bool, bool) {
        // SAFETY: Forwarded with valid `hwnd` and `hicon` on the owning Win32 thread.
        unsafe { register_or_modify_tray_icon(hwnd, hicon, tooltip, add_new) }
    }

    unsafe fn show_toast(&self, hwnd: HWND, hicon: HICON, tooltip: &str, title: &str, body: &str) {
        // SAFETY: Forwarded with valid `hwnd` and `hicon` on the owning Win32 thread.
        unsafe { show_tray_toast(hwnd, hicon, tooltip, title, body) }
    }

    unsafe fn delete(&self, hwnd: HWND) {
        // SAFETY: Forwarded with valid `hwnd` on the owning Win32 thread.
        unsafe { delete_tray_icon(hwnd) }
    }
}

struct PendingToast {
    title: String,
    body: String,
    volume_id: String,
    alert_id: String,
}

struct SharedTrayHostState {
    menu_state: TrayMenuState,
    pending_toasts: VecDeque<PendingToast>,
    last_toast_target: Option<(String, String)>,
    action_cb: Arc<dyn Fn(TrayAction) + Send + Sync>,
    shell_ops: Arc<dyn TrayShellOps>,
    tray_available: Arc<AtomicBool>,
    logger: Arc<BoundedLogger>,
    taskbar_created_msg: u32,
    icon_handle: isize,
    is_registered: bool,
    is_v4: bool,
    in_context_menu: bool,
    shutdown_requested: bool,
}

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn escape_menu_ampersands(s: &str) -> String {
    s.replace('&', "&&")
}

fn copy_wide_fixed<const N: usize>(dest: &mut [u16; N], text: &str) {
    dest.fill(0);
    if N == 0 {
        return;
    }
    let max_units = N - 1;
    for (count, unit) in text.encode_utf16().enumerate() {
        if unit == 0 || count >= max_units {
            break;
        }
        // Avoid leaving an unpaired high surrogate at the end of a truncated UTF-16 buffer
        if count + 1 == max_units && (0xD800..=0xDBFF).contains(&unit) {
            break;
        }
        dest[count] = unit;
    }
}

fn load_app_icon() -> HICON {
    // SAFETY: GetModuleHandleW(null()) retrieves the current executable's HINSTANCE without
    // incrementing refcounts. LoadImageW probes resource ordinal 1 (embedded by tauri-winres)
    // with LR_SHARED; if absent (e.g. test harness), LoadIconW falls back to IDI_APPLICATION.
    unsafe {
        let hinstance = GetModuleHandleW(null());
        let handle = LoadImageW(
            hinstance,
            1usize as *const u16,
            IMAGE_ICON,
            0,
            0,
            LR_DEFAULTSIZE | LR_SHARED,
        );
        if !handle.is_null() {
            return handle as HICON;
        }
        LoadIconW(null_mut(), IDI_APPLICATION)
    }
}

/// Returns `(added_or_modified_ok, is_version_4_active)`.
unsafe fn register_or_modify_tray_icon(
    hwnd: HWND,
    hicon: HICON,
    tooltip: &str,
    add_new: bool,
) -> (bool, bool) {
    // SAFETY: NOTIFYICONDATAW is a plain Win32 C struct; zero-initialization sets all unused fields cleanly.
    let mut nid: NOTIFYICONDATAW = unsafe { zeroed() };
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = TRAY_ICON_UID;
    // Only pass NIF_SHOWTIP after NOTIFYICON_VERSION_4 is active (NIM_MODIFY or post-NIM_SETVERSION).
    nid.uFlags = if add_new {
        NIF_MESSAGE | NIF_ICON | NIF_TIP
    } else {
        NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP
    };
    nid.uCallbackMessage = WM_TRAY_CALLBACK;
    nid.hIcon = hicon;
    copy_wide_fixed(&mut nid.szTip, tooltip);

    let msg = if add_new { NIM_ADD } else { NIM_MODIFY };
    // SAFETY: `nid` points to a valid stack-allocated NOTIFYICONDATAW with exact cbSize and valid `hwnd`.
    let ok = unsafe { Shell_NotifyIconW(msg, &nid) != 0 };
    let mut v4_ok = false;
    if add_new && ok {
        let mut nid_ver: NOTIFYICONDATAW = unsafe { zeroed() };
        nid_ver.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid_ver.hWnd = hwnd;
        nid_ver.uID = TRAY_ICON_UID;
        nid_ver.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        // SAFETY: Setting NOTIFYICON_VERSION_4 on our newly added tray icon.
        v4_ok = unsafe { Shell_NotifyIconW(NIM_SETVERSION, &nid_ver) != 0 };
        if v4_ok {
            nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP;
            // SAFETY: Enabling NIF_SHOWTIP now that NOTIFYICON_VERSION_4 is active.
            let _ = unsafe { Shell_NotifyIconW(NIM_MODIFY, &nid) };
        }
    }
    (ok, v4_ok)
}

unsafe fn show_tray_toast(hwnd: HWND, hicon: HICON, tooltip: &str, title: &str, body: &str) {
    // SAFETY: Zero-initialized NOTIFYICONDATAW populated with bounded UTF-16 buffers.
    let mut nid: NOTIFYICONDATAW = unsafe { zeroed() };
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = TRAY_ICON_UID;
    nid.uFlags = NIF_ICON | NIF_TIP | NIF_SHOWTIP | NIF_INFO;
    nid.hIcon = hicon;
    nid.dwInfoFlags = NIIF_WARNING | NIIF_RESPECT_QUIET_TIME;
    copy_wide_fixed(&mut nid.szTip, tooltip);
    copy_wide_fixed(&mut nid.szInfoTitle, title);
    copy_wide_fixed(&mut nid.szInfo, body);

    // SAFETY: `nid` is valid for the duration of the synchronous Shell_NotifyIconW call.
    let _ = unsafe { Shell_NotifyIconW(NIM_MODIFY, &nid) };
}

unsafe fn delete_tray_icon(hwnd: HWND) {
    // SAFETY: Zero-initialized NOTIFYICONDATAW identifying (hwnd, TRAY_ICON_UID) for removal.
    let mut nid: NOTIFYICONDATAW = unsafe { zeroed() };
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = TRAY_ICON_UID;
    let _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &nid) };
}

unsafe fn flush_pending_toasts(hwnd: HWND, shared: &Arc<Mutex<SharedTrayHostState>>) {
    loop {
        let next = shared.lock().ok().and_then(|mut g| {
            let item = g.pending_toasts.pop_front()?;
            g.last_toast_target = Some((item.volume_id.clone(), item.alert_id.clone()));
            if !g.is_registered {
                // Skip Shell_NotifyIconW(NIF_INFO) when no tray icon is registered; the main window
                // stays accessible and surfaces StorageDropAlertBanner directly.
                return None;
            }
            Some((
                Arc::clone(&g.shell_ops),
                g.icon_handle as HICON,
                g.menu_state.tooltip.clone(),
                item.title,
                item.body,
            ))
        });
        let Some((shell_ops, hicon, tooltip, title, body)) = next else {
            let has_more = shared
                .lock()
                .ok()
                .is_some_and(|g| !g.pending_toasts.is_empty());
            if has_more {
                continue;
            }
            break;
        };
        // SAFETY: `hwnd` is valid on this message thread.
        unsafe {
            shell_ops.show_toast(hwnd, hicon, &tooltip, &title, &body);
        }
    }
}

unsafe fn show_context_menu(hwnd: HWND, shared: &Arc<Mutex<SharedTrayHostState>>) {
    let snapshot = match shared.lock() {
        Ok(mut guard) => {
            if guard.in_context_menu {
                return;
            }
            guard.in_context_menu = true;
            guard.menu_state.clone()
        }
        Err(_) => return,
    };

    // SAFETY: CreatePopupMenu allocates a fresh Win32 HMENU destroyed below via DestroyMenu.
    let hmenu = unsafe { CreatePopupMenu() };
    if hmenu.is_null() {
        if let Ok(mut guard) = shared.lock() {
            guard.in_context_menu = false;
        }
        return;
    }

    let header_w = to_wide_null(&escape_menu_ampersands(&snapshot.header_line));
    // SAFETY: AppendMenuW copies the NUL-terminated UTF-16 string before returning.
    unsafe {
        let _ = AppendMenuW(
            hmenu,
            MF_STRING | MF_DISABLED | MF_GRAYED,
            0,
            header_w.as_ptr(),
        );
    }

    for drive in snapshot.drive_lines.iter().take(8) {
        let line_w = to_wide_null(&escape_menu_ampersands(&drive.text));
        // SAFETY: `line_w` is NUL-terminated and outlives AppendMenuW.
        unsafe {
            let _ = AppendMenuW(
                hmenu,
                MF_STRING | MF_DISABLED | MF_GRAYED,
                0,
                line_w.as_ptr(),
            );
        }
    }

    // SAFETY: Appending menu separator and interactive command items with valid UTF-16 labels.
    unsafe {
        let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, null());

        if let Some((_, _, ref alert_label)) = snapshot.latest_unacknowledged_alert {
            let alert_w = to_wide_null(&escape_menu_ampersands(alert_label));
            let _ = AppendMenuW(hmenu, MF_STRING, ID_OPEN_ALERT, alert_w.as_ptr());
        }

        let open_w = to_wide_null("Open GRAVITY");
        let _ = AppendMenuW(hmenu, MF_STRING, ID_OPEN_APP, open_w.as_ptr());

        let check_flags = if snapshot.any_enabled {
            MF_STRING
        } else {
            MF_STRING | MF_DISABLED | MF_GRAYED
        };
        let check_w = to_wide_null("Check Monitored Drives Now");
        let _ = AppendMenuW(hmenu, check_flags, ID_CHECK_NOW, check_w.as_ptr());

        let pause_label = if snapshot.is_paused {
            "Resume Background Monitoring"
        } else {
            "Pause Background Monitoring"
        };
        let pause_flags = if snapshot.any_enabled {
            MF_STRING
        } else {
            MF_STRING | MF_DISABLED | MF_GRAYED
        };
        let pause_w = to_wide_null(pause_label);
        let _ = AppendMenuW(hmenu, pause_flags, ID_TOGGLE_PAUSE, pause_w.as_ptr());

        let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, null());
        let quit_w = to_wide_null("Quit GRAVITY");
        let _ = AppendMenuW(hmenu, MF_STRING, ID_QUIT_APP, quit_w.as_ptr());
    }

    let mut pt = POINT { x: 0, y: 0 };
    // SAFETY: GetCursorPos writes cursor coordinates into stack-allocated POINT; SetForegroundWindow +
    // PostMessageW(WM_NULL) follow Microsoft's Shell_NotifyIcon popup menu guidance so click-outside dismissal works.
    let selected_cmd = unsafe {
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(
            hmenu,
            TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_NONOTIFY,
            pt.x,
            pt.y,
            0,
            hwnd,
            null(),
        ) as usize;
        let _ = PostMessageW(hwnd, WM_NULL, 0, 0);
        let _ = DestroyMenu(hmenu);
        cmd
    };

    if let Ok(mut guard) = shared.lock() {
        guard.in_context_menu = false;
    }

    if selected_cmd == 0 {
        return;
    }

    let action_and_cb = if let Ok(guard) = shared.lock() {
        let cb = Arc::clone(&guard.action_cb);
        let act = match selected_cmd {
            ID_OPEN_APP => Some(TrayAction::OpenMainWindow),
            ID_OPEN_ALERT => snapshot
                .latest_unacknowledged_alert
                .map(|(vol_id, alert_id, _)| TrayAction::OpenForAlert {
                    volume_id: vol_id,
                    alert_id: Some(alert_id),
                })
                .or(Some(TrayAction::OpenMainWindow)),
            ID_CHECK_NOW => Some(TrayAction::CheckNow),
            ID_TOGGLE_PAUSE => Some(TrayAction::TogglePause),
            ID_QUIT_APP => Some(TrayAction::QuitApp),
            _ => None,
        };
        act.map(|a| (cb, a))
    } else {
        None
    };

    if let Some((cb, act)) = action_and_cb {
        cb(act);
    }
}

unsafe extern "system" fn tray_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: GWLP_USERDATA stores 0 or a valid pointer to `Arc<Mutex<SharedTrayHostState>>`
    // set after CreateWindowExW and freed during WM_NCDESTROY on this same thread.
    let user_ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) };

    if msg == WM_NCDESTROY {
        if user_ptr != 0 {
            // SAFETY: Reclaim the per-HWND heap allocation once during final window teardown.
            unsafe {
                let _ = SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                drop(Box::from_raw(
                    user_ptr as *mut Arc<Mutex<SharedTrayHostState>>,
                ));
            }
        }
        // SAFETY: Default window procedure for final teardown.
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }

    if user_ptr == 0 {
        // SAFETY: Default Win32 window procedure before GWLP_USERDATA is attached.
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }

    // SAFETY: `user_ptr` remains valid until WM_NCDESTROY runs on this owning thread.
    let shared = unsafe { &*(user_ptr as *const Arc<Mutex<SharedTrayHostState>>) };

    if msg == WM_TRAY_SYNC {
        let info = shared.lock().ok().map(|g| {
            (
                Arc::clone(&g.shell_ops),
                g.icon_handle as HICON,
                g.menu_state.tooltip.clone(),
                g.is_registered,
            )
        });
        if let Some((shell_ops, hicon, tooltip, was_registered)) = info {
            // If initial registration failed (e.g. Explorer was not ready at boot), retry NIM_ADD;
            // otherwise update the existing icon via NIM_MODIFY.
            // SAFETY: `hwnd` is this window's valid handle on its owning UI thread.
            let (ok, v4_ok) =
                unsafe { shell_ops.register_or_modify(hwnd, hicon, &tooltip, !was_registered) };
            if !was_registered && ok {
                if let Ok(mut guard) = shared.lock() {
                    guard.is_registered = true;
                    guard.is_v4 = v4_ok;
                    guard.tray_available.store(true, Ordering::Release);
                    guard.logger.info(
                        "tray.recover",
                        "Registered GRAVITY Windows system tray icon on subsequent sync.",
                    );
                }
                // SAFETY: `hwnd` is valid on this message thread.
                unsafe {
                    flush_pending_toasts(hwnd, shared);
                }
            }
        }
        return 0;
    }

    if msg == WM_TRAY_NOTIFY {
        // SAFETY: `hwnd` is valid on this message thread.
        unsafe {
            flush_pending_toasts(hwnd, shared);
        }
        return 0;
    }

    if msg == WM_TRAY_CALLBACK {
        let event_code = (lparam as usize & 0xFFFF) as u32;
        let is_v4 = shared.lock().ok().is_some_and(|g| g.is_v4);

        // Primary activation (`OpenMainWindow`) is idempotent, so accept both v4 and legacy codes;
        // modal `TrackPopupMenu` must fire once per right-click (`WM_CONTEXTMENU` under v4).
        let is_primary_activate =
            matches!(event_code, WM_LBUTTONUP | NIN_SELECT | WIN32_NIN_KEYSELECT);

        let is_context_menu = if is_v4 {
            event_code == WM_CONTEXTMENU
        } else {
            event_code == WM_RBUTTONUP
        };

        if is_primary_activate {
            if let Ok(guard) = shared.lock() {
                let cb = Arc::clone(&guard.action_cb);
                drop(guard);
                cb(TrayAction::OpenMainWindow);
            }
            return 0;
        }

        if event_code == NIN_BALLOONUSERCLICK {
            let target = shared
                .lock()
                .ok()
                .map(|g| (Arc::clone(&g.action_cb), g.last_toast_target.clone()));
            if let Some((cb, maybe_alert)) = target {
                if let Some((vol_id, alert_id)) = maybe_alert {
                    cb(TrayAction::OpenForAlert {
                        volume_id: vol_id,
                        alert_id: Some(alert_id),
                    });
                } else {
                    cb(TrayAction::OpenMainWindow);
                }
            }
            return 0;
        }

        if is_context_menu {
            // SAFETY: `hwnd` is valid on the owning Win32 UI thread.
            unsafe {
                show_context_menu(hwnd, shared);
            }
            return 0;
        }
    }

    let taskbar_msg = shared.lock().ok().map(|g| {
        (
            g.taskbar_created_msg,
            Arc::clone(&g.shell_ops),
            g.icon_handle as HICON,
            g.menu_state.tooltip.clone(),
        )
    });
    if let Some((tb_msg, shell_ops, hicon, tooltip)) = taskbar_msg {
        if tb_msg != 0 && msg == tb_msg {
            // Explorer restarted: attempt to re-add our tray icon automatically.
            // SAFETY: `hwnd` is valid on its owning message thread.
            let (ok, v4_ok) = unsafe { shell_ops.register_or_modify(hwnd, hicon, &tooltip, true) };
            let lost_cb = if let Ok(mut guard) = shared.lock() {
                guard.is_registered = ok;
                guard.is_v4 = if ok { v4_ok } else { false };
                guard.tray_available.store(ok, Ordering::Release);
                if ok {
                    guard.logger.info(
                        "tray.taskbar_recreated",
                        "Re-registered GRAVITY system tray icon after Explorer restart.",
                    );
                    None
                } else {
                    guard.logger.warn(
                        "tray.taskbar_recreated",
                        "System tray icon failed to re-register after Explorer restart; restoring main window.",
                    );
                    Some(Arc::clone(&guard.action_cb))
                }
            } else {
                None
            };

            if let Some(cb) = lost_cb {
                cb(TrayAction::TrayRegistrationLost);
            }
            return 0;
        }
    }

    match msg {
        WM_CLOSE => {
            let cleanup = shared
                .lock()
                .ok()
                .map(|g| (Arc::clone(&g.shell_ops), g.is_registered));
            if let Some((shell_ops, was_registered)) = cleanup {
                if was_registered {
                    // SAFETY: `hwnd` is valid on its owning thread.
                    unsafe {
                        shell_ops.delete(hwnd);
                    }
                }
            }
            // SAFETY: DestroyWindow must run on the thread that created `hwnd`.
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            0
        }
        WM_DESTROY => {
            let cleanup = shared.lock().ok().map(|mut g| {
                let reg = g.is_registered;
                g.is_registered = false;
                g.tray_available.store(false, Ordering::Release);
                (Arc::clone(&g.shell_ops), reg)
            });
            if let Some((shell_ops, was_registered)) = cleanup {
                if was_registered {
                    // SAFETY: `hwnd` is valid on its owning thread.
                    unsafe {
                        shell_ops.delete(hwnd);
                    }
                }
            }
            // SAFETY: Posts WM_QUIT to exit this dedicated tray thread's GetMessageW loop.
            unsafe {
                PostQuitMessage(0);
            }
            0
        }
        // SAFETY: Delegate all other standard Win32 messages to DefWindowProcW.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

pub struct WindowsTrayHost {
    hwnd_raw: Arc<AtomicIsize>,
    tray_available: Arc<AtomicBool>,
    shared: Arc<Mutex<SharedTrayHostState>>,
    worker: Mutex<Option<JoinHandle<()>>>,
}

impl WindowsTrayHost {
    pub fn spawn(
        initial_state: TrayMenuState,
        logger: Arc<BoundedLogger>,
        action_cb: Arc<dyn Fn(TrayAction) + Send + Sync>,
    ) -> Arc<Self> {
        Self::spawn_internal(
            initial_state,
            logger,
            action_cb,
            Arc::new(Win32TrayShellOps),
            "GRAVITY Tray Host",
        )
    }

    pub(crate) fn spawn_internal(
        initial_state: TrayMenuState,
        logger: Arc<BoundedLogger>,
        action_cb: Arc<dyn Fn(TrayAction) + Send + Sync>,
        shell_ops: Arc<dyn TrayShellOps>,
        window_title: &str,
    ) -> Arc<Self> {
        let tray_available = Arc::new(AtomicBool::new(false));
        let shared = Arc::new(Mutex::new(SharedTrayHostState {
            menu_state: initial_state,
            pending_toasts: VecDeque::new(),
            last_toast_target: None,
            action_cb,
            shell_ops: Arc::clone(&shell_ops),
            tray_available: Arc::clone(&tray_available),
            logger: Arc::clone(&logger),
            taskbar_created_msg: 0,
            icon_handle: 0,
            is_registered: false,
            is_v4: false,
            in_context_menu: false,
            shutdown_requested: false,
        }));

        let hwnd_raw = Arc::new(AtomicIsize::new(0));
        let hwnd_for_thread = Arc::clone(&hwnd_raw);
        let shared_for_thread = Arc::clone(&shared);
        let tray_avail_for_thread = Arc::clone(&tray_available);
        let logger_for_thread = Arc::clone(&logger);
        let title_owned = window_title.to_string();
        let (init_tx, init_rx) = mpsc::sync_channel::<bool>(1);

        let handle = match thread::Builder::new()
            .name("gravity-win32-tray".into())
            .spawn(move || {
                let class_name = to_wide_null("GravityStorageDetectiveTrayHost");
                let win_title = to_wide_null(&title_owned);

                // SAFETY: Standard Win32 hidden top-level message window registration and loop
                // confined to this dedicated OS thread.
                unsafe {
                    let hinstance = GetModuleHandleW(null());
                    let hicon = load_app_icon();
                    let tb_msg = RegisterWindowMessageW(to_wide_null("TaskbarCreated").as_ptr());

                    if let Ok(mut guard) = shared_for_thread.lock() {
                        guard.icon_handle = hicon as isize;
                        guard.taskbar_created_msg = tb_msg;
                    }

                    let mut wc: WNDCLASSW = zeroed();
                    wc.lpfnWndProc = Some(tray_wnd_proc);
                    wc.hInstance = hinstance;
                    wc.hIcon = hicon;
                    wc.lpszClassName = class_name.as_ptr();
                    let _ = RegisterClassW(&wc);

                    let hwnd = CreateWindowExW(
                        0,
                        class_name.as_ptr(),
                        win_title.as_ptr(),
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
                        tray_avail_for_thread.store(false, Ordering::Release);
                        logger_for_thread.warn(
                            "tray.init",
                            "CreateWindowExW failed for Win32 tray host; keeping main window accessible.",
                        );
                        let _ = init_tx.send(false);
                        return;
                    }

                    let user_box = Box::new(Arc::clone(&shared_for_thread));
                    let _ = SetWindowLongPtrW(
                        hwnd,
                        GWLP_USERDATA,
                        Box::into_raw(user_box) as isize,
                    );

                    let (should_quit_immediately, latest_tip) = shared_for_thread
                        .lock()
                        .ok()
                        .map(|g| (g.shutdown_requested, g.menu_state.tooltip.clone()))
                        .unwrap_or((false, "GRAVITY — Intelligent Storage Detective".into()));

                    if should_quit_immediately {
                        let _ = init_tx.send(false);
                        let _ = DestroyWindow(hwnd);
                        return;
                    }

                    let (ok, v4_ok) =
                        shell_ops.register_or_modify(hwnd, hicon, &latest_tip, true);
                    if let Ok(mut guard) = shared_for_thread.lock() {
                        guard.is_registered = ok;
                        guard.is_v4 = if ok { v4_ok } else { false };
                    }
                    tray_avail_for_thread.store(ok, Ordering::Release);

                    hwnd_for_thread.store(hwnd as isize, Ordering::Release);
                    if ok {
                        flush_pending_toasts(hwnd, &shared_for_thread);
                        logger_for_thread
                            .info("tray.init", "Registered GRAVITY Windows system tray icon.");
                    } else {
                        logger_for_thread.warn(
                            "tray.init",
                            "System tray icon failed to register; keeping main window accessible.",
                        );
                    }
                    let _ = init_tx.send(ok);

                    let mut msg: MSG = zeroed();
                    while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }

                    tray_avail_for_thread.store(false, Ordering::Release);
                    hwnd_for_thread.store(0, Ordering::Release);
                }
            }) {
            Ok(join_handle) => {
                let _ = init_rx.recv_timeout(Duration::from_secs(2));
                Some(join_handle)
            }
            Err(err) => {
                logger.warn(
                    "tray.init",
                    &format!(
                        "Failed spawning Win32 tray thread ({err}); keeping main window accessible."
                    ),
                );
                None
            }
        };

        Arc::new(Self {
            hwnd_raw,
            tray_available,
            shared,
            worker: Mutex::new(handle),
        })
    }

    #[cfg(test)]
    pub(crate) fn raw_hwnd_for_test(&self) -> HWND {
        self.hwnd_raw.load(Ordering::Acquire) as HWND
    }

    #[cfg(test)]
    pub(crate) fn taskbar_created_msg_for_test(&self) -> u32 {
        self.shared
            .lock()
            .map(|g| g.taskbar_created_msg)
            .unwrap_or(0)
    }
}

impl TrayBridge for WindowsTrayHost {
    fn is_tray_available(&self) -> bool {
        self.tray_available.load(Ordering::Acquire)
    }

    fn sync_tray_state(&self, state: &TrayMenuState) {
        if let Ok(mut guard) = self.shared.lock() {
            guard.menu_state = state.clone();
        }
        let raw = self.hwnd_raw.load(Ordering::Acquire);
        if raw != 0 {
            // SAFETY: PostMessageW is thread-safe for posting WM_APP messages to a valid HWND.
            unsafe {
                let _ = PostMessageW(raw as HWND, WM_TRAY_SYNC, 0, 0);
            }
        }
    }

    fn send_drop_notification(&self, alert: &StorageDropAlert, title: &str, body: &str) {
        if let Ok(mut guard) = self.shared.lock() {
            guard.pending_toasts.push_back(PendingToast {
                title: title.to_string(),
                body: body.to_string(),
                volume_id: alert.volume_id.clone(),
                alert_id: alert.alert_id.clone(),
            });
        }
        let raw = self.hwnd_raw.load(Ordering::Acquire);
        if raw != 0 {
            // SAFETY: Thread-safe wakeup of the tray window to display NIF_INFO notification.
            unsafe {
                let _ = PostMessageW(raw as HWND, WM_TRAY_NOTIFY, 0, 0);
            }
        }
    }

    fn shutdown(&self) {
        self.tray_available.store(false, Ordering::Release);
        if let Ok(mut guard) = self.shared.lock() {
            guard.shutdown_requested = true;
            guard.action_cb = Arc::new(|_| {});
        }
        let raw = self.hwnd_raw.swap(0, Ordering::AcqRel);
        if raw != 0 {
            // SAFETY: Posting WM_CLOSE tells the owning tray thread to delete its icon and exit.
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

impl Drop for WindowsTrayHost {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Database;
    use crate::domain::drive::{
        compute_volume_wide_capacity, format_display_name, DriveType, StableIdKind, VolumeInfo,
        VolumeStatus,
    };
    use crate::domain::monitoring::{TrayMenuState, WindowCloseAction};
    use crate::monitor::MonitorCoordinator;
    use crate::platform::provider::mock::MockDriveProvider;
    use crate::platform::DriveProvider;

    struct ConfigurableMockShellOps {
        allow_register: AtomicBool,
    }

    impl ConfigurableMockShellOps {
        fn new(allow: bool) -> Arc<Self> {
            Arc::new(Self {
                allow_register: AtomicBool::new(allow),
            })
        }

        fn set_allow_register(&self, allow: bool) {
            self.allow_register.store(allow, Ordering::Release);
        }
    }

    impl TrayShellOps for ConfigurableMockShellOps {
        unsafe fn register_or_modify(
            &self,
            _hwnd: HWND,
            _hicon: HICON,
            _tooltip: &str,
            _add_new: bool,
        ) -> (bool, bool) {
            let ok = self.allow_register.load(Ordering::Acquire);
            (ok, ok)
        }

        unsafe fn show_toast(
            &self,
            _hwnd: HWND,
            _hicon: HICON,
            _tooltip: &str,
            _title: &str,
            _body: &str,
        ) {
        }

        unsafe fn delete(&self, _hwnd: HWND) {}
    }

    fn sample_tray_menu() -> TrayMenuState {
        TrayMenuState {
            tooltip: "GRAVITY — Test".into(),
            header_line: "GRAVITY — Test".into(),
            drive_lines: Vec::new(),
            any_enabled: true,
            is_paused: false,
            latest_unacknowledged_alert: None,
        }
    }

    fn sample_c_drive() -> VolumeInfo {
        let total = 250 * 1024 * 1024 * 1024u64;
        let free = 80 * 1024 * 1024 * 1024u64;
        let cap = compute_volume_wide_capacity(total, free, free, Some(total)).unwrap();
        VolumeInfo {
            volume_id: "vol:{tray-fallback-c}".into(),
            stable_id_kind: StableIdKind::VolumeGuid,
            is_stable_id: true,
            drive_letter: Some("C".into()),
            mount_point: "C:\\".into(),
            label: Some("System".into()),
            display_name: format_display_name(Some("System"), Some("C"), DriveType::Fixed),
            file_system: Some("NTFS".into()),
            drive_type: DriveType::Fixed,
            is_removable: false,
            status: VolumeStatus::Ready,
            capacity: Some(cap),
            caller_available_free_bytes: Some(free),
            unavailable_reason: None,
            status_message: None,
            observed_at: "2026-12-05T19:00:00.000Z".into(),
            container_id: None,
            capacity_note: None,
            is_case_sensitive: None,
        }
    }

    #[test]
    fn failed_tray_registration_and_taskbar_loss_keep_window_accessible() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = Arc::new(Database::open(dir.path().join("tray_fallback.db")).expect("db"));
        let logger = Arc::new(BoundedLogger::new(dir.path().join("logs")).expect("logger"));
        let provider = Arc::new(MockDriveProvider::new(vec![sample_c_drive()]));

        // Case 1: Initial Shell_NotifyIconW(NIM_ADD) fails at startup -> tray_available is false,
        // and closing the window minimizes to taskbar rather than hiding off-screen!
        let failing_ops = ConfigurableMockShellOps::new(false);
        let failed_tray = WindowsTrayHost::spawn_internal(
            sample_tray_menu(),
            Arc::clone(&logger),
            Arc::new(|_| {}),
            failing_ops,
            "GRAVITY Tray Test Failed Init",
        );
        assert!(!failed_tray.is_tray_available());

        let coord = MonitorCoordinator::new(
            Arc::clone(&db),
            Arc::clone(&provider) as Arc<dyn DriveProvider>,
            Arc::clone(&logger),
        );
        coord.set_tray_bridge(Arc::clone(&failed_tray) as Arc<dyn TrayBridge>);

        let status = coord
            .set_volume_enabled("vol:{tray-fallback-c}", true)
            .expect("enable C:");
        assert!(status.any_enabled);
        assert!(!status.tray_available);
        assert!(!coord.should_hide_on_close());
        assert_eq!(
            coord.resolve_close_action(false),
            WindowCloseAction::MinimizeToTaskbar
        );
        failed_tray.shutdown();

        // Case 2: Tray initially registers, then Explorer restarts (`TaskbarCreated`) and re-add fails ->
        // emits `TrayAction::TrayRegistrationLost` to restore any hidden window and marks tray unavailable.
        let dynamic_ops = ConfigurableMockShellOps::new(true);
        let (lost_tx, lost_rx) = mpsc::sync_channel::<TrayAction>(4);
        let live_tray = WindowsTrayHost::spawn_internal(
            sample_tray_menu(),
            Arc::clone(&logger),
            Arc::new(move |act| {
                let _ = lost_tx.send(act);
            }),
            Arc::clone(&dynamic_ops) as Arc<dyn TrayShellOps>,
            "GRAVITY Tray Test Dynamic Loss",
        );
        assert!(live_tray.is_tray_available());
        coord.set_tray_bridge(Arc::clone(&live_tray) as Arc<dyn TrayBridge>);
        assert!(coord.should_hide_on_close());
        assert_eq!(
            coord.resolve_close_action(false),
            WindowCloseAction::HideToTray
        );

        dynamic_ops.set_allow_register(false);
        let hwnd = live_tray.raw_hwnd_for_test();
        let tb_msg = live_tray.taskbar_created_msg_for_test();
        assert!(!hwnd.is_null() && tb_msg != 0);
        // SAFETY: Posting registered TaskbarCreated message to our test tray HWND.
        unsafe {
            let _ = PostMessageW(hwnd, tb_msg, 0, 0);
        }

        let received = lost_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("expected TrayRegistrationLost callback");
        assert_eq!(received, TrayAction::TrayRegistrationLost);
        assert!(!live_tray.is_tray_available());
        assert!(!coord.should_hide_on_close());
        assert_eq!(
            coord.resolve_close_action(false),
            WindowCloseAction::MinimizeToTaskbar
        );

        live_tray.shutdown();
        coord.shutdown();
    }

    #[test]
    fn single_instance_prevents_duplicate_db_monitor_and_tray_and_restores_hidden_window() {
        use crate::platform::{InstanceInitOutcome, WindowsSingleInstance};
        use std::sync::atomic::AtomicUsize;

        let dir = tempfile::tempdir().expect("tempdir");
        let key = format!("com.gravity.test.full_tray_handoff.{}", std::process::id());
        let db_inits = Arc::new(AtomicUsize::new(0));
        let monitor_inits = Arc::new(AtomicUsize::new(0));
        let tray_inits = Arc::new(AtomicUsize::new(0));
        let window_visible = Arc::new(AtomicBool::new(true));

        // Launch Instance 1: acquires Primary, initializes DB + Monitor + Tray, enables C:, hides to tray.
        let primary = match WindowsSingleInstance::acquire_or_activate(&key).expect("primary") {
            InstanceInitOutcome::Primary(h) => h,
            InstanceInitOutcome::SecondaryActivated => panic!("expected primary"),
        };

        db_inits.fetch_add(1, Ordering::SeqCst);
        let db = Arc::new(Database::open(dir.path().join("single_inst.db")).expect("db"));
        let logger = Arc::new(BoundedLogger::new(dir.path().join("logs")).expect("logger"));
        let provider = Arc::new(MockDriveProvider::new(vec![sample_c_drive()]));

        monitor_inits.fetch_add(1, Ordering::SeqCst);
        let coord = MonitorCoordinator::new(
            Arc::clone(&db),
            Arc::clone(&provider) as Arc<dyn DriveProvider>,
            Arc::clone(&logger),
        );

        tray_inits.fetch_add(1, Ordering::SeqCst);
        let tray = WindowsTrayHost::spawn_internal(
            sample_tray_menu(),
            Arc::clone(&logger),
            Arc::new(|_| {}),
            ConfigurableMockShellOps::new(true),
            "GRAVITY Tray Test Single Instance",
        );
        assert!(tray.is_tray_available());
        coord.set_tray_bridge(Arc::clone(&tray) as Arc<dyn TrayBridge>);
        coord.start_background_loop();

        let vis_for_restore = Arc::clone(&window_visible);
        primary.set_activate_callback(Arc::new(move || {
            vis_for_restore.store(true, Ordering::SeqCst);
        }));

        // Enable C: monitoring and close window to tray
        let _ = coord
            .set_volume_enabled("vol:{tray-fallback-c}", true)
            .expect("enable C:");
        assert_eq!(
            coord.resolve_close_action(false),
            WindowCloseAction::HideToTray
        );
        window_visible.store(false, Ordering::SeqCst);
        assert!(!window_visible.load(Ordering::SeqCst));

        // Simulate launching gravity.exe a second time using the exact guard pattern from lib::run()
        if let InstanceInitOutcome::Primary(_dup) =
            WindowsSingleInstance::acquire_or_activate(&key).expect("secondary launch")
        {
            db_inits.fetch_add(1, Ordering::SeqCst);
            monitor_inits.fetch_add(1, Ordering::SeqCst);
            tray_inits.fetch_add(1, Ordering::SeqCst);
            panic!("secondary launch must not initialize duplicate DB, monitor, or tray!");
        }

        // Existing window is restored and counts remain strictly 1
        assert!(window_visible.load(Ordering::SeqCst));
        assert_eq!(db_inits.load(Ordering::SeqCst), 1);
        assert_eq!(monitor_inits.load(Ordering::SeqCst), 1);
        assert_eq!(tray_inits.load(Ordering::SeqCst), 1);

        // Choose Quit GRAVITY -> stops monitor, deletes tray icon, and releases single-instance lock
        coord.request_explicit_quit();
        assert_eq!(
            coord.resolve_close_action(false),
            WindowCloseAction::ExitApplication
        );
        coord.shutdown();
        primary.shutdown();
        assert!(!tray.is_tray_available());
    }
}
