//! Draws a version number to go after the logo (`assets/lyra_logo.png`): the
//! same lettering at the same size, on the same baseline, in the same colours
//! (blue, or orange on brown for an unstable version), with the same outline
//! and shadow.

use std::fmt::Write as _;

use skrifa::instance::{LocationRef, Size};
use skrifa::outline::{DrawSettings, OutlinePen};
use skrifa::{FontRef, MetadataProvider};

const FONT: &[u8] = include_bytes!("../../ui/fonts/InstrumentSerif-Italic.ttf");

// Measured on the logo, in its pixels. `LogoVersion` in ui/widgets.slint
// places the two pictures by the same numbers.
const HEIGHT: f32 = 1443.0;
const BASELINE: f32 = 1050.0;
/// Pixels per font unit: the "L" is 720 units and 938 pixels tall.
const SCALE: f32 = 1.303;
/// How far the outline reaches past the lettering.
const OUTLINE: f32 = 60.0;
/// Room left and right of the lettering, for the outline.
const MARGIN: f32 = OUTLINE + 10.0;

/// Longer versions are cut short and end in "…", so nothing odd in a release's
/// name can stretch the page. Three numbers of nine digits still fit.
const MAX_CHARS: usize = 29;

struct Colors {
    /// The outline from top to bottom, and the shadow, as on the logo.
    back: [&'static str; 2],
    shadow: &'static str,
    /// The number from top to bottom.
    front: [&'static str; 2],
}

const STABLE: Colors = Colors { back: ["#25488C", "#122452"], shadow: "#020a20", front: ["#F0F6FF", "#B0D1F9"] };
const UNSTABLE: Colors = Colors { back: ["#8C3A14", "#561F0E"], shadow: "#1a0600", front: ["#FFAA55", "#FF8537"] };

/// `version` as an SVG picture as tall as the logo, in the colours of a stable
/// or an unstable version. Empty if there's nothing to draw.
pub fn version_svg(version: &str, unstable: bool) -> Option<String> {
    let Colors { back, shadow, front } = if unstable { UNSTABLE } else { STABLE };
    let font = FontRef::new(FONT).ok()?;
    let charmap = font.charmap();
    let outlines = font.outline_glyphs();
    let metrics = font.glyph_metrics(Size::unscaled(), LocationRef::default());

    let cut = version.chars().count() > MAX_CHARS;
    let shown = version.chars().take(if cut { MAX_CHARS - 1 } else { MAX_CHARS });
    let mut pen = Pen::default();
    for c in shown.chain(cut.then_some('…')) {
        let Some(glyph) = charmap.map(c) else { continue };
        if let Some(outline) = outlines.get(glyph) {
            outline.draw(DrawSettings::unhinted(Size::unscaled(), LocationRef::default()), &mut pen).ok()?;
        }
        pen.x += metrics.advance_width(glyph).unwrap_or_default();
    }
    if pen.commands.is_empty() {
        return None;
    }

    let left = pen.commands.iter().flat_map(|(_, points)| points).map(|p| p.0).fold(f32::MAX, f32::min);
    let right = pen.commands.iter().flat_map(|(_, points)| points).map(|p| p.0).fold(f32::MIN, f32::max);
    let width = (right - left) * SCALE + 2.0 * MARGIN;
    // Placed by moving the points rather than with a transform: the colours
    // run from top to bottom of the picture, exactly as on the logo.
    let mut path = String::new();
    for (command, points) in &pen.commands {
        path.push(*command);
        for (x, y) in points {
            let _ = write!(path, "{:.1} {:.1} ", (x - left) * SCALE + MARGIN, BASELINE - y * SCALE);
        }
    }
    Some(format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{width:.0}" height="{HEIGHT}" viewBox="0 0 {width:.0} {HEIGHT}">
<defs>
<linearGradient id="back" gradientUnits="userSpaceOnUse" x1="0" y1="52" x2="0" y2="1390"><stop offset="0" stop-color="{}"/><stop offset="1" stop-color="{}"/></linearGradient>
<linearGradient id="front" gradientUnits="userSpaceOnUse" x1="0" y1="112" x2="0" y2="{BASELINE}"><stop offset="0" stop-color="{}"/><stop offset="1" stop-color="{}"/></linearGradient>
<filter id="shadow" x="-20%" y="-20%" width="140%" height="150%"><feDropShadow dx="0" dy="14" stdDeviation="10" flood-color="{shadow}" flood-opacity="0.45"/></filter>
<path id="text" d="{path}"/>
</defs>
<use href="#text" fill="url(#back)" stroke="url(#back)" stroke-width="{stroke}" stroke-linejoin="round"/>
<g filter="url(#shadow)"><use href="#text" fill="url(#front)"/></g>
</svg>"##,
        back[0],
        back[1],
        front[0],
        front[1],
        stroke = OUTLINE * 2.0,
    ))
}

/// The same as a picture for the interface; an empty one for no version.
pub fn version_image(version: &str, unstable: bool) -> slint::Image {
    version_svg(version, unstable).and_then(|svg| slint::Image::load_from_svg_data(svg.as_bytes()).ok()).unwrap_or_default()
}

/// Collects the letters' outlines, one after the other, in font units.
#[derive(Default)]
struct Pen {
    /// SVG path commands with their points
    commands: Vec<(char, Vec<(f32, f32)>)>,
    /// where the current letter starts
    x: f32,
}

impl Pen {
    fn add(&mut self, command: char, points: &[(f32, f32)]) {
        self.commands.push((command, points.iter().map(|(x, y)| (x + self.x, *y)).collect()));
    }
}

impl OutlinePen for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.add('M', &[(x, y)]);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.add('L', &[(x, y)]);
    }

    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        self.add('Q', &[(cx, cy), (x, y)]);
    }

    fn curve_to(&mut self, ax: f32, ay: f32, bx: f32, by: f32, x: f32, y: f32) {
        self.add('C', &[(ax, ay), (bx, by), (x, y)]);
    }

    fn close(&mut self) {
        self.add('Z', &[]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn width(svg: &str) -> f32 {
        svg.split_once("width=\"").unwrap().1.split_once('"').unwrap().0.parse().unwrap()
    }

    #[test]
    fn draws_every_kind_of_version() {
        for version in ["0.8.0", "0.10.12", "1.0.0-beta.2", "2.0.0-rc.1+build5"] {
            let svg = version_svg(version, false).unwrap();
            assert!(slint::Image::load_from_svg_data(svg.as_bytes()).is_ok(), "{version}");
            // one shape or more for every character
            assert!(svg.matches('M').count() >= version.len(), "{version}");
        }
        assert!(width(&version_svg("0.10.0", false).unwrap()) > width(&version_svg("0.9.0", false).unwrap()));
    }

    #[test]
    fn nothing_to_draw() {
        assert!(version_svg("", false).is_none());
        // letters the font doesn't have are left out
        assert!(version_svg("版本", false).is_none());
        assert_eq!(version_svg("0版.8", false), version_svg("0.8", false));
    }

    #[test]
    fn odd_versions_stay_short_and_harmless() {
        let long = version_svg(&"9".repeat(5000), false).unwrap();
        assert_eq!(Some(long), version_svg(&("9".repeat(MAX_CHARS - 1) + "…"), false));
        // the longest that's shown whole
        let longest = ["9".repeat(9), "9".repeat(9), "9".repeat(9)].join(".");
        assert_eq!(longest.len(), MAX_CHARS);
        assert_ne!(version_svg(&longest, false), version_svg(&(longest[..MAX_CHARS - 1].to_string() + "…"), false));
        // drawn as shapes, never copied into the picture
        assert!(!version_svg("\"/><script>", false).unwrap().contains("script"));
    }
}
