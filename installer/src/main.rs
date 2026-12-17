// Установщик и удаление SC Client: одно окно в стиле приложения.
// Тихий режим: /S (установка и удаление), /D=папка, /NODESKTOP, /NOMENU, /PURGE
#![windows_subsystem = "windows"]

mod dwm;
mod install;
mod payload;
mod preview;
mod sys;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use slint::ComponentHandle;

slint::include_modules!();

#[derive(Default, Clone)]
struct Args {
    silent: bool,
    auto: bool,
    uninstall: bool,
    second: bool,
    dir: Option<PathBuf>,
    no_desktop: bool,
    no_menu: bool,
    purge: bool,
    raw: Vec<String>,
}

fn parse() -> Args {
    let mut a = Args::default();
    let list: Vec<String> = std::env::args().skip(1).collect();
    let mut i = 0;
    while i < list.len() {
        let arg = list[i].clone();
        let low = arg.to_lowercase();
        match low.as_str() {
            "/s" | "/silent" | "/verysilent" | "--silent" => a.silent = true,
            "--auto" => a.auto = true,
            "--uninstall" | "/uninstall" => a.uninstall = true,
            "--second" => a.second = true,
            "/nodesktop" => a.no_desktop = true,
            "/nomenu" => a.no_menu = true,
            "/purge" | "--purge" => a.purge = true,
            "--dir" => {
                i += 1;
                a.dir = list.get(i).map(PathBuf::from);
            }
            _ if low.starts_with("/d=") => {
                a.dir = Some(PathBuf::from(arg[3..].trim_matches('"')));
            }
            _ => {}
        }
        i += 1;
    }
    a.raw = list;
    a
}

fn main() {
    std::panic::set_hook(Box::new(|info| sys::log(&format!("panic: {info}"))));
    if let Some(dir) = std::env::var_os("SC_SETUP_PREVIEW") {
        if let Err(e) = preview::run(dir.into()) {
            sys::log(&format!("preview: {e}"));
            std::process::exit(1);
        }
        return;
    }
    let args = parse();
    let uninstall = args.uninstall || !payload::has_payload();
    sys::log(&format!(
        "start: uninstall={uninstall} second={} silent={} auto={}",
        args.second, args.silent, args.auto
    ));

    // удаление запускается из временной копии, чтобы можно было стереть и саму папку с программой удаления
    if uninstall && !args.second {
        if relaunch_from_temp(&args) {
            return;
        }
    }
    let code = if args.silent {
        silent(&args, uninstall)
    } else {
        match gui(&args, uninstall) {
            Ok(()) => 0,
            Err(e) => {
                sys::log(&format!("window: {e}"));
                1
            }
        }
    };
    if uninstall && args.second {
        if let Ok(me) = std::env::current_exe() {
            sys::delete_later(&me);
        }
    }
    std::process::exit(code);
}

fn relaunch_from_temp(args: &Args) -> bool {
    let Ok(me) = std::env::current_exe() else {
        return false;
    };
    let Some(dir) = me.parent() else {
        return false;
    };
    let tmp = std::env::temp_dir().join(format!("sc-client-uninstall-{}.exe", std::process::id()));
    if std::fs::copy(&me, &tmp).is_err() {
        return false;
    }
    let mut cmd = std::process::Command::new(&tmp);
    cmd.arg("--second").arg("--uninstall").arg("--dir").arg(dir);
    for a in &args.raw {
        if a.to_lowercase() != "--dir" && !a.contains('\\') {
            cmd.arg(a);
        }
    }
    cmd.spawn().is_ok()
}

fn install_dir(args: &Args) -> PathBuf {
    args.dir
        .clone()
        .or_else(|| install::existing().dir)
        .unwrap_or_else(install::default_dir)
}

fn silent(args: &Args, uninstall: bool) -> i32 {
    let none = |_: f32, _: &str| {};
    if uninstall {
        let dir = args.dir.clone().unwrap_or_else(install::default_dir);
        return match install::uninstall(&dir, args.purge, false, &none) {
            Ok(()) => 0,
            Err(e) => {
                sys::log(&e);
                1
            }
        };
    }
    let opts = install::Options {
        dir: install_dir(args),
        desktop: !args.no_desktop,
        menu: !args.no_menu,
        pace: false,
    };
    match install::install(&opts, &none) {
        Ok(_) => 0,
        Err(e) => {
            sys::log(&e);
            1
        }
    }
}

fn gui(args: &Args, uninstall: bool) -> Result<(), slint::PlatformError> {
    let ui = Setup::new()?;
    let existing = install::existing();
    let dir = if uninstall {
        args.dir.clone().unwrap_or_else(install::default_dir)
    } else {
        install_dir(args)
    };
    ui.set_uninstall(uninstall);
    ui.set_update(!uninstall && (existing.dir.is_some() || existing.old_inno));
    ui.set_version(install::VERSION.into());
    ui.set_path(dir.display().to_string().into());
    ui.set_desktop(!args.no_desktop);
    ui.set_menu(!args.no_menu);
    ui.set_purge(args.purge);
    ui.set_launch(!args.auto);
    ui.set_animations(true);

    let busy = Arc::new(AtomicBool::new(false));
    let installed: Arc<Mutex<Option<PathBuf>>> = Arc::new(Mutex::new(None));

    {
        let busy = busy.clone();
        ui.window().on_close_requested(move || {
            if busy.load(Ordering::SeqCst) {
                slint::CloseRequestResponse::KeepWindowShown
            } else {
                slint::CloseRequestResponse::HideWindow
            }
        });
    }

    ui.on_start({
        let weak = ui.as_weak();
        let busy = busy.clone();
        let installed = installed.clone();
        let dir = dir.clone();
        move || {
            let Some(ui) = weak.upgrade() else {
                return;
            };
            busy.store(true, Ordering::SeqCst);
            ui.set_progress(0.0);
            ui.set_step("Готовлюсь…".into());
            ui.set_page(2);
            let opts = install::Options {
                dir: PathBuf::from(ui.get_path().as_str()),
                desktop: ui.get_desktop(),
                menu: ui.get_menu(),
                pace: true,
            };
            let purge = ui.get_purge();
            let (weak, busy, installed, dir) =
                (weak.clone(), busy.clone(), installed.clone(), dir.clone());
            std::thread::spawn(move || {
                let w = weak.clone();
                let report = move |p: f32, s: &str| {
                    let s = s.to_string();
                    let _ = w.upgrade_in_event_loop(move |ui| {
                        ui.set_progress(p);
                        ui.set_step(s.into());
                    });
                };
                let result: Result<(String, bool), String> = if uninstall {
                    install::uninstall(&dir, purge, true, &report).map(|_| (String::new(), true))
                } else {
                    install::install(&opts, &report).map(|done| {
                        *installed.lock().unwrap() = Some(done.exe.clone());
                        (done.dir.display().to_string(), done.webview2)
                    })
                };
                if let Err(e) = &result {
                    sys::log(e);
                }
                busy.store(false, Ordering::SeqCst);
                let _ = weak.upgrade_in_event_loop(move |ui| match result {
                    Ok((place, webview)) => {
                        ui.set_where_installed(place.into());
                        ui.set_warn(
                            if webview {
                                ""
                            } else {
                                "Не нашёл Microsoft Edge WebView2, он нужен для звука. Скачай его: aka.ms/webview2"
                            }
                            .into(),
                        );
                        ui.set_page(3);
                    }
                    Err(e) => {
                        ui.set_error(e.into());
                        ui.set_page(4);
                    }
                });
            });
        }
    });

    ui.on_browse({
        let weak = ui.as_weak();
        move || {
            let Some(ui) = weak.upgrade() else {
                return;
            };
            let current = PathBuf::from(ui.get_path().as_str());
            let weak = weak.clone();
            std::thread::spawn(move || {
                let mut dialog = rfd::FileDialog::new().set_title("Куда установить SC Client");
                if current.exists() {
                    dialog = dialog.set_directory(&current);
                } else if let Some(parent) = current.parent().filter(|p| p.exists()) {
                    dialog = dialog.set_directory(parent);
                }
                if let Some(picked) = dialog.pick_folder() {
                    let ours = picked.join(install::APP_EXE).exists()
                        || picked
                            .file_name()
                            .map(|n| n == "SC Client")
                            .unwrap_or(false);
                    let target = if ours {
                        picked
                    } else {
                        picked.join("SC Client")
                    };
                    let _ = weak.upgrade_in_event_loop(move |ui| {
                        ui.set_path(target.display().to_string().into());
                    });
                }
            });
        }
    });

    ui.on_finish({
        let installed = installed.clone();
        let weak = ui.as_weak();
        move || {
            if let Some(ui) = weak.upgrade() {
                if !uninstall && ui.get_page() == 3 && ui.get_launch() {
                    if let Some(exe) = installed.lock().unwrap().clone() {
                        if let Some(dir) = exe.parent() {
                            sys::spawn_detached(&exe, dir);
                        }
                    }
                }
            }
            let _ = slint::quit_event_loop();
        }
    });

    ui.show()?;
    dwm::style(&ui);
    let weak = ui.as_weak();
    slint::Timer::single_shot(Duration::from_millis(300), move || {
        if let Some(ui) = weak.upgrade() {
            dwm::style(&ui);
        }
    });
    if args.auto {
        let weak = ui.as_weak();
        slint::Timer::single_shot(Duration::from_millis(900), move || {
            if let Some(ui) = weak.upgrade() {
                ui.invoke_start();
            }
        });
    }
    ui.run()
}
