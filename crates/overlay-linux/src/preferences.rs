//! Preferences in `$XDG_CONFIG_HOME/media-overlay/preferences.json`, a flat map of booleans.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use overlay_core::PreferenceStore;

pub struct FilePreferences {
    path: PathBuf,
    values: RefCell<BTreeMap<String, bool>>,
}

impl FilePreferences {
    /// The file for this process's environment.
    pub fn new() -> FilePreferences {
        let env: HashMap<String, String> = std::env::vars().collect();
        FilePreferences::at(FilePreferences::path_in(&env))
    }

    pub fn path_in(env: &HashMap<String, String>) -> PathBuf {
        let base = match env.get("XDG_CONFIG_HOME").filter(|s| !s.is_empty()) {
            Some(x) => PathBuf::from(x),
            None => PathBuf::from(env.get("HOME").cloned().unwrap_or_else(|| std::env::temp_dir().display().to_string())).join(".config"),
        };
        base.join("media-overlay/preferences.json")
    }

    pub fn at(path: PathBuf) -> FilePreferences {
        let values = std::fs::read(&path).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default();
        FilePreferences { path, values: RefCell::new(values) }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn save(&self) {
        if let Some(dir) = self.path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let Ok(json) = serde_json::to_vec(&*self.values.borrow()) else { return };
        // Write beside the file and rename, so a crash never leaves half a file.
        let tmp = self.path.with_extension("json.tmp");
        if std::fs::write(&tmp, json).is_ok() {
            let _ = std::fs::rename(&tmp, &self.path);
        }
    }
}

impl Default for FilePreferences {
    fn default() -> Self {
        FilePreferences::new()
    }
}

impl PreferenceStore for FilePreferences {
    fn value(&self, key: &str) -> Option<bool> {
        self.values.borrow().get(key).copied()
    }

    fn set(&self, key: &str, value: Option<bool>) {
        {
            let mut v = self.values.borrow_mut();
            if v.get(key).copied() == value {
                return;
            }
            match value {
                Some(b) => {
                    v.insert(key.to_string(), b);
                }
                None => {
                    v.remove(key);
                }
            }
        }
        self.save();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_file(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("media-overlay-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir.join("media-overlay/preferences.json")
    }

    #[test]
    fn path_follows_xdg_then_home() {
        let env = |pairs: &[(&str, &str)]| pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<HashMap<_, _>>();
        assert_eq!(
            FilePreferences::path_in(&env(&[("XDG_CONFIG_HOME", "/x"), ("HOME", "/h")])),
            PathBuf::from("/x/media-overlay/preferences.json")
        );
        assert_eq!(FilePreferences::path_in(&env(&[("HOME", "/h")])), PathBuf::from("/h/.config/media-overlay/preferences.json"));
    }

    #[test]
    fn values_survive_a_restart() {
        let path = temp_file("restart");
        let p = FilePreferences::at(path.clone());
        assert_eq!(p.value("flag.vinyl"), None);
        p.set("flag.vinyl", Some(false));
        p.set("livesInMenubar", Some(true));
        let again = FilePreferences::at(path.clone());
        assert_eq!(again.value("flag.vinyl"), Some(false));
        assert!(again.bool("livesInMenubar"));
        again.set("flag.vinyl", None);
        assert_eq!(FilePreferences::at(path.clone()).value("flag.vinyl"), None);
        let _ = std::fs::remove_dir_all(path.parent().unwrap().parent().unwrap());
    }

    #[test]
    fn a_broken_file_reads_as_empty() {
        let path = temp_file("broken");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, b"not json").unwrap();
        assert_eq!(FilePreferences::at(path.clone()).value("x"), None);
        let _ = std::fs::remove_dir_all(path.parent().unwrap().parent().unwrap());
    }
}
