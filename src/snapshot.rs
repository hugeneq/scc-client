// Только для сборочного сервера: рисует окно с демо-данными и сохраняет картинки
use std::path::{Path, PathBuf};
use std::time::Duration;

use slint::{ComponentHandle, Image, ModelRc, TimerMode, VecModel};

use crate::{cover, App, Card, Row};

// сначала основные экраны в фиолетовой теме, потом главная в остальных темах
const SCENES: [&str; 14] = [
    "home",
    "playlist",
    "welcome",
    "settings",
    "home-red",
    "home-blue",
    "home-green",
    "home-pink",
    "home-dark",
    "home-mono",
    "home-light",
    "playlist-light",
    "settings-light",
    "files-small",
];

fn art(size: u32, base: [u8; 3], shape: [u8; 3], seed: u32) -> cover::Pixels {
    let mut pixels = cover::Pixels::new(size, size);
    let s = size as f32;
    let cx = s * (0.3 + (seed % 3) as f32 * 0.2);
    let cy = s * (0.7 - (seed % 2) as f32 * 0.35);
    for (i, pixel) in pixels.make_mut_slice().iter_mut().enumerate() {
        let x = (i as u32 % size) as f32;
        let y = (i as u32 / size) as f32;
        let near = ((x - cx).powi(2) + (y - cy).powi(2)).sqrt() < s * 0.38;
        let [r, g, b] = if near { shape } else { base };
        *pixel = slint::Rgba8Pixel { r, g, b, a: 255 };
    }
    cover::round(&mut pixels);
    pixels
}

fn scene(app: &App, number: usize) {
    // (какой экран рисуем, какая тема)
    let (base, theme) = match number {
        0..=3 => (number, 0),
        4..=10 => (0, number as i32 - 3),
        11 => (1, 7),
        12 => (3, 7),
        _ => (4, 0),
    };
    app.invoke_apply_theme(theme);
    base_scene(app, base);
}

fn base_scene(app: &App, number: usize) {
    let demo = [
        (
            "Ночной маршрут",
            "Полярный свет",
            "3:12",
            [61, 40, 120],
            [240, 120, 90],
        ),
        (
            "Тёплый асфальт",
            "Марта Левина",
            "2:48",
            [20, 90, 96],
            [240, 200, 90],
        ),
        (
            "Окна напротив",
            "Тихий двор",
            "4:05",
            [120, 40, 60],
            [250, 170, 120],
        ),
        (
            "Последний трамвай",
            "Северный порт",
            "3:36",
            [30, 50, 100],
            [110, 190, 220],
        ),
        (
            "Без сигнала",
            "Лев и компания",
            "2:57",
            [70, 80, 40],
            [220, 220, 130],
        ),
        (
            "Длинное название трека, которое не помещается в строку целиком и обрезается",
            "Артист",
            "5:21",
            [90, 50, 30],
            [230, 130, 60],
        ),
    ];
    match number {
        0 => {
            let cards = [
                ("Ночной вайб", "Полярный свет"),
                ("Тёплый асфальт", "Марта Левина"),
                ("Окна напротив", "Тихий двор"),
                ("Последний трамвай", "Северный порт"),
                ("Без сигнала", "Лев и компания"),
            ];
            let cards: Vec<Card> = cards
                .iter()
                .enumerate()
                .map(|(i, &(title, sub))| Card {
                    title: title.into(),
                    sub: sub.into(),
                    cover: Image::from_rgba8(art(232, demo[i].3, demo[i].4, i as u32)),
                    has_cover: true,
                })
                .collect();
            app.set_recent(ModelRc::new(VecModel::from(cards)));
            app.set_rows(ModelRc::new(VecModel::from(Vec::<Row>::new())));
            app.set_section(0);
            app.set_now_id("1".into());
            app.set_now_link("https://soundcloud.com/demo".into());
            app.set_now_title(demo[1].0.into());
            app.set_now_artist(demo[1].1.into());
            app.set_now_cover(Image::from_rgba8(art(128, demo[1].3, demo[1].4, 1)));
            app.set_has_now_cover(true);
            app.set_playing(true);
            app.set_progress(0.37);
            app.set_elapsed("1:02".into());
            app.set_total("2:48".into());
        }
        1 => {
            let rows: Vec<Row> = demo
                .iter()
                .enumerate()
                .map(|(i, &(title, sub, time, base, shape))| Row {
                    id: i.to_string().into(),
                    title: title.into(),
                    sub: sub.into(),
                    time: time.into(),
                    cover: Image::from_rgba8(art(96, base, shape, i as u32)),
                    has_cover: true,
                })
                .collect();
            let hero = art(296, demo[0].3, demo[0].4, 0);
            app.set_tint(cover::tint(&hero));
            app.set_has_tint(true);
            app.set_hero_cover(Image::from_rgba8(hero));
            app.set_has_hero_cover(true);
            app.set_rows(ModelRc::new(VecModel::from(rows)));
            app.set_section(1);
            app.set_kicker("Плейлист".into());
            app.set_heading("Ночной вайб".into());
            app.set_meta("6 треков · 21 мин".into());
            app.set_now_id("1".into());
            app.set_source_link("https://soundcloud.com/demo".into());
            app.set_now_link("https://soundcloud.com/demo".into());
            app.set_now_title(demo[1].0.into());
            app.set_now_artist(demo[1].1.into());
            app.set_now_cover(Image::from_rgba8(art(128, demo[1].3, demo[1].4, 1)));
            app.set_has_now_cover(true);
            app.set_playing(true);
            app.set_progress(0.37);
            app.set_elapsed("1:02".into());
            app.set_total("2:48".into());
        }
        2 => {
            app.set_rows(ModelRc::new(VecModel::from(Vec::<Row>::new())));
            app.set_section(1);
        }
        3 => {
            app.set_section(3);
            app.set_status("".into());
        }
        // самое маленькое окно и файлы без обложек
        _ => {
            app.set_source_link("".into());
            app.window().set_size(slint::LogicalSize::new(940.0, 700.0));
            let rows: Vec<Row> = demo
                .iter()
                .enumerate()
                .map(|(i, &(title, ..))| Row {
                    id: i.to_string().into(),
                    title: title.into(),
                    sub: "Файл на компьютере".into(),
                    time: "".into(),
                    cover: Image::default(),
                    has_cover: false,
                })
                .collect();
            app.set_rows(ModelRc::new(VecModel::from(rows)));
            app.set_section(2);
            app.set_status("".into());
            app.set_has_tint(false);
            app.set_has_hero_cover(false);
            app.set_kicker("На этом компьютере".into());
            app.set_heading("Музыка".into());
            app.set_meta("6 треков".into());
        }
    }
}

fn save(app: &App, path: &Path) {
    match app.window().take_snapshot() {
        Ok(shot) => {
            let rgb: Vec<u8> = shot
                .as_slice()
                .iter()
                .flat_map(|p| [p.r, p.g, p.b])
                .collect();
            let color = image::ExtendedColorType::Rgb8;
            if let Err(e) = image::save_buffer(path, &rgb, shot.width(), shot.height(), color) {
                eprintln!("не записался снимок: {e}");
            }
        }
        Err(e) => eprintln!("снимок не вышел: {e}"),
    }
}

pub fn run(app: &App, dir: PathBuf) -> Result<(), slint::PlatformError> {
    if let Err(e) = std::fs::create_dir_all(&dir) {
        eprintln!("нет папки для снимков: {e}");
    }
    scene(app, 0);
    let ui = app.as_weak();
    let timer = slint::Timer::default();
    let mut current = 0;
    timer.start(
        TimerMode::Repeated,
        Duration::from_millis(1500),
        move || {
            let Some(app) = ui.upgrade() else {
                return;
            };
            if current >= SCENES.len() {
                return;
            }
            save(&app, &dir.join(format!("{}.png", SCENES[current])));
            current += 1;
            if current == SCENES.len() {
                let _ = slint::quit_event_loop();
            } else {
                scene(&app, current);
            }
        },
    );
    app.run()
}
