#![windows_subsystem = "windows"]

mod autostart;
mod billing_monitor;
pub mod i18n;
mod logging;
mod settings_gui;
mod config;
mod fs;
mod manager;
mod soracom;
mod tray;

use std::io::{self, Write};
use std::path::PathBuf;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use tracing::info;

use crate::config::{AppConfig, DriveConfig};
use crate::manager::DriveManager;
use crate::soracom::types::Coverage;

#[derive(Parser, Debug)]
#[command(
    name = "harvest-files-drive",
    author,
    version,
    about = "Mount SORACOM Harvest Files as Windows virtual drive"
)]
struct Cli {
    /// カスタム設定ファイルパス
    #[arg(short, long, global = true)]
    config: Option<PathBuf>,

    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// ドライブをマウントしてフォアグラウンド常駐
    Mount {
        /// 特定のドライブレターのみをマウント (例: S)
        #[arg(short, long)]
        drive: Option<char>,
    },
    /// タスクトレイ（通知領域）に常駐してバックグラウンド実行
    Tray {
        /// 特定のドライブレターのみをマウント (例: S)
        #[arg(short, long)]
        drive: Option<char>,
    },
    /// Windows 起動時の自動起動（スタートアップ）管理
    Autostart {
        #[command(subcommand)]
        action: AutostartCommands,
    },
    /// 設定の管理
    Config {
        #[command(subcommand)]
        action: Option<ConfigCommands>,
    },
}

#[derive(Subcommand, Debug)]
enum AutostartCommands {
    /// 自動起動の状態を表示
    Status,
    /// 自動起動を有効化 (タスクトレイ常駐として登録)
    Enable,
    /// 自動起動を解除
    Disable,
}

#[derive(Subcommand, Debug)]
enum ConfigCommands {
    /// GUI 設定画面を開く
    Gui,
    /// 対話式ウィザードでドライブ設定を追加
    Add,
    /// 登録済みドライブ設定一覧を表示
    List,
    /// 設定ファイルの保存パスを表示
    Path,
}


/// WinFsp の DLL (winfsp-x64.dll) の探索パスを登録
fn ensure_winfsp_dll_path() {
    use widestring::U16CString;
    use windows::core::PCWSTR;
    use windows::Win32::System::LibraryLoader::SetDllDirectoryW;

    let mut candidates: Vec<PathBuf> = Vec::new();

    // 1. レジストリから InstallDir を検索
    for subkey in [r"SOFTWARE\WinFsp", r"SOFTWARE\WOW6432Node\WinFsp"] {
        let mut h_sub = windows::Win32::System::Registry::HKEY::default();
        if let Ok(subkey_w) = U16CString::from_str(subkey) {
            unsafe {
                if windows::Win32::System::Registry::RegOpenKeyExW(
                    windows::Win32::System::Registry::HKEY_LOCAL_MACHINE,
                    PCWSTR(subkey_w.as_ptr()),
                    Some(0),
                    windows::Win32::System::Registry::KEY_READ,
                    &mut h_sub,
                ).is_ok() {
                    if let Ok(val_name_w) = U16CString::from_str("InstallDir") {
                        let mut buf = [0u16; 512];
                        let mut size = (buf.len() * 2) as u32;
                        if windows::Win32::System::Registry::RegQueryValueExW(
                            h_sub,
                            PCWSTR(val_name_w.as_ptr()),
                            None,
                            None,
                            Some(buf.as_mut_ptr() as *mut _),
                            Some(&mut size),
                        ).is_ok() {
                            let len = (size as usize / 2).saturating_sub(1);
                            let s = String::from_utf16_lossy(&buf[..len]);
                            let bin = PathBuf::from(s.trim_end_matches('\0')).join("bin");
                            if bin.exists() {
                                candidates.push(bin);
                            }
                        }
                    }
                    let _ = windows::Win32::System::Registry::RegCloseKey(h_sub);
                }
            }
        }
    }

    // 2. 標準的なインストールパス
    candidates.push(PathBuf::from(r"C:\Program Files (x86)\WinFsp\bin"));
    candidates.push(PathBuf::from(r"C:\Program Files\WinFsp\bin"));

    for cand in candidates {
        if cand.join("winfsp-x64.dll").exists() {
            if let Ok(cand_w) = U16CString::from_os_str(cand.as_os_str()) {
                unsafe {
                    let _ = SetDllDirectoryW(PCWSTR(cand_w.as_ptr()));
                }
            }
            if let Ok(current_path) = std::env::var("PATH") {
                if !current_path.to_lowercase().contains(&cand.to_string_lossy().to_lowercase()) {
                    let new_path = format!("{};{}", cand.display(), current_path);
                    unsafe { std::env::set_var("PATH", new_path); }
                }
            }
            break;
        }
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let _log_guard = logging::init_logging()?;

    ensure_winfsp_dll_path();

    winfsp::winfsp_init_or_die();

    let cli = Cli::parse();
    let config_path = match cli.config {
        Some(p) => p,
        None => AppConfig::default_config_path()?,
    };

    match cli.command.unwrap_or(Commands::Mount { drive: None }) {
        Commands::Mount { drive } => {
            let app_config = AppConfig::load_from_file(&config_path)
                .with_context(|| format!("Failed to load config from {}. Run 'harvest-files-drive config add' first.", config_path.display()))?;

            let handle = tokio::runtime::Handle::current();
            let mounted_drives = DriveManager::mount_all(&app_config, drive, handle)?;

            info!("All requested drives mounted. Press Ctrl+C to stop.");

            tokio::signal::ctrl_c().await?;
            info!("Shutting down and unmounting drives...");

            for drive in mounted_drives {
                drive.unmount();
            }
            info!("All drives unmounted safely. Goodbye!");
        }
        Commands::Tray { drive } => {
            // コンソールウィンドウを非表示化（バックグラウンド化）
            tray::hide_console_window();

            let lang = i18n::Language::get_system_language();

            let app_config = match AppConfig::load_from_file(&config_path) {
                Ok(cfg) => cfg,
                Err(e) => {
                    let msg = lang.error_load_config(&e.to_string());
                    tray::show_error_dialog(lang.error_dialog_title(), &msg);
                    let _ = settings_gui::show_settings_window(&config_path);
                    return Err(e);
                }
            };

            if app_config.drives.is_empty() {
                tray::show_error_dialog(
                    lang.error_dialog_title(),
                    lang.error_no_drives(),
                );
                let _ = settings_gui::show_settings_window(&config_path);
                return Ok(());
            }

            let handle = tokio::runtime::Handle::current();
            let mounted_drives = match DriveManager::mount_all(&app_config, drive, handle.clone()) {
                Ok(drives) => drives,
                Err(e) => {
                    tray::show_error_dialog(
                        lang.error_dialog_title(),
                        &lang.error_mount_failed(&format!("{:?}", e)),
                    );
                    return Err(e);
                }
            };

            info!("All requested drives mounted. Starting tray application.");

            let mut tray_app = match tray::TrayApp::new(mounted_drives, &config_path, handle.clone()) {
                Ok(app) => app,
                Err(e) => {
                    tray::show_error_dialog(
                        lang.error_dialog_title(),
                        &lang.error_mount_failed(&format!("{:?}", e)),
                    );
                    return Err(e);
                }
            };
            tray_app.run_loop()?;
        }
        Commands::Autostart { action } => match action {
            AutostartCommands::Status => {
                let enabled = autostart::is_autostart_enabled()?;
                if enabled {
                    println!("Autostart is currently ENABLED (starts in tray mode on Windows login).");
                } else {
                    println!("Autostart is currently DISABLED.");
                }
            }
            AutostartCommands::Enable => {
                autostart::enable_autostart()?;
                println!("Autostart has been ENABLED successfully.");
                println!("harvest-files-drive will now start minimized to system tray when Windows logs in.");
            }
            AutostartCommands::Disable => {
                autostart::disable_autostart()?;
                println!("Autostart has been DISABLED successfully.");
            }
        },
        Commands::Config { action } => match action.unwrap_or(ConfigCommands::Gui) {
            ConfigCommands::Gui => {
                settings_gui::show_settings_window(&config_path)?;
            }
            ConfigCommands::Add => {
                interactive_config_add(&config_path)?;
            }
            ConfigCommands::List => {
                let app_config = if config_path.exists() {
                    AppConfig::load_from_file(&config_path).unwrap_or_default()
                } else {
                    AppConfig::default()
                };

                if app_config.drives.is_empty() {
                    println!("No drives configured yet (checked: {}).", config_path.display());
                    println!("Run 'harvest-files-drive config add' to add a drive.");
                } else {
                    println!("Configured Drives ({}):", config_path.display());
                    println!("{:<18} {:<6} {:<6} {:<8} {:<25} {:<15}", "NAME", "DRIVE", "MODE", "COVERAGE", "ROOT_PATH", "AUTH_SOURCE");
                    println!("{}", "-".repeat(84));
                    for d in &app_config.drives {
                        let auth_src = if let Some(profile) = &d.soracom_profile {
                            format!("profile: {}", profile)
                        } else if d.auth_key_id.is_some() {
                            "auth_key".to_string()
                        } else {
                            "default_profile".to_string()
                        };
                        let mode_str = if d.read_only { "RO" } else { "RW" };
                        println!(
                            "{:<18} {:<6} {:<6} {:<8} {:<25} {:<15}",
                            d.name,
                            format!("{}:", d.drive_letter),
                            mode_str,
                            format!("{:?}", d.coverage),
                            d.root_path,
                            auth_src
                        );
                    }
                }
            }
            ConfigCommands::Path => {
                println!("{}", config_path.display());
            }
        },
    }

    Ok(())
}

fn prompt(msg: &str, default: Option<&str>) -> Result<String> {
    if let Some(def) = default {
        print!("{} [{}]: ", msg, def);
    } else {
        print!("{}: ", msg);
    }
    io::stdout().flush()?;

    let mut line = String::new();
    io::stdin().read_line(&mut line)?;
    let trimmed = line.trim();

    if trimmed.is_empty() {
        if let Some(def) = default {
            return Ok(def.to_string());
        }
    }
    Ok(trimmed.to_string())
}

fn interactive_config_add(config_path: &PathBuf) -> Result<()> {
    println!("=== Add New SORACOM Harvest Files Drive ===");

    let mut app_config = if config_path.exists() {
        AppConfig::load_from_file(config_path)?
    } else {
        AppConfig::default()
    };

    let name = prompt("Drive profile name", Some("harvest-personal"))?;
    let drive_letter = prompt("Drive letter (e.g. S)", Some("S"))?;
    let coverage_str = prompt("Coverage ('jp' for Japan, 'g' for Global)", Some("jp"))?;
    let coverage = if coverage_str.to_lowercase() == "g" {
        Coverage::G
    } else {
        Coverage::Jp
    };

    let root_path = prompt("Root directory path in Harvest Files (e.g. '/' or '/users/alice')", Some("/"))?;

    let mode_input = prompt(
        "Access mode ('ro' for Read-Only [Safe: uploads disabled], 'rw' for Read/Write [Uploads incur charges])",
        Some("ro"),
    )?;
    let read_only = mode_input.trim().to_lowercase() != "rw";

    let auth_method = prompt("Auth source ('1' for direct AuthKey/Secret, '2' for SORACOM CLI profile)", Some("1"))?;

    let (auth_key_id, auth_key, soracom_profile) = if auth_method == "2" {
        let profile = prompt("SORACOM CLI profile name", Some("default"))?;
        (None, None, Some(profile))
    } else {
        let key_id = prompt("SORACOM AuthKeyId", None)?;
        let key = prompt("SORACOM AuthKeySecret", None)?;
        (Some(key_id), Some(key), None)
    };

    let drive_cfg = DriveConfig {
        name: name.clone(),
        drive_letter: drive_letter.to_uppercase(),
        coverage,
        root_path,
        read_only,
        auth_key_id,
        auth_key,
        soracom_profile,
        volume_label: Some(format!("Harvest-{}", name)),
        enable_notification: true,
        notification_threshold: 0.0,
        auto_ro_threshold: None,
    };


    app_config.drives.retain(|d| d.name != name);
    app_config.drives.push(drive_cfg);

    app_config.save_to_file(config_path)?;
    println!("\nConfiguration successfully saved to {}", config_path.display());
    println!("To mount this drive, run:\n  harvest-files-drive mount");

    Ok(())
}
