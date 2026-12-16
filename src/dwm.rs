// Заголовок окна сливается с приложением: полоса красится в цвет боковой панели текущей темы,
// надпись «SC Client» не видна. Цвет полосы и текста умеет Windows 11; в Windows 10 остаётся
// тёмная (или светлая) полоса, но надпись убирается совсем.
use std::ffi::c_void;

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use slint::ComponentHandle;
use windows::core::w;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWINDOWATTRIBUTE};
use windows::Win32::UI::WindowsAndMessaging::SetWindowTextW;

use crate::App;

const DARK_MODE: i32 = 20; // DWMWA_USE_IMMERSIVE_DARK_MODE
const BORDER_COLOR: i32 = 34; // DWMWA_BORDER_COLOR
const CAPTION_COLOR: i32 = 35; // DWMWA_CAPTION_COLOR
const TEXT_COLOR: i32 = 36; // DWMWA_TEXT_COLOR

fn hwnd(app: &App) -> Option<HWND> {
    let handle = app.window().window_handle();
    match handle.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(HWND(h.hwnd.get() as _)),
        _ => None,
    }
}

fn set(hwnd: HWND, attribute: i32, value: u32) -> bool {
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWINDOWATTRIBUTE(attribute),
            &value as *const u32 as *const c_void,
            4,
        )
        .is_ok()
    }
}

// вызывается после показа окна и при каждой смене темы
pub fn style(app: &App) {
    let Some(hwnd) = hwnd(app) else {
        return;
    };
    let color = app.get_caption();
    let bgr = (color.blue() as u32) << 16 | (color.green() as u32) << 8 | color.red() as u32;
    set(hwnd, DARK_MODE, if app.get_caption_dark() { 1 } else { 0 });
    set(hwnd, BORDER_COLOR, bgr);
    let painted = set(hwnd, CAPTION_COLOR, bgr);
    // надпись красим в цвет полосы; если система так не умеет, убираем её совсем
    if !(set(hwnd, TEXT_COLOR, bgr) && painted) {
        unsafe {
            let _ = SetWindowTextW(hwnd, w!(""));
        }
    }
}
