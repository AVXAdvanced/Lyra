//! Draws a version number to go after the logo (`assets/lyra_logo.png`): the
//! same lettering at the same size, on the same baseline, with the same navy
//! outline and shadow (brown in a beta, as on its orange logo). The number
//! itself is near white rather than gold, so it stands apart from the name.

use std::fmt::Write as _;

use skrifa::instance::{LocationRef, Size};
use skrifa::outline::{DrawSettings, OutlinePen};
use skrifa::{FontRef, MetadataProvider};

use super::build_info::BETA;

const FONT: &[u8] = include_bytes!("../../ui/fonts/InstrumentSerif-Italic.ttf");

// Measured on the logo, in its pixels. `LogoVersion` in ui/widgets.slint
// places the two pictures by the same numbers.
const HEIGHT: f32 = 1443.0;
const BASELINE: f32 = 1050.0;
/// Pixels per font unit: the "L" is 720 units and 938 pixels tall.
const SCALE: f32 = 1.303;
/// The outline from top to bottom, and the shadow, as on the logo.
const BACK: [&str; 2] = if BETA { ["#8C3A14", "#561F0E"] } else { ["#2C3A70", "#151C3D"] };
const SHADOW: &str = if BETA { "#1a0600" } else { "#04071a" };
/// The number from top to bottom.
const FRONT: [&str; 2] = if BETA { ["#FFFFFF", "#F7E8DC"] } else { ["#FFFFFF", "#DCE4F7"] };
/// How far the outline reaches past the lettering.
const OUTLINE: f32 = 60.0;
/// Room left and right of the lettering, for the outline.
const MARGIN: f32 = OUTLINE + 10.0;

/// Longer versions are cut short, so nothing odd in a release's name can
/// stretch the page.
const MAX_CHARS: usize = 24;

/// `version` as an SVG picture as tall as the logo. Empty if there's nothing
/// to draw.
pub fn version_svg(version: &str) -> Option<String> {
    let font = FontRef::new(FONT).ok()?;
    let charmap = font.charmap();
    let outlines = font.outline_glyphs();
    let metrics = font.glyph_metrics(Size::unscaled(), LocationRef::default());

    let mut pen = Pen::default();
    for c in version.chars().take(MAX_CHARS) {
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
<filter id="shadow" x="-20%" y="-20%" width="140%" height="150%"><feDropShadow dx="0" dy="14" stdDeviation="10" flood-color="{SHADOW}" flood-opacity="0.45"/></filter>
<path id="text" d="{path}"/>
</defs>
<use href="#text" fill="url(#back)" stroke="url(#back)" stroke-width="{stroke}" stroke-linejoin="round"/>
<g filter="url(#shadow)"><use href="#text" fill="url(#front)"/></g>
</svg>"##,
        BACK[0],
        BACK[1],
        FRONT[0],
        FRONT[1],
        stroke = OUTLINE * 2.0,
    ))
}

/// The same as a picture for the interface; an empty one for no version.
pub fn version_image(version: &str) -> slint::Image {
    version_svg(version).and_then(|svg| slint::Image::load_from_svg_data(svg.as_bytes()).ok()).unwrap_or_default()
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
            let svg = version_svg(version).unwrap();
            assert!(slint::Image::load_from_svg_data(svg.as_bytes()).is_ok(), "{version}");
            // one shape or more for every character
            assert!(svg.matches('M').count() >= version.len(), "{version}");
        }
        assert!(width(&version_svg("0.10.0").unwrap()) > width(&version_svg("0.9.0").unwrap()));
    }

    #[test]
    fn nothing_to_draw() {
        assert!(version_svg("").is_none());
        // letters the font doesn't have are left out
        assert!(version_svg("版本").is_none());
        assert_eq!(version_svg("0版.8"), version_svg("0.8"));
    }

    #[test]
    fn odd_versions_stay_short_and_harmless() {
        let long = version_svg(&"9".repeat(5000)).unwrap();
        assert_eq!(Some(long), version_svg(&"9".repeat(MAX_CHARS)));
        // drawn as shapes, never copied into the picture
        assert!(!version_svg("\"/><script>").unwrap().contains("script"));
    }
}
