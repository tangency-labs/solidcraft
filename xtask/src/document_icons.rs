//! Regenerate the document icons' exports from their SVG masters: the icon a file manager shows for
//! a SolidCraft Part, Assembly, Drawing or Drawing Template file. Packaging copies these files;
//! nothing renders them at run time.
//!
//! A Part, Assembly or Drawing has no master of its own: it is drawn from the UI icon on its start
//! page card, in the icon's light theme colours, so a file looks the same in the file manager as where
//! it is created; the card adds its "+" badge itself. A `.sc` design shows the app icon, and so do
//! its cards. [`check`] (part of `cargo xtask icons`) fails when the exports or the cards no
//! longer match.
//!
//! Each master is drawn at every size the platforms ask for:
//! - Linux, FreeBSD, Nix and the Flatpak: hicolor `mimetypes` PNGs named after the type's icon
//!   (`io.tangencylabs.solidcraft.part`), which the shared-mime-info file names.
//! - Windows: one `.ico` per type with PNG images, the sizes the installer icon has.
//! - macOS: one `.icns` per type with PNG images, the bundle's document type icon.
use std::path::Path;

/// The UI icon masters, and the variants the app draws at [`SMALL`] pixels and below.
const UI_MASTERS: &str = "crates/look/icons/design/svg/model";
const UI_SMALL: &str = "crates/look/icons/design/svg/small";
/// The colour roles and the accent each UI icon takes, as the app reads them.
const PALETTE: &str = "crates/color/inputs/palette.toml";
/// The largest size that uses a small variant, as in the app (`IconSet::doc`, `crates/ui-kit`).
const SMALL: u32 = 24;
/// The start page, whose cards name the UI icons.
const START_PAGE: &str = "crates/ui-egui/src/home.rs";

/// The cards that make a `.sc` design, which shows the app icon (`app_icons`): they draw that mark.
const DESIGN_CARDS: [&str; 2] = ["home:new_mm", "home:new_inches"];

/// Where a document icon's artwork comes from.
enum Art {
    /// The start page card with this id, and the UI icon it shows.
    Card { id: &'static str, icon: &'static str },
    /// A master of its own in `assets/icons/documents/source`: no card creates this type.
    Own,
}

/// The document types: the exports' name, the hicolor icon name and the artwork.
const KINDS: [(&str, &str, Art); 4] = [
    ("part", "io.tangencylabs.solidcraft.part", Art::Card { id: "home:new_part", icon: "box" }),
    ("assembly", "io.tangencylabs.solidcraft.assembly", Art::Card { id: "home:new_assembly", icon: "component" }),
    ("drawing", "io.tangencylabs.solidcraft.drawing", Art::Card { id: "home:new_drawing_file", icon: "drawing_file" }),
    ("drawing-template", "io.tangencylabs.solidcraft.drawing-template", Art::Own),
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

/// Write every export.
pub fn run(root: &Path) -> Result<(), String> {
    // Draw everything before replacing any export, so a bad master leaves the old set whole.
    for (relative, bytes) in exports(root)? {
        let target = root.join(relative);
        if let Some(dir) = target.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        std::fs::write(&target, bytes).map_err(|e| format!("{}: {e}", target.display()))?;
    }
    Ok(())
}

/// Fail when a start page card shows another icon than its file type, or when a committed export
/// is not what its master draws now.
pub fn check(root: &Path) -> Result<(), String> {
    let page = std::fs::read_to_string(root.join(START_PAGE)).map_err(|e| format!("{START_PAGE}: {e}"))?;
    for (name, _, art) in &KINDS {
        if let Art::Card { id, icon } = art
            && !card_shows(&page, id, &format!("Kit(\"{icon}\")"))
        {
            return Err(format!(
                "document icons: the {name} file icon is drawn from `{icon}`, but the start page card `{id}` ({START_PAGE}) does not show that icon; \
                 name the card's icon in KINDS (xtask/src/document_icons.rs) and run `cargo xtask document-icons`"
            ));
        }
    }
    if let Some(id) = DESIGN_CARDS.iter().find(|id| !card_shows(&page, id, "Paint(&design_icon)")) {
        return Err(format!("document icons: the start page card `{id}` ({START_PAGE}) does not show the app icon, as the .sc file it makes does"));
    }
    if !page.contains("solidcraft_viewport::app_icon::rgba(") {
        return Err(format!("document icons: `design_icon` ({START_PAGE}) does not draw the app icon's own mark (crates/viewport/src/app_icon.rs)"));
    }
    for (relative, bytes) in exports(root)? {
        let committed = std::fs::read(root.join(&relative)).map_err(|e| format!("{relative}: {e}"))?;
        if !same_images(&committed, &bytes)? {
            return Err(format!("document icons: {relative} is not what its master draws; run `cargo xtask document-icons` and commit the exports"));
        }
    }
    Ok(())
}

/// Whether the start page's source gives the card `id` the picture `icon` (its next field) with the
/// "+" badge.
fn card_shows(page: &str, id: &str, icon: &str) -> bool {
    let packed: String = page.chars().filter(|c| !c.is_whitespace()).collect();
    packed.contains(&format!("(\"{id}\",Icon::New(&Icon::{icon}),"))
}

/// Every export, drawn from its master: the path from the repository root, and the file's bytes.
fn exports(root: &Path) -> Result<Vec<(String, Vec<u8>)>, String> {
    let base = "assets/icons/documents";
    let palette = std::fs::read_to_string(root.join(PALETTE)).map_err(|e| format!("{PALETTE}: {e}"))?;
    let palette: toml::Table = palette.parse().map_err(|e| format!("{PALETTE}: {e}"))?;
    let mut exports = Vec::new();
    for (name, icon, art) in &KINDS {
        let (master, small) = match art {
            Art::Card { icon, .. } => {
                let colours = light_colours(&palette, icon)?;
                let load = |path: String| load(root, &path, |svg| painted(svg, &colours));
                let small = format!("{UI_SMALL}/{icon}.svg");
                (load(format!("{UI_MASTERS}/{icon}.svg"))?, root.join(&small).exists().then(|| load(small)).transpose()?)
            }
            Art::Own => (load(root, &format!("{base}/source/{name}.svg"), str::to_owned)?, None),
        };
        let draw = |size: u32| png(small.as_ref().filter(|_| size <= SMALL).unwrap_or(&master), size);
        for size in LINUX {
            exports.push((format!("{base}/linux/exports/hicolor/{size}x{size}/mimetypes/{icon}.png"), draw(size)?));
        }
        let images = WINDOWS.iter().map(|&size| Ok((size, draw(size)?))).collect::<Result<Vec<_>, String>>()?;
        exports.push((format!("{base}/windows/exports/{name}.ico"), ico(&images)?));
        let entries = MACOS.iter().map(|&(kind, size)| Ok((*kind, draw(size)?))).collect::<Result<Vec<_>, String>>()?;
        exports.push((format!("{base}/macos/exports/{name}.icns"), icns(&entries)?));
    }
    Ok(exports)
}

/// Read the master at `path` (from the repository root), `edit` its source and parse it.
fn load(root: &Path, path: &str, edit: impl Fn(&str) -> String) -> Result<resvg::usvg::Tree, String> {
    let svg = std::fs::read_to_string(root.join(path)).map_err(|e| format!("{path}: {e}"))?;
    parse(edit(&svg).as_bytes()).map_err(|e| format!("{path}: {e}"))
}

/// What the app paints a UI icon with in the light theme: each colour role's identifier in the
/// masters, and its value from the icon's accent or else the base palette.
fn light_colours(palette: &toml::Table, icon: &str) -> Result<Vec<(String, String)>, String> {
    let table = |name: &str| palette.get(name).and_then(toml::Value::as_table).ok_or(format!("{PALETTE}: no [{name}]"));
    let listed = |icons: &toml::Value| icons.as_array().is_some_and(|icons| icons.iter().any(|i| i.as_str() == Some(icon)));
    let accent = table("icon-accents")?.iter().find(|(_, icons)| listed(icons)).map(|(accent, _)| accent);
    let ramp = accent.map(|accent| table("accents")?.get(accent).ok_or(format!("{PALETTE}: no accent {accent}"))).transpose()?;
    let mut colours = Vec::new();
    for (role, base) in table("roles")? {
        let text = |value: &toml::Value, key: &str| value.get(key).and_then(toml::Value::as_str).map(str::to_owned);
        let own = ramp.and_then(|ramp| ramp.get(role));
        // A role with `use` follows another role of the same accent.
        let own = own.map(|value| text(value, "use").and_then(|other| ramp?.get(other)).unwrap_or(value));
        let light = text(own.unwrap_or(base), "light").ok_or(format!("{PALETTE}: {role} has no light colour"))?;
        // `line` is `currentColor` in the masters; its source repeats `ink`'s.
        let source = text(base, "source").ok_or(format!("{PALETTE}: {role} has no source"))?;
        if role != "line" {
            colours.push((source, light));
        }
    }
    Ok(colours)
}

/// A master's source with each role's identifier replaced by its colour.
fn painted(svg: &str, colours: &[(String, String)]) -> String {
    // Each colour is looked up once, so a role's new colour is never taken for another role.
    let mut painted = String::new();
    for (i, piece) in svg.split('#').enumerate() {
        let role = colours.iter().find_map(|(source, light)| Some((light, piece.strip_prefix(source.strip_prefix('#')?)?)));
        match role {
            _ if i == 0 => painted.push_str(piece),
            Some((light, rest)) => painted.extend([light.as_str(), rest]),
            None => painted.extend(["#", piece]),
        }
    }
    painted
}

/// Whether two exports hold the same pictures. Another processor may round an edge pixel
/// differently, so a channel may differ by 2 of 255.
fn same_images(a: &[u8], b: &[u8]) -> Result<bool, String> {
    let (a, b) = (images(a)?, images(b)?);
    Ok(a.len() == b.len()
        && a.iter()
            .zip(&b)
            .all(|((size_a, a), (size_b, b))| size_a == size_b && a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.abs_diff(*b) <= 2)))
}

/// A decoded image: its width and height, and its pixels.
type Image = ((u32, u32), Vec<u8>);

/// The PNG images in a `.png`, `.ico` or `.icns` export.
fn images(file: &[u8]) -> Result<Vec<Image>, String> {
    const SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
    let starts = file.windows(SIGNATURE.len()).enumerate().filter(|(_, bytes)| *bytes == SIGNATURE).map(|(at, _)| at);
    starts
        .map(|at| {
            let mut reader = png::Decoder::new(std::io::Cursor::new(&file[at..])).read_info().map_err(|e| e.to_string())?;
            let mut pixels = vec![0; reader.output_buffer_size().ok_or("image too large")?];
            let info = reader.next_frame(&mut pixels).map_err(|e| e.to_string())?;
            pixels.truncate(info.buffer_size());
            Ok(((info.width, info.height), pixels))
        })
        .collect()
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

    /// The committed exports and the start page cards match, and `check` notices when either changes.
    #[test]
    fn file_icons_are_the_start_page_icons() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        check(root).unwrap();
        let page = "(\n    \"home:new_part\",\n    Icon::New(&Icon::Kit(\"box\")),\n    title)";
        assert!(card_shows(page, "home:new_part", "Kit(\"box\")"));
        assert!(!card_shows(page, "home:new_part", "Kit(\"component\")"));
        let read = |name: &str| std::fs::read(root.join(format!("assets/icons/documents/windows/exports/{name}.ico"))).unwrap();
        assert_eq!(images(&read("part")).unwrap().iter().map(|(size, _)| size.0).collect::<Vec<_>>(), WINDOWS);
        assert!(!same_images(&read("part"), &read("assembly")).unwrap());
    }

    /// Each role is painted once: a role's new colour is not taken for another role's identifier.
    #[test]
    fn a_master_is_painted_in_the_palettes_colours() {
        let master = "<path fill=\"#aaaaaa\" stroke=\"#bbbbbb\" mask=\"url(#cut)\"/>";
        let colours = [("#aaaaaa", "#bbbbbb"), ("#bbbbbb", "#cccccc")].map(|(source, light)| (source.to_owned(), light.to_owned()));
        assert_eq!(painted(master, &colours), "<path fill=\"#bbbbbb\" stroke=\"#cccccc\" mask=\"url(#cut)\"/>");
    }
}
