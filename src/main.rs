// В релизной сборке не открываем консоль на Windows
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod api;
mod cover;
mod player;
mod recent;
#[cfg(feature = "snapshot")]
mod snapshot;
mod widget;

use std::collections::HashSet;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;
use slint::{ComponentHandle, Image, Model, ModelRc, SharedString, VecModel, Weak};

slint::include_modules!();

#[derive(Clone)]
enum Source {
    Cloud(String), // urn трека в SoundCloud
    File(PathBuf), // файл из папки "Музыка"
    Widget(usize), // номер в плейлисте виджета
}

#[derive(Clone)]
struct Track {
    source: Source,
    title: String,
    artist: String,
    ms: u64,
    art: String,  // ссылка на обложку, у файлов пусто
    link: String, // страница на SoundCloud
}

impl Track {
    fn id(&self) -> String {
        match &self.source {
            Source::Cloud(urn) => urn.clone(),
            Source::File(path) => path.display().to_string(),
            Source::Widget(index) => format!("widget:{index}"),
        }
    }
}

#[derive(Default)]
struct State {
    shown: Vec<Track>,                // что сейчас в списке
    queue: Vec<Track>,                // что играем по очереди
    pos: usize,                       // место в очереди
    started: bool,                    // выбирали ли уже трек
    current_ms: u64,                  // длина текущего трека
    playlists: Vec<(String, String)>, // (urn, название)
    epoch: u64,                       // номер списка, чтобы не клеить чужие обложки
    covers: Option<Sender<CoverJob>>,
    link: Option<LinkList>, // последняя открытая ссылка
    showing_link: bool,     // на экране именно она
    on_widget: bool,        // играет виджет, а не плеер Windows
    recent: Vec<recent::Item>, // недавние ссылки для главной
    recent_epoch: u64,      // номер показа карточек, чтобы не клеить чужие обложки
}

struct LinkList {
    number: u64,
    url: String,
    kicker: String,
    title: String,
    tracks: Vec<Track>,
    asked: HashSet<usize>, // строки, названия которых уже запрошены
}

// треки, про которые виджет отдал только номер
struct FillJob {
    number: u64,
    items: Vec<(usize, u64)>, // (строка, id трека)
}

struct CoverJob {
    epoch: u64,
    hero: bool, // первая картинка идёт ещё и в шапку
    items: Vec<(usize, String)>, // (строка списка, ссылка)
}

enum Browse {
    Search(String),
    Link(String), // ссылка на плейлист или трек: открыть и сразу играть
    Mine,
    Playlist(String, String),
    Files,
}

// всё, что нужно, чтобы запустить трек из очереди
#[derive(Clone)]
struct Deck {
    state: Arc<Mutex<State>>,
    generation: Arc<AtomicU64>,
    player: Sender<player::Cmd>,
    loads: Sender<(Track, u64)>,
    fills: Sender<FillJob>,
    widget: widget::Widget,
}

impl Deck {
    fn start(&self, app: &App, index: usize) {
        let track = {
            let mut state = self.state.lock().unwrap();
            let Some(track) = state.queue.get(index).cloned() else {
                return;
            };
            state.pos = index;
            state.started = true;
            state.current_ms = track.ms;
            state.on_widget = matches!(track.source, Source::Widget(_));
            track
        };
        let number = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        let _ = self.player.send(player::Cmd::Stop);
        show_now(app, &track);
        match track.source {
            Source::Widget(i) => self.widget.run(&format!("player.play({i})")),
            _ => self.widget.run("player.pause()"),
        }
        // обложка для плеера, а для своих треков и скачивание
        let _ = self.loads.send((track, number));
    }

    // очередь = то, что сейчас на экране
    fn start_from_list(&self, app: &App, index: usize) {
        {
            let mut state = self.state.lock().unwrap();
            state.queue = state.shown.clone();
        }
        self.start(app, index);
    }

    // вставили ссылку: всё остальное замолкает, играет виджет
    fn open_link(&self, app: &App, url: String, title: String, author: String) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        let _ = self.player.send(player::Cmd::Stop);
        {
            let mut state = self.state.lock().unwrap();
            let number = state.link.as_ref().map_or(0, |l| l.number) + 1;
            let kicker = if author.is_empty() {
                "SoundCloud".to_string()
            } else {
                format!("SoundCloud · {author}")
            };
            state.link = Some(LinkList {
                number,
                url: url.clone(),
                kicker,
                title,
                tracks: Vec::new(),
                asked: HashSet::new(),
            });
            state.on_widget = true;
            state.started = false;
            state.queue.clear();
            state.pos = 0;
        }
        app.set_section(1);
        app.set_status("".into());
        app.set_loading(true);
        app.set_now_id("".into());
        app.set_now_title("".into());
        app.set_now_artist("".into());
        app.set_now_link("".into());
        app.set_has_now_cover(false);
        app.set_playing(false);
        app.set_progress(0.0);
        app.set_elapsed("0:00".into());
        app.set_total("0:00".into());
        render_link(app, &self.state);
        if let Err(error) = self.widget.load(app, &url, app.get_volume()) {
            app.set_loading(false);
            app.set_status(error.into());
        }
    }

    // сообщения со страницы виджета
    fn on_message(&self, app: &App, body: &str) {
        let Ok(message) = serde_json::from_str::<Value>(body) else {
            return;
        };
        let ours = self.state.lock().unwrap().on_widget;
        match message["type"].as_str() {
            Some("boot") => self.widget.booted(),
            Some("list") => self.on_list(app, &message["sounds"]),
            Some("now") if ours => self.on_now(app, &message),
            Some("progress") if ours => {
                let pos = message["pos"].as_u64().unwrap_or(0);
                let len = message["len"].as_u64().unwrap_or(0);
                self.state.lock().unwrap().current_ms = len;
                app.set_playing(true);
                app.set_progress(if len > 0 { pos as f32 / len as f32 } else { 0.0 });
                app.set_elapsed(clock(pos).into());
                app.set_total(clock(len).into());
            }
            Some("pause") if ours => app.set_playing(false),
            Some("finish") if ours => {
                app.set_playing(false);
                // сам виджет идёт по порядку; перемешивание и повтор решаем мы
                let last = {
                    let state = self.state.lock().unwrap();
                    state.pos + 1 >= state.queue.len()
                };
                if app.get_shuffle() || (app.get_repeat() && last) {
                    app.invoke_next();
                }
            }
            Some("error") => {
                app.set_loading(false);
                app.set_status(message["text"].as_str().unwrap_or("Ошибка виджета").into());
            }
            _ => {}
        }
    }

    fn on_list(&self, app: &App, sounds: &Value) {
        let Some(sounds) = sounds.as_array() else {
            return;
        };
        let (changed, fill) = {
            let mut state = self.state.lock().unwrap();
            let showing = state.showing_link;
            let Some(link) = state.link.as_mut() else {
                return;
            };
            let tracks: Vec<Track> = sounds
                .iter()
                .enumerate()
                .map(|(i, sound)| widget_track(i, sound, link.tracks.get(i)))
                .collect();
            let changed = tracks.len() != link.tracks.len()
                || tracks.iter().zip(&link.tracks).any(|(a, b)| {
                    (&a.title, &a.artist, a.ms, &a.art) != (&b.title, &b.artist, b.ms, &b.art)
                });
            let mut items = Vec::new();
            for (i, track) in tracks.iter().enumerate() {
                let id = sounds[i]["id"].as_u64().unwrap_or(0);
                if track.title.is_empty() && id > 0 && link.asked.insert(i) {
                    items.push((i, id));
                }
            }
            let number = link.number;
            link.tracks = tracks;
            (changed && showing, FillJob { number, items })
        };
        app.set_loading(false);
        if changed {
            render_link(app, &self.state);
        }
        if !fill.items.is_empty() {
            let _ = self.fills.send(fill);
        }
    }

    // виджет переключил трек (сам или по нашей команде)
    fn on_now(&self, app: &App, message: &Value) {
        let index = message["index"].as_u64().unwrap_or(0) as usize;
        let track = {
            let mut state = self.state.lock().unwrap();
            let Some(link) = state.link.as_mut() else {
                return;
            };
            let track = widget_track(index, &message["sound"], link.tracks.get(index));
            if let Some(slot) = link.tracks.get_mut(index) {
                *slot = track.clone();
            }
            let tracks = link.tracks.clone();
            state.queue = tracks;
            state.pos = index;
            state.started = true;
            state.current_ms = track.ms;
            track
        };
        if app.get_now_id().as_str() != track.id() || app.get_now_title().as_str() != track.title {
            show_now(app, &track);
            let _ = self.loads.send((track, self.generation.load(Ordering::SeqCst)));
        }
        app.set_status("".into());
        app.set_loading(false);
        app.set_playing(true);
    }
}

// какой трек следующий: по порядку, случайный или по кругу
fn next_index(state: &State, shuffle: bool, repeat: bool) -> Option<usize> {
    let len = state.queue.len();
    if shuffle && len > 1 {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.subsec_nanos() as usize);
        let pick = nanos % (len - 1);
        return Some(if pick >= state.pos { pick + 1 } else { pick });
    }
    if state.pos + 1 < len {
        Some(state.pos + 1)
    } else if repeat && len > 0 {
        Some(0)
    } else {
        None
    }
}

// карточки «Недавно слушали» на главной; обложки подтягиваются фоном
fn show_recent(app: &App, api: &api::Api, state: &Arc<Mutex<State>>) {
    let (items, epoch) = {
        let mut state = state.lock().unwrap();
        state.recent_epoch += 1;
        (state.recent.clone(), state.recent_epoch)
    };
    let cards: Vec<Card> = items
        .iter()
        .map(|item| Card {
            title: item.title.as_str().into(),
            sub: item.author.as_str().into(),
            cover: Image::default(),
            has_cover: false,
        })
        .collect();
    app.set_recent(ModelRc::new(VecModel::from(cards)));
    let wanted: Vec<(usize, String)> = items
        .iter()
        .enumerate()
        .filter(|(_, item)| !item.art.is_empty())
        .map(|(index, item)| (index, item.art.clone()))
        .collect();
    if wanted.is_empty() {
        return;
    }
    let (api, ui, state) = (api.clone(), app.as_weak(), state.clone());
    thread::spawn(move || {
        for (index, url) in wanted {
            if state.lock().unwrap().recent_epoch != epoch {
                return;
            }
            let Some(pixels) = api.cover(&url, false).ok().and_then(|b| cover::decode(&b, 232)) else {
                continue;
            };
            let state = state.clone();
            let _ = ui.upgrade_in_event_loop(move |app| {
                if state.lock().unwrap().recent_epoch != epoch {
                    return;
                }
                let cards = app.get_recent();
                if let Some(mut card) = cards.row_data(index) {
                    card.cover = Image::from_rgba8(pixels);
                    card.has_cover = true;
                    cards.set_row_data(index, card);
                }
            });
        }
    });
}

// что виджет знает о треке; пустое берём из того, что узнали раньше
fn widget_track(index: usize, sound: &Value, old: Option<&Track>) -> Track {
    let text = |key: &str, before: Option<&String>| match sound[key].as_str() {
        Some(value) if !value.is_empty() => value.to_string(),
        _ => before.cloned().unwrap_or_default(),
    };
    Track {
        source: Source::Widget(index),
        title: text("title", old.map(|t| &t.title)),
        artist: text("artist", old.map(|t| &t.artist)),
        art: text("art", old.map(|t| &t.art)),
        link: text("url", old.map(|t| &t.link)),
        ms: sound["ms"].as_u64().filter(|ms| *ms > 0).unwrap_or(old.map_or(0, |t| t.ms)),
    }
}

fn shown_title(index: usize, track: &Track) -> String {
    if track.title.is_empty() {
        format!("Трек {}", index + 1)
    } else {
        track.title.clone()
    }
}

fn show_now(app: &App, track: &Track) {
    let id = track.id();
    app.set_now_id(id.as_str().into());
    match app.get_rows().iter().find(|row| row.id.as_str() == id) {
        Some(row) => {
            app.set_now_cover(row.cover);
            app.set_has_now_cover(row.has_cover);
        }
        None => {
            app.set_now_cover(Image::default());
            app.set_has_now_cover(false);
        }
    }
    let index = match track.source {
        Source::Widget(i) => i,
        _ => 0,
    };
    app.set_now_title(shown_title(index, track).into());
    app.set_now_artist(track.artist.as_str().into());
    app.set_now_link(track.link.as_str().into());
    app.set_progress(0.0);
    app.set_elapsed("0:00".into());
    app.set_total(clock(track.ms).into());
    app.set_playing(false);
}

fn render_link(app: &App, state: &Arc<Mutex<State>>) {
    let (kicker, title, url, tracks) = {
        let state = state.lock().unwrap();
        let Some(link) = &state.link else {
            return;
        };
        (link.kicker.clone(), link.title.clone(), link.url.clone(), link.tracks.clone())
    };
    app.set_kicker(kicker.into());
    app.set_heading(title.into());
    set_rows(app, state, tracks);
    app.set_source_link(url.into());
    state.lock().unwrap().showing_link = true;
}

// название, которое узнали отдельно, для одной строки
fn apply_filled(app: &App, state: &Arc<Mutex<State>>, number: u64, index: usize, found: api::Embed) {
    let mut state = state.lock().unwrap();
    let Some(link) = state.link.as_mut().filter(|l| l.number == number) else {
        return;
    };
    let Some(track) = link.tracks.get_mut(index) else {
        return;
    };
    if !track.title.is_empty() {
        return;
    }
    track.title = found.title;
    track.artist = found.author;
    track.art = found.art;
    let track = track.clone();
    let id = track.id();
    if let Some(slot) = state.queue.get_mut(index).filter(|t| t.id() == id) {
        *slot = track.clone();
    }
    if !state.showing_link {
        return;
    }
    if let Some(slot) = state.shown.get_mut(index) {
        *slot = track.clone();
    }
    let rows = app.get_rows();
    if let Some(mut row) = rows.row_data(index) {
        row.title = track.title.as_str().into();
        row.sub = track.artist.as_str().into();
        rows.set_row_data(index, row);
    }
    if let Some(covers) = &state.covers {
        let _ = covers.send(CoverJob {
            epoch: state.epoch,
            hero: index == 0,
            items: vec![(index, track.art)],
        });
    }
}

fn fill_worker(jobs: Receiver<FillJob>, api: api::Api, ui: Weak<App>, state: Arc<Mutex<State>>) {
    for job in jobs {
        let number = job.number;
        for (index, id) in job.items {
            if state.lock().unwrap().link.as_ref().map(|l| l.number) != Some(number) {
                break;
            }
            let Some(found) = api.oembed(&format!("https://api.soundcloud.com/tracks/{id}")) else {
                continue;
            };
            let state = state.clone();
            let _ = ui.upgrade_in_event_loop(move |app| apply_filled(&app, &state, number, index, found));
        }
    }
}

fn open_in_browser(url: &str) {
    if url.starts_with("https://soundcloud.com/") {
        let _ = std::process::Command::new("explorer").arg(url).spawn();
    }
}

fn clock(ms: u64) -> String {
    let seconds = ms / 1000;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

fn status(ui: &Weak<App>, text: impl Into<String>) {
    let text: String = text.into();
    let _ = ui.upgrade_in_event_loop(move |app| app.set_status(text.into()));
}

fn plural(n: usize) -> &'static str {
    match (n % 10, n % 100) {
        (1, h) if h != 11 => "трек",
        (2..=4, h) if !(12..=14).contains(&h) => "трека",
        _ => "треков",
    }
}

fn length(ms: u64) -> String {
    let minutes = ms / 60_000;
    if minutes >= 60 {
        format!("{} ч {} мин", minutes / 60, minutes % 60)
    } else {
        format!("{} мин", minutes.max(1))
    }
}

fn set_rows(app: &App, state: &Arc<Mutex<State>>, tracks: Vec<Track>) {
    let rows: Vec<Row> = tracks
        .iter()
        .enumerate()
        .map(|(i, t)| Row {
            id: t.id().into(),
            title: shown_title(i, t).into(),
            sub: t.artist.as_str().into(),
            time: if t.ms > 0 { clock(t.ms).into() } else { "".into() },
            cover: Image::default(),
            has_cover: false,
        })
        .collect();
    let total: u64 = tracks.iter().map(|t| t.ms).sum();
    let mut meta = format!("{} {}", tracks.len(), plural(tracks.len()));
    // длину показываем, только когда она известна для каждого трека
    if total > 0 && tracks.iter().all(|t| t.ms > 0) {
        meta = format!("{meta} · {}", length(total));
    }
    let items = tracks
        .iter()
        .enumerate()
        .filter(|(_, t)| !t.art.is_empty())
        .map(|(i, t)| (i, t.art.clone()))
        .collect();

    app.set_source_link("".into());
    app.set_hero_cover(Image::default());
    app.set_has_hero_cover(false);
    app.set_tint(slint::Color::from_rgb_u8(0x2a, 0x1f, 0x4d));
    app.set_meta(meta.into());
    app.set_rows(ModelRc::new(VecModel::from(rows)));

    let mut state = state.lock().unwrap();
    state.shown = tracks;
    state.showing_link = false;
    state.epoch += 1;
    let epoch = state.epoch;
    if let Some(covers) = &state.covers {
        let _ = covers.send(CoverJob {
            epoch,
            hero: true,
            items,
        });
    }
}

// поток обложек: сначала большая для шапки, потом по строкам
fn cover_worker(jobs: Receiver<CoverJob>, api: api::Api, ui: Weak<App>, state: Arc<Mutex<State>>) {
    for job in jobs {
        let epoch = job.epoch;
        let stale = || state.lock().unwrap().epoch != epoch;
        if stale() {
            continue;
        }
        if let Some((_, url)) = job.items.first().filter(|_| job.hero) {
            let hero = api.cover(url, true).ok().and_then(|b| cover::decode(&b, 296));
            if let Some(pixels) = hero {
                let state = state.clone();
                let _ = ui.upgrade_in_event_loop(move |app| {
                    if state.lock().unwrap().epoch != epoch {
                        return;
                    }
                    app.set_tint(cover::tint(&pixels));
                    app.set_hero_cover(Image::from_rgba8(pixels));
                    app.set_has_hero_cover(true);
                });
            }
        }
        for (index, url) in &job.items {
            if stale() {
                break;
            }
            let Some(pixels) = api.cover(url, false).ok().and_then(|b| cover::decode(&b, 96)) else {
                continue;
            };
            let (state, index) = (state.clone(), *index);
            let _ = ui.upgrade_in_event_loop(move |app| {
                if state.lock().unwrap().epoch != epoch {
                    return;
                }
                let rows = app.get_rows();
                if let Some(mut row) = rows.row_data(index) {
                    row.cover = Image::from_rgba8(pixels);
                    row.has_cover = true;
                    rows.set_row_data(index, row);
                }
            });
        }
    }
}

fn scan(dir: &Path, depth: u32, out: &mut Vec<Track>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if out.len() >= 1000 {
            return;
        }
        let path = entry.path();
        if path.is_dir() {
            if depth < 3 {
                scan(&path, depth + 1, out);
            }
            continue;
        }
        let audio = path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
            ["mp3", "m4a", "flac", "wav", "wma", "aac"]
                .iter()
                .any(|known| e.eq_ignore_ascii_case(known))
        });
        if audio {
            let title = path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            out.push(Track {
                source: Source::File(path),
                title,
                artist: "Файл на компьютере".to_string(),
                ms: 0,
                art: String::new(),
                link: String::new(),
            });
        }
    }
}

fn local_files() -> Vec<Track> {
    let home = std::env::var_os("USERPROFILE").unwrap_or_default();
    let mut out = Vec::new();
    scan(&PathBuf::from(home).join("Music"), 0, &mut out);
    out
}

// поток для списков: поиск, лайки, плейлисты, файлы
fn browse_worker(
    jobs: Receiver<(u64, Browse)>,
    api: api::Api,
    ui: Weak<App>,
    state: Arc<Mutex<State>>,
    views: Arc<AtomicU64>,
) {
    for (view, job) in jobs {
        // ссылка: узнаём название без ключей и отдаём виджету
        if let Browse::Link(link) = &job {
            let url = api.clean_link(link);
            let (title, author, art) = match api.oembed(&url) {
                Some(found) => (found.title, found.author, found.art),
                None => ("По ссылке".to_string(), String::new(), String::new()),
            };
            if views.load(Ordering::SeqCst) == view {
                let _ = ui.upgrade_in_event_loop(move |app| {
                    app.invoke_link_ready(url.into(), title.into(), author.into(), art.into());
                });
            }
            continue;
        }
        // (надпись над заголовком, заголовок, треки, плейлисты)
        let result = match job {
            Browse::Search(q) => api.search(&q).map(|t| ("Поиск", q, t, None)),
            Browse::Link(_) => continue,
            Browse::Mine => api
                .mine()
                .map(|(t, p)| ("Коллекция", "Мне нравится".to_string(), t, Some(p))),
            Browse::Playlist(urn, title) => api.playlist(&urn).map(|t| ("Плейлист", title, t, None)),
            Browse::Files => Ok(("На этом компьютере", "Моя музыка".to_string(), local_files(), None)),
        };
        // пока грузили, пользователь мог уйти в другой раздел
        if views.load(Ordering::SeqCst) != view {
            continue;
        }
        match result {
            Ok((kicker, heading, tracks, playlists)) => {
                let state = state.clone();
                let _ = ui.upgrade_in_event_loop(move |app| {
                    if let Some(list) = playlists {
                        let names: Vec<SharedString> =
                            list.iter().map(|(_, name)| name.as_str().into()).collect();
                        state.lock().unwrap().playlists = list;
                        app.set_playlists(ModelRc::new(VecModel::from(names)));
                    }
                    app.set_loading(false);
                    app.set_status("".into());
                    app.set_kicker(kicker.into());
                    app.set_heading(heading.into());
                    set_rows(&app, &state, tracks);
                });
            }
            Err(error) => {
                let _ = ui.upgrade_in_event_loop(move |app| {
                    app.set_loading(false);
                    app.set_status(error.into());
                });
            }
        }
    }
}

// поток загрузки треков, чтобы поиск не ждал скачивания
fn load_worker(
    jobs: Receiver<(Track, u64)>,
    api: api::Api,
    ui: Weak<App>,
    generation: Arc<AtomicU64>,
    player: Sender<player::Cmd>,
) {
    for (track, number) in jobs {
        let stale = || generation.load(Ordering::SeqCst) != number;
        if stale() {
            continue;
        }
        if !track.art.is_empty() {
            if let Some(pixels) = api.cover(&track.art, false).ok().and_then(|b| cover::decode(&b, 112)) {
                let generation = generation.clone();
                let _ = ui.upgrade_in_event_loop(move |app| {
                    if generation.load(Ordering::SeqCst) == number {
                        app.set_now_cover(Image::from_rgba8(pixels));
                        app.set_has_now_cover(true);
                    }
                });
            }
        }
        let result = match &track.source {
            Source::Widget(_) => continue,
            Source::File(path) => Ok(Some(path.clone())),
            Source::Cloud(urn) => {
                status(&ui, "Загружаю трек…");
                api.download(urn, number, &stale)
            }
        };
        match result {
            Ok(Some(path)) if !stale() => {
                api::clean_cache(Some(&path));
                let _ = player.send(player::Cmd::Load(path));
                status(&ui, "");
            }
            Ok(_) => {}
            Err(error) => status(&ui, error),
        }
    }
}

fn on_player_event(app: &App, state: &Arc<Mutex<State>>, event: player::Event) {
    match event {
        player::Event::Progress { pos, len, playing } => {
            let known = state.lock().unwrap().current_ms;
            let len = if len > 0 { len } else { known };
            app.set_playing(playing);
            app.set_progress(if len > 0 { pos as f32 / len as f32 } else { 0.0 });
            app.set_elapsed(clock(pos).into());
            app.set_total(clock(len).into());
        }
        player::Event::Ended => app.invoke_next(),
        player::Event::Failed(error) => app.set_status(error.into()),
    }
}

fn main() -> Result<(), slint::PlatformError> {
    let app = App::new()?;
    #[cfg(feature = "snapshot")]
    if let Some(dir) = std::env::var_os("SC_SNAPSHOT_DIR") {
        return snapshot::run(&app, dir.into());
    }
    api::clean_cache(None);
    let api = api::Api::new();
    let state = Arc::new(Mutex::new(State::default()));
    let generation = Arc::new(AtomicU64::new(0));
    let views = Arc::new(AtomicU64::new(0));

    let (client_id, client_secret, profile) = api.settings();
    app.set_has_keys(!client_id.is_empty() && !client_secret.is_empty());
    app.set_client_id(client_id.into());
    app.set_client_secret(client_secret.into());
    app.set_profile(profile.into());

    let player = {
        let ui = app.as_weak();
        let state = state.clone();
        player::spawn(move |event| {
            let state = state.clone();
            let _ = ui.upgrade_in_event_loop(move |app| on_player_event(&app, &state, event));
        })
    };

    let (browse, browse_jobs) = mpsc::channel();
    let (loads, load_jobs) = mpsc::channel();
    let (covers, cover_jobs) = mpsc::channel();
    let (fills, fill_jobs) = mpsc::channel();
    {
        let (api, ui, state) = (api.clone(), app.as_weak(), state.clone());
        thread::spawn(move || fill_worker(fill_jobs, api, ui, state));
    }
    state.lock().unwrap().covers = Some(covers);
    {
        let (api, ui, state) = (api.clone(), app.as_weak(), state.clone());
        thread::spawn(move || cover_worker(cover_jobs, api, ui, state));
    }
    {
        let (api, ui, state, views) = (api.clone(), app.as_weak(), state.clone(), views.clone());
        thread::spawn(move || browse_worker(browse_jobs, api, ui, state, views));
    }
    {
        let (api, ui) = (api.clone(), app.as_weak());
        let (generation, player) = (generation.clone(), player.clone());
        thread::spawn(move || load_worker(load_jobs, api, ui, generation, player));
    }

    state.lock().unwrap().recent = recent::load();
    show_recent(&app, &api, &state);

    let deck = Deck {
        state: state.clone(),
        generation,
        player: player.clone(),
        loads,
        fills,
        widget: widget::Widget::default(),
    };

    {
        let (ui, state, views, browse) = (app.as_weak(), state.clone(), views.clone(), browse.clone());
        app.on_section_changed(move |section| {
            let Some(app) = ui.upgrade() else {
                return;
            };
            let view = views.fetch_add(1, Ordering::SeqCst) + 1;
            app.set_status("".into());
            set_rows(&app, &state, Vec::new());
            // открытая ссылка остаётся в разделе «Поиск»
            if section == 1 {
                render_link(&app, &state);
            }
            let job = match section {
                2 => Some(Browse::Mine),
                3 => Some(Browse::Files),
                _ => None,
            };
            app.set_loading(job.is_some());
            if let Some(job) = job {
                let _ = browse.send((view, job));
            }
        });
    }
    {
        let (ui, views, browse) = (app.as_weak(), views.clone(), browse.clone());
        app.on_search(move |query| {
            let query = query.to_string();
            if query.trim().is_empty() {
                return;
            }
            let view = views.fetch_add(1, Ordering::SeqCst) + 1;
            if let Some(app) = ui.upgrade() {
                app.set_section(1);
                app.set_status("Ищу…".into());
                app.set_loading(true);
            }
            let job = if query.contains("soundcloud.com/") {
                Browse::Link(query)
            } else {
                Browse::Search(query)
            };
            let _ = browse.send((view, job));
        });
    }
    {
        let (ui, state, views) = (app.as_weak(), state.clone(), views.clone());
        app.on_open_playlist(move |index| {
            let Some(app) = ui.upgrade() else {
                return;
            };
            let picked = state.lock().unwrap().playlists.get(index as usize).cloned();
            if let Some((urn, title)) = picked {
                let view = views.fetch_add(1, Ordering::SeqCst) + 1;
                app.set_section(2);
                app.set_status("Загружаю…".into());
                app.set_loading(true);
                let _ = browse.send((view, Browse::Playlist(urn, title)));
            }
        });
    }
    {
        let (ui, deck) = (app.as_weak(), deck.clone());
        app.on_play_row(move |index| {
            if let Some(app) = ui.upgrade() {
                deck.start_from_list(&app, index as usize);
            }
        });
    }
    {
        let (ui, deck) = (app.as_weak(), deck.clone());
        app.on_toggle(move || {
            let Some(app) = ui.upgrade() else {
                return;
            };
            let started = deck.state.lock().unwrap().started;
            if started {
                if deck.state.lock().unwrap().on_widget {
                    deck.widget.run("player.toggle()");
                } else {
                    let _ = deck.player.send(player::Cmd::Toggle);
                }
            } else {
                deck.start_from_list(&app, 0);
            }
        });
    }
    {
        let (ui, deck) = (app.as_weak(), deck.clone());
        app.on_next(move || {
            if let Some(app) = ui.upgrade() {
                let index = next_index(&deck.state.lock().unwrap(), app.get_shuffle(), app.get_repeat());
                if let Some(index) = index {
                    deck.start(&app, index);
                }
            }
        });
    }
    {
        let (ui, deck) = (app.as_weak(), deck.clone());
        app.on_prev(move || {
            if let Some(app) = ui.upgrade() {
                let index = deck.state.lock().unwrap().pos.checked_sub(1);
                if let Some(index) = index {
                    deck.start(&app, index);
                }
            }
        });
    }
    {
        let deck = deck.clone();
        app.on_seek(move |fraction| {
            let (on_widget, known) = {
                let state = deck.state.lock().unwrap();
                (state.on_widget, state.current_ms)
            };
            if on_widget {
                deck.widget.run(&format!("player.seek({fraction})"));
            } else {
                let _ = deck.player.send(player::Cmd::Seek(fraction, known));
            }
        });
    }
    {
        let (player, widget) = (player.clone(), deck.widget.clone());
        app.on_volume_picked(move |volume| {
            widget.run(&format!("player.volume({volume})"));
            let _ = player.send(player::Cmd::Volume(volume));
        });
    }
    {
        let (ui, api) = (app.as_weak(), api.clone());
        app.on_save_settings(move || {
            let Some(app) = ui.upgrade() else {
                return;
            };
            let saved = api.save_settings(
                &app.get_client_id(),
                &app.get_client_secret(),
                &app.get_profile(),
            );
            match saved {
                Ok(()) => {
                    let (id, secret, _) = api.settings();
                    app.set_has_keys(!id.is_empty() && !secret.is_empty());
                    app.set_status("Сохранено".into());
                }
                Err(error) => app.set_status(error.into()),
            }
        });
    }
    {
        let (ui, deck, api) = (app.as_weak(), deck.clone(), api.clone());
        app.on_link_ready(move |url, title, author, art| {
            let Some(app) = ui.upgrade() else {
                return;
            };
            let item = recent::Item {
                url: url.to_string(),
                title: title.to_string(),
                author: author.to_string(),
                art: art.to_string(),
            };
            deck.open_link(&app, url.into(), title.into(), author.into());
            // без названия (нет сети до SoundCloud) в недавние не кладём
            if !item.author.is_empty() {
                {
                    let mut state = deck.state.lock().unwrap();
                    recent::add(&mut state.recent, item);
                    recent::save(&state.recent);
                }
                show_recent(&app, &api, &deck.state);
            }
        });
    }
    {
        let (ui, state) = (app.as_weak(), state.clone());
        app.on_open_recent(move |index| {
            let url = state.lock().unwrap().recent.get(index as usize).map(|i| i.url.clone());
            if let (Some(app), Some(url)) = (ui.upgrade(), url) {
                app.invoke_search(url.into());
            }
        });
    }
    {
        let (ui, deck) = (app.as_weak(), deck.clone());
        let log = std::env::var_os("SC_LOG"); // для проверки на сборочном сервере
        app.on_widget_message(move |body| {
            if let Some(path) = &log {
                if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
                    let _ = writeln!(file, "{body}");
                }
            }
            if let Some(app) = ui.upgrade() {
                deck.on_message(&app, &body);
            }
        });
    }
    {
        let ui = app.as_weak();
        app.on_open_now(move || {
            if let Some(app) = ui.upgrade() {
                open_in_browser(&app.get_now_link());
            }
        });
    }
    {
        let ui = app.as_weak();
        app.on_open_source(move || {
            if let Some(app) = ui.upgrade() {
                open_in_browser(&app.get_source_link());
            }
        });
    }
    // sc-client.exe <ссылка> сразу открывает её
    if let Some(link) = std::env::args().nth(1).filter(|a| a.contains("soundcloud.com/")) {
        app.invoke_search(link.into());
    }

    app.run()
}
