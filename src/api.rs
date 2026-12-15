// Официальный API SoundCloud: https://developers.soundcloud.com/docs/api
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use reqwest::blocking::{Client, Response};
use reqwest::Url;
use serde_json::{json, Value};

use crate::{Source, Track};

#[derive(Default)]
struct Config {
    client_id: String,
    client_secret: String,
    profile: String,
    token: String,
    expires: u64,
}

fn config_path() -> PathBuf {
    let base = std::env::var_os("APPDATA").unwrap_or_default();
    PathBuf::from(base).join("sc-client").join("config.json")
}

impl Config {
    fn load() -> Config {
        let v: Value = std::fs::read_to_string(config_path())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        let text = |key: &str| v[key].as_str().unwrap_or("").to_string();
        Config {
            client_id: text("client_id"),
            client_secret: text("client_secret"),
            profile: text("profile"),
            token: text("token"),
            expires: v["expires"].as_u64().unwrap_or(0),
        }
    }

    fn save(&self) -> Result<(), String> {
        let path = config_path();
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(disk)?;
        }
        let v = json!({
            "client_id": self.client_id,
            "client_secret": self.client_secret,
            "profile": self.profile,
            "token": self.token,
            "expires": self.expires,
        });
        std::fs::write(path, v.to_string()).map_err(disk)
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn disk(e: std::io::Error) -> String {
    format!("Диск: {e}")
}

fn net(e: reqwest::Error) -> String {
    format!("Сеть: {}. Если SoundCloud заблокирован, включи VPN", e.without_url())
}

fn bad_url<E: std::fmt::Display>(e: E) -> String {
    format!("Кривая ссылка: {e}")
}

fn check(res: Response) -> Result<Response, String> {
    match res.status().as_u16() {
        200..=299 => Ok(res),
        401 => Err("SoundCloud: неверные ключи или устаревший токен (401)".to_string()),
        403 => Err("SoundCloud отказал (403): нужна активная Artist Pro или трек закрыт".to_string()),
        429 => Err("SoundCloud: слишком много запросов (429), подожди".to_string()),
        code => Err(format!("SoundCloud ответил ошибкой {code}")),
    }
}

pub fn cache_dir() -> PathBuf {
    std::env::temp_dir().join("sc-client")
}

// временные файлы треков не копим: оставляем только тот, что играет
pub fn clean_cache(keep: Option<&Path>) {
    let Ok(entries) = std::fs::read_dir(cache_dir()) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if Some(path.as_path()) != keep {
            let _ = std::fs::remove_file(path);
        }
    }
}

fn items(v: &Value) -> &[Value] {
    v["collection"]
        .as_array()
        .or_else(|| v.as_array())
        .map(|a| a.as_slice())
        .unwrap_or(&[])
}

fn track(t: &Value) -> Option<Track> {
    Some(Track {
        source: Source::Cloud(t["urn"].as_str()?.to_string()),
        title: t["title"].as_str().unwrap_or("Без названия").to_string(),
        artist: t["user"]["username"].as_str().unwrap_or("").to_string(),
        ms: t["duration"].as_u64().unwrap_or(0),
        art: t["artwork_url"]
            .as_str()
            .or_else(|| t["user"]["avatar_url"].as_str())
            .unwrap_or("")
            .to_string(),
        link: t["permalink_url"].as_str().unwrap_or("").to_string(),
    })
}

fn tracks(v: &Value) -> Vec<Track> {
    items(v).iter().filter_map(track).collect()
}

// из HLS-плейлиста достаём ссылки на куски по порядку
fn segments(playlist: &str, base: &Url) -> Result<Vec<Url>, String> {
    let mut out: Vec<Url> = Vec::new();
    for line in playlist.lines().map(str::trim) {
        let uri = if let Some(key) = line.strip_prefix("#EXT-X-KEY:") {
            if !key.contains("METHOD=NONE") {
                return Err("Трек защищён шифрованием, проиграть нельзя".to_string());
            }
            continue;
        } else if let Some(map) = line.strip_prefix("#EXT-X-MAP:") {
            map.split("URI=\"")
                .nth(1)
                .and_then(|s| s.split('"').next())
                .ok_or("Битый плейлист потока")?
        } else if line.is_empty() || line.starts_with('#') {
            continue;
        } else {
            line
        };
        let url = base.join(uri).map_err(bad_url)?;
        // при byte-range один файл указан много раз, качаем его однажды
        if !out.contains(&url) {
            out.push(url);
        }
    }
    if out.is_empty() {
        return Err("Пустой плейлист потока".to_string());
    }
    Ok(out)
}

pub struct Embed {
    pub title: String,
    pub author: String,
    pub art: String,
}

#[derive(Clone)]
pub struct Api {
    http: Client,
    config: Arc<Mutex<Config>>,
}

impl Api {
    pub fn new() -> Api {
        let http = Client::builder()
            .user_agent("sc-client/0.2")
            .build()
            .expect("не удалось создать HTTP-клиент");
        Api {
            http,
            config: Arc::new(Mutex::new(Config::load())),
        }
    }

    pub fn settings(&self) -> (String, String, String) {
        let c = self.config.lock().unwrap();
        (c.client_id.clone(), c.client_secret.clone(), c.profile.clone())
    }

    pub fn save_settings(&self, id: &str, secret: &str, profile: &str) -> Result<(), String> {
        let mut c = self.config.lock().unwrap();
        c.client_id = id.trim().to_string();
        c.client_secret = secret.trim().to_string();
        let p = profile.trim();
        c.profile = if p.is_empty() || p.contains("soundcloud.com") {
            p.to_string()
        } else {
            format!("https://soundcloud.com/{}", p.trim_start_matches('@'))
        };
        c.token.clear();
        c.expires = 0;
        c.save()
    }

    // токен живёт около часа и есть лимит на выдачу, поэтому кэшируем
    fn token(&self) -> Result<String, String> {
        let mut c = self.config.lock().unwrap();
        if !c.token.is_empty() && now() + 60 < c.expires {
            return Ok(c.token.clone());
        }
        if c.client_id.is_empty() || c.client_secret.is_empty() {
            return Err("Впиши Client ID и Client Secret в настройках".to_string());
        }
        let res = self
            .http
            .post("https://secure.soundcloud.com/oauth/token")
            .header("accept", "application/json; charset=utf-8")
            .basic_auth(&c.client_id, Some(&c.client_secret))
            .form(&[("grant_type", "client_credentials")])
            .send()
            .map_err(net)?;
        let v: Value = check(res)?.json().map_err(net)?;
        c.token = v["access_token"]
            .as_str()
            .ok_or("SoundCloud не выдал токен")?
            .to_string();
        c.expires = now() + v["expires_in"].as_u64().unwrap_or(3600);
        c.save()?;
        Ok(c.token.clone())
    }

    fn get(&self, url: Url) -> Result<Response, String> {
        let ours = url.host_str() == Some("api.soundcloud.com");
        let mut request = self.http.get(url);
        // токен отправляем только самому API, на CDN он не нужен
        if ours {
            request = request.header("Authorization", format!("OAuth {}", self.token()?));
        }
        let res = request.send().map_err(net)?;
        if ours && res.status().as_u16() == 401 {
            self.config.lock().unwrap().token.clear();
        }
        check(res)
    }

    fn json(&self, path: &str, query: &[(&str, &str)]) -> Result<Value, String> {
        let mut url = Url::parse(&format!("https://api.soundcloud.com{path}")).map_err(bad_url)?;
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query);
        }
        self.get(url)?.json().map_err(net)
    }

    fn text(&self, url: Url) -> Result<(String, Url), String> {
        let res = self.get(url)?;
        let base = res.url().clone();
        Ok((res.text().map_err(net)?, base))
    }

    pub fn cover(&self, url: &str, big: bool) -> Result<Vec<u8>, String> {
        let url = if big {
            url.replace("-large.", "-t300x300.")
        } else {
            url.to_string()
        };
        let url = Url::parse(&url).map_err(bad_url)?;
        Ok(self.get(url)?.bytes().map_err(net)?.to_vec())
    }

    pub fn search(&self, q: &str) -> Result<Vec<Track>, String> {
        let query = [
            ("q", q),
            ("access", "playable"),
            ("limit", "50"),
            ("linked_partitioning", "true"),
        ];
        Ok(tracks(&self.json("/tracks", &query)?))
    }

    // лайки и плейлисты: только публичные, по ссылке на профиль
    pub fn mine(&self) -> Result<(Vec<Track>, Vec<(String, String)>), String> {
        let profile = self.config.lock().unwrap().profile.clone();
        if profile.is_empty() {
            return Err("Впиши ссылку на свой профиль в настройках".to_string());
        }
        let user = self.json("/resolve", &[("url", profile.as_str())])?;
        let urn = user["urn"].as_str().ok_or("По ссылке профиль не найден")?;
        let likes = self.json(
            &format!("/users/{urn}/likes/tracks"),
            &[("access", "playable"), ("limit", "200"), ("linked_partitioning", "true")],
        )?;
        let lists = self.json(
            &format!("/users/{urn}/playlists"),
            &[("show_tracks", "false"), ("limit", "100"), ("linked_partitioning", "true")],
        )?;
        let playlists = items(&lists)
            .iter()
            .filter_map(|p| {
                let urn = p["urn"].as_str()?.to_string();
                let title = p["title"].as_str().unwrap_or("Без названия").to_string();
                Some((urn, title))
            })
            .collect();
        Ok((tracks(&likes), playlists))
    }

    pub fn playlist(&self, urn: &str) -> Result<Vec<Track>, String> {
        let query = [
            ("access", "playable"),
            ("limit", "200"),
            ("linked_partitioning", "true"),
        ];
        let mut page = self.json(&format!("/playlists/{urn}/tracks"), &query)?;
        let mut out = tracks(&page);
        // длинные плейлисты приходят страницами
        for _ in 0..9 {
            let Some(next) = page["next_href"].as_str() else {
                break;
            };
            let url = Url::parse(next).map_err(bad_url)?;
            page = self.get(url)?.json().map_err(net)?;
            out.extend(tracks(&page));
        }
        Ok(out)
    }

    // ссылка без меток отслеживания; короткую on.soundcloud.com разворачиваем
    pub fn clean_link(&self, link: &str) -> String {
        let link = link.trim();
        let mut link = if link.starts_with("http") {
            link.to_string()
        } else {
            format!("https://{link}")
        };
        if link.contains("on.soundcloud.com/") {
            if let Ok(res) = self.http.get(&link).send() {
                link = res.url().to_string();
            }
        }
        link.split(['?', '#']).next().unwrap_or_default().to_string()
    }

    // открытый oEmbed: название и автор без всяких ключей
    pub fn oembed(&self, link: &str) -> Option<Embed> {
        let mut url = Url::parse("https://soundcloud.com/oembed").ok()?;
        url.query_pairs_mut()
            .append_pair("format", "json")
            .append_pair("url", link);
        let response = self.http.get(url).send().ok()?.error_for_status().ok()?;
        let v: Value = response.json().ok()?;
        let author = v["author_name"].as_str().unwrap_or("").to_string();
        let title = v["title"].as_str()?;
        let title = title.strip_suffix(&format!(" by {author}")).unwrap_or(title).to_string();
        let art = v["thumbnail_url"].as_str().unwrap_or("").to_string();
        Some(Embed { title, author, art })
    }

    // скачивает куски потока в один временный файл; None, если уже выбрали другой трек
    pub fn download(
        &self,
        urn: &str,
        number: u64,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Option<PathBuf>, String> {
        let streams = self.json(&format!("/tracks/{urn}/streams"), &[])?;
        let link = streams["hls_aac_160_url"]
            .as_str()
            .or_else(|| streams["hls_mp3_128_url"].as_str())
            .ok_or("Для этого трека нет полного потока")?;
        let (mut playlist, mut base) = self.text(Url::parse(link).map_err(bad_url)?)?;
        if playlist.contains("#EXT-X-STREAM-INF") {
            let variant = playlist
                .lines()
                .find(|l| !l.is_empty() && !l.starts_with('#'))
                .ok_or("Пустой плейлист потока")?;
            let next = base.join(variant).map_err(bad_url)?;
            (playlist, base) = self.text(next)?;
        }
        let parts = segments(&playlist, &base)?;
        let ext = match parts.last().map(|u| u.path()) {
            Some(p) if p.ends_with(".ts") => "ts",
            Some(p) if p.ends_with(".mp3") => "mp3",
            Some(p) if p.ends_with(".aac") => "aac",
            _ => "m4a",
        };
        std::fs::create_dir_all(cache_dir()).map_err(disk)?;
        let path = cache_dir().join(format!("{number}.{ext}"));
        let mut file = std::fs::File::create(&path).map_err(disk)?;
        for part in parts {
            if cancelled() {
                return Ok(None);
            }
            let bytes = self.get(part)?.bytes().map_err(net)?;
            file.write_all(&bytes).map_err(disk)?;
        }
        Ok(Some(path))
    }
}
