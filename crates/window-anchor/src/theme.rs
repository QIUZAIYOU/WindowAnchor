//! WindowAnchor CPUI theme. Colors follow the original 'Calm Instrument' design tokens.
use cpui::{Appearance, Color, Theme};

pub fn light() -> Theme {
    let mut t = Theme::light();
    t.background = Color::hex(0xEDF1ED);
    t.foreground = Color::hex(0x14231F);
    t.surface = Color::hex(0xFFFFFF);
    t.muted = Color::hex(0xF6F8F5);
    t.muted_foreground = Color::hex(0x556860);
    t.border = Color::hex(0xDAE3DD);
    t.border_strong = Color::hex(0xC4D0C9);
    t.accent = Color::hex(0x1F836A);
    t.accent_hover = Color::hex(0x196E59);
    t.accent_active = Color::hex(0x145B4A);
    t.accent_foreground = Color::hex(0xFFFFFF);
    t.secondary = Color::hex(0xE7EEE9);
    t.secondary_foreground = Color::hex(0x14231F);
    t.danger = Color::hex(0xA43B33);
    t.danger_hover = Color::hex(0x8E322B);
    t.danger_active = Color::hex(0x7C2A24);
    t.danger_foreground = Color::hex(0xFFFFFF);
    t.success = Color::hex(0x1F836A);
    t.success_foreground = Color::hex(0xFFFFFF);
    t.warning = Color::hex(0x965713);
    t.warning_foreground = Color::hex(0xFFFFFF);
    t.ring = Color::hex(0x1F836A).alpha(0.18);
    t.selection = Color::hex(0xD2F36B).alpha(0.55);
    t.radius_sm = 6.0;
    t.radius = 9.0;
    t.radius_lg = 13.0;
    t.control_height_sm = 28.0;
    t.control_height = 34.0;
    t.control_height_lg = 40.0;
    t.row_height = 34.0;
    t.font_size = 13.0;
    t.font_size_sm = 12.0;
    t.font_size_heading = 15.0;
    t.font_size_title = 25.0;
    t.spacing = 8.0;
    t
}

pub fn dark() -> Theme {
    let mut t = Theme::dark();
    t.background = Color::hex(0x0D1714);
    t.foreground = Color::hex(0xE9F1EC);
    t.surface = Color::hex(0x131F1B);
    t.muted = Color::hex(0x17261F);
    t.muted_foreground = Color::hex(0x93A79D);
    t.border = Color::hex(0x23352D);
    t.border_strong = Color::hex(0x33493F);
    t.accent = Color::hex(0x5FC6AB);
    t.accent_hover = Color::hex(0x7FD8BF);
    t.accent_active = Color::hex(0x4FB69B);
    t.accent_foreground = Color::hex(0x06231A);
    t.secondary = Color::hex(0x1C2D26);
    t.secondary_foreground = Color::hex(0xE9F1EC);
    t.danger = Color::hex(0xB5433A);
    t.danger_hover = Color::hex(0xC24C42);
    t.danger_active = Color::hex(0xA23A32);
    t.danger_foreground = Color::hex(0xFFFFFF);
    t.success = Color::hex(0x5FC6AB);
    t.success_foreground = Color::hex(0x06231A);
    t.warning = Color::hex(0xF0B45F);
    t.warning_foreground = Color::hex(0x2A1D05);
    t.ring = Color::hex(0x5FC6AB).alpha(0.25);
    t.selection = Color::hex(0xD2F36B).alpha(0.45);
    t.radius_sm = 6.0;
    t.radius = 9.0;
    t.radius_lg = 13.0;
    t.control_height_sm = 28.0;
    t.control_height = 34.0;
    t.control_height_lg = 40.0;
    t.row_height = 34.0;
    t.font_size = 13.0;
    t.font_size_sm = 12.0;
    t.font_size_heading = 15.0;
    t.font_size_title = 25.0;
    t.spacing = 8.0;
    t
}

/// The rail keeps the deep pine color in both light and dark mode.
pub fn rail() -> Theme {
    let mut t = Theme::dark();
    t.background = Color::hex(0x102B24);
    t.surface = Color::hex(0x16382F);
    t.muted = Color::hex(0x16382F);
    t.foreground = Color::hex(0xE6F1EB);
    t.muted_foreground = Color::hex(0x94B0A4);
    t.border = Color::hex(0x1D4338);
    t.border_strong = Color::hex(0x1D4338);
    t.accent = Color::hex(0xD2F36B);
    t.accent_hover = Color::hex(0xC4EA54);
    t.accent_active = Color::hex(0xB6DD48);
    t.accent_foreground = Color::hex(0x14231F);
    t.ring = Color::hex(0xD2F36B).alpha(0.35);
    t.font_size = 13.0;
    t.font_size_sm = 12.0;
    t.row_height = 34.0;
    t.radius = 9.0;
    t.radius_sm = 6.0;
    t.radius_lg = 13.0;
    t
}

pub fn appearance(theme: &str) -> Appearance {
    match theme {
        "light" => Appearance::Light,
        "dark" => Appearance::Dark,
        _ => Appearance::System,
    }
}
