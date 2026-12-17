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

fn read() -> Value {
    dir()
        .and_then(|d| std::fs::read_to_string(d.join("settings.json")).ok())
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_else(|| json!({}))
}

fn update(key: &str, value: Value) {
    let Some(dir) = dir() else {
        return;
    };
    let mut all = read();
    all[key] = value;
    let _ = std::fs::create_dir_all(&dir);
    let _ = std::fs::write(dir.join("settings.json"), all.to_string());
}

pub fn save_theme(theme: i32) {
    update("theme", json!(theme));
}

// обход блокировки включён, пока человек сам не выключил
pub fn load_bypass() -> bool {
    read()["bypass"].as_bool().unwrap_or(true)
}

// свой прокси (необязательно): socks5://логин:пароль@адрес:порт или http://адрес:порт
pub fn load_proxy() -> String {
    read()["proxy"].as_str().unwrap_or("").to_string()
}

pub fn save_proxy(value: &str) {
    update("proxy", json!(value.trim()));
}

pub fn save_bypass(on: bool) {
    update("bypass", json!(on));
}

// ключи больше не нужны: стираем старый конфиг с секретом и временные файлы потоков
pub fn forget_keys() {
    if let Some(dir) = dir() {
        let _ = std::fs::remove_file(dir.join("config.json"));
    }
    let _ = std::fs::remove_dir_all(std::env::temp_dir().join("sc-client"));
}
