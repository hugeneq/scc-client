// Мелочи Windows: ярлыки, особые папки, запуск без окна, журнал
use std::ffi::OsStr;
use std::io::Write;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use windows::core::{Interface, GUID, HSTRING};
use windows::Win32::Foundation::{BOOL, HANDLE};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, IPersistFile, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
};
use windows::Win32::UI::Shell::{
    FOLDERID_Desktop, FOLDERID_Programs, IShellLinkW, SHGetKnownFolderPath, ShellLink,
    KF_FLAG_DEFAULT,
};

const NO_WINDOW: u32 = 0x0800_0000;
const DETACHED: u32 = 0x0000_0008;

pub fn log(line: &str) {
    let path = std::env::temp_dir().join("sc-client-setup.log");
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = writeln!(f, "{line}");
    }
}

// запускает программу без окна и ждёт; Some(код) если запустилась
pub fn run_hidden<S: AsRef<OsStr>>(program: S, args: &[&str]) -> Option<i32> {
    Command::new(program)
        .args(args)
        .creation_flags(NO_WINDOW)
        .status()
        .ok()
        .and_then(|s| s.code())
}

pub fn spawn_detached(program: &Path, work_dir: &Path) -> bool {
    Command::new(program)
        .current_dir(work_dir)
        .creation_flags(DETACHED)
        .spawn()
        .is_ok()
}

// удалить файл через секунду-другую (так удаляет себя копия удаления во временной папке)
pub fn delete_later(file: &Path) {
    let cmd = format!(
        "/C ping -n 3 127.0.0.1 >nul & del /f /q \"{}\"",
        file.display()
    );
    let _ = Command::new("cmd")
        .raw_arg(cmd)
        .creation_flags(NO_WINDOW)
        .spawn();
}

fn known(id: &GUID) -> Option<PathBuf> {
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, HANDLE::default()).ok()?;
        // строку Windows выдаёт в общей памяти; освобождать её ради 100 байт не будем
        p.to_string().ok().map(PathBuf::from)
    }
}

pub fn desktop_link() -> Option<PathBuf> {
    known(&FOLDERID_Desktop).map(|d| d.join("SC Client.lnk"))
}

pub fn menu_link() -> Option<PathBuf> {
    known(&FOLDERID_Programs).map(|d| d.join("SC Client.lnk"))
}

pub fn make_shortcut(link: &Path, target: &Path, work_dir: &Path) -> Result<(), String> {
    let text = |p: &Path| HSTRING::from(p.display().to_string().as_str());
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let shell: IShellLinkW =
            CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).map_err(|e| e.to_string())?;
        shell.SetPath(&text(target)).map_err(|e| e.to_string())?;
        shell
            .SetWorkingDirectory(&text(work_dir))
            .map_err(|e| e.to_string())?;
        shell
            .SetDescription(&HSTRING::from("SC Client"))
            .map_err(|e| e.to_string())?;
        shell
            .SetIconLocation(&text(target), 0)
            .map_err(|e| e.to_string())?;
        let file: IPersistFile = shell.cast().map_err(|e| e.to_string())?;
        file.Save(&text(link), BOOL::from(true))
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub fn webview2_installed() -> bool {
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    use winreg::RegKey;
    let id = "{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}";
    let places = [
        (
            HKEY_LOCAL_MACHINE,
            format!(r"SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{id}"),
        ),
        (
            HKEY_LOCAL_MACHINE,
            format!(r"SOFTWARE\Microsoft\EdgeUpdate\Clients\{id}"),
        ),
        (
            HKEY_CURRENT_USER,
            format!(r"Software\Microsoft\EdgeUpdate\Clients\{id}"),
        ),
    ];
    places.iter().any(|(hive, path)| {
        RegKey::predef(*hive)
            .open_subkey(path)
            .and_then(|k| k.get_value::<String, _>("pv"))
            .map(|v| !v.is_empty() && v != "0.0.0.0")
            .unwrap_or(false)
    })
}
