//! The print bridges of a body's record ([`print_bridges`]): where, printing along a direction,
//! a hole's first layer would hang in the air, and the one-layer floor that lets a slicer bridge
//! it. The kernel does the work on the record's exact faces
//! ([`solidcore::eval::print_bridges`]); the record reaches it through `solidcore-convert` once,
//! and nothing here computes: it carries the kernel's numbers into planes and outlines.

use solidcore::eval::print_bridges as k;
use solidcore_convert::{record_vec3, vec3};
use solidcore_record::brep::Brep;
use solidcore_record::profile::{Loop2, Region2, Seg2};
use solidcore_record::{Plane, Vec2, Vec3};

use super::query::kernel_record;

pub use solidcore_record::print_bridges::{Finding, Kind};

/// The overhangs of `record` that want a floor when its layers stack along `direction` (any
/// length; it is normalised): a step with a smaller hole continuing upward from it, and the
/// round roof of a horizontal hole, in face order. Each says its faces by their index in the
/// record, the plane its floor starts in (normal along `direction`) and the outline to extrude
/// one layer along it.
///
/// # Errors
/// The kernel's refusal: `direction` is not a finite, non-zero vector, or the body has more
/// than 20000 faces.
pub fn print_bridges(record: &Brep, direction: Vec3) -> crate::Result<Vec<Finding>> {
    let found = k::find(&kernel_record(record), vec3(direction)).map_err(crate::error::status)?;
    Ok(found.iter().map(one).collect())
}

/// One kernel finding as this module's: its plane and its outline.
fn one(f: &k::Finding) -> Finding {
    let plane = Plane {
        origin: record_vec3(f.origin),
        x: record_vec3(f.x),
        y: record_vec3(f.y),
    };
    let (kind, profile) = match f.kind {
        k::Kind::Step => (
            Kind::Step,
            Region2 {
                outer: Loop2::circle(Vec2::ZERO, f.radius),
                holes: Vec::new(),
            },
        ),
        k::Kind::Roof => (Kind::Roof, strip(f.length, f.width)),
    };
    Finding {
        kind,
        face: f.face,
        wall: f.wall,
        plane,
        profile,
        radius: f.radius,
        room: f.room,
    }
}

/// The rectangle `length` by `width` centred on the plane's origin, counter-clockwise.
fn strip(length: f64, width: f64) -> Region2 {
    let (a, b) = (length / 2.0, width / 2.0);
    let corner = |x: f64, y: f64| Vec2::new(x, y);
    let line = |p: Vec2, q: Vec2| Seg2::Line { a: p, b: q };
    let (p0, p1, p2, p3) = (corner(-a, -b), corner(a, -b), corner(a, b), corner(-a, b));
    Region2 {
        outer: Loop2 {
            segs: vec![line(p0, p1), line(p1, p2), line(p2, p3), line(p3, p0)],
        },
        holes: Vec::new(),
    }
}
