//! The joined sheet offset (tangency-labs/solidcraft#32027): the faces of a sheet moved by a
//! distance `d` along their normals as one sheet, faces meeting across their sharp edges
//! extended until their offsets meet or trimmed where they cross.
//!
//! The model: the offset sheet `O(F, d)` is the `d` side of the one-sided thicken of the faces
//! `F` from `0` to `d` ([`OffsetSpec::Thicken`], S1 to S4): the pieces of the material's
//! boundary `∂M` that come from an offset sheet at displacement `d`. Each face of `O` lies on
//! its source face's exact or certified offset (S1); two faces sharing an edge share their
//! mitre (S2); a free edge, or one shared with an unpicked face, maps to the image of that
//! edge, extended to the mitre (S2's step-wall rails, PR #32027's lamina corners); and no
//! part of `O` lies past a face it has crossed (S4's winding labels, with the check below).
//! A closed set of faces (all of a block's) takes the same route: its thicken has no walls,
//! and its `d` side is the offset shell.
//!
//! **A face that vanishes.** An inward offset past a narrow face trims it away (S4 labels it
//! internal) or turns it inside out (a piece of it bounds the material on its wrong side). The
//! extraction holds: (i) every picked face keeps a piece, and (ii) every kept piece faces as its
//! sheet does. Either failing refuses, naming the face
//! ([`OffsetFailure::SheetFaceVanishes`]); every face failing refuses as
//! [`OffsetFailure::SheetOffsetEmpty`]. A body is never built without a face that was picked.
//!
//! **Provenance.** Each face of the result is given its source face's attributes (all but
//! temporary ones), as a kernel edit hands an entity's attributes to what it makes of it:
//! an application's provenance (SolidCraft's history tags) rides from each picked face to its
//! offset. Pieces of one face merge back into one face ([`finish_extracted`]); pieces of two
//! faces never do, as they lie on different surfaces.
//!
//! Upstream: none (solidcore-native, tangency-labs/solidcraft#32027 on #13827's construction).
//!
//! | Rust                       | Upstream |
//! |----------------------------|----------|
//! | [`construct_offset_sheet`] | none (S1 -> S4 of the one-sided thicken, then [`extract_sheet`]) |
//! | [`extract_sheet`]          | none (the `d` side of `∂M`, its faces checked and given their sources' attributes) |
//!
//! Deviations: not upstream.

use std::collections::{BTreeMap, BTreeSet};

use solidcore_kernel::error::offset::OffsetFailure;
use solidcore_kernel::error::{EntityRef, Failure, Result, SolidError, SM_ERR};
use solidcore_kernel::geom::attribute::Behavior;
use solidcore_kernel::kernel::Kernel;
use solidcore_kernel::topology::brep::p1 as bp1;
use solidcore_kernel::topology::brep::p5 as bp5;
use solidcore_kernel::topology::edgeuse::p1 as eu1;
use solidcore_kernel::topology::face::p1 as face1;
use solidcore_kernel::topology::{edge, Brep, EdgeId, FaceId};

use super::arrangement::{build_arrangement, Arrangement};
use super::extract::{
    extract_material, finish_extracted, set_void_flags, ConstructionOptions, ExtractOptions,
};
use super::labels::{label_arrangement, LabelledArrangement};
use super::mitres::{build_raw_offset_surface, OffsetSpec, RawOffsetSurface, SheetId, SheetRole};

const OP: &str = "offset::construction::extract_sheet";

fn failed(reason: OffsetFailure) -> SolidError {
    Failure::new(OP, reason).with_status(SM_ERR).into_error()
}

/// The edge of `brep` that three or more of its faces share, if any: which offsets would meet
/// across it is not decided.
///
/// # Errors
///
/// Kernel topology errors.
fn non_manifold_edge(brep: &Brep) -> Result<Option<EdgeId>> {
    for e in bp1::edges(brep, None)? {
        let mut faces = BTreeSet::new();
        for eu in edge::edgeuses(brep, e, None, None)? {
            if let Some(f) = eu1::face(brep, eu)? {
                faces.insert(f);
            }
        }
        if faces.len() > 2 {
            return Ok(Some(e));
        }
    }
    Ok(None)
}

/// The faces of the sheet (or closed set of faces) `source` offset by `distance` along their
/// normals as one sheet: the module's model, S1 to S4 of the one-sided thicken
/// `Thicken { d1: 0, d2: distance }`, then [`extract_sheet`].
///
/// The caller gives a `distance` that is finite and not zero, and faces that face one way
/// across their shared edges (a thicken's own precondition).
///
/// # Errors
///
/// [`OffsetFailure::SheetNonManifold`] for an edge three or more faces share;
/// [`OffsetFailure::SheetFaceVanishes`] or [`OffsetFailure::SheetOffsetEmpty`] as
/// [`extract_sheet`] (an empty material is the latter); the construction's refusals
/// (`Folds`, `Collapses`, `NotCertified`, ...) and kernel errors.
pub fn construct_offset_sheet(
    k: &mut Kernel,
    source: &mut Brep,
    distance: f64,
    options: &ConstructionOptions,
) -> Result<Brep> {
    k.check_cancelled(OP)?;
    if let Some(edge) = non_manifold_edge(source)? {
        return Err(failed(OffsetFailure::SheetNonManifold { edge }));
    }
    let spec = OffsetSpec::Thicken {
        d1: 0.0,
        d2: distance,
    };
    let built = thicken_and_extract(k, source, &spec, distance, options);
    built.map_err(|e| match e.offset_failure() {
        Some(OffsetFailure::ShellLeavesNoCavity { .. }) => {
            failed(OffsetFailure::SheetOffsetEmpty { distance })
        }
        _ => e,
    })
}

/// S1 to S4 of `spec` on `source`, then [`extract_sheet`] at `distance`.
fn thicken_and_extract(
    k: &mut Kernel,
    source: &mut Brep,
    spec: &OffsetSpec,
    distance: f64,
    options: &ConstructionOptions,
) -> Result<Brep> {
    let raw = build_raw_offset_surface(k, source, spec, &options.mitre)?;
    let arrangement = build_arrangement(k, None, &raw, &options.arrangement)?;
    let labelled = label_arrangement(k, &arrangement, Some(&raw), spec)?;
    extract_sheet(
        k,
        source,
        &raw,
        &arrangement,
        &labelled,
        distance,
        &options.extract,
    )
}

/// The source face of `sheet` when it is an offset sheet at displacement `distance` (within
/// `tol`), else `None` (the `0` side, a step wall, a corner step).
fn d_side_source(
    raw: &RawOffsetSurface,
    sheet: SheetId,
    distance: f64,
    tol: f64,
) -> Option<FaceId> {
    match raw.sheets.get(sheet.0)?.role {
        SheetRole::OffsetFace {
            source,
            displacement,
            ..
        } if (displacement - distance).abs() <= tol => Some(source),
        _ => None,
    }
}

/// A kept `d`-side piece: its source face, and whether its surface's natural normal runs
/// along the source face's side (`Σ`'s offset sheet at `d` faces along it for `d > 0`, against
/// it for `d < 0`; the piece's sign against its sheet says the rest).
#[derive(Clone, Copy, Debug)]
struct KeptPiece {
    source: FaceId,
    along_source: bool,
}

/// The kept `d`-side pieces: each piece of `∂M` from an offset sheet at `distance` whose
/// outward side agrees with its sheet's (by the arrangement face), with the source faces of
/// the pieces that disagree (turned inside out).
fn d_side_pieces(
    raw: &RawOffsetSurface,
    arrangement: &Arrangement,
    labelled: &LabelledArrangement,
    distance: f64,
) -> Result<(BTreeMap<FaceId, KeptPiece>, BTreeSet<FaceId>)> {
    let tol = raw.tolerance;
    let mut kept = BTreeMap::new();
    let mut inverted = BTreeSet::new();
    for (pid, flip_normal) in labelled.material_boundary_pieces() {
        let piece = arrangement.pieces.get(pid.0).ok_or_else(|| {
            failed(OffsetFailure::Defect {
                why: "labelled piece id out of bounds for arrangement",
            })
        })?;
        // `∂M`'s outward side against the piece's natural normal, as `sources_sigma` signs are
        let outward: i8 = if flip_normal { -1 } else { 1 };
        let mut source = None;
        let mut agrees = None;
        for &(sid, sign) in &piece.sources_sigma {
            if let Some(f) = d_side_source(raw, sid, distance, tol) {
                source = Some(f);
                if sign == outward {
                    agrees = Some(sign);
                    break;
                }
            }
        }
        match (source, agrees) {
            (Some(f), Some(sign)) => {
                kept.insert(
                    piece.face,
                    KeptPiece {
                        source: f,
                        along_source: (sign > 0) == (distance > 0.0),
                    },
                );
            }
            (Some(f), None) => {
                inverted.insert(f);
            }
            (None, _) => {}
        }
    }
    Ok((kept, inverted))
}

/// The `d` side of the thicken's material boundary as the offset sheet (module docs):
///
/// 1. the `d`-side pieces of `∂M` are found, each with its source face, and checked: every face
///    of `source` keeps a piece (i) and every kept piece faces as its sheet does (ii);
/// 2. `∂M` is extracted ([`extract_material`]) and every face but the kept pieces removed, the
///    void flags set again (a closed set's offset shell bounds material, an open one none);
/// 3. an open result (no material left: the regions merged as the faces went) has each face
///    whose surface's normal runs against its source face's side turned over, so every face
///    faces as its source does; a closed set's offset shell faces out of the material it
///    bounds, which is its source's side;
/// 4. each face is given its source face's attributes, then [`finish_extracted`] merges the
///    pieces of one face, puts planar faces on planes and makes analytic edges exact.
///
/// # Errors
///
/// [`OffsetFailure::SheetOffsetEmpty`] when no piece is kept;
/// [`OffsetFailure::SheetFaceVanishes`] naming the first face (in `source`'s face order) that
/// keeps no piece or has a piece turned inside out; [`OffsetFailure::Defect`] for an
/// arrangement whose pieces or faces do not match; kernel errors.
pub fn extract_sheet(
    k: &mut Kernel,
    source: &Brep,
    raw: &RawOffsetSurface,
    arrangement: &Arrangement,
    labelled: &LabelledArrangement,
    distance: f64,
    options: &ExtractOptions,
) -> Result<Brep> {
    k.check_cancelled(OP)?;
    let (kept, inverted) = d_side_pieces(raw, arrangement, labelled, distance)?;
    if kept.is_empty() {
        return Err(failed(OffsetFailure::SheetOffsetEmpty { distance }));
    }
    let with_piece: BTreeSet<FaceId> = kept.values().map(|p| p.source).collect();
    for f in bp1::faces(source, None)? {
        if inverted.contains(&f) || !with_piece.contains(&f) {
            return Err(failed(OffsetFailure::SheetFaceVanishes {
                face: f,
                distance,
            }));
        }
    }

    let (mut brep, copy_map) = extract_material(k, arrangement, labelled)?;
    let mut keep: Vec<(FaceId, KeptPiece)> = Vec::new();
    let mut drop: Vec<FaceId> = Vec::new();
    for f in bp1::faces(&brep, None)? {
        k.check_cancelled(OP)?;
        let source_face = match copy_map.get_at(Some(EntityRef::Face(f)))? {
            Some(EntityRef::Face(orig)) => kept.get(&orig).copied(),
            _ => None,
        };
        match source_face {
            Some(s) => keep.push((f, s)),
            None => drop.push(f),
        }
    }
    if keep.is_empty() {
        return Err(failed(OffsetFailure::Defect {
            why: "the extracted boundary lost every kept offset piece",
        }));
    }

    let prev_edit = brep.editing_enabled();
    brep.set_editing_enabled(true);
    let removed = bp5::remove_faces(k, &mut brep, true, &drop);
    brep.set_editing_enabled(prev_edit);
    removed?;
    set_void_flags(k, &mut brep)?;

    let mut bounds_material = false;
    for r in bp1::regions(&brep, None)? {
        bounds_material |= brep.region(r)?.is_void == 0;
    }
    if !bounds_material {
        for &(f, piece) in &keep {
            if !piece.along_source {
                face1::turn_over(k, &mut brep, f)?;
            }
        }
        brep.refresh_cached_topology();
    }

    for &(f, piece) in &keep {
        for (_, a) in source.entity_attributes(EntityRef::Face(piece.source)) {
            if !matches!(a.behavior(), Behavior::Temp) {
                brep.add_attribute(EntityRef::Face(f), a.make_copy())?;
            }
        }
    }

    finish_extracted(k, &mut brep, options)?;
    brep.refresh_cached_topology();
    Ok(brep)
}
