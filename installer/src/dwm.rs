// Полоса заголовка окна красится в цвет окна, а надпись прячется (Windows 11; в Windows 10 надпись просто пустая)
use std::ffi::c_void;

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use slint::ComponentHandle;
use windows::core::w;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWINDOWATTRIBUTE};
use windows::Win32::UI::WindowsAndMessaging::SetWindowTextW;

use crate::Setup;

fn hwnd(ui: &Setup) -> Option<HWND> {
    let handle = ui.window().window_handle();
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

pub fn style(ui: &Setup) {
    let Some(hwnd) = hwnd(ui) else {
        return;
    };
    let c = ui.get_caption();
    let bgr = (c.blue() as u32) << 16 | (c.green() as u32) << 8 | c.red() as u32;
    set(hwnd, 20, 1); // тёмный режим
    set(hwnd, 34, bgr); // рамка
    let painted = set(hwnd, 35, bgr); // полоса
    if !(set(hwnd, 36, bgr) && painted) {
        unsafe {
            let _ = SetWindowTextW(hwnd, w!(""));
        }
    }
}
