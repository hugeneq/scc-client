// Настройки приложения: пока это только тема. Лежат рядом с «недавними» в %APPDATA%\sc-client
use std::path::PathBuf;

use serde_json::{json, Value};

// сколько тем в ui/app.slint (Theme.names)
const THEMES: i64 = 8;

fn dir() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|base| PathBuf::from(base).join("sc-client"))
}

pub fn load_theme() -> i32 {
    let Some(dir) = dir() else {
        return 0;
    };
    let v: Value = std::fs::read_to_string(dir.join("settings.json"))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    v["theme"]
        .as_i64()
        .filter(|theme| (0..THEMES).contains(theme))
        .unwrap_or(0) as i32
}

pub fn save_theme(theme: i32) {
    let Some(dir) = dir() else {
        return;
    };
    let _ = std::fs::create_dir_all(&dir);
    let _ = std::fs::write(
        dir.join("settings.json"),
        json!({ "theme": theme }).to_string(),
    );
}

// ключи больше не нужны: стираем старый конфиг с секретом и временные файлы потоков
pub fn forget_keys() {
    if let Some(dir) = dir() {
        let _ = std::fs::remove_file(dir.join("config.json"));
    }
    let _ = std::fs::remove_dir_all(std::env::temp_dir().join("sc-client"));
}
