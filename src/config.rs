use std::path::{Path, PathBuf};
use serde::{Deserialize, Serialize};
use anyhow::{bail, Context, Result};
use crate::soracom::types::Coverage;

/// 単一ドライブのマウント設定
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DriveConfig {
    /// ドライブの識別名 (例: "alice-personal")
    pub name: String,
    /// ドライブレター (例: "S" または "S:")
    pub drive_letter: String,
    /// SORACOM カバレッジ ("jp" または "g")
    #[serde(default)]
    pub coverage: Coverage,
    /// SORACOM 側のルートディレクトリ (例: "/users/alice" または "/")
    #[serde(default = "default_root_path")]
    pub root_path: String,
    /// 読み取り専用モード (true: 読み取り専用, false: 読み書き可能)。デフォルトは true (誤操作・意図しない課金防止のため)
    #[serde(default = "default_read_only")]
    pub read_only: bool,
    /// SORACOM 認証キー ID (指定がない場合は soracom_profile から解決)
    pub auth_key_id: Option<String>,
    /// SORACOM 認証キー シークレット
    pub auth_key: Option<String>,
    /// 参照する SORACOM CLI プロファイル名 (例: "default")
    pub soracom_profile: Option<String>,
    /// ボリューム名 (エクスプローラーに表示されるドライブ名)
    pub volume_label: Option<String>,
    /// 金額に変化があった場合に通知を出すかどうか (ドライブ個別設定)
    #[serde(default = "default_enable_notification")]
    pub enable_notification: bool,
    /// 通知を出す下限金額 (ドライブ個別設定、例: JPYなら100, USDなら1.0など)
    #[serde(default = "default_notification_threshold")]
    pub notification_threshold: f64,
    /// 課金額がこの上限を超えた場合に自動的にROモードに切り替える閾値（ドライブ個別設定、0または未設定で無効）
    #[serde(default)]
    pub auto_ro_threshold: Option<f64>,
}

fn default_root_path() -> String {
    "/".to_string()
}

fn default_read_only() -> bool {
    true
}

fn default_enable_notification() -> bool {
    true
}

fn default_notification_threshold() -> f64 {
    0.0
}

impl DriveConfig {
    /// ドライブレターを正規化 (例: "S" -> 'S', "S:" -> 'S')
    pub fn normalized_drive_letter(&self) -> Result<char> {
        let clean = self.drive_letter.trim().trim_end_matches(':');
        if clean.len() == 1 {
            let ch = clean.chars().next().unwrap().to_ascii_uppercase();
            if ch.is_ascii_alphabetic() {
                return Ok(ch);
            }
        }
        bail!("Invalid drive letter: {}", self.drive_letter);
    }

    /// 認証キー (auth_key_id, auth_key) を解決
    pub fn resolve_credentials(&self) -> Result<(String, String)> {
        if let (Some(id), Some(key)) = (&self.auth_key_id, &self.auth_key) {
            if !id.is_empty() && !key.is_empty() {
                return Ok((id.clone(), key.clone()));
            }
        }

        // SORACOM CLI プロファイルからの読み込みを試行
        let profile_name = self.soracom_profile.as_deref().unwrap_or("default");
        load_soracom_cli_profile(profile_name)
            .with_context(|| format!("Failed to resolve credentials for drive '{}'", self.name))
    }
}

/// 課金監視の全体設定
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BillingConfig {
    /// 課金額チェックの間隔（分、最低5分）
    #[serde(default = "default_check_interval_mins")]
    pub check_interval_mins: u32,
}

fn default_check_interval_mins() -> u32 {
    10
}

impl Default for BillingConfig {
    fn default() -> Self {
        Self {
            check_interval_mins: default_check_interval_mins(),
        }
    }
}

/// 全体設定ファイル
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    /// マウントするドライブのリスト
    #[serde(default)]
    pub drives: Vec<DriveConfig>,
    /// メタデータキャッシュの有効期間（秒）
    #[serde(default = "default_cache_ttl")]
    pub metadata_cache_ttl_secs: u64,
    /// 課金監視・通知設定
    #[serde(default)]
    pub billing: BillingConfig,
}


fn default_cache_ttl() -> u64 {
    10
}

impl AppConfig {
    /// 設定ファイルの標準配置パス (`%APPDATA%\harvest-files-drive\config.toml`)
    pub fn default_config_path() -> Result<PathBuf> {
        let config_dir = dirs::config_dir()
            .or_else(|| dirs::home_dir().map(|h| h.join(".config")))
            .context("Cannot locate user config directory")?;
        Ok(config_dir.join("harvest-files-drive").join("config.toml"))
    }

    /// 設定ファイルを読み込み
    pub fn load_from_file<P: AsRef<Path>>(path: P) -> Result<Self> {
        let path = path.as_ref();
        if !path.exists() {
            bail!("Configuration file not found: {}", path.display());
        }
        let content = std::fs::read_to_string(path)
            .with_context(|| format!("Failed to read config file {}", path.display()))?;
        let config: AppConfig = toml::from_str(&content)
            .with_context(|| format!("Failed to parse config TOML from {}", path.display()))?;
        Ok(config)
    }

    /// 設定ファイルが存在すれば読み込み、なければデフォルトを返す
    #[allow(dead_code)]
    pub fn load_or_default() -> Self {
        if let Ok(path) = Self::default_config_path() {
            if path.exists() {
                if let Ok(cfg) = Self::load_from_file(&path) {
                    return cfg;
                }
            }
        }
        Self::default()
    }

    /// 設定ファイルに保存
    pub fn save_to_file<P: AsRef<Path>>(&self, path: P) -> Result<()> {
        let path = path.as_ref();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let content = toml::to_string_pretty(self)
            .context("Failed to serialize AppConfig to TOML")?;
        std::fs::write(path, content)
            .with_context(|| format!("Failed to write config file to {}", path.display()))?;
        Ok(())
    }
}

/// `~/.soracom/{profile}.json` を読み込む
fn load_soracom_cli_profile(profile_name: &str) -> Result<(String, String)> {
    let home = dirs::home_dir().context("Cannot locate home directory")?;
    let profile_path = home.join(".soracom").join(format!("{}.json", profile_name));

    if !profile_path.exists() {
        bail!("SORACOM CLI profile not found at {}", profile_path.display());
    }

    let content = std::fs::read_to_string(&profile_path)?;
    let val: serde_json::Value = serde_json::from_str(&content)?;

    let auth_key_id = val.get("authKeyId")
        .and_then(|v| v.as_str())
        .context("authKeyId missing in profile")?;
    let auth_key = val.get("authKey")
        .and_then(|v| v.as_str())
        .context("authKey missing in profile")?;

    Ok((auth_key_id.to_string(), auth_key.to_string()))
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            drives: Vec::new(),
            metadata_cache_ttl_secs: 10,
            billing: BillingConfig::default(),
        }
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_drive_config_default_read_only() {
        let toml_str = r#"
            name = "test-drive"
            drive_letter = "S"
        "#;
        let drive: DriveConfig = toml::from_str(toml_str).unwrap();
        assert!(drive.read_only, "Default mode must be Read-Only for safety");
    }

    #[test]
    fn test_drive_config_explicit_read_write() {
        let toml_str = r#"
            name = "test-drive"
            drive_letter = "S"
            read_only = false
        "#;
        let drive: DriveConfig = toml::from_str(toml_str).unwrap();
        assert!(!drive.read_only, "Explicit read_only = false must enable RW");
    }

    #[test]
    fn test_drive_config_per_drive_billing() {
        let toml_str = r#"
            name = "usd-drive"
            drive_letter = "U"
            enable_notification = true
            notification_threshold = 5.0
            auto_ro_threshold = 20.0
        "#;
        let drive: DriveConfig = toml::from_str(toml_str).unwrap();
        assert!(drive.enable_notification);
        assert_eq!(drive.notification_threshold, 5.0);
        assert_eq!(drive.auto_ro_threshold, Some(20.0));
    }
}
