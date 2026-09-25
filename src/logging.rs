//! ログ出力およびローテーション管理モジュール
//!
//! - %LOCALAPPDATA%\harvest-files-drive\logs にログファイルを出力
//! - 日次ローテーション (harvest-files-drive.log.YYYY-MM-DD)
//! - 保持期間上限 (7日間) および合計容量上限 (20MB) による古いログの自動クリーンアップ
//! - Windows GUI サブシステムでの親コンソール (PowerShell / cmd) アタッチ対応

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use anyhow::{Context, Result};
use tracing_appender::non_blocking::WorkerGuard;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{EnvFilter, Layer};

/// ログの保持期間（7日間）
pub const DEFAULT_MAX_RETENTION_DAYS: u64 = 7;
/// ログの最大合計サイズ（20 MB）
pub const DEFAULT_MAX_TOTAL_SIZE_BYTES: u64 = 20 * 1024 * 1024;
/// ログファイルのプレフィックス
pub const LOG_FILE_PREFIX: &str = "harvest-files-drive.log";

/// ログの保存先ディレクトリ (`%LOCALAPPDATA%\harvest-files-drive\logs`) を取得
pub fn get_log_dir() -> Result<PathBuf> {
    let base = dirs::data_local_dir()
        .or_else(|| dirs::config_dir())
        .or_else(|| dirs::home_dir().map(|h| h.join(".local").join("share")))
        .context("Cannot locate local data directory for logs")?;
    let log_dir = base.join("harvest-files-drive").join("logs");
    fs::create_dir_all(&log_dir)
        .with_context(|| format!("Failed to create log directory: {}", log_dir.display()))?;
    Ok(log_dir)
}

/// 古いログファイルを自動クリーンアップ
///
/// 1. `max_retention_days` を超えた古いログファイルを削除
/// 2. 残ったログファイルの合計サイズが `max_total_size` を超える場合、古いものから順に削除
pub fn cleanup_old_logs(
    log_dir: &Path,
    max_retention_days: u64,
    max_total_size: u64,
) -> Result<()> {
    if !log_dir.exists() {
        return Ok(());
    }

    let mut log_files = Vec::new();
    let now = SystemTime::now();
    let max_age = Duration::from_secs(max_retention_days * 24 * 60 * 60);

    for entry in fs::read_dir(log_dir)? {
        let entry = entry?;
        let path = entry.path();

        if !path.is_file() {
            continue;
        }

        let file_name = match path.file_name().and_then(|n| n.to_str()) {
            Some(n) => n,
            None => continue,
        };

        // プレフィックスが一致するログファイルを対象とする
        if !file_name.starts_with(LOG_FILE_PREFIX) {
            continue;
        }

        let metadata = match entry.metadata() {
            Ok(m) => m,
            Err(_) => continue,
        };

        let modified = metadata.modified().unwrap_or(now);
        let size = metadata.len();

        // 1. 保持期間を超えた古いファイルを削除
        if let Ok(age) = now.duration_since(modified) {
            if age > max_age {
                let _ = fs::remove_file(&path);
                continue;
            }
        }

        log_files.push((path, modified, size));
    }

    // 2. 合計サイズ上限チェック (古い順にソートして上限超過分を削除)
    // 更新日時昇順（古いものが先頭）
    log_files.sort_by_key(|(_, modified, _)| *modified);

    let mut total_size: u64 = log_files.iter().map(|(_, _, size)| *size).sum();

    for (path, _, size) in log_files {
        if total_size <= max_total_size {
            break;
        }
        if fs::remove_file(&path).is_ok() {
            total_size = total_size.saturating_sub(size);
        }
    }

    Ok(())
}

/// 親プロセスのコンソール (cmd.exe / PowerShell) があればアタッチし、標準入出力を再接続
#[cfg(windows)]
pub fn attach_parent_console() -> bool {
    use widestring::U16CString;
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows::Win32::System::Console::{
        AttachConsole, ATTACH_PARENT_PROCESS, GetStdHandle, SetStdHandle, STD_ERROR_HANDLE,
        STD_INPUT_HANDLE, STD_OUTPUT_HANDLE,
    };

    unsafe {
        let initial_stdout = GetStdHandle(STD_OUTPUT_HANDLE).unwrap_or_default();
        let initial_is_valid = !initial_stdout.0.is_null()
            && initial_stdout.0 != -1isize as *mut std::ffi::c_void;

        // すでに標準出力がリダイレクト/パイプされている場合はそのまま利用
        if initial_is_valid {
            return true;
        }

        if AttachConsole(ATTACH_PARENT_PROCESS).is_err() {
            return false;
        }

        let conout = U16CString::from_str("CONOUT$").unwrap();
        match CreateFileW(
            PCWSTR(conout.as_ptr()),
            0x40000000 | 0x80000000, // GENERIC_READ | GENERIC_WRITE
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            Default::default(),
            None,
        ) {
            Ok(handle) => {
                let _ = SetStdHandle(STD_OUTPUT_HANDLE, handle);
                let _ = SetStdHandle(STD_ERROR_HANDLE, handle);
            }
            Err(e) => {
                eprintln!("Failed to open CONOUT$: {:?}", e);
            }
        }

        let conin = U16CString::from_str("CONIN$").unwrap();
        if let Ok(handle) = CreateFileW(
            PCWSTR(conin.as_ptr()),
            0x40000000 | 0x80000000,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            Default::default(),
            None,
        ) {
            let _ = SetStdHandle(STD_INPUT_HANDLE, handle);
        }

        true
    }
}

#[cfg(not(windows))]
pub fn attach_parent_console() -> bool {
    true
}

/// ロガーを初期化し、WorkerGuard を返す
pub fn init_logging() -> Result<Option<WorkerGuard>> {
    let log_dir = match get_log_dir() {
        Ok(dir) => {
            let _ = cleanup_old_logs(
                &dir,
                DEFAULT_MAX_RETENTION_DAYS,
                DEFAULT_MAX_TOTAL_SIZE_BYTES,
            );
            Some(dir)
        }
        Err(e) => {
            eprintln!("Warning: Failed to locate log directory: {:?}", e);
            None
        }
    };

    let has_console = attach_parent_console();

    let env_filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("info,harvest_files_drive=debug"));

    let mut guard = None;

    let file_layer = if let Some(ref dir) = log_dir {
        let file_appender = tracing_appender::rolling::daily(dir, LOG_FILE_PREFIX);
        let (non_blocking, g) = tracing_appender::non_blocking(file_appender);
        guard = Some(g);
        Some(
            tracing_subscriber::fmt::layer()
                .with_writer(non_blocking)
                .with_ansi(false)
                .boxed(),
        )
    } else {
        None
    };

    let console_layer = if has_console {
        Some(
            tracing_subscriber::fmt::layer()
                .with_writer(std::io::stdout)
                .boxed(),
        )
    } else {
        None
    };

    tracing_subscriber::registry()
        .with(env_filter)
        .with(file_layer)
        .with(console_layer)
        .try_init()
        .ok();

    tracing::info!(
        "Harvest Files Drive logging initialized. Console attached: {}",
        has_console
    );

    Ok(guard)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn test_cleanup_old_logs_total_size_limit() {
        let dir = tempdir().unwrap();
        let log_dir = dir.path();

        let file1 = log_dir.join(format!("{}.1", LOG_FILE_PREFIX));
        let file2 = log_dir.join(format!("{}.2", LOG_FILE_PREFIX));

        // 各 100 バイト書き込み
        fs::write(&file1, vec![0u8; 100]).unwrap();
        std::thread::sleep(Duration::from_millis(50));
        fs::write(&file2, vec![0u8; 100]).unwrap();

        // 上限を 150 バイトに設定 (file1 が削除され、file2 が残るはず)
        cleanup_old_logs(log_dir, 30, 150).unwrap();

        assert!(!file1.exists(), "Older file should be deleted to fit limit");
        assert!(file2.exists(), "Newer file should be kept");
    }
}
