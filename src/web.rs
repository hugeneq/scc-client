// Сеть без ключей: открытый oEmbed SoundCloud, обложки и разворот коротких ссылок
use reqwest::blocking::Client;
use reqwest::Url;
use serde_json::Value;

fn net(e: reqwest::Error) -> String {
    format!(
        "Сеть: {}. Если SoundCloud заблокирован, включи VPN",
        e.without_url()
    )
}

pub struct Embed {
    pub title: String,
    pub author: String,
    pub art: String,
}

#[derive(Clone)]
pub struct Web {
    http: Client,
}

impl Web {
    pub fn new() -> Web {
        let http = Client::builder()
            .user_agent("sc-client/0.3")
            .build()
            .expect("не удалось создать HTTP-клиент");
        Web { http }
    }

    pub fn cover(&self, url: &str, big: bool) -> Result<Vec<u8>, String> {
        let url = if big {
            url.replace("-large.", "-t300x300.")
        } else {
            url.to_string()
        };
        let url = Url::parse(&url).map_err(|e| format!("Кривая ссылка: {e}"))?;
        let res = self
            .http
            .get(url)
            .send()
            .map_err(net)?
            .error_for_status()
            .map_err(net)?;
        Ok(res.bytes().map_err(net)?.to_vec())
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
        link.split(['?', '#'])
            .next()
            .unwrap_or_default()
            .to_string()
    }

    // открытый oEmbed: название, автор и обложка без всяких ключей
    pub fn oembed(&self, link: &str) -> Option<Embed> {
        let mut url = Url::parse("https://soundcloud.com/oembed").ok()?;
        url.query_pairs_mut()
            .append_pair("format", "json")
            .append_pair("url", link);
        let response = self.http.get(url).send().ok()?.error_for_status().ok()?;
        let v: Value = response.json().ok()?;
        let author = v["author_name"].as_str().unwrap_or("").to_string();
        let title = v["title"].as_str()?;
        let title = title
            .strip_suffix(&format!(" by {author}"))
            .unwrap_or(title)
            .to_string();
        let art = v["thumbnail_url"].as_str().unwrap_or("").to_string();
        Some(Embed { title, author, art })
    }
}
