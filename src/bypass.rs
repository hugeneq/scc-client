// Обход блокировки без VPN: маленький прокси на этом же компьютере.
// Имена сайтов он узнаёт через DNS-over-HTTPS (провайдер не может подменить ответ),
// а первый пакет TLS-соединения режет надвое, чтобы фильтр по имени сайта его не опознал.
// Весь трафик плеера (WebView2 и запросы приложения) идёт через него. Работает не у всех провайдеров.
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{IpAddr, Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;

static PORT: OnceLock<u16> = OnceLock::new();
static CACHE: Mutex<Option<HashMap<String, (Instant, Vec<IpAddr>)>>> = Mutex::new(None);

pub fn port() -> Option<u16> {
    PORT.get().copied()
}

fn log(line: &str) {
    if let Some(path) = std::env::var_os("SC_BYPASS_LOG") {
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
        {
            let _ = writeln!(f, "{line}");
        }
    }
}

// запускает прокси и направляет в него запросы самого приложения; WebView2 берёт порт из port()
pub fn start() {
    let Ok(listener) = TcpListener::bind("127.0.0.1:0") else {
        return;
    };
    let Ok(addr) = listener.local_addr() else {
        return;
    };
    let _ = PORT.set(addr.port());
    std::env::set_var("HTTPS_PROXY", format!("http://127.0.0.1:{}", addr.port()));
    std::env::set_var("NO_PROXY", "localhost,127.0.0.1");
    log(&format!("proxy on {addr}"));
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            thread::spawn(move || {
                if let Err(e) = handle(stream) {
                    log(&format!("connection ended: {e}"));
                }
            });
        }
    });
}

fn doh(host: &str) -> Vec<IpAddr> {
    static CLIENT: OnceLock<Option<reqwest::blocking::Client>> = OnceLock::new();
    let client = CLIENT.get_or_init(|| {
        reqwest::blocking::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(5))
            .build()
            .ok()
    });
    let Some(client) = client else {
        return Vec::new();
    };
    // адреса серверов DoH записаны цифрами: их имена не нужно искать
    for base in [
        "https://1.1.1.1/dns-query",
        "https://8.8.8.8/resolve",
        "https://9.9.9.9:5053/dns-query",
    ] {
        let Ok(response) = client
            .get(base)
            .query(&[("name", host), ("type", "A")])
            .header("accept", "application/dns-json")
            .send()
        else {
            continue;
        };
        let Ok(json) = response.json::<Value>() else {
            continue;
        };
        let ips: Vec<IpAddr> = json["Answer"]
            .as_array()
            .map(|list| {
                list.iter()
                    .filter(|a| a["type"].as_i64() == Some(1))
                    .filter_map(|a| a["data"].as_str()?.parse().ok())
                    .collect()
            })
            .unwrap_or_default();
        if !ips.is_empty() {
            return ips;
        }
    }
    Vec::new()
}

fn resolve(host: &str) -> Vec<IpAddr> {
    if let Ok(ip) = host.parse::<IpAddr>() {
        return vec![ip];
    }
    if let Some(map) = CACHE.lock().unwrap().as_ref() {
        if let Some((at, ips)) = map.get(host) {
            if at.elapsed() < Duration::from_secs(300) {
                return ips.clone();
            }
        }
    }
    let mut ips = doh(host);
    if ips.is_empty() {
        ips = (host, 443)
            .to_socket_addrs()
            .map(|a| a.map(|s| s.ip()).collect())
            .unwrap_or_default();
    }
    if !ips.is_empty() {
        CACHE
            .lock()
            .unwrap()
            .get_or_insert_with(HashMap::new)
            .insert(host.to_string(), (Instant::now(), ips.clone()));
    }
    ips
}

// где резать первый пакет: посередине имени сайта, иначе после первого байта
fn split_at(chunk: &[u8], host: &str) -> usize {
    if chunk.len() < 8 || chunk[0] != 0x16 {
        return 0;
    }
    let name = host.as_bytes();
    if name.len() >= 4 {
        if let Some(i) = chunk.windows(name.len()).position(|w| w == name) {
            return i + name.len() / 2;
        }
    }
    1
}

fn handle(mut client: TcpStream) -> std::io::Result<()> {
    client.set_read_timeout(Some(Duration::from_secs(15)))?;
    let mut head = Vec::new();
    let mut buf = [0u8; 2048];
    let end = loop {
        let n = client.read(&mut buf)?;
        if n == 0 {
            return Ok(());
        }
        head.extend_from_slice(&buf[..n]);
        if let Some(i) = head.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
        if head.len() > 16384 {
            return Ok(());
        }
    };
    let text = String::from_utf8_lossy(&head[..end]).to_string();
    let mut parts = text.lines().next().unwrap_or("").split_whitespace();
    let (method, target) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    if method != "CONNECT" {
        client.write_all(b"HTTP/1.1 501 Not Implemented\r\n\r\n")?;
        return Ok(());
    }
    let (host, port) = match target.rsplit_once(':') {
        Some((h, p)) => (
            h.trim_matches(|c| c == '[' || c == ']'),
            p.parse().unwrap_or(443),
        ),
        None => (target, 443u16),
    };
    let mut server = None;
    for ip in resolve(host) {
        if let Ok(s) =
            TcpStream::connect_timeout(&SocketAddr::new(ip, port), Duration::from_secs(8))
        {
            server = Some(s);
            break;
        }
    }
    let Some(mut server) = server else {
        log(&format!("{host}:{port} unreachable"));
        client.write_all(b"HTTP/1.1 502 Bad Gateway\r\n\r\n")?;
        return Ok(());
    };
    server.set_nodelay(true)?;
    client.set_nodelay(true)?;
    client.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")?;

    let mut first = head[end..].to_vec();
    if first.is_empty() {
        let n = client.read(&mut buf)?;
        if n == 0 {
            return Ok(());
        }
        first.extend_from_slice(&buf[..n]);
    }
    client.set_read_timeout(None)?;
    let cut = split_at(&first, host);
    log(&format!("{host}:{port} split at {cut}"));
    if cut > 0 && cut < first.len() {
        server.write_all(&first[..cut])?;
        server.flush()?;
        thread::sleep(Duration::from_millis(20));
        server.write_all(&first[cut..])?;
    } else {
        server.write_all(&first)?;
    }

    let mut down_from = server.try_clone()?;
    let mut down_to = client.try_clone()?;
    let down = thread::spawn(move || {
        let _ = std::io::copy(&mut down_from, &mut down_to);
        let _ = down_to.shutdown(Shutdown::Both);
    });
    let _ = std::io::copy(&mut client, &mut server);
    let _ = server.shutdown(Shutdown::Both);
    let _ = down.join();
    Ok(())
}
