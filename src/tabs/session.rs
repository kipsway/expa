use crate::storage::LocalStorage;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io;

/// Сериализуемое состояние одной вкладки для сохранения между перезапусками
/// (в том числе при перезапуске окружения WebView2 после смены режима Omoikane).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedTab {
    pub url: String,
    pub title: String,
    pub sleeping: bool,
    pub muted: bool,
}

/// Снимок открытой сессии вкладок.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SessionSnapshot {
    pub tabs: Vec<SavedTab>,
    pub active_index: Option<usize>,
}

const SESSION_FILE: &str = "session.json";

pub fn load_session(storage: &LocalStorage) -> SessionSnapshot {
    let path = storage.data_dir().join(SESSION_FILE);
    fs::read_to_string(&path)
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

pub fn save_session(storage: &LocalStorage, snapshot: &SessionSnapshot) -> io::Result<()> {
    let path = storage.data_dir().join(SESSION_FILE);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp_path = path.with_extension("json.tmp");
    let data = serde_json::to_vec_pretty(snapshot)
        .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
    fs::write(&tmp_path, data)?;
    if path.exists() {
        let _ = fs::remove_file(&path);
    }
    fs::rename(&tmp_path, path)
}
