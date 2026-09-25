use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::RwLock;
use tracing::{error, info, warn};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::config::AppConfig;
use crate::i18n::Language;
use crate::soracom::client::SoracomClient;
use crate::soracom::types::{BillingFetchResult, HarvestFilesBilling};

use std::sync::atomic::{AtomicBool, Ordering};

pub const WM_BILLING_NOTIFICATION: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 2;

#[derive(Debug, Clone)]
pub enum DriveBillingStatus {
    Loading,
    Success(HarvestFilesBilling),
    PermissionDenied,
    #[allow(dead_code)]
    Error(String),
}


#[derive(Debug, Clone)]
pub struct NotificationItem {
    pub title: String,
    pub message: String,
    pub is_warning: bool,
}

#[derive(Clone)]
pub struct DriveBillingTarget {
    pub drive_letter: char,
    pub client: SoracomClient,
    pub auto_ro_threshold: Option<f64>,
    pub enable_notification: bool,
    pub notification_threshold: f64,
    pub read_only_flag: Arc<AtomicBool>,
}

impl DriveBillingTarget {
    pub fn is_read_only(&self) -> bool {
        self.read_only_flag.load(Ordering::SeqCst)
    }

    pub fn set_read_only(&self, ro: bool) {
        self.read_only_flag.store(ro, Ordering::SeqCst);
    }
}

pub struct BillingMonitor {
    targets: Vec<DriveBillingTarget>,
    config_path: PathBuf,
    billing_statuses: Arc<RwLock<HashMap<char, DriveBillingStatus>>>,
    pending_notifications: Arc<std::sync::Mutex<Vec<NotificationItem>>>,
    hwnd: isize,
    lang: Language,
}

impl BillingMonitor {
    pub fn new(
        targets: Vec<DriveBillingTarget>,
        config_path: PathBuf,
        billing_statuses: Arc<RwLock<HashMap<char, DriveBillingStatus>>>,
        pending_notifications: Arc<std::sync::Mutex<Vec<NotificationItem>>>,
        hwnd: HWND,
        lang: Language,
    ) -> Self {
        Self {
            targets,
            config_path,
            billing_statuses,
            pending_notifications,
            hwnd: hwnd.0 as isize,
            lang,
        }
    }

    /// バックグラウンド監視ループを実行
    pub async fn run(self) {
        info!("Starting billing monitor background task...");

        // 初回チェックは起動後 2 秒待ってから実行
        tokio::time::sleep(Duration::from_secs(2)).await;

        loop {
            let app_config = AppConfig::load_from_file(&self.config_path).unwrap_or_default();
            let interval_mins = std::cmp::max(app_config.billing.check_interval_mins, 5);

            self.check_all_drives(&app_config).await;

            tokio::time::sleep(Duration::from_secs(interval_mins as u64 * 60)).await;
        }
    }

    async fn check_all_drives(&self, app_config: &AppConfig) {
        for drive in self.targets.iter() {
            let letter = drive.drive_letter;
            let res = drive.client.get_billing_summary_of_bill_items().await;

            let prev_status = {
                let map = self.billing_statuses.read().await;
                map.get(&letter).cloned()
            };

            // 最新の設定ファイルからドライブごとの個別設定を取得
            let current_drive_cfg = app_config.drives.iter().find(|d| {
                d.normalized_drive_letter().map(|c| c == letter).unwrap_or(false)
            });

            let auto_ro_limit = current_drive_cfg
                .and_then(|d| d.auto_ro_threshold)
                .or(drive.auto_ro_threshold)
                .filter(|&th| th > 0.0);

            let enable_notification = current_drive_cfg
                .map(|d| d.enable_notification)
                .unwrap_or(drive.enable_notification);

            let notification_threshold = current_drive_cfg
                .map(|d| d.notification_threshold)
                .unwrap_or(drive.notification_threshold);

            match res {
                BillingFetchResult::PermissionDenied => {
                    info!("Billing API permission denied for drive {}: (SAM policy lacks Billing:getBillingSummaryOfBillItems)", letter);
                    let mut map = self.billing_statuses.write().await;
                    map.insert(letter, DriveBillingStatus::PermissionDenied);
                }
                BillingFetchResult::Error(err) => {
                    warn!("Failed to fetch billing info for drive {}: {}", letter, err);
                    let mut map = self.billing_statuses.write().await;
                    map.insert(letter, DriveBillingStatus::Error(err));
                }
                BillingFetchResult::Success(billing) => {
                    info!(
                        "Fetched billing for drive {}: store={}, export={}, total={} {}",
                        letter, billing.store_charge, billing.export_charge, billing.total_charge, billing.currency
                    );

                    // 1. 自動 RO 切り替え判定
                    let mut triggered_auto_ro = false;
                    if let Some(limit) = auto_ro_limit {
                        if billing.total_charge >= limit && !drive.is_read_only() {
                            warn!(
                                "Drive {}: Monthly cost ({} {}) reached limit ({} {}). Auto-switching to READ-ONLY mode!",
                                letter, billing.total_charge, billing.currency, limit, billing.currency
                            );

                            // 動的にRO化
                            drive.set_read_only(true);
                            triggered_auto_ro = true;

                            // config.toml の read_only も更新して永続化
                            self.persist_drive_read_only(letter);

                            // 警告通知を発火
                            let title = self.lang.notification_auto_ro_title(letter);
                            let msg = self.lang.notification_auto_ro_msg(
                                letter,
                                billing.total_charge,
                                limit,
                                &billing.currency,
                            );
                            self.send_notification(title, msg, true);
                        }
                    }

                    // 2. 金額変化通知判定 (自動RO警告通知を出していない場合)
                    if !triggered_auto_ro && enable_notification {
                        let should_notify = match prev_status {
                            Some(DriveBillingStatus::Success(prev)) => {
                                // 金額が変化した、かつ下限金額以上
                                (prev.total_charge != billing.total_charge)
                                    && (billing.total_charge >= notification_threshold)
                            }
                            _ => false, // 初回取得時は通知しない (ユーザーの作業を邪魔しないため)
                        };

                        if should_notify {
                            let title = self.lang.notification_billing_updated_title(letter);
                            let msg = self.lang.notification_billing_updated_msg(
                                billing.total_charge,
                                billing.store_charge,
                                billing.export_charge,
                                &billing.currency,
                            );
                            self.send_notification(title, msg, false);
                        }
                    }

                    let mut map = self.billing_statuses.write().await;
                    map.insert(letter, DriveBillingStatus::Success(billing));
                }
            }
        }
    }

    /// ドライブの read_only = true を config.toml に保存
    fn persist_drive_read_only(&self, drive_letter: char) {
        if let Ok(mut cfg) = AppConfig::load_from_file(&self.config_path) {
            let letter_upper = drive_letter.to_ascii_uppercase();
            let mut modified = false;
            for d in &mut cfg.drives {
                if let Ok(c) = d.normalized_drive_letter() {
                    if c == letter_upper {
                        d.read_only = true;
                        modified = true;
                        break;
                    }
                }
            }
            if modified {
                if let Err(e) = cfg.save_to_file(&self.config_path) {
                    error!("Failed to persist auto-RO mode to config file: {:?}", e);
                } else {
                    info!("Successfully updated config file: drive {}: set to read_only = true", drive_letter);
                }
            }
        }
    }

    fn send_notification(&self, title: String, message: String, is_warning: bool) {
        {
            let mut queue = self.pending_notifications.lock().unwrap();
            queue.push(NotificationItem {
                title,
                message,
                is_warning,
            });
        }
        unsafe {
            let _ = PostMessageW(
                Some(HWND(self.hwnd as *mut _)),
                WM_BILLING_NOTIFICATION,
                WPARAM(0),
                LPARAM(0),
            );
        }
    }
}

