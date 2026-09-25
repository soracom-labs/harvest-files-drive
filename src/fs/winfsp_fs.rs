use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock as StdRwLock};
use std::time::Duration;
use tokio::sync::RwLock as TokioRwLock;
use tracing::{error, info, warn};
use widestring::U16CStr;
use windows::Win32::Foundation::{
    STATUS_ACCESS_DENIED, STATUS_DIRECTORY_NOT_EMPTY, STATUS_FILE_IS_A_DIRECTORY,
    STATUS_INVALID_DEVICE_REQUEST, STATUS_INVALID_PARAMETER, STATUS_MEDIA_WRITE_PROTECTED,
    STATUS_NOT_A_DIRECTORY, STATUS_OBJECT_NAME_COLLISION, STATUS_OBJECT_NAME_NOT_FOUND,
    STATUS_OBJECT_PATH_NOT_FOUND,
};
use windows::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL,
};
use winfsp::filesystem::{
    DirInfo, DirMarker, FileInfo, FileSecurity, FileSystemContext, OpenFileInfo, VolumeInfo,
    WideNameInfo,
};
use winfsp::Result;

use crate::fs::cache::{normalize_virt_path, split_parent_and_name, MetadataCache};
use crate::fs::path_mapper::PathMapper;
use crate::fs::staging::{StagedFile, StagingManager};
use crate::soracom::client::SoracomClient;

/// SystemTime を Windows 100ns FILETIME 形式 (1601-01-01 からの経過時間) に変換
pub fn system_time_to_filetime(t: std::time::SystemTime) -> u64 {
    const WINDOWS_TICK: u64 = 10_000_000;
    const SEC_TO_UNIX_EPOCH: u64 = 11_644_473_600;
    match t.duration_since(std::time::SystemTime::UNIX_EPOCH) {
        Ok(d) => (d.as_secs() + SEC_TO_UNIX_EPOCH) * WINDOWS_TICK + (d.subsec_nanos() as u64 / 100),
        Err(_) => SEC_TO_UNIX_EPOCH * WINDOWS_TICK,
    }
}

pub struct FileHandle {
    pub virt_path: StdRwLock<String>,
    pub is_directory: bool,
    pub staged: Option<Arc<Mutex<StagedFile>>>,
    pub delete_on_close: AtomicBool,
}

impl FileHandle {
    pub fn get_virt_path(&self) -> String {
        self.virt_path.read().unwrap().clone()
    }

    pub fn set_virt_path(&self, new_path: String) {
        *self.virt_path.write().unwrap() = new_path;
    }
}

#[derive(Clone)]
pub struct HarvestFilesContext {
    client: SoracomClient,
    mapper: PathMapper,
    cache: Arc<TokioRwLock<MetadataCache>>,
    staging: StagingManager,
    volume_label: String,
    read_only: Arc<AtomicBool>,
    tokio_handle: tokio::runtime::Handle,
    sync_mutex: Arc<Mutex<()>>,
    last_sync_attempt: Arc<Mutex<std::time::Instant>>,
    last_sync_failed: Arc<AtomicBool>,
}

impl HarvestFilesContext {
    pub fn new(
        client: SoracomClient,
        mapper: PathMapper,
        cache_ttl_secs: u64,
        read_only: Arc<AtomicBool>,
        volume_label: Option<String>,
        tokio_handle: tokio::runtime::Handle,
    ) -> Self {
        let ttl = Duration::from_secs(cache_ttl_secs);
        let cache = Arc::new(TokioRwLock::new(MetadataCache::new(ttl)));
        let staging = StagingManager::new(client.clone(), mapper.clone(), tokio_handle.clone());
        let label = volume_label.unwrap_or_else(|| "HarvestFiles".to_string());

        let past = std::time::Instant::now()
            .checked_sub(Duration::from_secs(3600))
            .unwrap_or_else(std::time::Instant::now);

        Self {
            client,
            mapper,
            cache,
            staging,
            volume_label: label,
            read_only,
            tokio_handle,
            sync_mutex: Arc::new(Mutex::new(())),
            last_sync_attempt: Arc::new(Mutex::new(past)),
            last_sync_failed: Arc::new(AtomicBool::new(false)),
        }
    }


    fn ensure_dir_cached(&self, dir_virt_path: &str) {
        let norm_dir = {
            let cache = self.cache.blocking_read();
            cache.canonicalize_virt_path(dir_virt_path)
        };

        // 1. Fast path: Check if this directory's cache is still valid
        {
            let cache = self.cache.blocking_read();
            if cache.is_dir_valid(&norm_dir) {
                return;
            }
        }

        // 2. Lock to ensure only one thread fetches at a time (and double-check)
        let _guard = match self.sync_mutex.lock() {
            Ok(g) => g,
            Err(_) => return,
        };

        {
            let cache = self.cache.blocking_read();
            if cache.is_dir_valid(&norm_dir) {
                return;
            }
        }

        // 3. Rate limiting between SORACOM API requests (prevent bursts)
        {
            let mut last = self.last_sync_attempt.lock().unwrap();
            let min_gap = Duration::from_millis(200);
            if last.elapsed() < min_gap {
                std::thread::sleep(min_gap - last.elapsed());
            }
            *last = std::time::Instant::now();
        }

        tracing::info!("Syncing directory '{}' from SORACOM Harvest Files...", norm_dir);
        let client = self.client.clone();
        let mapper = self.mapper.clone();
        let soracom_dir = mapper.to_soracom_path(&norm_dir);

        let res = self.tokio_handle.block_on(async move {
            client.list_directory(&soracom_dir).await
        });

        match res {
            Ok(files) => {
                let mut cache = self.cache.blocking_write();
                cache.sync_directory(&norm_dir, &files, &mapper);
                self.last_sync_failed.store(false, Ordering::Relaxed);
                tracing::info!("Directory '{}' synchronized ({} entries from Harvest Files)", norm_dir, files.len());
            }
            Err(e) => {
                self.last_sync_failed.store(true, Ordering::Relaxed);
                tracing::warn!("Failed to synchronize directory '{}': {}", norm_dir, e);
            }
        }
    }

    pub fn staging(&self) -> &crate::fs::staging::StagingManager {
        &self.staging
    }
}

impl FileSystemContext for HarvestFilesContext {
    type FileContext = Arc<FileHandle>;

    fn get_security_by_name(
        &self,
        file_name: &U16CStr,
        _security_descriptor: Option<&mut [c_void]>,
        _reparse_point_resolver: impl FnOnce(&U16CStr) -> Option<FileSecurity>,
    ) -> Result<FileSecurity> {
        let path_str = file_name.to_string_lossy();
        // Named streams (Zone.Identifier など) は Harvest Files ではサポートしないため即座に NOT_FOUND を返す
        if path_str.contains(':') {
            return Err(STATUS_OBJECT_NAME_NOT_FOUND.into());
        }

        info!("get_security_by_name: path='{}'", path_str);
        let (parent, _) = split_parent_and_name(&path_str);
        self.ensure_dir_cached(&parent);

        let cache = self.cache.blocking_read();
        let canonical = cache.canonicalize_virt_path(&path_str);
        if let Some(entry) = cache.get_entry(&canonical).or_else(|| cache.get_entry(&path_str)) {
            let attributes = if entry.is_directory {
                FILE_ATTRIBUTE_DIRECTORY.0
            } else {
                FILE_ATTRIBUTE_NORMAL.0
            };
            Ok(FileSecurity {
                attributes,
                reparse: false,
                sz_security_descriptor: 0,
            })
        } else {
            Err(STATUS_OBJECT_NAME_NOT_FOUND.into())
        }
    }

    fn open(
        &self,
        file_name: &U16CStr,
        _create_options: u32,
        _granted_access: u32,
        file_info: &mut OpenFileInfo,
    ) -> Result<Self::FileContext> {
        let path_str = file_name.to_string_lossy();
        if path_str.contains(':') {
            return Err(STATUS_OBJECT_NAME_NOT_FOUND.into());
        }

        info!(
            "open requested: path='{}', create_options={:#x}, granted_access={:#x}",
            path_str, _create_options, _granted_access
        );
        let (parent, _) = split_parent_and_name(&path_str);
        self.ensure_dir_cached(&parent);

        let (actual_path, is_dir, size) = {
            let cache = self.cache.blocking_read();
            let canonical = cache.canonicalize_virt_path(&path_str);
            if let Some(entry) = cache.get_entry(&canonical) {
                (canonical, entry.is_directory, entry.size)
            } else if let Some(entry) = cache.get_entry(&path_str) {
                (path_str.to_string(), entry.is_directory, entry.size)
            } else {
                return Err(STATUS_OBJECT_NAME_NOT_FOUND.into());
            }
        };

        if actual_path != "\\" && !actual_path.ends_with('\\') {
            let norm_u16: Vec<u16> = actual_path.encode_utf16().collect();
            file_info.set_normalized_name(&norm_u16, None);
        }

        let now_filetime = system_time_to_filetime(std::time::SystemTime::now());

        if is_dir {
            let fi: &mut FileInfo = file_info.as_mut();
            fi.file_attributes = FILE_ATTRIBUTE_DIRECTORY.0;
            fi.allocation_size = 0;
            fi.file_size = 0;
            fi.creation_time = now_filetime;
            fi.last_access_time = now_filetime;
            fi.last_write_time = now_filetime;
            fi.change_time = now_filetime;

            const FILE_DELETE_ON_CLOSE: u32 = 0x00001000;
            let del_on_close = (_create_options & FILE_DELETE_ON_CLOSE) != 0;
            if del_on_close {
                info!("Directory opened with FILE_DELETE_ON_CLOSE: {}", actual_path);
            }
            let handle = FileHandle {
                virt_path: StdRwLock::new(actual_path.clone()),
                is_directory: true,
                staged: None,
                delete_on_close: AtomicBool::new(del_on_close),
            };
            info!("open succeeded (directory): path='{}'", actual_path);
            Ok(Arc::new(handle))
        } else {
            let staging = self.staging.clone();
            let virt = actual_path.clone();

            let staged_res = self.tokio_handle.block_on(async move {
                staging.fetch_and_stage(&virt).await
            });

            let staged = match staged_res {
                Ok(s) => Arc::new(Mutex::new(s)),
                Err(e) => {
                    error!("Failed to stage file {}: {}", actual_path, e);
                    return Err(STATUS_OBJECT_NAME_NOT_FOUND.into());
                }
            };

            let mtime = {
                let s = staged.lock().unwrap();
                s.file.metadata().ok().and_then(|m| m.modified().ok())
                    .map(system_time_to_filetime)
                    .unwrap_or(now_filetime)
            };

            let fi: &mut FileInfo = file_info.as_mut();
            fi.file_attributes = FILE_ATTRIBUTE_NORMAL.0;
            fi.file_size = size;
            fi.allocation_size = (size + 4095) & !4095;
            fi.creation_time = mtime;
            fi.last_access_time = mtime;
            fi.last_write_time = mtime;
            fi.change_time = mtime;

            const FILE_DELETE_ON_CLOSE: u32 = 0x00001000;
            let del_on_close = (_create_options & FILE_DELETE_ON_CLOSE) != 0;
            if del_on_close {
                info!("File opened with FILE_DELETE_ON_CLOSE: {}", actual_path);
            }
            let handle = FileHandle {
                virt_path: StdRwLock::new(actual_path.clone()),
                is_directory: false,
                staged: Some(staged),
                delete_on_close: AtomicBool::new(del_on_close),
            };
            info!("open succeeded (file): path='{}', size={}", actual_path, size);
            Ok(Arc::new(handle))
        }
    }

    fn close(&self, _context: Self::FileContext) {}

    fn create(
        &self,
        file_name: &U16CStr,
        create_options: u32,
        _granted_access: u32,
        _file_attributes: u32,
        _security_descriptor: Option<&[c_void]>,
        _allocation_size: u64,
        _extra_buffer: Option<&[u8]>,
        _extra_buffer_is_reparse_point: bool,
        file_info: &mut OpenFileInfo,
    ) -> Result<Self::FileContext> {
        if self.read_only.load(Ordering::SeqCst) {
            return Err(STATUS_MEDIA_WRITE_PROTECTED.into());
        }

        let raw_path = file_name.to_string_lossy();
        let (raw_parent, name) = split_parent_and_name(&raw_path);
        self.ensure_dir_cached(&raw_parent);

        let path_str = {
            let cache = self.cache.blocking_read();
            let can_parent = cache.canonicalize_virt_path(&raw_parent);
            if can_parent == "\\" {
                format!("\\{}", name)
            } else {
                format!("{}\\{}", can_parent, name)
            }
        };

        let is_dir = (create_options & 0x00000001) != 0;
        info!("create requested: path='{}' (name='{}', is_dir={})", path_str, name, is_dir);

        if path_str != "\\" && !path_str.ends_with('\\') {
            let norm_u16: Vec<u16> = path_str.encode_utf16().collect();
            file_info.set_normalized_name(&norm_u16, None);
        }

        let now_filetime = system_time_to_filetime(std::time::SystemTime::now());

        if is_dir {
            {
                let mut cache = self.cache.blocking_write();
                cache.upsert_entry(&path_str, true, 0);
            }
            let fi: &mut FileInfo = file_info.as_mut();
            fi.file_attributes = FILE_ATTRIBUTE_DIRECTORY.0;
            fi.file_size = 0;
            fi.allocation_size = 0;
            fi.creation_time = now_filetime;
            fi.last_access_time = now_filetime;
            fi.last_write_time = now_filetime;
            fi.change_time = now_filetime;

            let handle = FileHandle {
                virt_path: StdRwLock::new(path_str),
                is_directory: true,
                staged: None,
                delete_on_close: AtomicBool::new(false),
            };
            Ok(Arc::new(handle))
        } else {
            let staged = match self.staging.create_empty_staged(&path_str) {
                Ok(s) => Arc::new(Mutex::new(s)),
                Err(e) => {
                    error!("Failed to create staged empty file {}: {}", path_str, e);
                    return Err(STATUS_INVALID_DEVICE_REQUEST.into());
                }
            };

            {
                let mut cache = self.cache.blocking_write();
                cache.upsert_entry(&path_str, false, 0);
            }

            let fi: &mut FileInfo = file_info.as_mut();
            fi.file_attributes = FILE_ATTRIBUTE_NORMAL.0;
            fi.file_size = 0;
            fi.allocation_size = 0;
            fi.creation_time = now_filetime;
            fi.last_access_time = now_filetime;
            fi.last_write_time = now_filetime;
            fi.change_time = now_filetime;

            const FILE_DELETE_ON_CLOSE: u32 = 0x00001000;
            let del_on_close = (create_options & FILE_DELETE_ON_CLOSE) != 0;

            let handle = FileHandle {
                virt_path: StdRwLock::new(path_str),
                is_directory: false,
                staged: Some(staged),
                delete_on_close: AtomicBool::new(del_on_close),
            };
            Ok(Arc::new(handle))
        }
    }

    fn cleanup(&self, context: &Self::FileContext, file_name: Option<&U16CStr>, flags: u32) {
        if self.read_only.load(Ordering::SeqCst) {
            return;
        }

        let raw_virt_path = file_name
            .map(|f| f.to_string_lossy())
            .unwrap_or_else(|| context.get_virt_path());

        // キャッシュから実在する正確な大文字小文字のパスを取得
        let canonical_virt_path = {
            let cache = self.cache.blocking_read();
            cache.canonicalize_virt_path(&raw_virt_path)
        };

        const FSP_CLEANUP_DELETE: u32 = 0x01;
        let should_delete = (flags & FSP_CLEANUP_DELETE != 0) || context.delete_on_close.load(Ordering::SeqCst);

        if should_delete {
            info!(
                "Deleting on cleanup: canonical='{}' (raw='{}', flags={:#x}, delete_on_close={})",
                canonical_virt_path,
                raw_virt_path,
                flags,
                context.delete_on_close.load(Ordering::SeqCst)
            );

            // ローカルステージングファイルがあればコミットを抑止
            if let Some(staged_arc) = &context.staged {
                let mut staged = staged_arc.lock().unwrap();
                staged.is_dirty = false;
            }

            let soracom_path = self.mapper.to_soracom_path(&canonical_virt_path);
            self.staging.cancel_upload_and_delete(&soracom_path);
            let client = self.client.clone();
            let is_dir = context.is_directory;
            let s_path = soracom_path.clone();

            let del_res = self.tokio_handle.block_on(async move {
                if is_dir {
                    let dir_path = format!("{}/", s_path.trim_end_matches('/'));
                    client.delete_file(&dir_path).await
                } else {
                    client.delete_file(&s_path).await
                }
            });

            match del_res {
                Ok(_) => {
                    info!("Successfully deleted from SORACOM Harvest Files: {}", soracom_path);
                }
                Err(e) => {
                    error!("Failed to delete from SORACOM Harvest Files {}: {}", soracom_path, e);
                }
            }

            let mut cache = self.cache.blocking_write();
            cache.remove_entry(&canonical_virt_path);
            cache.remove_entry(&raw_virt_path);
            return;
        }

        if let Some(staged_arc) = &context.staged {
            let mut staged = staged_arc.lock().unwrap();
            if staged.is_dirty {
                let size = staged.size().unwrap_or(0);
                let virt = canonical_virt_path.clone();

                match self.staging.enqueue_upload(&mut *staged) {
                    Ok(true) => {
                        let mut cache = self.cache.blocking_write();
                        cache.upsert_entry(&virt, false, size);
                        info!("Enqueued file for background upload (size: {}): {}", size, virt);
                    }
                    Ok(false) => {}
                    Err(e) => {
                        error!("Failed to enqueue file {} for background upload: {}", virt, e);
                    }
                }
            }
        }
    }

    fn get_file_info(&self, context: &Self::FileContext, file_info: &mut FileInfo) -> Result<()> {
        let virt_path = context.get_virt_path();
        let now_filetime = system_time_to_filetime(std::time::SystemTime::now());

        if context.is_directory {
            file_info.file_attributes = FILE_ATTRIBUTE_DIRECTORY.0;
            file_info.file_size = 0;
            file_info.allocation_size = 0;
            file_info.creation_time = now_filetime;
            file_info.last_access_time = now_filetime;
            file_info.last_write_time = now_filetime;
            file_info.change_time = now_filetime;
        } else if let Some(staged_arc) = &context.staged {
            let staged = staged_arc.lock().unwrap();
            let size = staged.size().unwrap_or(0);
            let mtime = staged
                .file
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .map(system_time_to_filetime)
                .unwrap_or(now_filetime);

            file_info.file_attributes = FILE_ATTRIBUTE_NORMAL.0;
            file_info.file_size = size;
            file_info.allocation_size = (size + 4095) & !4095;
            file_info.creation_time = mtime;
            file_info.last_access_time = mtime;
            file_info.last_write_time = mtime;
            file_info.change_time = mtime;
        } else {
            let cache = self.cache.blocking_read();
            let canonical = cache.canonicalize_virt_path(&virt_path);
            if let Some(entry) = cache.get_entry(&canonical).or_else(|| cache.get_entry(&virt_path)) {
                file_info.file_attributes = if entry.is_directory {
                    FILE_ATTRIBUTE_DIRECTORY.0
                } else {
                    FILE_ATTRIBUTE_NORMAL.0
                };
                file_info.file_size = entry.size;
                file_info.allocation_size = (entry.size + 4095) & !4095;
                file_info.creation_time = now_filetime;
                file_info.last_access_time = now_filetime;
                file_info.last_write_time = now_filetime;
                file_info.change_time = now_filetime;
            } else {
                return Err(STATUS_OBJECT_NAME_NOT_FOUND.into());
            }
        }
        Ok(())
    }

    fn read(&self, context: &Self::FileContext, buffer: &mut [u8], offset: u64) -> Result<u32> {
        if context.is_directory {
            return Err(STATUS_FILE_IS_A_DIRECTORY.into());
        }

        if let Some(staged_arc) = &context.staged {
            use std::io::{Read, Seek, SeekFrom};
            let mut staged = staged_arc.lock().unwrap();
            staged.file.seek(SeekFrom::Start(offset)).map_err(|_| STATUS_INVALID_PARAMETER)?;
            let bytes_read = staged.file.read(buffer).map_err(|_| STATUS_INVALID_DEVICE_REQUEST)?;
            tracing::trace!(
                "read: path='{}', offset={}, req_len={}, read_len={}",
                context.get_virt_path(),
                offset,
                buffer.len(),
                bytes_read
            );
            Ok(bytes_read as u32)
        } else {
            Err(STATUS_INVALID_DEVICE_REQUEST.into())
        }
    }

    fn write(
        &self,
        context: &Self::FileContext,
        buffer: &[u8],
        offset: u64,
        write_to_eof: bool,
        _constrained_io: bool,
        file_info: &mut FileInfo,
    ) -> Result<u32> {
        if self.read_only.load(Ordering::SeqCst) {
            return Err(STATUS_MEDIA_WRITE_PROTECTED.into());
        }
        if context.is_directory {
            return Err(STATUS_FILE_IS_A_DIRECTORY.into());
        }

        if let Some(staged_arc) = &context.staged {
            use std::io::{Seek, SeekFrom, Write};
            let mut staged = staged_arc.lock().unwrap();

            if write_to_eof {
                staged.file.seek(SeekFrom::End(0)).map_err(|_| STATUS_INVALID_PARAMETER)?;
            } else {
                staged.file.seek(SeekFrom::Start(offset)).map_err(|_| STATUS_INVALID_PARAMETER)?;
            }

            let bytes_written = staged.file.write(buffer).map_err(|_| STATUS_INVALID_DEVICE_REQUEST)?;
            staged.is_dirty = true;

            let current_len = staged.size().unwrap_or(0);
            file_info.file_size = current_len;
            file_info.allocation_size = (current_len + 4095) & !4095;

            let virt_path = context.get_virt_path();
            let mut cache = self.cache.blocking_write();
            cache.update_entry_size(&virt_path, current_len);

            Ok(bytes_written as u32)
        } else {
            Err(STATUS_INVALID_DEVICE_REQUEST.into())
        }
    }

    fn set_file_size(
        &self,
        context: &Self::FileContext,
        new_size: u64,
        set_allocation_size: bool,
        file_info: &mut FileInfo,
    ) -> Result<()> {
        if self.read_only.load(Ordering::SeqCst) {
            return Err(STATUS_MEDIA_WRITE_PROTECTED.into());
        }
        if context.is_directory {
            return Err(STATUS_FILE_IS_A_DIRECTORY.into());
        }

        if let Some(staged_arc) = &context.staged {
            let mut staged = staged_arc.lock().unwrap();
            let current_len = staged.size().unwrap_or(0);

            if set_allocation_size {
                // アロケーションサイズ設定の要求:
                // 現在のサイズより小さい場合のみ切り詰め。現在サイズより大きい場合は伸長しない！
                if new_size < current_len {
                    staged.file.set_len(new_size).map_err(|_| STATUS_INVALID_DEVICE_REQUEST)?;
                    staged.is_dirty = true;
                    file_info.file_size = new_size;

                    let virt_path = context.get_virt_path();
                    let mut cache = self.cache.blocking_write();
                    cache.update_entry_size(&virt_path, new_size);
                } else {
                    file_info.file_size = current_len;
                }
                file_info.allocation_size = (new_size + 4095) & !4095;
            } else {
                // 通常のファイルサイズ変更（SetEndOfFile）: 明示的なサイズ変更
                staged.file.set_len(new_size).map_err(|_| STATUS_INVALID_DEVICE_REQUEST)?;
                staged.is_dirty = true;
                file_info.file_size = new_size;
                file_info.allocation_size = (new_size + 4095) & !4095;

                let virt_path = context.get_virt_path();
                let mut cache = self.cache.blocking_write();
                cache.update_entry_size(&virt_path, new_size);
            }

            Ok(())
        } else {
            Err(STATUS_INVALID_DEVICE_REQUEST.into())
        }
    }

    fn overwrite(
        &self,
        context: &Self::FileContext,
        _file_attributes: u32,
        _replace_file_attributes: bool,
        _allocation_size: u64,
        _extra_buffer: Option<&[u8]>,
        file_info: &mut FileInfo,
    ) -> Result<()> {
        if self.read_only.load(Ordering::SeqCst) {
            return Err(STATUS_MEDIA_WRITE_PROTECTED.into());
        }
        if context.is_directory {
            return Err(STATUS_FILE_IS_A_DIRECTORY.into());
        }

        if let Some(staged_arc) = &context.staged {
            use std::io::{Seek, SeekFrom};
            let mut staged = staged_arc.lock().unwrap();
            staged.file.set_len(0).map_err(|_| STATUS_INVALID_DEVICE_REQUEST)?;
            staged.file.seek(SeekFrom::Start(0)).map_err(|_| STATUS_INVALID_DEVICE_REQUEST)?;
            staged.is_dirty = true;

            file_info.file_size = 0;
            file_info.allocation_size = 0;
            file_info.file_attributes = FILE_ATTRIBUTE_NORMAL.0;

            let virt_path = context.get_virt_path();
            let mut cache = self.cache.blocking_write();
            cache.update_entry_size(&virt_path, 0);

            Ok(())
        } else {
            Err(STATUS_INVALID_DEVICE_REQUEST.into())
        }
    }

    fn set_basic_info(
        &self,
        context: &Self::FileContext,
        file_attributes: u32,
        _creation_time: u64,
        _last_access_time: u64,
        _last_write_time: u64,
        _last_change_time: u64,
        file_info: &mut FileInfo,
    ) -> Result<()> {
        if file_attributes != 0 && file_attributes != u32::MAX {
            file_info.file_attributes = file_attributes;
        }
        if context.is_directory {
            file_info.file_attributes |= FILE_ATTRIBUTE_DIRECTORY.0;
        }
        Ok(())
    }

    fn rename(
        &self,
        context: &Self::FileContext,
        file_name: &U16CStr,
        new_file_name: &U16CStr,
        replace_if_exists: bool,
    ) -> Result<()> {
        if self.read_only.load(Ordering::SeqCst) {
            return Err(STATUS_MEDIA_WRITE_PROTECTED.into());
        }

        let old_raw = normalize_virt_path(&file_name.to_string_lossy());
        let new_raw = normalize_virt_path(&new_file_name.to_string_lossy());

        info!("Rename requested: '{}' -> '{}' (replace_if_exists: {})", old_raw, new_raw, replace_if_exists);

        let (old_parent_raw, old_name_raw) = split_parent_and_name(&old_raw);
        let (new_parent_raw, new_name) = split_parent_and_name(&new_raw);

        // 親ディレクトリをキャッシュに同期
        self.ensure_dir_cached(&old_parent_raw);
        self.ensure_dir_cached(&new_parent_raw);

        // 実在する親ディレクトリおよびファイル名のケースを解決
        let (old_virt, new_virt, new_parent) = {
            let cache = self.cache.blocking_read();
            let old_p = cache.resolve_virt_path(&old_parent_raw).map_err(|e| {
                error!("Rename failed: ambiguous source parent directory '{}': {}", old_parent_raw, e);
                STATUS_OBJECT_NAME_COLLISION
            })?;
            let new_p = cache.resolve_virt_path(&new_parent_raw).map_err(|e| {
                error!("Rename failed: ambiguous target parent directory '{}': {}", new_parent_raw, e);
                STATUS_OBJECT_NAME_COLLISION
            })?;

            // 古いファイル名も既存エントリから大文字小文字を解決（曖昧な場合は安全のためエラー）
            let actual_old_name = if let Some(children) = cache.dir_children.get(&old_p) {
                let lower = old_name_raw.to_lowercase();
                let matches: Vec<String> = children.iter().filter(|c| c.to_lowercase() == lower).cloned().collect();
                if matches.len() > 1 {
                    // exact match（大文字小文字も含めて完全一致）するものが1件だけあるか確認
                    let exact: Vec<String> = matches.iter().filter(|c| *c == &old_name_raw).cloned().collect();
                    if exact.len() == 1 {
                        exact.into_iter().next().unwrap()
                    } else {
                        error!(
                            "Rename failed: ambiguous source file match in '{}' for '{}': multiple candidates found in Harvest Files: {:?}",
                            old_p, old_name_raw, matches
                        );
                        return Err(STATUS_OBJECT_NAME_COLLISION.into());
                    }
                } else if let Some(first) = matches.into_iter().next() {
                    first
                } else {
                    old_name_raw
                }
            } else {
                old_name_raw
            };

            let o = if old_p == "\\" { format!("\\{}", actual_old_name) } else { format!("{}\\{}", old_p, actual_old_name) };
            let n = if new_p == "\\" { format!("\\{}", new_name) } else { format!("{}\\{}", new_p, new_name) };
            (o, n, new_p)
        };

        if old_virt.to_lowercase() == new_virt.to_lowercase() && old_virt == new_virt {
            return Ok(());
        }

        // 1. 移動先親ディレクトリの存在チェック
        {
            let cache = self.cache.blocking_read();
            if new_parent != "\\" && cache.get_entry(&new_parent).is_none() {
                warn!("Rename: target parent directory '{}' not found in cache", new_parent);
                return Err(STATUS_OBJECT_PATH_NOT_FOUND.into());
            }
        }

        // 2. 移動先が既に存在するかチェック
        {
            let cache = self.cache.blocking_read();
            if let Some(target_entry) = cache.get_entry(&new_virt) {
                if !replace_if_exists {
                    return Err(STATUS_OBJECT_NAME_COLLISION.into());
                }
                if target_entry.is_directory {
                    return Err(STATUS_ACCESS_DENIED.into());
                }
            }
        }

        // 3. SORACOM Harvest Files 側の同期
        let old_soracom = self.mapper.to_soracom_path(&old_virt);
        let new_soracom = self.mapper.to_soracom_path(&new_virt);

        if context.is_directory {
            // ディレクトリの rename: 配下全ファイルを新プレフィックスへ移動
            let children_to_move: Vec<(String, String)> = {
                let cache = self.cache.blocking_read();
                cache.get_children(&old_virt)
                    .into_iter()
                    .filter(|(_, info)| !info.is_directory)
                    .map(|(name, _)| {
                        let child_old_virt = format!("{}\\{}", old_virt, name);
                        let child_new_virt = format!("{}\\{}", new_virt, name);
                        let old_s = self.mapper.to_soracom_path(&child_old_virt);
                        let new_s = self.mapper.to_soracom_path(&child_new_virt);
                        (old_s, new_s)
                    })
                    .collect()
            };

            let client = self.client.clone();
            let _ = self.tokio_handle.block_on(async move {
                for (old_s, new_s) in children_to_move {
                    if let Ok(bytes) = client.download_file(&old_s).await {
                        let _ = client.upload_file(&new_s, bytes.to_vec(), None).await;
                        let _ = client.delete_file(&old_s).await;
                    }
                }
            });
        } else {
            // ファイルの rename
            if let Some(staged_arc) = &context.staged {
                let mut staged = staged_arc.lock().unwrap();
                staged.update_paths(&new_virt, &new_soracom);
            }

            // SORACOM 上に既に存在するファイルの場合（または作成直後にクローズされてアップロード済みの場合）:
            // コピー（新パスへアップロード）して旧パスを削除
            let client = self.client.clone();
            let old_s = old_soracom.clone();
            let new_s = new_soracom.clone();

            let data_opt = if let Some(staged_arc) = &context.staged {
                use std::io::{Read, Seek, SeekFrom};
                let mut staged = staged_arc.lock().unwrap();
                let _ = staged.file.seek(SeekFrom::Start(0));
                let mut buf = Vec::new();
                let _ = staged.file.read_to_end(&mut buf);
                Some(buf)
            } else {
                None
            };

            let _ = self.tokio_handle.block_on(async move {
                // まずローカル一時ファイルの内容、なければダウンロード
                let bytes_opt = match data_opt {
                    Some(b) => Some(b),
                    None => match client.download_file(&old_s).await {
                        Ok(b) => Some(b.to_vec()),
                        Err(_) => None,
                    },
                };

                if let Some(bytes) = bytes_opt {
                    let _ = client.upload_file(&new_s, bytes, None).await;
                }
                // 旧パスの削除（リモートに存在すれば確実に削除される）
                let _ = client.delete_file(&old_s).await;
            });
        }

        // 4. キャッシュの更新
        {
            let mut cache = self.cache.blocking_write();
            cache.rename_entry(&old_virt, &new_virt);
        }

        // 5. コンテキストのパス更新
        context.set_virt_path(new_virt.clone());

        info!("Rename completed: '{}' -> '{}'", old_virt, new_virt);
        Ok(())
    }

    fn set_delete(
        &self,
        context: &Self::FileContext,
        file_name: &U16CStr,
        delete_file: bool,
    ) -> Result<()> {
        if self.read_only.load(Ordering::SeqCst) {
            return Err(STATUS_MEDIA_WRITE_PROTECTED.into());
        }

        let virt_path = context.get_virt_path();
        info!("set_delete requested: path='{}', file_name='{}', delete_file={}", virt_path, file_name.to_string_lossy(), delete_file);

        if context.is_directory && delete_file {
            let cache = self.cache.blocking_read();
            let canonical = cache.canonicalize_virt_path(&virt_path);
            let children = cache.get_children(&canonical);
            if !children.is_empty() {
                warn!("set_delete: directory '{}' is not empty", canonical);
                return Err(STATUS_DIRECTORY_NOT_EMPTY.into());
            }
        }
        context.delete_on_close.store(delete_file, Ordering::SeqCst);
        Ok(())
    }

    fn read_directory(
        &self,
        context: &Self::FileContext,
        _pattern: Option<&U16CStr>,
        marker: DirMarker,
        buffer: &mut [u8],
    ) -> Result<u32> {
        let virt_path = context.get_virt_path();
        if !context.is_directory {
            return Err(STATUS_NOT_A_DIRECTORY.into());
        }
        self.ensure_dir_cached(&virt_path);

        let marker_str = marker
            .inner_as_cstr()
            .map(|m| m.to_string_lossy())
            .unwrap_or_else(|| "<NONE>".to_string());

        let mut entries = Vec::new();
        entries.push((".".to_string(), true, 0u64));
        entries.push(("..".to_string(), true, 0u64));

        let mut children = {
            let cache = self.cache.blocking_read();
            cache.get_children(&virt_path)
        };
        children.sort_by(|a, b| a.0.to_uppercase().cmp(&b.0.to_uppercase()));

        for (name, info) in children {
            entries.push((name, info.is_directory, info.size));
        }

        let start_idx = match marker.inner_as_cstr() {
            None => 0,
            Some(m_cstr) => {
                let m_str = m_cstr.to_string_lossy();
                let m_upper = m_str.to_uppercase();
                match entries.iter().position(|e| e.0.to_uppercase() == m_upper) {
                    Some(pos) => pos + 1,
                    None => {
                        entries
                            .iter()
                            .position(|e| e.0.to_uppercase() > m_upper)
                            .unwrap_or(entries.len())
                    }
                }
            }
        };

        let now_filetime = system_time_to_filetime(std::time::SystemTime::now());
        let mut cursor = 0u32;
        let mut all_written = true;
        for entry_data in &entries[start_idx..] {
            let mut dir_entry = DirInfo::<256>::new();
            let wide: Vec<u16> = entry_data.0.encode_utf16().collect();
            let _ = dir_entry.set_name_raw(wide.as_slice());

            let fi = dir_entry.file_info_mut();
            fi.file_attributes = if entry_data.1 {
                FILE_ATTRIBUTE_DIRECTORY.0
            } else {
                FILE_ATTRIBUTE_NORMAL.0
            };
            fi.file_size = entry_data.2;
            fi.allocation_size = (entry_data.2 + 4095) & !4095;
            fi.creation_time = now_filetime;
            fi.last_access_time = now_filetime;
            fi.last_write_time = now_filetime;
            fi.change_time = now_filetime;

            if !dir_entry.append_to_buffer(buffer, &mut cursor) {
                all_written = false;
                break;
            }
        }

        if all_written {
            DirInfo::<256>::finalize_buffer(buffer, &mut cursor);
        }

        tracing::info!(
            "read_directory: path='{}', marker='{}', total={}, start_idx={}, bytes_written={}",
            virt_path,
            marker_str,
            entries.len(),
            start_idx,
            cursor
        );

        Ok(cursor)
    }

    fn get_dir_info_by_name(
        &self,
        context: &Self::FileContext,
        file_name: &U16CStr,
        dir_info: &mut DirInfo,
    ) -> Result<()> {
        let parent_virt = context.get_virt_path();
        self.ensure_dir_cached(&parent_virt);

        let target_name = file_name.to_string_lossy();
        let target_upper = target_name.to_uppercase();
        let now_filetime = system_time_to_filetime(std::time::SystemTime::now());

        if target_name == "." || target_name == ".." {
            let wide: Vec<u16> = target_name.encode_utf16().collect();
            let _ = dir_info.set_name_raw(wide.as_slice());
            let fi = dir_info.file_info_mut();
            fi.file_attributes = FILE_ATTRIBUTE_DIRECTORY.0;
            fi.file_size = 0;
            fi.allocation_size = 0;
            fi.creation_time = now_filetime;
            fi.last_access_time = now_filetime;
            fi.last_write_time = now_filetime;
            fi.change_time = now_filetime;
            return Ok(());
        }

        let child_opt = {
            let cache = self.cache.blocking_read();
            let children = cache.get_children(&parent_virt);
            children
                .into_iter()
                .find(|(name, _)| name.to_uppercase() == target_upper)
        };

        if let Some((actual_name, entry_info)) = child_opt {
            let wide: Vec<u16> = actual_name.encode_utf16().collect();
            let _ = dir_info.set_name_raw(wide.as_slice());

            let fi = dir_info.file_info_mut();
            fi.file_attributes = if entry_info.is_directory {
                FILE_ATTRIBUTE_DIRECTORY.0
            } else {
                FILE_ATTRIBUTE_NORMAL.0
            };
            fi.file_size = entry_info.size;
            fi.allocation_size = (entry_info.size + 4095) & !4095;
            fi.creation_time = now_filetime;
            fi.last_access_time = now_filetime;
            fi.last_write_time = now_filetime;
            fi.change_time = now_filetime;

            tracing::info!(
                "get_dir_info_by_name: parent='{}', name='{}' -> found '{}' (size={}, is_dir={})",
                parent_virt,
                target_name,
                actual_name,
                entry_info.size,
                entry_info.is_directory
            );
            Ok(())
        } else {
            tracing::info!(
                "get_dir_info_by_name: parent='{}', name='{}' -> NOT FOUND",
                parent_virt,
                target_name
            );
            Err(STATUS_OBJECT_NAME_NOT_FOUND.into())
        }
    }

    fn get_volume_info(&self, out_volume_info: &mut VolumeInfo) -> Result<()> {
        // Harvest Files は容量上限のないクラウドストレージのため、
        // 仮想的な総容量および空き容量として 1 TB (空き容量 100%) を報告します。
        const TOTAL_VIRTUAL_SIZE: u64 = 1024 * 1024 * 1024 * 1024; // 1 TB
        out_volume_info.total_size = TOTAL_VIRTUAL_SIZE;
        out_volume_info.free_size = TOTAL_VIRTUAL_SIZE;
        out_volume_info.set_volume_label(&self.volume_label);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_full_subdir_flow() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let handle = rt.handle().clone();
        let drive = crate::config::DriveConfig {
            name: "test".to_string(),
            drive_letter: "H:".to_string(),
            coverage: crate::soracom::types::Coverage::Jp,
            root_path: "/".to_string(),
            read_only: false,
            auth_key_id: None,
            auth_key: None,
            soracom_profile: Some("sorako-ogu".to_string()),
            volume_label: None,
            enable_notification: true,
            notification_threshold: 0.0,
            auto_ro_threshold: None,
        };

        let (id, key) = match drive.resolve_credentials() {
            Ok(c) => c,
            Err(_) => return,
        };

        let client = SoracomClient::new(id, key, crate::soracom::types::Coverage::Jp);
        let mapper = PathMapper::new("/");
        let fs_context = HarvestFilesContext::new(
            client,
            mapper,
            10,
            Arc::new(AtomicBool::new(false)),
            None,
            handle,
        );

        // 1. First ensure root is cached
        fs_context.ensure_dir_cached(r"\");
        {
            let cache = fs_context.cache.blocking_read();
            let root_children = cache.get_children(r"\");
            println!("Root children: {} items", root_children.len());
            assert!(root_children.iter().any(|(name, _)| name == "440103161775036"));
        }

        // 2. Immediately ensure subdir \440103161775036 is cached
        fs_context.ensure_dir_cached(r"\440103161775036");
        {
            let cache = fs_context.cache.blocking_read();
            let subdir_children = cache.get_children(r"\440103161775036");
            println!("Subdir children in \\440103161775036: {} items", subdir_children.len());
            for (name, info) in &subdir_children {
                println!("  Subdir child: {} (dir={})", name, info.is_directory);
            }
            assert!(
                subdir_children.iter().any(|(name, _)| name == "1755861009123"),
                "Subdirectory 1755861009123 MUST be present in \\440103161775036!"
            );
        }
    }

    #[test]
    fn test_open_file_info_set_normalized_name() {
        assert_eq!(std::mem::size_of::<OpenFileInfo>(), 88);
        assert_eq!(std::mem::align_of::<OpenFileInfo>(), 8);

        let mut buf = vec![0u16; 1024];
        let mut raw_bytes = [0u8; 88];

        // NormalizedName pointer at offset 72
        let ptr_val = buf.as_mut_ptr() as usize;
        raw_bytes[72..80].copy_from_slice(&ptr_val.to_ne_bytes());
        // NormalizedNameSize at offset 80
        raw_bytes[80..82].copy_from_slice(&2048u16.to_ne_bytes());

        let open_file_info: &mut OpenFileInfo = unsafe {
            &mut *(raw_bytes.as_mut_ptr() as *mut OpenFileInfo)
        };

        let path = r"\ogu-test\New Text Document.txt";
        let norm_u16: Vec<u16> = path.encode_utf16().collect();
        open_file_info.set_normalized_name(&norm_u16, None);

        let new_size = u16::from_ne_bytes(raw_bytes[80..82].try_into().unwrap());
        let written_str = String::from_utf16_lossy(&buf[..(new_size as usize / 2)]);

        assert_eq!(new_size as usize, norm_u16.len() * 2);
        assert_eq!(written_str, path);
    }
}
