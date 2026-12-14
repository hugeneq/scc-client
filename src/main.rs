// В релизной сборке не открываем консоль на Windows
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod api;
mod player;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;

use slint::{ComponentHandle, ModelRc, SharedString, VecModel, Weak};

slint::include_modules!();

#[derive(Clone)]
enum Source {
    Cloud(String), // urn трека в SoundCloud
    File(PathBuf), // файл из папки "Музыка"
}

#[derive(Clone)]
struct Track {
    source: Source,
    title: String,
    artist: String,
    ms: u64,
}

impl Track {
    fn id(&self) -> String {
        match &self.source {
            Source::Cloud(urn) => urn.clone(),
            Source::File(path) => path.display().to_string(),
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
            track
        };
        let number = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        let _ = self.player.send(player::Cmd::Stop);
        app.set_now_id(track.id().into());
        app.set_now_title(track.title.as_str().into());
        app.set_now_artist(track.artist.as_str().into());
        app.set_progress(0.0);
        app.set_elapsed("0:00".into());
        app.set_total(clock(track.ms).into());
        app.set_playing(false);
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
}

fn clock(ms: u64) -> String {
    let seconds = ms / 1000;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

fn status(ui: &Weak<App>, text: impl Into<String>) {
    let text: String = text.into();
    let _ = ui.upgrade_in_event_loop(move |app| app.set_status(text.into()));
}

fn set_rows(app: &App, state: &Arc<Mutex<State>>, tracks: Vec<Track>) {
    let rows: Vec<Row> = tracks
        .iter()
        .map(|t| Row {
            id: t.id().into(),
            title: t.title.as_str().into(),
            sub: t.artist.as_str().into(),
            time: if t.ms > 0 { clock(t.ms).into() } else { "".into() },
        })
        .collect();
    state.lock().unwrap().shown = tracks;
    app.set_rows(ModelRc::new(VecModel::from(rows)));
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
        let autoplay = matches!(job, Browse::Link(_));
        let result = match job {
            Browse::Search(q) => api.search(&q).map(|t| (format!("Поиск: {q}"), t, None)),
            Browse::Link(link) => api.open_link(&link).map(|(title, t)| (title, t, None)),
            Browse::Mine => api.mine().map(|(t, p)| ("Лайки".to_string(), t, Some(p))),
            Browse::Playlist(urn, title) => api.playlist(&urn).map(|t| (title, t, None)),
            Browse::Files => Ok(("Музыка на компьютере".to_string(), local_files(), None)),
        };
        // пока грузили, пользователь мог уйти в другой раздел
        if views.load(Ordering::SeqCst) != view {
            continue;
        }
        match result {
            Ok((heading, tracks, playlists)) => {
                let state = state.clone();
                let _ = ui.upgrade_in_event_loop(move |app| {
                    if let Some(list) = playlists {
                        let names: Vec<SharedString> =
                            list.iter().map(|(_, name)| name.as_str().into()).collect();
                        state.lock().unwrap().playlists = list;
                        app.set_playlists(ModelRc::new(VecModel::from(names)));
                    }
                    let note = if tracks.is_empty() {
                        "Пусто".to_string()
                    } else {
                        format!("Треков: {}", tracks.len())
                    };
                    app.set_heading(heading.into());
                    app.set_status(note.into());
                    let play_now = autoplay && !tracks.is_empty();
                    set_rows(&app, &state, tracks);
                    if play_now {
                        app.invoke_play_row(0);
                    }
                });
            }
            Err(error) => status(&ui, error),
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
        let result = match &track.source {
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
    api::clean_cache(None);
    let app = App::new()?;
    let api = api::Api::new();
    let state = Arc::new(Mutex::new(State::default()));
    let generation = Arc::new(AtomicU64::new(0));
    let views = Arc::new(AtomicU64::new(0));

    let (client_id, client_secret, profile) = api.settings();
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
    {
        let (api, ui, state, views) = (api.clone(), app.as_weak(), state.clone(), views.clone());
        thread::spawn(move || browse_worker(browse_jobs, api, ui, state, views));
    }
    {
        let (api, ui) = (api.clone(), app.as_weak());
        let (generation, player) = (generation.clone(), player.clone());
        thread::spawn(move || load_worker(load_jobs, api, ui, generation, player));
    }

    let deck = Deck {
        state: state.clone(),
        generation,
        player: player.clone(),
        loads,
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
            let (heading, job) = match section {
                0 => ("Поиск", None),
                1 => ("Лайки", Some(Browse::Mine)),
                2 => ("Музыка на компьютере", Some(Browse::Files)),
                _ => ("Настройки", None),
            };
            app.set_heading(heading.into());
            if let Some(job) = job {
                app.set_status("Загружаю…".into());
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
            status(&ui, "Ищу…");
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
                app.set_section(1);
                app.set_status("Загружаю…".into());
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
                let _ = deck.player.send(player::Cmd::Toggle);
            } else {
                deck.start_from_list(&app, 0);
            }
        });
    }
    {
        let (ui, deck) = (app.as_weak(), deck.clone());
        app.on_next(move || {
            if let Some(app) = ui.upgrade() {
                let index = deck.state.lock().unwrap().pos + 1;
                deck.start(&app, index);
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
            let known = deck.state.lock().unwrap().current_ms;
            let _ = deck.player.send(player::Cmd::Seek(fraction, known));
        });
    }
    {
        let player = player.clone();
        app.on_volume_picked(move |volume| {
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
                Ok(()) => app.set_status("Сохранено".into()),
                Err(error) => app.set_status(error.into()),
            }
        });
    }

    app.run()
}
