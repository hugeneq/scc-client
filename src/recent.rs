// недавние ссылки: хранятся рядом с настройками, на главной показываются карточками
use std::path::PathBuf;

use serde_json::{json, Value};

#[derive(Clone, Default)]
pub struct Item {
    pub url: String,
    pub title: String,
    pub author: String,
    pub art: String,
}

const LIMIT: usize = 8;

fn file() -> PathBuf {
    let base = std::env::var_os("APPDATA").unwrap_or_default();
    PathBuf::from(base).join("sc-client").join("recent.json")
}

pub fn load() -> Vec<Item> {
    let v: Value = std::fs::read_to_string(file())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    let text = |item: &Value, key: &str| item[key].as_str().unwrap_or("").to_string();
    v.as_array()
        .map(|list| {
            list.iter()
                .map(|item| Item {
                    url: text(item, "url"),
                    title: text(item, "title"),
                    author: text(item, "author"),
                    art: text(item, "art"),
                })
                .filter(|item| item.url.starts_with("https://soundcloud.com/"))
                .take(LIMIT)
                .collect()
        })
        .unwrap_or_default()
}

pub fn save(items: &[Item]) {
    let list: Vec<Value> = items
        .iter()
        .map(|i| json!({ "url": i.url, "title": i.title, "author": i.author, "art": i.art }))
        .collect();
    let path = file();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(path, Value::Array(list).to_string());
}

// новая ссылка встаёт первой, повторная не дублируется
pub fn add(items: &mut Vec<Item>, item: Item) {
    items.retain(|old| old.url != item.url);
    items.insert(0, item);
    items.truncate(LIMIT);
}
