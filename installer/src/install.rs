// Сама установка и удаление: файлы, ярлыки, запись в «Приложения»
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::thread::sleep;
use std::time::Duration;

use flate2::read::DeflateDecoder;
use winreg::enums::HKEY_CURRENT_USER;
use winreg::RegKey;

use crate::{payload, sys};

pub const APP_EXE: &str = "sc-client.exe";
pub const UNINSTALL_EXE: &str = "uninstall.exe";
pub const VERSION: &str = env!("SC_VERSION");
const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\SCClient";
// запись прежнего установщика (Inno Setup)
const OLD_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{6F1C2C0A-9A55-4D0B-8B0E-2C7A4E1D9B31}_is1";

pub struct Options {
    pub dir: PathBuf,
    pub desktop: bool,
    pub menu: bool,
    pub pace: bool,
}

pub struct Installed {
    pub exe: PathBuf,
    pub dir: PathBuf,
    pub webview2: bool,
}

pub struct Existing {
    pub dir: Option<PathBuf>,
    pub old_inno: bool,
}

pub type Report<'a> = &'a dyn Fn(f32, &str);

pub fn default_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").unwrap_or_default();
    PathBuf::from(base).join("Programs").join("SC Client")
}

pub fn existing() -> Existing {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let dir = hkcu
        .open_subkey(KEY)
        .and_then(|k| k.get_value::<String, _>("InstallLocation"))
        .ok()
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    Existing {
        dir,
        old_inno: hkcu.open_subkey(OLD_KEY).is_ok(),
    }
}

fn nap(pace: bool, ms: u64) {
    if pace {
        sleep(Duration::from_millis(ms));
    }
}

fn kill_app() {
    if sys::run_hidden("taskkill", &["/F", "/IM", APP_EXE]) == Some(0) {
        sleep(Duration::from_millis(600));
    }
}

fn safe_dir(input: &Path) -> Result<PathBuf, String> {
    let text = input.to_string_lossy().trim().trim_matches('"').to_string();
    if text.is_empty() {
        return Err("Укажи папку установки.".into());
    }
    let dir = PathBuf::from(&text);
    if !dir.is_absolute() {
        return Err(r"Укажи папку полностью, например C:\Users\Имя\SC Client".into());
    }
    if dir.parent().is_none() {
        return Err("Нельзя ставить прямо в корень диска. Выбери папку.".into());
    }
    // чужая непустая папка: ставим в подпапку, чтобы ничего не перемешать
    if dir.exists() && !dir.join(APP_EXE).exists() {
        let empty = fs::read_dir(&dir)
            .map(|mut d| d.next().is_none())
            .unwrap_or(true);
        if !empty {
            return Ok(dir.join("SC Client"));
        }
    }
    Ok(dir)
}

fn remove_old_inno() {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let Ok(key) = hkcu.open_subkey(OLD_KEY) else {
        return;
    };
    let cmd: String = key.get_value("UninstallString").unwrap_or_default();
    let exe = cmd.trim().trim_matches('"').to_string();
    if exe.is_empty() || !Path::new(&exe).exists() {
        let _ = hkcu.delete_subkey_all(OLD_KEY);
        return;
    }
    sys::log(&format!("removing old Inno install: {exe}"));
    sys::run_hidden(&exe, &["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"]);
    // Inno достраивает удаление во втором процессе: ждём, пока запись исчезнет
    for _ in 0..48 {
        if hkcu.open_subkey(OLD_KEY).is_err() {
            break;
        }
        sleep(Duration::from_millis(250));
    }
    sleep(Duration::from_millis(500));
}

fn err<E: std::fmt::Display>(what: &'static str) -> impl Fn(E) -> String {
    move |e| format!("{what}: {e}")
}

pub fn install(opts: &Options, report: Report) -> Result<Installed, String> {
    sys::log(&format!("install to {}", opts.dir.display()));
    report(0.03, "Проверяю систему…");
    let exe_path = std::env::current_exe().map_err(err("Не найден сам установщик"))?;
    let mut me = File::open(&exe_path).map_err(err("Не открылся установщик"))?;
    let pay = payload::locate(&mut me)
        .ok_or("В установщике нет файлов программы. Скачай его заново.".to_string())?;
    let dir = safe_dir(&opts.dir)?;
    nap(opts.pace, 350);

    report(0.10, "Закрываю запущенную программу…");
    kill_app();
    if existing().old_inno {
        report(0.14, "Убираю прежнюю версию…");
        remove_old_inno();
    }
    fs::create_dir_all(&dir).map_err(err("Не создалась папка установки"))?;
    nap(opts.pace, 250);

    // распаковка: сначала во временный файл, потом на место
    let target = dir.join(APP_EXE);
    let part = dir.join("sc-client.exe.part");
    me.seek(SeekFrom::Start(pay.stub_len))
        .map_err(err("Не прочитался установщик"))?;
    let mut decoder = DeflateDecoder::new(me.take(pay.z_len));
    let mut out = File::create(&part).map_err(err("Не записался файл программы"))?;
    let mut buf = vec![0u8; 256 * 1024];
    let mut done: u64 = 0;
    loop {
        let n = decoder
            .read(&mut buf)
            .map_err(err("Установщик повреждён, скачай его заново"))?;
        if n == 0 {
            break;
        }
        out.write_all(&buf[..n])
            .map_err(err("Не записался файл программы"))?;
        done += n as u64;
        let share = (done as f32 / pay.raw_len.max(1) as f32).min(1.0);
        report(0.18 + 0.52 * share, "Распаковываю файлы…");
        nap(opts.pace, 8);
    }
    out.sync_all().ok();
    drop(out);
    if done != pay.raw_len {
        let _ = fs::remove_file(&part);
        return Err("Установщик повреждён, скачай его заново.".into());
    }
    let mut placed = false;
    for _ in 0..24 {
        if fs::rename(&part, &target).is_ok() {
            placed = true;
            break;
        }
        sleep(Duration::from_millis(250));
    }
    if !placed {
        let _ = fs::remove_file(&part);
        return Err(
            "Не удалось заменить файл программы: он занят. Закрой SC Client и повтори.".into(),
        );
    }

    report(0.74, "Создаю ярлыки…");
    nap(opts.pace, 300);
    let mut links = Vec::new();
    if opts.menu {
        links.extend(sys::menu_link());
    }
    if opts.desktop {
        links.extend(sys::desktop_link());
    }
    for link in links {
        if let Err(e) = sys::make_shortcut(&link, &target, &dir) {
            sys::log(&format!("shortcut {}: {e}", link.display()));
        }
    }

    report(0.88, "Записываю в список программ…");
    nap(opts.pace, 300);
    // удаление: копия установщика без файлов программы
    let uninstaller = dir.join(UNINSTALL_EXE);
    let tmp = dir.join("uninstall.exe.part");
    {
        let mut src = File::open(&exe_path).map_err(err("Не открылся установщик"))?;
        let mut dst = File::create(&tmp).map_err(err("Не записалась программа удаления"))?;
        std::io::copy(&mut src.by_ref().take(pay.stub_len), &mut dst)
            .map_err(err("Не записалась программа удаления"))?;
    }
    let _ = fs::remove_file(&uninstaller);
    fs::rename(&tmp, &uninstaller).map_err(err("Не записалась программа удаления"))?;

    let size_kb = (pay.raw_len / 1024) as u32;
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let (key, _) = hkcu
        .create_subkey(KEY)
        .map_err(err("Не записалось в реестр"))?;
    let q = |p: &Path| format!("\"{}\"", p.display());
    let set = |name: &str, value: String| key.set_value(name, &value);
    let _ = set("DisplayName", "SC Client".into());
    let _ = set("DisplayVersion", VERSION.into());
    let _ = set("Publisher", "hugeneq".into());
    let _ = set("DisplayIcon", format!("{},0", target.display()));
    let _ = set("InstallLocation", dir.display().to_string());
    let _ = set("UninstallString", q(&uninstaller));
    let _ = set("QuietUninstallString", format!("{} /S", q(&uninstaller)));
    let _ = set(
        "URLInfoAbout",
        "https://github.com/hugeneq/scc-client".into(),
    );
    let _ = key.set_value("NoModify", &1u32);
    let _ = key.set_value("NoRepair", &1u32);
    let _ = key.set_value("EstimatedSize", &size_kb);

    report(1.0, "Готово");
    nap(opts.pace, 400);
    Ok(Installed {
        exe: target,
        dir,
        webview2: sys::webview2_installed(),
    })
}

fn remove_file_retry(path: &Path, tries: u32) {
    for _ in 0..tries {
        if !path.exists() || fs::remove_file(path).is_ok() {
            return;
        }
        sleep(Duration::from_millis(250));
    }
}

pub fn uninstall(dir: &Path, purge: bool, pace: bool, report: Report) -> Result<(), String> {
    sys::log(&format!("uninstall from {}", dir.display()));
    report(0.06, "Закрываю программу…");
    kill_app();
    nap(pace, 300);

    report(0.25, "Удаляю ярлыки…");
    for link in [sys::desktop_link(), sys::menu_link()]
        .into_iter()
        .flatten()
    {
        let _ = fs::remove_file(link);
    }
    nap(pace, 300);

    report(0.5, "Удаляю файлы…");
    remove_file_retry(&dir.join(APP_EXE), 24);
    remove_file_retry(&dir.join("sc-client.exe.part"), 4);
    // программа удаления в папке установки могла ещё не успеть закрыться
    remove_file_retry(&dir.join(UNINSTALL_EXE), 40);
    // только пустую папку: ничего лишнего не трогаем
    let _ = fs::remove_dir(dir);
    nap(pace, 300);

    report(0.75, "Чищу кэш…");
    let local = std::env::var_os("LOCALAPPDATA").map(|b| PathBuf::from(b).join("sc-client"));
    if let Some(p) = local {
        let _ = fs::remove_dir_all(p);
    }
    let _ = fs::remove_dir_all(std::env::temp_dir().join("sc-client"));
    if purge {
        if let Some(b) = std::env::var_os("APPDATA") {
            let _ = fs::remove_dir_all(PathBuf::from(b).join("sc-client"));
        }
    }
    nap(pace, 300);

    report(0.92, "Убираю из списка программ…");
    let _ = RegKey::predef(HKEY_CURRENT_USER).delete_subkey_all(KEY);
    if dir.join(APP_EXE).exists() {
        return Err("Не удалось удалить файл программы. Закрой SC Client и повтори.".into());
    }
    report(1.0, "Готово");
    nap(pace, 400);
    Ok(())
}
