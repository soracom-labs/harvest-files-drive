//! 多言語対応 (i18n) モジュール
//! OS の表示言語設定を取得し、日本語または英語で UI の文言を提供します。

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Language {
    Japanese,
    English,
}

#[cfg(windows)]
unsafe extern "system" {
    fn GetUserDefaultUILanguage() -> u16;
}

impl Language {
    /// OS の UI 表示言語設定を判定して言語を返します。
    /// 日本語設定の場合は Japanese、それ以外は English を返します。
    pub fn get_system_language() -> Self {
        #[cfg(windows)]
        {
            let lang_id = unsafe { GetUserDefaultUILanguage() };
            // プライマリ言語 ID (下位 10 ビット)
            let primary = lang_id & 0x03ff;
            const LANG_JAPANESE: u16 = 0x11;
            if primary == LANG_JAPANESE {
                Language::Japanese
            } else {
                Language::English
            }
        }
        #[cfg(not(windows))]
        {
            Language::English
        }
    }

    // =========================================================================
    // タスクトレイ関連
    // =========================================================================

    pub fn tray_tooltip(&self) -> &'static str {
        "SORACOM Harvest Files Drive"
    }

    pub fn tray_menu_title(&self) -> &'static str {
        "SORACOM Harvest Files Drive"
    }

    pub fn tray_menu_open_drive(&self, letter: char, mode: &str, name: &str) -> String {
        match self {
            Language::Japanese => format!("📂 開く: {}: [{}] ({})", letter, mode, name),
            Language::English => format!("📂 Open: {}: [{}] ({})", letter, mode, name),
        }
    }

    pub fn tray_menu_settings(&self) -> &'static str {
        match self {
            Language::Japanese => "⚙ 設定...",
            Language::English => "⚙ Settings...",
        }
    }

    pub fn tray_menu_open_config(&self) -> &'static str {
        match self {
            Language::Japanese => "📁 設定フォルダーを開く",
            Language::English => "📁 Open Config Folder",
        }
    }

    pub fn tray_menu_open_logs(&self) -> &'static str {
        match self {
            Language::Japanese => "📄 ログフォルダーを開く",
            Language::English => "📄 Open Log Folder",
        }
    }

    pub fn tray_menu_autostart(&self) -> &'static str {
        match self {
            Language::Japanese => "✓ Windows 起動時に自動起動",
            Language::English => "✓ Start at Windows logon",
        }
    }

    pub fn tray_menu_exit(&self) -> &'static str {
        match self {
            Language::Japanese => "✖ アンマウントして終了",
            Language::English => "✖ Unmount and Exit",
        }
    }

    pub fn format_currency(amount: f64, currency: &str) -> String {
        if currency.eq_ignore_ascii_case("JPY") {
            format!("¥{:.0}", amount)
        } else if currency.eq_ignore_ascii_case("USD") {
            format!("${:.2}", amount)
        } else {
            format!("{:.2} {}", amount, currency)
        }
    }

    pub fn tray_menu_billing_item(&self, store: f64, export: f64, total: f64, currency: &str) -> String {
        let s = Self::format_currency(store, currency);
        let e = Self::format_currency(export, currency);
        let t = Self::format_currency(total, currency);
        match self {
            Language::Japanese => format!("   💰 今月利用額: {} (保存: {}, 読出: {})", t, s, e),
            Language::English => format!("   💰 Cost: {} (Store: {}, Export: {})", t, s, e),
        }
    }

    pub fn tray_menu_billing_permission_denied(&self) -> &'static str {
        match self {
            Language::Japanese => "   ⚠️ 課金額: 取得権限なし (SAM権限不足)",
            Language::English => "   ⚠️ Cost: Permission Denied (SAM Policy)",
        }
    }

    pub fn tray_menu_billing_loading(&self) -> &'static str {
        match self {
            Language::Japanese => "   ⏳ 課金額: 取得中...",
            Language::English => "   ⏳ Cost: Loading...",
        }
    }

    pub fn tray_menu_billing_error(&self) -> &'static str {
        match self {
            Language::Japanese => "   ⚠️ 課金額: 取得エラー",
            Language::English => "   ⚠️ Cost: Fetch Error",
        }
    }

    pub fn notification_billing_updated_title(&self, letter: char) -> String {
        match self {
            Language::Japanese => format!("Harvest Files 課金額の更新 [{}: ドライブ]", letter),
            Language::English => format!("Harvest Files Billing Update [{}: Drive]", letter),
        }
    }

    pub fn notification_billing_updated_msg(&self, total: f64, store: f64, export: f64, currency: &str) -> String {
        let t = Self::format_currency(total, currency);
        let s = Self::format_currency(store, currency);
        let e = Self::format_currency(export, currency);
        match self {
            Language::Japanese => format!("今月の課金額: {} (保存: {}, 読出: {})", t, s, e),
            Language::English => format!("Monthly charges: {} (Store: {}, Export: {})", t, s, e),
        }
    }

    pub fn notification_auto_ro_title(&self, letter: char) -> String {
        match self {
            Language::Japanese => format!("ROモード自動切り替え [{}: ドライブ]", letter),
            Language::English => format!("Auto-switched to Read-Only [{}: Drive]", letter),
        }
    }

    pub fn notification_auto_ro_msg(&self, letter: char, total: f64, threshold: f64, currency: &str) -> String {
        let t = Self::format_currency(total, currency);
        let th = Self::format_currency(threshold, currency);
        match self {
            Language::Japanese => format!(
                "今月の課金額({})が上限({})に達過したため、{}: ドライブを読み取り専用(RO)に切り替えました。設定ファイルもROに更新されました。",
                t, th, letter
            ),
            Language::English => format!(
                "Monthly cost ({}) reached limit ({}). Drive {}: was switched to Read-Only (RO). Config file was also updated to RO.",
                t, th, letter
            ),
        }
    }


    // =========================================================================
    // メイン設定画面 (SettingsWindowState)
    // =========================================================================

    pub fn settings_window_title(&self) -> &'static str {
        match self {
            Language::Japanese => "SORACOM Harvest Files Drive - 設定",
            Language::English => "SORACOM Harvest Files Drive - Settings",
        }
    }

    pub fn settings_drives_label(&self) -> &'static str {
        match self {
            Language::Japanese => "設定済み Harvest Files ドライブ一覧:",
            Language::English => "Configured Harvest Files Drives:",
        }
    }

    pub fn settings_list_columns(&self) -> [&'static str; 7] {
        match self {
            Language::Japanese => ["名前", "文字", "モード", "カバレッジ", "ルートパス", "認証ソース", "自動RO上限"],
            Language::English => ["Name", "Letter", "Mode", "Coverage", "Root Path", "Auth Source", "Auto-RO Limit"],
        }
    }

    pub fn settings_btn_add(&self) -> &'static str {
        match self {
            Language::Japanese => "追加...",
            Language::English => "Add...",
        }
    }

    pub fn settings_btn_edit(&self) -> &'static str {
        match self {
            Language::Japanese => "編集...",
            Language::English => "Edit...",
        }
    }

    pub fn settings_btn_delete(&self) -> &'static str {
        match self {
            Language::Japanese => "削除",
            Language::English => "Delete",
        }
    }

    pub fn settings_ttl_label(&self) -> &'static str {
        match self {
            Language::Japanese => "メタデータキャッシュ有効期間 (秒):",
            Language::English => "Metadata Cache TTL (seconds):",
        }
    }

    pub fn settings_ttl_note(&self) -> &'static str {
        match self {
            Language::Japanese => "※ ファイル一覧などのキャッシュ時間です（推奨: 10秒）",
            Language::English => "Note: Cache duration for directory listing (recommended: 10s)",
        }
    }

    pub fn settings_restart_note(&self) -> &'static str {
        match self {
            Language::Japanese => "※ 設定変更後、マウント中のドライブに反映するにはアプリの再起動が必要です。",
            Language::English => "Note: Restart application to apply changes to mounted drives.",
        }
    }

    pub fn settings_billing_section_title(&self) -> &'static str {
        match self {
            Language::Japanese => "Harvest Files 利用料金監視の全体設定:",
            Language::English => "Harvest Files Billing Monitoring Settings:",
        }
    }

    pub fn settings_billing_interval_label(&self) -> &'static str {
        match self {
            Language::Japanese => "チェック間隔 (分, 最低5分):",
            Language::English => "Check Interval (mins, min 5):",
        }
    }

    pub fn settings_billing_per_drive_note(&self) -> &'static str {
        match self {
            Language::Japanese => "※ 通貨（JPY / USD / EUR等）に応じた通知ON/OFF・通知下限・自動RO上限は各ドライブの設定で指定できます。",
            Language::English => "Note: Notification ON/OFF, threshold, and auto-RO limit are configured per drive in their respective currency.",
        }
    }


    pub fn settings_btn_open_folder(&self) -> &'static str {
        match self {
            Language::Japanese => "⚙ 設定フォルダーを開く",
            Language::English => "⚙ Open Config Folder",
        }
    }

    pub fn settings_btn_save(&self) -> &'static str {
        match self {
            Language::Japanese => "保存",
            Language::English => "Save",
        }
    }

    pub fn settings_btn_close(&self) -> &'static str {
        match self {
            Language::Japanese => "閉じる",
            Language::English => "Close",
        }
    }

    pub fn settings_cov_display(&self, is_jp: bool) -> &'static str {
        match (self, is_jp) {
            (Language::Japanese, true) => "jp (日本)",
            (Language::Japanese, false) => "g (グローバル)",
            (Language::English, true) => "jp (Japan)",
            (Language::English, false) => "g (Global)",
        }
    }

    pub fn settings_auth_default(&self) -> &'static str {
        match self {
            Language::Japanese => "default プロファイル",
            Language::English => "default profile",
        }
    }

    pub fn settings_select_drive_to_edit(&self) -> (&'static str, &'static str) {
        match self {
            Language::Japanese => ("編集するドライブを一覧から選択してください。", "通知"),
            Language::English => ("Please select a drive from the list to edit.", "Notice"),
        }
    }

    pub fn settings_select_drive_to_delete(&self) -> (&'static str, &'static str) {
        match self {
            Language::Japanese => ("削除するドライブを一覧から選択してください。", "通知"),
            Language::English => ("Please select a drive from the list to delete.", "Notice"),
        }
    }

    pub fn settings_confirm_delete_drive(&self, name: &str) -> (String, &'static str) {
        match self {
            Language::Japanese => (
                format!("ドライブ '{}' を設定から削除してもよろしいですか？", name),
                "ドライブ削除の確認",
            ),
            Language::English => (
                format!("Are you sure you want to remove drive '{}' from settings?", name),
                "Confirm Delete Drive",
            ),
        }
    }

    pub fn settings_save_success(&self, path: &str) -> (String, &'static str) {
        match self {
            Language::Japanese => (
                format!(
                    "設定を保存しました。\n保存先: {}\n\n※ 現在マウント中のドライブへの変更を反映するには、アプリを一度終了して再起動してください。",
                    path
                ),
                "設定保存完了",
            ),
            Language::English => (
                format!(
                    "Settings saved successfully.\nSaved to: {}\n\nNote: Please restart the application to apply changes to currently mounted drives.",
                    path
                ),
                "Settings Saved",
            ),
        }
    }

    pub fn settings_save_error(&self, err: &str) -> (String, &'static str) {
        match self {
            Language::Japanese => (format!("設定の保存に失敗しました:\n{}", err), "エラー"),
            Language::English => (format!("Failed to save settings:\n{}", err), "Error"),
        }
    }

    // =========================================================================
    // ドライブ追加・編集ダイアログ (DriveEditDialog)
    // =========================================================================

    pub fn drive_dialog_title(&self, is_editing: bool) -> &'static str {
        match (self, is_editing) {
            (Language::Japanese, true) => "ドライブ設定の編集",
            (Language::Japanese, false) => "ドライブ設定の追加",
            (Language::English, true) => "Edit Drive Settings",
            (Language::English, false) => "Add Drive Settings",
        }
    }

    pub fn drive_field_name(&self) -> &'static str {
        match self {
            Language::Japanese => "ドライブ識別名:",
            Language::English => "Drive Name:",
        }
    }

    pub fn drive_field_letter(&self) -> &'static str {
        match self {
            Language::Japanese => "ドライブ文字:",
            Language::English => "Drive Letter:",
        }
    }

    pub fn drive_field_coverage(&self) -> &'static str {
        match self {
            Language::Japanese => "SORACOM カバレッジ:",
            Language::English => "SORACOM Coverage:",
        }
    }

    pub fn drive_field_root_path(&self) -> &'static str {
        match self {
            Language::Japanese => "Harvest Files パス:",
            Language::English => "Harvest Files Path:",
        }
    }

    pub fn drive_field_mode(&self) -> &'static str {
        match self {
            Language::Japanese => "アクセスモード:",
            Language::English => "Access Mode:",
        }
    }

    pub fn drive_field_auth_type(&self) -> &'static str {
        match self {
            Language::Japanese => "認証情報ソース:",
            Language::English => "Auth Credentials:",
        }
    }

    pub fn drive_field_profile(&self) -> &'static str {
        match self {
            Language::Japanese => "プロファイル名:",
            Language::English => "Profile Name:",
        }
    }

    pub fn drive_field_key_id(&self) -> &'static str {
        "AuthKeyId:"
    }

    pub fn drive_field_key_secret(&self) -> &'static str {
        "AuthKeySecret:"
    }

    pub fn drive_cov_items(&self) -> [&'static str; 2] {
        match self {
            Language::Japanese => ["jp (日本カバレッジ)", "g (グローバルカバレッジ)"],
            Language::English => ["jp (Japan Coverage)", "g (Global Coverage)"],
        }
    }

    pub fn drive_mode_items(&self) -> [&'static str; 2] {
        match self {
            Language::Japanese => [
                "読み取り専用 (RO - 推奨・安全)",
                "読み書き可能 (RW - アップロード課金あり)",
            ],
            Language::English => [
                "Read Only (RO - Recommended/Safe)",
                "Read/Write (RW - Upload fees apply)",
            ],
        }
    }

    pub fn drive_auth_items(&self) -> [&'static str; 2] {
        match self {
            Language::Japanese => [
                "SORACOM CLI プロファイル (~/.soracom)",
                "認証キー直接指定 (AuthKeyId / Secret)",
            ],
            Language::English => [
                "SORACOM CLI Profile (~/.soracom)",
                "Direct Auth Key (AuthKeyId / Secret)",
            ],
        }
    }

    pub fn drive_btn_ok(&self) -> &'static str {
        "OK"
    }

    pub fn drive_btn_cancel(&self) -> &'static str {
        match self {
            Language::Japanese => "キャンセル",
            Language::English => "Cancel",
        }
    }

    pub fn drive_err_title(&self) -> &'static str {
        match self {
            Language::Japanese => "入力エラー",
            Language::English => "Input Error",
        }
    }

    pub fn drive_err_empty_name(&self) -> &'static str {
        match self {
            Language::Japanese => "ドライブ識別名を入力してください。",
            Language::English => "Please enter a drive name.",
        }
    }

    pub fn drive_err_letter_duplicate(&self, letter: char) -> String {
        match self {
            Language::Japanese => {
                format!("ドライブ文字 '{}:' は既に他のドライブで使用されています。", letter)
            }
            Language::English => {
                format!("Drive letter '{}:' is already used by another drive.", letter)
            }
        }
    }

    pub fn drive_err_name_duplicate(&self, name: &str) -> String {
        match self {
            Language::Japanese => {
                format!("ドライブ識別名 '{}' は既に存在します。", name)
            }
            Language::English => {
                format!("Drive name '{}' already exists.", name)
            }
        }
    }

    pub fn drive_err_keys_required(&self) -> &'static str {
        match self {
            Language::Japanese => "AuthKeyId と AuthKeySecret の両方を入力してください。",
            Language::English => "Please enter both AuthKeyId and AuthKeySecret.",
        }
    }

    pub fn drive_field_billing_group(&self) -> &'static str {
        match self {
            Language::Japanese => "利用料金の監視:",
            Language::English => "Cost Monitoring:",
        }
    }

    pub fn drive_field_billing_notify(&self) -> &'static str {
        match self {
            Language::Japanese => "利用料金の変化時に通知する",
            Language::English => "Notify on cost changes",
        }
    }

    pub fn drive_field_billing_notify_th(&self) -> &'static str {
        match self {
            Language::Japanese => "通知下限金額:",
            Language::English => "Notification Min Cost:",
        }
    }

    pub fn drive_field_billing_auto_ro(&self) -> &'static str {
        match self {
            Language::Japanese => "自動RO上限金額:",
            Language::English => "Auto-RO Cost Limit:",
        }
    }

    pub fn drive_field_billing_auto_ro_hint(&self) -> &'static str {
        match self {
            Language::Japanese => "(0 で無効)",
            Language::English => "(0 to disable)",
        }
    }

    pub fn drive_field_billing_currency_note(&self) -> &'static str {
        match self {
            Language::Japanese => "※ 金額はアカウントの請求通貨（JPY / USD / EUR等）で判定されます。",
            Language::English => "Note: Evaluated in the account's currency (JPY, USD, EUR, etc.).",
        }
    }

    pub fn drive_field_billing_auto_ro_note(&self) -> &'static str {
        match self {
            Language::Japanese => "※ 自動RO化時は安全のためconfig.tomlもROに更新されます。",
            Language::English => "Note: When auto-RO is triggered, config.toml is also updated to RO.",
        }
    }

    // =========================================================================
    // 起動時・トレイエラー
    // =========================================================================

    pub fn error_dialog_title(&self) -> &'static str {
        "Harvest Files Drive"
    }

    pub fn error_load_config(&self, err: &str) -> String {
        match self {
            Language::Japanese => format!(
                "設定ファイルの読み込みに失敗しました。\n{}\n\n設定画面を開いてドライブを設定してください。",
                err
            ),
            Language::English => format!(
                "Failed to load configuration file.\n{}\n\nPlease configure drives in the settings window.",
                err
            ),
        }
    }

    pub fn error_no_drives(&self) -> &'static str {
        match self {
            Language::Japanese => {
                "設定されているドライブがありません。\n設定画面を開いてドライブを追加してください。"
            }
            Language::English => {
                "No drives configured.\nPlease add a drive in the settings window."
            }
        }
    }

    pub fn error_mount_failed(&self, err: &str) -> String {
        match self {
            Language::Japanese => format!("ドライブのマウントに失敗しました:\n\n{}", err),
            Language::English => format!("Failed to mount drive:\n\n{}", err),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_system_language_detection() {
        let lang = Language::get_system_language();
        println!("Detected system language: {:?}", lang);
        assert!(matches!(lang, Language::Japanese | Language::English));
    }

    #[test]
    fn test_language_strings_non_empty() {
        for lang in [Language::Japanese, Language::English] {
            assert!(!lang.tray_tooltip().is_empty());
            assert!(!lang.tray_menu_title().is_empty());
            assert!(!lang.tray_menu_open_drive('Z', "RO", "test").is_empty());
            assert!(!lang.tray_menu_settings().is_empty());
            assert!(!lang.tray_menu_open_config().is_empty());
            assert!(!lang.tray_menu_autostart().is_empty());
            assert!(!lang.tray_menu_exit().is_empty());

            assert!(!lang.settings_window_title().is_empty());
            assert!(!lang.settings_drives_label().is_empty());
            for col in lang.settings_list_columns() {
                assert!(!col.is_empty());
            }
            assert!(!lang.settings_btn_add().is_empty());
            assert!(!lang.settings_btn_edit().is_empty());
            assert!(!lang.settings_btn_delete().is_empty());
            assert!(!lang.settings_ttl_label().is_empty());
            assert!(!lang.settings_ttl_note().is_empty());
            assert!(!lang.settings_restart_note().is_empty());
            assert!(!lang.settings_btn_open_folder().is_empty());
            assert!(!lang.settings_btn_save().is_empty());
            assert!(!lang.settings_btn_close().is_empty());

            assert!(!lang.drive_dialog_title(true).is_empty());
            assert!(!lang.drive_dialog_title(false).is_empty());
            assert!(!lang.drive_field_name().is_empty());
            assert!(!lang.drive_field_letter().is_empty());
            assert!(!lang.drive_field_coverage().is_empty());
            assert!(!lang.drive_field_root_path().is_empty());
            assert!(!lang.drive_field_mode().is_empty());
            assert!(!lang.drive_field_auth_type().is_empty());
            assert!(!lang.drive_field_profile().is_empty());
            assert!(!lang.drive_field_key_id().is_empty());
            assert!(!lang.drive_field_key_secret().is_empty());
            for item in lang.drive_cov_items() {
                assert!(!item.is_empty());
            }
            for item in lang.drive_mode_items() {
                assert!(!item.is_empty());
            }
            for item in lang.drive_auth_items() {
                assert!(!item.is_empty());
            }
            assert!(!lang.drive_btn_ok().is_empty());
            assert!(!lang.drive_btn_cancel().is_empty());
            assert!(!lang.drive_err_title().is_empty());
            assert!(!lang.drive_err_empty_name().is_empty());
            assert!(!lang.drive_err_letter_duplicate('S').is_empty());
            assert!(!lang.drive_err_name_duplicate("foo").is_empty());
            assert!(!lang.drive_err_keys_required().is_empty());
            assert!(!lang.drive_field_billing_group().is_empty());
            assert!(!lang.drive_field_billing_notify().is_empty());
            assert!(!lang.drive_field_billing_notify_th().is_empty());
            assert!(!lang.drive_field_billing_auto_ro().is_empty());
            assert!(!lang.drive_field_billing_auto_ro_hint().is_empty());
            assert!(!lang.drive_field_billing_currency_note().is_empty());
            assert!(!lang.drive_field_billing_auto_ro_note().is_empty());
            assert!(!lang.settings_billing_section_title().is_empty());
            assert!(!lang.settings_billing_interval_label().is_empty());
            assert!(!lang.settings_billing_per_drive_note().is_empty());

            assert!(!lang.error_dialog_title().is_empty());
            assert!(!lang.error_load_config("err").is_empty());
            assert!(!lang.error_no_drives().is_empty());
            assert!(!lang.error_mount_failed("err").is_empty());
        }
    }
}


