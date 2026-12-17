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
// свой прокси человека (если задан): трафик идёт через него, а не напрямую
static UPSTREAM: OnceLock<reqwest::Url> = OnceLock::new();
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
pub fn start(upstream: &str) {
    if let Ok(url) = reqwest::Url::parse(upstream.trim()) {
        if url.host_str().is_some() {
            let _ = UPSTREAM.set(url);
        }
    }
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

// делит ClientHello на две TLS-записи у середины имени сайта; None, если это не целый ClientHello
fn split_hello(chunk: &[u8], host: &str) -> Option<(Vec<u8>, Vec<u8>)> {
    if chunk.len() < 16 || chunk[0] != 0x16 {
        return None;
    }
    let len = u16::from_be_bytes([chunk[3], chunk[4]]) as usize;
    if 5 + len != chunk.len() {
        return None;
    }
    let name = host.as_bytes();
    let at = chunk[5..]
        .windows(name.len().max(1))
        .position(|w| w == name)
        .map(|i| i + name.len() / 2)
        .filter(|p| *p > 0 && *p < len)
        .unwrap_or(1);
    let record = |part: &[u8]| {
        let mut r = vec![0x16, chunk[1], chunk[2]];
        r.extend_from_slice(&(part.len() as u16).to_be_bytes());
        r.extend_from_slice(part);
        r
    };
    Some((record(&chunk[5..5 + at]), record(&chunk[5 + at..])))
}

fn b64(data: &[u8]) -> String {
    const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16
            | (*c.get(1).unwrap_or(&0) as u32) << 8
            | *c.get(2).unwrap_or(&0) as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if c.len() > 1 {
            T[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if c.len() > 2 {
            T[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

// соединение с сайтом через свой прокси человека (HTTP CONNECT или SOCKS5)
fn via_upstream(up: &reqwest::Url, host: &str, port: u16) -> std::io::Result<TcpStream> {
    use std::io::{Error, ErrorKind};
    let bad = |m: &str| Error::new(ErrorKind::Other, m.to_string());
    let uhost = up.host_str().unwrap_or("");
    let socks = up.scheme().starts_with("socks");
    let uport = up.port().unwrap_or(if socks { 1080 } else { 8080 });
    let addr = (uhost, uport)
        .to_socket_addrs()?
        .next()
        .ok_or_else(|| bad("адрес прокси не найден"))?;
    let mut s = TcpStream::connect_timeout(&addr, Duration::from_secs(10))?;
    s.set_read_timeout(Some(Duration::from_secs(15)))?;
    let (user, pass) = (up.username(), up.password().unwrap_or(""));
    if socks {
        let auth = !user.is_empty();
        s.write_all(if auth { &[5, 2, 0, 2] } else { &[5, 1, 0] })?;
        let mut r = [0u8; 2];
        s.read_exact(&mut r)?;
        if r[1] == 2 {
            let mut m = vec![1, user.len() as u8];
            m.extend_from_slice(user.as_bytes());
            m.push(pass.len() as u8);
            m.extend_from_slice(pass.as_bytes());
            s.write_all(&m)?;
            s.read_exact(&mut r)?;
            if r[1] != 0 {
                return Err(bad("прокси не принял логин и пароль"));
            }
        } else if r[1] != 0 {
            return Err(bad("прокси не подошёл по способу входа"));
        }
        let mut m = vec![5, 1, 0, 3, host.len() as u8];
        m.extend_from_slice(host.as_bytes());
        m.extend_from_slice(&port.to_be_bytes());
        s.write_all(&m)?;
        let mut h = [0u8; 4];
        s.read_exact(&mut h)?;
        if h[1] != 0 {
            return Err(bad("прокси не смог открыть соединение"));
        }
        let rest = match h[3] {
            1 => 6,
            4 => 18,
            _ => {
                let mut l = [0u8; 1];
                s.read_exact(&mut l)?;
                l[0] as usize + 2
            }
        };
        let mut skip = vec![0u8; rest];
        s.read_exact(&mut skip)?;
    } else {
        let mut req = format!("CONNECT {host}:{port} HTTP/1.1\r\nHost: {host}:{port}\r\n");
        if !user.is_empty() {
            req += &format!(
                "Proxy-Authorization: Basic {}\r\n",
                b64(format!("{user}:{pass}").as_bytes())
            );
        }
        req += "\r\n";
        s.write_all(req.as_bytes())?;
        let mut head = Vec::new();
        let mut b = [0u8; 1];
        while !head.ends_with(b"\r\n\r\n") && head.len() < 8192 {
            if s.read(&mut b)? == 0 {
                break;
            }
            head.push(b[0]);
        }
        let line = String::from_utf8_lossy(&head);
        if !line
            .split_whitespace()
            .nth(1)
            .map(|c| c == "200")
            .unwrap_or(false)
        {
            return Err(bad("прокси отказал в соединении"));
        }
    }
    s.set_read_timeout(None)?;
    Ok(s)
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
    let upstream = UPSTREAM.get();
    if let Some(up) = upstream {
        match via_upstream(up, host, port) {
            Ok(s) => server = Some(s),
            Err(e) => log(&format!("{host}:{port} через свой прокси: {e}")),
        }
    }
    for ip in if upstream.is_some() {
        Vec::new()
    } else {
        resolve(host)
    } {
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
    // 1) ClientHello режется на две TLS-записи посреди имени сайта (по стандарту так можно),
    // 2) каждая уходит отдельным TCP-пакетом: фильтр по имени сайта не видит имя целиком
    let hello = if upstream.is_some() {
        None
    } else {
        split_hello(&first, host)
    };
    match &hello {
        Some((one, _)) => log(&format!("{host}:{port} split at {}", one.len())),
        None => log(&format!("{host}:{port} plain")),
    }
    if let Some((one, two)) = hello {
        server.write_all(&one)?;
        server.flush()?;
        thread::sleep(Duration::from_millis(20));
        server.write_all(&two)?;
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

fn short(e: &dyn std::error::Error) -> String {
    let mut last = e.to_string();
    let mut cur = e.source();
    while let Some(s) = cur {
        last = s.to_string();
        cur = s.source();
    }
    last.chars().take(90).collect()
}

fn row(ok: bool, what: &str, detail: String) -> String {
    format!("{}  {what}: {detail}", if ok { "OK " } else { "НЕТ" })
}

// проверка соединения шаг за шагом: показывает, на чём именно всё ломается
pub fn diagnose() -> String {
    let host = "w.soundcloud.com";
    let mut out = Vec::new();
    out.push(format!(
        "Режим: {}",
        if UPSTREAM.get().is_some() {
            "свой прокси"
        } else if port().is_some() {
            "встроенный обход"
        } else {
            "напрямую (обход выключен)"
        }
    ));

    let t = Instant::now();
    let sys: Vec<IpAddr> = (host, 443)
        .to_socket_addrs()
        .map(|a| a.map(|s| s.ip()).collect())
        .unwrap_or_default();
    out.push(row(
        !sys.is_empty(),
        "DNS системы",
        sys.first()
            .map(|i| i.to_string())
            .unwrap_or("не ответил".into()),
    ));

    let secure = doh(host);
    out.push(row(
        !secure.is_empty(),
        "Защищённый DNS (1.1.1.1)",
        secure
            .first()
            .map(|i| i.to_string())
            .unwrap_or("не ответил".into()),
    ));
    let _ = t;

    if let Some(ip) = secure.first().or(sys.first()) {
        let t = Instant::now();
        let r = TcpStream::connect_timeout(&SocketAddr::new(*ip, 443), Duration::from_secs(6));
        out.push(row(
            r.is_ok(),
            &format!("Порт 443 на {ip}"),
            match &r {
                Ok(_) => format!("открыт за {} мс", t.elapsed().as_millis()),
                Err(e) => short(e),
            },
        ));
    }

    if let Some(up) = UPSTREAM.get() {
        let r = via_upstream(up, host, 443);
        out.push(row(
            r.is_ok(),
            "Твой прокси до SoundCloud",
            match &r {
                Ok(_) => "соединение открыто".into(),
                Err(e) => short(e),
            },
        ));
    }

    let url = format!("https://{host}/player/api.js");
    let mut test = |name: &str, proxy: Option<String>| {
        let mut b = reqwest::blocking::Client::builder().timeout(Duration::from_secs(12));
        b = match proxy {
            Some(p) => match reqwest::Proxy::all(p) {
                Ok(p) => b.no_proxy().proxy(p),
                Err(_) => b.no_proxy(),
            },
            None => b.no_proxy(),
        };
        let t = Instant::now();
        let r = b.build().and_then(|c| c.get(&url).send());
        out.push(match r {
            Ok(resp) => row(
                resp.status().is_success(),
                name,
                format!(
                    "ответ {} за {} мс",
                    resp.status().as_u16(),
                    t.elapsed().as_millis()
                ),
            ),
            Err(e) => row(false, name, short(&e)),
        });
    };
    test("Страница плеера напрямую", None);
    if let Some(p) = port() {
        test(
            "Страница плеера через прокси программы",
            Some(format!("http://127.0.0.1:{p}")),
        );
    }
    out.join("\n")
}
