//! Pictures drawn as icons in their own colours: another app's icon, as its SVG draws it, not in
//! the set's colour roles. A picture is named like a master and drawn by every painter; one set
//! again under its name replaces it.
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::MAX_ADDED_BYTES;

/// A picture's SVG and how many times its name was given one, which tells textures of an earlier
/// picture apart.
struct Picture {
    svg: String,
    revision: u64,
}

fn pictures() -> &'static Mutex<HashMap<&'static str, Picture>> {
    static PICTURES: OnceLock<Mutex<HashMap<&'static str, Picture>>> = OnceLock::new();
    PICTURES.get_or_init(Default::default)
}

/// Draw `svg` (at most [`MAX_ADDED_BYTES`]) wherever the icon `name` is drawn. A name the
/// installed set has as a master is refused, so a picture never replaces the app's artwork.
/// Errors: the SVG is too large or does not read, or the name is taken.
pub fn set_picture(name: &str, svg: &str) -> Result<(), String> {
    if svg.len() > MAX_ADDED_BYTES {
        return Err(format!("larger than {} KiB", MAX_ADDED_BYTES / 1024));
    }
    if name.is_empty() || !super::installed().resolve(name).placeholder {
        return Err(format!("the name {name} is taken"));
    }
    tree(svg)?;
    let mut pictures = pictures().lock().map_err(|_| "unavailable")?;
    match pictures.get_mut(name) {
        Some(kept) if kept.svg != svg => {
            kept.svg = svg.to_owned();
            kept.revision += 1;
        }
        Some(_) => {}
        None => {
            pictures.insert(Box::leak(name.to_owned().into_boxed_str()), Picture { svg: svg.to_owned(), revision: 0 });
        }
    }
    Ok(())
}

/// The picture named `name`, with the name as kept and its revision.
pub(super) fn named(name: &str) -> Option<(&'static str, u64)> {
    let pictures = pictures().lock().ok()?;
    pictures.get_key_value(name).map(|(k, p)| (*k, p.revision))
}

/// The picture named `name` drawn `px` pixels square, its shape kept and centred.
pub(super) fn render(name: &str, px: u32) -> Option<egui::ColorImage> {
    let svg = pictures().lock().ok()?.get(name)?.svg.clone();
    let tree = tree(&svg).ok()?;
    let size = tree.size();
    let scale = px as f32 / size.width().max(size.height());
    let offset = ((px as f32 - size.width() * scale) / 2.0, (px as f32 - size.height() * scale) / 2.0);
    let mut pixmap = resvg::tiny_skia::Pixmap::new(px, px)?;
    let transform = resvg::tiny_skia::Transform::from_scale(scale, scale).post_translate(offset.0, offset.1);
    resvg::render(&tree, transform, &mut pixmap.as_mut());
    Some(egui::ColorImage::from_rgba_premultiplied([px as usize, px as usize], pixmap.data()))
}

/// The SVG read, with nothing outside it: an `<image>` naming a file or address draws nothing.
fn tree(svg: &str) -> Result<resvg::usvg::Tree, String> {
    let mut options = resvg::usvg::Options::default();
    options.image_href_resolver.resolve_string = Box::new(|_, _| None);
    resvg::usvg::Tree::from_str(svg, &options).map_err(|e| format!("the SVG cannot be read: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SQUARE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><rect width="10" height="10" fill="#ff0000"/></svg>"##;

    /// A picture draws in its own colour, and setting another under its name replaces it.
    #[test]
    fn a_picture_draws_its_own_colours_and_a_new_one_replaces_it() {
        set_picture("test:square", SQUARE).expect("set");
        let (_, first) = named("test:square").expect("named");
        let image = render("test:square", 8).expect("drawn");
        assert_eq!(image.pixels[27], egui::Color32::from_rgb(255, 0, 0));
        set_picture("test:square", &SQUARE.replace("#ff0000", "#0000ff")).expect("set again");
        assert_eq!(named("test:square").map(|(_, r)| r), Some(first + 1));
        assert_eq!(render("test:square", 8).expect("drawn").pixels[27], egui::Color32::from_rgb(0, 0, 255));
    }

    /// Something that is not an SVG is refused, and the name keeps no picture.
    #[test]
    fn a_picture_that_does_not_read_is_refused() {
        assert!(set_picture("test:broken", "<not svg").is_err());
        assert!(named("test:broken").is_none());
    }
}
