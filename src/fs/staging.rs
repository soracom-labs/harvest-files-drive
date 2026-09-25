use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};
use tokio::sync::{mpsc, Notify, RwLock};
use tracing::{debug, error, info, warn};
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};

use crate::soracom::client::SoracomClient;
use crate::fs::path_mapper::PathMapper;
#[cfg(windows)]
use std::os::windows::fs::OpenOptionsExt;

static TASK_COUNTER: AtomicU64 = AtomicU64::new(1);

/// Windows 共有モード（全共有: Read/Write/Delete）を指定してキャッシュファイルを開く
fn open_cache_file(path: &Path) -> std::io::Result<File> {
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true).write(true);
    #[cfg(windows)]
    opts.share_mode(7); // FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE
    match opts.open(path) {
        Ok(f) => Ok(f),
        Err(_) => {
            // 書き込み権限がない場合（リードオンリー等）は読み取り専用で開く
            let mut ro_opts = std::fs::OpenOptions::new();
            ro_opts.read(true);
            #[cfg(windows)]
            ro_opts.share_mode(7);
            ro_opts.open(path)
        }
    }
}

/// Windows 共有モード（全共有: Read/Write/Delete）を指定してキャッシュファイルを新規作成・上書きオープンする
fn create_cache_file(path: &Path) -> std::io::Result<File> {
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true).write(true).create(true).truncate(true);
    #[cfg(windows)]
    opts.share_mode(7); // FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE
    opts.open(path)
}


/// バックグラウンドアップロードのタスク定義 (ディスクの queue/ ディレクトリに永続化される)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UploadTask {
    pub id: String,
    pub virt_path: String,
    pub soracom_path: String,
    pub cache_path: PathBuf,
    pub content_type: String,
    pub queued_at: u64,
}

/// 同期済みファイルのキャッシュメタデータ
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CacheEntryMeta {
    pub etag: Option<String>,
    pub content_length: u64,
    pub last_synced_at: u64,
}

/// キャッシュインデックス全体 (metadata.json に保存)
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct FileCacheIndex {
    pub entries: HashMap<String, CacheEntryMeta>,
}

pub struct StagedFile {
    pub virt_path: String,
    pub soracom_path: String,
    pub file: File,
    pub is_dirty: bool,
    /// まだ一度も SORACOM Harvest Files にアップロードされていない新規作成ファイルか
    pub is_new: bool,
    pub cache_path: PathBuf,
}

impl StagedFile {
    pub fn size(&self) -> Result<u64> {
        let meta = self.file.metadata()?;
        Ok(meta.len())
    }

    pub fn update_paths(&mut self, new_virt: &str, new_soracom: &str) {
        self.virt_path = new_virt.to_string();
        self.soracom_path = new_soracom.to_string();
    }
}

#[derive(Clone)]
pub struct StagingManager {
    client: SoracomClient,
    mapper: PathMapper,
    #[allow(dead_code)]
    cache_dir: PathBuf,
    queue_dir: PathBuf,
    files_dir: PathBuf,
    metadata_path: PathBuf,
    index: Arc<RwLock<FileCacheIndex>>,
    pending_tasks: Arc<Mutex<HashMap<String, UploadTask>>>,
    tx: mpsc::UnboundedSender<UploadTask>,
    active_uploads: Arc<AtomicUsize>,
    notify: Arc<Notify>,
    tokio_handle: tokio::runtime::Handle,
}

impl StagingManager {
    pub fn new(client: SoracomClient, mapper: PathMapper, tokio_handle: tokio::runtime::Handle) -> Self {
        let default_cache_dir = dirs::data_local_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("harvest-files-drive")
            .join("cache");
        Self::new_with_cache_dir(client, mapper, default_cache_dir, tokio_handle)
    }

    pub fn new_with_cache_dir(
        client: SoracomClient,
        mapper: PathMapper,
        cache_dir: PathBuf,
        tokio_handle: tokio::runtime::Handle,
    ) -> Self {
        let queue_dir = cache_dir.join("queue");
        let files_dir = cache_dir.join("files");
        let metadata_path = cache_dir.join("metadata.json");

        let _ = std::fs::create_dir_all(&queue_dir);
        let _ = std::fs::create_dir_all(&files_dir);

        let initial_index = load_index(&metadata_path).unwrap_or_default();
        let index = Arc::new(RwLock::new(initial_index));

        let pending_tasks = Arc::new(Mutex::new(HashMap::new()));
        let active_uploads = Arc::new(AtomicUsize::new(0));
        let notify = Arc::new(Notify::new());

        let (tx, rx) = mpsc::unbounded_channel();

        // 起動時クラッシュリカバリー: 前回の queue/ ディレクトリに残った未完了タスクを復元
        recover_pending_tasks(&queue_dir, &pending_tasks, &tx, &active_uploads);

        // バックグラウンド同期ワーカーループを開始
        start_worker_loop(
            rx,
            client.clone(),
            queue_dir.clone(),
            metadata_path.clone(),
            index.clone(),
            pending_tasks.clone(),
            active_uploads.clone(),
            notify.clone(),
            &tokio_handle,
        );

        Self {
            client,
            mapper,
            cache_dir,
            queue_dir,
            files_dir,
            metadata_path,
            index,
            pending_tasks,
            tx,
            active_uploads,
            notify,
            tokio_handle,
        }
    }

    /// SORACOM パスからローカルファイルシステム上の安全なキャッシュパスを生成
    pub fn get_cache_path(&self, soracom_path: &str) -> PathBuf {
        let clean = soracom_path.trim_start_matches('/');
        let mut path = self.files_dir.clone();
        for component in clean.split('/') {
            if component.is_empty() || component == "." || component == ".." {
                continue;
            }
            // Windows ファイル名として無効な文字を置換
            let safe_component: String = component
                .chars()
                .map(|c| match c {
                    '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
                    other => other,
                })
                .collect();
            path.push(safe_component);
        }
        path
    }

    /// ファイルを非同期アップロードキューに投入（即座に return）
    pub fn enqueue_upload(&self, staged: &mut StagedFile) -> Result<bool> {
        if !staged.is_dirty {
            return Ok(false);
        }

        staged.file.flush()?;
        let size = staged.size().unwrap_or(0);

        // Content-Type を先頭バイト列または拡張子から判定
        let mut header_buf = vec![0u8; 1024];
        let _ = staged.file.seek(SeekFrom::Start(0));
        let n = staged.file.read(&mut header_buf).unwrap_or(0);
        header_buf.truncate(n);
        let _ = staged.file.seek(SeekFrom::Start(0));

        let content_type = crate::fs::mime::detect_content_type(&staged.soracom_path, &header_buf);

        let now_ms = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        let counter = TASK_COUNTER.fetch_add(1, Ordering::Relaxed);
        let task_id = format!("task_{}_{}", now_ms, counter);

        let task = UploadTask {
            id: task_id,
            virt_path: staged.virt_path.clone(),
            soracom_path: staged.soracom_path.clone(),
            cache_path: staged.cache_path.clone(),
            content_type,
            queued_at: (now_ms / 1000) as u64,
        };

        // 1. クラッシュリカバリー用に queue/ ディレクトリへ永続化
        let queue_file = self.queue_dir.join(format!("{}.json", task.id));
        if let Ok(json) = serde_json::to_string_pretty(&task) {
            let _ = std::fs::write(&queue_file, json);
        }

        // 2. メモリ上マップへの登録 & ワーカースレッドへ通知
        self.pending_tasks.lock().unwrap().insert(task.soracom_path.clone(), task.clone());
        self.active_uploads.fetch_add(1, Ordering::SeqCst);
        let _ = self.tx.send(task);

        staged.is_dirty = false;
        staged.is_new = false;

        info!("Enqueued background upload for {} (size: {})", staged.soracom_path, size);
        Ok(true)
    }

    /// ファイルの取得（ローカルキャッシュ優先、HEAD による ETag 検証）
    pub async fn fetch_and_stage(&self, virt_path: &str) -> Result<StagedFile> {
        let soracom_path = self.mapper.to_soracom_path(virt_path);
        let cache_path = self.get_cache_path(&soracom_path);

        // 1. 保留中（未アップロード）のファイルがあれば、ローカルキャッシュが最新なので即座に使用
        let is_pending = {
            let pending = self.pending_tasks.lock().unwrap();
            pending.contains_key(&soracom_path)
        };

        if is_pending && cache_path.exists() {
            debug!("Using pending local upload cache for: {}", soracom_path);
            let file = open_cache_file(&cache_path)?;
            return Ok(StagedFile {
                virt_path: virt_path.to_string(),
                soracom_path,
                file,
                is_dirty: false,
                is_new: false,
                cache_path,
            });
        }

        // 2. ローカルキャッシュが存在する場合、HEAD リクエストで ETag / サイズを検証
        if cache_path.exists() {
            let cached_meta = {
                let idx = self.index.read().await;
                idx.entries.get(&soracom_path).cloned()
            };

            if let Some(mut local_meta) = cached_meta {
                let now_sec = SystemTime::now()
                    .duration_since(SystemTime::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs();

                // 2.1 キャッシュ検証 TTL (15秒以内なら直近に検証済みまたはアップロード完了したばかりなので HEAD をスキップ)
                const CACHE_VERIFY_TTL_SECS: u64 = 15;
                if now_sec.saturating_sub(local_meta.last_synced_at) < CACHE_VERIFY_TTL_SECS {
                    debug!(
                        "Cache hit via TTL (synced {}s ago) for: {}",
                        now_sec.saturating_sub(local_meta.last_synced_at),
                        soracom_path
                    );
                    let file = open_cache_file(&cache_path)?;
                    return Ok(StagedFile {
                        virt_path: virt_path.to_string(),
                        soracom_path,
                        file,
                        is_dirty: false,
                        is_new: false,
                        cache_path,
                    });
                }

                // 2.2 TTL 超過時は SORACOM へ HEAD リクエストを送信して ETag / サイズを検証
                match self.client.get_file_metadata(&soracom_path).await {
                    Ok(Some(remote_meta)) => {
                        let is_match = match (&local_meta.etag, &remote_meta.etag) {
                            (Some(l_etag), Some(r_etag)) => l_etag == r_etag && local_meta.content_length == remote_meta.content_length,
                            _ => local_meta.content_length == remote_meta.content_length,
                        };

                        if is_match {
                            debug!("Cache hit (ETag/size matched) for: {}", soracom_path);
                            // 検証成功したので last_synced_at を更新
                            local_meta.last_synced_at = now_sec;
                            {
                                let mut idx = self.index.write().await;
                                idx.entries.insert(soracom_path.clone(), local_meta);
                                let _ = save_index(&self.metadata_path, &idx);
                            }
                            let file = open_cache_file(&cache_path)?;
                            return Ok(StagedFile {
                                virt_path: virt_path.to_string(),
                                soracom_path,
                                file,
                                is_dirty: false,
                                is_new: false,
                                cache_path,
                            });
                        } else {
                            debug!("Cache stale (ETag/size mismatch) for: {}", soracom_path);
                        }
                    }
                    Ok(None) => {
                        let _ = std::fs::remove_file(&cache_path);
                        bail!("File not found on SORACOM Harvest Files: {}", soracom_path);
                    }
                    Err(e) => {
                        warn!("HEAD metadata failed for {}, falling back to local cache: {}", soracom_path, e);
                        let file = open_cache_file(&cache_path)?;
                        return Ok(StagedFile {
                            virt_path: virt_path.to_string(),
                            soracom_path,
                            file,
                            is_dirty: false,
                            is_new: false,
                            cache_path,
                        });
                    }
                }
            }
        }

        // 3. キャッシュがない、または古いため SORACOM からダウンロード
        debug!("Downloading from SORACOM for staging: {}", soracom_path);
        let bytes = self.client.download_file(&soracom_path).await?;

        if let Some(parent) = cache_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        std::fs::write(&cache_path, &bytes)?;

        // メタデータを記録
        let etag = match self.client.get_file_metadata(&soracom_path).await {
            Ok(Some(meta)) => meta.etag,
            _ => None,
        };
        {
            let mut idx = self.index.write().await;
            idx.entries.insert(
                soracom_path.clone(),
                CacheEntryMeta {
                    etag,
                    content_length: bytes.len() as u64,
                    last_synced_at: SystemTime::now()
                        .duration_since(SystemTime::UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_secs(),
                },
            );
            let _ = save_index(&self.metadata_path, &idx);
        }

        let file = open_cache_file(&cache_path)?;

        Ok(StagedFile {
            virt_path: virt_path.to_string(),
            soracom_path,
            file,
            is_dirty: false,
            is_new: false,
            cache_path,
        })
    }

    /// 新規ファイルの空ステージングを作成
    pub fn create_empty_staged(&self, virt_path: &str) -> Result<StagedFile> {
        let soracom_path = self.mapper.to_soracom_path(virt_path);
        let cache_path = self.get_cache_path(&soracom_path);

        if let Some(parent) = cache_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let file = create_cache_file(&cache_path)?;

        Ok(StagedFile {
            virt_path: virt_path.to_string(),
            soracom_path,
            file,
            is_dirty: true,
            is_new: true,
            cache_path,
        })
    }

    /// アップロードのキャンセルおよびローカルキャッシュの削除
    pub fn cancel_upload_and_delete(&self, soracom_path: &str) {
        if let Some(task) = self.pending_tasks.lock().unwrap().remove(soracom_path) {
            let queue_file = self.queue_dir.join(format!("{}.json", task.id));
            let _ = std::fs::remove_file(&queue_file);
            info!("Cancelled pending upload for: {}", soracom_path);
        }

        let cache_path = self.get_cache_path(soracom_path);
        if cache_path.exists() {
            let _ = std::fs::remove_file(&cache_path);
            debug!("Removed local cache file for: {}", soracom_path);
        }

        let meta_path = self.metadata_path.clone();
        let index = self.index.clone();
        let sp = soracom_path.to_string();
        self.tokio_handle.spawn(async move {
            let mut idx = index.write().await;
            if idx.entries.remove(&sp).is_some() {
                let _ = save_index(&meta_path, &idx);
            }
        });
    }

    /// 保留中のアップロードがすべて完了するまで待機（アンマウント用）
    pub async fn flush(&self) {
        while self.active_uploads.load(Ordering::SeqCst) > 0 {
            self.notify.notified().await;
        }
    }
}

fn load_index(path: &Path) -> Result<FileCacheIndex> {
    if !path.exists() {
        return Ok(FileCacheIndex::default());
    }
    let content = std::fs::read_to_string(path)?;
    let index: FileCacheIndex = serde_json::from_str(&content)?;
    Ok(index)
}

fn save_index(path: &Path, index: &FileCacheIndex) -> Result<()> {
    let content = serde_json::to_string_pretty(index)?;
    std::fs::write(path, content)?;
    Ok(())
}

fn recover_pending_tasks(
    queue_dir: &Path,
    pending_tasks: &Arc<Mutex<HashMap<String, UploadTask>>>,
    tx: &mpsc::UnboundedSender<UploadTask>,
    active_uploads: &Arc<AtomicUsize>,
) {
    if let Ok(entries) = std::fs::read_dir(queue_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) == Some("json") {
                if let Ok(content) = std::fs::read_to_string(&path) {
                    if let Ok(task) = serde_json::from_str::<UploadTask>(&content) {
                        info!("Recovered pending upload on startup: {} ({})", task.soracom_path, task.id);
                        pending_tasks.lock().unwrap().insert(task.soracom_path.clone(), task.clone());
                        active_uploads.fetch_add(1, Ordering::SeqCst);
                        let _ = tx.send(task);
                    }
                }
            }
        }
    }
}

fn start_worker_loop(
    mut rx: mpsc::UnboundedReceiver<UploadTask>,
    client: SoracomClient,
    queue_dir: PathBuf,
    metadata_path: PathBuf,
    index: Arc<RwLock<FileCacheIndex>>,
    pending_tasks: Arc<Mutex<HashMap<String, UploadTask>>>,
    active_uploads: Arc<AtomicUsize>,
    notify: Arc<Notify>,
    tokio_handle: &tokio::runtime::Handle,
) {
    tokio_handle.spawn(async move {
        while let Some(task) = rx.recv().await {
            // 1. 最新のタスクか検証（より新しいタスクで置換または削除されていたらスキップ）
            {
                let pending = pending_tasks.lock().unwrap();
                if let Some(current) = pending.get(&task.soracom_path) {
                    if current.id != task.id {
                        active_uploads.fetch_sub(1, Ordering::SeqCst);
                        notify.notify_waiters();
                        continue;
                    }
                } else {
                    active_uploads.fetch_sub(1, Ordering::SeqCst);
                    notify.notify_waiters();
                    continue;
                }
            }

            // 2. キャッシュファイルを読み込み
            let data = match tokio::fs::read(&task.cache_path).await {
                Ok(d) => d,
                Err(e) => {
                    error!("Failed to read cache file {} for upload: {}", task.cache_path.display(), e);
                    let queue_file = queue_dir.join(format!("{}.json", task.id));
                    let _ = std::fs::remove_file(&queue_file);
                    pending_tasks.lock().unwrap().remove(&task.soracom_path);
                    active_uploads.fetch_sub(1, Ordering::SeqCst);
                    notify.notify_waiters();
                    continue;
                }
            };

            // 3. SORACOM Harvest Files へアップロード (最大3回リトライ)
            info!("Uploading to SORACOM in background: {} ({} bytes, {})", task.soracom_path, data.len(), task.content_type);
            let mut success = false;
            for retry in 0..3 {
                match client.upload_file(&task.soracom_path, data.clone(), Some(&task.content_type)).await {
                    Ok(_) => {
                        success = true;
                        break;
                    }
                    Err(e) => {
                        warn!("Background upload retry {}/3 failed for {}: {}", retry + 1, task.soracom_path, e);
                        tokio::time::sleep(Duration::from_millis(1000 * (retry + 1) as u64)).await;
                    }
                }
            }

            if success {
                info!("Background upload succeeded: {}", task.soracom_path);
                // queue ファイルを削除
                let queue_file = queue_dir.join(format!("{}.json", task.id));
                let _ = std::fs::remove_file(&queue_file);

                // 最新の ETag を取得して index に保存
                let etag = match client.get_file_metadata(&task.soracom_path).await {
                    Ok(Some(meta)) => meta.etag,
                    _ => None,
                };
                {
                    let mut idx = index.write().await;
                    idx.entries.insert(
                        task.soracom_path.clone(),
                        CacheEntryMeta {
                            etag,
                            content_length: data.len() as u64,
                            last_synced_at: SystemTime::now()
                                .duration_since(SystemTime::UNIX_EPOCH)
                                .unwrap_or_default()
                                .as_secs(),
                        },
                    );
                    let _ = save_index(&metadata_path, &idx);
                }
                pending_tasks.lock().unwrap().remove(&task.soracom_path);
            } else {
                error!("Background upload permanently failed after retries for: {}", task.soracom_path);
            }

            active_uploads.fetch_sub(1, Ordering::SeqCst);
            notify.notify_waiters();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn dummy_client() -> SoracomClient {
        SoracomClient::new("dummy_id".to_string(), "dummy_key".to_string(), crate::soracom::types::Coverage::Jp)
    }

    #[test]
    fn test_cache_path_generation() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let mapper = PathMapper::new("/");
        let tmp = tempdir().unwrap();
        let staging = StagingManager::new_with_cache_dir(dummy_client(), mapper, tmp.path().to_path_buf(), rt.handle().clone());

        let cache_path = staging.get_cache_path("sub/dir/test:file?.txt");
        let path_str = cache_path.to_string_lossy();
        assert!(path_str.ends_with(r"files\sub\dir\test_file_.txt"));
        assert!(!path_str.contains(':') || path_str.chars().nth(1) == Some(':')); // ドライブレター以外にコロンが含まれない
    }

    #[test]
    fn test_enqueue_upload_creates_queue_file() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let mapper = PathMapper::new("/");
        let tmp = tempdir().unwrap();
        let staging = StagingManager::new_with_cache_dir(dummy_client(), mapper, tmp.path().to_path_buf(), rt.handle().clone());

        let mut staged = staging.create_empty_staged(r"\test_async.txt").unwrap();
        staged.file.write_all(b"Hello async upload!").unwrap();

        let res = staging.enqueue_upload(&mut staged).unwrap();
        assert!(res);
        assert!(!staged.is_dirty);

        // queue/ ディレクトリ内にタスク JSON が生成されているか確認
        let queue_files: Vec<_> = std::fs::read_dir(staging.queue_dir).unwrap().flatten().collect();
        assert_eq!(queue_files.len(), 1);
        let task_json = std::fs::read_to_string(queue_files[0].path()).unwrap();
        assert!(task_json.contains("test_async.txt"));
        assert!(task_json.contains("text/plain"));
    }

    #[test]
    fn test_recover_pending_tasks_on_startup() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let mapper = PathMapper::new("/");
        let tmp = tempdir().unwrap();

        // 起動前に queue/ ディレクトリへ手動でタスク JSON を配置（前回のクラッシュをシミュレート）
        let queue_dir = tmp.path().join("queue");
        std::fs::create_dir_all(&queue_dir).unwrap();
        let dummy_task = UploadTask {
            id: "task_recovered_123".to_string(),
            virt_path: r"\recovered.txt".to_string(),
            soracom_path: "recovered.txt".to_string(),
            cache_path: tmp.path().join("files").join("recovered.txt"),
            content_type: "text/plain".to_string(),
            queued_at: 1000,
        };
        let task_json = serde_json::to_string_pretty(&dummy_task).unwrap();
        std::fs::write(queue_dir.join("task_recovered_123.json"), task_json).unwrap();

        // StagingManager を初期化
        let staging = StagingManager::new_with_cache_dir(dummy_client(), mapper, tmp.path().to_path_buf(), rt.handle().clone());

        // pending_tasks にタスクが復元されていること
        let pending = staging.pending_tasks.lock().unwrap();
        assert!(pending.contains_key("recovered.txt"));
        assert_eq!(pending.get("recovered.txt").unwrap().id, "task_recovered_123");
    }

    #[test]
    fn test_open_cache_file_concurrent() {
        let tmp = tempdir().unwrap();
        let file_path = tmp.path().join("concurrent_test.txt");
        std::fs::write(&file_path, b"Initial data").unwrap();

        // 複数ハンドルで同時に open_cache_file が成功すること (共有違反が発生しないこと)
        let f1 = open_cache_file(&file_path).unwrap();
        let f2 = open_cache_file(&file_path).unwrap();
        let f3 = open_cache_file(&file_path).unwrap();

        assert_eq!(f1.metadata().unwrap().len(), 12);
        assert_eq!(f2.metadata().unwrap().len(), 12);
        assert_eq!(f3.metadata().unwrap().len(), 12);
    }

    #[tokio::test]
    async fn test_cache_hit_within_ttl() {
        let rt = tokio::runtime::Handle::current();
        let mapper = PathMapper::new("/");
        let tmp = tempdir().unwrap();
        let staging = StagingManager::new_with_cache_dir(dummy_client(), mapper, tmp.path().to_path_buf(), rt);

        let soracom_path = "quick_cached.txt";
        let virt_path = r"\quick_cached.txt";
        let cache_path = staging.get_cache_path(soracom_path);
        std::fs::create_dir_all(cache_path.parent().unwrap()).unwrap();
        std::fs::write(&cache_path, b"Fast cache").unwrap();

        let now_sec = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();

        // 直近 (0秒前) に同期されたものとしてメタデータを登録
        {
            let mut idx = staging.index.write().await;
            idx.entries.insert(
                soracom_path.to_string(),
                CacheEntryMeta {
                    etag: Some("dummy_etag".to_string()),
                    content_length: 10,
                    last_synced_at: now_sec,
                },
            );
        }

        // fetch_and_stage を実行（TTL 内のため SORACOM API へ HEAD リクエストを送らず即座にキャッシュを返す）
        let staged = staging.fetch_and_stage(virt_path).await.unwrap();
        assert_eq!(staged.size().unwrap(), 10);
    }
}

