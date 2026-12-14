// обложки: декодируем, скругляем углы и берём средний цвет для фона
use slint::{Rgba8Pixel, SharedPixelBuffer};

pub type Pixels = SharedPixelBuffer<Rgba8Pixel>;

pub fn decode(bytes: &[u8], size: u32) -> Option<Pixels> {
    let image = image::load_from_memory(bytes)
        .ok()?
        .resize_to_fill(size, size, image::imageops::FilterType::Triangle)
        .to_rgba8();
    let mut pixels = Pixels::clone_from_slice(image.as_raw(), size, size);
    round(&mut pixels);
    Some(pixels)
}

pub fn round(pixels: &mut Pixels) {
    let (width, height) = (pixels.width() as f32, pixels.height() as f32);
    let columns = pixels.width() as usize;
    let radius = width * 0.16;
    for (i, pixel) in pixels.make_mut_slice().iter_mut().enumerate() {
        let x = (i % columns) as f32 + 0.5;
        let y = (i / columns) as f32 + 0.5;
        let dx = (radius - x).max(x - (width - radius)).max(0.0);
        let dy = (radius - y).max(y - (height - radius)).max(0.0);
        let inside = (radius + 0.5 - (dx * dx + dy * dy).sqrt()).clamp(0.0, 1.0);
        pixel.a = (pixel.a as f32 * inside) as u8;
    }
}

// приглушённый средний цвет, чтобы белый текст читался поверх
pub fn tint(pixels: &Pixels) -> slint::Color {
    let (mut r, mut g, mut b) = (0u64, 0u64, 0u64);
    for pixel in pixels.as_slice() {
        r += pixel.r as u64;
        g += pixel.g as u64;
        b += pixel.b as u64;
    }
    let count = pixels.as_slice().len().max(1) as u64;
    let dim = |sum: u64| (sum / count * 42 / 100) as u8;
    slint::Color::from_rgb_u8(dim(r), dim(g), dim(b))
}
