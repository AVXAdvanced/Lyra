//! Accent colours: what each is called in the settings file, and colours
//! written as hex codes. What they look like is in `ui/theme.slint`.

use slint::{Color, ComponentHandle};

use super::{AppWindow, HexColors, TypedColor};

/// In the order of the lists in `ui/theme.slint`, which use the index.
const NAMES: [&str; 12] = [
    "default", "high-contrast", "red", "orange", "yellow", "green", "teal", "blue", "indigo", "purple", "pink", "custom",
];

/// Up to Lyra 0.13 the setting was a number: Brass, Ember, Rose, Iris, Tide
/// and Bone. Each becomes the accent closest to it, except for Brass: it was
/// the default, so it becomes the new one.
const NUMBERED: [&str; 6] = ["default", "orange", "pink", "purple", "teal", "default"];

/// The index of the accent with this name in the settings file.
pub fn index(name: &str) -> i32 {
    let name = name.parse().ok().and_then(|i: usize| NUMBERED.get(i).copied()).unwrap_or(name);
    NAMES.iter().position(|n| *n == name).unwrap_or(0) as i32
}

pub fn name(index: i32) -> &'static str {
    usize::try_from(index).ok().and_then(|i| NAMES.get(i)).unwrap_or(&NAMES[0])
}

/// `#d6a54e` or `#abc`, with or without the `#`.
pub fn parse_hex(text: &str) -> Option<Color> {
    let text = text.trim();
    let digits = text.strip_prefix('#').unwrap_or(text);
    if !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let value = u32::from_str_radix(digits, 16).ok()?;
    let [r, g, b] = match digits.len() {
        6 => [value >> 16, value >> 8 & 0xff, value & 0xff],
        3 => [value >> 8, value >> 4 & 0xf, value & 0xf].map(|digit| digit * 0x11),
        _ => return None,
    };
    Some(Color::from_rgb_u8(r as u8, g as u8, b as u8))
}

pub fn hex(color: Color) -> String {
    format!("#{:02x}{:02x}{:02x}", color.red(), color.green(), color.blue())
}

pub fn connect(ui: &AppWindow) {
    let colors = ui.global::<HexColors>();
    colors.on_format(|color| hex(color).into());
    colors.on_parse(|text| {
        let color = parse_hex(&text);
        TypedColor { valid: color.is_some(), value: color.unwrap_or_default() }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_codes() {
        for text in ["#d6a54e", "D6A54E", "  #d6A54e "] {
            assert_eq!(parse_hex(text).map(hex).as_deref(), Some("#d6a54e"), "{text:?}");
        }
        assert_eq!(parse_hex("#0af").map(hex).as_deref(), Some("#00aaff"));
        for text in ["", "#", "#12", "#1234", "#12345", "#1234567", "#12345g", "##12345", "+12345", "é1234"] {
            assert_eq!(parse_hex(text), None, "{text:?}");
        }
    }

    #[test]
    fn names_and_the_numbers_before_them() {
        for (i, n) in NAMES.iter().enumerate() {
            assert_eq!(index(n), i as i32);
            assert_eq!(name(i as i32), *n);
        }
        assert_eq!(name(index("0")), "default");
        assert_eq!(name(index("1")), "orange");
        assert_eq!(name(index("5")), "default");
        for unknown in ["", "6", "-1", "mauve"] {
            assert_eq!(index(unknown), 0, "{unknown:?}");
        }
        assert_eq!(name(-1), "default");
        assert_eq!(name(99), "default");
    }
}
