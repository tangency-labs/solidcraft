//! Regenerate the document icons' exports from their SVG masters (`assets/icons/documents/source`):
//! the icon a file manager shows for a SolidCraft Part, Assembly, Drawing or Drawing Template file.
//! Packaging copies these files; nothing renders them at run time.
//!
//! Each master is drawn at every size the platforms ask for:
//! - Linux, FreeBSD, Nix and the Flatpak: hicolor `mimetypes` PNGs named after the type's icon
//!   (`io.tangencylabs.solidcraft.part`), which the shared-mime-info file names.
//! - Windows: one `.ico` per type with PNG images, the sizes the installer icon has.
//! - macOS: one `.icns` per type with PNG images, the bundle's document type icon.
use std::path::Path;

/// The document types: the master's and the exports' name, and the hicolor icon name.
pub const KINDS: [(&str, &str); 4] = [
    ("part", "io.tangencylabs.solidcraft.part"),
    ("assembly", "io.tangencylabs.solidcraft.assembly"),
    ("drawing", "io.tangencylabs.solidcraft.drawing"),
    ("drawing-template", "io.tangencylabs.solidcraft.drawing-template"),
];
/// The hicolor sizes, as the app icon's (`app_icons`).
const LINUX: [u32; 8] = [16, 24, 32, 48, 64, 128, 256, 512];
/// The installer icon's sizes (`assets/README.md`, "Platform bindings").
const WINDOWS: [u32; 9] = [16, 20, 24, 32, 40, 48, 64, 128, 256];
/// The `.icns` PNG entries: each type code and the pixel size it holds.
const MACOS: [(&[u8; 4], u32); 10] = [
    (b"icp4", 16),
    (b"icp5", 32),
    (b"icp6", 64),
    (b"ic07", 128),
    (b"ic08", 256),
    (b"ic09", 512),
    (b"ic10", 1024),
    (b"ic11", 32),
    (b"ic12", 64),
    (b"ic13", 256),
];

pub fn run(root: &Path) -> Result<(), String> {
    let base = root.join("assets/icons/documents");
    // Draw everything before replacing any export, so a bad master leaves the old set whole.
    let mut exports: Vec<(String, Vec<u8>)> = Vec::new();
    for (name, icon) in KINDS {
        let master = base.join("source").join(format!("{name}.svg"));
        let svg = std::fs::read(&master).map_err(|e| format!("{}: {e}", master.display()))?;
        let tree = parse(&svg).map_err(|e| format!("{}: {e}", master.display()))?;
        for size in LINUX {
            exports.push((format!("linux/exports/hicolor/{size}x{size}/mimetypes/{icon}.png"), png(&tree, size)?));
        }
        let images = WINDOWS.iter().map(|&size| Ok((size, png(&tree, size)?))).collect::<Result<Vec<_>, String>>()?;
        exports.push((format!("windows/exports/{name}.ico"), ico(&images)?));
        let entries = MACOS.iter().map(|&(kind, size)| Ok((*kind, png(&tree, size)?))).collect::<Result<Vec<_>, String>>()?;
        exports.push((format!("macos/exports/{name}.icns"), icns(&entries)?));
    }
    for (relative, bytes) in exports {
        let target = base.join(relative);
        if let Some(dir) = target.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        std::fs::write(&target, bytes).map_err(|e| format!("{}: {e}", target.display()))?;
    }
    Ok(())
}

fn parse(svg: &[u8]) -> Result<resvg::usvg::Tree, String> {
    resvg::usvg::Tree::from_data(svg, &resvg::usvg::Options::default()).map_err(|e| e.to_string())
}

/// The master drawn `size` pixels square, as a PNG with straight alpha.
fn png(tree: &resvg::usvg::Tree, size: u32) -> Result<Vec<u8>, String> {
    let mut pixmap = resvg::tiny_skia::Pixmap::new(size, size).ok_or("icon size must not be 0")?;
    let view = tree.size();
    let scale = size as f32 / view.width().max(view.height());
    resvg::render(tree, resvg::tiny_skia::Transform::from_scale(scale, scale), &mut pixmap.as_mut());
    let rgba: Vec<u8> = pixmap
        .pixels()
        .iter()
        .flat_map(|p| {
            let c = p.demultiply();
            [c.red(), c.green(), c.blue(), c.alpha()]
        })
        .collect();
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, size, size);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
    writer.write_image_data(&rgba).map_err(|e| e.to_string())?;
    writer.finish().map_err(|e| e.to_string())?;
    Ok(out)
}

/// An `.ico` of PNG images (Windows Vista and later read them at every size).
fn ico(images: &[(u32, Vec<u8>)]) -> Result<Vec<u8>, String> {
    let count = u16::try_from(images.len()).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    out.extend_from_slice(&[0, 0, 1, 0]);
    out.extend_from_slice(&count.to_le_bytes());
    let mut offset = 6 + 16 * images.len();
    for (size, data) in images {
        // A width or height of 256 is written as 0.
        let side = u8::try_from(*size).unwrap_or(0);
        out.extend_from_slice(&[side, side, 0, 0]);
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&32u16.to_le_bytes());
        out.extend_from_slice(&u32::try_from(data.len()).map_err(|e| e.to_string())?.to_le_bytes());
        out.extend_from_slice(&u32::try_from(offset).map_err(|e| e.to_string())?.to_le_bytes());
        offset += data.len();
    }
    for (_, data) in images {
        out.extend_from_slice(data);
    }
    Ok(out)
}

/// An `.icns` of PNG entries: `icns`, the file's length, then each entry's type, length and data.
fn icns(entries: &[([u8; 4], Vec<u8>)]) -> Result<Vec<u8>, String> {
    let mut body = Vec::new();
    for (kind, data) in entries {
        body.extend_from_slice(kind);
        body.extend_from_slice(&u32::try_from(data.len() + 8).map_err(|e| e.to_string())?.to_be_bytes());
        body.extend_from_slice(data);
    }
    let mut out = b"icns".to_vec();
    out.extend_from_slice(&u32::try_from(body.len() + 8).map_err(|e| e.to_string())?.to_be_bytes());
    out.extend_from_slice(&body);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The containers' headers: an `.ico` directory entry per image, offsets past the directory;
    /// an `.icns` length that is the whole file's.
    #[test]
    fn ico_and_icns_headers_describe_their_images() {
        let ico = ico(&[(16, vec![1; 10]), (256, vec![2; 20])]).unwrap();
        assert_eq!(&ico[..6], &[0, 0, 1, 0, 2, 0]);
        assert_eq!(ico[6], 16);
        assert_eq!(ico[22], 0, "256 is written as 0");
        assert_eq!(u32::from_le_bytes(ico[18..22].try_into().unwrap()), 38);
        assert_eq!(ico.len(), 38 + 30);
        let icns = icns(&[(*b"icp4", vec![7; 12])]).unwrap();
        assert_eq!(&icns[..4], b"icns");
        assert_eq!(u32::from_be_bytes(icns[4..8].try_into().unwrap()) as usize, icns.len());
        assert_eq!(&icns[8..12], b"icp4");
        assert_eq!(u32::from_be_bytes(icns[12..16].try_into().unwrap()), 20);
    }
}
