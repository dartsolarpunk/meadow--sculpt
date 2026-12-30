//! The user's Anthropic API key: kept in one file on this device, readable
//! only by the user (mode 0600 on Unix; on Android the app's private
//! storage), never in the settings file, never in logs.
//!
//! [`ApiKey`] has no `Display` and its `Debug` shows only the last four
//! characters, so a stray `{:?}` or log line can't leak it.

use std::path::{Path, PathBuf};

/// An Anthropic Console API key (`sk-ant-…`).
#[derive(Clone, PartialEq, Eq)]
pub struct ApiKey(String);

impl ApiKey {
    /// Check the shape of a pasted key. Whitespace around it is dropped.
    pub fn new(raw: &str) -> Result<ApiKey, &'static str> {
        let key = raw.trim();
        if key.is_empty() {
            return Err("Paste an API key first.");
        }
        if !key.starts_with("sk-ant-") {
            return Err("That doesn't look like an Anthropic API key (they start with sk-ant-).");
        }
        if key.len() < 20 || key.len() > 512 || !key.bytes().all(|b| b.is_ascii_graphic()) {
            return Err("That key has the wrong length or contains spaces.");
        }
        Ok(ApiKey(key.to_owned()))
    }

    /// `sk-ant-…abcd`, for the settings window.
    pub fn masked(&self) -> String {
        let tail: String = self.0.chars().rev().take(4).collect::<Vec<_>>().into_iter().rev().collect();
        format!("sk-ant-…{tail}")
    }

    /// The key itself, for the request header only.
    pub(crate) fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for ApiKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ApiKey({})", self.masked())
    }
}

/// Where the key lives.
#[derive(Debug, Clone)]
pub struct KeyStore {
    path: PathBuf,
}

pub const FILE_NAME: &str = "claude_api_key";

impl KeyStore {
    /// The key file in `dir` (the app's settings folder).
    pub fn in_dir(dir: &Path) -> KeyStore {
        KeyStore { path: dir.join(FILE_NAME) }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The saved key, or `None` when there is none (or it is unreadable or
    /// malformed: the user can paste it again).
    pub fn load(&self) -> Option<ApiKey> {
        let text = std::fs::read_to_string(&self.path).ok()?;
        ApiKey::new(&text).ok()
    }

    /// Save atomically (temp file, then rename), readable by the user only.
    pub fn save(&self, key: &ApiKey) -> std::io::Result<()> {
        let dir = self.path.parent().ok_or_else(|| std::io::Error::other("key path has no folder"))?;
        std::fs::create_dir_all(dir)?;
        let tmp = self.path.with_extension("tmp");
        {
            use std::io::Write;
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create(true).truncate(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut file = options.open(&tmp)?;
            file.write_all(key.expose().as_bytes())?;
            file.sync_all()?;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
        }
        std::fs::rename(&tmp, &self.path)
    }

    /// Forget the key (overwrite, then delete the file).
    pub fn clear(&self) -> std::io::Result<()> {
        if let Ok(meta) = std::fs::metadata(&self.path) {
            let _ = std::fs::write(&self.path, vec![0u8; meta.len() as usize]);
            std::fs::remove_file(&self.path)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("oxy-claude-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn keys_are_checked_and_never_printed_whole() {
        assert!(ApiKey::new("").is_err());
        assert!(ApiKey::new("hello").is_err());
        assert!(ApiKey::new("sk-ant-abc def ghi jkl mno").is_err());
        let key = ApiKey::new("  sk-ant-api03-SECRETSECRET-wxyz\n").unwrap();
        assert_eq!(key.masked(), "sk-ant-…wxyz");
        let shown = format!("{key:?}");
        assert!(!shown.contains("SECRET"), "{shown}");
    }

    #[test]
    fn save_load_and_clear_round_trip_with_private_permissions() {
        let dir = temp_dir("store");
        let store = KeyStore::in_dir(&dir);
        assert!(store.load().is_none());
        let key = ApiKey::new("sk-ant-api03-roundtrip-1234").unwrap();
        store.save(&key).unwrap();
        assert_eq!(store.load(), Some(key));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(store.path()).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        store.clear().unwrap();
        assert!(store.load().is_none() && !store.path().exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
