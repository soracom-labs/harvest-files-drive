use anyhow::Result;
use tracing::{error, info, warn};
use winfsp::host::{FileSystemHost, FileSystemParams, FineGuard, VolumeParams};

use crate::config::{AppConfig, DriveConfig};
use crate::fs::path_mapper::PathMapper;
use crate::fs::winfsp_fs::HarvestFilesContext;
use crate::soracom::client::SoracomClient;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

pub struct MountedDrive {
    pub name: String,
    pub drive_letter: char,
    read_only_flag: Arc<AtomicBool>,
    pub client: SoracomClient,
    pub auto_ro_threshold: Option<f64>,
    pub enable_notification: bool,
    pub notification_threshold: f64,
    staging: crate::fs::staging::StagingManager,
    tokio_handle: tokio::runtime::Handle,
    host: FileSystemHost<HarvestFilesContext, FineGuard>,
}

impl MountedDrive {
    pub fn is_read_only(&self) -> bool {
        self.read_only_flag.load(Ordering::SeqCst)
    }

    #[allow(dead_code)]
    pub fn set_read_only(&self, ro: bool) {
        self.read_only_flag.store(ro, Ordering::SeqCst);
    }


    pub fn read_only_flag(&self) -> Arc<AtomicBool> {
        self.read_only_flag.clone()
    }


    pub fn unmount(mut self) {
        info!("Flushing pending uploads for drive {}: ({})...", self.drive_letter, self.name);
        let staging = self.staging.clone();
        self.tokio_handle.block_on(async move {
            staging.flush().await;
        });

        info!("Unmounting drive {}: ({})", self.drive_letter, self.name);
        self.host.unmount();
        self.host.stop();
        info!("Drive {}: unmounted successfully", self.drive_letter);
    }
}


pub struct DriveManager;

impl DriveManager {
    /// 単一ドライブをマウント
    pub fn mount_drive(
        drive_cfg: &DriveConfig,
        cache_ttl_secs: u64,
        tokio_handle: tokio::runtime::Handle,
    ) -> Result<MountedDrive> {
        let letter = drive_cfg.normalized_drive_letter()?;
        let (auth_key_id, auth_key) = drive_cfg.resolve_credentials()?;

        info!(
            "Mounting drive '{}' to {}: (coverage: {:?}, root_path: '{}', read_only: {})...",
            drive_cfg.name, letter, drive_cfg.coverage, drive_cfg.root_path, drive_cfg.read_only
        );

        let client = SoracomClient::new(auth_key_id, auth_key, drive_cfg.coverage);
        let mapper = PathMapper::new(&drive_cfg.root_path);
        let read_only_flag = Arc::new(AtomicBool::new(drive_cfg.read_only));

        let context = HarvestFilesContext::new(
            client.clone(),
            mapper,
            cache_ttl_secs,
            read_only_flag.clone(),
            drive_cfg.volume_label.clone(),
            tokio_handle.clone(),
        );

        let mut volume_params = VolumeParams::default();
        // Microsoft Office (Word, PowerPoint, Excel) 等のアプリケーション互換性のため、
        // ファイルシステム名として "NTFS" を報告します。
        volume_params.filesystem_name("NTFS");
        volume_params.read_only_volume(drive_cfg.read_only);
        volume_params.case_preserved_names(true);
        volume_params.case_sensitive_search(false);
        volume_params.unicode_on_disk(true);
        volume_params.max_component_length(255);
        volume_params.sector_size(512);
        volume_params.sectors_per_allocation_unit(1);
        volume_params.flush_and_purge_on_cleanup(true);

        // ボリュームシリアル番号を設定（一部のアプリケーションがシリアル0を無効とみなすのを防止）
        let serial = 0x534F5241u32 ^ (letter as u32);
        volume_params.volume_serial_number(serial);

        let prefix_str = format!(r"\soracom\harvest-{}", letter.to_ascii_lowercase());
        volume_params.prefix(prefix_str.as_str());
        volume_params.pass_query_directory_filename(true);

        if drive_cfg.read_only {
            info!("Drive '{}' is mounted in READ-ONLY mode (Safe: uploads disabled).", drive_cfg.name);
        } else {
            warn!(
                "CAUTION: Drive '{}' is mounted in READ/WRITE mode! File operations will upload to SORACOM Harvest Files and incur API charges.",
                drive_cfg.name
            );
        }

        let staging = context.staging().clone();
        let tokio_h = tokio_handle.clone();
        let params = FileSystemParams {
            use_dir_info_by_name: true,
            volume_params,
            debug_mode: Default::default(),
        };
        let mut host: FileSystemHost<HarvestFilesContext, FineGuard> = FileSystemHost::new_with_options(params, context)
            .map_err(|e| anyhow::anyhow!("Failed to create FileSystemHost: {:?}", e))?;

        let mount_str = format!("{}:", letter);
        host.mount(mount_str.as_str())
            .map_err(|e| anyhow::anyhow!("Failed to mount {}: {:?}", mount_str, e))?;

        host.start()
            .map_err(|e| anyhow::anyhow!("Failed to start WinFsp dispatcher for {}: {:?}", mount_str, e))?;

        info!("Drive {}: mounted and running successfully!", letter);

        Ok(MountedDrive {
            name: drive_cfg.name.clone(),
            drive_letter: letter,
            read_only_flag,
            client,
            auto_ro_threshold: drive_cfg.auto_ro_threshold,
            enable_notification: drive_cfg.enable_notification,
            notification_threshold: drive_cfg.notification_threshold,
            staging,
            tokio_handle: tokio_h,
            host,
        })

    }

    /// 設定ファイル内の全ドライブ、または特定ドライブをマウント
    pub fn mount_all(
        config: &AppConfig,
        target_drive: Option<char>,
        tokio_handle: tokio::runtime::Handle,
    ) -> Result<Vec<MountedDrive>> {
        let mut mounted = Vec::new();

        let drives_to_mount: Vec<&DriveConfig> = if let Some(target) = target_drive {
            let target_upper = target.to_ascii_uppercase();
            config.drives.iter()
                .filter(|d| d.normalized_drive_letter().map(|c| c == target_upper).unwrap_or(false))
                .collect()
        } else {
            config.drives.iter().collect()
        };

        if drives_to_mount.is_empty() {
            if let Some(target) = target_drive {
                anyhow::bail!("No configuration found for drive {}:", target);
            } else {
                anyhow::bail!("No drives configured in config.toml. Run 'harvest-files-drive config add' first.");
            }
        }

        for drive_cfg in drives_to_mount {
            match Self::mount_drive(drive_cfg, config.metadata_cache_ttl_secs, tokio_handle.clone()) {
                Ok(m) => mounted.push(m),
                Err(e) => {
                    error!("Failed to mount drive '{}': {}", drive_cfg.name, e);
                    for d in mounted {
                        d.unmount();
                    }
                    return Err(e);
                }
            }
        }

        Ok(mounted)
    }
}
