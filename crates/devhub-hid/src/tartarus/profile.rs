//! Device HUB が管理する Tartarus V2 のローカル設定。
//! 初回は変換オフ。ファイルの欠損と破損を区別し、保存時は検証済みの内容だけを
//! 同じディレクトリの一時ファイルから置換する。

use super::keymap;
use devhub_core::{HubError, HubResult, KeyAction};
use serde_json::{json, Value};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const VERSION: u64 = 1;

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Profile {
    pub(super) enabled: bool,
    pub(super) map: Vec<KeyAction>,
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            enabled: false,
            map: keymap::defaults(),
        }
    }
}

pub(super) fn path() -> HubResult<PathBuf> {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join("DeviceHub").join("tartarus-v2.json"))
        .ok_or_else(|| HubError::Io("Tartarus V2 の設定先 APPDATA を特定できません".into()))
}

fn invalid(e: serde_json::Error) -> HubError {
    HubError::Invalid(format!("Tartarus V2 の設定ファイルが不正です ({e})"))
}

impl Profile {
    pub(super) fn load(path: &Path) -> HubResult<Self> {
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => {
                return Err(HubError::Io(format!(
                    "{} を読み込めません ({e})",
                    path.display()
                )))
            }
        };
        let mut data: Value = serde_json::from_slice(&bytes).map_err(invalid)?;
        if data["version"].as_u64() != Some(VERSION) {
            return Err(HubError::Invalid(
                "Tartarus V2 の設定バージョンが不正です".into(),
            ));
        }
        let enabled = data["enabled"]
            .as_bool()
            .ok_or_else(|| HubError::Invalid("Tartarus V2 の有効・無効の指定が不正です".into()))?;
        let map: Vec<KeyAction> = serde_json::from_value(data["keymap"].take()).map_err(invalid)?;
        keymap::validate(&map)?;
        Ok(Self { enabled, map })
    }

    pub(super) fn save(&self, path: &Path) -> HubResult<()> {
        keymap::validate(&self.map)?;
        let data = json!({
            "version": VERSION,
            "enabled": self.enabled,
            "keymap": self.map,
        });
        let bytes = serde_json::to_vec_pretty(&data).map_err(invalid)?;
        write_atomic(path, &bytes)
            .map_err(|e| HubError::Io(format!("{} に保存できません ({e})", path.display())))
    }
}

fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let dir = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    fs::create_dir_all(dir)?;
    let (tmp, mut file) = loop {
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp = dir.join(format!(".tartarus-v2.{}.{n}.tmp", std::process::id()));
        match fs::File::create_new(&tmp) {
            Ok(file) => break (tmp, file),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    };
    let result = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    let result = result.and_then(|()| fs::rename(&tmp, path));
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestDir(PathBuf);

    impl TestDir {
        fn new() -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let id = NEXT.fetch_add(1, Ordering::Relaxed);
            let dir =
                std::env::temp_dir().join(format!("devhub-tartarus-{}-{id}", std::process::id()));
            fs::create_dir(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn missing_is_disabled_and_replacements_roundtrip() {
        let dir = TestDir::new();
        let path = dir.0.join("DeviceHub").join("tartarus-v2.json");
        let mut profile = Profile::load(&path).unwrap();
        assert!(!profile.enabled);
        assert_eq!(profile.map, keymap::defaults());
        assert!(!path.exists());
        profile.save(&path).unwrap();
        profile.enabled = true;
        profile.map[0] = KeyAction::None;
        profile.map[1] = KeyAction::Transparent;
        profile.map[2] = KeyAction::Code(0xe4);
        profile.save(&path).unwrap();
        assert_eq!(Profile::load(&path).unwrap(), profile);
        let file: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(
            file,
            json!({"version":1, "enabled":true, "keymap":profile.map})
        );
        assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
    }

    #[test]
    fn corrupt_incomplete_and_unsupported_files_are_rejected() {
        let dir = TestDir::new();
        let path = dir.0.join("map.json");
        let map = keymap::defaults();
        let mut bad = map.clone();
        bad[0] = KeyAction::Code(0x10004);
        for input in [
            "{".into(),
            json!({"version": 2, "enabled":true, "keymap":map}).to_string(),
            json!({"version": 1, "enabled":"true", "keymap":map}).to_string(),
            json!({"version": 1, "enabled":true}).to_string(),
            json!({"version": 1, "enabled":true, "keymap":[]}).to_string(),
            json!({"version": 1, "enabled":false, "keymap":bad}).to_string(),
        ] {
            fs::write(&path, &input).unwrap();
            assert!(matches!(Profile::load(&path), Err(HubError::Invalid(_))));
            assert_eq!(fs::read_to_string(&path).unwrap(), input);
        }
    }

    #[test]
    fn failed_save_preserves_previous_file_and_cleans_up() {
        let dir = TestDir::new();
        let path = dir.0.join("map.json");
        let mut profile = Profile::default();
        profile.save(&path).unwrap();
        profile.map.pop();
        assert!(matches!(profile.save(&path), Err(HubError::Invalid(_))));
        assert_eq!(Profile::load(&path).unwrap(), Profile::default());
        let occupied = dir.0.join("occupied.json");
        fs::create_dir(&occupied).unwrap();
        assert!(matches!(
            Profile::default().save(&occupied),
            Err(HubError::Io(_))
        ));
        assert!(occupied.is_dir());
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 2);
    }
}
