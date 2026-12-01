//! Slice for Laser / CNC: a solid cut into flat parts to cut from sheet stock, the parts finished
//! for the machine and packed onto sheets.
//!
//! A recipe of kernel calls (`solidcore::flat`): the body's section by planes
//! ([`section::BrepSection`]), the build style that turns the sections into parts
//! ([`slice::make`]), then each part finished and every part packed ([`finish::layout`]). It
//! computes no geometric quantity.
//!
//! Each call answers twice: the outer [`Result`] fails when the session or the kernel does, the
//! inner one when the slicing itself refuses (a setting out of range, nothing to cut, a part that
//! fits on no sheet), with the [`FlatError`] that says which.
//!
//! The settings a slicing starts from are chosen here ([`DEFAULT_SETTINGS`], [`DEFAULT_SHEETS`]
//! and the machines' [`DEFAULT_KERF`] and [`DEFAULT_TOOL_DIAMETER`]); the kernel holds none.

use solidcore::flat::{finish, mesh_section, section, slice};

pub use solidcore::flat::finish::{Machine, Sheet, SheetSettings};
pub use solidcore::flat::slice::{
    Axis, FabResult, FabSettings, Frame, Loose, PartKind, Style, Warning, MAX_DOWELS, MAX_SLICES,
};
pub use solidcore::flat::{FlatError, Shape};

use crate::body::Body;
use crate::session::{with_body, Answer};
use crate::{Error, Result};

/// The slicing settings a slicing starts from: stacked layers along Z from 3 mm sheet.
pub const DEFAULT_SETTINGS: FabSettings = FabSettings {
    style: Style::Stacked,
    axis: Axis::Z,
    thickness: 3.0,
    spacing: 0.0,
    count: 0,
    play: 0.2,
    rod_diameter: 8.0,
    rod_at: None,
    dowels: 2,
    dowel_diameter: 6.0,
    wall: 4.0,
    plate_margin: 10.0,
    guide_outline: true,
    min_area: 4.0,
    chord: 0.01,
    mesh_gap: None,
    loose: Loose::Keep,
};

/// A laser's kerf when none is given (mm).
pub const DEFAULT_KERF: f64 = 0.15;

/// A CNC router bit's diameter when none is given (mm): an eighth of an inch.
pub const DEFAULT_TOOL_DIAMETER: f64 = 3.175;

/// The sheets and machine a layout starts from: 600 x 400 mm sheets cut by a laser.
pub const DEFAULT_SHEETS: SheetSettings = SheetSettings {
    width: 600.0,
    height: 400.0,
    gap: 3.0,
    margin: 5.0,
    machine: Machine::Laser { kerf: DEFAULT_KERF },
    labels: true,
    label_height: 5.0,
};

/// A slicing or its refusal, as a kernel call answers inside the session.
struct Out<T>(std::result::Result<T, FlatError>);

impl<T> Answer for Out<T> {
    fn refusal(&self) -> Option<Error> {
        self.0.as_ref().err().cloned().map(Error::Flat)
    }
}

/// `body` cut into flat parts as `settings` say. `body` is unchanged.
///
/// # Errors
/// The session's and the kernel's (outer); the slicing's refusal (inner).
pub fn slice_body(
    body: &Body,
    settings: &FabSettings,
) -> Result<std::result::Result<FabResult, FlatError>> {
    let out = with_body("fab_slice_body", body, |k, b| {
        let mut model = match section::BrepSection::new(k, b, settings.chord) {
            Ok(m) => m,
            Err(e) => return Ok(Out(Err(e))),
        };
        Ok(Out(slice::make(&mut model, settings)))
    })?;
    Ok(out.0)
}

/// A triangle mesh cut into flat parts as `settings` say: `positions` (mm) and `triangles`
/// (indices into them), sectioned directly ([`mesh_section::MeshSection`]) without building a
/// B-rep. Open gaps up to `settings.mesh_gap` are bridged; the mesh's defects and the gaps
/// closed come back as warnings.
///
/// # Errors
/// None of its own (outer, the same shape as [`slice_body`]); the slicing's refusal (inner),
/// also for a point that is not a number or a mesh that is too big.
pub fn slice_mesh(
    positions: &[[f64; 3]],
    triangles: &[[u32; 3]],
    settings: &FabSettings,
) -> Result<std::result::Result<FabResult, FlatError>> {
    let mut model = match mesh_section::MeshSection::new(
        positions,
        triangles,
        settings.chord,
        settings.mesh_gap,
    ) {
        Ok(m) => m,
        Err(e) => return Ok(Err(e)),
    };
    Ok(slice::make(&mut model, settings))
}

/// The parts of `result` finished for the machine of `sheets` and packed onto sheets.
///
/// # Errors
/// The slicing's refusal: sheet settings out of range, a part that fits on no sheet.
pub fn layout_sheets(
    result: &FabResult,
    sheets: &SheetSettings,
) -> std::result::Result<Vec<Sheet>, FlatError> {
    finish::layout(result, sheets)
}

/// The area of a part's material (mm²): its outline less its holes.
#[must_use]
pub fn part_area(shape: &Shape) -> f64 {
    solidcore::flat::region::shape_area(shape)
}

/// The width and height `[w, h]` of a part's outline in its own frame (mm), `None` without
/// points.
#[must_use]
pub fn part_size(shape: &Shape) -> Option<[f64; 2]> {
    solidcore::flat::region::shape_size(shape)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A ball of radius 50 on the XY plane, cut by the recipe in every style, finished for both
    /// machines and packed: the parts are those the kernel makes, the body is untouched.
    #[test]
    fn a_ball_is_sliced_finished_and_packed_in_every_style() {
        let ball = crate::body::make_sphere([0.0, 0.0, 50.0], 50.0).unwrap();
        let volume = ball.volume(1e-6).unwrap();
        for style in [
            Style::Stacked,
            Style::Rod,
            Style::Base,
            Style::Back,
            Style::Waffle,
        ] {
            let axis = if style == Style::Stacked {
                Axis::Z
            } else {
                Axis::X
            };
            let s = FabSettings {
                style,
                axis,
                thickness: 5.0,
                count: 5,
                ..DEFAULT_SETTINGS
            };
            let res = slice_body(&ball, &s).unwrap().unwrap();
            let slices = res
                .parts
                .iter()
                .filter(|p| p.kind == PartKind::Slice)
                .count();
            assert_eq!(
                slices,
                if style == Style::Stacked {
                    20
                } else if style == Style::Waffle {
                    10
                } else {
                    5
                },
                "{style:?}"
            );
            for p in &res.parts {
                assert!(part_area(&p.shape) > 0.0);
                assert!(part_size(&p.shape).is_some_and(|[w, h]| w > 0.0 && h > 0.0));
            }
            for machine in [
                Machine::Laser { kerf: DEFAULT_KERF },
                Machine::Router {
                    tool_diameter: DEFAULT_TOOL_DIAMETER,
                },
            ] {
                let ss = SheetSettings {
                    machine,
                    ..DEFAULT_SHEETS
                };
                let sheets = layout_sheets(&res, &ss).unwrap();
                let placed: usize = sheets.iter().map(|sh| sh.parts.len()).sum();
                assert_eq!(placed as u64, res.count(), "{style:?} {machine:?}");
            }
        }
        assert!((ball.volume(1e-6).unwrap() - volume).abs() < 1e-9 * volume);
    }

    #[test]
    fn a_bad_setting_is_the_slicings_refusal_not_the_sessions() {
        let ball = crate::body::make_sphere([0.0, 0.0, 0.0], 10.0).unwrap();
        let s = FabSettings {
            thickness: -1.0,
            ..DEFAULT_SETTINGS
        };
        assert!(matches!(
            slice_body(&ball, &s).unwrap().unwrap_err(),
            FlatError::Setting {
                name: "thickness",
                ..
            }
        ));
        let s = FabSettings {
            chord: 0.0,
            ..DEFAULT_SETTINGS
        };
        assert!(matches!(
            slice_body(&ball, &s).unwrap(),
            Err(FlatError::Setting { .. })
        ));
    }

    /// A box 80 mm tall cut into 6 mm layers: 13 layers cover 78 mm and the slicing says so; a
    /// box 78 mm tall is covered whole and gets no such warning.
    #[test]
    fn a_stack_that_leaves_part_of_the_body_out_warns_by_how_much() {
        let s = FabSettings {
            thickness: 6.0,
            dowels: 0,
            ..DEFAULT_SETTINGS
        };
        let tall = crate::body::make_box([0.0, 0.0, 0.0], [200.0, 120.0, 80.0]).unwrap();
        let res = slice_body(&tall, &s).unwrap().unwrap();
        assert_eq!(res.parts.len(), 13);
        let left_out: Vec<_> = res
            .warnings
            .iter()
            .filter_map(|w| match w {
                Warning::NotCovered {
                    axis,
                    layers,
                    covered,
                    length,
                } => Some((*axis, *layers, *covered, *length)),
                _ => None,
            })
            .collect();
        assert_eq!(left_out.len(), 1, "{:?}", res.warnings);
        let (axis, layers, covered, length) = left_out[0];
        assert_eq!((axis, layers), (Axis::Z, 13));
        assert!((covered - 78.0).abs() < 1e-9 && (length - 80.0).abs() < 1e-6);
        let whole = crate::body::make_box([0.0, 0.0, 0.0], [200.0, 120.0, 78.0]).unwrap();
        let res = slice_body(&whole, &s).unwrap().unwrap();
        assert_eq!(res.parts.len(), 13);
        assert!(
            !res.warnings
                .iter()
                .any(|w| matches!(w, Warning::NotCovered { .. })),
            "{:?}",
            res.warnings
        );
    }

    /// The box from `o` with sides `s` as a mesh: 8 corners, 12 outward triangles.
    fn box_mesh(o: [f64; 3], s: [f64; 3]) -> (Vec<[f64; 3]>, Vec<[u32; 3]>) {
        let [x0, y0, z0] = o;
        let [x1, y1, z1] = [x0 + s[0], y0 + s[1], z0 + s[2]];
        let p = vec![
            [x0, y0, z0],
            [x1, y0, z0],
            [x1, y1, z0],
            [x0, y1, z0],
            [x0, y0, z1],
            [x1, y0, z1],
            [x1, y1, z1],
            [x0, y1, z1],
        ];
        let t = vec![
            [0, 2, 1],
            [0, 3, 2],
            [4, 5, 6],
            [4, 6, 7],
            [0, 1, 5],
            [0, 5, 4],
            [1, 2, 6],
            [1, 6, 5],
            [2, 3, 7],
            [2, 7, 6],
            [3, 0, 4],
            [3, 4, 7],
        ];
        (p, t)
    }

    /// A box as a mesh gives the parts the same box as a B-rep body gives, in a stack and a
    /// waffle; a doubled triangle comes back as the mesh's repair warning, first.
    #[test]
    fn a_mesh_box_is_sliced_like_the_brep_box() {
        let (o, size) = ([0.0, 0.0, 0.0], [200.0, 120.0, 80.0]);
        let body = crate::body::make_box(o, size).unwrap();
        let (p, mut t) = box_mesh(o, size);
        for s in [
            FabSettings {
                thickness: 6.0,
                dowels: 0,
                ..DEFAULT_SETTINGS
            },
            FabSettings {
                style: Style::Waffle,
                axis: Axis::X,
                thickness: 5.0,
                count: 4,
                ..DEFAULT_SETTINGS
            },
        ] {
            let brep = slice_body(&body, &s).unwrap().unwrap();
            let mesh = slice_mesh(&p, &t, &s).unwrap().unwrap();
            assert_eq!(mesh.parts.len(), brep.parts.len(), "{:?}", s.style);
            for (m, b) in mesh.parts.iter().zip(&brep.parts) {
                assert_eq!((&m.name, m.kind), (&b.name, b.kind));
                let (am, ab) = (part_area(&m.shape), part_area(&b.shape));
                assert!((am - ab).abs() < 1e-6 * ab, "{}: {am} vs {ab}", m.name);
            }
            let kinds = |r: &FabResult| {
                r.warnings
                    .iter()
                    .map(std::mem::discriminant)
                    .collect::<Vec<_>>()
            };
            assert_eq!(kinds(&mesh), kinds(&brep), "{:?}", mesh.warnings);
        }
        t.push([0, 2, 1]);
        let s = FabSettings {
            thickness: 6.0,
            dowels: 0,
            ..DEFAULT_SETTINGS
        };
        let res = slice_mesh(&p, &t, &s).unwrap().unwrap();
        assert_eq!(res.parts.len(), 13);
        assert!(
            matches!(
                res.warnings.first(),
                Some(Warning::MeshRepaired { duplicates: 1, .. })
            ),
            "{:?}",
            res.warnings
        );
        assert!(
            res.warnings
                .iter()
                .any(|w| matches!(w, Warning::NotCovered { .. })),
            "{:?}",
            res.warnings
        );
        let bad = FabSettings {
            mesh_gap: Some(-1.0),
            ..s
        };
        assert!(matches!(
            slice_mesh(&p, &t, &bad).unwrap(),
            Err(FlatError::Setting {
                name: "mesh_gap",
                ..
            })
        ));
    }
}
