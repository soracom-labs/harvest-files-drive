/// 仮想ドライブのパス (Windows 形式: `\dir\file.txt`) と
/// SORACOM Harvest Files のオブジェクトパス (`users/alice/dir/file.txt`) を相互変換する
#[derive(Debug, Clone)]
pub struct PathMapper {
    root_prefix: String,
}

impl PathMapper {
    pub fn new(root_path: &str) -> Self {
        let trimmed = root_path.trim().trim_matches('/');
        Self {
            root_prefix: trimmed.to_string(),
        }
    }

    #[allow(dead_code)]
    pub fn root_prefix(&self) -> &str {
        &self.root_prefix
    }

    pub fn to_soracom_path(&self, win_path: &str) -> String {
        let normalized = win_path.replace('\\', "/");
        let rel_path = normalized.trim_matches('/');

        if self.root_prefix.is_empty() {
            rel_path.to_string()
        } else if rel_path.is_empty() {
            self.root_prefix.clone()
        } else {
            format!("{}/{}", self.root_prefix, rel_path)
        }
    }

    pub fn to_virtual_path(&self, soracom_path: &str) -> Option<String> {
        let clean = soracom_path.trim_matches('/');

        if self.root_prefix.is_empty() {
            if clean.is_empty() {
                Some("\\".to_string())
            } else {
                Some(format!("\\{}", clean.replace('/', "\\")))
            }
        } else if clean == self.root_prefix {
            Some("\\".to_string())
        } else if clean.starts_with(&self.root_prefix) {
            let sub = &clean[self.root_prefix.len()..];
            if sub.starts_with('/') {
                let sub_clean = sub.trim_start_matches('/');
                Some(format!("\\{}", sub_clean.replace('/', "\\")))
            } else {
                None
            }
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_root_path_mapping_with_prefix() {
        let mapper = PathMapper::new("/users/alice");
        assert_eq!(mapper.to_soracom_path("\\"), "users/alice");
        assert_eq!(mapper.to_soracom_path("\\report.csv"), "users/alice/report.csv");
        assert_eq!(mapper.to_soracom_path("\\data\\sample.txt"), "users/alice/data/sample.txt");

        assert_eq!(mapper.to_virtual_path("users/alice"), Some("\\".to_string()));
        assert_eq!(mapper.to_virtual_path("users/alice/report.csv"), Some("\\report.csv".to_string()));
        assert_eq!(mapper.to_virtual_path("users/alice/data/sample.txt"), Some("\\data\\sample.txt".to_string()));
        assert_eq!(mapper.to_virtual_path("users/bob/other.txt"), None);
    }

    #[test]
    fn test_root_path_mapping_empty_prefix() {
        let mapper = PathMapper::new("/");
        assert_eq!(mapper.to_soracom_path("\\"), "");
        assert_eq!(mapper.to_soracom_path("\\file.txt"), "file.txt");
        assert_eq!(mapper.to_virtual_path("file.txt"), Some("\\file.txt".to_string()));
    }
}
