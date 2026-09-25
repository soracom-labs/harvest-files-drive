use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tokio::sync::RwLock;

use anyhow::{Context, Result};
use tracing::{info, warn};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::Console::GetConsoleWindow;
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIIF_WARNING,
    NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    DispatchMessageW, GetCursorPos, GetMessageW, GetSystemMetrics, GetWindowLongPtrW, LoadIconW,
    LoadImageW, PostMessageW, PostQuitMessage, RegisterClassExW, SetForegroundWindow,
    SetWindowLongPtrW, ShowWindow, TrackPopupMenuEx, TranslateMessage, GWLP_USERDATA, HICON,
    IDI_APPLICATION, IMAGE_ICON, LR_DEFAULTCOLOR, LR_SHARED, MF_CHECKED, MF_DISABLED, MF_GRAYED,
    MF_SEPARATOR, MF_STRING, MF_UNCHECKED, MSG, SM_CXSMICON, SM_CYSMICON, SW_HIDE,
    TPM_BOTTOMALIGN, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTALIGN, WM_APP, WM_LBUTTONDBLCLK,
    WM_LBUTTONUP, WM_NULL, WM_RBUTTONUP, WNDCLASSEXW, WS_OVERLAPPED,
};

use crate::autostart;
use crate::billing_monitor::{
    BillingMonitor, DriveBillingStatus, DriveBillingTarget, NotificationItem,
    WM_BILLING_NOTIFICATION,
};
use crate::i18n::Language;
use crate::manager::MountedDrive;

const WM_TRAYICON: u32 = WM_APP + 1;
const TRAY_ICON_ID: u32 = 1001;

const CMD_BASE_OPEN_DRIVE: usize = 1000;
const CMD_OPEN_SETTINGS: usize = 1999;
const CMD_OPEN_CONFIG: usize = 2000;
const CMD_OPEN_LOGS: usize = 2001;
const CMD_TOGGLE_AUTOSTART: usize = 2002;
const CMD_EXIT: usize = 2003;

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// コンソールウィンドウを非表示にする
pub fn hide_console_window() {
    unsafe {
        let hwnd = GetConsoleWindow();
        if !hwnd.0.is_null() {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
    }
}

pub struct TrayApp {
    hwnd: HWND,
    nid: NOTIFYICONDATAW,
    drives: Vec<MountedDrive>,
    config_path: PathBuf,
    config_dir: PathBuf,
    is_running: Arc<AtomicBool>,
    lang: Language,
    billing_statuses: Arc<RwLock<HashMap<char, DriveBillingStatus>>>,
    pending_notifications: Arc<std::sync::Mutex<Vec<NotificationItem>>>,
}


impl TrayApp {
    pub fn new(
        drives: Vec<MountedDrive>,
        config_path: &Path,
        tokio_handle: tokio::runtime::Handle,
    ) -> Result<Box<Self>> {
        let lang = Language::get_system_language();
        let config_dir = config_path
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .to_path_buf();

        let class_name = to_wide_null("HarvestFilesDriveTrayClass");

        unsafe {
            let hinstance = windows::Win32::System::LibraryLoader::GetModuleHandleW(None)
                .unwrap_or_default();

            let wnd_class = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(tray_wndproc),
                hInstance: hinstance.into(),
                lpszClassName: PCWSTR(class_name.as_ptr()),
                ..Default::default()
            };

            RegisterClassExW(&wnd_class);

            let hwnd = CreateWindowExW(
                Default::default(),
                PCWSTR(class_name.as_ptr()),
                PCWSTR(class_name.as_ptr()),
                WS_OVERLAPPED,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(hinstance.into()),
                None,
            )?;

            // リソースID 1 (app.ico) をトレイアイコンの最適サイズで読み込み
            let cx = GetSystemMetrics(SM_CXSMICON);
            let cy = GetSystemMetrics(SM_CYSMICON);
            let hicon = LoadImageW(
                Some(hinstance.into()),
                PCWSTR(1 as *const u16),
                IMAGE_ICON,
                cx,
                cy,
                LR_DEFAULTCOLOR | LR_SHARED,
            )
            .map(|h| HICON(h.0))
            .unwrap_or_else(|_| LoadIconW(None, IDI_APPLICATION).unwrap_or_default());

            let mut nid = NOTIFYICONDATAW {
                cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: hwnd,
                uID: TRAY_ICON_ID,
                uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
                uCallbackMessage: WM_TRAYICON,
                hIcon: hicon,
                ..Default::default()
            };

            let tip_text = lang.tray_tooltip();
            let tip_wide: Vec<u16> = tip_text.encode_utf16().take(127).collect();
            for (i, &ch) in tip_wide.iter().enumerate() {
                nid.szTip[i] = ch;
            }

            Shell_NotifyIconW(NIM_ADD, &nid).ok().context("Failed to add tray icon")?;

            let mut initial_map = HashMap::new();
            for d in &drives {
                initial_map.insert(d.drive_letter, DriveBillingStatus::Loading);
            }
            let billing_statuses = Arc::new(RwLock::new(initial_map));
            let pending_notifications = Arc::new(std::sync::Mutex::new(Vec::new()));

            // 課金監視バックグラウンドタスクを開始
            let targets: Vec<DriveBillingTarget> = drives
                .iter()
                .map(|d| DriveBillingTarget {
                    drive_letter: d.drive_letter,
                    client: d.client.clone(),
                    auto_ro_threshold: d.auto_ro_threshold,
                    enable_notification: d.enable_notification,
                    notification_threshold: d.notification_threshold,
                    read_only_flag: d.read_only_flag(),
                })
                .collect();

            let monitor = BillingMonitor::new(
                targets,
                config_path.to_path_buf(),
                billing_statuses.clone(),
                pending_notifications.clone(),
                hwnd,
                lang,
            );
            tokio_handle.spawn(monitor.run());

            let mut app = Box::new(Self {
                hwnd,
                nid,
                drives,
                config_path: config_path.to_path_buf(),
                config_dir,
                is_running: Arc::new(AtomicBool::new(true)),
                lang,
                billing_statuses,
                pending_notifications,
            });

            // HWND に Box の生ポインタを登録
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, app.as_mut() as *mut Self as isize);

            Ok(app)
        }
    }

    /// タスクトレイのバルーン通知を表示
    pub fn show_balloon_notification(&mut self, title: &str, message: &str, is_warning: bool) {
        unsafe {
            let mut nid = self.nid;
            nid.uFlags = NIF_INFO;
            nid.dwInfoFlags = if is_warning { NIIF_WARNING } else { NIIF_INFO };
            let title_w: Vec<u16> = title.encode_utf16().take(63).collect();
            for (i, &ch) in title_w.iter().enumerate() {
                nid.szInfoTitle[i] = ch;
            }
            if title_w.len() < 64 {
                nid.szInfoTitle[title_w.len()] = 0;
            }
            let msg_w: Vec<u16> = message.encode_utf16().take(255).collect();
            for (i, &ch) in msg_w.iter().enumerate() {
                nid.szInfo[i] = ch;
            }
            if msg_w.len() < 256 {
                nid.szInfo[msg_w.len()] = 0;
            }
            let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
        }
    }


    /// メッセージループを実行
    pub fn run_loop(&mut self) -> Result<()> {
        info!("Tray application initialized. Entering message loop.");

        unsafe {
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);

                if !self.is_running.load(Ordering::SeqCst) {
                    break;
                }
            }
        }

        self.cleanup();
        Ok(())
    }

    fn handle_tray_click(&self) {
        if let Some(first) = self.drives.first() {
            let drive_root = format!("{}:\\", first.drive_letter);
            info!("Opening drive {} in Explorer", drive_root);
            let _ = Command::new("explorer.exe").arg(&drive_root).spawn();
        }
    }

    fn show_context_menu(&self) {
        unsafe {
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);

            let hmenu = match CreatePopupMenu() {
                Ok(m) => m,
                Err(e) => {
                    warn!("Failed to create popup menu: {:?}", e);
                    return;
                }
            };

            // 1. ヘッダー
            let title_wide = to_wide_null(self.lang.tray_menu_title());
            let _ = AppendMenuW(hmenu, MF_STRING | MF_DISABLED | MF_GRAYED, 0, PCWSTR(title_wide.as_ptr()));
            let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());

            // 2. ドライブ情報およびドライブを開く項目
            for (idx, d) in self.drives.iter().enumerate() {
                let mode_str = if d.is_read_only() { "RO" } else { "RW" };
                let drive_item_text = self.lang.tray_menu_open_drive(d.drive_letter, mode_str, &d.name);
                let text_wide = to_wide_null(&drive_item_text);
                let _ = AppendMenuW(
                    hmenu,
                    MF_STRING,
                    CMD_BASE_OPEN_DRIVE + idx,
                    PCWSTR(text_wide.as_ptr()),
                );

                // 課金サマリー表示
                let billing_status = {
                    if let Ok(guard) = self.billing_statuses.try_read() {
                        guard.get(&d.drive_letter).cloned()
                    } else {
                        None
                    }
                };

                let billing_text = match billing_status {
                    Some(DriveBillingStatus::Success(b)) => {
                        self.lang.tray_menu_billing_item(b.store_charge, b.export_charge, b.total_charge, &b.currency)
                    }
                    Some(DriveBillingStatus::PermissionDenied) => {
                        self.lang.tray_menu_billing_permission_denied().to_string()
                    }
                    Some(DriveBillingStatus::Error(_)) => {
                        self.lang.tray_menu_billing_error().to_string()
                    }
                    _ => {
                        self.lang.tray_menu_billing_loading().to_string()
                    }
                };
                let billing_wide = to_wide_null(&billing_text);
                let _ = AppendMenuW(
                    hmenu,
                    MF_STRING | MF_DISABLED | MF_GRAYED,
                    0,
                    PCWSTR(billing_wide.as_ptr()),
                );
            }


            let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());

            // 3. 設定画面を開く & 設定フォルダーを開く
            let settings_text = to_wide_null(self.lang.tray_menu_settings());
            let _ = AppendMenuW(hmenu, MF_STRING, CMD_OPEN_SETTINGS, PCWSTR(settings_text.as_ptr()));

            let config_text = to_wide_null(self.lang.tray_menu_open_config());
            let _ = AppendMenuW(hmenu, MF_STRING, CMD_OPEN_CONFIG, PCWSTR(config_text.as_ptr()));

            let logs_text = to_wide_null(self.lang.tray_menu_open_logs());
            let _ = AppendMenuW(hmenu, MF_STRING, CMD_OPEN_LOGS, PCWSTR(logs_text.as_ptr()));

            // 4. Windows 起動時に自動起動トグル
            let autostart_enabled = autostart::is_autostart_enabled().unwrap_or(false);
            let check_flag = if autostart_enabled { MF_CHECKED } else { MF_UNCHECKED };
            let autostart_text = to_wide_null(self.lang.tray_menu_autostart());
            let _ = AppendMenuW(
                hmenu,
                MF_STRING | check_flag,
                CMD_TOGGLE_AUTOSTART,
                PCWSTR(autostart_text.as_ptr()),
            );

            let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());

            // 5. 終了
            let exit_text = to_wide_null(self.lang.tray_menu_exit());
            let _ = AppendMenuW(hmenu, MF_STRING, CMD_EXIT, PCWSTR(exit_text.as_ptr()));

            // フォーカス設定（メニュー外クリックで消えるようにする）
            let _ = SetForegroundWindow(self.hwnd);

            // メニュー表示
            let cmd = TrackPopupMenuEx(
                hmenu,
                (TPM_RETURNCMD | TPM_NONOTIFY | TPM_BOTTOMALIGN | TPM_RIGHTALIGN).0,
                pt.x,
                pt.y,
                self.hwnd,
                None,
            );

            let _ = PostMessageW(Some(self.hwnd), WM_NULL, WPARAM(0), LPARAM(0));
            let _ = DestroyMenu(hmenu);

            // コマンド処理
            self.execute_menu_command(cmd.0 as usize, autostart_enabled);
        }
    }

    fn execute_menu_command(&self, cmd: usize, autostart_enabled: bool) {
        match cmd {
            0 => {} // キャンセル
            c if (CMD_BASE_OPEN_DRIVE..CMD_BASE_OPEN_DRIVE + self.drives.len()).contains(&c) => {
                let idx = c - CMD_BASE_OPEN_DRIVE;
                if let Some(drive) = self.drives.get(idx) {
                    let drive_root = format!("{}:\\", drive.drive_letter);
                    info!("Opening drive {} in Explorer", drive_root);
                    let _ = Command::new("explorer.exe").arg(&drive_root).spawn();
                }
            }
            CMD_OPEN_SETTINGS => {
                info!("Opening settings GUI window...");
                crate::settings_gui::open_settings_dialog_async(self.config_path.clone());
            }
            CMD_OPEN_CONFIG => {
                info!("Opening config directory: {}", self.config_dir.display());
                let _ = Command::new("explorer.exe").arg(&self.config_dir).spawn();
            }
            CMD_OPEN_LOGS => {
                if let Ok(log_dir) = crate::logging::get_log_dir() {
                    info!("Opening log directory: {}", log_dir.display());
                    let _ = Command::new("explorer.exe").arg(&log_dir).spawn();
                }
            }
            CMD_TOGGLE_AUTOSTART => {
                if autostart_enabled {
                    match autostart::disable_autostart() {
                        Ok(_) => info!("Autostart disabled successfully."),
                        Err(e) => warn!("Failed to disable autostart: {:?}", e),
                    }
                } else {
                    match autostart::enable_autostart() {
                        Ok(_) => info!("Autostart enabled successfully."),
                        Err(e) => warn!("Failed to enable autostart: {:?}", e),
                    }
                }
            }
            CMD_EXIT => {
                info!("Exit requested from tray menu.");
                self.is_running.store(false, Ordering::SeqCst);
                unsafe {
                    PostQuitMessage(0);
                }
            }
            _ => {}
        }
    }

    fn cleanup(&mut self) {
        info!("Cleaning up tray icon and unmounting drives...");
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &self.nid);
            let _ = DestroyWindow(self.hwnd);
        }

        for drive in self.drives.drain(..) {
            drive.unmount();
        }
        info!("All drives unmounted. Shutdown complete.");
    }
}

impl Drop for TrayApp {
    fn drop(&mut self) {
        self.cleanup();
    }
}

unsafe extern "system" fn tray_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_TRAYICON => {
            let event = (lparam.0 & 0xffff) as u32;
            let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut TrayApp;

            if !ptr.is_null() {
                let app = unsafe { &*ptr };
                match event {
                    WM_RBUTTONUP => {
                        app.show_context_menu();
                        return LRESULT(0);
                    }
                    WM_LBUTTONUP | WM_LBUTTONDBLCLK => {
                        app.handle_tray_click();
                        return LRESULT(0);
                    }
                    _ => {}
                }
            }
            LRESULT(0)
        }
        WM_BILLING_NOTIFICATION => {
            let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut TrayApp;
            if !ptr.is_null() {
                let app = unsafe { &mut *ptr };
                let notifications: Vec<NotificationItem> = {
                    let mut q = app.pending_notifications.lock().unwrap();
                    q.drain(..).collect()
                };
                for n in notifications {
                    app.show_balloon_notification(&n.title, &n.message, n.is_warning);
                }
            }
            LRESULT(0)
        }
        windows::Win32::UI::WindowsAndMessaging::WM_DESTROY => {
            unsafe {
                PostQuitMessage(0);
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// エラーメッセージボックスを表示
pub fn show_error_dialog(title: &str, message: &str) {
    let title_w = to_wide_null(title);
    let message_w = to_wide_null(message);
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::MessageBoxW(
            None,
            windows::core::PCWSTR(message_w.as_ptr()),
            windows::core::PCWSTR(title_w.as_ptr()),
            windows::Win32::UI::WindowsAndMessaging::MB_OK | windows::Win32::UI::WindowsAndMessaging::MB_ICONERROR,
        );
    }
}
