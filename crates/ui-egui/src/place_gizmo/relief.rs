//! Image Relief: the marker moves the image's centre across the model, as the picked face point,
//! and the ring turns the image, as Angle (#26741).
//!
//! The marker stands at the picked point, the image's centre, with the face's outward normal
//! there, on a curved face as well as a flat one: the relief's own map says which way the image
//! runs there ([`image_frame`](solidcraft_engine::doc::image_relief::image_frame)). A drag puts the
//! centre where a click on the face would, on any face of a solid or on a mesh body. The ring's grip points the way
//! the image's width runs, and turning it turns the image by as much, counter-clockwise seen from
//! outside as Angle counts, in steps of 5° unless Alt or Ctrl is held. While either works, one
//! image's rectangle is outlined on the face's tangent plane at the centre.

use std::cell::RefCell;
use std::sync::Arc;

use solidcraft_engine::Sel;
use solidcraft_engine::doc::FeatureKind;
use solidcraft_engine::doc::canvas::MAX_CANVAS_BYTES;
use solidcraft_engine::doc::expr::Kind as ValueKind;
use solidcraft_engine::doc::image_relief::{ImageFrame, Mapping, image_frame, image_info};
use solidcraft_engine::geom::Mesh;
use solidcraft_engine::io::vfs;
use solidcraft_kernel::api::record::Vec3;

use super::{Place, PlaceSource, Spec, Turn, angle_of, face_pick, rect, stepped};
use crate::SolveApp;
use crate::dialogs::{Dialog, Kind};
use crate::viewport::Hit;

pub(super) static SPEC: Spec = Spec {
    name: "relief",
    // An image placed by a sketch line is moved by its sketch: there is nothing to drag.
    serves: |app, d| super::on(app) && matches!(d.kind, Kind::ImageRelief { .. }) && d.inputs.get(1).is_none_or(|line| line.items.is_empty()),
    snap_commands: &[],
    move_tip: "Drag to move the image across the model.",
    many: false,
    place: PlaceSource::Own { places, move_to },
    click: None,
    footprint,
    freedom: super::anywhere,
    turn: Some(Turn { tip: "Drag to turn the image in 5° steps. Hold Alt or Ctrl to turn it freely.", reach, angle, set, readout: Some(readout) }),
};

/// Rotation step without a modifier (degrees).
const STEP_DEG: f64 = 5.0;

/// A turn smaller than this (degrees) while Alt or Ctrl frees it is the pointer standing still.
const STILL_DEG: f64 = 0.005;

/// What [`frame`] was asked: the body's drawn mesh (held, so a new mesh at the same address can't
/// pass for it), the face, the centre, the angle, the mapping and the width (which a mesh body's
/// frame looks round).
type FrameKey = (Arc<Mesh>, usize, [u64; 3], u64, bool, u64);

/// An image file by its path, when it was last changed and how long it is: another image saved
/// under the same name is read again. A browser keeps no times, only the length.
type FileKey = (String, Option<(std::time::SystemTime, u64)>, Option<u64>);

thread_local! {
    /// The last frame worked out, by what it was asked: each frame's hooks ask for it several
    /// times, and the map behind it asks the kernel for the face's normal.
    static FRAME: RefCell<Option<(FrameKey, Option<ImageFrame>)>> = const { RefCell::new(None) };
    /// The pixel size of the last image file read, by its path and the file's state when read.
    static PIXELS: RefCell<Option<(FileKey, Option<[u32; 2]>)>> = const { RefCell::new(None) };
}

/// The image's frame as the dialog stands: its centre on the picked face, the outward normal
/// there and the way its width runs. None while no face is picked.
fn frame(app: &SolveApp, d: &Dialog) -> Option<ImageFrame> {
    let Kind::ImageRelief { angle, project, width, .. } = &d.kind else { return None };
    let Sel::Face { body, index, point } = d.inputs.first()?.items.first()? else { return None };
    let world = crate::open_meshing::session_world(&app.session);
    let model = world.body(body)?;
    let angle = read(app, angle, ValueKind::Angle);
    let width = wide(app, width);
    let key: FrameKey = (model.mesh(), *index, [point.x.to_bits(), point.y.to_bits(), point.z.to_bits()], angle.to_bits(), *project, width.to_bits());
    FRAME.with_borrow_mut(|kept| {
        if let Some((k, f)) = kept.as_ref()
            && Arc::ptr_eq(&k.0, &key.0)
            && (k.1, k.2, k.3, k.4, k.5) == (key.1, key.2, key.3, key.4, key.5)
        {
            return *f;
        }
        let mapping = if *project { Mapping::Project } else { Mapping::Wrap };
        let made =
            solidcraft_engine::kernel::guard("image relief frame", || Ok(image_frame(&model.body, *index, *point, angle, mapping, width, None).ok()))
                .ok()
                .flatten();
        *kept = Some((key, made));
        made
    })
}

/// The marker: the image's centre.
fn places(app: &SolveApp, d: &Dialog) -> Vec<Place> {
    frame(app, d).map(|f| Place { key: 0, base: f.centre, n: f.normal }).into_iter().collect()
}

/// Puts the image's centre where a click with `hits` would pick its face. False when nothing
/// there can take it.
fn move_to(app: &SolveApp, d: &mut Dialog, hits: &[Hit], _: usize) -> bool {
    let Some(to) = face_pick(d, &app.session, hits) else { return false };
    let Some(input) = d.inputs.first_mut() else { return false };
    input.items = vec![to];
    d.error = None;
    true
}

/// The image's width and height on the model (mm): the width as its field holds it, the height
/// as the image's shape makes it. None while the image is not known.
fn size(app: &SolveApp, d: &Dialog) -> Option<(f64, f64)> {
    let Kind::ImageRelief { image, width, .. } = &d.kind else { return None };
    let [w, h] = if image.trim().is_empty() {
        // An edit that picks no new file keeps the image saved in the feature.
        let (id, _) = d.editing?;
        let FeatureKind::ImageRelief { image, .. } = &app.session.doc.feature(id)?.kind else { return None };
        image.pixels
    } else {
        PIXELS.with_borrow_mut(|kept| {
            let key: FileKey = (image.clone(), vfs::stamp(image), vfs::len(image).ok());
            if !kept.as_ref().is_some_and(|(k, _)| *k == key) {
                let pixels = vfs::read(image, MAX_CANVAS_BYTES).ok().and_then(|bytes| image_info(&bytes).ok()).map(|(_, w, h)| [w, h]);
                *kept = Some((key, pixels));
            }
            kept.as_ref().and_then(|(_, pixels)| *pixels)
        })?
    };
    let width = wide(app, width);
    (w > 0 && width > 0.0).then(|| (width, width * f64::from(h) / f64::from(w)))
}

/// One image's rectangle about its centre, on the face's tangent plane there.
fn footprint(app: &SolveApp, d: &Dialog, _: Vec3, _: Vec3) -> Vec<Vec3> {
    let (Some(f), Some((w, h))) = (frame(app, d), size(app, d)) else { return Vec::new() };
    rect(f.centre, f.normal, f.x, w * 0.5, h * 0.5)
}

/// Half the image's width.
fn reach(app: &SolveApp, d: &Dialog) -> Option<f64> {
    let Kind::ImageRelief { width, .. } = &d.kind else { return None };
    frame(app, d)?;
    Some(wide(app, width) * 0.5)
}

/// Where the grip stands: the way the image's width runs, about `n`.
fn angle(app: &SolveApp, d: &Dialog, n: Vec3) -> f64 {
    frame(app, d).map_or(0.0, |f| angle_of(f.x, n))
}

/// The readout beside the grip: the Angle as its field holds it.
fn readout(app: &SolveApp, d: &Dialog) -> f64 {
    let Kind::ImageRelief { angle, .. } = &d.kind else { return 0.0 };
    read(app, angle, ValueKind::Angle)
}

/// Turns the image until its width runs where the grip points, at `raw` about `n` (the outward
/// normal, about which Angle counts too): the Angle grows by the turn, the nearer way round, in
/// 5° steps unless `free`, written in degrees without its whole turns.
fn set(app: &SolveApp, d: &mut Dialog, n: Vec3, raw: f64, free: bool) -> f64 {
    let now = angle(app, d, n);
    let turn = nearer(raw - now);
    // A grip not turned half a step from where the image runs leaves the Angle as it is typed.
    if turn.abs() >= (if free { STILL_DEG } else { STEP_DEG / 2.0 }).to_radians()
        && let Kind::ImageRelief { angle: field, .. } = &mut d.kind
    {
        let turned = (read(app, field, ValueKind::Angle) + turn).to_degrees();
        let degrees = (stepped(turned, STEP_DEG, free) % 360.0 * 100.0).round() / 100.0;
        *field = format!("{} deg", if degrees == 0.0 { 0.0 } else { degrees });
    }
    angle(app, d, n)
}

/// An angle taken the nearer way round: within a half turn of none.
fn nearer(turn: f64) -> f64 {
    (turn + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU) - std::f64::consts::PI
}

/// A field's value as the command reads it, in mm or radians; 0 while the field is empty or cannot
/// be read.
fn read(app: &SolveApp, text: &str, kind: ValueKind) -> f64 {
    crate::length_input::eval(&app.session.doc, text, kind).ok().filter(|v| v.is_finite()).unwrap_or(0.0)
}

/// The image's width (mm) as the command reads its field, a bare number in the design's unit.
fn wide(app: &SolveApp, width: &str) -> f64 {
    read(app, width, ValueKind::Length).abs()
}

#[cfg(test)]
#[path = "relief_tests.rs"]
mod tests;
