//! A Clip feature's body ([`FeatureKind::RouteClip`]): the band, block, loop, ring or strap of a
//! saved routing clip ([`crate::ports::RouteClip`]), built where the clip's part is placed now.
//! Its shape is solidcore's ([`cad_geom::clip_shape`]); this makes the solid of its pieces.

use super::*;
use cad_geom::clip_shape::{ClipPiece, ClipRefused, MAX_SIZE, MIN_BORE, mount_side};

fn invalid(why: impl Into<String>) -> DocError {
    DocError::Invalid(why.into())
}

/// The body of Clip feature `f` for clip `clip`.
pub(super) fn tool(doc: &Document, f: &Feature, clip: u64) -> Result<Traced> {
    if f.component != 0 {
        return Err(invalid("a clip's body is made in the top assembly, where the clip's part is placed"));
    }
    let clip = doc.route_clip(clip).ok_or_else(|| invalid("the routing clip this body is of was deleted"))?;
    let m = cable_body::part_placed(doc, &clip.occurrence, clip.component, &clip.sources)
        .map_err(|why| invalid(format!("routing clip `{}` {why}", clip.name)))?;
    let turned = |d: Vec3| crate::apply_point(&m, d) - crate::apply_point(&m, Vec3::ZERO);
    // Where no panel is given, the side it stands on is the part's own, and turns with it.
    let mount = clip.mount_normal.or_else(|| mount_side(clip.axis, None));
    clip_solid(&clip.spec(), crate::apply_point(&m, clip.point), turned(clip.axis), mount.map(turned))
        .map(Traced::unnamed)
        .map_err(|e| invalid(format!("routing clip `{}`: {e}", clip.name)))
}

/// The solid of a clip of `spec` with the middle of its bore at `centre` and its bore along
/// `axis`, standing on a panel that faces `mount`.
fn clip_solid(spec: &cad_geom::clip_shape::ClipSpec, centre: Vec3, axis: Vec3, mount: Option<Vec3>) -> Result<Body> {
    let shape = spec.shape(centre, axis, mount).map_err(|refused| invalid(refused_why(refused)))?;
    let joined = solids(&shape.joined)?;
    let joined = kernel::union_all(&joined.iter().collect::<Vec<_>>())?;
    solids(&shape.cut)?
        .iter()
        .try_fold(joined, |body, cut| kernel::boolean(&body, cut, kernel::BoolOp::Cut)?.ok_or_else(|| invalid("nothing is left of the clip's body")))
}

/// Why a clip cannot be made as asked, in words.
pub fn refused_why(refused: ClipRefused) -> String {
    match refused {
        ClipRefused::Bore => format!("the bore must be {MIN_BORE} to {MAX_SIZE} mm"),
        ClipRefused::Width { least } => format!("the width must be {least:.2} to {MAX_SIZE} mm"),
        ClipRefused::Standoff { least } => format!("the bore's middle must be {least:.2} to {MAX_SIZE} mm from the panel"),
        ClipRefused::Frame => "the mounting normal must not run along the axis".into(),
    }
}

fn solids(pieces: &[ClipPiece]) -> Result<Vec<Body>> {
    let mut out = Vec::with_capacity(pieces.len());
    for piece in pieces {
        out.extend(match piece {
            ClipPiece::Extruded { plane, region, from, to } => kernel::extrude(plane, std::slice::from_ref(region), *from, *to)?,
            ClipPiece::Turned { plane, region } => kernel::revolve(plane, std::slice::from_ref(region), Vec2::ZERO, Vec2::Y, std::f64::consts::TAU)?,
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::{ClipKind, RouteClip};

    /// Every kind builds one valid solid with its bore open where the clip's part is, follows the
    /// part when it moves, and follows the clip when its bore is edited.
    #[test]
    fn every_kind_of_clip_is_one_solid_that_follows_its_part() {
        for kind in ClipKind::ALL {
            let mut doc = Document::new("Clips");
            let part = doc.add_component(Some("Panel"), 0).unwrap();
            let at = doc.occurrences.iter().find(|o| o.component == part).unwrap().id;
            let id = doc.allocate_id().unwrap();
            doc.route_clips.push(RouteClip {
                id,
                name: "CL_1".into(),
                occurrence: vec![at],
                component: part,
                sources: vec![],
                point: Vec3::new(0.0, 0.0, 12.0),
                axis: Vec3::X,
                mount_normal: Some(Vec3::Z),
                kind,
                bore_id_mm: 8.0,
                width_mm: kind.shape().usual_width(),
                catalog_c_mm: None,
                is_strain_relief: false,
                slides: false,
            });
            doc.add_feature(FeatureKind::RouteClip { clip: id }, None).unwrap();
            let built = |doc: &Document| {
                let mut model = crate::Model::default();
                model.evaluate(doc);
                let made = model.results.last().unwrap();
                assert!(made.error.is_none(), "{kind:?}: {:?}", made.error);
                assert_eq!(made.state.bodies.len(), 1, "{kind:?}");
                let body = &made.state.bodies[0].body;
                assert!(kernel::validity(body).ok(), "{kind:?}: {:?}", kernel::validity(body));
                assert_eq!(body.material_region_count(), 1, "{kind:?} is in one piece");
                let mass = kernel::measure_mass(body).unwrap();
                (mass.volume, [mass.bbox.min, mass.bbox.max])
            };
            let (volume, [min, max]) = built(&doc);
            assert!(volume > 10.0, "{kind:?}: {volume}");
            let top = if kind == ClipKind::PrintedSaddle { 12.0 } else { 15.9 }; // The saddle is open above the bore.
            assert!(min.z < 8.0 && max.z > top && min.y < -4.0 && max.y > 4.0, "{kind:?} goes round the bore: {min:?} {max:?}");

            doc.occurrences[0].transform[3] = [30.0, 0.0, 0.0, 1.0];
            let (moved, [there, _]) = built(&doc);
            assert!(
                solidcraft_geom::Vec3Geom::len(there - min - Vec3::X * 30.0) < 1e-6 && (moved - volume).abs() < 1e-6 * volume,
                "{kind:?} went with its part"
            );
            doc.route_clips[0].bore_id_mm = 10.0;
            assert!((built(&doc).0 - volume).abs() > 0.1, "{kind:?} was built again");
            // Standing on no given panel, it still turns with its part: a quarter turn about X takes Z to Y.
            let mut free = doc.clone();
            free.route_clips[0].mount_normal = None;
            free.route_clips[0].point = Vec3::ZERO;
            let (_, [low, high]) = built(&free);
            free.occurrences[0].transform = [[1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, -1.0, 0.0, 0.0], [30.0, 0.0, 0.0, 1.0]];
            let (_, [turned_low, turned_high]) = built(&free);
            let near = |a: f64, b: f64| (a - b).abs() < 1e-6;
            assert!(near(turned_low.y, -high.z) && near(turned_high.y, -low.z), "{kind:?} turned with its part");
            assert!(near(turned_low.z, low.y) && near(turned_high.z, high.y), "{kind:?} turned with its part");

            doc.route_clips.clear();
            let mut model = crate::Model::default();
            model.evaluate(&doc);
            assert!(model.results.last().unwrap().error.is_some(), "{kind:?}: its clip is gone");
        }
    }
}
