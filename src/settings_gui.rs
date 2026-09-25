#![allow(unsafe_op_in_unsafe_fn)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicIsize, Ordering};

use anyhow::Result;
use tracing::{info, warn};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateFontW, DeleteObject, HFONT, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS,
    DEFAULT_CHARSET, DEFAULT_PITCH, FF_DONTCARE, FW_NORMAL, OUT_DEFAULT_PRECIS,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::config::{AppConfig, DriveConfig};
use crate::i18n::Language;
use crate::soracom::types::Coverage;

static SETTINGS_HWND: AtomicIsize = AtomicIsize::new(0);

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe fn send_msg(hwnd: HWND, msg: u32, wparam: usize, lparam: isize) -> LRESULT {
    SendMessageW(hwnd, msg, Some(WPARAM(wparam)), Some(LPARAM(lparam)))
}

fn get_window_string(hwnd: HWND) -> String {
    unsafe {
        let len = GetWindowTextLengthW(hwnd);
        if len == 0 {
            return String::new();
        }
        let mut buf = vec![0u16; (len + 1) as usize];
        let copied = GetWindowTextW(hwnd, &mut buf);
        String::from_utf16_lossy(&buf[..copied as usize])
    }
}

fn create_gui_font() -> HFONT {
    let font_name = to_wide_null("Segoe UI");
    unsafe {
        CreateFontW(
            -12,
            0,
            0,
            0,
            FW_NORMAL.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            (DEFAULT_PITCH.0 | FF_DONTCARE.0) as u32,
            PCWSTR(font_name.as_ptr()),
        )
    }
}

fn set_font_for_window(hwnd: HWND, hfont: HFONT) {
    unsafe {
        send_msg(hwnd, WM_SETFONT, hfont.0 as usize, 1);
    }
}

/// トレイやCLIから非同期に設定画面を開く
pub fn open_settings_dialog_async(config_path: PathBuf) {
    let existing = SETTINGS_HWND.load(Ordering::SeqCst);
    if existing != 0 {
        let hwnd = HWND(existing as *mut _);
        unsafe {
            let _ = ShowWindow(hwnd, SW_RESTORE);
            let _ = SetForegroundWindow(hwnd);
        }
        return;
    }

    std::thread::spawn(move || {
        if let Err(e) = show_settings_window(&config_path) {
            warn!("Settings window error: {:?}", e);
        }
    });
}

/// 設定画面を表示しメッセージループを回す
pub fn show_settings_window(config_path: &Path) -> Result<()> {
    let existing = SETTINGS_HWND.load(Ordering::SeqCst);
    if existing != 0 {
        let hwnd = HWND(existing as *mut _);
        unsafe {
            let _ = ShowWindow(hwnd, SW_RESTORE);
            let _ = SetForegroundWindow(hwnd);
        }
        return Ok(());
    }

    unsafe {
        let icc = INITCOMMONCONTROLSEX {
            dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_LISTVIEW_CLASSES | ICC_STANDARD_CLASSES,
        };
        let _ = InitCommonControlsEx(&icc);
    }

    let lang = Language::get_system_language();

    let app_config = if config_path.exists() {
        AppConfig::load_from_file(config_path).unwrap_or_default()
    } else {
        AppConfig::default()
    };

    let mut state = Box::new(SettingsWindowState {
        config_path: config_path.to_path_buf(),
        config: app_config,
        hwnd: HWND::default(),
        hwnd_list: HWND::default(),
        hwnd_ttl: HWND::default(),
        hwnd_billing_interval: HWND::default(),
        hfont: HFONT::default(),
        lang,
    });

    let class_name = to_wide_null("HarvestFilesSettingsWindowClass");

    unsafe {
        let hinstance = GetModuleHandleW(None).unwrap_or_default();

        let wnd_class = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(settings_wndproc),
            hInstance: hinstance.into(),
            lpszClassName: PCWSTR(class_name.as_ptr()),
            hbrBackground: windows::Win32::Graphics::Gdi::HBRUSH((windows::Win32::Graphics::Gdi::COLOR_BTNFACE.0 + 1) as *mut _),
            ..Default::default()
        };

        RegisterClassExW(&wnd_class);

        let width = 750;
        let height = 540;
        let screen_w = GetSystemMetrics(SM_CXSCREEN);
        let screen_h = GetSystemMetrics(SM_CYSCREEN);
        let x = (screen_w - width) / 2;
        let y = (screen_h - height) / 2;

        let title_wide = to_wide_null(lang.settings_window_title());

        let hwnd = CreateWindowExW(
            WS_EX_DLGMODALFRAME | WS_EX_WINDOWEDGE,
            PCWSTR(class_name.as_ptr()),
            PCWSTR(title_wide.as_ptr()),
            WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_VISIBLE,
            x,
            y,
            width,
            height,
            None,
            None,
            Some(hinstance.into()),
            None,
        )?;

        state.hwnd = hwnd;
        SETTINGS_HWND.store(hwnd.0 as isize, Ordering::SeqCst);

        let ptr = Box::into_raw(state);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr as isize);

        // UI コントロールの初期化
        let state_ref = &mut *ptr;
        state_ref.init_controls(hinstance.into());

        // メッセージループ
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        SETTINGS_HWND.store(0, Ordering::SeqCst);
        let _ = Box::from_raw(ptr);
    }

    Ok(())
}

const IDC_LISTVIEW: isize = 3001;
const IDC_BTN_ADD: isize = 3002;
const IDC_BTN_EDIT: isize = 3003;
const IDC_BTN_DELETE: isize = 3004;
const IDC_BTN_SAVE: isize = 3005;
const IDC_BTN_CANCEL: isize = 3006;
const IDC_BTN_OPEN_FOLDER: isize = 3007;
const IDC_EDIT_TTL: isize = 3008;
const IDC_EDIT_BILLING_INTERVAL: isize = 3009;

struct SettingsWindowState {
    config_path: PathBuf,
    config: AppConfig,
    hwnd: HWND,
    hwnd_list: HWND,
    hwnd_ttl: HWND,
    hwnd_billing_interval: HWND,
    hfont: HFONT,
    lang: Language,
}


impl SettingsWindowState {
    unsafe fn init_controls(&mut self, hinstance: windows::Win32::Foundation::HINSTANCE) {
        self.hfont = create_gui_font();

        // 1. ラベル: ドライブ一覧
        let lbl_text = to_wide_null(self.lang.settings_drives_label());
        let static_class = to_wide_null("STATIC");
        let hlbl1 = CreateWindowExW(
            Default::default(),
            PCWSTR(static_class.as_ptr()),
            PCWSTR(lbl_text.as_ptr()),
            WS_CHILD | WS_VISIBLE,
            20, 18, 400, 20,
            Some(self.hwnd),
            None,
            Some(hinstance),
            None,
        ).unwrap_or_default();
        set_font_for_window(hlbl1, self.hfont);

        // 2. ListView
        let listview_class = to_wide_null("SysListView32");
        self.hwnd_list = CreateWindowExW(
            Default::default(),
            PCWSTR(listview_class.as_ptr()),
            PCWSTR::null(),
            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_BORDER.0 | (LVS_REPORT | LVS_SINGLESEL | LVS_SHOWSELALWAYS) as u32),
            20, 42, 560, 195,
            Some(self.hwnd),
            Some(windows::Win32::UI::WindowsAndMessaging::HMENU(IDC_LISTVIEW as *mut _)),
            Some(hinstance),
            None,
        ).unwrap_or_default();

        let _ = send_msg(
            self.hwnd_list,
            LVM_SETEXTENDEDLISTVIEWSTYLE,
            0,
            (LVS_EX_FULLROWSELECT | LVS_EX_GRIDLINES) as isize,
        );
        set_font_for_window(self.hwnd_list, self.hfont);

        // ListView カラム作成
        self.init_list_columns();
        self.populate_list();

        // 3. 右側ボタン: 追加、編集、削除
        let btn_class = to_wide_null("BUTTON");

        let add_text = to_wide_null(self.lang.settings_btn_add());
        let hbtn_add = CreateWindowExW(
            Default::default(),
            PCWSTR(btn_class.as_ptr()),
            PCWSTR(add_text.as_ptr()),
            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | BS_PUSHBUTTON as u32),
            595, 42, 120, 32,
            Some(self.hwnd),
            Some(windows::Win32::UI::WindowsAndMessaging::HMENU(IDC_BTN_ADD as *mut _)),
            Some(hinstance),
            None,
        ).unwrap_or_default();
        set_font_for_window(hbtn_add, self.hfont);

        let edit_text = to_wide_null(self.lang.settings_btn_edit());
        let hbtn_edit = CreateWindowExW(
            Default::default(),
            PCWSTR(btn_class.as_ptr()),
            PCWSTR(edit_text.as_ptr()),
            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | BS_PUSHBUTTON as u32),
            595, 82, 120, 32,
            Some(self.hwnd),
            Some(windows::Win32::UI::WindowsAndMessaging::HMENU(IDC_BTN_EDIT as *mut _)),
            Some(hinstance),
            None,
        ).unwrap_or_default();
        set_font_for_window(hbtn_edit, self.hfont);

        let del_text = to_wide_null(self.lang.settings_btn_delete());
        let hbtn_del = CreateWindowExW(
            Default::default(),
            PCWSTR(btn_class.as_ptr()),
            PCWSTR(del_text.as_ptr()),
            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | BS_PUSHBUTTON as u32),
            595, 122, 120, 32,
            Some(self.hwnd),
            Some(windows::Win32::UI::WindowsAndMessaging::HMENU(IDC_BTN_DELETE as *mut _)),
            Some(hinstance),
            None,
        ).unwrap_or_default();
        set_font_for_window(hbtn_del, self.hfont);

        // 4. 全体設定: キャッシュTTL
        let ttl_lbl_text = to_wide_null(self.lang.settings_ttl_label());
        let hlbl_ttl = CreateWindowExW(
            Default::default(),
            PCWSTR(static_class.as_ptr()),
            PCWSTR(ttl_lbl_text.as_ptr()),
            WS_CHILD | WS_VISIBLE,
            20, 248, 235, 20,
            Some(self.hwnd),
            None,
            Some(hinstance),
            None,
        ).unwrap_or_default();
        set_font_for_window(hlbl_ttl, self.hfont);

        let edit_class = to_wide_null("EDIT");
        let ttl_str = to_wide_null(&self.config.metadata_cache_ttl_secs.to_string());
        self.hwnd_ttl = CreateWindowExW(
            WS_EX_CLIENTEDGE,
            PCWSTR(edit_class.as_ptr()),
            PCWSTR(ttl_str.as_ptr()),
            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_BORDER.0 | ES_NUMBER as u32),
            260, 246, 55, 24,
            Some(self.hwnd),
            Some(windows::Win32::UI::WindowsAndMessaging::HMENU(IDC_EDIT_TTL as *mut _)),
            Some(hinstance),
            None,
        ).unwrap_or_default();
        set_font_for_window(self.hwnd_ttl, self.hfont);

        let note_text = to_wide_null(self.lang.settings_ttl_note());
        let hnote = CreateWindowExW(
            Default::default(),
            PCWSTR(static_class.as_ptr()),
            PCWSTR(note_text.as_ptr()),
            WS_CHILD | WS_VISIBLE,
            325, 248, 390, 20,
            Some(self.hwnd),
            None,
            Some(hinstance),
            None,
        ).unwrap_or_default();
        set_font_for_window(hnote, self.hfont);

        // 5. 課金監視・通知設定グループ
        let billing_title = to_wide_null(self.lang.settings_billing_section_title());
        let hlbl_billing_title = CreateWindowExW(
            Default::default(),
            PCWSTR(static_class.as_ptr()),
            PCWSTR(billing_title.as_ptr()),
            WS_CHILD | WS_VISIBLE,
            20, 282, 700, 20,
            Some(self.hwnd),
            None,
            Some(hinstance),
            None,
        ).unwrap_or_default();
        set_font_for_window(hlbl_billing_title, self.hfont);

        // チェック間隔
        let interval_label = to_wide_null(self.lang.settings_billing_interval_label());
        let hlbl_interval = CreateWindowExW(
            Default::default(),
            PCWSTR(static_class.as_ptr()),
            PCWSTR(interval_label.as_ptr()),
            WS_CHILD | WS_VISIBLE,
            20, 308, 185, 20,
            Some(self.hwnd),
            None,
            Some(hinstance),
            None,
        ).unwrap_or_default();
        set_font_for_window(hlbl_interval, self.hfont);

        let interval_str = to_wide_null(&self.config.billing.check_interval_mins.to_string());
        self.hwnd_billing_interval = CreateWindowExW(
            WS_EX_CLIENTEDGE,
            PCWSTR(edit_class.as_ptr()),
            PCWSTR(interval_str.as_ptr()),
            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_BORDER.0 | ES_NUMBER as u32),
            210, 306, 50, 24,
            Some(self.hwnd),
            Some(windows::Win32::UI::WindowsAndMessaging::HMENU(IDC_EDIT_BILLING_INTERVAL as *mut _)),
            Some(hinstance),
            None,
        ).unwrap_or_default();
        set_font_for_window(self.hwnd_billing_interval, self.hfont);

        // ドライブ個別設定に関する案内注記
        let per_drive_note = to_wide_null(self.lang.settings_billing_per_drive_note());
        let hnote_billing_per_drive = CreateWindowExW(
            Default::default(),
            PCWSTR(static_class.as_ptr()),
            PCWSTR(per_drive_note.as_ptr()),
            WS_CHILD | WS_VISIBLE,
            20, 340, 700, 24,
            Some(self.hwnd),
            None,
            Some(hinstance),
            None,
        ).unwrap_or_default();
        set_font_for_window(hnote_billing_per_drive, self.hfont);

        // 6. 再起動の注意書きラベル
        let warn_text = to_wide_null(self.lang.settings_restart_note());
        let hwarn = CreateWindowExW(
            Default::default(),
            PCWSTR(static_class.as_ptr()),
            PCWSTR(warn_text.as_ptr()),
            WS_CHILD | WS_VISIBLE,
            20, 380, 700, 20,
            Some(self.hwnd),
            None,
            Some(hinstance),
            None,
        ).unwrap_or_default();
        set_font_for_window(hwarn, self.hfont);

        // 7. 下部ボタン
        let folder_text = to_wide_null(self.lang.settings_btn_open_folder());
        let hbtn_folder = CreateWindowExW(
            Default::default(),
            PCWSTR(btn_class.as_ptr()),
            PCWSTR(folder_text.as_ptr()),
            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | BS_PUSHBUTTON as u32),
            20, 420, 180, 36,
            Some(self.hwnd),
            Some(windows::Win32::UI::WindowsAndMessaging::HMENU(IDC_BTN_OPEN_FOLDER as *mut _)),
            Some(hinstance),
            None,
        ).unwrap_or_default();
        set_font_for_window(hbtn_folder, self.hfont);

        let save_text = to_wide_null(self.lang.settings_btn_save());
        let hbtn_save = CreateWindowExW(
            Default::default(),
            PCWSTR(btn_class.as_ptr()),
            PCWSTR(save_text.as_ptr()),
            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | BS_DEFPUSHBUTTON as u32),
            485, 420, 110, 36,
            Some(self.hwnd),
            Some(windows::Win32::UI::WindowsAndMessaging::HMENU(IDC_BTN_SAVE as *mut _)),
            Some(hinstance),
            None,
        ).unwrap_or_default();
        set_font_for_window(hbtn_save, self.hfont);

        let cancel_text = to_wide_null(self.lang.settings_btn_close());
        let hbtn_cancel = CreateWindowExW(
            Default::default(),
            PCWSTR(btn_class.as_ptr()),
            PCWSTR(cancel_text.as_ptr()),
            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | BS_PUSHBUTTON as u32),
            605, 420, 110, 36,
            Some(self.hwnd),
            Some(windows::Win32::UI::WindowsAndMessaging::HMENU(IDC_BTN_CANCEL as *mut _)),
            Some(hinstance),
            None,
        ).unwrap_or_default();
        set_font_for_window(hbtn_cancel, self.hfont);
    }


    unsafe fn init_list_columns(&self) {
        let col_names = self.lang.settings_list_columns();
        let cols = [
            (col_names[0], 95),
            (col_names[1], 45),
            (col_names[2], 50),
            (col_names[3], 70),
            (col_names[4], 95),
            (col_names[5], 110),
            (col_names[6], 90),
        ];

        for (i, (title, width)) in cols.iter().enumerate() {
            let title_wide = to_wide_null(title);
            let mut lvc = LVCOLUMNW {
                mask: LVCF_TEXT | LVCF_WIDTH | LVCF_SUBITEM,
                cx: *width,
                pszText: windows::core::PWSTR(title_wide.as_ptr() as *mut _),
                iSubItem: i as i32,
                ..Default::default()
            };
            let _ = send_msg(
                self.hwnd_list,
                LVM_INSERTCOLUMNW,
                i,
                &mut lvc as *mut _ as isize,
            );
        }
    }

    unsafe fn populate_list(&self) {
        let _ = send_msg(self.hwnd_list, LVM_DELETEALLITEMS, 0, 0);

        for (row_idx, d) in self.config.drives.iter().enumerate() {
            let name_wide = to_wide_null(&d.name);
            let mut lvi = LVITEMW {
                mask: LVIF_TEXT,
                iItem: row_idx as i32,
                iSubItem: 0,
                pszText: windows::core::PWSTR(name_wide.as_ptr() as *mut _),
                ..Default::default()
            };
            let _ = send_msg(
                self.hwnd_list,
                LVM_INSERTITEMW,
                0,
                &mut lvi as *mut _ as isize,
            );

            // サブアイテム
            let drive_str = format!("{}:", d.drive_letter);
            self.set_list_subitem(row_idx, 1, &drive_str);

            let mode_str = if d.read_only { "RO" } else { "RW" };
            self.set_list_subitem(row_idx, 2, mode_str);

            let cov_str = self.lang.settings_cov_display(matches!(d.coverage, Coverage::Jp));
            self.set_list_subitem(row_idx, 3, cov_str);

            self.set_list_subitem(row_idx, 4, &d.root_path);

            let auth_str = if let Some(p) = &d.soracom_profile {
                format!("CLI: {}", p)
            } else if d.auth_key_id.is_some() {
                "AuthKey/Secret".to_string()
            } else {
                self.lang.settings_auth_default().to_string()
            };
            self.set_list_subitem(row_idx, 5, &auth_str);

            let auto_ro_str = match d.auto_ro_threshold {
                Some(th) if th > 0.0 => format!("{}", th),
                _ => "-".to_string(),
            };
            self.set_list_subitem(row_idx, 6, &auto_ro_str);
        }
    }

    unsafe fn set_list_subitem(&self, row: usize, col: usize, text: &str) {
        let wide = to_wide_null(text);
        let mut lvi = LVITEMW {
            mask: LVIF_TEXT,
            iItem: row as i32,
            iSubItem: col as i32,
            pszText: windows::core::PWSTR(wide.as_ptr() as *mut _),
            ..Default::default()
        };
        let _ = send_msg(
            self.hwnd_list,
            LVM_SETITEMW,
            0,
            &mut lvi as *mut _ as isize,
        );
    }

    unsafe fn get_selected_drive_index(&self) -> Option<usize> {
        let sel = send_msg(
            self.hwnd_list,
            LVM_GETNEXTITEM,
            !0 as usize,
            LVNI_SELECTED as isize,
        );
        if sel.0 >= 0 && (sel.0 as usize) < self.config.drives.len() {
            Some(sel.0 as usize)
        } else {
            None
        }
    }

    unsafe fn on_add_drive(&mut self) {
        let existing_letters: Vec<char> = self.config.drives.iter()
            .filter_map(|d| d.normalized_drive_letter().ok())
            .collect();

        // 未使用の候補文字 (S から順に逆引き)
        let default_letter = ('D'..='Z')
            .rev()
            .find(|c| !existing_letters.contains(c))
            .unwrap_or('S');

        let initial = DriveConfig {
            name: format!("drive-{}", self.config.drives.len() + 1),
            drive_letter: default_letter.to_string(),
            coverage: Coverage::Jp,
            root_path: "/".to_string(),
            read_only: true,
            auth_key_id: None,
            auth_key: None,
            soracom_profile: Some("default".to_string()),
            volume_label: None,
            enable_notification: true,
            notification_threshold: 0.0,
            auto_ro_threshold: None,
        };


        if let Some(new_drive) = DriveEditDialog::show(self.hwnd, Some(&initial), &self.config.drives, None, self.lang) {
            self.config.drives.push(new_drive);
            self.populate_list();
        }
    }

    unsafe fn on_edit_drive(&mut self) {
        if let Some(idx) = self.get_selected_drive_index() {
            let current = &self.config.drives[idx];
            if let Some(updated) = DriveEditDialog::show(self.hwnd, Some(current), &self.config.drives, Some(idx), self.lang) {
                self.config.drives[idx] = updated;
                self.populate_list();
            }
        } else {
            let (msg_str, title_str) = self.lang.settings_select_drive_to_edit();
            let msg = to_wide_null(msg_str);
            let title = to_wide_null(title_str);
            let _ = MessageBoxW(Some(self.hwnd), PCWSTR(msg.as_ptr()), PCWSTR(title.as_ptr()), MB_OK | MB_ICONINFORMATION);
        }
    }

    unsafe fn on_delete_drive(&mut self) {
        if let Some(idx) = self.get_selected_drive_index() {
            let drive_name = &self.config.drives[idx].name;
            let (msg_str, title_str) = self.lang.settings_confirm_delete_drive(drive_name);
            let msg = to_wide_null(&msg_str);
            let title = to_wide_null(title_str);
            let res = MessageBoxW(Some(self.hwnd), PCWSTR(msg.as_ptr()), PCWSTR(title.as_ptr()), MB_YESNO | MB_ICONQUESTION);
            if res == IDYES {
                self.config.drives.remove(idx);
                self.populate_list();
            }
        } else {
            let (msg_str, title_str) = self.lang.settings_select_drive_to_delete();
            let msg = to_wide_null(msg_str);
            let title = to_wide_null(title_str);
            let _ = MessageBoxW(Some(self.hwnd), PCWSTR(msg.as_ptr()), PCWSTR(title.as_ptr()), MB_OK | MB_ICONINFORMATION);
        }
    }

    unsafe fn on_save(&mut self) {
        // キャッシュTTLの読み取り
        let ttl_text = get_window_string(self.hwnd_ttl);
        if let Ok(val) = ttl_text.trim().parse::<u64>() {
            self.config.metadata_cache_ttl_secs = val;
        }

        // 課金設定の読み取り
        let interval_text = get_window_string(self.hwnd_billing_interval);
        if let Ok(val) = interval_text.trim().parse::<u32>() {
            self.config.billing.check_interval_mins = std::cmp::max(val, 5);
        }

        match self.config.save_to_file(&self.config_path) {
            Ok(_) => {
                info!("Saved configuration successfully to {}", self.config_path.display());
                let (msg_str, title_str) = self.lang.settings_save_success(&self.config_path.display().to_string());
                let msg = to_wide_null(&msg_str);
                let title = to_wide_null(title_str);
                let _ = MessageBoxW(Some(self.hwnd), PCWSTR(msg.as_ptr()), PCWSTR(title.as_ptr()), MB_OK | MB_ICONINFORMATION);
                let _ = DestroyWindow(self.hwnd);
            }
            Err(e) => {
                let (msg_str, title_str) = self.lang.settings_save_error(&format!("{:?}", e));
                let msg = to_wide_null(&msg_str);
                let title = to_wide_null(title_str);
                let _ = MessageBoxW(Some(self.hwnd), PCWSTR(msg.as_ptr()), PCWSTR(title.as_ptr()), MB_OK | MB_ICONERROR);
            }
        }
    }
}

unsafe extern "system" fn settings_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut SettingsWindowState;

    match msg {
        WM_COMMAND => {
            let id = (wparam.0 & 0xffff) as isize;
            if !ptr.is_null() {
                let state = &mut *ptr;
                match id {
                    IDC_BTN_ADD => {
                        state.on_add_drive();
                        return LRESULT(0);
                    }
                    IDC_BTN_EDIT => {
                        state.on_edit_drive();
                        return LRESULT(0);
                    }
                    IDC_BTN_DELETE => {
                        state.on_delete_drive();
                        return LRESULT(0);
                    }
                    IDC_BTN_SAVE => {
                        state.on_save();
                        return LRESULT(0);
                    }
                    IDC_BTN_CANCEL => {
                        let _ = DestroyWindow(hwnd);
                        return LRESULT(0);
                    }
                    IDC_BTN_OPEN_FOLDER => {
                        let dir = state.config_path.parent().unwrap_or_else(|| Path::new("."));
                        let _ = Command::new("explorer.exe").arg(dir).spawn();
                        return LRESULT(0);
                    }
                    _ => {}
                }
            }
            LRESULT(0)
        }
        WM_NOTIFY => {
            let nmhdr = &*(lparam.0 as *const NMHDR);
            if nmhdr.idFrom == IDC_LISTVIEW as usize && nmhdr.code == NM_DBLCLK {
                if !ptr.is_null() {
                    let state = &mut *ptr;
                    state.on_edit_drive();
                }
                return LRESULT(0);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_DESTROY => {
            if !ptr.is_null() {
                let state = &mut *ptr;
                if !state.hfont.0.is_null() {
                    let _ = DeleteObject(state.hfont.into());
                }
            }
            SETTINGS_HWND.store(0, Ordering::SeqCst);
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

// =========================================================================
// ドライブ追加・編集ダイアログ
// =========================================================================

struct DriveEditDialog {
    _parent: HWND,
    hwnd: HWND,
    hfont: HFONT,
    lang: Language,
    result: Option<DriveConfig>,
    // コントロール HWND
    edt_name: HWND,
    cmb_letter: HWND,
    cmb_coverage: HWND,
    edt_root_path: HWND,
    cmb_mode: HWND,
    cmb_auth_type: HWND,
    edt_profile: HWND,
    edt_key_id: HWND,
    edt_key_secret: HWND,
    chk_billing_notify: HWND,
    edt_billing_notify_th: HWND,
    edt_billing_auto_ro: HWND,
    existing_drives: Vec<DriveConfig>,
    editing_index: Option<usize>,
}


const IDC_DLG_OK: isize = 4001;
const IDC_DLG_CANCEL: isize = 4002;
const IDC_DLG_AUTH_COMBO: isize = 4003;

impl DriveEditDialog {
    unsafe fn show(
        parent: HWND,
        initial: Option<&DriveConfig>,
        all_drives: &[DriveConfig],
        editing_idx: Option<usize>,
        lang: Language,
    ) -> Option<DriveConfig> {
        let class_name = to_wide_null("HarvestFilesDriveEditClass");
        let hinstance = GetModuleHandleW(None).unwrap_or_default();

        let wnd_class = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(drive_edit_wndproc),
            hInstance: hinstance.into(),
            lpszClassName: PCWSTR(class_name.as_ptr()),
            hbrBackground: windows::Win32::Graphics::Gdi::HBRUSH((windows::Win32::Graphics::Gdi::COLOR_BTNFACE.0 + 1) as *mut _),
            ..Default::default()
        };
        RegisterClassExW(&wnd_class);

        let title_text = lang.drive_dialog_title(editing_idx.is_some());
        let title_wide = to_wide_null(title_text);

        let width = 500;
        let height = 580;
        let mut parent_rc = RECT::default();
        let _ = GetWindowRect(parent, &mut parent_rc);
        let x = parent_rc.left + (parent_rc.right - parent_rc.left - width) / 2;
        let y = parent_rc.top + (parent_rc.bottom - parent_rc.top - height) / 2;

        let hwnd = CreateWindowExW(
            WS_EX_DLGMODALFRAME | WS_EX_WINDOWEDGE,
            PCWSTR(class_name.as_ptr()),
            PCWSTR(title_wide.as_ptr()),
            WS_CAPTION | WS_SYSMENU | WS_VISIBLE,
            x,
            y,
            width,
            height,
            Some(parent),
            None,
            Some(hinstance.into()),
            None,
        ).ok()?;

        let mut dialog = Box::new(Self {
            _parent: parent,
            hwnd,
            hfont: create_gui_font(),
            lang,
            result: None,
            edt_name: HWND::default(),
            cmb_letter: HWND::default(),
            cmb_coverage: HWND::default(),
            edt_root_path: HWND::default(),
            cmb_mode: HWND::default(),
            cmb_auth_type: HWND::default(),
            edt_profile: HWND::default(),
            edt_key_id: HWND::default(),
            edt_key_secret: HWND::default(),
            chk_billing_notify: HWND::default(),
            edt_billing_notify_th: HWND::default(),
            edt_billing_auto_ro: HWND::default(),
            existing_drives: all_drives.to_vec(),
            editing_index: editing_idx,
        });


        let ptr = dialog.as_mut() as *mut Self;
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr as isize);

        // 親ウィンドウを無効化（モーダル化）
        let _ = EnableWindow(parent, false);

        dialog.init_controls(hinstance.into(), initial);

        // メッセージループ
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);

            // ダイアログが閉じられたら抜ける
            if !IsWindow(Some(hwnd)).as_bool() {
                break;
            }
        }

        let _ = EnableWindow(parent, true);
        let _ = SetForegroundWindow(parent);

        if !dialog.hfont.0.is_null() {
            let _ = DeleteObject(dialog.hfont.into());
        }

        dialog.result
    }

    unsafe fn init_controls(&mut self, hinstance: windows::Win32::Foundation::HINSTANCE, initial: Option<&DriveConfig>) {
        let static_class = to_wide_null("STATIC");
        let edit_class = to_wide_null("EDIT");
        let combo_class = to_wide_null("COMBOBOX");
        let btn_class = to_wide_null("BUTTON");

        let create_label = |text: &str, y: i32| -> HWND {
            let t_wide = to_wide_null(text);
            let h = CreateWindowExW(
                Default::default(),
                PCWSTR(static_class.as_ptr()),
                PCWSTR(t_wide.as_ptr()),
                WS_CHILD | WS_VISIBLE,
                25, y + 3, 140, 20,
                Some(self.hwnd),
                None,
                Some(hinstance),
                None,
            ).unwrap_or_default();
            set_font_for_window(h, self.hfont);
            h
        };

        // 1. ドライブ名
        create_label(self.lang.drive_field_name(), 20);
        let default_name = initial.map(|d| d.name.as_str()).unwrap_or("harvest-drive");
        let name_wide = to_wide_null(default_name);
        self.edt_name = CreateWindowExW(
            WS_EX_CLIENTEDGE,
            PCWSTR(edit_class.as_ptr()),
            PCWSTR(name_wide.as_ptr()),
            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_BORDER.0 | ES_AUTOHSCROLL as u32),
            170, 20, 280, 24,
            Some(self.hwnd),
            None,
            Some(hinstance),
            None,
        ).unwrap_or_default();
        set_font_for_window(self.edt_name, self.hfont);

        // 2. ドライブ文字
        create_label(self.lang.drive_field_letter(), 55);
        self.cmb_letter = CreateWindowExW(
            Default::default(),
            PCWSTR(combo_class.as_ptr()),
            PCWSTR::null(),
            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_VSCROLL.0 | CBS_DROPDOWNLIST as u32),
            170, 55, 100, 200,
            Some(self.hwnd),
            None,
            Some(hinstance),
            None,
        ).unwrap_or_default();
        set_font_for_window(self.cmb_letter, self.hfont);

        let initial_char = initial.and_then(|d| d.normalized_drive_letter().ok()).unwrap_or('S');
        let mut cur_sel = 0;
        let mut item_count = 0;
        for c in 'D'..='Z' {
            let item_str = format!("{}:", c);
            let item_wide = to_wide_null(&item_str);
            let _ = send_msg(
                self.cmb_letter,
                CB_ADDSTRING,
                0,
                item_wide.as_ptr() as isize,
            );
            if c == initial_char {
                cur_sel = item_count;
            }
            item_count += 1;
        }
        let _ = send_msg(self.cmb_letter, CB_SETCURSEL, cur_sel, 0);

        // 3. カバレッジ
        create_label(self.lang.drive_field_coverage(), 90);
        self.cmb_coverage = CreateWindowExW(
            Default::default(),
            PCWSTR(combo_class.as_ptr()),
            PCWSTR::null(),
            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | CBS_DROPDOWNLIST as u32),
            170, 90, 280, 100,
            Some(self.hwnd),
            None,
            Some(hinstance),
            None,
        ).unwrap_or_default();
        set_font_for_window(self.cmb_coverage, self.hfont);

        let cov_items = self.lang.drive_cov_items();
        for s in &cov_items {
            let s_wide = to_wide_null(s);
            let _ = send_msg(self.cmb_coverage, CB_ADDSTRING, 0, s_wide.as_ptr() as isize);
        }
        let cov_idx = match initial.map(|d| d.coverage).unwrap_or(Coverage::Jp) {
            Coverage::Jp => 0,
            Coverage::G => 1,
        };
        let _ = send_msg(self.cmb_coverage, CB_SETCURSEL, cov_idx, 0);

        // 4. ルートパス
        create_label(self.lang.drive_field_root_path(), 125);
        let default_root = initial.map(|d| d.root_path.as_str()).unwrap_or("/");
        let root_wide = to_wide_null(default_root);
        self.edt_root_path = CreateWindowExW(
            WS_EX_CLIENTEDGE,
            PCWSTR(edit_class.as_ptr()),
            PCWSTR(root_wide.as_ptr()),
            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_BORDER.0 | ES_AUTOHSCROLL as u32),
            170, 125, 280, 24,
            Some(self.hwnd),
            None,
            Some(hinstance),
            None,
        ).unwrap_or_default();
        set_font_for_window(self.edt_root_path, self.hfont);

        // 5. モード
        create_label(self.lang.drive_field_mode(), 160);
        self.cmb_mode = CreateWindowExW(
            Default::default(),
            PCWSTR(combo_class.as_ptr()),
            PCWSTR::null(),
            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | CBS_DROPDOWNLIST as u32),
            170, 160, 280, 100,
            Some(self.hwnd),
            None,
            Some(hinstance),
            None,
        ).unwrap_or_default();
        set_font_for_window(self.cmb_mode, self.hfont);

        let mode_items = self.lang.drive_mode_items();
        for s in &mode_items {
            let s_wide = to_wide_null(s);
            let _ = send_msg(self.cmb_mode, CB_ADDSTRING, 0, s_wide.as_ptr() as isize);
        }
        let mode_idx = if initial.map(|d| d.read_only).unwrap_or(true) { 0 } else { 1 };
        let _ = send_msg(self.cmb_mode, CB_SETCURSEL, mode_idx, 0);

        // 6. 認証方式
        create_label(self.lang.drive_field_auth_type(), 195);
        self.cmb_auth_type = CreateWindowExW(
            Default::default(),
            PCWSTR(combo_class.as_ptr()),
            PCWSTR::null(),
            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | CBS_DROPDOWNLIST as u32),
            170, 195, 280, 100,
            Some(self.hwnd),
            Some(windows::Win32::UI::WindowsAndMessaging::HMENU(IDC_DLG_AUTH_COMBO as *mut _)),
            Some(hinstance),
            None,
        ).unwrap_or_default();
        set_font_for_window(self.cmb_auth_type, self.hfont);

        let auth_items = self.lang.drive_auth_items();
        for s in &auth_items {
            let s_wide = to_wide_null(s);
            let _ = send_msg(self.cmb_auth_type, CB_ADDSTRING, 0, s_wide.as_ptr() as isize);
        }
        let is_direct_key = initial.map(|d| d.auth_key_id.is_some()).unwrap_or(false);
        let auth_idx = if is_direct_key { 1 } else { 0 };
        let _ = send_msg(self.cmb_auth_type, CB_SETCURSEL, auth_idx, 0);

        // 7. CLIプロファイル名
        create_label(self.lang.drive_field_profile(), 230);
        let default_prof = initial.and_then(|d| d.soracom_profile.as_deref()).unwrap_or("default");
        let prof_wide = to_wide_null(default_prof);
        self.edt_profile = CreateWindowExW(
            WS_EX_CLIENTEDGE,
            PCWSTR(edit_class.as_ptr()),
            PCWSTR(prof_wide.as_ptr()),
            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_BORDER.0 | ES_AUTOHSCROLL as u32),
            170, 230, 280, 24,
            Some(self.hwnd),
            None,
            Some(hinstance),
            None,
        ).unwrap_or_default();
        set_font_for_window(self.edt_profile, self.hfont);

        // 8. AuthKeyId
        create_label(self.lang.drive_field_key_id(), 265);
        let default_key_id = initial.and_then(|d| d.auth_key_id.as_deref()).unwrap_or("");
        let key_id_wide = to_wide_null(default_key_id);
        self.edt_key_id = CreateWindowExW(
            WS_EX_CLIENTEDGE,
            PCWSTR(edit_class.as_ptr()),
            PCWSTR(key_id_wide.as_ptr()),
            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_BORDER.0 | ES_AUTOHSCROLL as u32),
            170, 265, 280, 24,
            Some(self.hwnd),
            None,
            Some(hinstance),
            None,
        ).unwrap_or_default();
        set_font_for_window(self.edt_key_id, self.hfont);

        // 9. AuthKeySecret
        create_label(self.lang.drive_field_key_secret(), 300);
        let default_secret = initial.and_then(|d| d.auth_key.as_deref()).unwrap_or("");
        let secret_wide = to_wide_null(default_secret);
        self.edt_key_secret = CreateWindowExW(
            WS_EX_CLIENTEDGE,
            PCWSTR(edit_class.as_ptr()),
            PCWSTR(secret_wide.as_ptr()),
            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_BORDER.0 | (ES_AUTOHSCROLL | ES_PASSWORD) as u32),
            170, 300, 280, 24,
            Some(self.hwnd),
            None,
            Some(hinstance),
            None,
        ).unwrap_or_default();
        set_font_for_window(self.edt_key_secret, self.hfont);

        self.update_auth_fields_state();

        // 10. 課金監視・通知設定グループ
        create_label(self.lang.drive_field_billing_group(), 335);

        // 通知チェックボックス
        let notify_label = to_wide_null(self.lang.drive_field_billing_notify());
        self.chk_billing_notify = CreateWindowExW(
            Default::default(),
            PCWSTR(btn_class.as_ptr()),
            PCWSTR(notify_label.as_ptr()),
            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | BS_AUTOCHECKBOX as u32),
            170, 335, 280, 24,
            Some(self.hwnd),
            None,
            Some(hinstance),
            None,
        ).unwrap_or_default();
        set_font_for_window(self.chk_billing_notify, self.hfont);
        let init_notify = initial.map(|d| d.enable_notification).unwrap_or(true);
        send_msg(self.chk_billing_notify, BM_SETCHECK, if init_notify { 1 } else { 0 }, 0);

        // 通知下限金額 (Y: 368)
        create_label(self.lang.drive_field_billing_notify_th(), 368);
        let notify_th_val = initial.map(|d| d.notification_threshold).unwrap_or(0.0);
        let notify_th_wide = to_wide_null(&notify_th_val.to_string());
        self.edt_billing_notify_th = CreateWindowExW(
            WS_EX_CLIENTEDGE,
            PCWSTR(edit_class.as_ptr()),
            PCWSTR(notify_th_wide.as_ptr()),
            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_BORDER.0),
            170, 366, 100, 24,
            Some(self.hwnd),
            None,
            Some(hinstance),
            None,
        ).unwrap_or_default();
        set_font_for_window(self.edt_billing_notify_th, self.hfont);

        // 自動RO上限金額 (Y: 401)
        create_label(self.lang.drive_field_billing_auto_ro(), 401);
        let auto_ro_val = initial.and_then(|d| d.auto_ro_threshold).map(|v| v.to_string()).unwrap_or_else(|| "0".to_string());
        let auto_ro_wide = to_wide_null(&auto_ro_val);
        self.edt_billing_auto_ro = CreateWindowExW(
            WS_EX_CLIENTEDGE,
            PCWSTR(edit_class.as_ptr()),
            PCWSTR(auto_ro_wide.as_ptr()),
            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_BORDER.0),
            170, 399, 100, 24,
            Some(self.hwnd),
            None,
            Some(hinstance),
            None,
        ).unwrap_or_default();
        set_font_for_window(self.edt_billing_auto_ro, self.hfont);

        let auto_ro_hint = to_wide_null(self.lang.drive_field_billing_auto_ro_hint());
        let hlbl_hint = CreateWindowExW(
            Default::default(),
            PCWSTR(static_class.as_ptr()),
            PCWSTR(auto_ro_hint.as_ptr()),
            WS_CHILD | WS_VISIBLE,
            280, 402, 180, 20,
            Some(self.hwnd),
            None,
            Some(hinstance),
            None,
        ).unwrap_or_default();
        set_font_for_window(hlbl_hint, self.hfont);

        // 通貨に関する注記 (Y: 435, 455)
        let note_cur = to_wide_null(self.lang.drive_field_billing_currency_note());
        let hnote_cur = CreateWindowExW(
            Default::default(),
            PCWSTR(static_class.as_ptr()),
            PCWSTR(note_cur.as_ptr()),
            WS_CHILD | WS_VISIBLE,
            25, 435, 445, 18,
            Some(self.hwnd),
            None,
            Some(hinstance),
            None,
        ).unwrap_or_default();
        set_font_for_window(hnote_cur, self.hfont);

        let note_ro = to_wide_null(self.lang.drive_field_billing_auto_ro_note());
        let hnote_ro = CreateWindowExW(
            Default::default(),
            PCWSTR(static_class.as_ptr()),
            PCWSTR(note_ro.as_ptr()),
            WS_CHILD | WS_VISIBLE,
            25, 455, 445, 18,
            Some(self.hwnd),
            None,
            Some(hinstance),
            None,
        ).unwrap_or_default();
        set_font_for_window(hnote_ro, self.hfont);

        // 11. OK & キャンセルボタン (Y: 488)
        let ok_text = to_wide_null(self.lang.drive_btn_ok());
        let hbtn_ok = CreateWindowExW(
            Default::default(),
            PCWSTR(btn_class.as_ptr()),
            PCWSTR(ok_text.as_ptr()),
            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | BS_DEFPUSHBUTTON as u32),
            240, 488, 100, 34,
            Some(self.hwnd),
            Some(windows::Win32::UI::WindowsAndMessaging::HMENU(IDC_DLG_OK as *mut _)),
            Some(hinstance),
            None,
        ).unwrap_or_default();
        set_font_for_window(hbtn_ok, self.hfont);

        let cancel_text = to_wide_null(self.lang.drive_btn_cancel());
        let hbtn_cancel = CreateWindowExW(
            Default::default(),
            PCWSTR(btn_class.as_ptr()),
            PCWSTR(cancel_text.as_ptr()),
            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | BS_PUSHBUTTON as u32),
            350, 488, 100, 34,
            Some(self.hwnd),
            Some(windows::Win32::UI::WindowsAndMessaging::HMENU(IDC_DLG_CANCEL as *mut _)),
            Some(hinstance),
            None,
        ).unwrap_or_default();
        set_font_for_window(hbtn_cancel, self.hfont);
    }

    unsafe fn update_auth_fields_state(&self) {
        let sel = send_msg(self.cmb_auth_type, CB_GETCURSEL, 0, 0).0;
        let is_profile = sel == 0;

        let _ = EnableWindow(self.edt_profile, is_profile);
        let _ = EnableWindow(self.edt_key_id, !is_profile);
        let _ = EnableWindow(self.edt_key_secret, !is_profile);
    }

    unsafe fn on_ok(&mut self) -> bool {
        let err_title = to_wide_null(self.lang.drive_err_title());

        let name = get_window_string(self.edt_name).trim().to_string();
        if name.is_empty() {
            let msg = to_wide_null(self.lang.drive_err_empty_name());
            let _ = MessageBoxW(Some(self.hwnd), PCWSTR(msg.as_ptr()), PCWSTR(err_title.as_ptr()), MB_OK | MB_ICONWARNING);
            return false;
        }

        // ドライブ文字の取得
        let sel_letter_idx = send_msg(self.cmb_letter, CB_GETCURSEL, 0, 0).0 as usize;
        let drive_char = (b'D' + sel_letter_idx as u8) as char;
        let drive_letter = drive_char.to_string();

        // 重複チェック
        for (i, other) in self.existing_drives.iter().enumerate() {
            if Some(i) == self.editing_index {
                continue;
            }
            if other.normalized_drive_letter().ok() == Some(drive_char) {
                let msg = to_wide_null(&self.lang.drive_err_letter_duplicate(drive_char));
                let _ = MessageBoxW(Some(self.hwnd), PCWSTR(msg.as_ptr()), PCWSTR(err_title.as_ptr()), MB_OK | MB_ICONWARNING);
                return false;
            }
            if other.name.eq_ignore_ascii_case(&name) {
                let msg = to_wide_null(&self.lang.drive_err_name_duplicate(&name));
                let _ = MessageBoxW(Some(self.hwnd), PCWSTR(msg.as_ptr()), PCWSTR(err_title.as_ptr()), MB_OK | MB_ICONWARNING);
                return false;
            }
        }

        // カバレッジ
        let cov_sel = send_msg(self.cmb_coverage, CB_GETCURSEL, 0, 0).0;
        let coverage = if cov_sel == 1 { Coverage::G } else { Coverage::Jp };

        // ルートパス
        let mut root_path = get_window_string(self.edt_root_path).trim().to_string();
        if root_path.is_empty() {
            root_path = "/".to_string();
        }
        if !root_path.starts_with('/') {
            root_path = format!("/{}", root_path);
        }

        // モード
        let mode_sel = send_msg(self.cmb_mode, CB_GETCURSEL, 0, 0).0;
        let read_only = mode_sel == 0;

        // 認証
        let auth_sel = send_msg(self.cmb_auth_type, CB_GETCURSEL, 0, 0).0;
        let (auth_key_id, auth_key, soracom_profile) = if auth_sel == 0 {
            let prof = get_window_string(self.edt_profile).trim().to_string();
            let p = if prof.is_empty() { "default".to_string() } else { prof };
            (None, None, Some(p))
        } else {
            let key_id = get_window_string(self.edt_key_id).trim().to_string();
            let key_secret = get_window_string(self.edt_key_secret).trim().to_string();
            if key_id.is_empty() || key_secret.is_empty() {
                let msg = to_wide_null(self.lang.drive_err_keys_required());
                let _ = MessageBoxW(Some(self.hwnd), PCWSTR(msg.as_ptr()), PCWSTR(err_title.as_ptr()), MB_OK | MB_ICONWARNING);
                return false;
            }
            (Some(key_id), Some(key_secret), None)
        };

        // 課金監視設定
        let enable_notification = send_msg(self.chk_billing_notify, BM_GETCHECK, 0, 0).0 == 1;
        let notification_threshold = get_window_string(self.edt_billing_notify_th)
            .trim()
            .parse::<f64>()
            .unwrap_or(0.0);
        let auto_ro_text = get_window_string(self.edt_billing_auto_ro);
        let auto_ro_threshold = auto_ro_text.trim().parse::<f64>().ok().filter(|&v| v > 0.0);

        self.result = Some(DriveConfig {
            name: name.clone(),
            drive_letter,
            coverage,
            root_path,
            read_only,
            auth_key_id,
            auth_key,
            soracom_profile,
            volume_label: Some(format!("Harvest-{}", name)),
            enable_notification,
            notification_threshold,
            auto_ro_threshold,
        });

        true
    }
}

unsafe extern "system" fn drive_edit_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut DriveEditDialog;

    match msg {
        WM_COMMAND => {
            let id = (wparam.0 & 0xffff) as isize;
            let code = ((wparam.0 >> 16) & 0xffff) as u32;

            if !ptr.is_null() {
                let dlg = &mut *ptr;
                if id == IDC_DLG_AUTH_COMBO && code == CBN_SELCHANGE {
                    dlg.update_auth_fields_state();
                    return LRESULT(0);
                }
                match id {
                    IDC_DLG_OK => {
                        if dlg.on_ok() {
                            let _ = DestroyWindow(hwnd);
                        }
                        return LRESULT(0);
                    }
                    IDC_DLG_CANCEL => {
                        dlg.result = None;
                        let _ = DestroyWindow(hwnd);
                        return LRESULT(0);
                    }
                    _ => {}
                }
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
