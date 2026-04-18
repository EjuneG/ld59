use bevy::prelude::*;

pub fn bg() -> Color {
    Color::srgb_u8(10, 10, 20)
}

pub fn mid() -> Color {
    Color::srgb_u8(240, 236, 224)
}

pub fn accent() -> Color {
    Color::srgb_u8(224, 52, 74)
}

pub fn lerp(a: Color, b: Color, t: f32) -> Color {
    let a = a.to_srgba();
    let b = b.to_srgba();
    Color::srgba(
        a.red + (b.red - a.red) * t,
        a.green + (b.green - a.green) * t,
        a.blue + (b.blue - a.blue) * t,
        a.alpha + (b.alpha - a.alpha) * t,
    )
}
