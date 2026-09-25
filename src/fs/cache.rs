use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant, SystemTime};
use crate::fs::path_mapper::PathMapper;
use crate::soracom::types::FileEntry;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AmbiguousPathError {
    pub parent: String,
    pub requested: String,
    pub candidates: Vec<String>,
}

impl std::fmt::Display for AmbiguousPathError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Ambiguous path match under '{}' for '{}': candidates are {:?}",
            self.parent, self.requested, self.candidates
        )
    }
}

impl std::error::Error for AmbiguousPathError {}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct CachedFileInfo {
    pub is_directory: bool,
    pub size: u64,
    pub last_modified: SystemTime,
    pub etag: Option<String>,
}

pub struct MetadataCache {
    ttl: Duration,
    pub(crate) entries: HashMap<String, CachedFileInfo>,
    pub(crate) dir_children: HashMap<String, HashSet<String>>,
    pub(crate) dir_fetched_at: HashMap<String, Instant>,
}

impl MetadataCache {
    pub fn new(ttl: Duration) -> Self {
        let mut cache = Self {
            ttl,
            entries: HashMap::new(),
            dir_children: HashMap::new(),
            dir_fetched_at: HashMap::new(),
        };

        cache.entries.insert(
            "\\".to_string(),
            CachedFileInfo {
                is_directory: true,
                size: 0,
                last_modified: SystemTime::now(),
                etag: None,
            },
        );
        cache.dir_children.insert("\\".to_string(), HashSet::new());
        cache
    }

    /// 仮想パス（例: "\FLUX\Sub"）を、キャッシュ内に存在する実際の大文字小文字（例: "\flux\sub"）に解決する。
    /// 同一階層内に大文字小文字違いの候補が複数存在し、一意に特定できない場合は AmbiguousPathError を返す。
    pub fn resolve_virt_path(&self, virt_path: &str) -> Result<String, AmbiguousPathError> {
        let norm = normalize_virt_path(virt_path);
        if norm == "\\" {
            return Ok("\\".to_string());
        }

        let parts: Vec<&str> = norm.trim_matches('\\').split('\\').collect();
        let mut current = String::from("\\");

        for part in parts {
            let part_lower = part.to_lowercase();
            if let Some(children) = self.dir_children.get(&current) {
                let matches: Vec<String> = children
                    .iter()
                    .filter(|c| c.to_lowercase() == part_lower)
                    .cloned()
                    .collect();

                if matches.len() > 1 {
                    // 完全一致（大文字小文字も含めて一致）するものが1件だけあるか確認
                    let exact_matches: Vec<String> = matches.iter().filter(|c| *c == part).cloned().collect();
                    if exact_matches.len() == 1 {
                        let actual_name = exact_matches.into_iter().next().unwrap();
                        current = if current == "\\" {
                            format!("\\{}", actual_name)
                        } else {
                            format!("{}\\{}", current, actual_name)
                        };
                        continue;
                    }

                    return Err(AmbiguousPathError {
                        parent: current,
                        requested: part.to_string(),
                        candidates: matches,
                    });
                } else if let Some(actual_name) = matches.into_iter().next() {
                    current = if current == "\\" {
                        format!("\\{}", actual_name)
                    } else {
                        format!("{}\\{}", current, actual_name)
                    };
                    continue;
                }
            }

            // キャッシュに見つからない場合は要求された文字列のまま進める
            current = if current == "\\" {
                format!("\\{}", part)
            } else {
                format!("{}\\{}", current, part)
            };
        }

        Ok(current)
    }

    /// 仮想パス（例: "\FLUX\Sub"）を、キャッシュ内に存在する実際の大文字小文字（例: "\flux\sub"）に解決する
    pub fn canonicalize_virt_path(&self, virt_path: &str) -> String {
        self.resolve_virt_path(virt_path).unwrap_or_else(|_| normalize_virt_path(virt_path))
    }

    pub fn is_dir_valid(&self, dir_virt_path: &str) -> bool {
        let norm = self.canonicalize_virt_path(dir_virt_path);
        if let Some(fetched) = self.dir_fetched_at.get(&norm) {
            fetched.elapsed() < self.ttl
        } else {
            false
        }
    }

    pub fn get_entry(&self, virt_path: &str) -> Option<CachedFileInfo> {
        let norm = normalize_virt_path(virt_path);
        let canonical = self.canonicalize_virt_path(&norm);
        self.entries.get(&canonical).or_else(|| self.entries.get(&norm)).cloned()
    }

    pub fn get_children(&self, dir_virt_path: &str) -> Vec<(String, CachedFileInfo)> {
        let norm = normalize_virt_path(dir_virt_path);
        let canonical = self.canonicalize_virt_path(&norm);
        let target = if self.dir_children.contains_key(&norm) { norm } else { canonical };

        let mut result = Vec::new();
        if let Some(child_names) = self.dir_children.get(&target) {
            for name in child_names {
                let child_virt_path = if target == "\\" {
                    format!("\\{}", name)
                } else {
                    format!("{}\\{}", target, name)
                };
                if let Some(info) = self.entries.get(&child_virt_path) {
                    result.push((name.clone(), info.clone()));
                }
            }
        }
        result
    }

    #[allow(dead_code)]
    pub fn get_children_sorted(&self, dir_virt_path: &str) -> Vec<(String, CachedFileInfo)> {
        let mut children = self.get_children(dir_virt_path);
        children.sort_by(|a, b| {
            if a.1.is_directory != b.1.is_directory {
                b.1.is_directory.cmp(&a.1.is_directory)
            } else {
                a.0.to_lowercase().cmp(&b.0.to_lowercase())
            }
        });
        children
    }

    pub fn sync_directory(
        &mut self,
        dir_virt_path: &str,
        entries: &[FileEntry],
        mapper: &PathMapper,
    ) {
        let norm_dir = normalize_virt_path(dir_virt_path);
        let now = SystemTime::now();
        let instant_now = Instant::now();

        self.entries.entry(norm_dir.clone()).or_insert_with(|| CachedFileInfo {
            is_directory: true,
            size: 0,
            last_modified: now,
            etag: None,
        });

        let child_set = self.dir_children.entry(norm_dir.clone()).or_default();
        child_set.clear();

        for file in entries {
            let raw_path = &file.path;
            let decoded_path = percent_encoding::percent_decode_str(raw_path)
                .decode_utf8_lossy()
                .into_owned();

            if let Some(virt_path) = mapper.to_virtual_path(&decoded_path) {
                let norm_child = normalize_virt_path(&virt_path);
                if norm_child == norm_dir {
                    continue;
                }

                let is_dir = file.is_directory.unwrap_or_else(|| raw_path.ends_with('/'));
                let size = if is_dir { 0 } else { file.content_length.unwrap_or(0) };

                let last_mod = file.last_modified_time
                    .and_then(|ms| SystemTime::UNIX_EPOCH.checked_add(Duration::from_millis(ms as u64)))
                    .unwrap_or(now);

                self.entries.insert(
                    norm_child.clone(),
                    CachedFileInfo {
                        is_directory: is_dir,
                        size,
                        last_modified: last_mod,
                        etag: file.etag.clone(),
                    },
                );

                let (_, name) = split_parent_and_name(&norm_child);
                if !name.is_empty() {
                    self.dir_children.entry(norm_dir.clone()).or_default().insert(name);
                }
            }
        }

        self.dir_fetched_at.insert(norm_dir, instant_now);
    }

    #[allow(dead_code)]
    pub fn sync_from_soracom_files(&mut self, files: &[FileEntry], mapper: &PathMapper) {
        let now = SystemTime::now();
        let instant_now = Instant::now();

        self.entries.clear();
        self.dir_children.clear();
        self.dir_fetched_at.clear();

        self.entries.insert(
            "\\".to_string(),
            CachedFileInfo {
                is_directory: true,
                size: 0,
                last_modified: now,
                etag: None,
            },
        );
        self.dir_children.insert("\\".to_string(), HashSet::new());
        self.dir_fetched_at.insert("\\".to_string(), instant_now);

        for file in files {
            if let Some(virt_path) = mapper.to_virtual_path(&file.path) {
                if virt_path == "\\" {
                    continue;
                }

                self.ensure_parent_dirs(&virt_path, now, instant_now);

                let last_mod = file.last_modified_time
                    .and_then(|ms| SystemTime::UNIX_EPOCH.checked_add(Duration::from_millis(ms as u64)))
                    .unwrap_or(now);

                let is_dir = file.is_directory.unwrap_or_else(|| file.path.ends_with('/'));
                let size = if is_dir { 0 } else { file.content_length.unwrap_or(0) };

                self.entries.insert(
                    virt_path.clone(),
                    CachedFileInfo {
                        is_directory: is_dir,
                        size,
                        last_modified: last_mod,
                        etag: file.etag.clone(),
                    },
                );

                let (parent, name) = split_parent_and_name(&virt_path);
                self.dir_children.entry(parent).or_default().insert(name);
            }
        }
    }

    fn ensure_parent_dirs(&mut self, virt_path: &str, now: SystemTime, instant_now: Instant) {
        let parts: Vec<&str> = virt_path.trim_matches('\\').split('\\').collect();
        if parts.len() <= 1 {
            return;
        }

        let mut current = String::from("\\");
        for part in &parts[..parts.len() - 1] {
            let next = if current == "\\" {
                format!("\\{}", part)
            } else {
                format!("{}\\{}", current, part)
            };

            self.dir_children.entry(current.clone()).or_default().insert(part.to_string());
            self.entries.entry(next.clone()).or_insert_with(|| CachedFileInfo {
                is_directory: true,
                size: 0,
                last_modified: now,
                etag: None,
            });
            self.dir_children.entry(next.clone()).or_default();
            self.dir_fetched_at.insert(next.clone(), instant_now);

            current = next;
        }
    }

    pub fn upsert_entry(&mut self, virt_path: &str, is_dir: bool, size: u64) {
        let norm = normalize_virt_path(virt_path);
        let now = SystemTime::now();
        let instant_now = Instant::now();

        self.ensure_parent_dirs(&norm, now, instant_now);
        let (parent, name) = split_parent_and_name(&norm);
        self.dir_children.entry(parent).or_default().insert(name);

        self.entries.insert(
            norm.clone(),
            CachedFileInfo {
                is_directory: is_dir,
                size,
                last_modified: now,
                etag: None,
            },
        );

        if is_dir {
            self.dir_children.entry(norm).or_default();
        }
    }

    pub fn update_entry_size(&mut self, virt_path: &str, new_size: u64) {
        let norm = normalize_virt_path(virt_path);
        let canonical = self.canonicalize_virt_path(&norm);
        let target = if self.entries.contains_key(&norm) { norm } else { canonical };

        if let Some(entry) = self.entries.get_mut(&target) {
            entry.size = new_size;
            entry.last_modified = SystemTime::now();
        }
    }

    pub fn rename_entry(&mut self, old_virt: &str, new_virt: &str) {
        let norm_old = normalize_virt_path(old_virt);
        let norm_new = normalize_virt_path(new_virt);

        let canonical_old = self.canonicalize_virt_path(&norm_old);
        let target_old = if self.entries.contains_key(&norm_old) { norm_old } else { canonical_old };

        let (old_parent, old_name) = split_parent_and_name(&target_old);
        let (new_parent, new_name) = split_parent_and_name(&norm_new);

        if let Some(children) = self.dir_children.get_mut(&old_parent) {
            children.remove(&old_name);
        }

        self.ensure_parent_dirs(&norm_new, SystemTime::now(), Instant::now());
        self.dir_children.entry(new_parent).or_default().insert(new_name);

        if let Some(mut info) = self.entries.remove(&target_old) {
            info.last_modified = SystemTime::now();
            let is_dir = info.is_directory;
            self.entries.insert(norm_new.clone(), info);

            if is_dir {
                if let Some(children) = self.dir_children.remove(&target_old) {
                    self.dir_children.insert(norm_new.clone(), children);
                }
                if let Some(fetched) = self.dir_fetched_at.remove(&target_old) {
                    self.dir_fetched_at.insert(norm_new.clone(), fetched);
                }

                let old_prefix = format!("{}\\", target_old);
                let new_prefix = format!("{}\\", norm_new);

                let old_keys: Vec<String> = self.entries.keys()
                    .filter(|k| k.starts_with(&old_prefix))
                    .cloned()
                    .collect();
                for old_k in old_keys {
                    if let Some(mut sub_info) = self.entries.remove(&old_k) {
                        sub_info.last_modified = SystemTime::now();
                        let suffix = &old_k[old_prefix.len()..];
                        let new_k = format!("{}{}", new_prefix, suffix);
                        self.entries.insert(new_k, sub_info);
                    }
                }

                let old_dir_keys: Vec<String> = self.dir_children.keys()
                    .filter(|k| k.starts_with(&old_prefix))
                    .cloned()
                    .collect();
                for old_dk in old_dir_keys {
                    if let Some(sub_children) = self.dir_children.remove(&old_dk) {
                        let suffix = &old_dk[old_prefix.len()..];
                        let new_dk = format!("{}{}", new_prefix, suffix);
                        self.dir_children.insert(new_dk, sub_children);
                    }
                }

                let old_fetched_keys: Vec<String> = self.dir_fetched_at.keys()
                    .filter(|k| k.starts_with(&old_prefix))
                    .cloned()
                    .collect();
                for old_fk in old_fetched_keys {
                    if let Some(fetched) = self.dir_fetched_at.remove(&old_fk) {
                        let suffix = &old_fk[old_prefix.len()..];
                        let new_fk = format!("{}{}", new_prefix, suffix);
                        self.dir_fetched_at.insert(new_fk, fetched);
                    }
                }
            }
        }
    }

    pub fn remove_entry(&mut self, virt_path: &str) {
        let norm = normalize_virt_path(virt_path);
        let canonical = self.canonicalize_virt_path(&norm);
        let target = if self.entries.contains_key(&norm) { norm } else { canonical };

        let (parent, name) = split_parent_and_name(&target);
        if let Some(children) = self.dir_children.get_mut(&parent) {
            children.remove(&name);
        }

        let is_dir = self.entries.get(&target).map(|e| e.is_directory).unwrap_or(false);
        self.entries.remove(&target);
        self.dir_children.remove(&target);
        self.dir_fetched_at.remove(&target);

        if is_dir {
            let prefix = format!("{}\\", target);
            self.entries.retain(|k, _| !k.starts_with(&prefix));
            self.dir_children.retain(|k, _| !k.starts_with(&prefix));
            self.dir_fetched_at.retain(|k, _| !k.starts_with(&prefix));
        }
    }
}

pub fn normalize_virt_path(path: &str) -> String {
    let clean = path.trim();
    if clean.is_empty() || clean == "\\" || clean == "/" {
        "\\".to_string()
    } else {
        let trimmed = clean.trim_start_matches('\\').trim_start_matches('/');
        format!("\\{}", trimmed.replace('/', "\\"))
    }
}

pub fn split_parent_and_name(virt_path: &str) -> (String, String) {
    let norm = normalize_virt_path(virt_path);
    if norm == "\\" {
        return ("\\".to_string(), String::new());
    }
    let parts: Vec<&str> = norm.trim_start_matches('\\').split('\\').collect();
    if parts.len() == 1 {
        ("\\".to_string(), parts[0].to_string())
    } else {
        let parent = format!("\\{}", parts[..parts.len() - 1].join("\\"));
        let name = parts.last().unwrap().to_string();
        (parent, name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_canonicalize_case_insensitive() {
        let mut cache = MetadataCache::new(Duration::from_secs(60));
        cache.upsert_entry(r"\flux", true, 0);
        cache.upsert_entry(r"\flux\test.txt", false, 100);

        assert_eq!(cache.canonicalize_virt_path(r"\FLUX"), r"\flux");
        assert_eq!(cache.canonicalize_virt_path(r"\Flux\TEST.TXT"), r"\flux\test.txt");
        assert!(cache.get_entry(r"\FLUX").is_some());
        assert!(cache.get_entry(r"\FLUX\TEST.TXT").is_some());
    }

    #[test]
    fn test_resolve_virt_path_ambiguity() {
        let mut cache = MetadataCache::new(Duration::from_secs(60));
        cache.upsert_entry(r"\flux", true, 0);
        cache.upsert_entry(r"\flux\abc.txt", false, 10);
        cache.upsert_entry(r"\flux\Abc.txt", false, 20);

        // 大文字 "ABC.TXT" で問い合わせた場合、完全一致がなく候補が2つあるためエラーになる
        let err = cache.resolve_virt_path(r"\flux\ABC.TXT").unwrap_err();
        assert_eq!(err.parent, r"\flux");
        assert_eq!(err.requested, "ABC.TXT");
        assert_eq!(err.candidates.len(), 2);

        // 完全一致する "abc.txt" なら解決可能
        assert_eq!(cache.resolve_virt_path(r"\flux\abc.txt").unwrap(), r"\flux\abc.txt");

        // 完全一致する "Abc.txt" なら解決可能
        assert_eq!(cache.resolve_virt_path(r"\flux\Abc.txt").unwrap(), r"\flux\Abc.txt");
    }

    #[test]
    fn test_sync_directory() {
        let mut cache = MetadataCache::new(Duration::from_secs(60));
        let mapper = PathMapper::new("/");

        let entries = vec![
            FileEntry {
                path: "/docs/".to_string(),
                is_directory: Some(true),
                ..Default::default()
            },
            FileEntry {
                path: "/readme.txt".to_string(),
                content_length: Some(123),
                is_directory: Some(false),
                ..Default::default()
            },
        ];

        cache.sync_directory(r"\", &entries, &mapper);
        assert!(cache.is_dir_valid(r"\"));
        let root_children = cache.get_children(r"\");
        assert_eq!(root_children.len(), 2);

        let names: HashSet<String> = root_children.into_iter().map(|(n, _)| n).collect();
        assert!(names.contains("docs"));
        assert!(names.contains("readme.txt"));
    }

    #[test]
    fn test_cache_sync_and_hierarchy() {
        let mut cache = MetadataCache::new(Duration::from_secs(60));
        let mapper = PathMapper::new("/users/alice");

        let files = vec![
            FileEntry {
                path: "users/alice/documents/report.txt".to_string(),
                content_length: Some(100),
                content_type: Some("text/plain".to_string()),
                last_modified_time: Some(1690000000000),
                etag: Some("etag1".to_string()),
                filename: Some("report.txt".to_string()),
                is_directory: Some(false),
            },
            FileEntry {
                path: "users/alice/photo.jpg".to_string(),
                content_length: Some(5000),
                content_type: Some("image/jpeg".to_string()),
                last_modified_time: Some(1690000000000),
                etag: Some("etag2".to_string()),
                filename: Some("photo.jpg".to_string()),
                is_directory: Some(false),
            },
        ];

        cache.sync_from_soracom_files(&files, &mapper);

        let root_children = cache.get_children(r"\");
        assert_eq!(root_children.len(), 2);
        let names: HashSet<String> = root_children.into_iter().map(|(n, _)| n).collect();
        assert!(names.contains("documents"));
        assert!(names.contains("photo.jpg"));

        let doc_children = cache.get_children(r"\documents");
        assert_eq!(doc_children.len(), 1);
        assert_eq!(doc_children[0].0, "report.txt");
        assert_eq!(doc_children[0].1.size, 100);
        assert!(!doc_children[0].1.is_directory);
    }

    #[test]
    fn test_rename_file() {
        let mut cache = MetadataCache::new(Duration::from_secs(60));
        cache.upsert_entry(r"\file1.txt", false, 50);

        let root_before = cache.get_children(r"\");
        assert_eq!(root_before.len(), 1);
        assert_eq!(root_before[0].0, "file1.txt");

        cache.rename_entry(r"\file1.txt", r"\file2.txt");
        assert!(cache.get_entry(r"\file1.txt").is_none());
        assert!(cache.get_entry(r"\file2.txt").is_some());

        let root_after = cache.get_children(r"\");
        assert_eq!(root_after.len(), 1);
        assert_eq!(root_after[0].0, "file2.txt");

        cache.rename_entry(r"\file2.txt", r"\sub\file2.txt");
        assert!(cache.get_entry(r"\file2.txt").is_none());
        assert!(cache.get_entry(r"\sub\file2.txt").is_some());

        let root_final = cache.get_children(r"\");
        assert_eq!(root_final.len(), 1);
        assert_eq!(root_final[0].0, "sub");

        let sub_children = cache.get_children(r"\sub");
        assert_eq!(sub_children.len(), 1);
        assert_eq!(sub_children[0].0, "file2.txt");
    }

    #[test]
    fn test_rename_directory_recursive() {
        let mut cache = MetadataCache::new(Duration::from_secs(60));
        cache.upsert_entry(r"\folderA", true, 0);
        cache.upsert_entry(r"\folderA\doc.txt", false, 120);
        cache.upsert_entry(r"\folderA\nested\data.bin", false, 999);

        cache.rename_entry(r"\folderA", r"\folderB");

        assert!(cache.get_entry(r"\folderA").is_none());
        assert!(cache.get_entry(r"\folderA\doc.txt").is_none());
        assert!(cache.get_entry(r"\folderA\nested\data.bin").is_none());

        assert!(cache.get_entry(r"\folderB").is_some());
        assert!(cache.get_entry(r"\folderB\doc.txt").is_some());
        assert!(cache.get_entry(r"\folderB\nested\data.bin").is_some());

        let b_children = cache.get_children(r"\folderB");
        let b_names: HashSet<String> = b_children.into_iter().map(|(n, _)| n).collect();
        assert!(b_names.contains("doc.txt"));
        assert!(b_names.contains("nested"));
    }

    #[test]
    fn test_remove_entry_recursive() {
        let mut cache = MetadataCache::new(Duration::from_secs(60));
        cache.upsert_entry(r"\folderA", true, 0);
        cache.upsert_entry(r"\folderA\doc.txt", false, 120);

        cache.remove_entry(r"\folderA");
        assert!(cache.get_entry(r"\folderA").is_none());
        assert!(cache.get_entry(r"\folderA\doc.txt").is_none());

        let root = cache.get_children(r"\");
        assert!(root.is_empty());
    }
}
