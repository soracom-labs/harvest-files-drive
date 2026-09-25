use std::env;
use anyhow::{Context, Result};
use windows::core::PCWSTR;
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_SZ, REG_VALUE_TYPE,
};

const RUN_KEY_PATH: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const APP_REG_NAME: &str = "HarvestFilesDrive";

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// 自動起動が有効になっているか判定
pub fn is_autostart_enabled() -> Result<bool> {
    let subkey_wide = to_wide_null(RUN_KEY_PATH);
    let value_name_wide = to_wide_null(APP_REG_NAME);

    unsafe {
        let mut hkey = HKEY::default();
        let status = RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey_wide.as_ptr()),
            None,
            KEY_READ,
            &mut hkey,
        );

        if status.is_err() {
            return Ok(false);
        }

        let mut val_type = REG_VALUE_TYPE::default();
        let mut data_len = 0u32;
        let query_status = RegQueryValueExW(
            hkey,
            PCWSTR(value_name_wide.as_ptr()),
            None,
            Some(&mut val_type),
            None,
            Some(&mut data_len),
        );

        let _ = RegCloseKey(hkey);

        Ok(query_status.is_ok() && val_type == REG_SZ && data_len > 0)
    }
}

/// 自動起動（Windowsログイン時にタスクトレイで常駐）を有効化
pub fn enable_autostart() -> Result<()> {
    let exe_path = env::current_exe().context("Failed to get current executable path")?;
    let cmd_str = format!("\"{}\" tray", exe_path.display());

    let subkey_wide = to_wide_null(RUN_KEY_PATH);
    let value_name_wide = to_wide_null(APP_REG_NAME);
    let cmd_wide = to_wide_null(&cmd_str);

    unsafe {
        let mut hkey = HKEY::default();
        let open_status = RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey_wide.as_ptr()),
            None,
            KEY_SET_VALUE,
            &mut hkey,
        );
        open_status.ok().context("Failed to open HKCU Run registry key")?;

        let byte_len = (cmd_wide.len() * std::mem::size_of::<u16>()) as u32;
        let byte_slice = std::slice::from_raw_parts(cmd_wide.as_ptr() as *const u8, byte_len as usize);

        let set_status = RegSetValueExW(
            hkey,
            PCWSTR(value_name_wide.as_ptr()),
            None,
            REG_SZ,
            Some(byte_slice),
        );
        let _ = RegCloseKey(hkey);

        set_status.ok().context("Failed to write to Run registry key")?;
    }

    Ok(())
}

/// 自動起動を無効化
pub fn disable_autostart() -> Result<()> {
    let subkey_wide = to_wide_null(RUN_KEY_PATH);
    let value_name_wide = to_wide_null(APP_REG_NAME);

    unsafe {
        let mut hkey = HKEY::default();
        let open_status = RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey_wide.as_ptr()),
            None,
            KEY_SET_VALUE,
            &mut hkey,
        );
        if open_status.is_err() {
            return Ok(());
        }

        let del_status = RegDeleteValueW(hkey, PCWSTR(value_name_wide.as_ptr()));
        let _ = RegCloseKey(hkey);

        // キーが存在しなかった場合もエラーとしない
        if let Err(e) = del_status.ok() {
            if e.code().0 != windows::Win32::Foundation::ERROR_FILE_NOT_FOUND.0 as i32 {
                return Err(e).context("Failed to delete value from Run registry key");
            }
        }
    }

    Ok(())
}
