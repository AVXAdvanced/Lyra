//! Renders an SVG icon to the files the platforms need:
//!
//!     cargo run --example render_icon -- assets/lyra_mac.svg assets/lyra_mac.png
//!     cargo run --example render_icon -- assets/lyra_win_lin.svg assets/lyra_win_lin.ico
//!
//! A `.png` is 1024×1024, the largest size macOS uses. An `.ico` (the Windows
//! executable's icon) holds every size Windows asks for, each drawn from the
//! SVG at that size rather than scaled down, so small ones stay sharp.
//!
//! Uses resvg, the same renderer Slint uses for SVGs, so it draws exactly
//! what the app shows.

use std::process::ExitCode;

use resvg::{tiny_skia, usvg};

const PNG_SIZE: u32 = 1024;
const ICO_SIZES: [u32; 7] = [16, 24, 32, 48, 64, 128, 256];

type Error = Box<dyn std::error::Error>;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [svg, out] = args.as_slice() else {
        eprintln!("usage: render_icon <input.svg> <output.png|output.ico>");
        return ExitCode::FAILURE;
    };
    let result = std::fs::read(svg).map_err(Error::from).and_then(|data| {
        let tree = usvg::Tree::from_data(&data, &usvg::Options::default())?;
        let bytes = if out.ends_with(".ico") { ico(&tree)? } else { render(&tree, PNG_SIZE)? };
        Ok(std::fs::write(out, bytes)?)
    });
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("render_icon: {e}");
            ExitCode::FAILURE
        }
    }
}

/// The SVG drawn at `size`×`size`, as PNG bytes.
fn render(tree: &usvg::Tree, size: u32) -> Result<Vec<u8>, Error> {
    let mut pixmap = tiny_skia::Pixmap::new(size, size).ok_or("couldn't allocate the image")?;
    let s = tree.size();
    let transform = tiny_skia::Transform::from_scale(size as f32 / s.width(), size as f32 / s.height());
    resvg::render(tree, transform, &mut pixmap.as_mut());
    Ok(pixmap.encode_png()?)
}

/// An ICO file with a PNG image per size (supported since Windows Vista).
fn ico(tree: &usvg::Tree) -> Result<Vec<u8>, Error> {
    let images = ICO_SIZES.iter().map(|&size| render(tree, size).map(|png| (size, png))).collect::<Result<Vec<_>, _>>()?;

    let mut out = Vec::new();
    // header: reserved, type 1 (icon), image count
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&(images.len() as u16).to_le_bytes());

    let mut offset = 6 + 16 * images.len();
    for (size, png) in &images {
        // 256 is written as 0
        let side = if *size >= 256 { 0 } else { *size as u8 };
        out.extend_from_slice(&[side, side, 0, 0]); // width, height, no palette, reserved
        out.extend_from_slice(&1u16.to_le_bytes()); // colour planes
        out.extend_from_slice(&32u16.to_le_bytes()); // bits per pixel
        out.extend_from_slice(&(png.len() as u32).to_le_bytes());
        out.extend_from_slice(&(offset as u32).to_le_bytes());
        offset += png.len();
    }
    for (_, png) in &images {
        out.extend_from_slice(png);
    }
    Ok(out)
}
