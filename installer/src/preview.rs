// Для сборочного сервера: рисует страницы установщика с демо-данными и сохраняет картинки
use std::fs::File;
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::time::Duration;

use slint::{ComponentHandle, TimerMode};

use crate::Setup;

const SCENES: [&str; 9] = [
    "setup-welcome",
    "setup-options",
    "setup-installing",
    "setup-done",
    "setup-error",
    "setup-update",
    "remove-welcome",
    "remove-working",
    "remove-done",
];

fn scene(ui: &Setup, n: usize) {
    ui.set_uninstall(n >= 6);
    ui.set_update(n == 5);
    ui.set_path(r"C:\Users\Иван\AppData\Local\Programs\SC Client".into());
    ui.set_where_installed(r"C:\Users\Иван\AppData\Local\Programs\SC Client".into());
    ui.set_error("Не удалось записать файл: доступ запрещён (os error 5). Закрой программу и попробуй ещё раз.".into());
    ui.set_progress(0.62);
    ui.set_step(
        if n == 7 {
            "Удаляю файлы…"
        } else {
            "Распаковываю файлы…"
        }
        .into(),
    );
    ui.set_warn("".into());
    ui.set_page(match n {
        0 | 5 | 6 => 0,
        1 => 1,
        2 | 7 => 2,
        3 | 8 => 3,
        _ => 4,
    });
}

fn save(ui: &Setup, path: &Path) {
    let Ok(shot) = ui.window().take_snapshot() else {
        return;
    };
    let rgb: Vec<u8> = shot
        .as_slice()
        .iter()
        .flat_map(|p| [p.r, p.g, p.b])
        .collect();
    let Ok(file) = File::create(path) else {
        return;
    };
    let mut enc = png::Encoder::new(BufWriter::new(file), shot.width(), shot.height());
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    if let Ok(mut w) = enc.write_header() {
        let _ = w.write_image_data(&rgb);
    }
}

pub fn run(dir: PathBuf) -> Result<(), slint::PlatformError> {
    let _ = std::fs::create_dir_all(&dir);
    let ui = Setup::new()?;
    ui.set_version(env!("SC_VERSION").into());
    scene(&ui, 0);
    let weak = ui.as_weak();
    let timer = slint::Timer::default();
    let mut current = 0;
    timer.start(
        TimerMode::Repeated,
        Duration::from_millis(1400),
        move || {
            let Some(ui) = weak.upgrade() else {
                return;
            };
            save(&ui, &dir.join(format!("{}.png", SCENES[current])));
            current += 1;
            if current == SCENES.len() {
                let _ = slint::quit_event_loop();
            } else {
                scene(&ui, current);
            }
        },
    );
    ui.run()
}
