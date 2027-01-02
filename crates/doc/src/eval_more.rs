//! Evaluation of Emboss, Rib/Web, Replace Face, Align and Remove (features built from the
//! kernel's extrude, boolean, offset and transform operations).

use super::*;
use crate::apply_point;
use crate::lineage::{Lineage, Operand};
use crate::sheet;
use crate::{EmbossFace, RibEndMode, RibThicknessAt};
use cad_geom::det::DetMath;
use cad_geom::extrude::{WallContact, WallFoot, WallSection, point_on_polyline, wall_faces_back, wall_probe_stride, wall_samples};
use cad_geom::panel_drill;
use cad_geom::plane_geom::FaceOntoPlane;
use cad_geom::profile::Region2Geom;
use cad_geom::sheet_gain::{Gain, area_gained, gain, weighs_the_same};
use cad_values::{Loop2, Seg2};
use solidcraft_feature_sheet_metal::Rigid3;
use solidcraft_geom::{Aabb3, ArcMap, Ring};
use solidcraft_kernel::history::FaceOrigin;

/// Which profiles of `ss` the regions `off` are, for a message: each text they belong to, by its
/// words and where it stands, and for any other profile where its centre is, in the sketch's own
/// coordinates. `drawn` are the profiles as the sketch has them and `placed` the same ones where
/// the emboss puts them, which `off` are among, or are joined from where profiles share an edge.
fn profiles_named(ss: &SolvedSketch, drawn: &[Region2], placed: &[Region2], off: &[&Region2]) -> String {
    const NAMED: usize = 4;
    const LETTERS: usize = 40;
    let point = |p: Vec2| format!("({}, {})", show_coordinate(p.x), show_coordinate(p.y));
    let text_of = |region: &Region2| {
        let curve = ss.profiles.iter().find(|p| p.region.outer == region.outer)?.outer_curves.first()?;
        let link = ss.sketch.curves.iter().find(|c| c.id == *curve)?.link.as_deref()?;
        match &ss.sketch.links.iter().find(|l| l.id == link)?.source {
            solidcraft_sketch::LinkSource::Text { text, at, .. } => {
                let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
                let short: String = line.chars().take(LETTERS).collect();
                let more = if short.len() < line.len() { "..." } else { "" };
                Some(format!("text \"{short}{more}\" at {}", point(*at)))
            }
            _ => None,
        }
    };
    let mut names: Vec<String> = Vec::new();
    for region in off {
        let same = placed.iter().position(|p| p == *region);
        let joined = region.prepared();
        let from = drawn.iter().zip(placed).enumerate().filter(|(i, (_, p))| match same {
            Some(s) => s == *i,
            // Joined from several: those that lie in it. A point inside the profile tells, not its
            // centre, which a ring or an L has outside itself.
            None => joined.contains(p.interior_point()),
        });
        for (_, (profile, _)) in from {
            let name = text_of(profile).unwrap_or_else(|| format!("a profile at {}", point(profile.centroid())));
            if !names.contains(&name) {
                names.push(name);
            }
        }
    }
    let more = names.len().saturating_sub(NAMED);
    names.truncate(NAMED);
    let said = names.join(", ");
    if more > 0 { format!("{said} and {more} more") } else { said }
}

/// What an Emboss lays on its body, read from its sketch: its picked profiles as the sketch draws
/// them (`drawn`), the same ones where its offsets and its angle put them (`regions`), and its
/// depth, which is positive.
struct EmbossProfiles {
    drawn: Vec<Region2>,
    regions: Vec<Region2>,
    depth: f64,
}

/// The sketch of the Emboss `f` in `st` with its [`EmbossProfiles`], for the Emboss itself and for
/// a pattern's or mirror's copies of it.
fn emboss_profiles<'a>(vals: &BTreeMap<String, Value>, st: &'a ModelState, f: &Feature) -> Result<(&'a SolvedSketch, EmbossProfiles)> {
    let FeatureKind::Emboss { sketch, profiles, depth, offset_x, offset_y, angle, .. } = &f.kind else {
        return Err(DocError::Invalid(format!("{} is not an emboss", f.name)));
    };
    let ss = st.sketch(sketch.0).ok_or_else(|| DocError::Unknown(format!("sketch {sketch}")))?;
    // The profiles are placed before anything is built from them (#20386), so the wrap, the
    // projection and the plain emboss all get the offsets and the angle the same way.
    let given = |e: &Option<crate::Expr>, kind: Kind| e.as_deref().map_or(Ok(0.0), |e| val(vals, e, kind));
    let shift = Vec2::new(given(offset_x, Kind::Length)?, given(offset_y, Kind::Length)?);
    let drawn = select_profiles(ss, profiles)?;
    let regions = emboss_placement(drawn.clone(), shift, given(angle, Kind::Angle)?)?;
    let depth = val(vals, depth, Kind::Length)?;
    if !(depth > 0.0) {
        return Err(DocError::Invalid("the emboss depth must be positive".into()));
    }
    Ok((ss, EmbossProfiles { drawn, regions, depth }))
}

/// The prisms of an Emboss with no picked face: `regions` raised `depth` from `plane`, or sunk
/// `depth` below it.
fn emboss_prisms(plane: &Plane, regions: &[Region2], depth: f64, deboss: bool) -> Result<Vec<Body>> {
    let (a, b) = if deboss { (-depth, 0.0) } else { (0.0, depth) };
    Ok(kernel::extrude(plane, regions, a, b)?)
}

/// The tools of the Emboss `f` with no picked face, as it builds them from its sketch in `st`: what
/// a pattern or mirror copies (#23815), joined to the copy's targets or cut from them as the
/// Emboss's own are ([`copy_targets`]).
pub(super) fn emboss_tools(vals: &BTreeMap<String, Value>, st: &ModelState, f: &Feature) -> Result<Vec<Body>> {
    let FeatureKind::Emboss { deboss, .. } = &f.kind else {
        return Err(DocError::Invalid(format!("{} is not an emboss", f.name)));
    };
    let (ss, EmbossProfiles { regions, depth, .. }) = emboss_profiles(vals, st, f)?;
    emboss_prisms(&ss.plane, &regions, depth, *deboss)
}

/// Where the Emboss `f` on the picked face `face` lays its profiles, in the frame of `mb`, the
/// body it picked: its sketch's plane, and its saved pick.
fn emboss_face_frame(doc: &Document, f: &Feature, face: &EmbossFace, ss: &SolvedSketch, mb: &ModelBody) -> Result<(Plane, Vec3)> {
    let body_frame = face.body_frame(doc, mb)?;
    let inverse = crate::mat_inverse(&body_frame).ok_or_else(|| DocError::Invalid("invalid cylinder body frame".into()))?;
    let sketch_owner = doc.feature(ss.feature).map(|f| f.component).unwrap_or(0);
    let author_frame = EmbossFace::component_frame(doc, f.component, &face.author_path)?;
    let sketch_frame = face.sketch_frame(doc, f.component, sketch_owner, mb)?;
    let sketch_transform = crate::mat_mul(&inverse, &sketch_frame);
    let plane = Plane::new(
        crate::apply_point(&sketch_transform, ss.plane.origin),
        crate::apply_vector(&sketch_transform, ss.plane.x),
        crate::apply_vector(&sketch_transform, ss.plane.y),
    )
    .ok_or_else(|| DocError::Invalid("invalid cylinder sketch frame".into()))?;
    Ok((plane, crate::apply_point(&crate::mat_mul(&inverse, &author_frame), face.at.0)))
}

/// The saved pick of the Emboss `f` on the picked face `face`, in the frame of `mb`, the body it
/// picked ([`emboss_face_frame`]'s): it is kept in the frame of the placement the Emboss was made
/// in, which need not be its component's first.
pub(super) fn emboss_pick(doc: &Document, f: &Feature, face: &EmbossFace, mb: &ModelBody) -> Result<Vec3> {
    let body_frame = face.body_frame(doc, mb)?;
    let inverse = crate::mat_inverse(&body_frame).ok_or_else(|| DocError::Invalid("invalid cylinder body frame".into()))?;
    let author_frame = EmbossFace::component_frame(doc, f.component, &face.author_path)?;
    Ok(crate::apply_point(&crate::mat_mul(&inverse, &author_frame), face.at.0))
}

/// The body `mb` with `regions`, drawn on `plane`, raised from its face `on.0` (`signed > 0`) or
/// sunk into it, `on.1` a point of that face; all in the body's frame. `place` says in a refusal
/// which profiles are off the face. A sketch tangent to a cylinder wall, outside or a bore, takes
/// the wrap (whose refusals stand): a complete wall, or any other wall face bounded by two arcs
/// and two lines (#12029); a sketch off the wall and every other face are projected.
fn emboss_on_face(
    mb: &ModelBody,
    on: (usize, Vec3),
    plane: &Plane,
    regions: &[Region2],
    signed: f64,
    place: solidcraft_feature_plastic::emboss::Place,
    warning: &mut Option<String>,
) -> Result<Traced> {
    let (face, point) = on;
    match solidcraft_feature_plastic::emboss::cylinder_emboss_anchor(&mb.body, face, point) {
        Ok(at) if solidcraft_feature_plastic::emboss::infer_cylinder_emboss(&mb.body, plane, regions, signed)?.is_some() => {
            let result = solidcraft_feature_plastic::emboss::emboss_cylinder_at(&mb.body, at, plane, regions, signed)?;
            Ok(Traced::step(result, &[&mb.traced()]))
        }
        _ => emboss_projected(mb, on, plane, regions, signed, place, warning),
    }
}

/// [`emboss_on_face`] for a face the profiles are projected onto.
fn emboss_projected(
    mb: &ModelBody,
    on: (usize, Vec3),
    plane: &Plane,
    regions: &[Region2],
    signed: f64,
    place: solidcraft_feature_plastic::emboss::Place,
    warning: &mut Option<String>,
) -> Result<Traced> {
    let (face, point) = on;
    let at = solidcraft_feature_plastic::emboss::emboss_anchor(&mb.body, face, point)?;
    let pieces = solidcraft_feature_plastic::emboss::emboss_project_pieces(&mb.body, face, at, plane, regions, signed, place)?;
    // A piece's faces from the slab between the face's offsets are its floor, and
    // the one that lies just outside the picked face.
    let (pieces, floors): (Vec<Body>, Vec<_>) = pieces.into_iter().map(|p| (p.body, p.from_slab)).unzip();
    let floors: Option<Vec<Vec<bool>>> = if signed < 0.0 { floors.into_iter().collect() } else { None };
    let (cut, floors) = apply_emboss_pieces(mb.traced(), pieces, signed, floors)?;
    if floors.is_some_and(|floors| floor_left(&[cut.lineage.as_ref()], &floors) == Some(false)) {
        append_warning(warning, deboss_through_note(&mb.name, signed.abs()));
    }
    Ok(cut)
}

/// The point of the face `hit` found on `body` that lies under the first of `regions`, drawn on
/// `plane`: where the line through a point inside that profile, square to the plane, meets the
/// face. Of several meetings (the two sides of a tube) it is the one nearest the point found, the
/// side the pick is on. Where the line misses the face (a profile wrapped round a wall, past
/// where its plane touches the wall) it is the face's point nearest the profile's, and the point
/// found where the kernel gives neither.
fn under_profiles(body: &Body, hit: &crate::name_lookup::FaceHit, plane: &Plane, regions: &[Region2]) -> Vec3 {
    let Some(from) = regions.first().map(|region| plane.to_world(region.interior_point())) else { return hit.point };
    let normal = plane.normal();
    let met =
        [normal, -normal].into_iter().flat_map(|dir| body.face_hits_by_ray([from.x, from.y, from.z], [dir.x, dir.y, dir.z]).unwrap_or_default());
    let on_face = met.filter(|met| met.face == hit.face).map(|met| {
        let [x, y, z] = met.point;
        Vec3::new(x, y, z)
    });
    if let Some(under) = on_face.min_by(|a, b| a.dist(hit.point).total_cmp(&b.dist(hit.point))) {
        return under;
    }
    match kernel::point_closest(from, body, kernel::Members::Faces(&[hit.face])) {
        Ok(Some(nearest)) => nearest.to,
        _ => hit.point,
    }
}

/// What a pattern's or mirror's copies of an Emboss on a picked face are built from
/// ([`emboss_copy`]): its sketch, its profiles and its depth, with its sketch's plane and a point
/// of its face by its profiles, both in the frame of the body it picked.
pub(super) struct EmbossSeed {
    ss: Arc<SolvedSketch>,
    profiles: EmbossProfiles,
    plane: Plane,
    /// A point of the picked face by the Emboss's profiles: under the first of them
    /// ([`under_profiles`]), or for a wrapped Emboss the point of the wall the wrap reads from
    /// them. Its copy tells the face a copy lands on. The saved pick does not: it tells the
    /// Emboss's face and may lie anywhere on it, so its copy can lie off the body, or on another
    /// copy, where the copied profiles fit.
    pub(super) at: Vec3,
    /// Whether the Emboss is wrapped round a cylinder wall, not projected onto its face.
    wrapped: bool,
    deboss: bool,
}

/// The [`EmbossSeed`] of `src`, an Emboss on the picked face `face`, for the copies `copier`
/// makes in `st`. It is read where the Emboss was built: on its body in `before`, the model
/// before it ran, in the frame that body had then, on the face its name and pick find there (a
/// face the model has moved since it was picked is followed, as by the Emboss itself). A body
/// transfer since has put the body's shape in another part's frame, and the Emboss on it with it:
/// its plane and point are carried the same way ([`crate::body_transfer::carried_between`]).
/// Where `before` has no such face, the plane and the pick are taken as saved, and the Emboss
/// counts as wrapped where its pick lies on a wall now.
pub(super) fn emboss_seed(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    before: &ModelState,
    st: &ModelState,
    copier: &Feature,
    src: &Feature,
    face: &EmbossFace,
) -> Result<EmbossSeed> {
    let (ss, profiles) = emboss_profiles(vals, st, src)?;
    let deboss = matches!(src.kind, FeatureKind::Emboss { deboss: true, .. });
    let signed = if deboss { -profiles.depth } else { profiles.depth };
    let found = src.face_names.first().filter(|name| !name.is_empty()).zip(before.body(&face.body)).and_then(|(name, was)| {
        let (plane, pick) = emboss_face_frame(doc, src, face, ss, was).ok()?;
        let mut scoped = ModelState::default();
        scoped.bodies.push(was.clone());
        Some((was, plane, crate::name_lookup::locate_face(&scoped, name, pick)?))
    });
    let (plane, at, wrapped) = match found {
        Some((was, plane, hit)) => {
            // Wrapped where the Emboss itself was ([`emboss_on_face`]): its pick is on a wall, and
            // the wrap finds a wall its profiles lie on, with a point of it by them.
            let on_wall = match solidcraft_feature_plastic::emboss::cylinder_emboss_anchor(&was.body, hit.face, hit.point) {
                Ok(_) => solidcraft_feature_plastic::emboss::infer_cylinder_emboss(&was.body, &plane, &profiles.regions, signed)?,
                Err(_) => None,
            };
            let at = on_wall.map_or_else(|| under_profiles(&was.body, &hit, &plane, &profiles.regions), |(_, at)| at);
            let (carry, _) = crate::body_transfer::carried_between(doc, src.id, copier.id, std::slice::from_ref(&face.body.0));
            if crate::is_identity(&carry) {
                (plane, at, on_wall.is_some())
            } else {
                (placed_plane(&carry, &plane)?, apply_point(&carry, at), on_wall.is_some())
            }
        }
        None => {
            let mb = st.body(&face.body).ok_or_else(|| DocError::Unknown(format!("emboss body `{}`", face.body)))?;
            let (plane, pick) = emboss_face_frame(doc, src, face, ss, mb)?;
            let on_wall = |(_, nearest): (f64, usize)| solidcraft_feature_plastic::emboss::cylinder_emboss_anchor(&mb.body, nearest, pick).is_ok();
            (plane, pick, mb.body.nearest_face(pick).is_some_and(on_wall))
        }
    };
    let ss = st.sketches.iter().find(|s| s.feature == ss.feature).cloned().ok_or_else(|| DocError::Unknown(format!("sketch of {}", src.name)))?;
    Ok(EmbossSeed { ss, profiles, plane, at, wrapped, deboss })
}

/// The body `mb` with one copy of the Emboss `seed` on it (#23815): the Emboss built again on the
/// face of `mb` that its point lands on, with its profiles and their plane moved by `m`, which
/// takes the Emboss's body's frame to that of `mb`. `at` is the copy of the seed's point. So a
/// copy is wrapped round a cylinder wall or projected onto its face as the Emboss itself is, at
/// the same depth, and follows the face it lands on. A copy of a wrapped Emboss is wrapped round
/// the wall the wrap finds for the copy's own profiles, as it finds one for an Emboss with no
/// face picked; where it finds none, the copy is projected onto the face it lands on.
///
/// A mirror turns a plane's normal over: `x × y` of the mirrored axes points against the mirrored
/// normal, and the wrap reads from the normal which side of a wall the sketch is on. So a mirrored
/// copy is drawn on the plane seen from its other side, with its profiles mirrored in the sketch's
/// x axis: the same points in space, on a plane whose normal is the mirrored one.
///
/// A refusal names the Emboss's own profiles and face, so the caller says which copy it is of
/// ([`emboss_copy_refused`]).
pub(super) fn emboss_copy(seed: &EmbossSeed, mb: &ModelBody, m: &crate::Mat, at: Vec3, warning: &mut Option<String>) -> Result<Traced> {
    let moved = placed_plane(m, &seed.plane)?;
    let EmbossProfiles { drawn, regions, depth } = &seed.profiles;
    let (plane, regions) = if crate::assembly::linear_determinant(m) < 0.0 {
        (moved.flipped(false), regions.iter().map(mirror_y).collect())
    } else {
        (moved, regions.clone())
    };
    let signed = if seed.deboss { -*depth } else { *depth };
    if seed.wrapped
        && let Some((_, on_wall)) = solidcraft_feature_plastic::emboss::infer_cylinder_emboss(&mb.body, &plane, &regions, signed)?
    {
        let result = solidcraft_feature_plastic::emboss::emboss_cylinder_at(&mb.body, on_wall, &plane, &regions, signed)?;
        return Ok(Traced::step(result, &[&mb.traced()]));
    }
    // The face the copy lands on, by exact distance, as the Emboss command finds the face of a
    // picked point (#23361).
    let (off, face) = mb.body.nearest_face(at).ok_or_else(|| DocError::Invalid(format!("`{}` has no face for it to lie on", mb.name)))?;
    if off > (mb.body.size() * 1e-3).max(1e-3) {
        return Err(DocError::Invalid(format!("it lands off `{}`: the nearest face is {} mm from where it would lie", mb.name, show_mm(off))));
    }
    emboss_projected(mb, (face, at), &plane, &regions, signed, &|off| profiles_named(&seed.ss, drawn, &regions, off), warning)
}

/// Why copy `number` of the Emboss `src` was not built, said with the copy: `why` alone reads as
/// a refusal of the Emboss itself, whose profiles lie where they did. A build that was stopped
/// keeps its own error.
pub(super) fn emboss_copy_refused(src: &Feature, number: usize, why: DocError) -> DocError {
    if kernel::watch::cancelled() || crate::progress::cancelled() {
        return why;
    }
    DocError::Invalid(format!("copy {number} of {}: {why}", src.name))
}

pub(super) fn eval(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    f: &Feature,
    st: &mut ModelState,
    warning: &mut Option<String>,
    history: &ReplayHistory<'_>,
) -> Result<()> {
    match &f.kind {
        FeatureKind::Emboss { deboss, targets, target_features, face, .. } => {
            let (ss, EmbossProfiles { drawn, regions, depth: d }) = emboss_profiles(vals, st, f)?;
            if let Some(face) = face {
                let resolved = resolve_target_inputs(doc, st, f, targets, target_features, warning)?;
                if !resolved.is_empty() && (resolved.len() != 1 || resolved.first().map(String::as_str) != Some(face.body.0.as_str())) {
                    return Err(DocError::Invalid("cylinder emboss must keep its selected target body".into()));
                }
                let i =
                    st.bodies.iter().position(|b| b.name == face.body).ok_or_else(|| DocError::Unknown(format!("emboss body `{}`", face.body)))?;
                let mb = st.bodies.get(i).cloned().ok_or_else(|| DocError::Invalid("emboss body".into()))?;
                let (plane, at) = emboss_face_frame(doc, f, face, ss, &mb)?;
                let name = f
                    .face_names
                    .first()
                    .filter(|name| !name.is_empty())
                    .ok_or_else(|| DocError::Invalid("selected emboss face has no persistent identity".into()))?;
                let hit = {
                    let mut scoped = ModelState::default();
                    scoped.bodies.push(mb.clone());
                    crate::name_lookup::locate_face(&scoped, name, at).ok_or_else(|| DocError::reselect(name.as_str()))?
                };
                let signed = if *deboss { -d } else { d };
                let traced =
                    emboss_on_face(&mb, (hit.face, hit.point), &plane, &regions, signed, &|off| profiles_named(ss, &drawn, &regions, off), warning)?;
                if let Some(slot) = st.bodies.get_mut(i) {
                    *slot = mb.remade(traced);
                }
                return Ok(());
            }
            let resolved_targets = resolve_target_inputs(doc, st, f, targets, target_features, warning)?;
            let tools = emboss_prisms(&ss.plane, &regions, d, *deboss)?;
            if st.bodies.is_empty() {
                return Err(DocError::Invalid("there is no body to emboss".into()));
            }
            // #10940: an emboss or deboss whose tool lies clear of the body (a sketch on the far
            // side of the material, a depth that stops short) used to report success and change
            // nothing. Join and Cut are monotone: the material added (or removed) is
            // their exact boolean difference, even when the result rebuilds the old faces.
            let before: Vec<Body> = st.bodies.iter().map(|b| b.body.clone()).collect();
            let (names, plane): (Vec<String>, _) = (st.bodies.iter().map(|b| b.name.clone()).collect(), ss.plane);
            let named: Vec<(String, Body)> = if *deboss { st.bodies.iter().map(|b| (b.name.clone(), b.body.clone())).collect() } else { Vec::new() };
            // Each tool's caps: the floor at its far end, and the near one, which stays only where the
            // sketch lies inside the material (a ceiling: the cut is closed there, not through).
            let floors: Option<Vec<Vec<bool>>> =
                if *deboss { tools.iter().map(|t| tool_faces(t, |o| matches!(o, FaceOrigin::Cap { .. }))).collect() } else { None };
            apply_op(doc, st, f, tools, if *deboss { Operation::Cut } else { Operation::Join }, &resolved_targets)?;
            let unchanged = st.bodies.len() == before.len()
                && st.bodies.iter().zip(&before).all(|(b, old)| {
                    if old.same_content(&b.body) {
                        return true;
                    }
                    // A changed face count or material volume rules out a no-op without
                    // another boolean. Only ambiguous rebuilt bodies need the exact difference.
                    if old.face_count() != b.body.face_count() {
                        return false;
                    }
                    let Some((was, now)) = old.volume_at(0.0).zip(b.body.volume_at(0.0)) else {
                        return false;
                    };
                    if !was.is_finite() || !now.is_finite() || (was - now).abs() > 1e-9 * was.abs().max(now.abs()).max(1.0) {
                        return false;
                    }
                    let (larger, smaller) = if *deboss { (old, &b.body) } else { (&b.body, old) };
                    matches!(kernel::boolean(larger, smaller, BoolOp::Cut), Ok(None))
                });
            if unchanged {
                let what = if *deboss { "deboss" } else { "emboss" };
                append_warning(
                    warning,
                    format!("the {what} changed nothing; check where its profile lies, which side of the face the sketch is on, and the depth"),
                );
            } else if !*deboss {
                // Raised flat where it runs off the flat face over a round beside it (#21420).
                for (old, name) in before.iter().zip(&names) {
                    let untouched = st.body(name).is_some_and(|b| old.same(&b.body));
                    // Only a note: a body it cannot be read from gets none.
                    if !untouched && solidcraft_feature_plastic::emboss::stands_off_round(old, &plane, &regions).unwrap_or(false) {
                        append_warning(
                            warning,
                            format!(
                                "part of the emboss stands off `{name}`: its profile runs past the edge of the flat face, over the round beside it"
                            ),
                        );
                    }
                }
            } else {
                // A deboss sunk from a sketch inside the material opens on no face: a closed
                // cavity, which nothing shows. Said as a Cut says its own (`note_cut_cavity`). Where
                // the cut also left a body in pieces, what is missing from one of them is not what
                // the cut took, so no figure is given.
                let whole = st.bodies.len() == before.len();
                for (name, old) in &named {
                    if let Some(now) = st.body(name).filter(|now| gained_void(old, &now.body)) {
                        let taken = if whole { taken_note(old, &now.body) } else { String::new() };
                        append_warning(warning, DEBOSS_CAVITY.on(name, &taken));
                    }
                }
                if let Some(floors) = floors {
                    for (name, old) in &named {
                        if st.body(name).is_some_and(|b| old.same(&b.body)) {
                            continue;
                        }
                        // Every body the cut left of this one, its separate pieces among them.
                        let left: Vec<_> =
                            st.bodies.iter().map(|b| b.traced().lineage).filter(|l| l.as_ref().is_none_or(|l| is_of(l, name))).collect();
                        if floor_left(&left.iter().map(Option::as_ref).collect::<Vec<_>>(), &floors) == Some(false) {
                            append_warning(warning, deboss_through_note(name, d));
                        }
                    }
                }
            }
            Ok(())
        }
        FeatureKind::Rib { growth, .. } => {
            // The rib is built against the bodies where its sketch is drawn: a body of another,
            // moved component is met where it is shown (#17655), whether it takes part or only
            // stops the wall.
            let shown = targets_as_shown(st, f, &["*".to_string()])?;
            let tools = rib_tools(doc, vals, &shown, f)?;
            if growth.is_some() {
                let mut bounds = Aabb3::EMPTY;
                for tool in &tools {
                    bounds = bounds.union(&tool.body.exact_bounds()?);
                }
                st.rib_bounds.insert(f.id, bounds);
            }
            apply_traced(doc, st, f, tools, feature_op(f).0, &[])?;
            round_rib_roots(vals, st, f, None)
        }
        FeatureKind::ReplaceFace { faces, target, body } => {
            let tp = doc.resolve_plane_in(vals, target, 0, f.component, Some(st))?;
            let i = body_at(st, body, &crate::plain(faces))?;
            let Some(mb) = st.bodies.get(i).cloned() else { return Err(DocError::Invalid("body".into())) };
            // Each face moved is a step of the body's lineage, as Offset Face's is: without it no face of
            // the result could take a sketch's attachment.
            let mut b = mb.traced();
            for p in faces {
                // (by the faces before this one)
                let changed = !b.body.same(&mb.body);
                let n = planar_normal_at(&b.body, p.0)
                    .ok_or_else(|| DocError::Invalid("not supported yet: replacing a face that is not planar".into()))?;
                // A parallel target moves the face along its normal (Offset Face); a target at an
                // angle turns it, then moves it, onto the plane (Transform Face's kernel call).
                match cad_geom::plane_geom::face_onto_plane(p.0, n, &tp) {
                    Some(FaceOntoPlane::Offset(d)) => {
                        if d.abs() > 1e-9 {
                            refuse_round_left_on_edge(MovedBy { doc, f, history }, &mb, changed.then_some(&b), &[p.0], None)?;
                            b = Traced::step(kernel::offset_faces(&b.body, &[p.0], d)?, &[&b]);
                        }
                    }
                    Some(FaceOntoPlane::Turn { origin, axis, angle, translate }) => {
                        refuse_round_left_on_edge(
                            MovedBy { doc, f, history },
                            &mb,
                            changed.then_some(&b),
                            &[p.0],
                            Some((translate, origin, axis, angle)),
                        )?;
                        b = Traced::step(kernel::transform_face(&b.body, p.0, translate, origin, axis, angle)?, &[&b]);
                    }
                    None => return Err(DocError::Invalid("not supported yet: replacing a face that is not planar".into())),
                }
            }
            if let Some(slot) = st.bodies.get_mut(i) {
                *slot = mb.remade(b);
            }
            Ok(())
        }
        FeatureKind::Align { bodies, body_features, .. } => {
            let resolved_bodies = resolve_body_inputs(doc, st, f, bodies, body_features, warning)?;
            let m = align_motion(doc, vals, &f.kind, f.component, st)?;
            if resolved_bodies.is_empty() {
                return Err(DocError::Invalid("no bodies to align".into()));
            }
            if !body_features.is_empty() && !(doc.occurrences.is_empty() && doc.body_offsets.is_empty()) && resolved_bodies.len() > 1 {
                super::check_same_body_frame(doc, st, &resolved_bodies, "aligned")?;
            }
            for n in &resolved_bodies {
                let i = st.bodies.iter().position(|b| &b.name == n).ok_or_else(|| DocError::Unknown(format!("body `{n}`")))?;
                if let Some(mb) = st.bodies.get_mut(i) {
                    let nb = kernel::transform_matrix(&mb.body, m)?;
                    // A rigid alignment keeps each face's identity. Carry the transform's
                    // exact history, as Move does, instead of naming the result by overlap
                    // with the body still at its old position (#20288).
                    *mb = mb.remade(Traced::step(nb, &[&mb.traced()]));
                    crate::body_transfer_sheet::move_surface_sheet(&mut st.surface_sheets, mb, &m)?;
                }
            }
            Ok(())
        }
        FeatureKind::Remove { bodies, body_features } => {
            let resolved_bodies = bodies_to_remove(doc, st, f, bodies, body_features, warning)?;
            if resolved_bodies.is_empty() {
                if f.added_by_open.is_some() {
                    return Ok(());
                }
                return Err(DocError::Invalid("no bodies to remove".into()));
            }
            for n in &resolved_bodies {
                if st.body(n).is_none() {
                    return Err(DocError::Unknown(format!("body `{n}`")));
                }
            }
            st.bodies.retain(|b| !resolved_bodies.iter().any(|t| *t == b.name));
            // A removed joint plate's weld runs go with it.
            st.joint_welds.retain(|w| !resolved_bodies.iter().any(|t| *t == w.plate));
            // A body kept as it was saved comes back in the next feature, and its sheet stays for it.
            let saved = rebuilt_of_saved_body(doc, f);
            st.surface_sheets.retain(|s| saved == Some(s.body.as_str()) || !resolved_bodies.iter().any(|t| *t == s.body));
            // It is the sheet of the body this version builds, not of the one that comes back: built
            // from it, a later feature would drop the saved shape without a word (#41034).
            if let Some(i) = st.surface_sheets.iter().position(|s| saved == Some(s.body.as_str()))
                && let Some(base) = doc.feature_index(f.id).and_then(|i| doc.features.get(i + 1))
                && let Some(sk) = st.surface_sheets.get_mut(i)
            {
                sk.altered_by = Some(base.name.clone());
                sk.kept_as_saved.clone_from(&sk.altered_by);
            }
            Ok(())
        }
        _ => Err(DocError::Invalid(format!("{} is not evaluated here", f.name))),
    }
}

/// The move an Align (`kind`, a feature of `component`) makes of its bodies in the model `st`,
/// in that component's frame, as its evaluation does: the turn that makes the sides meet about
/// `from`, the offset (along a target plane's normal only), then `angle` about the target's way.
/// Its preview shows the bodies moving along it. `Invalid` for another kind.
pub fn align_motion(doc: &Document, vals: &BTreeMap<String, Value>, kind: &FeatureKind, component: u64, st: &ModelState) -> Result<crate::Mat> {
    let FeatureKind::Align {
        from,
        to,
        from_normal,
        to_normal,
        flip,
        flip_moves_only,
        from_plane,
        to_plane,
        axes,
        from_frame,
        to_frame,
        angle,
        coaxial,
        ..
    } = kind
    else {
        return Err(DocError::Invalid("not an Align".into()));
    };
    use solidcraft_kernel::affine;
    let axes = match axes {
        None => None,
        Some(crate::AlignAxes::World(dirs)) => Some(dirs),
        Some(crate::AlignAxes::Frame { match_axes }) => {
            let (Some(a), Some(b)) = (from_frame, to_frame) else {
                return Err(DocError::Invalid("Select a From frame and a To frame to match directions".into()));
            };
            if *coaxial || from_plane.is_some() || to_plane.is_some() {
                return Err(DocError::Invalid("Frame alignment cannot be combined with a plane or coaxial placement".into()));
            }
            let turn = angle.as_ref().map_or(Ok(0.0), |e| val(vals, e, Kind::Angle))?;
            return crate::AlignFrame::motion(&a.placement(doc, st)?, &b.placement(doc, st)?, *flip, turn, *match_axes);
        }
    };
    let unit = |v: Vec3| affine::directed_unit(v.into()).map(Vec3::from);
    // A plane on either side is worked out now, so the bodies follow it when it moves.
    let (mut from, mut from_normal) = (from.0, from_normal.and_then(|n| unit(n.0)));
    if let Some(p) = from_plane {
        let pl = doc.resolve_plane_in(vals, p, 0, component, Some(st))?;
        (from, from_normal) = (pl.origin, Some(pl.normal()));
    }
    // So is a frame (#6257): its origin and z, found again from the geometry.
    if let Some(fr) = from_frame {
        let (o, z) = fr.resolve(doc, st)?;
        (from, from_normal) = (o, Some(z));
    }
    let target = match to_frame {
        Some(_) => None,
        None => to_plane.as_ref().map(|p| doc.resolve_plane_in(vals, p, 0, component, Some(st))).transpose()?,
    };
    let (to, to_normal) = match (to_frame, &target) {
        (Some(fr), _) => fr.resolve(doc, st).map(|(o, z)| (o, Some(z)))?,
        (None, Some(pl)) => (pl.origin, Some(pl.normal())),
        (None, None) => (to.0, to_normal.and_then(|n| unit(n.0))),
    };
    // Flipped, a side that faces no way faces against a plane or frame on the other side.
    let derive = *flip && !*flip_moves_only;
    let from_held = from_plane.is_some() || from_frame.is_some();
    let to_held = to_frame.is_some() || target.is_some();
    let ways = match (from_normal, to_normal) {
        (Some(a), Some(b)) => Some((a, b)),
        (None, Some(b)) if derive && to_held => Some((b * -1.0, b)),
        (Some(a), None) if derive && from_held => Some((a, a * -1.0)),
        _ => None,
    };
    // Coaxial: onto the target's axis, never a plane (a re-pick may have made the target one).
    let coaxial = ways.map(|(_, b)| b).filter(|_| *coaxial && target.is_none());
    let mut m = translation(Vec3::ZERO);
    if let Some((a, b)) = ways {
        // Turn `a` onto −b (faces meet) or b (flipped), about the `from` point. Coaxial, the
        // bodies turn the least way onto the axis, and `flip` turns them over from there.
        let meet = coaxial.and_then(|_| affine::same_sense(b.into(), a.into())).map_or(b * -1.0, Vec3::from);
        let want = if *flip { meet * -1.0 } else { meet };
        if let Some((axis, ang)) = affine::turn_between(a.into(), want.into())
            && ang.abs() > 1e-12
        {
            m = rotation(from, axis.into(), ang);
        }
    }
    // Onto a plane the point goes straight along the plane's normal (nothing slides
    // across it); onto a point it lands on it.
    let along = |n: Vec3| affine::distance_along(from.into(), n.into(), to.into());
    let d = match (&target, to_normal, coaxial) {
        (Some(_), Some(n), _) => n * along(n),
        // Across the target's axis only: the bodies keep their place along it.
        (None, _, Some(n)) => (to - from) - n * along(n),
        _ => to - from,
    };
    // Point-to-point alignment can keep only the chosen world X/Y/Z directions,
    // stored in the bodies' frame. A missing list means all three (the full offset).
    let d = match axes {
        None => d,
        Some(dirs) if dirs.is_empty() => {
            return Err(DocError::Invalid("the align axes enable none of X, Y and Z".into()));
        }
        Some(dirs) => {
            let mut kept = Vec3::ZERO;
            let mut used = false;
            for a in dirs {
                if let Some(a) = unit(a.0) {
                    kept += a * affine::distance_along([0.0; 3], a.into(), d.into());
                    used = true;
                }
            }
            if !used {
                return Err(DocError::Invalid("the align axes have no direction".into()));
            }
            kept
        }
    };
    m[3][0] += d.x;
    m[3][1] += d.y;
    m[3][2] += d.z;
    // Then the turn about the target's direction, through where `from` landed.
    if let Some(e) = angle {
        let a = val(vals, e, Kind::Angle)?;
        if !a.is_finite() {
            return Err(DocError::Invalid("the Align angle is not a finite number".into()));
        }
        let n = to_normal
            .ok_or_else(|| DocError::Invalid("an Align angle turns about the target's direction: move onto a frame, a face or a plane".into()))?;
        if a.abs() > 1e-12 {
            m = crate::mat_mul(&rotation(apply_point(&m, from), n, a), &m);
        }
    }
    Ok(m)
}

/// Round only the edges between a broad side of a new wall and a face of the part.
/// The join has already split these edges at intersections. Edges between two walls,
/// across their open ends or along their tops are not roots.
pub(super) fn round_rib_roots(vals: &BTreeMap<String, Value>, st: &mut ModelState, src: &Feature, before_copy: Option<&ModelState>) -> Result<()> {
    use crate::lineage::Operand;
    use kernel::history::FaceOrigin;

    let FeatureKind::Rib { fillet: Some(e), normal, growth, curves, thickness_side, .. } = &src.kind else { return Ok(()) };
    let radius = val(vals, e, Kind::Length)?;
    if radius == 0.0 {
        return Ok(());
    }
    if !radius.is_finite() || radius < 0.0 {
        return Err(DocError::Invalid("the root fillet radius must be zero or positive".into()));
    }
    // Its own body stands on the part's face with no edge between them to round.
    if matches!(src.kind, FeatureKind::Rib { new_body: true, .. }) {
        return Err(DocError::Invalid("a root fillet needs the walls joined to the part: set the operation to Join".into()));
    }

    #[derive(PartialEq)]
    enum Face {
        Wall,
        Support,
        Other,
    }
    let mut rounded = false;
    for mb in &mut st.bodies {
        let Some(lineage) = mb.lineage() else { continue };
        let face_kind = |origin: &FaceOrigin| {
            let FaceOrigin::Face { operand, face } = *origin else { return Face::Other };
            let roles = match lineage.operands.get(operand).map(AsRef::as_ref) {
                Some(Operand::Made(roles)) if before_copy.is_none() => roles,
                Some(Operand::CopiedTool { roles, feature, .. }) if before_copy.is_some() && *feature == src.id => roles,
                Some(Operand::Body(name) | Operand::Copy { body: name, .. }) => {
                    // The original wall and the plate are now one operand. A crossing with
                    // the original wall is no more a root than a crossing within one Web.
                    if let Some(body) = before_copy.and_then(|before| before.body(name)) {
                        let names = crate::naming::names(body);
                        if names.verified(face) && names.faces.get(face).and_then(|n| crate::persistent_name::made_by(n)) == Some(src.id) {
                            return Face::Other;
                        }
                    }
                    return Face::Support;
                }
                Some(Operand::Stage(_) | Operand::CopiedTool { .. }) => return Face::Support,
                _ => return Face::Other,
            };
            // In plane the walls are the two extrusion caps. Along the normal they
            // are the two offsets of the sketched curve, never the start/end cuts. A wall
            // along a selected direction spans its sketch line, so its caps, unless they are
            // drafted, are named by the side of the line they lie on.
            let side = |role: &String| {
                if *normal {
                    // To one side of its curve, one of the two walls lies on the curve and is named by it.
                    role.starts_with("wall:") && (role.ends_with(":left") || role.ends_with(":right"))
                        || !thickness_side.is_center() && role.strip_prefix("side:").is_some_and(|id| curves.iter().any(|c| c == id))
                } else {
                    matches!(role.as_str(), "start" | "end") || (growth.is_some() && matches!(role.as_str(), "bottom" | "top"))
                }
            };
            if roles.get(face).is_some_and(|names| names.iter().any(side)) { Face::Wall } else { Face::Other }
        };
        let faces: Vec<_> = lineage
            .history
            .faces
            .iter()
            .map(|f| {
                let mut origins = f.origins.iter().map(face_kind);
                let first = origins.next().unwrap_or(Face::Other);
                if origins.all(|kind| kind == first) { first } else { Face::Other }
            })
            .collect();
        let mut edges = Vec::new();
        for (index, edge) in lineage.history.edges.iter().enumerate() {
            let [a, b] = edge.faces.as_slice() else { continue };
            if matches!((faces.get(*a), faces.get(*b)), (Some(Face::Wall), Some(Face::Support)) | (Some(Face::Support), Some(Face::Wall))) {
                edges.push(
                    kernel::picks::edge_middle(&mb.body, index)?.ok_or_else(|| DocError::Invalid("cannot locate the root fillet edge".into()))?,
                );
            }
        }
        if !edges.is_empty() {
            let body = kernel::fillet(&mb.body, &edges, radius)?;
            *mb = mb.remade(mb.traced().then(body));
            rounded = true;
        }
    }
    // A fixed-depth copy can land away from the support. Keep the join's separate-pieces
    // warning in that case. An error rounding an actual edge still propagates above.
    if !rounded && before_copy.is_none() {
        return Err(DocError::Invalid("the root fillet needs a wall side that meets the part".into()));
    }
    Ok(())
}

/// The body the Remove feature `f` takes away only for a base feature to bring it in as it was
/// saved, the next one or, where several such Remove features stand together, the one as far after
/// the last of them as `f` is before it. Opening a design adds the two for a body this version
/// builds differently (the engine's `kept_as_saved` knows them the same way). `None` for any other
/// Remove, `body.remove_history`'s included, whose body has no sheet metal features any more.
pub(super) fn rebuilt_of_saved_body<'a>(doc: &'a Document, f: &'a Feature) -> Option<&'a str> {
    let FeatureKind::Remove { bodies, .. } = &f.kind else { return None };
    let next = doc.feature_index(f.id)? + 1;
    let between = doc.features.iter().skip(next).take_while(|g| matches!(g.kind, FeatureKind::Remove { .. })).count();
    if !doc.features.iter().skip(next + between).take(between).all(|g| matches!(g.kind, FeatureKind::Import { .. })) {
        return None;
    }
    let base = doc.features.get(next + 2 * between).filter(|g| !g.suppressed)?;
    let FeatureKind::Import { file, step, components, records, body_index: None, .. } = &base.kind else { return None };
    let [body] = base.body_names.as_slice() else { return None };
    if !components.is_empty() || (records.is_none() && step.is_empty()) {
        return None;
    }
    let base_called = |what: &str| base.name.strip_prefix(file.as_str()).is_some_and(|rest| rest.starts_with(what));
    let called = base_called(" Saved Model");
    // The base feature may have been renamed since; its Remove still says whose it is.
    let named = f.name.strip_prefix("Remove ").is_some_and(|rest| rest.starts_with(file.as_str()));
    if !called && (!named || base_called(" Base")) {
        return None;
    }
    let names = || bodies.iter().map(|b| b.0.as_str());
    // Not where a Remove feature further up takes that body: `f` is then another body's, whose base
    // feature is gone.
    let others = || {
        let above = doc.features.iter().take(next.saturating_sub(1)).rev();
        above
            .map_while(|g| if let FeatureKind::Remove { bodies, .. } = &g.kind { Some(bodies) } else { None })
            .flatten()
            .any(|b| b.0 == *body || b.0 == *file)
    };
    let only = || names().next().filter(|_| called && bodies.len() == 1 && between == 0 && !others());
    names().find(|b| b == body).or_else(|| names().find(|b| b == file)).or_else(only)
}

/// A separate rib or web makes one fitted tool. Each cut keeps its own face lineage,
/// including the face of the supporting solid where a wall ends.
fn fitted_rib_tool(st: &ModelState, walls: Vec<Traced>, curves: &[String]) -> Result<Traced> {
    let supports: Vec<_> = st.bodies.iter().filter(|b| !b.body.is_mesh() && !b.body.is_surface()).collect();
    kernel::trim_and_union(
        walls,
        &supports,
        |wall, mb| Ok(kernel::boolean(&wall.body, &mb.body, BoolOp::Cut)?.map(|next| Traced::step(next, &[wall, &mb.traced()]))),
        |index, mb| {
            let curve = curves.get(index).map(|id| format!(" along `{id}`")).unwrap_or_default();
            DocError::Invalid(format!("the wall{curve} lies entirely inside the part after trimming to {}", mb.name))
        },
        union_all,
    )?
    .ok_or_else(|| DocError::Invalid("the rib made no solid".into()))
}

/// Pattern markers, member keys and path bounds rebuild the seed in the model *after*
/// the feature ran. Its own separate result cannot support or trim that seed. Actual
/// copies still meet every solid at their new placement.
pub(super) fn rib_source_tools(doc: &Document, vals: &BTreeMap<String, Value>, st: &ModelState, src: &Feature) -> Result<Vec<Traced>> {
    let mut shown = targets_as_shown(st, src, &["*".to_string()])?;
    if matches!(src.kind, FeatureKind::Rib { new_body: true, .. }) && shown.bodies.iter().any(|b| b.feature == src.id) {
        shown.to_mut().bodies.retain(|b| b.feature != src.id);
    }
    rib_tools(doc, vals, &shown, src)
}

/// The walls of rib `f` where it is drawn ([`rib_walls`]).
pub(super) fn rib_tools(doc: &Document, vals: &BTreeMap<String, Value>, st: &ModelState, f: &Feature) -> Result<Vec<Traced>> {
    rib_walls(doc, vals, st, f, None, &[], None)?
}

/// What a copy keeps of one wall of a rib, whichever way the bodies lie at the copy.
#[derive(Clone, Copy)]
pub(super) enum WallSide {
    /// A drafted wall that reaches both sides of its curves in the sketch plane: the direction
    /// in the sketch it narrows in by default (away from the nearer body).
    Narrows(Vec2),
    /// A wall on one side of the sketch plane, along its normal: 1 where it grew with the
    /// normal and −1 against it, before `flip`.
    Grows(f64),
}

/// [`WallSide`] of each wall of rib `f`, built against `st` where it is drawn, for a copy to keep
/// ([`rib_walls`]).
pub(super) fn rib_sides(doc: &Document, vals: &BTreeMap<String, Value>, st: &ModelState, f: &Feature) -> Result<Vec<WallSide>> {
    Ok(walls_before_fitting(doc, vals, st, f, None, &[], None)?.into_iter().filter_map(|(_, side)| side).collect())
}

/// Whether a copy of rib `f` keeps a side of the rib's own ([`rib_sides`]): the taper of a
/// drafted wall on both sides of its curves in the sketch plane, without a pull direction; or the
/// side of the sketch a one-sided wall along the normal grows to, on ribs saved with
/// `copies_keep_side`.
pub(super) fn rib_copies_keep_sides(f: &Feature) -> bool {
    matches!(
        f.kind,
        FeatureKind::Rib { draft: Some(_), pull: None, symmetric: true, normal: false, .. }
            | FeatureKind::Rib { normal: true, symmetric: false, copies_keep_side: true, .. }
    )
}

/// The walls of rib `f` (one per curve for a web), each run until it meets the bodies. `at`
/// moves the rib's sketch first: a pattern's or mirror's copy of the rib is built again where
/// the copy is, against the bodies there (#4593), as a hole is drilled again at each copy.
/// `own` is what a copy keeps of the rib's own walls ([`rib_sides`]). A separate rib or web is one
/// fitted tool, with no side of its own. `seed_direction` is the direction the rib's own walls grew
/// in, already resolved, for a copy of a rib along a selected direction ([`rib_direction`]).
///
/// A separate rib or web whose every wall lies entirely inside the part has nothing to make:
/// `Ok(Err(why))`, so that a copy of it can be left out. A web with only some of its walls
/// buried is an error, wherever it is.
pub(super) fn rib_walls(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    st: &ModelState,
    f: &Feature,
    at: Option<&crate::Mat>,
    own: &[WallSide],
    seed_direction: Option<Vec3>,
) -> Result<std::result::Result<Vec<Traced>, DocError>> {
    let walls = walls_before_fitting(doc, vals, st, f, at, own, seed_direction)?;
    let walls: Vec<Traced> = walls.into_iter().map(|(wall, _)| wall).collect();
    // Join deliberately runs a wall a little way into its supports. A removable
    // divider must end on those faces without losing any of its walls.
    let FeatureKind::Rib { new_body: true, curves, .. } = &f.kind else { return Ok(Ok(walls)) };
    check_tool_budget(&walls)?;
    match fitted_rib_tool(st, walls.clone(), curves) {
        Ok(tool) => Ok(Ok(vec![tool])),
        Err(why) => {
            for wall in &walls {
                if !wall_consumed(st, wall)? {
                    return Err(why);
                }
            }
            Ok(Err(why))
        }
    }
}

/// Whether the solids `wall` ends on cut all of it away, as [`fitted_rib_tool`] cuts it.
fn wall_consumed(st: &ModelState, wall: &Traced) -> Result<bool> {
    let mut rest = wall.body.clone();
    for mb in st.bodies.iter().filter(|b| !b.body.is_mesh() && !b.body.is_surface()) {
        let Some(next) = kernel::boolean(&rest, &mb.body, BoolOp::Cut)? else { return Ok(true) };
        rest = next;
    }
    Ok(false)
}

/// `copy` of a separate rib or web without the material the copies made before it (`earlier`, each
/// with its [`exact_box`]) already fill, so where two copies cross the earlier body has the
/// crossing, as it does where a copy crosses the wall itself (#38232). How far the copy's walls
/// run is not changed. A copy the earlier ones fill completely stays whole.
pub(super) fn rib_copy_beside(copy: Traced, bounds: &Option<Aabb3>, earlier: &[(Option<Aabb3>, Traced)]) -> Result<Traced> {
    let mut rest = copy.clone();
    for (_, other) in earlier.iter().filter(|(b, _)| !boxes_apart(bounds, b)) {
        let Some(next) = kernel::boolean(&rest.body, &other.body, BoolOp::Cut)? else { return Ok(copy) };
        rest = Traced::step(next, &[&rest, other]);
    }
    Ok(rest)
}

/// The walls of [`rib_walls`] as they run into the bodies, a separate rib's not yet fitted.
fn walls_before_fitting(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    st: &ModelState,
    f: &Feature,
    at: Option<&crate::Mat>,
    own: &[WallSide],
    seed_direction: Option<Vec3>,
) -> Result<Vec<(Traced, Option<WallSide>)>> {
    let FeatureKind::Rib {
        start_mode,
        start_offset,
        end_mode,
        end_offset,
        sketch,
        curves,
        growth,
        thickness,
        depth,
        draft,
        pull,
        thickness_at,
        flip,
        web,
        normal,
        extend,
        whole_curves,
        symmetric,
        thickness_side,
        ..
    } = &f.kind
    else {
        return Err(DocError::Invalid(format!("{} is not a rib", f.name)));
    };
    let mut thickness_side = *thickness_side;
    let mut ss = st.sketch(sketch.0).ok_or_else(|| DocError::Unknown(format!("sketch {sketch}")))?.clone();
    // The sketch's normal as the copy carries it: a mirrored plane's own normal points the other
    // way, and a wall on both sides of the sketch would narrow the wrong way.
    let mut normal_there = None;
    if let Some(m) = at {
        let p = ss.plane;
        normal_there = Some(crate::apply_vector(m, p.normal()));
        ss.plane = Plane::new(apply_point(m, p.origin), crate::apply_vector(m, p.x), crate::apply_vector(m, p.y))
            .ok_or_else(|| DocError::Invalid("the rib's sketch plane at the copy".into()))?;
        // A mirror (a map of negative determinant) turns the copy's plane over: its normal points
        // away from the mirrored normal, and the sides of an in-plane rib's wall are measured
        // along it. A normal rib's sides lie in the plane, where the mirrored curves already
        // carry them.
        if !*normal && kernel::affine::linear_determinant(m) < 0.0 {
            thickness_side = match thickness_side {
                crate::RibThicknessSide::Center => crate::RibThicknessSide::Center,
                crate::RibThicknessSide::Side1 => crate::RibThicknessSide::Side2,
                crate::RibThicknessSide::Side2 => crate::RibThicknessSide::Side1,
            };
        }
    }
    let t = val(vals, thickness, Kind::Length)?;
    if !(t > 0.0) {
        return Err(DocError::Invalid("the rib thickness must be positive".into()));
    }
    let angle = draft.as_deref().map(|e| val(vals, e, Kind::Angle)).transpose()?.unwrap_or_default();
    if !angle.is_finite() || angle.abs() >= std::f64::consts::FRAC_PI_2 {
        return Err(DocError::Invalid("the rib draft angle must be between −90° and 90°".into()));
    }
    let draft = RibDraft {
        angle,
        pull: pull.map(|d| at.map_or(d.0, |m| crate::apply_vector(m, d.0))),
        both_sides: None,
        at_support: *thickness_at == RibThicknessAt::Support,
    };
    let depth = match depth {
        Some(e) => Some(val(vals, e, Kind::Length)?)
            .filter(|d| *d > 0.0)
            .ok_or_else(|| DocError::Invalid("the rib depth must be positive".into()))
            .map(Some)?,
        None => None,
    };
    if curves.is_empty() || curves.len() > 1000 {
        return Err(DocError::Invalid("a rib needs 1…1000 sketch curves".into()));
    }
    let read = |mode: RibEndMode, offset: &Option<crate::Expr>| -> Result<_> {
        let amount = match offset {
            Some(e) => val(vals, e, Kind::Length)?,
            None if mode == RibEndMode::Distance => return Err(DocError::Invalid("a rib end in distance mode needs an offset".into())),
            None => 0.,
        };
        if !amount.is_finite() || mode == RibEndMode::Support && amount < 0. {
            return Err(DocError::Invalid("the rib end clearance must be zero or positive".into()));
        }
        Ok((mode, amount))
    };
    let ends = [read(*start_mode, start_offset)?, read(*end_mode, end_offset)?];
    if let Some(growth) = growth {
        if *normal || *extend || *symmetric || !thickness_side.is_center() {
            return Err(DocError::Invalid(
                "a custom rib direction cannot be combined with Normal, Extend ends, Symmetric or a thickness side".into(),
            ));
        }
        if !*web && curves.len() != 1 {
            return Err(DocError::Invalid("a custom rib direction needs one straight line. Use Web for several lines".into()));
        }
        let direction = match seed_direction {
            Some(dir) => dir,
            None => rib_direction(doc, vals, st, f.component, growth)?,
        };
        // A pattern or mirror copies the direction as well as the run. Resolve the
        // original reference once, before applying the placement to that vector.
        let direction = at.map_or(direction, |m| crate::apply_vector(m, direction));
        let participants = effective_participants(st, f);
        let supports: Vec<_> = to_next_bodies(st)
            .into_iter()
            .filter_map(|i| st.bodies.get(i))
            .filter(|b| participants.is_empty() || participants.iter().any(|name| name == "*" || name == &b.name))
            .collect();
        return curves
            .iter()
            .map(|id| {
                let ci = ss.sketch.curve_index(id).ok_or_else(|| DocError::Unknown(format!("curve `{id}`")))?;
                let Some(CurveKind::Line { a, b }) = ss.sketch.curves.get(ci).map(|c| &c.kind) else {
                    return Err(DocError::Invalid(format!("a custom rib direction needs a straight line, but `{id}` is not straight")));
                };
                let point =
                    |p| ss.sketch.point(p).map(|p| ss.plane.to_world(p)).ok_or_else(|| DocError::Invalid(format!("missing endpoint of `{id}`")));
                // The run the wall grows from, with the ends where they were asked to stop.
                let path = rib_path(st, &ss, std::slice::from_ref(id), ends, false, false)?;
                let run = match path.adjusted.as_deref() {
                    None => [point(*a)?, point(*b)?],
                    Some([(line, _)]) => [line.start(), line.end()].map(|p| ss.plane.to_world(p)),
                    Some(_) => return Err(DocError::Invalid(format!("the ends of `{id}` do not leave one straight run"))),
                };
                let wall = cad_geom::plane_geom::DirectedWall::new(run, direction, *flip)
                    .ok_or_else(|| DocError::Invalid(format!("the rib direction must be nonzero and cannot run parallel to `{id}`")))?;
                directed_rib(st, &supports, &wall, id, t, depth, draft).map(|wall| (wall, None))
            })
            .collect();
    }
    // A rib's curves are one chain in whatever order they were picked: listed end to end they
    // are read as listed, else along the chain they make (as a sweep's path is).
    let groups: Vec<Vec<String>> = if *web {
        curves.iter().map(|c| vec![c.clone()]).collect()
    } else if chain_points(&ss, curves).is_ok() {
        vec![curves.clone()]
    } else {
        vec![ss.chain_order(curves).unwrap_or_else(|_| curves.clone())]
    };
    let mut tools = Vec::new();
    for (i, g) in groups.iter().enumerate() {
        let path = rib_path(st, &ss, g, ends, *extend, *normal && draft.angle != 0.0)?;
        tools.push(if *normal {
            let draft = RibDraft { both_sides: normal_there, ..draft };
            // The side the rib's own wall took, seen from the copy's sketch plane: a mirrored
            // plane's normal points against the mirrored normal.
            let kept = match (own.get(i), normal_there) {
                (Some(WallSide::Grows(side)), Some(n)) => Some(if cad_geom::facing::opposed(n, ss.plane.normal()) { -side } else { *side }),
                _ => None,
            };
            let (wall, grew) = rib_tool_normal(st, &ss, g, t, depth, *flip, path, *whole_curves, *symmetric, thickness_side, draft, kept)?;
            (wall, grew.map(WallSide::Grows))
        } else {
            let narrows = match own.get(i) {
                Some(WallSide::Narrows(n)) => Some(ss.plane.dir_to_world(*n)),
                _ => None,
            };
            let draft = RibDraft { both_sides: narrows, ..draft };
            let (wall, narrows) = rib_tool(st, &ss, g, t, depth, *flip, path, *whole_curves, *symmetric, thickness_side, draft)?;
            (wall, Some(WallSide::Narrows(narrows)))
        });
    }
    Ok(tools)
}

/// A picked direction in the wall's frame. An oriented axis keeps its sense,
/// while an unoriented edge uses a stable sense independent of the order of its vertices.
pub(super) fn rib_direction(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    st: &ModelState,
    component: u64,
    growth: &crate::RibGrowth,
) -> Result<Vec3> {
    use crate::construct::{GeoRef, straight_direction};
    let line = match growth {
        crate::RibGrowth::Vector { dir } => {
            return crate::unit_direction(dir.0).ok_or_else(|| DocError::Invalid("the rib growth vector must be nonzero".into()));
        }
        crate::RibGrowth::Reference { line } => &line.0,
    };
    let resolved = match line {
        GeoRef::Axis { feature } => construction_axis_in(Some(doc), st, *feature, component).map(|(_, d)| d),
        GeoRef::Datum { .. } => crate::construct::model_axis_in(Some(doc), st, line, component).map(|(_, d)| d),
        GeoRef::Edge { name: Some(_), .. } => straight_direction(doc, vals, st, line).map(crate::construct::canonical_dir),
        GeoRef::SketchCurve { .. } => straight_direction(doc, vals, &*construction_state(doc, st, component)?, line),
        GeoRef::World { .. } => {
            let axis = straight_direction(doc, vals, st, line)?;
            kernel::affine::line_in_frame(&doc.component_transform(component), [0.; 3], axis.into())
                .map(|(_, d)| d.into())
                .map_err(|_| DocError::Invalid("the rib's component frame is invalid".into()))
        }
        _ => return Err(DocError::Invalid("pick a straight edge, sketch line or axis for the rib direction".into())),
    };
    resolved.map_err(|e| DocError::Invalid(format!("reselect the rib direction: {e}")))
}

/// Run a straight wall past the supports and keep the portion from the sketch to
/// the first face across the entire thickness. A fixed depth measures travel instead.
fn directed_rib(
    st: &ModelState,
    supports: &[&ModelBody],
    wall: &cad_geom::plane_geom::DirectedWall,
    id: &str,
    thickness: f64,
    depth: Option<f64>,
    draft: RibDraft,
) -> Result<Traced> {
    let Some(travel) = depth else { return directed_rib_to_next(st, supports, wall, id, thickness, draft) };
    extrude_within_reach([0.0, travel])?;
    let half = thickness / 2.0;
    let region = wall.region(travel);
    let none = || DocError::Invalid("the rib made no solid".into());
    if draft.angle == 0.0 {
        return centered_extrude(&wall.plane, &region, -half, half, None, None, CapRoles::ByHeight, None)?.into_iter().next().ok_or_else(none);
    }
    let body = kernel::extrude(&wall.plane, std::slice::from_ref(&region), -half, half)?.into_iter().next().ok_or_else(none)?;
    let profile = crate::lineage::ProfileRoles::swept(None, Some(&region));
    let probes: Vec<_> = supports.iter().map(|b| RibBodyProbe::exact(&b.body)).collect();
    draft.wall(body, &profile, &wall.plane, wall.draft_section(), false, &RibStand::directed(&probes, wall, id, thickness, travel))
}

/// [`directed_rib`] with no depth: the wall from the sketch to the first face of `supports`.
fn directed_rib_to_next(
    st: &ModelState,
    supports: &[&ModelBody],
    wall: &cad_geom::plane_geom::DirectedWall,
    id: &str,
    thickness: f64,
    draft: RibDraft,
) -> Result<Traced> {
    use cad_geom::plane_geom::WallFace;
    let missed = || DocError::Invalid(format!("the rib direction does not reach a support across `{id}`. Flip the direction or choose another one"));
    if supports.is_empty() {
        return Err(missed());
    }
    // Size the wall against the bodies that can stop it. A distant,
    // excluded body could otherwise push it beyond the extrusion limit.
    let names: Vec<_> = supports.iter().map(|b| b.name.clone()).collect();
    let travel = through_all_distance(st, &wall.start, 0.0, &names)?;
    extrude_within_reach([0.0, travel])?;
    let probes: Vec<_> = supports.iter().map(|b| RibBodyProbe::exact(&b.body)).collect();
    let stand = RibStand::directed(&probes, wall, id, thickness, travel);
    let turn = (draft.angle != 0.0).then(|| draft.turn(&wall.plane, wall.draft_section(), false, &stand)).transpose()?;
    // The kernel works out the neutral plane from the pull, as `turn` does, at the point given here.
    let held = turn.as_ref().filter(|_| draft.at_support).map(|(neutral, _)| wall.with_thickness_at(neutral.origin));
    let wall = held.as_ref().unwrap_or(wall);
    let lean = turn.map(|(_, pull)| (pull, draft.angle));
    let bodies: Vec<_> = supports.iter().map(|b| &b.body).collect();
    let (body, faces, end) = kernel::wall_to_next(wall, travel, thickness, lean, &bodies)?;
    // The long sides answer to the names the same wall gives them with a depth.
    let ([low, high], [also_low, also_high]) = if draft.angle == 0.0 {
        extrude_cap_names(CapRoles::ByHeight, -thickness / 2.0, thickness / 2.0, None)
    } else {
        let swept = crate::lineage::ProfileRoles::swept(None, None);
        (swept.caps, swept.cap_synonyms)
    };
    let roles = faces
        .iter()
        .map(|face| match face {
            WallFace::Below => low.iter().chain(&also_low).cloned().collect(),
            WallFace::Above => high.iter().chain(&also_high).cloned().collect(),
            WallFace::Start | WallFace::Far | WallFace::End => Vec::new(),
        })
        .collect();
    let tool = Traced::made(body, Some(roles));
    match end {
        kernel::ToNextEnd::Stopped { body, .. } => {
            let operands: Vec<_> = supports.iter().map(|b| b.traced()).collect();
            let inputs: Vec<_> = std::iter::once(&tool).chain(&operands).collect();
            Ok(Traced::step(*body, &inputs))
        }
        kernel::ToNextEnd::NoBody | kernel::ToNextEnd::Missed { .. } if !faces.contains(&WallFace::Far) => Err(DocError::Invalid(format!(
            "the rib direction does not reach a support across `{id}` before the draft closes the rib. Reduce the draft angle, flip the direction or choose another one"
        ))),
        kernel::ToNextEnd::NoBody | kernel::ToNextEnd::Missed { .. } | kernel::ToNextEnd::RunsOnPast { .. } => Err(missed()),
        kernel::ToNextEnd::Unproved { .. } => Err(DocError::Invalid(format!("cannot verify where the rib on `{id}` first meets the support"))),
        kernel::ToNextEnd::Mixed => Err(DocError::Invalid(format!("the rib on `{id}` starts partly inside a support"))),
    }
}

/// Unit outward normal of the planar face through `p`: of the planar faces whose plane runs
/// through it, the one nearest it. A face elsewhere in such a plane (the wall of a notch, the end
/// of a rib, in line with a rim) is no pick of `p`, though its plane runs through it as exactly.
pub(super) fn planar_normal_at(b: &Body, p: Vec3) -> Option<Vec3> {
    if b.is_mesh() {
        return None;
    }
    let tol = (b.size() * 2e-3).max(1e-3);
    let topology = b.topology();
    let mut best: Option<(f64, f64, Vec3)> = None;

    for i in 0..topology.face_count() {
        let Some(plane) = b.planar_face(i) else { continue };
        let h = plane.height(p).abs();
        if h > tol * 5.0 {
            continue;
        }
        let local_p = plane.to_local(p);
        let mut loops: Vec<Ring<Vec2>> = Vec::new();
        let mut min_edge_dist = f64::INFINITY;

        for edges in topology.face_edge_loops(i).unwrap_or_default() {
            let mut pts = Vec::new();
            for (e, forward) in edges {
                let Some(edge) = b.edge_exact(e as usize) else { continue };
                let Ok(eval) = solidcraft_kernel::record_eval().curve(edge.parameters()) else { continue };
                let [t0, t1] = edge.interval;
                let n_samples = if matches!(edge.parameters(), solidcraft_kernel::api::record::brep::Curve::Line { .. }) { 1 } else { 8 };
                for k in 0..n_samples {
                    let frac0 = k as f64 / n_samples as f64;
                    let frac1 = (k + 1) as f64 / n_samples as f64;
                    let t_a = if forward { t0 + (t1 - t0) * frac0 } else { t1 - (t1 - t0) * frac0 };
                    let t_b = if forward { t0 + (t1 - t0) * frac1 } else { t1 - (t1 - t0) * frac1 };
                    if let (Some(a), Some(b)) = (eval.point(t_a), eval.point(t_b)) {
                        let seg_dist = p.dist_to_segment(a, b);
                        min_edge_dist = min_edge_dist.min(seg_dist);
                        if pts.is_empty() || pts.last().is_some_and(|last: &Vec2| last.dist(plane.to_local(a)) > 1e-9) {
                            pts.push(plane.to_local(a));
                        }
                    }
                }
            }
            if pts.len() >= 3 {
                loops.push(Ring::new(pts));
            }
        }

        let is_inside = if let Some(outer) = loops.iter().max_by(|a, b| a.signed_area().abs().total_cmp(&b.signed_area().abs())) {
            let inside_outer = outer.contains(local_p);
            let inside_hole = loops.iter().filter(|lp| !std::ptr::eq(*lp, outer)).any(|hole| hole.contains(local_p));
            inside_outer && !inside_hole
        } else {
            false
        };

        let face_dist = if is_inside { 0.0 } else { min_edge_dist };
        let candidate = (face_dist, h, plane.normal());
        if best.as_ref().is_none_or(|(bd, bh, _)| face_dist < *bd || ((face_dist - *bd).abs() < 1e-6 && h < *bh)) {
            best = Some(candidate);
        }
    }

    best.filter(|(d, ..)| *d < tol * 5.0).map(|(_, _, n)| n)
}

/// The curves of a chain as one polyline in sketch coordinates, in the order listed, each run
/// whole the way the chain goes (a spline or an ellipse arc is many segments): the first toward
/// the second and each next one on from where the one before ends.
pub(super) fn chain_points(ss: &SolvedSketch, ids: &[String]) -> Result<Vec<Vec2>> {
    sample_chain(ss, ids, None)
}

/// When requested, record the source curve and whether we walked it backwards for each chord.
fn sample_chain(ss: &SolvedSketch, ids: &[String], mut sources: Option<&mut Vec<(usize, bool)>>) -> Result<Vec<Vec2>> {
    let mut curves = Vec::with_capacity(ids.len());
    for (index, id) in ids.iter().enumerate() {
        let ci = ss.sketch.curve_index(id).ok_or_else(|| DocError::Unknown(format!("curve `{id}`")))?;
        let segs = ss.sketch.segs(ci);
        if !segs.is_empty() {
            curves.push((index, segs));
        }
    }
    let ends = |segs: &[Seg2]| segs.first().map(Seg2::start).zip(segs.last().map(Seg2::end));
    let mut chain: Vec<Seg2> = Vec::new();
    for (k, (index, segs)) in curves.iter().enumerate() {
        let Some((start, end)) = ends(segs) else { continue };
        let back = match chain.last().map(Seg2::end) {
            Some(at) => end.dist(at) < start.dist(at),
            None => curves.get(k + 1).and_then(|(_, next)| ends(next)).is_some_and(|(s, e)| start.dist(s) < 1e-6 || start.dist(e) < 1e-6),
        };
        let run: Vec<Seg2> = if back { segs.iter().rev().map(Seg2::reversed).collect() } else { segs.clone() };
        if let (Some(at), Some(first)) = (chain.last().map(Seg2::end), run.first())
            && first.start().dist(at) > 1e-5
        {
            return Err(DocError::Invalid("the rib curves are not connected end to end".into()));
        }
        if let Some(sources) = &mut sources {
            sources.extend(std::iter::repeat_n((*index, back), run.iter().map(chord_count).sum()));
        }
        chain.extend(run);
    }
    chain_samples(chain.iter())
}

fn chord_count(s: &Seg2) -> usize {
    if matches!(s, Seg2::Line { .. }) { 1 } else { 24 }
}

fn chain_samples<'a>(mut spans: impl Iterator<Item = &'a Seg2>) -> Result<Vec<Vec2>> {
    let Some(first) = spans.next() else { return Err(DocError::Invalid("no curves".into())) };
    let mut pts = vec![first.start()];
    for s in std::iter::once(first).chain(spans) {
        let n = chord_count(s);
        for k in 1..=n {
            pts.push(s.point_at(k as f64 / n as f64));
        }
    }
    Ok(pts)
}

/// A contour flange's profile, drawn on the sketch curves `ids` end to end in that order: each
/// curve's exact pieces (a line's or an arc's; see `Sketch::exact_segs`), each curve run the way
/// the profile goes, the first toward the second and each next one on from where the one before
/// ends, as [`chain_points`] reads a chain; and for each piece the sketch curve it was drawn on
/// and its key: the curve's id, with the piece's place on the curve as drawn (`s3.2`, from 1)
/// where the curve is drawn in several. A free-form curve (an ellipse, a conic, a spline) is
/// refused: its panel's flat has no closed form (#15743).
fn contour_profile(ss: &SolvedSketch, ids: &[String]) -> Result<(Vec<Seg2>, Vec<(String, String)>)> {
    let mut curves: Vec<(&String, Vec<Seg2>)> = Vec::with_capacity(ids.len());
    for id in ids {
        let ci = ss.sketch.curve_index(id).ok_or_else(|| DocError::Unknown(format!("curve `{id}`")))?;
        if ss.sketch.curves.get(ci).is_some_and(|c| c.kind.is_freeform()) {
            return Err(crate::sheet_surface_convert::free_form_contour(id));
        }
        let pieces = ss.sketch.exact_segs(ci).unwrap_or_else(|| ss.sketch.segs(ci));
        if pieces.is_empty() {
            return Err(DocError::Invalid(format!("the curve `{id}` in a contour flange has no length")));
        }
        curves.push((id, pieces));
    }
    let ends = |pieces: &[Seg2]| pieces.first().map(Seg2::start).zip(pieces.last().map(Seg2::end));
    let (mut segs, mut drawn): (Vec<Seg2>, Vec<(String, String)>) = (Vec::new(), Vec::new());
    for (k, (id, pieces)) in curves.iter().enumerate() {
        let Some((start, end)) = ends(pieces.as_slice()) else { continue };
        let back = match segs.last().map(Seg2::end) {
            Some(at) => end.dist(at) < start.dist(at),
            // The first runs toward the end nearer the next curve, however far apart the chain let them lie.
            None => curves.get(k + 1).and_then(|(_, next)| ends(next.as_slice())).is_some_and(|(s, e)| {
                let from = |p: Vec2| s.dist(p).min(e.dist(p));
                from(start) < from(end)
            }),
        };
        let n = pieces.len();
        let key = |i: usize| ((*id).clone(), if n == 1 { (*id).clone() } else { format!("{id}.{}", i + 1) });
        let run: Vec<(Seg2, (String, String))> = if back {
            pieces.iter().enumerate().rev().map(|(i, s)| (s.reversed(), key(i))).collect()
        } else {
            pieces.iter().enumerate().map(|(i, s)| (*s, key(i))).collect()
        };
        if let (Some(at), Some((first, _))) = (segs.last().map(Seg2::end), run.first())
            && first.start().dist(at) > 1e-5
        {
            return Err(DocError::Invalid("the contour flange's curves are not connected end to end".into()));
        }
        for (s, key) in run {
            segs.push(s);
            drawn.push(key);
        }
    }
    Ok((segs, drawn))
}

/// A run in traversal order. Only the tool's pieces change, never the driving sketch.
/// Both the depth probes and the exact outline use the same adjusted ends.
struct RibPath {
    sources: Vec<(usize, bool)>,
    points: Vec<Vec2>,
    adjusted: Option<Vec<(Seg2, usize)>>,
    extend: [bool; 2],
    fill: [bool; 2],
}

fn exact_rib_segments(ss: &SolvedSketch, ids: &[String], link: f64, mut reversed: Option<&mut Vec<bool>>) -> Option<Vec<(Seg2, usize)>> {
    // Each curve's exact pieces, each run the way the chain goes, as `chain_points` reads it.
    let mut near: Vec<(Seg2, usize)> = Vec::new();
    let mut curves: Vec<Vec<Seg2>> = Vec::with_capacity(ids.len());
    for id in ids {
        let ci = ss.sketch.curve_index(id)?;
        let pieces = ss.sketch.exact_segs(ci).unwrap_or_else(|| ss.sketch.segs(ci));
        if pieces.is_empty() {
            return None;
        }
        curves.push(pieces);
    }
    let ends = |pieces: &[Seg2]| pieces.first().map(Seg2::start).zip(pieces.last().map(Seg2::end));
    for (k, pieces) in curves.iter().enumerate() {
        let (s, e) = ends(pieces)?;
        let back = match near.last().map(|(seg, _)| seg.end()) {
            Some(at) => e.dist(at) < s.dist(at),
            None => curves.get(k + 1).and_then(|next| ends(next)).is_some_and(|(ns, ne)| s.dist(ns) < 1e-6 || s.dist(ne) < 1e-6),
        };
        let run: Vec<Seg2> = if back { pieces.iter().rev().map(Seg2::reversed).collect() } else { pieces.clone() };
        if let (Some(at), Some(first)) = (near.last().map(|(seg, _)| seg.end()), run.first())
            && first.start().dist(at) > link
        {
            return None;
        }
        if let Some(reversed) = &mut reversed {
            reversed.push(back);
        }
        near.extend(run.into_iter().map(|seg| (seg, k)));
    }
    Some(near)
}

fn rib_path(st: &ModelState, ss: &SolvedSketch, ids: &[String], ends: [(RibEndMode, f64); 2], extend: bool, track_sources: bool) -> Result<RibPath> {
    let mut sources = Vec::new();
    let extend = ends.map(|(mode, _)| extend && mode == RibEndMode::Auto);
    // The wedge fill reaches past a tip to meet a nearby wall. Only Automatic
    // and a support in contact allow it to move the chosen stop.
    let fill = ends.map(|(mode, gap)| mode == RibEndMode::Auto || mode == RibEndMode::Support && gap == 0.);
    if ends.iter().all(|(mode, _)| matches!(mode, RibEndMode::Auto | RibEndMode::Sketch)) {
        let points = sample_chain(ss, ids, track_sources.then_some(&mut sources))?;
        return Ok(RibPath { points, sources, adjusted: None, extend, fill });
    }
    let mut reversed = Vec::new();
    let path = exact_rib_segments(ss, ids, 1e-5, track_sources.then_some(&mut reversed))
        .ok_or_else(|| DocError::Invalid("the rib curves are not connected end to end".into()))?;
    let trim = |(mode, offset), start| -> Result<f64> {
        match mode {
            RibEndMode::Auto | RibEndMode::Sketch => Ok(0.),
            RibEndMode::Distance => Ok(offset),
            RibEndMode::Support => {
                let (at, along) = cad_geom::profile::path_end_ray(&ss.plane, &path, start)
                    .ok_or_else(|| DocError::Invalid("a rib end needs an open path".into()))?;
                let solids = st.bodies.iter().map(|b| &b.body).filter(|b| !b.is_mesh() && !b.is_surface());
                let distance = kernel::first_support_distance(solids, at, along)?.ok_or_else(|| {
                    let end = if start { "start" } else { "end" };
                    DocError::Invalid(format!("no support along the tangent at the {end} of the rib path"))
                })?;
                Ok(offset - distance)
            }
        }
    };
    let [start, end] = ends;
    let adjusted = cad_geom::profile::trim_open_path(&path, [trim(start, true)?, trim(end, false)?])
        .ok_or_else(|| DocError::Invalid("the rib needs an open path longer than the two end trims".into()))?;
    let points = chain_samples(adjusted.iter().map(|(seg, _)| seg))?;
    if track_sources {
        for (seg, index) in &adjusted {
            sources.extend(std::iter::repeat_n((*index, reversed[*index]), chord_count(seg)));
        }
    }
    Ok(RibPath { points, sources, adjusted: Some(adjusted), extend, fill })
}

/// Exact probes normally use the B-rep. Imported mesh bodies, and exact queries that
/// cannot answer, use the same indexed triangle probes as mesh walls did before.
/// A stop is never a geometric answer and must reach the caller.
/// One probe of a body serves a whole rib, so its exact queries are set up once, by the first.
struct RibBodyProbe<'a> {
    body: &'a Body,
    exact: std::cell::RefCell<Box<dyn kernel::api::BodyQueries + 'a>>,
    /// `None`: only the B-rep answers, and where it can't its error is the answer.
    mesh: Option<&'a Mesh>,
    fallback: std::cell::Cell<bool>,
    index: std::cell::OnceCell<solidcraft_geom::MeshIndex>,
    inside: std::cell::OnceCell<solidcraft_geom::InsideIndex<'a>>,
}

/// Where a ray meets one of the probed bodies, and whether it goes into the material there, where
/// the body tells it.
struct RibCut {
    probe: usize,
    at: f64,
    enters: Option<bool>,
    /// The record face, unless the body was met on its mesh.
    face: Option<usize>,
}

impl<'a> RibBodyProbe<'a> {
    fn new(body: &'a Body, mesh: &'a Mesh) -> Self {
        Self { mesh: Some(mesh), fallback: std::cell::Cell::new(body.is_mesh()), ..Self::exact(body) }
    }

    fn exact(body: &'a Body) -> Self {
        Self {
            body,
            exact: std::cell::RefCell::new(body.queries()),
            mesh: None,
            fallback: std::cell::Cell::new(false),
            index: Default::default(),
            inside: Default::default(),
        }
    }

    /// The mesh to answer from after the B-rep's `error`, which a stop and a probe without a mesh
    /// give back.
    fn fall_back(&self, error: kernel::KernelError) -> Result<&'a Mesh> {
        match self.mesh {
            Some(mesh) if !matches!(error, kernel::KernelError::Stopped(_)) => {
                self.fallback.set(true);
                Ok(mesh)
            }
            _ => Err(error.into()),
        }
    }

    fn bounds(&self) -> Result<Aabb3> {
        self.body.exact_bounds().or_else(|e| Ok(self.fall_back(e)?.bounds()))
    }

    fn contains(&self, q: Vec3) -> Result<bool> {
        let mesh = match self.mesh.filter(|_| self.fallback.get()) {
            Some(mesh) => mesh,
            None => match self.exact.borrow_mut().classify_point(q) {
                Ok(class) => return Ok(matches!(class, kernel::PointClass::Inside | kernel::PointClass::OnBoundary)),
                Err(e) => self.fall_back(e)?,
            },
        };
        Ok(self.inside.get_or_init(|| mesh.inside_index()).contains(q))
    }

    /// Whether `q` is in the material as the body's own classification says, a point that can't be
    /// placed counting as outside.
    fn holds(&self, q: Vec3) -> bool {
        matches!(self.exact.borrow_mut().classify_point(q), Ok(class) if class != kernel::PointClass::Outside)
    }

    /// The ray's crossings of this body, the `probe`th.
    fn cuts(&self, probe: usize, o: Vec3, dir: Vec3, limit: f64, tol: f64, cuts: &mut Vec<RibCut>) -> Result<()> {
        let mesh = match self.mesh.filter(|_| self.fallback.get()) {
            Some(mesh) => mesh,
            None => match self.exact.borrow_mut().face_hits_by_ray([o.x, o.y, o.z], [dir.x, dir.y, dir.z]) {
                Ok(hits) => {
                    cuts.extend(hits.into_iter().map(|hit| RibCut { probe, at: hit.distance, enters: hit.enters, face: Some(hit.face) }));
                    return Ok(());
                }
                Err(e) => self.fall_back(e)?,
            },
        };
        let index = self.index.get_or_init(|| solidcraft_geom::MeshIndex::new(mesh));
        let found = index.crossing_distances(mesh, o, dir, limit, tol, 4096usize.saturating_sub(cuts.len()));
        cuts.extend(found.into_iter().map(|at| RibCut { probe, at, enters: None, face: None }));
        Ok(())
    }
}

/// Where the material of the bodies begins and ends along the ray from `o` along `dir`
/// ([`ray_entry`]). A classifier can be the first exact query that fails: this ray's cuts are then
/// collected again after that body switches to its mesh, so its cuts and inside test agree. Each
/// retry switches at least one body; there are at most bodies + 1 passes.
fn rib_entry(probes: &[RibBodyProbe<'_>], o: Vec3, dir: Vec3, limit: f64, tol: f64) -> Result<Option<(f64, f64)>> {
    Ok(rib_entry_cuts(probes, o, dir, limit, tol)?.0)
}

/// [`rib_entry`] with every crossing of the ray it was told from.
fn rib_entry_cuts(probes: &[RibBodyProbe<'_>], o: Vec3, dir: Vec3, limit: f64, tol: f64) -> Result<(Option<(f64, f64)>, Vec<RibCut>)> {
    let switched = || probes.iter().filter(|probe| probe.fallback.get()).count();
    loop {
        let before = switched();
        let mut cuts = Vec::new();
        for (i, probe) in probes.iter().enumerate() {
            probe.cuts(i, o, dir, limit, tol, &mut cuts)?;
        }
        let inside = |s: f64| -> Result<bool> {
            for (i, probe) in probes.iter().enumerate() {
                let within = match told_inside(&cuts, i, s) {
                    Some(within) => within,
                    None => probe.contains(o + dir * s)?,
                };
                if within {
                    return Ok(true);
                }
            }
            Ok(false)
        };
        let entry = ray_entry(cuts.iter().map(|cut| cut.at).collect(), tol, inside)?;
        if switched() == before {
            return Ok((entry, cuts));
        }
    }
}

/// Whether the ray is in the `probe`th body at `s`, between its crossings, where they tell it: the
/// one before `s` and the one after have to agree. A ray that has met nothing yet is outside where
/// it goes in next; one that would start in the material is left to the body's own classification.
fn told_inside(cuts: &[RibCut], probe: usize, s: f64) -> Option<bool> {
    let own = || cuts.iter().filter(|cut| cut.probe == probe);
    let before = own().filter(|cut| cut.at <= s).max_by(|a, b| a.at.total_cmp(&b.at));
    let after = own().filter(|cut| cut.at > s).min_by(|a, b| a.at.total_cmp(&b.at));
    match (before.map(|cut| cut.enters), after.map(|cut| cut.enters)) {
        (Some(Some(true)), Some(Some(false))) => Some(true),
        (None | Some(Some(false)), Some(Some(true))) | (Some(Some(false)), None) => Some(false),
        _ => None,
    }
}

fn rib_inside(probes: &[RibBodyProbe<'_>], q: Vec3) -> Result<bool> {
    for probe in probes {
        if probe.contains(q)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether `q` is in the material of one of the bodies, and not only on a face. A body that can't
/// tell doesn't count.
fn rib_in_material(probes: &[RibBodyProbe<'_>], q: Vec3) -> Result<bool> {
    for probe in probes {
        match probe.exact.borrow_mut().classify_point(q) {
            Ok(kernel::PointClass::Inside) => return Ok(true),
            Err(e @ kernel::KernelError::Stopped(_)) => return Err(e.into()),
            _ => {}
        }
    }
    Ok(false)
}

/// Draft the sides of each wall before trimming it to the part and joining the other walls.
/// Use the extrusion's face roles so neither its ends nor the supporting part can taper.
#[derive(Clone, Copy)]
struct RibDraft {
    angle: f64,
    pull: Option<Vec3>,
    /// A copy's default pull for a wall on both sides of its curves: the rib's own, carried to the
    /// copy. Such a wall grows two ways, so what is there doesn't say which way it narrows; one on
    /// one side narrows against its growth, at a copy too.
    both_sides: Option<Vec3>,
    /// The wall has its thickness on the face it stands on ([`RibStand`]), not at the sketch.
    at_support: bool,
}

impl RibDraft {
    /// The neutral plane and the pull the sides of a wall lean about.
    fn turn(self, plane: &Plane, section: WallSection, both: bool, stand: &RibStand<'_, '_>) -> Result<(Plane, Vec3)> {
        let (neutral, pull) = section
            .draft_plane(plane, self.pull.or(self.both_sides.filter(|_| both)))
            .ok_or_else(|| DocError::Invalid("the rib draft needs a pull direction".into()))?;
        let widens = if self.angle < 0.0 { pull } else { -pull };
        let origin = if self.at_support { stand.foot(pull, both.then_some(widens))? } else { neutral.origin };
        Ok((Plane { origin, ..neutral }, pull))
    }

    fn wall(
        self,
        body: Body,
        profile: &crate::lineage::ProfileRoles<'_>,
        plane: &Plane,
        section: WallSection,
        both: bool,
        stand: &RibStand<'_, '_>,
    ) -> Result<Traced> {
        if self.angle == 0.0 {
            return Ok(profile.tool(body, None));
        }
        let unknown = || DocError::Invalid("could not identify both sides of the rib for draft".into());
        let roles = body.history().and_then(|h| profile.of(h)).filter(|roles| roles.len() == body.face_count()).ok_or_else(unknown)?;
        // In plane the two caps carry the thickness. Along the normal each curve has an
        // offset on either side. An open end also has a wall role, but is not an offset.
        // On one side only, one of a curve's two walls lies on the curve itself and is named by it.
        let walls: Vec<Vec<String>> = match profile.thin {
            Some(thin) => {
                let on_curve = thin.distances.contains(&0.0);
                let names = |id: &String| {
                    let on = on_curve.then(|| format!("side:{id}"));
                    [format!("wall:{id}:left"), format!("wall:{id}:right")].into_iter().chain(on).collect()
                };
                thin.curves.iter().map(names).collect()
            }
            None => vec![vec!["start".into(), "end".into()]],
        };
        let wanted: std::collections::BTreeSet<&String> = walls.iter().flatten().collect();
        let mut faces = Vec::new();
        let mut found = std::collections::BTreeSet::<&String>::new();
        for (i, names) in roles.iter().enumerate() {
            if names.iter().any(|name| wanted.contains(name)) {
                faces.push(i);
                found.extend(names);
            }
        }
        if faces.len() < 2 || !walls.iter().all(|two| two.iter().filter(|role| found.contains(role)).count() >= 2) {
            return Err(unknown());
        }
        let (neutral, pull) = self.turn(plane, section, both, stand)?;
        let drafted = match kernel::draft_faces(&body, &faces, &neutral, pull, self.angle) {
            Ok(drafted) => drafted,
            Err(e @ kernel::KernelError::Stopped(_)) => return Err(e.into()),
            Err(e) => {
                let levels = kernel::levels_along(&body, &neutral)?;
                if !cad_geom::extrude::drafted_wall_closes(stand.thickness, levels, self.angle) {
                    return Err(e.into());
                }
                return Err(DocError::Invalid(format!(
                    "the draft closes the wall on `{}` before its end. Reduce the draft angle or the wall's height, or make the wall thicker",
                    stand.curve
                )));
            }
        };
        Ok(Traced::made(body, Some(roles)).then(drafted))
    }
}

/// Where a wall looks for the face it stands on, to have its thickness there.
struct RibStand<'p, 'b> {
    probes: &'p [RibBodyProbe<'b>],
    /// The middle of its thickness along the curves it grows from.
    run: Vec<Vec3>,
    growth: Vec3,
    /// The curve a message names it by.
    curve: &'p str,
    thickness: f64,
    limit: f64,
    tol: f64,
}

impl<'p, 'b> RibStand<'p, 'b> {
    /// A straight wall that grows along a selected direction.
    fn directed(probes: &'p [RibBodyProbe<'b>], wall: &cad_geom::plane_geom::DirectedWall, curve: &'p str, thickness: f64, travel: f64) -> Self {
        let (run, growth) = (wall.line().to_vec(), wall.along());
        Self { probes, run, growth, curve, thickness, limit: travel, tol: 1e-7 * (1.0 + travel) }
    }

    /// A point of the face the wall stands on. A drafted wall has its thickness at one height
    /// along `pull` only, so that face has to be flat and square to it. A wall on both sides of its
    /// curves stands on the side it `widens` toward, or on the only one with a face. One that
    /// meets nothing on its one side stands on the face its curves are drawn on.
    fn foot(&self, pull: Vec3, widens: Option<Vec3>) -> Result<Vec3> {
        let mut growth = match widens {
            Some(widens) if cad_geom::facing::opposed(self.growth, widens) => -self.growth,
            _ => self.growth,
        };
        let mut contacts = self.contacts(growth, self.limit)?;
        if contacts.is_empty() {
            growth = -growth;
            contacts = self.contacts(growth, if widens.is_some() { self.limit } else { 0.0 })?;
        }
        let refused = |why: &str| {
            let curve = self.curve;
            Err(DocError::Invalid(format!("the thickness of the wall on `{curve}` can't be held at the supporting face: {why}")))
        };
        match cad_geom::extrude::wall_foot(&contacts, growth, pull, self.tol) {
            WallFoot::Level(at) => Ok(at),
            WallFoot::Steps => refused(
                "it stands on faces at different heights along the pull direction, and a drafted wall has its thickness at one height only. Give each height a wall of its own, or set the thickness at the sketch",
            ),
            WallFoot::Uneven => refused(
                "that face isn't flat and square to the pull direction, and a drafted wall has its thickness at one height only. Choose a pull direction square to the face, or set the thickness at the sketch",
            ),
            WallFoot::Missed => {
                refused("the wall meets no face of a body. Turn it toward the part or give it more depth, or set the thickness at the sketch")
            }
        }
    }

    /// What the wall meets first along `growth` within `limit`, from all along its run and across
    /// its thickness. Where the run is in the material already it meets nothing.
    fn contacts(&self, growth: Vec3, limit: f64) -> Result<Vec<WallContact>> {
        // The rays start a hair behind the run, so that they meet a face it lies on.
        let behind = self.thickness * 1e-3;
        let limit = behind + limit + self.tol;
        let mut out = Vec::new();
        for at in cad_geom::extrude::wall_rays(&self.run, growth, self.thickness) {
            let from = at - growth * behind;
            let (entry, cuts) = rib_entry_cuts(self.probes, from, growth, limit, self.tol)?;
            let Some((h, _)) = entry.filter(|(h, _)| *h > self.tol && *h <= limit) else { continue };
            for cut in cuts.iter().filter(|cut| (cut.at - h).abs() <= self.tol && cut.enters != Some(false)) {
                let body = self.probes.get(cut.probe).map(|probe| probe.body);
                let flat = body.zip(cut.face).and_then(|(body, face)| body.planar_face(face)).map(|plane| plane.normal());
                out.push(WallContact { at: from + growth * cut.at, flat });
            }
        }
        Ok(out)
    }
}

/// A rib wall: the band swept from the curves across the plane by `depth` (or to the body),
/// `t` thick about the sketch plane. With the direction in the sketch it narrows in by default.
#[allow(clippy::too_many_arguments)]
fn rib_tool(
    st: &ModelState,
    ss: &SolvedSketch,
    ids: &[String],
    t: f64,
    depth: Option<f64>,
    flip: bool,
    path: RibPath,
    whole_curves: bool,
    symmetric: bool,
    thickness_side: crate::RibThicknessSide,
    draft: RibDraft,
) -> Result<(Traced, Vec2)> {
    let (t_lo, t_hi) = thickness_side.bounds(t);
    let t_mid = 0.5 * (t_lo + t_hi);
    let RibPath { points: mut pts, adjusted, extend, fill, .. } = path;
    // The curves as drawn, from where `pts` starts, before its ends are run on.
    let drawn = pts.first().copied().zip(pts.last().copied());
    let meshes: Vec<_> = st.bodies.iter().map(|b| b.mesh()).collect();
    let probes: Vec<_> = st.bodies.iter().zip(&meshes).map(|(b, mesh)| RibBodyProbe::new(&b.body, mesh)).collect();
    let bounds = probes.iter().map(RibBodyProbe::bounds).collect::<Result<Vec<_>>>()?;
    let reach = bounds.iter().fold(0.0f64, |acc, bb| acc.max((bb.max - bb.min).len()));
    // How far each end's edge goes on into the wall the end is drawn on.
    let runs = extend_rib_ends(&probes, ss, &mut pts, [t_lo, t_hi], reach, extend, fill);
    let (Some(a), Some(b)) = (pts.first().copied(), pts.last().copied()) else { return Err(DocError::Invalid("empty rib curve".into())) };
    let chord = (b - a).normalized().ok_or_else(|| DocError::Invalid("a closed or zero-length rib curve".into()))?;
    let tol = 1e-7 * (1.0 + reach);
    let normal = ss.plane.normal();
    // Whether `q`, moved `off` along the sketch normal (across the wall's thickness), is in a body:
    // classified against exact B-reps, with indexed triangles for mesh/fallback bodies.
    let inside = |q: Vec2, off: f64| {
        let w = ss.plane.to_world(q) + normal * off;
        rib_inside(&probes, w)
    };
    // The same, but not where it is only on a face of a body.
    let in_material = |q: Vec2, off: f64| rib_in_material(&probes, ss.plane.to_world(q) + normal * off);
    // Where the body begins and ends again from `q` along `d` (a unit direction in the plane),
    // up to `limit`: the ray's crossings of the bodies' surfaces, with the first beyond `limit`,
    // each span between two tested at its middle. Fixed steps passed over thin walls or landed
    // on their faces, so whether a rib found the floor of a long tray hung on its length (#16874).
    // `off` moves the ray along the sketch normal, to one of the wall's faces or between them.
    let entry = |q: Vec2, d: Vec2, limit: f64, off: f64| -> Result<Option<(f64, f64)>> {
        let (o, dir) = (ss.plane.to_world(q) + normal * off, ss.plane.dir_to_world(d));
        Ok(rib_entry(&probes, o, dir, limit, tol)?.filter(|(h, _)| *h <= limit))
    };
    let (len, along) = wall_samples(&pts, t, false);
    let samples = along.len() - 1;
    // Toward the material: the side of the curve whose points reach a body across the plane
    // (the nearer body when both sides do, the curve's left when they are equally near: a curve
    // drawn down the middle of a tray must not go by the last digit), unless flipped.
    let mut n = chord.perp();
    let probe = |side: Vec2| -> Result<(usize, f64)> {
        let (mut reached, mut nearest) = (0usize, f64::INFINITY);
        for q in along.iter().step_by(wall_probe_stride(along.len(), false)) {
            if let Some((h, _)) = entry(*q, side, reach * 2.0 + 1.0, t_mid)? {
                reached += 1;
                nearest = nearest.min(h);
            }
        }
        Ok((reached, nearest))
    };
    let (ahead, behind) = (probe(n)?, probe(n * -1.0)?);
    if wall_faces_back(false, tol, ahead, behind) {
        n = n * -1.0;
    }
    if flip {
        n = n * -1.0;
    }
    let reverse = !(symmetric && flip);
    let narrows = if reverse { n * -1.0 } else { n };
    let finish = |body: Body, region: &Region2, both: bool, grows: Vec2| {
        let profile = crate::lineage::ProfileRoles::swept(Some(ss), Some(region));
        let ends = drawn.ok_or_else(|| DocError::Invalid("empty rib curve".into()))?;
        let stand = RibStand {
            probes: &probes,
            run: pts.iter().map(|p| ss.plane.to_world(*p) + normal * t_mid).collect(),
            growth: ss.plane.dir_to_world(grows),
            curve: ids.first().map(String::as_str).unwrap_or_default(),
            thickness: t,
            limit: depth.unwrap_or(reach * 2.0 + 1.0),
            tol,
        };
        Ok((draft.wall(body, &profile, &ss.plane, WallSection::Path { ends, direction: n, reverse }, both, &stand)?, narrows))
    };
    // From each point of the curves, across the plane until the body begins (or `depth`);
    // walls that reach the body go a little into it so they merge with it, never more than
    // half through the material there, so a rib on a floor thinner than the overlap does not
    // come out below it (#16874).
    let limit = depth.unwrap_or(reach * 2.0 + 1.0);
    let step = (limit.min(reach * 2.0 + 1.0) / 400.0).max(1e-3);
    let overlap = (len / samples as f64 * 2.0).max(step * 2.0).min(t);
    // How far the wall runs across the plane from curve point `q`. The wall's end is flat across
    // its thickness, so it is found on both of the wall's faces and between them, not only on the
    // sketch plane: a face that curves across the thickness (a cylinder standing across the rib,
    // a round) is further away at the wall's faces than at its middle, and an end found on the
    // middle alone left a sliver of air at the faces, wider the thicker the rib (#18261). The end
    // goes as far as the furthest of these reaches the body, and on into the material, never
    // beyond where the nearest leaves it again; where no flat end can do both (a thin curved wall),
    // it is found on the sketch plane as before.
    let across = |q: Vec2, n: Vec2| -> Result<f64> {
        let ray = |k: f64| entry(q, n, limit, t_lo + k * t);
        let centre = entry(q, n, limit, t_mid)?;
        let [mut low, lower, upper, mut high] = [ray(0.0)?, ray(0.25)?, ray(0.75)?, ray(1.0)?];
        // The wall can stand against a flat face of a body, a back plate, that has nothing in the
        // wall's thickness. The ray on that side then runs in the face, which counts as inside, from
        // the curve on: that is no body ahead, and took the place of a requested depth. Where only
        // such a ray meets a body, a ray a hair within the thickness tells whether one is there.
        if centre.or(lower).or(upper).is_none() {
            for (hit, k, within) in [(&mut low, 0.0, 0.01), (&mut high, 1.0, 0.99)] {
                if let Some((h, out)) = *hit
                    && (h <= tol || depth.is_some())
                    && !in_material(q + n * (0.5 * (h + out)), t_lo + k * t)?
                {
                    *hit = ray(within)?;
                }
            }
        }
        let hits: Vec<(f64, f64)> = [low, lower, upper, high, centre].into_iter().flatten().collect();
        let Some(nearest) = centre.or_else(|| hits.iter().copied().min_by(|a, b| a.0.total_cmp(&b.0))) else {
            return depth.ok_or_else(|| DocError::Invalid("the rib curves do not face a body (give a depth)".into()));
        };
        let far = hits.iter().map(|(h, _)| *h).fold(f64::NEG_INFINITY, f64::max);
        let leaves = hits.iter().map(|(_, out)| *out).fold(f64::INFINITY, f64::min);
        if let Some(d) = depth
            && far >= d
        {
            return Ok(d);
        }
        if far < leaves {
            Ok(far + overlap.min(0.5 * (leaves - far)))
        } else {
            let (h, out) = nearest;
            Ok(h + overlap.min(0.5 * (out - h)))
        }
    };
    // An end of the curves often sits exactly on a wall (a rib from wall to wall), where the
    // body's inside is ambiguous; search from just inside the curve there, so the end does not
    // read the wall it touches as the body ahead and the end face stays square.
    let nudge = len / samples as f64 * 0.01;
    // The run across the plane at each sample, toward `n`.
    let run_side = |n: Vec2| -> Result<Vec<(Vec2, f64)>> {
        let mut wall: Vec<(Vec2, f64)> = Vec::with_capacity(along.len());
        for (i, q) in along.iter().enumerate() {
            let from = if i == 0 {
                point_on_polyline(&pts, nudge)
            } else if i == samples {
                point_on_polyline(&pts, len - nudge)
            } else {
                *q
            };
            let mut h = across(from, n)?;
            // An end is searched from just inside the curve (`nudge`), but its run is laid off from
            // the end itself: count it from there, or a curve sloping toward the body at its end
            // leaves a hair of a step in the outline, which a draft of the wall cannot follow.
            if depth != Some(h) {
                h = cad_geom::plane_geom::run_from_tip(h, *q, from, n);
            }
            // Drop borrowed overlap at a plate corner only for a run to the next face
            // (#22902). A requested depth is independent of the supporting plate.
            if depth.is_none() && (i == 0 || i == samples) && h > tol {
                // The ray tolerance can still be inside the body's boundary tolerance.
                // Probe on the same scale as the inset, at most halfway along this run.
                let probes = cad_geom::plane_geom::EdgeRunProbes::new(&ss.plane, *q, from, n, h, nudge.min(0.5 * h));
                let solids = st.bodies.iter().map(|b| &b.body).filter(|b| !b.is_mesh() && !b.is_surface());
                if kernel::leaves_support_edge(solids, probes)? {
                    h = 0.0;
                }
            }
            // A run-on end meets the wall it reaches between two samples, where the run across the
            // plane jumps (from the far side to straight into that wall): find the jump closely, so
            // the outline does not cut a wedge off the corner there. Looked for wherever the run
            // changes more steeply than 45° between samples, whatever the thickness: samples are
            // about a quarter of the thickness apart, so a jump of under `t` is still a corner.
            if extend.contains(&true)
                && let Some(&(q0, h0)) = wall.last()
                && (h - h0).abs() > q0.dist(*q).max(tol)
            {
                let (mut lo, mut hi, mut h_lo, mut h_hi) = (0.0, 1.0, h0, h);
                for _ in 0..12 {
                    let m = 0.5 * (lo + hi);
                    // A probe that faces no body (a gap between the samples) keeps the bracket.
                    let hm = match across(q0.lerp(*q, m), n) {
                        Ok(hm) => hm,
                        Err(e @ DocError::Kernel(kernel::KernelError::Stopped(_))) => return Err(e),
                        Err(_) => break,
                    };
                    if (hm - h0).abs() < (hm - h).abs() {
                        (lo, h_lo) = (m, hm);
                    } else {
                        (hi, h_hi) = (m, hm);
                    }
                }
                // A step only where the run really jumps; a steep but smooth face keeps its slope.
                // One point of the curve for both sides of the jump: a step straight across, not two
                // curve points a hair apart, which a thin rib's outline could not close (#16874's tray).
                if (h_hi - h_lo).abs() > 0.5 * (h - h0).abs() {
                    let mut at = q0.lerp(*q, 0.5 * (lo + hi));
                    // The jump is found to a hair, so a step there would stand a hair beside the
                    // body's face that makes it, too near for the join to tell the two apart. It
                    // goes a little into the material instead, on the side of the shorter run, where
                    // that is solid across the whole thickness for as far as the longer run goes.
                    // Where it is not (the longer run goes down a hole in that face), the step stays,
                    // unless the rib was refused with it there: then it goes the other way, off the
                    // hole's edge, and the shorter run a little deeper, so that it still ends in the
                    // face and not in a notch before it (#43908).
                    let (short, long, end, other) = if h_lo < h_hi { (h_lo, h_hi, q0, *q) } else { (h_hi, h_lo, *q, q0) };
                    let mut deeper = 0.0;
                    let room = at.dist(end);
                    if room > tol {
                        let into = at.lerp(end, (t * 0.05 / room).min(0.5));
                        let mut solid = true;
                        for k in [0.0, 0.25, 0.5, 0.75, 1.0] {
                            solid = solid && entry(into, n, limit, t_lo + k * t)?.is_some_and(|(h, out)| h <= short && out >= long);
                        }
                        if solid {
                            at = into;
                        } else if rib_step_off_the_edge() && at.dist(other) > tol {
                            at = at.lerp(other, (t * 0.003 / at.dist(other)).min(0.5));
                            deeper = (t * 0.01).min(0.5 * (long - short));
                        }
                    }
                    let (d_lo, d_hi) = if h_lo < h_hi { (deeper, 0.0) } else { (0.0, deeper) };
                    wall.push((at, h_lo + d_lo));
                    wall.push((at, h_hi + d_hi));
                }
            }
            wall.push((*q, h));
        }
        Ok(wall)
    };
    let wall = run_side(n);
    // Both sides, each to its own next face. A side that faces no body stays on the curves, and
    // the wall is then the one-sided wall toward the other: built as that one is below, its side
    // along the curves the curves themselves, not a point for every sample (which left the wall's
    // free side as many faces as samples, #32930).
    let back = if symmetric { Some(run_side(n * -1.0)) } else { None };
    for side in [Some(&wall), back.as_ref()].into_iter().flatten() {
        if let Err(e @ DocError::Kernel(kernel::KernelError::Stopped(_))) = side {
            return Err(e.clone());
        }
    }
    if let (Err(e), Some(Err(_))) = (&wall, &back) {
        return Err(e.clone());
    }
    let (n, wall, back) = match (wall, back) {
        (Err(_), Some(back)) => (n * -1.0, back, None),
        (wall, Some(Err(_))) => (n, wall, None),
        (wall, back) => (n, wall, back),
    };
    // The wall's end is straight across the plane, square to the curve. Where the curve ends on a
    // wall of the part that is not square to it, that leaves a wedge of air between the rib and
    // the wall (#31260): from the end's edge, `tip` to `tip + n * h`, the points where a run on
    // in `dir` meets the body, so the outline follows the wall down to the floor. Only where the
    // end touches the body; none when the end edge is in the open.
    //
    // With a `run`, the end is drawn on a wall that curves away across the thickness: the edge
    // goes on by that much wherever that is in the wall at both of the rib's faces, from the
    // curve's end down into the floor, so no sliver of air is left at its corners (#29931).
    const PARTS: usize = 16;
    // Whether the end's edge, `h` long, can go on by `run` from its point `p`: into the wall it
    // is on, not another one past a gap, and in it at both of the rib's faces.
    let runs_on = |p: Vec2, dir: Vec2, h: f64, run: Vec2| -> Result<bool> {
        let into = entry(p, dir, 2.0 * h, t_mid)?.is_some_and(|(from, out)| from <= run.len() && run.len() <= out);
        Ok(into && rib_faces_inside(&probes, ss, [t_lo, t_hi], p + run))
    };
    let end_fill = |tip: Vec2, h: f64, dir: Vec2, run: Option<Vec2>| -> Result<Vec<Vec2>> {
        // A curve often ends exactly on the wall's top edge, where a ray can slip past, so ask a
        // hair down the end's edge. The rays meet the body's exact faces.
        let beside = tip + n * nudge.max(tol);
        let touches = inside(beside, t_mid)? || entry(beside - dir * nudge, dir, nudge + 0.25 * overlap, t_mid)?.is_some();
        if (!touches && run.is_none()) || h <= tol {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        for i in 0..=PARTS {
            if let Some(run) = run {
                let p = tip + n * (h * i as f64 / PARTS as f64);
                if i == 0 || runs_on(p, dir, h, run)? {
                    out.push(p + run);
                    continue;
                }
            }
            if i == PARTS {
                break;
            }
            let p = if i == 0 { beside } else { tip + n * (h * i as f64 / PARTS as f64) };
            // As in `across`: a wall curving across the thickness stands further off at the rib's
            // faces than at its middle (#18261), so reach the furthest of them, and go on into it.
            // No body within the edge's own length twice adds no point.
            let centre = entry(p, dir, 2.0 * h, t_mid)?;
            let hits: Vec<(f64, f64)> = [0.0, 0.25, 0.75, 1.0]
                .iter()
                .map(|k| entry(p, dir, 2.0 * h, t_lo + k * t))
                .collect::<Result<Vec<_>>>()?
                .into_iter()
                .flatten()
                .chain(centre)
                .collect();
            let Some(nearest) = centre.or_else(|| hits.iter().copied().min_by(|a, b| a.0.total_cmp(&b.0))) else { continue };
            let far = hits.iter().map(|(d, _)| *d).fold(f64::NEG_INFINITY, f64::max);
            let leaves = hits.iter().map(|(_, o)| *o).fold(f64::INFINITY, f64::min);
            // A point already in the body across the whole thickness adds none.
            if far <= tol {
                continue;
            }
            let d = if far < leaves { far + overlap.min(0.5 * (leaves - far)) } else { nearest.0 + overlap.min(0.5 * (nearest.1 - nearest.0)) };
            out.push(p + dir * d);
        }
        Ok(out)
    };
    let ends = |wall: &[(Vec2, f64)]| -> Result<(Vec<Vec2>, Vec<Vec2>)> {
        let (Some(&(q0, h0)), Some(&(q1, h1))) = (wall.first(), wall.last()) else { return Ok((Vec::new(), Vec::new())) };
        let (dir0, dir1) = cad_geom::vec_geom::end_directions(&along, chord);
        let start = if fill[0] { end_fill(q0, h0, dir0, runs[0])? } else { Vec::new() };
        let end = if fill[1] { end_fill(q1, h1, dir1, runs[1])? } else { Vec::new() };
        Ok((start, end))
    };
    if let Some(back) = back {
        // Both sides reach a body: one band about the curves, its ends square. An end drawn on a
        // curved wall goes on into it, where the whole of its edge can.
        let side = |w: Result<Vec<(Vec2, f64)>>, n: Vec2| -> Result<Vec<Vec2>> { Ok(w?.iter().map(|(q, h)| *q + n * *h).collect()) };
        let (ahead, behind) = (side(wall, n)?, side(back, n * -1.0)?);
        let (dir0, dir1) = cad_geom::vec_geom::end_directions(&along, chord);
        let run_on = |a: Option<&Vec2>, b: Option<&Vec2>, dir: Vec2, run: Option<Vec2>| -> Result<Vec<Vec2>> {
            let (Some(a), Some(b), Some(run)) = (a, b, run) else { return Ok(Vec::new()) };
            for i in 0..=PARTS {
                if !runs_on(a.lerp(*b, i as f64 / PARTS as f64), dir, a.dist(*b), run)? {
                    return Ok(Vec::new());
                }
            }
            Ok(vec![*a + run, *b + run])
        };
        let last = run_on(ahead.last(), behind.last(), dir1, runs[1])?;
        let first = run_on(behind.first(), ahead.first(), dir0, runs[0])?;
        let mut poly = ahead;
        poly.extend(last);
        poly.extend(behind.into_iter().rev());
        poly.extend(first);
        let mut lp = Loop2::polygon(&poly);
        // Where both sides end on the same corner there is no end edge.
        lp.segs.retain(|s| s.start() != s.end());
        if lp.signed_area() < 0.0 {
            lp = lp.reversed();
        }
        let region = Region2 { outer: lp, holes: Vec::new() };
        let tools = kernel::extrude(&ss.plane, std::slice::from_ref(&region), t_lo, t_hi)?;
        let body = tools.into_iter().next().ok_or_else(|| DocError::Invalid("the rib made no solid".into()))?;
        return finish(body, &region, true, n);
    }
    let wall = wall?;
    let mut along: Vec<Vec2> = wall.iter().map(|(q, _)| *q).collect();
    along.dedup_by(|b, a| b.dist(*a) <= tol);
    let far: Vec<Vec2> = wall.iter().map(|(q, h)| *q + n * *h).collect();
    let fills = ends(&wall)?;
    if whole_curves && let Some(exact) = exact_rib_outline(ss, ids, adjusted.as_deref(), drawn, &pts, &wall, n, tol, &fills) {
        let (region, owners) = exact;
        // Spans of one free-form curve are one wall; lines and arcs join as Extrude's do.
        let one_curve = |s: &Seg2, t: &Seg2| {
            let owner = |x: &Seg2| {
                (!matches!(x, Seg2::Line { .. } | Seg2::Arc { .. })).then(|| owners.iter().find(|(seg, _)| seg == x).map(|(_, k)| *k)).flatten()
            };
            owner(s).is_some_and(|a| owner(t) == Some(a))
        };
        let tools = kernel::extrude_whole_sides(&ss.plane, std::slice::from_ref(&region), t_lo, t_hi, &one_curve)?;
        let body = tools.into_iter().next().ok_or_else(|| DocError::Invalid("the rib made no solid".into()))?;
        return finish(body, &region, false, n);
    }
    let mut poly = along.clone();
    poly.extend(fills.1.iter().copied());
    poly.extend(far.into_iter().rev());
    poly.extend(fills.0.iter().rev().copied());
    let mut lp = Loop2::polygon(&poly);
    lp.segs.retain(|s| s.start() != s.end());
    if lp.signed_area() < 0.0 {
        lp = lp.reversed();
    }
    let region = Region2 { outer: lp, holes: Vec::new() };
    let tools = kernel::extrude(&ss.plane, std::slice::from_ref(&region), t_lo, t_hi)?;
    let body = tools.into_iter().next().ok_or_else(|| DocError::Invalid("the rib made no solid".into()))?;
    // Its two walls are the extrude's caps, `start` and `end`; its top, along the curve, the
    // curve's `side:<curve>` (#20622).
    finish(body, &region, false, n)
}

/// A rib wall's outline with its side along the curves exact (#28220 audit, item 3): the
/// curves' own pieces (a line's, an arc's, a spline's or an ellipse's spans, see
/// `Sketch::exact_segs`) from end to end, with the straight run-ons `extend` added at `pts`'
/// ends; then across to the far side `wall` reached, back along it, and across again. Where
/// every sample reached the same distance (a depth the body did not cut short, a flat floor)
/// the far side is the curves' pieces moved by it; otherwise it is the reached points joined by
/// lines, as before. With each piece the index of the curve it comes from, so the spans of one
/// curve are swept as one wall. None when the pieces do not run from `drawn`'s start to its end
/// (the sampled outline is kept then).
fn exact_rib_outline(
    ss: &SolvedSketch,
    ids: &[String],
    adjusted: Option<&[(Seg2, usize)]>,
    drawn: Option<(Vec2, Vec2)>,
    pts: &[Vec2],
    wall: &[(Vec2, f64)],
    n: Vec2,
    tol: f64,
    fills: &(Vec<Vec2>, Vec<Vec2>),
) -> Option<(Region2, Vec<(Seg2, usize)>)> {
    let (start, end) = drawn?;
    let (tip0, tip1) = (*pts.first()?, *pts.last()?);
    let (&(_, h0), &(_, h1)) = (wall.first()?, wall.last()?);
    let link = 1e-5_f64.max(tol);
    let mut near = match adjusted {
        Some(path) => path.to_vec(),
        None => exact_rib_segments(ss, ids, link, None)?,
    };
    // One curve alone runs either way: the way `chain_points` ran it.
    if near.first().is_some_and(|(seg, _)| seg.start().dist(start) > link) {
        near = near.into_iter().rev().map(|(seg, k)| (seg.reversed(), k)).collect();
    }
    let (first, last) = (near.first()?.0.start(), near.last()?.0.end());
    if first.dist(start) > link || last.dist(end) > link {
        return None;
    }
    // The run-on ends, straight from the curves' ends.
    let lines = ids.len();
    if tip0.dist(first) > tol {
        near.insert(0, (Seg2::Line { a: tip0, b: first }, lines));
    }
    if tip1.dist(last) > tol {
        near.push((Seg2::Line { a: last, b: tip1 }, lines + 1));
    }
    let shift = |seg: &Seg2, d: Vec2| match *seg {
        Seg2::Line { a, b } => Seg2::Line { a: a + d, b: b + d },
        Seg2::Arc { center, radius, start, sweep } => Seg2::Arc { center: center + d, radius, start, sweep },
        Seg2::Cubic { p0, p1, p2, p3 } => Seg2::Cubic { p0: p0 + d, p1: p1 + d, p2: p2 + d, p3: p3 + d },
        Seg2::Conic { a, apex, b, w } => Seg2::Conic { a: a + d, apex: apex + d, b: b + d, w },
        Seg2::Bezier { n: degree, mut p } => {
            for q in p.iter_mut().take(usize::from(degree) + 1) {
                *q += d;
            }
            Seg2::Bezier { n: degree, p }
        }
    };
    let mut outline: Vec<(Seg2, usize)> = near.clone();
    let (near0, near1) = (tip0, tip1);
    let (far0, far1) = (near0 + n * h0, near1 + n * h1);
    let spare = lines + 2;
    // The end's edge, bent along the wall it meets where that is not square to the curve (#31260).
    let edge1: Vec<Vec2> = std::iter::once(near1).chain(fills.1.iter().copied()).chain(std::iter::once(far1)).collect();
    outline.extend(edge1.windows(2).map(|w| (Seg2::Line { a: w[0], b: w[1] }, spare)));
    if wall.iter().all(|(_, h)| (h - h0).abs() <= tol) {
        // The far side: the curves moved across by the one distance, run back. Its pieces of one
        // curve are one wall too; they keep apart from the near side's (indices past `spare`).
        let d = n * h0;
        outline.extend(near.iter().rev().map(|(seg, k)| (shift(seg, d).reversed(), spare + 1 + k)));
    } else {
        let mut back: Vec<Vec2> = wall.iter().rev().map(|(q, h)| *q + n * *h).collect();
        back.dedup_by(|b, a| b.dist(*a) <= tol);
        outline.extend(back.windows(2).map(|w| (Seg2::Line { a: w[0], b: w[1] }, spare)));
    }
    let edge0: Vec<Vec2> = std::iter::once(far0).chain(fills.0.iter().rev().copied()).chain(std::iter::once(near0)).collect();
    outline.extend(edge0.windows(2).map(|w| (Seg2::Line { a: w[0], b: w[1] }, spare)));
    outline.retain(|(seg, _)| seg.start().dist(seg.end()) > tol || !matches!(seg, Seg2::Line { .. }));
    let mut lp = Loop2 { segs: outline.iter().map(|(seg, _)| *seg).collect() };
    if lp.signed_area() < 0.0 {
        lp = lp.reversed();
        outline = outline.into_iter().rev().map(|(seg, k)| (seg.reversed(), k)).collect();
    }
    Some((Region2 { outer: lp, holes: Vec::new() }, outline))
}

/// Whether `q` (in sketch coordinates) is in the bodies' material at both faces of a rib, `faces`
/// along the sketch normal, decided on their exact faces. A point the kernel cannot place is not.
fn rib_faces_inside(probes: &[RibBodyProbe<'_>], ss: &SolvedSketch, faces: [f64; 2], q: Vec2) -> bool {
    let normal = ss.plane.normal();
    faces.iter().all(|off| {
        let w = ss.plane.to_world(q) + normal * *off;
        probes.iter().any(|probe| probe.holds(w))
    })
}

/// Runs the ends of a rib's curves on into the material they meet, until both faces of the wall,
/// `faces` along the sketch normal, are in it. An end already in the material midway between them
/// but not at both faces keeps its place in `pts`, and how far it goes on is returned
/// for the start and the end: one drawn exactly on a round wall touches it along one line, and the
/// rib would leave a sliver of air to each side (#29931). There is none when the wall does not
/// reach both faces within the thickness (an end in a body thinner than the rib, or along its
/// side), and none at an end `fill` leaves out, which stops where it was asked to. An end short of
/// the material is run on only with `extend` (#13019), and not where it faces none within `reach`.
/// Decided on the bodies' exact faces.
fn extend_rib_ends(
    probes: &[RibBodyProbe<'_>],
    ss: &SolvedSketch,
    pts: &mut Vec<Vec2>,
    faces: [f64; 2],
    reach: f64,
    extend: [bool; 2],
    fill: [bool; 2],
) -> [Option<Vec2>; 2] {
    let normal = ss.plane.normal();
    let [t_lo, t_hi] = faces;
    let (t, t_mid) = (t_hi - t_lo, 0.5 * (t_lo + t_hi));
    // A point the kernel cannot place counts as outside: the end then stays or runs on no further.
    let inside = |b: &RibBodyProbe<'_>, q: Vec2, off: f64| {
        let w = ss.plane.to_world(q) + normal * off;
        b.holds(w)
    };
    let solid = |q: Vec2, off: f64| probes.iter().any(|b| inside(b, q, off));
    let both = |q: Vec2| rib_faces_inside(probes, ss, faces, q);
    let mut runs = [None; 2];
    let step = (reach / 200.0).max(1e-3);
    let [run_start, run_end] = &mut runs;
    for (at_start, extend, fill, run_on) in [(true, extend[0], fill[0], run_start), (false, extend[1], fill[1], run_end)] {
        let n = pts.len();
        let (end, inner) = if at_start { (0, 1) } else { (n.saturating_sub(1), n.saturating_sub(2)) };
        let (Some(p), Some(q)) = (pts.get(end).copied(), pts.get(inner).copied()) else { continue };
        let Some(dir) = (p - q).normalized() else { continue };
        let h = if solid(p, t_mid) {
            if !fill || both(p) {
                continue;
            }
            // Along the body the end is on, up to where the line first leaves it: past a gap is
            // another wall, though it may be of the same body.
            let along = ss.plane.to_world(p + dir) - ss.plane.to_world(p);
            let first = t * 1e-3;
            let met = probes.iter().filter(|b| inside(b, p, t_mid) && inside(b, p + dir * first, t_mid)).find_map(|b| {
                // The ray starts a little inside, so one back from there first finds the end's own
                // wall, not the far side of a gap narrower than that. An end drawn on the wall's
                // edge, flush with its top, starts off that face too: a ray along a flat face may
                // miss it or meet it anywhere.
                let start = p + dir * first;
                let side = dir.perp() * first;
                let off = match (inside(b, start + side, t_mid), inside(b, start - side, t_mid)) {
                    (true, false) => side,
                    (false, true) => side * -1.0,
                    _ => Vec2::ZERO,
                };
                let from = ss.plane.to_world(start + off) + normal * t_mid;
                let back = b.body.fire_ray(from, along * -1.0).ok()??.depth;
                if back < first - 1e-6 {
                    return None;
                }
                let out = b.body.fire_ray(from, along).ok()??.depth + first;
                (1..=60).map(|i| t * f64::from(i) / 60.0).take_while(|d| *d <= out).find(|d| both(p + dir * *d)).map(|d| (d, out))
            });
            let Some((d, out)) = met else { continue };
            // A little farther for a clear overlap, within the thickness and the same material,
            // unless that comes out on the wall's far side.
            let over = (d + t * 0.05).min(t).min(out);
            *run_on = Some(dir * if both(p + dir * over) { over } else { d });
            continue;
        } else {
            if !extend {
                continue;
            }
            let Some(k) = (1..=200).map(f64::from).find(|k| solid(p + dir * (k * step), t_mid)) else { continue };
            // Refine between the last outside and the first inside step.
            let (mut lo, mut hi) = ((k - 1.0) * step, k * step);
            for _ in 0..30 {
                let m = 0.5 * (lo + hi);
                if solid(p + dir * m, t_mid) { hi = m } else { lo = m }
            }
            // On until both faces of the wall are in the material (a face curving away across the
            // thickness), at most the thickness further.
            let mut h = hi + t * 0.05;
            for i in 0..=20 {
                let d = hi + t * f64::from(i) / 20.0;
                if both(p + dir * d) {
                    h = d + t * 0.05;
                    break;
                }
                h = d;
            }
            h
        };
        let tip = p + dir * h;
        if at_start {
            pts.insert(0, tip);
        } else {
            pts.push(tip);
        }
    }
    runs
}

/// A rib wall along the sketch normal: the curves widened to `t` in the sketch plane, run from
/// the sketch toward the body by `depth` (or until the whole wall reaches the body). With
/// `whole_curves` the band is the curves' exact pieces moved `t / 2` to each side, as a thin
/// Extrude's wall is ([`exact_rib_band`]); otherwise, as ribs saved before keep, samples of the
/// curves moved along their mitres. A one-sided wall also gives the side of the sketch plane it
/// grew to, before `flip` (1 along the normal, −1 against it). A copy gives the rib's own as
/// `kept`, and grows to that side unless only the other one has a body.
#[allow(clippy::too_many_arguments)]
fn rib_tool_normal(
    st: &ModelState,
    ss: &SolvedSketch,
    ids: &[String],
    t: f64,
    depth: Option<f64>,
    flip: bool,
    path: RibPath,
    whole_curves: bool,
    symmetric: bool,
    thickness_side: crate::RibThicknessSide,
    draft: RibDraft,
    kept: Option<f64>,
) -> Result<(Traced, Option<f64>)> {
    let (left_d, right_d) = thickness_side.normal_distances(t);
    let center_shift = 0.5 * (left_d - right_d);
    let RibPath { points: pts, sources, adjusted, .. } = path;
    let (len, along) = wall_samples(&pts, t, true);
    if !(len > 1e-9) {
        return Err(DocError::Invalid("a zero-length rib curve".into()));
    }
    let along: Vec<Vec3> = if center_shift == 0.0 {
        along.into_iter().map(|q| ss.plane.to_world(q)).collect()
    } else {
        // The wall's own middle, beside its curves.
        let samples = along.len() - 1;
        (0..=samples)
            .map(|k| {
                let (p, left_n) = point_and_left_on_polyline(&pts, len * k as f64 / samples as f64);
                ss.plane.to_world(p + left_n * center_shift)
            })
            .collect()
    };
    let normal = ss.plane.normal();
    let meshes: Vec<_> = st.bodies.iter().map(|b| b.mesh()).collect();
    let probes: Vec<_> = st.bodies.iter().zip(&meshes).map(|(b, mesh)| RibBodyProbe::new(&b.body, mesh)).collect();
    let bounds = probes.iter().map(RibBodyProbe::bounds).collect::<Result<Vec<_>>>()?;
    let reach = bounds.iter().fold(0.0f64, |acc, bb| acc.max((bb.max - bb.min).len()));
    let tol = 1e-7 * (1.0 + reach);
    // Where the body begins from each point of the curves, along `sign` × the sketch normal:
    // the ray's crossings of the bodies' surfaces, each span between two tested at its middle,
    // so no thin wall is stepped over (#16874).
    let limit = reach * 2.0 + 1.0;
    let step = (limit / 400.0).max(1e-3);
    let hits = |sign: f64| -> Result<Vec<(Vec3, f64, f64)>> {
        let dir = normal * sign;
        let mut out = Vec::new();
        for q in &along {
            let entry = rib_entry(&probes, *q, dir, limit, tol)?;
            if let Some((h, out_d)) = entry.filter(|(h, _)| *h <= limit) {
                out.push((*q, h, out_d));
            }
        }
        Ok(out)
    };
    // How far the wall runs along a side of the sketch plane: `depth`, or to the farthest entry
    // of `reached` and on into its material at most half way through it, so the wall does not
    // come out beyond a plate thinner than the overlap (#16874).
    let run = |reached: &[(Vec3, f64, f64)]| -> Option<f64> {
        match depth {
            Some(d) => Some(d),
            None => reached.iter().copied().max_by(|a, b| a.1.total_cmp(&b.1)).map(|(_, far, out)| far + (t * 0.5).max(step).min(0.5 * (out - far))),
        }
    };
    let no_body = || DocError::Invalid("the rib curves do not face a body along the sketch normal (give a depth)".into());
    let (front, back) = (hits(1.0)?, hits(-1.0)?);
    let faced = &probes;
    let (a, b, probes, grew) = if symmetric {
        // Both sides of the sketch plane, each to its own next face; one that meets none gets
        // no wall unless a depth is given.
        let (h_front, h_back) = (run(&front).or((!back.is_empty()).then_some(0.0)), run(&back).or((!front.is_empty()).then_some(0.0)));
        let (Some(h_front), Some(h_back)) = (h_front, h_back) else { return Err(no_body()) };
        let probes: Vec<Vec3> = if depth.is_none() {
            let side = |reached: &[(Vec3, f64, f64)], sign: f64| -> Vec<Vec3> {
                reached.iter().filter(|(_, h_in, _)| *h_in > tol).map(|(q, h_in, _)| *q + normal * (sign * 0.5 * h_in)).collect()
            };
            side(&front, 1.0).into_iter().chain(side(&back, -1.0)).collect()
        } else {
            Vec::new()
        };
        (-h_back, h_front, probes, None)
    } else {
        // Toward the material: the side of the sketch where the curves meet the bodies (unless flipped).
        // With bodies on both sides that is a tie the sketch's normal decides, which a copy
        // does not decide again (#37240).
        let mut sign = match kept {
            Some(side) => {
                let (there, across) = if side > 0.0 { (&front, &back) } else { (&back, &front) };
                if there.is_empty() && !across.is_empty() { -side } else { side }
            }
            None if wall_faces_back(true, tol, (front.len(), 0.), (back.len(), 0.)) => -1.0,
            None => 1.0,
        };
        let grew = sign;
        let mut reached = if sign > 0.0 { front } else { back };
        if flip {
            sign = -sign;
            reached = hits(sign)?;
        }
        let h = run(&reached).ok_or_else(no_body)?;
        let dir = normal * sign;
        let probes: Vec<Vec3> = if depth.is_none() {
            reached.iter().filter(|(_, h_in, _)| *h_in > tol).map(|(q, h_in, _)| *q + dir * (0.5 * h_in)).collect()
        } else {
            Vec::new()
        };
        let (a, b) = if sign > 0.0 { (0.0, h) } else { (-h, 0.0) };
        (a, b, probes, Some(grew))
    };
    // The curves' points `off` to their left (negative: to their right), along the miter of their
    // neighbours.
    let beside = |off: f64| -> Vec<Vec2> {
        let mut out = Vec::with_capacity(pts.len());
        for (i, p) in pts.iter().enumerate() {
            let prev = i.checked_sub(1).and_then(|j| pts.get(j)).and_then(|q| (*p - *q).normalized());
            let next = pts.get(i + 1).and_then(|q| (*q - *p).normalized());
            let (n, scale) = match (prev, next) {
                (Some(a), Some(b)) => {
                    let m = (a.perp() + b.perp()).normalized().unwrap_or(a.perp());
                    (m, 1.0 / m.dot(a.perp()).max(0.25))
                }
                (Some(a), None) | (None, Some(a)) => (a.perp(), 1.0),
                (None, None) => continue,
            };
            out.push(*p + n * (off * scale));
        }
        out
    };
    let finish = |body, profile: &crate::lineage::ProfileRoles<'_>| -> Result<Traced> {
        let stand = RibStand {
            probes: faced,
            run: beside(center_shift).into_iter().map(|p| ss.plane.to_world(p)).collect(),
            growth: if b > 0.0 { normal } else { -normal },
            curve: ids.first().map(String::as_str).unwrap_or_default(),
            thickness: t,
            limit: depth.unwrap_or(limit),
            tol,
        };
        let traced = draft.wall(body, profile, &ss.plane, WallSection::Profile { reverse: a == 0.0 }, a < 0.0 && b > 0.0, &stand)?;
        Ok(if depth.is_none() { trim_rib_to_next_face(st, traced, &probes) } else { traced })
    };
    // Its walls lie `left_d` to the left and `right_d` to the right of its curves: named as a
    // thin extrude's are, by the curve and the side (#20622). Its ends are the extrude's caps.
    let mut thin = crate::lineage::ThinWallRoles { curves: ids.to_vec(), distances: [left_d, right_d], ..Default::default() };
    if whole_curves && let Some((region, owners)) = exact_rib_band(ss, ids, left_d, right_d, adjusted.as_deref()) {
        // The offset pieces of one free-form curve on one side are one wall; lines and arcs
        // join as Extrude's do.
        let owner = |x: &Seg2| owners.iter().find(|(seg, _)| seg == x || seg.reversed() == *x).and_then(|(_, k)| *k);
        let one_curve = |s: &Seg2, t: &Seg2| owner(s).is_some_and(|k| owner(t) == Some(k));
        let tools = kernel::extrude_whole_sides(&ss.plane, std::slice::from_ref(&region), a, b, &one_curve)?;
        let body = tools.into_iter().next().ok_or_else(|| DocError::Invalid("the rib made no solid".into()))?;
        thin.owners = owners.iter().filter_map(|(seg, k)| k.map(|(k, left)| (*seg, k, left))).collect();
        let roles = crate::lineage::ProfileRoles { thin: Some(&thin), ..crate::lineage::ProfileRoles::swept(Some(ss), Some(&region)) };
        return Ok((finish(body, &roles)?, grew));
    }
    // The curves widened to `t`: `left_d` to one side and `right_d` to the other, both sides joined
    // into one band.
    let (mut left, right) = (beside(left_d), beside(-right_d));
    // Sampled arcs and splines produce straight chords. Their offsets cannot be matched
    // against the original curves. Follow the band's two runs, skipping the square ends.
    let mut owners = Vec::new();
    if !sources.is_empty() && left.len() == pts.len() {
        owners.extend(sources.iter().map(|&(i, back)| Some((i, !back))));
        owners.push(None);
        owners.extend(sources.iter().rev().map(|&(i, back)| Some((i, back))));
        owners.push(None);
    }
    left.extend(right.into_iter().rev());
    let mut lp = Loop2::polygon(&left);
    if lp.signed_area() < 0.0 {
        lp = lp.reversed();
        owners.reverse();
    }
    thin.owners = lp.segs.iter().zip(owners).filter_map(|(&s, owner)| owner.map(|(i, left)| (s, i, left))).collect();
    let region = Region2 { outer: lp, holes: Vec::new() };
    let tools = kernel::extrude(&ss.plane, std::slice::from_ref(&region), a, b)?;
    let body = tools.into_iter().next().ok_or_else(|| DocError::Invalid("the rib made no solid".into()))?;
    let roles = crate::lineage::ProfileRoles { thin: Some(&thin), ..crate::lineage::ProfileRoles::swept(Some(ss), Some(&region)) };
    Ok((finish(body, &roles)?, grew))
}

/// For a normal-direction rib with default ("to the next face") depth, trim away any pieces of the
/// extruded plate that poke out past the body's outer surfaces (#29467). Subtracting the solid
/// bodies from the plate splits exterior overhangs into disconnected lumps; only the lumps
/// containing at least one probe between the sketch curve and the first body entry are kept. When
/// nothing pokes out (`<= 1` lump), the original plate is kept unchanged.
fn trim_rib_to_next_face(st: &ModelState, band: Traced, probes: &[Vec3]) -> Traced {
    if probes.is_empty() || st.bodies.is_empty() {
        return band;
    }
    let Ok(rem) = fitted_rib_tool(st, vec![band.clone()], &[]) else { return band };
    let Ok(lumps) = rem.body.lumps() else {
        return band;
    };
    if lumps.len() <= 1 {
        return band;
    }
    let kept: Vec<usize> = lumps
        .iter()
        .enumerate()
        .filter_map(|(idx, lump)| {
            lump.classify_points(probes)
                .ok()
                .is_some_and(|classes| classes.into_iter().any(|c| c == solidcraft_kernel::PointClass::Inside))
                .then_some(idx)
        })
        .collect();
    if kept.is_empty() || kept.len() == lumps.len() {
        return band;
    }
    let Ok(mut parts) = rem.body.parts(&[kept]) else {
        return band;
    };
    let Some(body) = parts.pop() else {
        return band;
    };
    let lineage = crate::lineage::Lineage::lumps(&rem.body, rem.lineage.as_ref(), std::slice::from_ref(&body)).into_iter().next().flatten();
    Traced { body, lineage, recipe: None }
}

/// A rib band along the sketch normal from the curves' exact pieces: the region a thin
/// Extrude's wall `half` to each side of the curves covers (`solidcraft_sketch::thin_wall_regions`:
/// lines and arcs moved exactly, free-form pieces by cubics within 0.1 µm, square ends). With
/// each segment of its outline, for a free-form one, the curve (index in `ids`) and side it runs
/// beside ([`solidcraft_sketch::offset_owners`]), so the pieces of one curve's offset are swept as one
/// wall. None when the curves do
/// not make one band (a wall thicker than a curve bends, curves that do not meet end to end):
/// the sampled band is kept then.
fn exact_rib_band(
    ss: &SolvedSketch,
    ids: &[String],
    left: f64,
    right: f64,
    adjusted: Option<&[(Seg2, usize)]>,
) -> Option<(Region2, Vec<(Seg2, Option<(usize, bool)>)>)> {
    let mut curves = if let Some(path) = adjusted {
        let mut pieces = vec![Vec::new(); ids.len()];
        for &(piece, curve) in path {
            pieces.get_mut(curve)?.push(piece);
        }
        pieces
    } else {
        ids.iter()
            .map(|id| {
                let ci = ss.sketch.curve_index(id)?;
                Some(ss.sketch.exact_segs(ci).unwrap_or_else(|| ss.sketch.segs(ci)))
            })
            .collect::<Option<Vec<_>>>()?
    };
    // A centred wall is the same band whichever way its chain is walked, and keeps the walk (and
    // so its walls' names) of ribs saved before the thickness side.
    let centred = (left - right).abs() <= 1e-12;
    if centred {
        let mut regions = solidcraft_sketch::thin_wall_regions(&curves, left, right).ok()?;
        if regions.len() != 1 {
            return None;
        }
        let region = regions.pop()?;
        let owners = solidcraft_sketch::offset_owners(&curves, &region, left, right);
        return Some((region, owners));
    }
    // To one side, `left` and `right` are the chain's own, as [`sample_chain`] walks it: never the
    // inside and outside of its bend, which would move the wall across when a size turns the bend.
    let mut walked = Vec::new();
    sample_chain(ss, ids, Some(&mut walked)).ok()?;
    let back = |k: usize| walked.iter().any(|&(i, back)| i == k && back);
    for (k, curve) in curves.iter_mut().enumerate() {
        // Trimmed pieces already run the way the chain does.
        if adjusted.is_none() && back(k) {
            *curve = curve.iter().rev().map(Seg2::reversed).collect();
        }
    }
    let mut regions = solidcraft_sketch::thin_wall_regions_along(&curves, left, right).ok()?;
    if regions.len() != 1 {
        return None;
    }
    let region = regions.pop()?;
    // Each side is named as its curve was drawn, not as the chain runs.
    let owners = solidcraft_sketch::offset_owners_along(&curves, &region, left, right)
        .into_iter()
        .map(|(seg, owner)| (seg, owner.map(|(k, left)| (k, left != back(k)))))
        .collect();
    Some((region, owners))
}

/// Where the material begins and ends along a ray, from where the ray crosses the bodies'
/// surfaces (`cuts`, distances from its start, in any order) and whether the point at a
/// distance lies inside: the start and end of the first span between crossings whose middle is
/// inside, starting at 0 when the ray starts in the material. Crossings within `tol` of each
/// other are one; a span is only tested at its middle, clear of the faces at its ends.
fn ray_entry(mut cuts: Vec<f64>, tol: f64, inside: impl Fn(f64) -> Result<bool>) -> Result<Option<(f64, f64)>> {
    cuts.retain(|c| c.is_finite() && *c > 0.0);
    cuts.sort_by(f64::total_cmp);
    cuts.dedup_by(|c, prev| *c - *prev <= tol);
    let mut start = 0.0;
    for c in cuts {
        if c - start > tol && inside(0.5 * (start + c))? {
            return Ok(Some((start, c)));
        }
        start = c;
    }
    Ok(None)
}

/// The point `d` along a polyline and the unit left-hand normal (`((b - a) / len).perp()`) of its segment.
fn point_and_left_on_polyline(pts: &[Vec2], d: f64) -> (Vec2, Vec2) {
    let mut left = d.max(0.0);
    let mut last_n = Vec2::new(0.0, 0.0);
    for w in pts.windows(2) {
        let l = w[0].dist(w[1]);
        if l > 0.0 {
            let n = ((w[1] - w[0]) / l).perp();
            last_n = n;
            if left <= l {
                return (w[0].lerp(w[1], left / l), n);
            }
            left -= l;
        }
    }
    (pts.last().copied().unwrap_or_default(), last_n)
}

/// The points of a feature's picked edges: by name first; a name that is gone keeps its point,
/// with a warning.
fn edge_picks(f: &Feature, mb: &ModelBody, picks: &[crate::Position], warning: &mut Option<String>) -> Result<Vec<Vec3>> {
    let mut out = Vec::with_capacity(picks.len());
    for (i, p) in picks.iter().enumerate() {
        // A name that no longer finds its edge fails the feature, asking for the edge to be
        // picked again.
        let name = f.edge_names.get(i).filter(|n| !n.is_empty());
        out.push(match name {
            Some(n) => {
                let hit = crate::naming::locate_edge(mb, n, p.0).map_err(|_| DocError::reselect(n.as_str()))?;
                if let Some(note) = hit.note(n) {
                    append_warning(warning, note);
                }
                hit.point
            }
            None => p.0,
        });
    }
    Ok(out)
}

/// The free edge of a sheet made from surfaces that a feature's pick finds: the free edge where
/// the edge of its body its saved name (the model's, `<face A>|<face B>`, see
/// [`crate::sheet::sheet_edge_names`]) names lies now, however the sheet changed; without a name,
/// the edge at the picked point. A name that no longer finds a free edge fails the feature,
/// asking for the edge to be picked again. `st` holds the sheet's body as the pick found it.
fn surface_edge_pick(st: &ModelState, sk: &crate::SurfaceSheet, name: Option<&String>, p: Vec3) -> Result<crate::sheet_surface_features::FreeEdge> {
    match name.filter(|n| !n.is_empty()) {
        Some(n) => named_free_edge(st, sk, n, p).ok_or_else(|| DocError::reselect(n.as_str())),
        None => sk.free_edge_at(p)?.ok_or_else(|| in_a_corner(sk, p).unwrap_or_else(|| DocError::Invalid("pick a free edge of the sheet".into()))),
    }
}

/// A free edge an edge flange is on, as [`flange_edge_pick`] finds it.
struct FlangePick {
    edge: crate::sheet_surface_features::FreeEdge,
    /// How far inside the edge its set-backs are measured from its start and its end lie.
    gaps: (f64, f64),
}

/// The free edge of sheet `sk` an edge flange's pick finds, as [`surface_edge_pick`] does, where an
/// earlier flange may stand on part of the same edge (#46502): then the free part the pick is on.
/// A flange saved before that (`from` is [`crate::SetbackFrom::AsSaved`]) keeps the edge it was
/// built on, even one that runs into the other flange. Where it found none, it had no result to
/// keep: it takes the free part too, and its set-backs are measured from that part's ends, as they
/// were wherever such a flange did build beside another.
fn flange_edge_pick(st: &ModelState, sk: &crate::SurfaceSheet, name: Option<&String>, p: Vec3, from: [crate::SetbackFrom; 2]) -> Result<FlangePick> {
    let parted = sk.parted_beside_flanges();
    let read = |sheet: &crate::SurfaceSheet| surface_edge_pick(st, sheet, name, p);
    let edge = match &parted {
        None => read(sk)?,
        Some(parted) if from == [crate::SetbackFrom::AsSaved; 2] => read(sk).or_else(|why| read(parted).map_err(|_| why))?,
        Some(parted) => read(parted)?,
    };
    let mut gaps = (0.0, 0.0);
    if from.contains(&crate::SetbackFrom::WholeEdge) {
        let whole = sk.inside_whole_edge(&edge);
        let gap = |from, whole| if from == crate::SetbackFrom::WholeEdge { whole } else { 0.0 };
        gaps = (gap(from[0], whole.0), gap(from[1], whole.1));
    }
    Ok(FlangePick { edge, gaps })
}

/// What a new edge flange on the edge at `p`, named `name`, of a sheet in `st` saves of where its
/// set-backs are measured from: as they were before that was saved (#46502). That is the whole
/// edge's end where the edge was read on past the end of its free part, under an earlier flange,
/// else the free part's.
pub fn new_setback_from(st: &ModelState, name: Option<&String>, p: Vec3) -> [crate::SetbackFrom; 2] {
    let read = |sheet: &crate::SurfaceSheet| surface_edge_pick(st, sheet, name, p).ok();
    let past = st.surface_sheets.iter().find_map(|sk| {
        let (part, was) = (read(&sk.parted_beside_flanges()?)?, read(sk)?);
        Some([(part.b, was.b), (part.a, was.a)].map(|(part, was)| part.dist(was) > 1e-6))
    });
    past.unwrap_or_default().map(|past| if past { crate::SetbackFrom::WholeEdge } else { crate::SetbackFrom::FreePart })
}

/// Why nothing bends on the edge of sheet `sk` at `p`, where it closes a corner (#24682).
fn in_a_corner(sk: &crate::SurfaceSheet, p: Vec3) -> Option<DocError> {
    sk.closes_corner_at(p).then(|| crate::sheet_surface_features::no_room_in_corner(p))
}

/// The free edge of sheet `sk` along the edge of its body (as `st` has it) that the model's edge
/// name `name` finds nearest `near`. None where the name finds no edge of the body, or none of
/// the sheet's free edges lies there. The free edge is read at the named edge's middle, on its
/// exact curve, then at the point the name found: a pick at an end of the edge (a corner of the
/// panel) is as near the edge beside it, and read there it could take that one, whatever the name
/// said. The middle is read only where the body's edge of that index passes through the point the
/// name found (the mesh's edges are the B-rep's, in its order), and only when it lies between the
/// ends of the free edge there: at an end (the named edge spans both halves of a doubled sheet,
/// and the middle is their seam) the picked point picks the half.
fn named_free_edge(st: &ModelState, sk: &crate::SurfaceSheet, name: &str, near: Vec3) -> Option<crate::sheet_surface_features::FreeEdge> {
    let (mid, at) = named_edge_at(st, sk, name, near)?;
    if let Some(mid) = mid
        && let Ok(Some(edge)) = sk.free_edge_at(mid)
        && !sk.free_edge_end_at(&edge, mid)
    {
        return Some(edge);
    }
    sk.free_edge_at(at).ok().flatten()
}

/// Refuses an edge flange's pick at `p`, by its saved `name` where it has one, that is on an edge
/// a corner closes (see [`crate::SurfaceSheet::refuse_closed_corner`]), read where the name finds
/// the edge now, as [`surface_edge_pick`] reads it: at the edge's middle, and, with no free edge
/// there, at the picked point too. A name that finds no edge is left to it.
/// `taken` is the free edge that finds, if any.
fn refuse_closed_pick(
    st: &ModelState,
    sk: &crate::SurfaceSheet,
    name: Option<&String>,
    p: Vec3,
    taken: Option<&crate::sheet_surface_features::FreeEdge>,
) -> Result<()> {
    match name.filter(|n| !n.is_empty()) {
        Some(n) => {
            let Some((mid, at)) = named_edge_at(st, sk, n, p) else { return Ok(()) };
            if let Some(mid) = mid {
                sk.refuse_closed_corner(mid, taken)?;
                if matches!(sk.free_edge_at(mid), Ok(Some(_))) {
                    return Ok(());
                }
            }
            sk.refuse_closed_corner(at, taken)
        }
        None => sk.refuse_closed_corner(p, taken),
    }
}

/// Why the edge flange `f` on `edges` finds no sheet: the closed corner at its first pick, where
/// that is a new one (`open_picks`) and no body is named, whose own reason is that it is no sheet
/// (#34762); else that no free edge is there.
fn no_flange_edge(
    doc: &Document,
    st: &ModelState,
    body: &Option<crate::BodyName>,
    f: &Feature,
    edges: &[crate::FlangeEdge],
    open_picks: &[bool],
) -> DocError {
    let closed = edges.first().filter(|_| body.is_none() && open_picks.first() == Some(&true)).and_then(|e| {
        st.surface_sheets
            .iter()
            .filter(|s| whose(doc, st, s, f.component) < 2)
            .find_map(|s| refuse_closed_pick(st, s, f.edge_names.first(), e.point.0, None).err())
    });
    closed.unwrap_or_else(|| no_free_edge(doc, st, body, edges.first().map(|e| e.point.0), f.component))
}

/// Where the model's edge name `name` finds the edge of sheet `sk`'s body nearest `near` (see
/// [`named_free_edge`]): the edge's middle, where the body's edge of that index passes through
/// the point the name found, and that point.
fn named_edge_at(st: &ModelState, sk: &crate::SurfaceSheet, name: &str, near: Vec3) -> Option<(Option<Vec3>, Vec3)> {
    let body = st.body(&sk.body)?;
    let hit = crate::naming::locate_edge(body, name, near).ok()?;
    let reach = crate::name_lookup::pick_reach(body);
    let on_it = solidcraft_kernel::edge_distance(&body.body, hit.edge, hit.point).ok().flatten().is_some_and(|d| d <= reach);
    let mid = on_it.then(|| solidcraft_kernel::edge_middle(&body.body, hit.edge).ok().flatten()).flatten();
    Some((mid, hit.point))
}

/// How far a recognized sheet's volume may lie from its body's, as a part of it, and be the same:
/// what rounded coordinates and a relief's fitted curves leave. With a face more or less than the
/// body, something is missing, however small: [`SAME_BUT_FACES`].
const SAME_VOLUME: f64 = 1e-6;
const SAME_BUT_FACES: f64 = 1e-8;

/// "1.250 mm³ more" or "1.250 mm³ less".
fn more_or_less(more: f64) -> String {
    format!("{:.3} mm³ {}", more.abs(), if more > 0.0 { "more" } else { "less" })
}

/// How a recognized sheet and its body differ, piece by piece (see [`differences`]), in mm³.
#[derive(Default)]
struct Differences {
    /// More in the sheet, less in it, where nothing explains it and flanges kept set back could meet.
    more: f64,
    less: f64,
    /// The same anywhere else: a hole's chamfer the sheet does not keep, say.
    more_away: f64,
    less_away: f64,
    /// As much of either as is explained by a skipped face or a sharp edge, but lies where flanges
    /// kept set back could meet too.
    unsure: f64,
}

/// Where `made`, a sheet recognized from `body` less the faces at `skip`, has other material than
/// `body`. Each piece of the difference is explained where a skipped face bounds it, or where it
/// lies at one of the body's sharp edges, bent or cut open.
fn differences(body: &Body, made: &Body, skip: &[Vec3], meant: &crate::sheet_surface_convert::Departures) -> Result<Differences> {
    // As near as Recognize looks for a picked face.
    let near = (body.size() * 2e-3).max(1e-3);
    let mut out = Differences::default();
    let mut sum = 0.0;
    for (from, less, sign) in [(body, made, -1.0), (made, body, 1.0)] {
        let Some(rest) = kernel::boolean(from, less, kernel::BoolOp::Cut)? else { continue };
        for piece in rest.lumps()? {
            let volume = kernel::measure_mass(&piece)?.volume;
            sum += sign * volume;
            let faces: Vec<usize> = (0..piece.face_count()).collect();
            let within = |p: &Vec3, reach: f64| -> Result<bool> {
                Ok(kernel::point_closest(*p, &piece, kernel::Members::Faces(&faces))?.is_some_and(|d| d.distance <= reach))
            };
            let mut explained = false;
            for p in skip {
                explained = explained || within(p, near)?;
            }
            let mut on_flange = false;
            for (points, flange, reach) in &meant.sharp {
                for ends in points.windows(2) {
                    let [p, q] = ends else { continue };
                    let at = kernel::segment_closest(*p, *q, &piece, kernel::Members::Faces(&faces))?;
                    if at.is_some_and(|d| d.distance <= *reach) {
                        explained = true;
                        on_flange |= *flange;
                    }
                }
            }
            for (p, reach) in &meant.kept {
                on_flange = on_flange || within(p, *reach)?;
            }
            match (explained, on_flange) {
                (false, true) if sign > 0.0 => out.more += volume,
                (false, true) => out.less += volume,
                (false, false) if sign > 0.0 => out.more_away += volume,
                (false, false) => out.less_away += volume,
                (true, true) => out.unsure += volume,
                (true, false) => {}
            }
        }
    }
    // The pieces have to add up to the difference of the two bodies.
    let whole = kernel::measure_mass(made)?.volume - kernel::measure_mass(body)?.volume;
    if (whole - sum).abs() <= body.volume_at(0.0).unwrap_or(0.0).abs() * SAME_VOLUME {
        Ok(out)
    } else {
        Err(DocError::Invalid(format!("the pieces come to {}, the bodies to {}", more_or_less(sum), more_or_less(whole))))
    }
}

/// Whether the work on this thread was asked to stop. A kernel call that ended for another reason (out
/// of its own fuel, say) is only one that could not tell.
fn cancelled() -> bool {
    crate::progress::stopped()
}

/// What a warning of the volume leaves out: ", the skipped faces apart", or nothing.
fn apart(skip: &[Vec3], meant: &crate::sheet_surface_convert::Departures) -> &'static str {
    match (skip.is_empty(), meant.sharp.is_empty()) {
        (true, true) => "",
        (false, true) => ", the skipped faces apart",
        (true, false) => ", its sharp edges apart",
        (false, false) => ", the skipped faces and its sharp edges apart",
    }
}

/// [`differences`] of a sheet recognized with faces left out or sharp edges bent or cut open. Where
/// the whole body, nothing left out, comes back as it is (`whole`, how much more that sheet has),
/// none of its flanges meet and there are none. `Err` is what to warn of where it can't be told: the
/// kernel cuts no body whose own faces cross, as flanges that meet leave them. Only a cancel fails.
fn told_apart(
    body: &Body,
    made: &Body,
    skip: &[Vec3],
    meant: &crate::sheet_surface_convert::Departures,
    whole: &dyn Fn() -> Result<f64>,
) -> Result<std::result::Result<Differences, String>> {
    let volume = |b: &Body| b.volume_at(0.0).unwrap_or(0.0);
    let whole = match (!skip.is_empty() && meant.sharp.is_empty()).then(whole) {
        Some(Ok(more)) if more.abs() <= volume(body).abs() * SAME_VOLUME => return Ok(Ok(Differences::default())),
        Some(Ok(more)) => Some(more),
        Some(Err(e)) if cancelled() => return Err(e),
        _ => None,
    };
    match differences(body, made, skip, meant) {
        Ok(found) => Ok(Ok(found)),
        Err(e) if cancelled() => Err(e),
        Err(_) => {
            let more = more_or_less(volume(made) - volume(body));
            Ok(Err(match whole {
                Some(more) => format!(
                    "recognised with the skipped faces, the sheet would have {} than the body: check its corners and where its walls touch",
                    more_or_less(more)
                ),
                None => format!(
                    "the sheet has {more} than the body, and how much of it the skipped faces and sharp edges make could not be told: \
                     check its corners and where its walls touch"
                ),
            }))
        }
    }
}

/// Whether a recognized sheet that keeps flanges set back from a corner (`kept_ends`) is, at the
/// body's own sizes (`made`), another body than `body` there: the flanges meet all the same, their
/// bends one over the other in the flat, or their walls touching, and the sheet can't have both. The
/// inner `Err` says why such a body is refused. The faces at `skip` left out, and the body's sharp
/// edges bent or cut open, are no such difference (see [`differences`]). What to warn of, where that
/// can't be told or the sheet differs elsewhere.
fn unlike(
    body: &Body,
    made: &Body,
    skip: &[Vec3],
    meant: &crate::sheet_surface_convert::Departures,
    whole: &dyn Fn() -> Result<f64>,
) -> Result<std::result::Result<Option<String>, String>> {
    let (was, now) = (kernel::measure(body)?, kernel::measure(made)?);
    let (volume, more) = (was.volume.abs(), now.volume - was.volume);
    let same = if now.merged.faces == was.merged.faces { SAME_VOLUME } else { SAME_BUT_FACES };
    if more.abs() <= volume * same {
        return Ok(Ok(None));
    }
    let refused = |more: f64| {
        Ok(Err(format!(
            "Cannot recognise sheet metal: the sheet would have {} than the body. A flange set back from a corner meets its neighbour there: \
             their bends overlap when laid flat, or their walls touch. The solid is unchanged.",
            more_or_less(more)
        )))
    };
    let meant_to = !skip.is_empty() || !meant.sharp.is_empty();
    let found = if meant_to {
        match told_apart(body, made, skip, meant, whole)? {
            Ok(found) => found,
            Err(note) => return Ok(Ok(Some(note))),
        }
    } else {
        match differences(body, made, skip, meant) {
            Ok(found) => found,
            Err(e) if cancelled() => return Err(e),
            // The kernel cuts no body whose faces cross, as those of flanges that meet can: only how
            // much the whole differs is known, not that the flanges are why.
            Err(_) => {
                let more = more_or_less(more);
                return Ok(Ok(Some(format!("the sheet has {more} than the body: check its corners and where its walls touch"))));
            }
        }
    };
    let least = volume * if meant_to { SAME_VOLUME } else { same };
    if found.more + found.less > least {
        return refused(found.more - found.less);
    }
    let mut notes = Vec::new();
    if found.more_away + found.less_away > least {
        notes.push(format!(
            "the sheet has {} than the body{}: check its corners, holes and edges, and where its walls touch",
            more_or_less(found.more_away - found.less_away),
            apart(skip, meant)
        ));
    }
    if meant_to && found.more + found.less + found.unsure > volume * SAME_BUT_FACES {
        let near = "a flange set back from a corner may meet its neighbour there, too near a skipped face or a sharp edge to tell: check that corner";
        notes.push(near.to_string());
    }
    Ok(Ok((!notes.is_empty()).then(|| notes.join("; "))))
}

/// Rebuild a sheet body's solid from its model.
pub(super) fn replace_sheet_body(mb: &mut ModelBody, body: Body) {
    let mut next = ModelBody::new(mb.name.clone(), body, mb.feature);
    next.component = mb.component;
    next.transferred = mb.transferred;
    next.source_name = mb.source_name.clone();
    next.source_transform = mb.source_transform.clone();
    next.support_frame = mb.support_frame.clone();
    next.imported = mb.imported.clone();
    *mb = next;
}

/// A rule's values as a sheet made from surfaces takes them.
fn convert_rule(rv: &crate::sheet::RuleValues) -> crate::ConvertRule {
    crate::ConvertRule {
        thickness: rv.thickness,
        k_factor: rv.k_factor,
        bend_radius: rv.bend_radius,
        gap: rv.gap,
        corner_relief: rv.corner_relief_shape,
        corner_relief_size: rv.corner_relief,
        relief_width: rv.relief_width,
        relief_depth: rv.relief_depth,
        bend_relief: rv.bend_relief_shape,
    }
}

/// The model's names for the faces of the body Convert reads, by their places in it: `mb`, or
/// `plain`, `mb` with its threaded holes made plain, and the lineage of its faces from `mb`'s. A
/// face of `plain` is named as the face of `mb` it was; one the plain holes made, by `plain`'s
/// own name for it.
fn converted_face_names(mb: &ModelBody, plain: Option<&(ModelBody, crate::lineage::Lineage)>) -> Vec<String> {
    use solidcraft_kernel::history::FaceOrigin;
    let names = crate::naming::face_names(mb);
    let Some((plain, lineage)) = plain else { return names.to_vec() };
    let own = crate::naming::face_names(plain);
    (0..plain.body.face_count())
        .map(|i| {
            let was = lineage.history.faces.get(i).and_then(|prov| match prov.origins.as_slice() {
                [FaceOrigin::Face { face, .. }] => names.get(*face).cloned(),
                _ => None,
            });
            was.or_else(|| own.get(i).cloned()).unwrap_or_default()
        })
        .collect()
}

/// Whether one of `b`'s faces is a cone.
fn has_cone(b: &Body) -> bool {
    (0..b.face_count()).any(|f| matches!(solidcraft_kernel::face_surface(b, f), Some(solidcraft_kernel::FaceSurface::Cone { .. })))
}

/// Converts the body `body` to sheet metal from its surfaces (#6748), its `faces` as Convert or
/// Recognize chooses them, the faces at `engrave` engravings of Convert's panels, and the model
/// keeps the sheet. The sheet is the rule's: its thickness and bends are, whatever the body's.
/// Recognize (`keep_body` none) makes the body the folded sheet. Convert makes the sheet a body of
/// its own and takes the body out, or with `keep_body` keeps it beside the sheet.
#[allow(clippy::too_many_arguments)]
fn convert_to_sheet(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    f: &Feature,
    st: &mut ModelState,
    warning: &mut Option<String>,
    body: &crate::BodyName,
    rule: &Option<String>,
    bends: &[crate::Position],
    faces: crate::SheetFaces,
    engrave: &[Vec3],
    direction: &str,
    keep_body: Option<bool>,
    panel_clearance: bool,
) -> Result<()> {
    let mb = st.body(body).cloned().ok_or_else(|| DocError::Unknown(format!("body `{body}`")))?;
    let r = doc.sheet_rule(rule.as_deref());
    let values = |t: Option<f64>| -> Result<crate::ConvertRule> { Ok(convert_rule(&doc.rule_values_at(vals, &r, t)?)) };
    let picks = edge_picks(f, &mb, bends, warning)?;
    let placement = doc.component_transform(doc.model_body_component(&mb));
    let to_world = doc.model_body_offset(&mb).map(|offset| crate::mat_mul(&placement, offset)).unwrap_or(placement);
    let plain = crate::sheet_plain_threads::plain_threads(&mb);
    let source = plain.as_ref().map_or(&mb, |(p, _)| p);
    // The body read with the countersinks that open from its surface, or as holes as wide as they open.
    let convert = |values: &dyn Fn(Option<f64>) -> Result<crate::ConvertRule>, faces: crate::SheetFaces, countersinks: bool| {
        let (outward, require_all) = (direction == "outside", f.require_sheet_faces);
        if countersinks {
            crate::sheet_surface_convert::convert_surfaces_checked(
                source,
                values,
                &picks,
                faces,
                engrave,
                outward,
                &to_world,
                require_all,
                panel_clearance,
            )
        } else {
            crate::sheet_surface_convert::recognize_without_countersinks(source, values, &picks, faces, &to_world, require_all)
        }
    };
    // Converting, the sheet is a body of its own, whether the body converted is kept or not: the
    // name the feature keeps for it, else the body's. Recognizing, the body becomes the sheet.
    let sheet_name = match keep_body {
        Some(_) => match f.body_names.first().map(|n| n.trim()).filter(|n| !n.is_empty()) {
            Some(n) if n == mb.name || st.body(n).is_none() => n.to_string(),
            Some(n) => super::unique_body_name(st, n),
            None => mb.name.clone(),
        },
        None => mb.name.clone(),
    };
    let names = converted_face_names(&mb, plain.as_ref());
    // Recognizing, a shell's or a plate's recesses are the sheet's, from either face: read where
    // the body has its own thickness, and kept, each as deep from its face, at the rule's.
    // Converting, the body has none of its own: only the engravings the user picked are kept,
    // and the conversion has them already.
    let same = |a: f64, b: f64| (a - b).abs() <= 1e-9 * a.abs().max(1.0);
    let as_ruled = |sheet: &crate::SurfaceSheet, c: &crate::SurfaceConversion, own: f64| {
        let bend_radius = |j: usize| match c.sheet.joints.get(j).map(|joint| &joint.kind) {
            Some(solidcraft_feature_sheet_metal::JointKind::Bend(bend)) => Some(bend.radius),
            _ => None,
        };
        same(own, sheet.thickness) && c.modelled_radii.iter().all(|(j, r)| bend_radius(*j).is_some_and(|b| same(*r, b)))
    };
    // The sheet `sheet` of the conversion `c` at the body's own thickness `own` and bends, with
    // what the body has cut in it.
    let read_back = |sheet: &crate::SurfaceSheet, c: &crate::SurfaceConversion, own: f64| {
        let mut as_modelled = sheet.as_modelled(own, &c.modelled_radii);
        let built = as_modelled.build()?;
        crate::sheet_surface_cuts::engraved(&as_modelled, &built, &source.body, c.drawn_places.as_deref())
    };
    // Flanges kept set back from a corner have to give the body back. Where the rule's gap cuts
    // others back, that is seen at the body's own gap.
    let skip = if let crate::SheetFaces::Sheet { skip, .. } = faces { skip } else { &[] };
    // The body's own gap, for the rule's where that cuts flanges back.
    let own_gap = |c: &crate::SurfaceConversion| c.own_gap.filter(|_| !c.cut_corners.is_empty());
    let at_gap = |gap: f64, faces: crate::SheetFaces, countersinks: bool| {
        convert(&|t| values(t).map(|rule| crate::ConvertRule { gap, ..rule }), faces, countersinks)
    };
    // How much more than the body its sheet with nothing left out has, at the body's own sizes.
    let whole = |countersinks: bool| -> Result<f64> {
        let crate::SheetFaces::Sheet { face, keep_radii, .. } = faces else { return Err(DocError::Invalid("not a recognition".into())) };
        let all = crate::SheetFaces::Sheet { face, skip: &[], keep_radii };
        let mut c = convert(&values, all, countersinks)?;
        if let Some(gap) = own_gap(&c) {
            c = at_gap(gap, all, countersinks)?;
        }
        let own = c.own_thickness.ok_or_else(|| DocError::Invalid("the body has no thickness of its own".into()))?;
        let (sheet, _) = crate::SurfaceSheet::converted(&sheet_name, &r.name, &c, f.id, &names)?;
        Ok(kernel::measure_mass(&read_back(&sheet, &c, own)?.1)?.volume - kernel::measure_mass(&source.body)?.volume)
    };
    // The conversion's sheet and its solid, and what to warn of where it keeps flanges set back.
    let made = |conversion: &crate::SurfaceConversion, countersinks: bool| -> Result<(crate::SurfaceSheet, Body, Option<String>)> {
        let (sheet, solid) = crate::SurfaceSheet::converted(&sheet_name, &r.name, conversion, f.id, &names)?;
        let whole = || whole(countersinks);
        let compared = |made: &Body, own: f64| match own_gap(conversion) {
            _ if conversion.kept_ends.is_empty() => Ok(Ok(None)),
            None => unlike(&source.body, made, skip, &conversion.departures, &whole),
            Some(gap) => {
                let c = at_gap(gap, faces, countersinks)?;
                let (sheet, _) = crate::SurfaceSheet::converted(&sheet_name, &r.name, &c, f.id, &names)?;
                unlike(&source.body, &read_back(&sheet, &c, own)?.1, skip, &c.departures, &whole)
            }
        };
        // A check that fails refuses nothing: it says so.
        let holds = |made: &Body, own: f64| match compared(made, own) {
            Ok(found) => found.map_err(DocError::Invalid),
            Err(e) if cancelled() => Err(e),
            Err(_) => Ok(Some("the sheet could not be compared with the body: check its corners and where its walls touch".to_string())),
        };
        Ok(match conversion.own_thickness {
            None => (sheet, solid, None),
            Some(own) if as_ruled(&sheet, conversion, own) => {
                let (sheet, solid) = crate::sheet_surface_cuts::engraved(&sheet, &solid, &source.body, conversion.drawn_places.as_deref())?;
                let unsure = holds(&solid, own)?;
                (sheet, solid, unsure)
            }
            Some(own) => {
                let (read, back) = read_back(&sheet, conversion, own)?;
                let unsure = holds(&back, own)?;
                let mut sheet = sheet;
                sheet.recesses = read.recesses;
                sheet.countersinks = read.countersinks;
                let solid = if sheet.recesses.is_empty() && sheet.countersinks.is_empty() { solid } else { sheet.build()? };
                (sheet, solid, unsure)
            }
        })
    };
    let mut countersinks = true;
    let read = convert(&values, faces, true).and_then(|conversion| made(&conversion, true).map(|sheet| (conversion, sheet)));
    let (conversion, (sheet, solid, unsure)) = match read {
        // A body recognized that can't be made with the countersinks on its surface is made with
        // holes as wide as they open, and says so.
        Err(e) if keep_body.is_none() && !e.to_string().to_ascii_lowercase().contains("cancel") && has_cone(&source.body) => {
            countersinks = false;
            let conversion = convert(&values, faces, false)?;
            let sheet = made(&conversion, false)?;
            (conversion, sheet)
        }
        read => read?,
    };
    for note in &conversion.notes {
        append_warning(warning, note.clone());
    }
    if let Some(note) = unsure {
        append_warning(warning, note);
    }
    let own_rule = conversion.own_thickness.is_some_and(|own| as_ruled(&sheet, &conversion, own));
    let sharp = !conversion.departures.sharp.is_empty();
    // Converting reads no thickness of the body's own: a solid plate that gets another one says
    // so, as Recognize does (#42603). A body that is no plate of one thickness says nothing.
    let measured = match faces {
        crate::SheetFaces::Picked(points) => Some((points.first().copied(), &[][..])),
        crate::SheetFaces::AllBut(skip) => Some((None, skip)),
        crate::SheetFaces::Sheet { .. } => None,
    };
    if keep_body.is_some()
        && !mb.is_surface()
        && let Some((face, skip)) = measured
        && let Ok(own) = crate::measure_sheet_body(&mb, face, skip, &to_world).map(|m| m.thickness)
        // As close as Recognize takes two thicknesses for one.
        && (own - sheet.thickness).abs() > 1e-6 * mb.body.size().max(1.0)
    {
        append_warning(warning, format!("the body is {own:.3} mm thick: the sheet is the rule's {:.3} mm", sheet.thickness));
    }
    // A rule gap wider than the body's flanges stand apart at a corner cuts them back: say where,
    // and by how much.
    if keep_body.is_none()
        && let (Some(own), Some(first)) = (conversion.own_gap, conversion.cut_corners.first())
    {
        let n = conversion.cut_corners.len();
        let (corners, are) = if n == 1 { ("corner", "is") } else { ("corners", "are") };
        // Another thickness or radius changes the volume too: only what is less is the cut's then.
        // With faces left out or sharp edges bent or cut open, the volume tells nothing of the cut.
        let more = source.body.volume_at(0.0).zip(solid.volume_at(0.0)).map(|(was, now)| now - was);
        let more = more.filter(|d| skip.is_empty() && !sharp && (*d < -1e-6 || own_rule && *d > 1e-6));
        let less = more.map_or(String::new(), |d| format!(": {}", more_or_less(d)));
        append_warning(
            warning,
            format!(
                "{n} {corners} where flanges stand {own:.3} mm apart (one at {first}) {are} cut back to the rule's gap of {:.3} mm{less}",
                conversion.reliefs.gap
            ),
        );
    }
    // Under a rule with the body's own thickness and bends, the sheet is the body: where neither
    // the corners cut above nor those cut on a diagonal tell of another volume, say so (with ends
    // kept, that was seen above). A corner the body has sharp is rounded by its bend, or mitred where
    // it is cut open, another volume by itself: beside bends the body has rounded, what lies
    // elsewhere is told.
    if keep_body.is_none()
        && conversion.kept_ends.is_empty()
        && (!sharp || !conversion.modelled_radii.is_empty())
        && !conversion.diagonals
        && conversion.cut_corners.is_empty()
        && own_rule
        && let (Some(was), Some(now)) = (source.body.volume_at(0.0), solid.volume_at(0.0))
        && (now - was).abs() > was.abs() * SAME_VOLUME
    {
        // The faces left out are no such difference, nor is what goes with them.
        let left = if skip.is_empty() && !sharp {
            Ok((true, now - was))
        } else {
            let found = told_apart(&source.body, &solid, skip, &conversion.departures, &|| whole(countersinks))?;
            // With no end kept, all of it is away from one.
            found.map(|d| (d.more_away + d.less_away > was.abs() * SAME_VOLUME, d.more_away - d.less_away))
        };
        match left {
            Ok((true, more)) => {
                let but = apart(skip, &conversion.departures);
                append_warning(
                    warning,
                    format!("the sheet has {} than the body{but}: check its corners and where its walls touch", more_or_less(more)),
                );
            }
            Ok(_) => {}
            Err(note) => append_warning(warning, note),
        }
    }
    // Its faces named from the faces of the body its panels were (see `PanelMade::Converted`).
    let none = vec![None; source.body.face_count()];
    let before = match &plain {
        Some((p, traced)) => {
            crate::lineage::SheetBefore { name: &mb.name, body: &p.body, model: &mb, faces: p.body.face_count(), parts: &none, made: Some(traced) }
        }
        None => crate::lineage::SheetBefore::found(&mb, &none),
    };
    let lineage = crate::lineage::sheet_lineage(Some(before), &sheet, &solid);
    match keep_body {
        // Recognize: the body becomes the sheet.
        None => {
            if let Some(b) = st.bodies.find_mut(|b| b.name == *body) {
                replace_traced_sheet_body(b, solid, lineage, &sheet.frames);
            }
        }
        // Convert: the body converted is taken out, and the sheet, a body this feature makes, takes
        // its place. Kept, the body comes back beside it as a body of its own, a copy whose faces
        // are named apart from the sheet's: whether the body is kept never changes the sheet's name
        // or the names of its faces, so the features after this one find the same sheet either way.
        Some(keep) => {
            let i = st.bodies.iter().position(|b| b.name == mb.name).ok_or_else(|| DocError::Unknown(format!("body `{body}`")))?;
            st.bodies.remove(i);
            let mut made = mb.clone();
            made.name = sheet_name;
            made.feature = f.id;
            replace_traced_sheet_body(&mut made, solid, lineage, &sheet.frames);
            st.bodies.insert(i, made);
            if keep {
                let name = match f.body_names.get(1).map(|n| n.trim()).filter(|n| !n.is_empty()) {
                    Some(n) if st.body(n).is_none() => n.to_string(),
                    Some(n) => super::unique_body_name(st, n),
                    None => super::unique_body_name(st, &mb.name),
                };
                let mut tool = ModelBody::traced_new(name, super::moved_copy(&mb, mb.body.clone(), Some(&crate::IDENTITY), 1), f.id);
                tool.component = mb.component;
                tool.transferred = mb.transferred;
                tool.source_name = mb.source_name.clone();
                tool.source_transform = mb.source_transform.clone();
                tool.imported = mb.imported.clone();
                st.bodies.push(tool);
            }
        }
    }
    st.surface_sheets.retain(|s| s.body != sheet.body);
    st.surface_sheets.push(sheet);
    Ok(())
}

/// A sheet made from surfaces (#6748) that a feature's pick lies on (see [`sheet_fits`]).
struct SheetFit {
    /// Whose the sheet is: 0 the feature's own component's, 1 one's within that, 2 any other's.
    whose: u8,
    /// How far off the sheet the pick lies.
    off: f64,
    /// Whether the edge there is one a cut left inside a panel, and none of the sheet's outlines.
    inside: bool,
    /// The sheet, among the model's.
    at: usize,
}

/// Whose sheet `s` is, to component `owner` (see [`SheetFit::whose`]).
fn whose(doc: &Document, st: &ModelState, s: &crate::SurfaceSheet, owner: u64) -> u8 {
    match st.body(&s.body).map(|b| doc.model_body_component(b)) {
        Some(c) if c == owner => 0,
        Some(c) if doc.component_within(c, owner) => 1,
        _ => 2,
    }
}

/// The sheets, of components up to `most` (see [`whose`]) from `owner`, that `off` says a pick
/// lies on, and how far off, in the model's order.
fn fits(doc: &Document, st: &ModelState, owner: u64, most: u8, off: impl Fn(&crate::SurfaceSheet) -> Option<f64>) -> Vec<SheetFit> {
    let sheets = st.surface_sheets.iter().enumerate().map(|(at, s)| (at, s, whose(doc, st, s, owner)));
    sheets.filter(|x| x.2 <= most).filter_map(|(at, s, whose)| off(s).map(|off| SheetFit { whose, off, inside: false, at })).collect()
}

/// The sheets with an edge at the pick `p`: those the edge's saved `name` finds one on, wherever
/// the sheet has moved it since (see [`surface_edge_pick`]), else those with an edge near enough,
/// a bend's too, whose sheet then says why the feature refuses it. A sheet of a component beside
/// `owner`, or around it, is never picked (#25467).
fn edge_fits(doc: &Document, st: &ModelState, name: Option<&String>, p: Vec3, owner: u64) -> Vec<SheetFit> {
    let named = |n: &String| {
        fits(doc, st, owner, 1, |s| {
            named_free_edge(st, s, n, p)?;
            named_edge_at(st, s, n, p).map(|(_, at)| at.dist(p))
        })
    };
    let on = name.filter(|n| !n.is_empty()).map(named).unwrap_or_default();
    if !on.is_empty() {
        return on;
    }
    let mut near = fits(doc, st, owner, 1, |s| s.edge_off(p));
    for x in &mut near {
        x.inside = st.surface_sheets.get(x.at).is_some_and(|s| !s.sheet.cuts.is_empty() && matches!(s.free_edge_at(p), Ok(None)));
    }
    near
}

/// [`edge_fits`] for an edge flange: where no sheet has an edge at the pick, those on which an
/// earlier flange on part of an edge leaves one there (#46502).
fn flange_fits(doc: &Document, st: &ModelState, name: Option<&String>, p: Vec3, owner: u64) -> Vec<SheetFit> {
    let on = edge_fits(doc, st, name, p, owner);
    if !on.is_empty() {
        return on;
    }
    fits(doc, st, owner, 1, |s| {
        let parted = s.parted_beside_flanges()?;
        surface_edge_pick(st, &parted, name, p).ok()?;
        parted.edge_off(p).or(Some(0.0))
    })
}

/// The sheets that feature `kind`, made in component `owner`, may work on where it names no body:
/// those its pick lies on. That is an edge for a flange (its first; `names` are its edges' saved
/// names), a hem and a path flange, a line on a flat face for a fold and a jog, the outline for a
/// perforation drawn on a face, and the fixed point for an unfold. With no pick, or one on no
/// sheet, a perforation may work on every sheet, and an unfold on every one that isn't flat yet.
fn sheet_fits(doc: &Document, st: &ModelState, kind: &FeatureKind, names: &[String], owner: u64) -> Vec<SheetFit> {
    let or_every = |on: Option<Vec<SheetFit>>, every: &dyn Fn(&crate::SurfaceSheet) -> bool| match on {
        Some(on) if !on.is_empty() => on,
        _ => fits(doc, st, owner, 2, |s| every(s).then_some(0.0)),
    };
    match kind {
        FeatureKind::SheetFlange { edges, .. } => {
            let Some(first) = edges.first() else { return Vec::new() };
            let on = flange_fits(doc, st, names.first(), first.point.0, owner);
            if on.is_empty() && !first.segments.is_empty() {
                // Split into segments, a curved edge is refused for what it is.
                return fits(doc, st, owner, 1, |s| s.curved_edge_at(first.point.0).then_some(0.0));
            }
            on
        }
        FeatureKind::SheetHem { edges, .. } => edges.first().map(|p| edge_fits(doc, st, names.first(), p.0, owner)).unwrap_or_default(),
        FeatureKind::SheetPath { edge, .. } => edge_fits(doc, st, names.first(), edge.0, owner),
        FeatureKind::SheetFold { .. } | FeatureKind::SheetJog { .. } => {
            let Some(line) = fold_line(doc, st, kind, owner) else { return Vec::new() };
            fits(doc, st, owner, 2, |s| {
                let (a, b) = fold_line_on(doc, st, line, s);
                let run = s.fold_panel_at(a, b)?;
                let most = run > 0.5 * a.dist(b);
                Some(if most {
                    HOLDS_MOST
                } else if run > RUNS_ON {
                    HOLDS_SOME
                } else {
                    TOUCHES
                })
            })
        }
        FeatureKind::SheetPerforate { sketch, profiles, .. } => {
            let drawn = sketch.and_then(|sk| {
                let ss = st.sketch(sk.0)?;
                Some((ss.plane, select_profiles(ss, profiles.as_ref().unwrap_or(&ProfileSel::All)).ok()?))
            });
            // A sheet in the outline's plane with none of its material in it is not the one it is
            // drawn on, whosever it is, while there is one with some.
            let on = drawn.map(|(plane, regions)| {
                let in_plane =
                    fits(doc, st, owner, 2, |s| s.perforation_outline(&plane, &regions).ok().map(|o| if o.is_empty() { 1.0 } else { 0.0 }));
                let (holds, empty): (Vec<_>, Vec<_>) = in_plane.into_iter().partition(|x| x.off == 0.0);
                if holds.is_empty() { empty } else { holds }
            });
            or_every(on, &|_| true)
        }
        FeatureKind::SheetUnfold { refold, fixed, .. } => {
            let unfolds = |s: &crate::SurfaceSheet| s.unfolded == *refold;
            let on = fixed.filter(|_| !*refold).map(|p| fits(doc, st, owner, 2, |s| (unfolds(s) && s.flat_at(p.0).is_some()).then_some(0.0)));
            or_every(on, &unfolds)
        }
        _ => Vec::new(),
    }
}

/// How a sheet is on the line of a fold or a jog, as its [`SheetFit::off`]: it holds more than half
/// of the line, or less, or the line only touches it, as one that ends at the edge a sheet beside
/// its own shares with it does.
const HOLDS_MOST: f64 = 0.0;
const HOLDS_SOME: f64 = 1.0;
const TOUCHES: f64 = 2.0;

/// The shortest run, in mm, of a fold's line on a sheet that is more than a touch.
const RUNS_ON: f64 = 1e-4;

/// The sheets `on` a fold's or a jog's line (see [`sheet_fits`]) that it may be meant for: the one
/// its fixed point is on, where that is one of them, none the line only touches where it runs on
/// another, and none that holds less than half of it where another holds more.
fn fold_sheets(doc: &Document, st: &ModelState, kind: &FeatureKind, owner: u64, mut on: Vec<SheetFit>) -> Vec<SheetFit> {
    if on.iter().any(|x| x.off < TOUCHES) {
        on.retain(|x| x.off < TOUCHES);
    }
    if let FeatureKind::SheetFold { fixed: Some(p), .. } | FeatureKind::SheetJog { fixed: Some(p), .. } = kind {
        let holds = |x: &SheetFit| {
            st.surface_sheets.get(x.at).is_some_and(|s| {
                let comp = st.body(&s.body).map(|b| doc.model_body_component(b)).unwrap_or(owner);
                let m = relative_transform(doc, owner, comp).unwrap_or(crate::IDENTITY);
                s.touches(apply_point(&m, p.0), (s.thickness * 1e-3).max(1e-6))
            })
        };
        if on.iter().any(holds) {
            on.retain(holds);
        }
    }
    // Before whose the sheets are is asked: the component decides only between two that both do.
    if on.iter().any(|x| x.off == HOLDS_MOST) {
        on.retain(|x| x.off == HOLDS_MOST);
    }
    on
}

/// How far apart, in mm, two sheets may lie from a pick and the pick still be on both: what the
/// sums that read it round by.
const AS_NEAR: f64 = 1e-6;

/// The one sheet of `on` the pick of feature `kind` is on: its own component's first, then one's within that, then any
/// other's, and of those the one it lies nearest to. Never a matter of the sheets' order: a pick as
/// near to two is refused, and the body asked for. `None` where `on` is empty.
fn one_sheet(st: &ModelState, kind: Option<&FeatureKind>, on: &[SheetFit]) -> Result<Option<usize>> {
    let nearest = on.iter().min_by(|a, b| a.whose.cmp(&b.whose).then(a.off.total_cmp(&b.off)));
    let Some(nearest) = nearest else { return Ok(None) };
    let as_near: Vec<&SheetFit> = on.iter().filter(|x| x.whose == nearest.whose && x.off <= nearest.off + AS_NEAR).collect();
    if as_near.len() < 2 {
        return Ok(Some(nearest.at));
    }
    let bodies: Vec<&str> = as_near.iter().filter_map(|x| st.surface_sheets.get(x.at)).map(|s| s.body.as_str()).collect();
    let (last, others) = bodies.split_last().ok_or_else(|| DocError::Invalid("sheet".into()))?;
    let others = others.join(", ");
    let how = match kind {
        // Their windows have no Body row: the face of the side that stays says which.
        Some(FeatureKind::SheetFold { .. }) => "pick the Fixed Face on the one to fold, or name it as `body`",
        Some(FeatureKind::SheetJog { .. }) => "pick the Stationary Side on the one to jog, or name it as `body`",
        _ => "pick one as its `body`",
    };
    Err(DocError::Invalid(format!("this fits {} sheet metal bodies, {others} and {last}: {how}", bodies.len())))
}

/// The sheet feature `kind` works on, the one way every such feature finds it (step 41 of
/// `docs/design/sheet-kinds.md`): the named body's, else the one sheet its pick is on (see
/// [`sheet_fits`] and [`one_sheet`]). `None` where the body is no sheet, or the pick is on none. A
/// feature saved `by_order` takes the sheet the build that saved it took (see
/// `Feature::sheet_by_order`).
fn sheet_of(doc: &Document, st: &ModelState, kind: &FeatureKind, names: &[String], owner: u64, by_order: bool) -> Result<Option<usize>> {
    if let Some(Some(n)) = kind.sheet_body() {
        return Ok(st.surface_sheets.iter().position(|s| &s.body == n));
    }
    if !by_order {
        let on = sheet_fits(doc, st, kind, names, owner);
        let fold = matches!(kind, FeatureKind::SheetFold { .. } | FeatureKind::SheetJog { .. });
        return one_sheet(st, Some(kind), &if fold { fold_sheets(doc, st, kind, owner, on) } else { on });
    }
    Ok(match kind {
        FeatureKind::SheetPerforate { .. } => st.surface_sheets.len().checked_sub(1),
        FeatureKind::SheetUnfold { refold, .. } => st.surface_sheets.iter().rposition(|s| s.unfolded == *refold),
        FeatureKind::SheetFold { .. } | FeatureKind::SheetJog { .. } => sheet_fits(doc, st, kind, names, owner).first().map(|x| x.at),
        _ => sheet_fits(doc, st, kind, names, owner).iter().min_by_key(|x| (x.inside, x.whose, x.at)).map(|x| x.at),
    })
}

/// [`sheet_of`] for feature `f`.
fn feature_sheet(doc: &Document, st: &ModelState, f: &Feature) -> Result<Option<usize>> {
    sheet_of(doc, st, &f.kind, &f.edge_names, f.component, f.sheet_by_order)
}

/// The sheet a feature on the edge at `p` works on: the named `body`'s, else the one sheet the
/// pick is on (see [`flange_fits`] and [`one_sheet`]). `None` where that is none, or not one.
pub(crate) fn edge_sheet(doc: &Document, st: &ModelState, body: &Option<crate::BodyName>, p: Vec3, owner: u64) -> Option<usize> {
    match body {
        Some(n) => st.surface_sheets.iter().position(|s| &s.body == n),
        None => one_sheet(st, None, &flange_fits(doc, st, None, p, owner)).ok().flatten(),
    }
}

/// The salt an edge flange on a sheet with a cut across a joint adds to its fingerprint (see
/// `edge_flange_on_cut_sheet`; a saved model's old fingerprint is the new one XOR this, and a
/// test of a saved design reads it).
#[doc(hidden)]
pub fn edge_flange_cut_salt() -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    std::hash::Hash::hash("edge-flange-edge-left-by-cut-across-joint", &mut h);
    std::hash::Hasher::finish(&h)
}

/// Whether `f` is an edge flange (a Flange on picked edges) and a sheet of the model as it stands
/// before it, `st`, holds a cut across a joint ([`crate::develop::Cut`]). Such a flange takes an
/// edge that cut left inside a panel (#25042), where a pick near that edge's end took the panel's
/// outline before, and an edge of the outline as long as the cut left it, where it took the whole
/// edge before. So its fingerprint is salted ([`edge_flange_cut_salt`]) and a saved one rebuilds once. Every edge flange on such a model is salted (over-salting only costs one
/// rebuild); one on a model without keeps the key it had.
pub(super) fn edge_flange_on_cut_sheet(f: &Feature, st: &ModelState) -> bool {
    matches!(&f.kind, FeatureKind::SheetFlange { edges, .. } if !edges.is_empty()) && st.surface_sheets.iter().any(|s| !s.sheet.cuts.is_empty())
}

/// The salt a `SheetUnfold` (unfold or refold) on a sheet with flat cuts adds to its fingerprint
/// (see `sheet_unfold_on_cut_sheet`; a saved model's old fingerprint is the new one XOR this, and
/// a test of a saved design reads it).
#[doc(hidden)]
pub fn refold_cut_salt() -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    std::hash::Hash::hash("refold-cut-near-bend-tangent-35449", &mut h);
    std::hash::Hasher::finish(&h)
}

/// Whether `f` is a `SheetUnfold` (unfold or refold) and a sheet of the model as it stands before
/// it, `st`, holds a flat cut ([`crate::develop::Cut`]). A refold on a cut sheet can now keep a
/// bend zone whose edge a cut corner nudged within planar-boolean vertex tolerance of its tangent
/// line (#35449), so its fingerprint is salted ([`refold_cut_salt`]) and a saved design rebuilds
/// once to recover the bend. Every `SheetUnfold` on a model whose sheet holds cuts is salted
/// (over-salting only costs one rebuild); one on a model without cuts keeps the key it had.
pub(super) fn sheet_unfold_on_cut_sheet(f: &Feature, st: &ModelState) -> bool {
    matches!(&f.kind, FeatureKind::SheetUnfold { .. }) && st.surface_sheets.iter().any(|s| !s.sheet.cuts.is_empty())
}

/// The salt for a fixed unfold whose picked plane contains competing connected anchors.
/// Other unfolds keep their fingerprints, including coplanar panels separated by rips.
pub(super) fn unfold_held_salt() -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    std::hash::Hash::hash("sheet-unfold-held-panel-42974", &mut h);
    std::hash::Hasher::finish(&h)
}

/// Whether this fixed unfold can change which panel stays in place. Resolve the sheet exactly
/// as evaluation does, then count only competing anchors in the picked panel's connected piece.
pub(super) fn sheet_unfold_has_competing_anchors(doc: &Document, f: &Feature, st: &ModelState) -> bool {
    if f.suppressed {
        return false;
    }
    let FeatureKind::SheetUnfold { refold: false, fixed: Some(p), .. } = &f.kind else { return false };
    let Some(sk) = feature_sheet(doc, st, f).ok().flatten().and_then(|i| st.surface_sheets.get(i)) else { return false };
    let Some(flat) = sk.flat_at(p.0) else { return false };
    let q = flat.inverse().point(p.0);
    sk.has_competing_flat_anchors(&flat, Vec2::new(q.x, q.y))
}

/// The stretches the `k`th edge `e` of an edge flange bends in, each `(from, to, height, angle,
/// flip)`: `from` and `to` fractions of the stretch of the edge the sheet still has, in order
/// along it. An edge with no segments is one stretch, the whole edge, at `height` and `angle` (its
/// own, else the feature's) to the feature's side `flip`. A split edge makes one stretch for each
/// run of its segments that share a height, an angle and a side (a segment's own, else the
/// edge's; a segment's `flip` replaces the feature's outright): the same bend carries on.
///
/// The runs keep this invariant: the first starts at the edge's start (0), the last ends at its
/// end (1), and each starts where the one before it ends, so they are sorted, contiguous and
/// non-overlapping, and every stretch the segments give is covered. `sheet.flange` accepts
/// segments that meet within [`crate::sheet::SEGMENT_JOIN_EPS`], and a junction it accepts is shut
/// here, on the numbers given, before anything is built: a stretch starts where the edge is
/// covered so far, and one narrower than that tolerance, or one ending behind the covered end, is
/// no bend of its own (its angle and height do not build) but goes to the run before it. A list
/// that does not tile the edge (a design file's: the command refuses it) is refused, naming the
/// segment, as is a segment's angle outside 0…180° or a height below `least` for its angle (the
/// least height the feature's bend takes); a list of such narrow stretches only is the whole edge.
///
/// With each run comes the relief its last segment asks for at the junction after the run (see
/// [`SegmentRun`]): read here, where the segment's index is known, so every refusal names the
/// segment the caller wrote. `rule` is the rule's relief width and depth, which a relief that
/// names none of its own takes.
fn segment_runs(
    k: usize,
    e: &crate::FlangeEdge,
    vals: &BTreeMap<String, Value>,
    (height, angle, flip): (f64, f64, bool),
    least: &dyn Fn(f64) -> f64,
    rule: (f64, f64),
) -> Result<Vec<SegmentRun>> {
    use crate::sheet::{SEGMENT_JOIN_EPS, WHOLE_EDGE};
    let (edge_height, edge_angle) = (height, angle);
    if e.segments.is_empty() {
        return Ok(vec![SegmentRun { span: (WHOLE_EDGE.0, WHOLE_EDGE.1, edge_height, edge_angle, flip), relief: None }]);
    }
    let mut runs: Vec<SegmentRun> = Vec::new();
    // The segment whose relief would relieve the junction at the far end of the last run, if any:
    // a junction the next stretch merges across has none, and says so.
    let mut pending: Option<usize> = None;
    // The end of the edge the runs made so far cover. A run starts here, never before it, so the
    // runs are sorted, contiguous and non-overlapping by construction.
    let mut covered = WHOLE_EDGE.0;
    // The `to` of the segment before, as stored: the segments must tile the edge, and a stored
    // list that does not is refused rather than built past the edge or with part of it bare.
    let mut prev_to = WHOLE_EDGE.0;
    for (j, seg) in e.segments.iter().enumerate() {
        if !(0.0..=1.0).contains(&seg.from) {
            return Err(DocError::Invalid(format!("edges[{k}].segments[{j}].from must be a fraction from 0 to 1")));
        }
        if !(0.0..=1.0).contains(&seg.to) {
            return Err(DocError::Invalid(format!("edges[{k}].segments[{j}].to must be a fraction from 0 to 1")));
        }
        if j == 0 && seg.from > SEGMENT_JOIN_EPS {
            return Err(DocError::Invalid(format!("edges[{k}].segments[0].from must be 0: the segments cover the whole edge")));
        }
        if j > 0 && (seg.from - prev_to).abs() > SEGMENT_JOIN_EPS {
            return Err(DocError::Invalid(format!(
                "edges[{k}].segments[{j}].from must equal the to of the segment before it (the segments must meet, with no gap or overlap)"
            )));
        }
        prev_to = seg.to;
        let height = match &seg.height {
            Some(x) => val(vals, x, Kind::Length)?,
            None => edge_height,
        };
        let angle = match &seg.angle {
            Some(x) => val(vals, x, Kind::Angle)?,
            None => edge_angle,
        };
        // A segment's own angle and height are checked here, where its index is known, so a
        // refusal names the segment the caller wrote.
        if !(angle > 1e-6 && angle <= std::f64::consts::PI - 1e-6) {
            return Err(DocError::Invalid(format!("edges[{k}].segments[{j}]: the flange angle must be between 0 and 180°")));
        }
        let at_least = least(angle);
        if !(height >= at_least - 1e-9) {
            return Err(DocError::Invalid(format!("edges[{k}].segments[{j}]: the flange height must be at least {at_least:.3} mm for this bend")));
        }
        // The relief this segment asks for at the junction after it.
        let asked = match &seg.relief {
            None => None,
            Some(r) => {
                let shape = sheet::JunctionShape::parse(&r.shape).ok_or_else(|| {
                    if r.shape.trim().eq_ignore_ascii_case("round") {
                        // A round is a closed hole: on its own it leaves material joining the two
                        // stretches out to the far edge, so the part still cannot fold.
                        DocError::Invalid(format!(
                            "edges[{k}].segments[{j}].relief.shape: a round relief is a closed hole and does not part the junction; use obround with a depth of half its width"
                        ))
                    } else {
                        DocError::Invalid(format!("edges[{k}].segments[{j}].relief.shape must be straight, rectangular, obround, tear or notch"))
                    }
                })?;
                let width = match &r.width {
                    Some(x) => val(vals, x, Kind::Length)?,
                    None => rule.0,
                };
                let depth = match &r.depth {
                    Some(x) => val(vals, x, Kind::Length)?,
                    None => rule.1,
                };
                if !(width >= sheet::MIN_BEND_RELIEF) {
                    return Err(DocError::Invalid(format!(
                        "edges[{k}].segments[{j}].relief.width {width:.3} mm is below {} mm",
                        sheet::MIN_BEND_RELIEF
                    )));
                }
                if !(depth >= 0.0) {
                    return Err(DocError::Invalid(format!("edges[{k}].segments[{j}].relief.depth must be at least 0")));
                }
                if j + 1 == e.segments.len() {
                    return Err(DocError::Invalid(format!(
                        "edges[{k}].segments[{j}].relief: the last segment of an edge has no junction after it (put the relief on the segment that ends at the junction)"
                    )));
                }
                Some((sheet::JunctionRelief { shape, width, depth }, j))
            }
        };
        let side = seg.flip.unwrap_or(flip);
        // A junction the command accepts is shut here, whether the two stretches match or not:
        // the stretch starts where the edge is covered, so no gap or overlap of the junction
        // tolerance reaches the sheet. The 1e-12 comparison below only says whether they are one
        // bend.
        let start = seg.from.max(covered);
        let start = if start <= covered + SEGMENT_JOIN_EPS { covered } else { start };
        if seg.to - start <= SEGMENT_JOIN_EPS {
            // No bend of its own: narrower than the junction tolerance, or ending behind the
            // covered end. The run before it takes it, its end moving on to the stretch's end but
            // never back, so the edge stays covered; one taken before any run is covered by the
            // run that follows, which starts at the edge's start. A stretch absorbed into the run
            // before it makes no junction of its own, and the run it joins now ends past the one
            // a relief was asked for: either way a relief there has nothing to cut.
            if let Some(p) = pending {
                return Err(junction_merged_error(k, p, j));
            }
            if asked.is_some() {
                return Err(junction_merged_error(k, j, j + 1));
            }
            covered = covered.max(seg.to);
            if let Some(last) = runs.last_mut() {
                last.span.1 = covered;
            }
            continue;
        }
        let same_bend =
            runs.last().is_some_and(|last| (last.span.2 - height).abs() < 1e-12 && (last.span.3 - angle).abs() < 1e-12 && last.span.4 == side);
        if same_bend {
            // The same bend carries on: the junction closes and the run takes the stretch's end.
            // A relief written on the stretch that ends there has no junction left to relieve.
            if let Some(p) = pending {
                return Err(junction_merged_error(k, p, j));
            }
            if let Some(last) = runs.last_mut() {
                last.span.1 = seg.to;
            }
        } else {
            // Another bend starts where the run before it ends; the first starts at the edge's
            // start however far the stretches taken before it have covered.
            let start = if runs.is_empty() { WHOLE_EDGE.0 } else { start };
            runs.push(SegmentRun { span: (start, seg.to, height, angle, side), relief: None });
        }
        // The run's far end is this segment's: its relief, if it has one, is the one that relieves
        // the junction there.
        pending = asked.map(|(_, j)| j);
        if let Some(last) = runs.last_mut() {
            last.relief = asked;
        }
        covered = seg.to;
    }
    if !runs.is_empty() && prev_to < WHOLE_EDGE.1 - SEGMENT_JOIN_EPS {
        // A stored list that stops short of the edge's end leaves part of the edge without a
        // flange: refused, as the command refuses it.
        let n = e.segments.len() - 1;
        return Err(DocError::Invalid(format!("edges[{k}].segments[{n}].to must be 1: the segments cover the whole edge")));
    }
    if runs.is_empty() {
        // A stored list of narrow stretches only (`sheet.flange` cannot write one): the edge
        // still builds whole, as the feature's own bend.
        runs.push(SegmentRun { span: (WHOLE_EDGE.0, WHOLE_EDGE.1, edge_height, edge_angle, flip), relief: None });
    }
    // A last `to` within the junction tolerance of the edge's end is its end.
    if let Some(last) = runs.last_mut()
        && (last.span.1 - WHOLE_EDGE.1).abs() <= SEGMENT_JOIN_EPS
    {
        last.span.1 = WHOLE_EDGE.1;
    }
    Ok(runs)
}

/// One stretch an edge flange bends (see [`segment_runs`]): its span, `(from, to, height, angle,
/// flip)` as `SurfaceSheet::flanges_on` takes it, and the relief its last segment asks for at the
/// junction after it, with that segment's index.
#[derive(PartialEq)]
struct SegmentRun {
    span: (f64, f64, f64, f64, bool),
    relief: Option<(sheet::JunctionRelief, usize)>,
}

/// What a feature says whose picks number `j` and `k` (from 0), at the points beside them, are one
/// edge of the sheet but ask for two different bends there: `how` they differ, `what` one edge
/// takes one of, and what else to do than pick it once.
fn picked_twice([how, what, or]: [&str; 3], (j, p): (usize, Vec3), (k, q): (usize, Vec3)) -> String {
    format!(
        "edges {} and {}, picked at ({:.3}, {:.3}, {:.3}) and ({:.3}, {:.3}, {:.3}), are one edge of the sheet, {how}: one edge takes one {what}, so pick it once{or}",
        j + 1,
        k + 1,
        p.x,
        p.y,
        p.z,
        q.x,
        q.y,
        q.z
    )
}

/// Builds the sheet of a flange or hem, `twice` what it says of an edge its picks ask two
/// different bends of (see [`picked_twice`]). The two lie over each other. Where that makes no
/// solid, this is the reason, not the sewing's. Where it does (two flanges at different angles, as
/// saved designs may hold), the part is built as before, with a warning.
fn build_picked(front: SheetFront<'_>, st: &mut ModelState, twice: Option<String>, warning: &mut Option<String>) -> Result<()> {
    let Some(twice) = twice else { return front.build(st) };
    match front.build(st) {
        Ok(()) => {
            append_warning(warning, twice);
            Ok(())
        }
        // A build that was stopped, or broke inside the kernel, says nothing of the part.
        Err(e @ DocError::Kernel(kernel::KernelError::Stopped(_) | kernel::KernelError::Internal(_))) => Err(e),
        Err(_) => Err(DocError::Invalid(twice)),
    }
}

/// The separate pieces a body is in. Only a body of several shells can be in more than one.
fn lump_count(b: &Body) -> usize {
    if b.shell_count() > 1 { b.lumps().map_or(1, |l| l.len()) } else { 1 }
}

/// What a flange says when it leaves its body in more pieces than the `had` it found: the bend
/// reliefs of two set-back flanges cross at a corner and cut it off the base (#44787). Names the
/// smallest piece's place.
fn loose_pieces_note(mb: &ModelBody, had: usize) -> Option<String> {
    let have = lump_count(&mb.body);
    if have <= had {
        return None;
    }
    let mut boxes: Vec<_> = mb.body.lumps().ok()?.iter().filter_map(|b| b.exact_bounds().ok()).collect();
    boxes.sort_by(|a, b| a.size().len().total_cmp(&b.size().len()));
    let at = boxes.first()?.center();
    Some(format!(
        "`{}` is left in {have} pieces, one of them loose near ({:.3}, {:.3}, {:.3}), cut off by a bend relief (where the reliefs \
         of two flanges cross, they take a corner off the base); change a set-back or the relief depth",
        mb.name, at.x, at.y, at.z
    ))
}

/// In place of the kernel's words where a set-back flange would leave the part touching itself along
/// an edge only: two bend reliefs that just meet at a corner (#44787).
fn reliefs_meet(e: DocError) -> DocError {
    match e {
        DocError::Kernel(kernel::KernelError::Invalid(m)) if m == "sew: bodies touch only along an edge" => DocError::Invalid(
            "the part would hold on by an edge only: the bend reliefs of two set-back flanges meet at a point at a corner of \
             the base; change a set-back or the relief depth"
                .into(),
        ),
        e => e,
    }
}

/// Why a relief has no junction after the segment that asks for one: the two stretches are one
/// bend, so the build closes the junction and there is nothing to relieve.
fn junction_merged_error(k: usize, p: usize, j: usize) -> DocError {
    DocError::Invalid(format!(
        "edges[{k}].segments[{p}].relief: segments {} and {} are one bend (same angle, height and side), so there is no junction after segment {}",
        p + 1,
        j + 1,
        p + 1
    ))
}

/// Why a feature found no sheet made from surfaces to work on: the named body is no sheet metal
/// body, or there is none.
fn no_sheet(body: &Option<crate::BodyName>) -> DocError {
    match body {
        Some(n) => DocError::Invalid(crate::sheet::not_sheet_metal(n.as_ref())),
        None => DocError::Invalid("there is no sheet metal body".into()),
    }
}

/// Why a feature on a sheet's edge found no sheet made from surfaces to work on: as
/// [`no_sheet`] where it names a body or there is no sheet, else no sheet holds a free edge at
/// its pick.
fn no_free_edge(doc: &Document, st: &ModelState, body: &Option<crate::BodyName>, pick: Option<Vec3>, owner: u64) -> DocError {
    if body.is_some() || st.surface_sheets.is_empty() {
        return no_sheet(body);
    }
    match pick {
        Some(p) => {
            let ours = |sheet: &&crate::SurfaceSheet| whose(doc, st, sheet, owner) < 2;
            if let Some(why) = st.surface_sheets.iter().filter(ours).find_map(|sheet| in_a_corner(sheet, p)) {
                return why;
            }
            // An edge of a body kept as it was saved may be none of the sheet's.
            let on = |sheet: &&crate::SurfaceSheet| {
                st.body(&sheet.body).is_some_and(|mb| mb.body.classify_point(p).is_ok_and(|class| class != kernel::PointClass::Outside))
            };
            if let Some(kept) = st.surface_sheets.iter().filter(ours).filter(on).find(|s| s.kept_as_saved.is_some()) {
                return DocError::Invalid(kept.kept_refusal());
            }
            // A generic join can leave a separate solid in the sheet's body. Its edges are
            // real body edges, but are not edges of any sheet panel.
            let disconnected = st.surface_sheets.iter().any(|sheet| {
                ours(&sheet)
                    && sheet.altered_by.is_some()
                    && st.body(&sheet.body).is_some_and(|mb| {
                        mb.body.lumps().is_ok_and(|pieces| pieces.len() > 1)
                            && mb.body.classify_point(p).is_ok_and(|class| class != kernel::PointClass::Outside)
                    })
            });
            let hint = if disconnected {
                "the body includes a joined piece that is not connected to the sheet: pick a free edge on the sheet"
            } else {
                "pick one on the sheet"
            };
            DocError::Invalid(format!("no free edge of the sheet lies at ({:.3}, {:.3}, {:.3}): {hint}", p.x, p.y, p.z))
        }
        None => DocError::Invalid("pick a free edge of the sheet".into()),
    }
}

fn relative_transform(doc: &Document, from: u64, to: u64) -> Option<crate::Mat> {
    if from == to {
        return Some(crate::IDENTITY);
    }
    let m_from = doc.component_transform(from);
    let m_to = doc.component_transform(to);
    let inv_to = crate::mat_inverse(&m_to)?;
    Some(crate::mat_mul(&inv_to, &m_from))
}

/// The line that a fold or a jog, `kind`, made in component `owner` bends its sheet along: its two
/// ends, and the component whose frame they are in. `None` where it follows a sketch line that is
/// gone, or is no line any more.
fn fold_line(doc: &Document, st: &ModelState, kind: &FeatureKind, owner: u64) -> Option<(Vec3, Vec3, u64)> {
    let (FeatureKind::SheetFold { sketch, curve, a, b, .. } | FeatureKind::SheetJog { sketch, curve, a, b, .. }) = kind else { return None };
    let (Some(sk), Some(c)) = (sketch, curve) else { return Some((a.0, b.0, owner)) };
    let ss = st.sketch(sk.0)?;
    let ci = ss.sketch.curve_index(c)?;
    let comp = doc.feature(sk.0).map(|f| f.component).unwrap_or(owner);
    match ss.sketch.segs(ci).as_slice() {
        [Seg2::Line { a, b }] => Some((ss.plane.to_world(*a), ss.plane.to_world(*b), comp)),
        _ => None,
    }
}

/// The ends of a [`fold_line`] in the frame of sheet `s`'s component.
fn fold_line_on(doc: &Document, st: &ModelState, (a, b, comp): (Vec3, Vec3, u64), s: &crate::SurfaceSheet) -> (Vec3, Vec3) {
    let on = st.body(&s.body).map(|b| doc.model_body_component(b)).unwrap_or(comp);
    let m = relative_transform(doc, comp, on).unwrap_or(crate::IDENTITY);
    (apply_point(&m, a), apply_point(&m, b))
}

/// The sheet a fold or a jog, `kind`, works on (see [`sheet_of`]), and its line's ends in the
/// frame of that sheet's component.
fn surface_fold_sheet(doc: &Document, st: &ModelState, kind: &FeatureKind, owner: u64, by_order: bool) -> Result<Option<(usize, Vec3, Vec3)>> {
    let Some(i) = sheet_of(doc, st, kind, &[], owner, by_order)? else { return Ok(None) };
    let (Some(line), Some(s)) = (fold_line(doc, st, kind, owner), st.surface_sheets.get(i)) else { return Ok(None) };
    let (a, b) = fold_line_on(doc, st, line, s);
    Ok(Some((i, a, b)))
}

/// Why a fold found no sheet made from surfaces to work on: its sketch line is gone or no line, the
/// named body is no sheet, there is none, or the line lies on no flat face of one.
fn no_fold_sheet(st: &ModelState, sketch: &Option<crate::SketchId>, curve: &Option<String>, body: &Option<crate::BodyName>) -> DocError {
    if let (Some(sk), Some(c)) = (sketch, curve) {
        let Some(ss) = st.sketch(sk.0) else { return DocError::Unknown(format!("sketch {sk}")) };
        let Some(ci) = ss.sketch.curve_index(c) else { return DocError::Unknown(format!("curve `{c}`")) };
        if !matches!(ss.sketch.segs(ci).as_slice(), [Seg2::Line { .. }]) {
            return DocError::Invalid("the fold line must be a sketch line".into());
        }
    }
    match body {
        None if !st.surface_sheets.is_empty() => DocError::Invalid("the fold line must lie on a flat face of the sheet".into()),
        _ => no_sheet(body),
    }
}

/// An edge flange as its feature found it, for a Pattern or Mirror to copy (#31935): the body its
/// sheet is, the component that body is in, and each of its edges in the body's coordinates.
pub(super) struct FlangeSource {
    body: String,
    component: u64,
    edges: Vec<FlangeSourceEdge>,
}

/// One edge of a [`FlangeSource`]: the point of it picked, the way it runs, and its start and end.
struct FlangeSourceEdge {
    pick: Vec3,
    way: Vec3,
    ends: [FlangeSourceEnd; 2],
}

/// An end of a [`FlangeSourceEdge`]: where it is, the set-back and the extension the flange has
/// there, and how far in from it the flange ends (its set-back, past any bend at that end).
#[derive(Clone, Copy)]
struct FlangeSourceEnd {
    at: Vec3,
    setback: f64,
    extension: f64,
    inside: f64,
}

/// Where edge flange `src` found its edges on `before`, the model as it was before it: on the
/// sheet's own straight edges, wherever an earlier edit has moved them since they were picked.
pub(super) fn flange_source(doc: &Document, vals: &BTreeMap<String, Value>, before: &ModelState, src: &Feature) -> Result<FlangeSource> {
    let FeatureKind::SheetFlange { edges, start_setback, end_setback, start_extension, end_extension, setback_from, .. } = &src.kind else {
        return Err(DocError::Invalid(format!("{} is not an edge flange", src.name)));
    };
    let sheet = feature_sheet(doc, before, src)?
        .and_then(|i| before.surface_sheets.get(i))
        .ok_or_else(|| DocError::Invalid(format!("{} has no sheet to copy a flange on", src.name)))?;
    let ends = flange_ends(vals, [start_setback, end_setback], [start_extension, end_extension])?;
    let (picked, gaps): (Vec<_>, Vec<_>) = edges
        .iter()
        .enumerate()
        .map(|(k, e)| {
            let from = setback_from.get(k).copied().unwrap_or_default();
            flange_edge_pick(before, sheet, src.edge_names.get(k), e.point.0, from).map(|pick| (pick.edge, pick.gaps))
        })
        .collect::<Result<Vec<_>>>()?
        .into_iter()
        .unzip();
    let found = edges
        .iter()
        .zip(&picked)
        .zip(gaps)
        .map(|((e, edge), gaps)| {
            let (pick, way) = sheet.free_edge_run(edge, e.point.0)?;
            let own = ends.at(edge, &picked).measured_from_outside(gaps);
            let [start, end] = sheet.free_edge_ends(edge)?;
            let end_of =
                |(at, bent_back): (Vec3, f64), setback: f64, extension: f64| FlangeSourceEnd { at, setback, extension, inside: setback + bent_back };
            Ok(FlangeSourceEdge { pick, way, ends: [end_of(start, own.setback.0, own.extension.0), end_of(end, own.setback.1, own.extension.1)] })
        })
        .collect::<Result<_>>()?;
    let component = before.body(&sheet.body).map_or(src.component, |b| doc.model_body_component(b));
    Ok(FlangeSource { body: sheet.body.clone(), component, edges: found })
}

/// An edge flange's set-backs and extensions, each its start's and its end's.
fn flange_ends(
    vals: &BTreeMap<String, Value>,
    setbacks: [&Option<crate::Expr>; 2],
    extensions: [&Option<crate::Expr>; 2],
) -> Result<crate::sheet_surface_features::FlangeEnds> {
    let length = |e: &Option<crate::Expr>| match e {
        Some(e) => val(vals, e, Kind::Length),
        None => Ok(0.0),
    };
    let [start, end] = setbacks;
    let [start_on, end_on] = extensions;
    Ok(crate::sheet_surface_features::FlangeEnds { setback: (length(start)?, length(end)?), extension: (length(start_on)?, length(end_on)?) })
}

/// Where the set-backs of edge `k` of the edge flange `f` are measured from.
fn setback_from(f: &Feature, k: usize) -> [crate::SetbackFrom; 2] {
    match &f.kind {
        FeatureKind::SheetFlange { setback_from, .. } => setback_from.get(k).copied().unwrap_or_default(),
        _ => Default::default(),
    }
}

/// The set-back of a flange that ends square at the very end of its edge: more than none, which
/// would let its side follow the outline beside the edge.
const AT_EDGE_END: f64 = f64::MIN_POSITIVE;

/// Two ends of a flange this close, in mm, are one: a copy placed by a turn or a mirror is off by
/// its rounding.
const SAME_END: f64 = 1e-7;

/// How the copy of flange `src` that `m` makes ends on `edges`, its edges on the sheet of body
/// `name`, those that `turned` running the other way than the copied ones: each end where the copy
/// of the flange has it, however much shorter or longer than the copied edge the edge there is
/// (#43327). A flange without a set-back runs to the end of its edge. The segments of `edges` are
/// moved along with their flange. Where the edge doesn't reach a flange's end, the copy stops at
/// the edge's end; that, and an edge that ends elsewhere than the copied one, is said in `warning`.
#[allow(clippy::too_many_arguments)]
fn copied_ends(
    st: &ModelState,
    name: &str,
    src: &Feature,
    source: &FlangeSource,
    m: &crate::Mat,
    turned: &[bool],
    edges: &mut [crate::FlangeEdge],
    warning: &mut Option<String>,
) -> Result<Vec<crate::sheet_surface_features::FlangeEnds>> {
    use solidcraft_kernel::affine::distance_along;
    let mut sheet = st.surface_sheets.iter().find(|s| s.body == name).cloned().ok_or_else(|| DocError::reselect(name))?;
    // The edges are read as the flange itself reads them (see `sheet_eval`).
    for edge in edges.iter() {
        sheet.take_cuts_into_panel_at(edge.point.0);
    }
    let mut out = Vec::with_capacity(edges.len());
    for (k, ((edge, from), turned)) in edges.iter_mut().zip(&source.edges).zip(turned).enumerate() {
        let free = flange_edge_pick(st, &sheet, None, edge.point.0, setback_from(src, k))?.edge;
        let [(start, start_back), (end, end_back)] = sheet.free_edge_ends(&free)?;
        let length = start.dist(end);
        let along = |p: Vec3| distance_along(start.into(), (end - start).into(), apply_point(m, p).into()) / length;
        let [a, b] = from.ends;
        let (first, last) = if *turned { (b, a) } else { (a, b) };
        // How far inside the edge's start and its end the copied edge has its own.
        let (before, after) = (along(first.at), length - along(last.at));
        // How long the copied edge is along this one, which may lean against it, and the part of its
        // own length that is: what the flange stays inside its edge shortens with it.
        let whole = a.at.dist(b.at);
        let here = length - before - after;
        let copied = if (here - whole).abs() > SAME_END { here } else { whole };
        let shorter = copied / whole;
        let [(s0, e0), (s1, e1)] = [(first, before, start_back, start), (last, after, end_back, end)].map(|(had, gap, bent_back, at)| {
            let setback = gap + had.inside * shorter - bent_back;
            let (setback, off) = if had.setback <= 0.0 {
                // A corner closed against a bend is the bend's, not the edge's end.
                (0.0, if bent_back > 0.0 || had.inside > 0.0 { 0.0 } else { gap })
            } else if (setback - had.setback).abs() <= SAME_END {
                (had.setback, 0.0)
            } else if setback <= SAME_END {
                (AT_EDGE_END, setback)
            } else {
                (setback, 0.0)
            };
            if off.abs() > SAME_END {
                let beside = if off < 0.0 { "short of" } else { "past" };
                let at = format!("({:.3}, {:.3}, {:.3}), {:.3} mm {beside}", at.x, at.y, at.z, off.abs());
                // Without a set-back the flange follows a rounded corner on past the straight edge.
                let note = if had.setback > 0.0 {
                    format!("a copy of {} stops at the end of its edge at {at} where the flange it copies ends", src.name)
                } else {
                    format!("the edge a copy of {} is on ends at {at} the end of the copied edge", src.name)
                };
                append_warning(warning, note);
            }
            (setback, had.extension)
        });
        out.push(crate::sheet_surface_features::FlangeEnds { setback: (s0, s1), extension: (e0, e1) });
        if before.abs() <= SAME_END && after.abs() <= SAME_END {
            continue;
        }
        let junctions = edge.segments.len().saturating_sub(1);
        for (j, segment) in edge.segments.iter_mut().enumerate() {
            let place = |at: f64| (before + at * copied) / length;
            if j > 0 {
                segment.from = place(segment.from);
            }
            if j < junctions {
                segment.to = place(segment.to);
                if !(segment.to > 0.0 && segment.to < 1.0) {
                    return Err(DocError::Invalid(format!(
                        "a segment of {} ends past the end of the edge its copy is on: that edge is too short for the segments",
                        src.name
                    )));
                }
            }
        }
    }
    Ok(out)
}

/// Where a copy of an edge flange lands: the sheet's body, the component it is in, the motion of
/// the source's edges onto it, and which of its edges run the other way than the source's copied.
struct FlangeLanding {
    body: String,
    component: u64,
    m: crate::Mat,
    turned: Vec<bool>,
}

/// A corner choice of a copied flange: the choice, which of the flange's bends (in the order it
/// makes them) is on it, whether that bend's flange is the covering one, and the way along that
/// bend to the corner, at the copy.
struct CopiedCorner {
    choice: crate::CornerJoinParams,
    bend: usize,
    covers: bool,
    way: Vec3,
}

/// Build edge flange `src` again on the copy of its edges `transform` (in component `own`'s
/// coordinates) makes, for the Pattern or Mirror `f` (#31935). The copy keeps the flange's height,
/// angle, radius, position and reliefs, and ends where the copy puts it, as its segments do (see
/// [`copied_ends`]); its profile sketch is read where the copy puts it, and each corner choice goes to the corner the copy makes at the same end.
#[allow(clippy::too_many_arguments)]
pub(super) fn replay_sheet_flange(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    f: &Feature,
    src: &Feature,
    source: &FlangeSource,
    own: u64,
    transform: &crate::Mat,
    st: &mut ModelState,
    warning: &mut Option<String>,
) -> Result<()> {
    use solidcraft_kernel::affine;
    let mut copy = src.clone();
    copy.id = f.id;
    // The saved names are the source's edges', not the copies'.
    copy.edge_names.clear();
    let to_own = relative_transform(doc, source.component, own).unwrap_or(crate::IDENTITY);
    let moved = crate::mat_mul(transform, &to_own);
    let FeatureKind::SheetFlange { edges, height, angle, flip, body, profile, corners, .. } = &mut copy.kind else {
        return Ok(());
    };
    // The sheet with a free edge at every copied pick, the source's own first; and whether each
    // of those edges runs the other way than the copy of the source's does. An edge runs with the
    // sheet's material on one side of it, so a copy onto the opposite edge of a panel, or a
    // mirrored one, starts where the source ends.
    let landing = |sheet: &crate::SurfaceSheet| -> Result<Option<FlangeLanding>> {
        let target = st.body(&sheet.body).map_or(own, |b| doc.model_body_component(b));
        let m = crate::mat_mul(&relative_transform(doc, own, target).unwrap_or(crate::IDENTITY), &moved);
        let mut turned = Vec::with_capacity(source.edges.len());
        for (k, edge) in source.edges.iter().enumerate() {
            // A pick on a bend's line is refused there: no free edge either.
            let pick = apply_point(&m, edge.pick);
            let Ok(FlangePick { edge: free, .. }) = flange_edge_pick(st, sheet, None, pick, setback_from(src, k)) else { return Ok(None) };
            let (_, way) = sheet.free_edge_run(&free, pick)?;
            turned.push(affine::distance_along([0.0; 3], crate::apply_vector(&m, edge.way).into(), way.into()) < 0.0);
        }
        Ok(Some(FlangeLanding { body: sheet.body.clone(), component: target, m, turned }))
    };
    let (first, others): (Vec<_>, Vec<_>) =
        st.surface_sheets.iter().filter(|s| body.as_ref().is_none_or(|name| name.0 == s.body)).partition(|s| s.body == source.body);
    let mut landed = None;
    for sheet in first.into_iter().chain(others) {
        landed = landing(sheet)?;
        if landed.is_some() {
            break;
        }
    }
    let Some(FlangeLanding { body: name, component: target, m, turned }) = landed else {
        return Err(DocError::Invalid("the copied flange must land on a free sheet edge; change the mirror plane or pattern spacing".into()));
    };
    // How many bends each edge makes, for the corner choices: one, or one for each run of segments.
    let bends_of = if corners.is_empty() {
        Vec::new()
    } else {
        // Each edge's own height and angle, else the feature's, as `sheet_eval` builds its runs.
        let sk = st.surface_sheets.iter().find(|s| s.body == name).ok_or_else(|| DocError::reselect(&name))?;
        let rv = doc.rule_values_at(vals, &doc.sheet_rule(Some(&sk.rule)), Some(sk.thickness))?;
        let mut bends = Vec::with_capacity(edges.len());
        for (k, e) in edges.iter().enumerate() {
            let h = val(vals, e.height.as_ref().unwrap_or(height), Kind::Length)?;
            let a = val(vals, e.angle.as_ref().unwrap_or(angle), Kind::Angle)?;
            bends.push(segment_runs(k, e, vals, (h, a, *flip), &|_| 0.0, (rv.relief_width, rv.relief_depth))?.len());
        }
        bends
    };
    let copied_corners = copied_corners(st, src, source, corners, &bends_of, &turned, &m)?;
    corners.clear();
    for ((edge, from), turned) in edges.iter_mut().zip(&source.edges).zip(&turned) {
        edge.point.0 = apply_point(&m, from.pick);
        if *turned {
            edge.segments.reverse();
            for segment in &mut edge.segments {
                (segment.from, segment.to) = (1.0 - segment.to, 1.0 - segment.from);
            }
            // A relief is written on the segment before its junction: turned, that is the other
            // one of the two that meet there.
            let reliefs: Vec<_> = edge.segments.iter_mut().map(|segment| segment.relief.take()).collect();
            for (segment, relief) in edge.segments.iter_mut().zip(reliefs.into_iter().skip(1)) {
                segment.relief = relief;
            }
        }
    }
    // A flange from a profile sketch ends where its profile does.
    let ends = match profile {
        Some(_) => None,
        None => Some(copied_ends(st, &name, src, source, &m, &turned, edges, warning)?),
    };
    *body = Some(crate::BodyName(name.clone()));
    // The profile sketch as the copy has it, for this build only: the design's stays where it is.
    let sketches = st.sketches.clone();
    if let Some(profile) = profile {
        let sketch = st.sketches.iter_mut().find(|s| s.feature == profile.0).ok_or_else(|| DocError::Unknown(format!("sketch {profile}")))?;
        let plane = crate::map_plane(&m, &sketch.plane).ok_or_else(|| DocError::Invalid("the copied flange's profile has no plane".into()))?;
        Arc::make_mut(sketch).plane = plane;
    }
    copy.component = target;
    let had = st.surface_sheets.iter().find(|s| s.body == name).map_or(0, |s| s.sheet.joints.len());
    let built = sheet_eval_ending(doc, vals, &copy, ends.as_deref(), st, warning);
    st.sketches = sketches;
    built?;
    if copied_corners.is_empty() {
        return Ok(());
    }
    let i = st.surface_sheets.iter().position(|s| s.body == name).ok_or_else(|| DocError::reselect(&name))?;
    let made = st.surface_sheets.get(i).cloned().ok_or_else(|| DocError::reselect(&name))?;
    // This copy's bends, past the ones the sheet had.
    let bends: Vec<usize> = made.feature_bends(f.id).into_iter().filter(|joint| *joint >= had).collect();
    let mut sheet = made.clone();
    for corner in copied_corners {
        let open = || {
            DocError::Invalid(format!(
                "the copy of {} meets no flange at a corner {} closes: add the flange there first, or clear that corner choice",
                src.name, src.name
            ))
        };
        let bend = bends.get(corner.bend).copied().ok_or_else(open)?;
        let other = made.bend_at_corner(bend, corner.way)?.ok_or_else(open)?;
        let (covering, covered) = if corner.covers { (bend, other) } else { (other, bend) };
        let choice = &corner.choice;
        choice.apply(&mut sheet, |edge| Ok(if *edge == choice.covering { covering } else { covered }), |expr| val(vals, expr, Kind::Length))?;
    }
    st.surface_sheets.set(i, sheet);
    rebuild_surface_sheet(st, i)
}

/// The corner choices `corners` of edge flange `src`, as a copy of it placed by `m` makes them. The
/// flange's bends are `bends_of` for each of its edges, in order; the copy makes those of an edge
/// that `turned` the other way round.
fn copied_corners(
    st: &ModelState,
    src: &Feature,
    source: &FlangeSource,
    corners: &[crate::CornerJoinParams],
    bends_of: &[usize],
    turned: &[bool],
    m: &crate::Mat,
) -> Result<Vec<CopiedCorner>> {
    if corners.is_empty() {
        return Ok(Vec::new());
    }
    let sheet = st.surface_sheets.iter().find(|s| s.body == source.body).ok_or_else(|| DocError::reselect(&source.body))?;
    let built = st.body(&source.body).ok_or_else(|| DocError::reselect(&source.body))?;
    let own = sheet.feature_bends(src.id);
    // The place each of the source's bends has among the copy's.
    let mut places = Vec::with_capacity(own.len());
    for (&n, &turned) in bends_of.iter().zip(turned) {
        let start = places.len();
        places.extend((0..n).map(|r| start + if turned { n - 1 - r } else { r }));
    }
    corners
        .iter()
        .map(|choice| {
            let [covering, covered] = choice.joint_pair(|edge| sheet.bend_joint_for_edge_name(edge, built))?;
            let place = |joint: usize| own.iter().position(|j| *j == joint).and_then(|k| places.get(k).copied());
            let (bend, covers, way) = match (place(covering), place(covered)) {
                (Some(bend), _) => (bend, true, sheet.way_to_corner(covering, covered)?),
                (None, Some(bend)) => (bend, false, sheet.way_to_corner(covered, covering)?),
                (None, None) => return Err(DocError::Invalid("a flange corner choice must include one of this feature's bends".into())),
            };
            Ok(CopiedCorner { choice: choice.clone(), bend, covers, way: crate::apply_vector(m, way) })
        })
        .collect()
}

/// Replay a sheet-metal [`FeatureKind::SheetFold`] for each copy transform of a Pattern or Mirror
/// in pattern order (#25429). Each copy keeps the fold's angle, radius, bend position, flip, and
/// the side that stays (mirrored under a mirror, unchanged under a translation or rotation).
#[allow(clippy::too_many_arguments)]
pub(super) fn replay_sheet_fold(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    f: &Feature,
    src: &Feature,
    own: u64,
    mats: &[crate::Mat],
    st: &mut ModelState,
    sources: Option<&SourceStates>,
) -> Result<()> {
    let FeatureKind::SheetFold { angle, radius, position, flip, fixed, stays, side_as_before, body, .. } = &src.kind else {
        return Ok(());
    };
    let ang = val(vals, angle, Kind::Angle)?;
    let run = match st.fold_runs.get(&src.id).cloned() {
        Some(run) => run,
        None => {
            // Opened from a saved model cache whose states omit `fold_runs`: recover the fold's
            // resolved line and orientation markers from the pre-fold state in `sources`.
            let before = sources.and_then(|s| s.get(&src.id)).map(Arc::as_ref).unwrap_or(st);
            let Some((i, a0, b0)) = surface_fold_sheet(doc, before, &src.kind, src.component, src.sheet_by_order)? else {
                return Err(DocError::Invalid(format!("{} has not folded a sheet to copy", src.name)));
            };
            let sk = before.surface_sheets.get(i).ok_or_else(|| DocError::Invalid("sheet".into()))?;
            let rr0 = match radius {
                Some(e) => val(vals, e, Kind::Length)?,
                None => doc.rule_values_at(vals, &doc.sheet_rule(Some(&sk.rule)), Some(sk.thickness))?.bend_radius,
            };
            let resolved_stays = match stays {
                Some(side) => *side,
                None => {
                    let sheet_comp = before.body(&sk.body).map(|b| doc.model_body_component(b)).unwrap_or(src.component);
                    let m = relative_transform(doc, src.component, sheet_comp).unwrap_or(crate::IDENTITY);
                    let fixed_sheet = fixed.map(|p| apply_point(&m, p.0));
                    sk.fold_side(a0, b0, ang, rr0, position, *flip, fixed_sheet, *side_as_before)?
                }
            };
            let markers = sk.fold_markers(a0, b0, ang, rr0, *flip, resolved_stays)?;
            crate::eval::FoldRun { body: sk.body.clone(), a: a0, b: b0, radius: rr0, markers }
        }
    };
    let src_comp = st.body(&run.body).map(|b| doc.model_body_component(b)).unwrap_or(src.component);
    let to_own = relative_transform(doc, src_comp, own).unwrap_or(crate::IDENTITY);
    let mut touched: Vec<usize> = Vec::new();
    for m in mats {
        let m_in_own = crate::mat_mul(m, &to_own);
        let sheet_order: Vec<usize> = if let Some(name) = body {
            match st.surface_sheets.iter().position(|s| &s.body == name) {
                Some(i) => vec![i],
                None => return Err(no_sheet(body)),
            }
        } else {
            let mut order = Vec::with_capacity(st.surface_sheets.len());
            if let Some(first) = st.surface_sheets.iter().position(|s| s.body == run.body) {
                order.push(first);
            }
            for i in 0..st.surface_sheets.len() {
                if !order.contains(&i) {
                    order.push(i);
                }
            }
            order
        };
        let picked = sheet_order.iter().copied().find_map(|i| {
            let s = st.surface_sheets.get(i)?;
            let target_comp = st.body(&s.body).map(|b| doc.model_body_component(b)).unwrap_or(own);
            let from_own = relative_transform(doc, own, target_comp).unwrap_or(crate::IDENTITY);
            let mc = crate::mat_mul(&from_own, &m_in_own);
            let (a1, b1) = (apply_point(&mc, run.a), apply_point(&mc, run.b));
            s.fold_panel_at(a1, b1).map(|_| (i, mc, a1, b1))
        });
        let Some((i, mc, a1, b1)) = picked else {
            return Err(DocError::Invalid("the fold line must lie on a flat face of the sheet".into()));
        };
        if st.surface_sheets.get(i).is_none_or(|sk| sk.unfolded) {
            return Err(DocError::Invalid("refold the sheet before folding it".into()));
        }
        let markers1 = [apply_point(&mc, run.markers[0]), apply_point(&mc, run.markers[1]), apply_point(&mc, run.markers[2])];
        if let Some(sk) = st.surface_sheets.get_mut(i) {
            let before = sk.clone();
            let n0 = sk.sheet.panels.len();
            sk.add_copied_fold(a1, b1, ang, run.radius, position, markers1)?;
            tag_panels(sk, Some(&before), n0, f.id, PanelsBy::Fold([a1, b1]));
        }
        if !touched.contains(&i) {
            touched.push(i);
        }
    }
    for i in touched {
        rebuild_surface_sheet(st, i)?;
    }
    Ok(())
}

impl Document {
    /// The rule of the sheet an edge flange on `edges` would stand on, found as its build finds
    /// the sheet: the named `body`, else the sheet with a free edge at the first pick, in
    /// `component`. `None` where the build finds no sheet either (it says why).
    pub fn flange_sheet_rule(&self, st: &ModelState, body: Option<&str>, edges: &[crate::FlangeEdge], component: u64) -> Option<String> {
        let body = body.map(|b| crate::BodyName(b.to_owned()));
        let at = edge_sheet(self, st, &body, edges.first()?.point.0, component)?;
        st.surface_sheets.get(at).map(|sheet| sheet.rule.clone())
    }

    /// The body of the sheet the edge flange `f` stands on in `st`, found as its build finds it.
    /// `None` where the build finds no sheet.
    pub fn flange_sheet_body(&self, st: &ModelState, f: &Feature) -> Option<String> {
        if !matches!(&f.kind, FeatureKind::SheetFlange { .. }) {
            return None;
        }
        let at = feature_sheet(self, st, f).ok().flatten()?;
        st.surface_sheets.get(at).map(|sheet| sheet.body.clone())
    }

    /// The gap Recognize reads from body `mb` for a rule `rule` made from it (#24293): the widest
    /// gap its flanges stand apart at their closed corners that cuts none of them back, where that
    /// is less than the rule's own (see [`crate::recognized_gap`]).
    pub fn recognized_gap(
        &self,
        vals: &BTreeMap<String, Value>,
        rule: &sheet::SheetRule,
        mb: &ModelBody,
        face: Option<Vec3>,
        skip: &[Vec3],
    ) -> Option<f64> {
        let values = convert_rule(&self.rule_values_at(vals, rule, None).ok()?);
        crate::recognized_gap(mb, face, skip, values, &crate::IDENTITY).filter(|own| *own < values.gap)
    }

    /// The side a fold keeps put (see [`crate::FoldSide`]), decided as the fold is made, on the
    /// sheet as `st` has it before the fold: by its `fixed` point, else as the sheet joins on
    /// either side ([`crate::SurfaceSheet::fold_side`]). None for a feature that is no fold on a
    /// sheet made from surfaces.
    pub fn fold_side_at(&self, st: &ModelState, kind: &FeatureKind, component: u64) -> Result<Option<crate::FoldSide>> {
        if let FeatureKind::SheetJog { .. } = kind {
            return self.jog_side_at(st, kind, component);
        }
        let FeatureKind::SheetFold { angle, radius, position, flip, fixed, side_as_before, .. } = kind else {
            return Ok(None);
        };
        let Some((i, a, b)) = surface_fold_sheet(self, st, kind, component, false)? else { return Ok(None) };
        let Some(sk) = st.surface_sheets.get(i).filter(|sk| !sk.unfolded) else { return Ok(None) };
        let vals = self.evaluation_values();
        let ang = val(&vals, angle, Kind::Angle)?;
        let rr = match radius {
            Some(e) => val(&vals, e, Kind::Length)?,
            None => self.rule_values_at(&vals, &self.sheet_rule(Some(&sk.rule)), Some(sk.thickness))?.bend_radius,
        };
        let sheet_comp = st.body(&sk.body).map(|b| self.model_body_component(b)).unwrap_or(component);
        let m = relative_transform(self, component, sheet_comp).unwrap_or(crate::IDENTITY);
        let fixed_sheet = fixed.map(|p| apply_point(&m, p.0));
        sk.fold_side(a, b, ang, rr, position, *flip, fixed_sheet, *side_as_before).map(Some)
    }

    /// The body that the `fixed` point of a fold or a jog names: the sheet it is made on, where its
    /// line alone would not find that one. Its feature keeps the side that stays and not the point,
    /// so it keeps this too. `None` where it needs no name.
    pub fn fold_body(&self, st: &ModelState, kind: &FeatureKind, component: u64) -> Option<crate::BodyName> {
        let mut unpicked = kind.clone();
        match &mut unpicked {
            FeatureKind::SheetFold { fixed: fixed @ Some(_), .. } | FeatureKind::SheetJog { fixed: fixed @ Some(_), .. } => *fixed = None,
            _ => return None,
        }
        let finds = |kind: &FeatureKind| sheet_of(self, st, kind, &[], component, false).ok().flatten();
        let at = finds(kind).filter(|at| finds(&unpicked) != Some(*at))?;
        st.surface_sheets.get(at).map(|s| crate::BodyName(s.body.to_string()))
    }

    /// Whether a fold's or a jog's `fixed` point touches no material of the sheet made from
    /// surfaces the feature is on, as `st` has it before the feature (see `SurfaceSheet::touches`):
    /// such a point picks no side, and the `sheet.fold` and `sheet.jog` commands refuse it (#263).
    /// False for a feature with no fixed point, or one on no folded sheet (which fails as it is
    /// evaluated).
    pub fn fold_fixed_off_sheet(&self, st: &ModelState, kind: &FeatureKind, component: u64) -> bool {
        let (FeatureKind::SheetFold { fixed: Some(p), .. } | FeatureKind::SheetJog { fixed: Some(p), .. }) = kind else {
            return false;
        };
        let Ok(Some((i, _, _))) = surface_fold_sheet(self, st, kind, component, false) else { return false };
        let Some(sk) = st.surface_sheets.get(i).filter(|sk| !sk.unfolded) else { return false };
        let sheet_comp = st.body(&sk.body).map(|b| self.model_body_component(b)).unwrap_or(component);
        let m = relative_transform(self, component, sheet_comp).unwrap_or(crate::IDENTITY);
        let p_sheet = apply_point(&m, p.0);
        !sk.touches(p_sheet, (sk.thickness * 1e-3).max(1e-6))
    }

    /// The side a jog keeps put, decided as the jog is made, as [`Self::fold_side_at`] decides a
    /// fold's ([`crate::SurfaceSheet::jog_side`]). None for a feature that is no jog on a sheet
    /// made from surfaces.
    fn jog_side_at(&self, st: &ModelState, kind: &FeatureKind, component: u64) -> Result<Option<crate::FoldSide>> {
        let FeatureKind::SheetJog { offset, measure, angle, radius, position, flip, fixed, .. } = kind else {
            return Ok(None);
        };
        let Some((i, a, b)) = surface_fold_sheet(self, st, kind, component, false)? else { return Ok(None) };
        let Some(sk) = st.surface_sheets.get(i).filter(|sk| !sk.unfolded) else { return Ok(None) };
        let vals = self.evaluation_values();
        let rr = match radius {
            Some(e) => val(&vals, e, Kind::Length)?,
            None => self.rule_values_at(&vals, &self.sheet_rule(Some(&sk.rule)), Some(sk.thickness))?.bend_radius,
        };
        let step = crate::sheet_surface_jog::JogStep {
            offset: val(&vals, offset, Kind::Length)?,
            measure,
            angle: val(&vals, angle, Kind::Angle)?,
            radius: rr,
            position,
            flip: *flip,
        };
        let sheet_comp = st.body(&sk.body).map(|b| self.model_body_component(b)).unwrap_or(component);
        let m = relative_transform(self, component, sheet_comp).unwrap_or(crate::IDENTITY);
        sk.jog_side(a, b, step, fixed.map(|p| apply_point(&m, p.0))).map(Some)
    }

    /// This design with each feature that took its sheet by the sheets' order (a design saved
    /// before #24409, see [`Feature::sheet_by_order`]) finding it as every other does, as `model`,
    /// this design's evaluation, has the sheets before it: the feature names the body it took,
    /// where its pick alone would not find that one. With it, whether any names one now: where none
    /// does, `model` is this design's evaluation too. `None` where no feature is so marked but ones
    /// that stay as they are: one that isn't evaluated (suppressed, or past the history marker),
    /// and one after a feature that failed, whose sheet may be the one it took.
    pub fn with_sheet_bodies(&self, model: &Model) -> Option<(Document, bool)> {
        let mut out: Option<Document> = None;
        let mut names = false;
        for f in self.features.iter().filter(|f| f.sheet_by_order) {
            let Some(own) = model.results.iter().position(|r| r.id == f.id && !r.skipped) else { continue };
            if model.results.iter().take(own).any(|r| r.error.is_some()) {
                continue;
            }
            let st = model.state_before(f.id);
            let finds = |by_order: bool| sheet_of(self, &st, &f.kind, &f.edge_names, f.component, by_order).ok().flatten();
            let took = finds(true);
            let Some(kept) = out.get_or_insert_with(|| self.clone()).feature_mut(f.id) else { continue };
            kept.sheet_by_order = false;
            if let Some(sheet) = took.filter(|_| finds(false) != took).and_then(|i| st.surface_sheets.get(i))
                && let Some(body) = kept.kind.sheet_body_mut()
            {
                *body = Some(crate::BodyName(sheet.body.to_string()));
                names = true;
            }
        }
        out.map(|doc| (doc, names))
    }

    /// This design with each fold that keeps no side that stays (a design saved before folds
    /// kept one) given the side it folds now, as `model`, this design's evaluation, has the sheet
    /// before it: from then on that side stays, wherever the line moves. None where no fold
    /// lacks it.
    pub fn with_fold_sides(&self, model: &Model) -> Option<Document> {
        let mut out: Option<Document> = None;
        for f in &self.features {
            let (FeatureKind::SheetFold { stays: None, .. } | FeatureKind::SheetJog { stays: None, .. }) = &f.kind else { continue };
            let Ok(Some(side)) = self.fold_side_at(&model.state_before(f.id), &f.kind, f.component) else { continue };
            let doc = out.get_or_insert_with(|| self.clone());
            match doc.feature_mut(f.id).map(|x| &mut x.kind) {
                Some(FeatureKind::SheetFold { stays, side_as_before, .. }) => {
                    *stays = Some(side);
                    *side_as_before = false;
                }
                Some(FeatureKind::SheetJog { stays, .. }) => *stays = Some(side),
                _ => {}
            }
        }
        out
    }
}

/// What a sheet feature that edits a sheet goes through, the same for each (step 17 of
/// `docs/design/sheet-kinds.md`): the sheet it found, refused laid flat where the feature says so;
/// the sheet's rule, read at the sheet's own thickness; the feature's edit, with the panels it adds
/// keyed (see [`tag_panels`]); and the sheet put back and built again. Each feature still finds its
/// sheet its own way.
struct SheetFront<'a> {
    doc: &'a Document,
    vals: &'a BTreeMap<String, Value>,
    feature: u64,
    at: usize,
    /// The sheet the feature edits: a copy of the model's, until [`Self::build`] puts it back.
    sheet: crate::SurfaceSheet,
    /// How many joints the sheet had before the feature.
    joints: usize,
}

impl<'a> SheetFront<'a> {
    /// The sheet at `at` among the model's, which feature `f` edits. Laid flat, it is refused with
    /// `flat` where the feature gives it (what to do first, "refold the sheet before ..."), and
    /// taken as it is where not.
    fn open(doc: &'a Document, vals: &'a BTreeMap<String, Value>, f: &Feature, st: &ModelState, at: usize, flat: Option<&str>) -> Result<Self> {
        let sheet = st.surface_sheets.get(at).cloned().ok_or_else(|| DocError::Invalid("sheet".into()))?;
        if let Some(why) = flat.filter(|_| sheet.unfolded) {
            return Err(DocError::Invalid(why.into()));
        }
        let joints = sheet.sheet.joints.len();
        Ok(Self { doc, vals, feature: f.id, at, sheet, joints })
    }

    /// The sheet's rule, its values at the sheet's own thickness.
    fn rule(&self) -> Result<crate::sheet::RuleValues> {
        self.doc.rule_values_at(self.vals, &self.doc.sheet_rule(Some(&self.sheet.rule)), Some(self.sheet.thickness))
    }

    /// The length `given`, else the one of the rule's values that `of` reads (its bend radius, its
    /// hem gap): the rule is read only where no length is given.
    fn length_or(&self, given: Option<&crate::Expr>, of: impl FnOnce(&crate::sheet::RuleValues) -> f64) -> Result<f64> {
        match given {
            Some(e) => val(self.vals, e, Kind::Length),
            None => Ok(of(&self.rule()?)),
        }
    }

    /// The feature's `edit` of the sheet, the panels it adds keyed by `by` (see [`tag_panels`]).
    fn keyed<T>(&mut self, by: PanelsBy<'_>, edit: impl FnOnce(&mut crate::SurfaceSheet) -> Result<T>) -> Result<T> {
        let before = self.sheet.clone();
        let from = self.sheet.sheet.panels.len();
        let out = edit(&mut self.sheet)?;
        tag_panels(&mut self.sheet, Some(&before), from, self.feature, by);
        Ok(out)
    }

    /// Says where a hem and a flange's bend now lie side by side and the hem runs on through the bend
    /// (#36248), one of the two made by this feature. For the steps that make either.
    fn warn_hem_overruns(&self, warning: &mut Option<String>) {
        for (at, distance) in self.sheet.hem_bend_overruns_since(self.joints) {
            append_warning(
                warning,
                format!(
                    "the hem on the edge at ({:.3}, {:.3}, {:.3}) runs {distance:.3} mm past where the bend beside it starts: cut a notch in the sheet there before the hem",
                    at.x, at.y, at.z
                ),
            );
        }
    }

    /// The sheet put back among the model's, and built again.
    fn build(self, st: &mut ModelState) -> Result<()> {
        if !st.surface_sheets.set(self.at, self.sheet) {
            return Err(DocError::Invalid("sheet".into()));
        }
        rebuild_surface_sheet(st, self.at)
    }
}

/// Builds a sheet made from surfaces again after a change to it, and puts its body in place, its
/// faces named from what the sheet says each was made for (see `lineage::sheet_lineage`).
fn rebuild_surface_sheet(st: &mut ModelState, i: usize) -> Result<()> {
    let mut sk = st.surface_sheets.get(i).cloned().ok_or_else(|| DocError::Invalid("sheet".into()))?;
    // What the body's faces were made for, as the sheet last built it.
    let prev = std::mem::take(&mut sk.parts);
    let solid = sk.build()?;
    // A tab or a flange can grow the flat under a field made before it: the field's holes are counted on the flat as it is now.
    if sk.perforations.iter().any(|p| crate::sheet::perforation_over_limit(&sk.regions, p)) {
        return Err(DocError::Invalid(crate::sheet::perforation_too_many()));
    }
    // Built from the sheet, the body is at the sheet's size again.
    sk.scaled = None;
    let b = st.bodies.find_mut(|b| b.name == sk.body).ok_or_else(|| DocError::Unknown(format!("body `{}`", sk.body)))?;
    let lineage = crate::lineage::SheetBefore::of(b, &prev).and_then(|before| crate::lineage::sheet_lineage(Some(before), &sk, &solid));
    replace_traced_sheet_body(b, solid, lineage, &sk.frames);
    sk.mirror_join = None;
    st.surface_sheets.set(i, sk);
    Ok(())
}

/// [`replace_sheet_body`], the new body's faces named after `lineage` (none: from geometry), each
/// face taking the sketch frame `frames` gives it (see [`ModelBody::sketch_frame`]).
pub(super) fn replace_traced_sheet_body(mb: &mut ModelBody, body: Body, lineage: Option<crate::lineage::Lineage>, frames: &[Option<Plane>]) {
    replace_sheet_body(mb, body);
    mb.made = match lineage {
        Some(l) => crate::lineage::Made::Traced(std::sync::Arc::new(l)),
        None => crate::lineage::Made::Unknown,
    };
    mb.sketch_frames = Some(std::sync::Arc::new(frames.to_vec()));
}

/// A sheet's body as its first build made it, its faces named from what the sheet says each was
/// made for, each face taking the sketch frame the sheet gives it.
fn new_sheet_body(name: String, sheet: &crate::SurfaceSheet, solid: Body, feature: u64) -> ModelBody {
    let lineage = crate::lineage::sheet_lineage(None, sheet, &solid);
    let mut mb = ModelBody::new(name, solid, feature).with_lineage(lineage);
    mb.sketch_frames = Some(std::sync::Arc::new(sheet.frames.clone()));
    mb
}

/// A segment mirrored in the sketch x axis (y → −y), exactly: an arc turns the other way,
/// free-form curves through their control points.
fn mirrored_y(s: &Seg2) -> Seg2 {
    let f = |p: Vec2| Vec2::new(p.x, -p.y);
    match *s {
        Seg2::Arc { center, radius, start, sweep } => Seg2::Arc { center: f(center), radius, start: -start, sweep: -sweep },
        other => other.map_controls(f),
    }
}

/// A region mirrored in the sketch x axis (y → −y), exactly: free-form curves through their
/// control points.
fn mirror_y(r: &Region2) -> Region2 {
    let f = |p: Vec2| Vec2::new(p.x, -p.y);
    let m = |l: &Loop2| {
        // -0.0: a start of +0.0 mirrors to -0.0, as `-start` does.
        let segs: Vec<Seg2> = l.segs.iter().map(|s| s.mapped(f, ArcMap::turn(-0.0, true))).collect();
        Loop2 { segs }.ccw()
    };
    Region2 { outer: m(&r.outer), holes: r.holes.iter().map(|h| m(h).reversed()).collect() }
}

/// Evaluates the sheet metal feature `f` (see [`sheet_eval_ending`]) and adds to its warning what the
/// build found of a sheet's flat lying over itself, whichever feature doubles it. A sheet that lay
/// so before the feature, as much or more, is not said again: the feature that did it says so.
pub(super) fn sheet_eval(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    f: &Feature,
    st: &mut ModelState,
    warning: &mut Option<String>,
) -> Result<()> {
    // By the sheet's body and how much is doubled: a feature may reorder the sheets, and may lay
    // the flat elsewhere, which moves the place the note names and doubles no more of it.
    let before: Vec<(String, f64)> = st.surface_sheets.iter().filter_map(|s| Some((s.body.clone(), s.doubled?))).collect();
    sheet_eval_ending(doc, vals, f, None, st, warning)?;
    for sheet in &st.surface_sheets {
        // To the three decimals the note gives.
        let as_before = |area: f64| before.iter().any(|(body, had)| *body == sheet.body && area < had + 1e-3);
        if sheet.doubled.is_some_and(|area| !as_before(area)) {
            for note in sheet.notes.iter().filter(|n| n.starts_with(crate::LIES_OVER_ITSELF)) {
                append_warning(warning, note.clone());
            }
        }
    }
    Ok(())
}

/// [`sheet_eval`], an edge flange's ends as `copied` gives them for each of its edges, in place of
/// its own set-backs and extensions.
fn sheet_eval_ending(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    f: &Feature,
    copied: Option<&[crate::sheet_surface_features::FlangeEnds]>,
    st: &mut ModelState,
    warning: &mut Option<String>,
) -> Result<()> {
    use crate::sheet;
    match &f.kind {
        FeatureKind::SheetBase { sketch, profiles, rule, flip } => {
            let ss = st.sketch(sketch.0).ok_or_else(|| DocError::Unknown(format!("sketch {sketch}")))?.clone();
            let regions = solidcraft_sketch::merge_regions(&select_profiles(&ss, profiles)?);
            let r = doc.sheet_rule(rule.as_deref());
            let rule = convert_rule(&doc.rule_values(vals, &r)?);
            // The sketch's lines, in the sheet's plane: the rims of the panel it makes are named after them.
            let mut curves: Vec<(String, Vec2, Vec2)> = Vec::new();
            for (ci, c) in ss.sketch.curves.iter().enumerate() {
                for s in ss.sketch.segs(ci) {
                    if let Seg2::Line { a, b } = s {
                        let f = |p: Vec2| if *flip { Vec2::new(p.x, -p.y) } else { p };
                        curves.push((c.id.clone(), f(a), f(b)));
                    }
                }
            }
            for (k, region) in regions.into_iter().enumerate() {
                let (plane, region) = if *flip {
                    (Plane { origin: ss.plane.origin, x: ss.plane.x, y: ss.plane.y * -1.0 }, mirror_y(&region))
                } else {
                    (ss.plane, region)
                };
                let name = new_name(st, f, k);
                // A sheet made from surfaces (#6748): one flat panel, the profile, every later
                // feature building on it.
                let region = Region2 { outer: region.outer.ccw(), holes: region.holes.iter().map(|h| h.ccw().reversed()).collect() };
                let (sheet, solid) = crate::SurfaceSheet::base(&name, &r.name, &rule, plane, region, &curves, f.id)?;
                st.bodies.push(new_sheet_body(name, &sheet, solid, f.id));
                st.surface_sheets.push(sheet);
            }
            Ok(())
        }
        FeatureKind::SheetContour { sketch, curves, distance, radius, rule, orientation, symmetric, flip, reverse } => {
            let ss = st.sketch(sketch.0).ok_or_else(|| DocError::Unknown(format!("sketch {sketch}")))?.clone();
            // The profile as the sketch draws it, exactly, end to end, and the sketch curve each
            // of its pieces was drawn on with the piece's key, the curves put in chain order first
            // (main's #15364), one order however they were picked: the metal's side follows it.
            let (segs, drawn) = contour_profile(&ss, &ss.chain_as_drawn(curves)?)?;
            let w = val(vals, distance, Kind::Length)?;
            if !(w > 0.0) {
                return Err(DocError::Invalid("the contour flange distance must be positive".into()));
            }
            let r = doc.sheet_rule(rule.as_deref());
            let mut rv = doc.rule_values(vals, &r)?;
            if let Some(radius) = radius {
                rv.bend_radius = val(vals, radius, Kind::Length)?;
                if !(rv.bend_radius >= 0.0 && rv.bend_radius < 1e4) {
                    return Err(DocError::Invalid("the contour flange bend radius must be non-negative".into()));
                }
                // Refused as everywhere else a radius is given (see `sheet::KNIFE_EDGE`).
                if rv.bend_radius == 0.0 {
                    return Err(DocError::Invalid(crate::sheet::KNIFE_EDGE.into()));
                }
            }
            let rule = convert_rule(&rv);
            // Where the sketched profile lies across the sheet's thickness, as its depth into the
            // material from the face the sheet's surfaces are (`side1`): on that face, through the
            // middle (`center`) or on the other face (`side2`).
            let depth = match orientation.as_deref() {
                None | Some("side1") => 0.0,
                Some("center") => rule.thickness / 2.0,
                Some("side2") => rule.thickness,
                Some(_) => return Err(DocError::Invalid("contour flange orientation must be center, side1 or side2".into())),
            };
            // `reverse` (Other side) mirrors the sketch, taking the width to the other side of
            // its plane, with an orientation saved or not.
            let plane = if *reverse { Plane { origin: ss.plane.origin, x: ss.plane.x, y: ss.plane.y * -1.0 } } else { ss.plane };
            let segs: Vec<Seg2> = if *reverse { segs.iter().map(mirrored_y).collect() } else { segs };
            // Mirroring the sketch swaps the material side too. A sheet made from surfaces (#6748):
            // each piece pushed out along the normal is a panel of it.
            let name = new_name(st, f, 0);
            let (sheet, solid, notes) =
                crate::SurfaceSheet::contour(&name, &r.name, &rule, &plane, &segs, w, depth, *symmetric, *flip != *reverse, f.id, &drawn)?;
            for note in notes {
                append_warning(warning, note);
            }
            st.bodies.push(new_sheet_body(name, &sheet, solid, f.id));
            st.surface_sheets.push(sheet);
            Ok(())
        }
        FeatureKind::SheetCornerJoin { body, corner } => {
            let mut candidates = st.surface_sheets.iter().enumerate().filter(|(_, sheet)| match body {
                Some(name) => &sheet.body == name,
                None => st.body(&sheet.body).is_some_and(|built| corner.joint_pair(|source| sheet.bend_joint_for_edge_name(source, built)).is_ok()),
            });
            let Some((i, before)) = candidates.next() else {
                // The corners of a body kept as it was saved are not known by the sheet's bends.
                if let (None, Some(kept)) = (body, st.surface_sheets.iter().find(|s| s.kept_as_saved.is_some())) {
                    return Err(DocError::Invalid(kept.kept_refusal()));
                }
                return Err(DocError::reselect(body.as_ref().map(|name| name.to_string()).unwrap_or_else(|| corner.covering.to_string())));
            };
            if candidates.next().is_some() {
                return Err(DocError::Invalid("select a sheet body; these corner sources match more than one sheet".into()));
            }
            if before.kept_as_saved.is_some() {
                return Err(DocError::Invalid(before.kept_refusal()));
            }
            let mut next = before.clone();
            let built = st.body(&before.body).ok_or_else(|| DocError::reselect(&before.body))?;
            corner.apply(&mut next, |source| before.bend_joint_for_edge_name(source, built), |expr| val(vals, expr, Kind::Length))?;
            if !st.surface_sheets.set(i, next) {
                return Err(DocError::Invalid("sheet".into()));
            }
            rebuild_surface_sheet(st, i)
        }
        FeatureKind::SheetFlange {
            edges,
            height,
            angle,
            radius,
            position,
            flip,
            body,
            height_from,
            corner_relief_shape,
            corner_relief,
            bend_relief_shape,
            profile,
            corners,
            offset,
            start_setback,
            end_setback,
            start_extension,
            end_extension,
            k_factor,
            bend_allowance,
            open_picks,
            setback_from,
        } => {
            let i = feature_sheet(doc, st, f)?.ok_or_else(|| no_flange_edge(doc, st, body, f, edges, open_picks))?;
            if corners.len() > 2000 {
                return Err(DocError::Invalid("at most 2000 flange corner choices are supported".into()));
            }
            // The profile sketch's one closed profile, where it lies now (#3516): the flange's
            // outline, holes and stretch of the edge (see `SurfaceSheet::profile_flange_on`).
            let outline = match profile {
                Some(sk) => {
                    if edges.len() != 1 || edges.iter().any(|e| !e.segments.is_empty()) {
                        return Err(DocError::Invalid("a flange from a profile sketch takes one edge, without segments".into()));
                    }
                    if height_from.is_some() {
                        return Err(DocError::Invalid("a flange from a profile sketch is as high as its profile: leave out height_from".into()));
                    }
                    if !corners.is_empty()
                        || offset.is_some()
                        || [start_setback, end_setback, start_extension, end_extension].iter().any(|e| e.is_some())
                    {
                        return Err(DocError::Invalid(
                            "not supported yet: corners, offset, setbacks or extensions on a flange from a profile sketch".into(),
                        ));
                    }
                    let ss = st.sketch(sk.0).ok_or_else(|| DocError::Unknown(format!("sketch {sk}")))?;
                    // The outline is the largest profile; a circle drawn inside it is also a
                    // profile of its own (the disc filling the hole), which is no second outline.
                    // A region is such a disc only where its boundary is one of the outline's
                    // holes, the same pieces in the same place: a loop anywhere else, of whatever
                    // size, is a second profile.
                    let regions = select_profiles(ss, &ProfileSel::All)?;
                    let area = |lp: &Loop2| lp.signed_area().abs();
                    let main = regions
                        .iter()
                        .max_by(|a, b| area(&a.outer).total_cmp(&area(&b.outer)))
                        .ok_or_else(|| DocError::Invalid("the flange's profile sketch has no closed profile".into()))?;
                    let tol = 1e-7 * crate::sheet_surface_cuts::loop_box(&main.outer).size().len().max(1.0);
                    let filling =
                        |r: &Region2| r.holes.is_empty() && main.holes.iter().any(|h| crate::sheet_surface_cuts::same_loop(h, &r.outer, tol));
                    let others = regions.iter().filter(|r| !std::ptr::eq(*r, main)).count();
                    let fills = regions.iter().filter(|r| !std::ptr::eq(*r, main)).filter(|r| filling(r)).count();
                    if fills != others {
                        return Err(DocError::Invalid(format!(
                            "the flange's profile sketch must hold one closed profile (holes inside it are fine), not {}",
                            others + 1 - fills
                        )));
                    }
                    Some((ss.plane, main.clone()))
                }
                None => None,
            };
            let (h, a) = (val(vals, height, Kind::Length)?, val(vals, angle, Kind::Angle)?);
            let mut front = SheetFront::open(doc, vals, f, st, i, Some("refold the sheet before adding flanges"))?;
            let rv = front.rule()?;
            let rr = match radius {
                Some(e) => val(vals, e, Kind::Length)?,
                None => rv.bend_radius,
            };
            let from = match height_from {
                Some(name) => sheet::HeightFrom::parse(name)
                    .ok_or_else(|| DocError::Invalid(format!("unknown flange height datum `{name}` (outer, inner or tangent)")))?,
                None => sheet::HeightFrom::Outer,
            };
            let offset = match offset {
                Some(e) => val(vals, e, Kind::Length)?,
                None => 0.0,
            };
            let ends = flange_ends(vals, [start_setback, end_setback], [start_extension, end_extension])?;
            // Each edge's own height and angle, else the feature's, and the stretches it bends in:
            // the whole edge, or each run of its segments (see `segment_runs`). Every segment is
            // checked before any edge is looked for, so a refusal names the segment written.
            let t = front.sheet.sheet.thickness;
            let least = |angle: f64| from.before_leg(angle, rr, t);
            let mut runs_of = Vec::with_capacity(edges.len());
            for (k, e) in edges.iter().enumerate() {
                let height = match &e.height {
                    Some(x) => val(vals, x, Kind::Length)?,
                    None => h,
                };
                let angle = match &e.angle {
                    Some(x) => val(vals, x, Kind::Angle)?,
                    None => a,
                };
                runs_of.push(segment_runs(k, e, vals, (height, angle, *flip), &least, (rv.relief_width, rv.relief_depth))?);
            }
            // Every edge is found on the sheet as it was before any of them. An edge that a cut
            // across a joint left inside a panel is first made one of the panel's outline (#25042),
            // where its name finds it now, as `surface_edge_pick` reads it.
            let sk = &mut front.sheet;
            let mut took = Vec::new();
            for (k, e) in edges.iter().enumerate() {
                let named = f.edge_names.get(k).filter(|n| !n.is_empty()).and_then(|n| named_edge_at(st, sk, n, e.point.0));
                took.extend(sk.take_cuts_into_panel_at(named.map_or(e.point.0, |(mid, at)| mid.unwrap_or(at))));
            }
            let before = sk.clone();
            let mut picks: Vec<(crate::sheet_surface_features::FreeEdge, Vec<SegmentRun>)> = Vec::with_capacity(edges.len());
            // Each pick's place in `edges`, which a refusal names: an edge picked again with the
            // same values is read once.
            let mut place: Vec<usize> = Vec::with_capacity(edges.len());
            let mut gaps: Vec<(f64, f64)> = Vec::with_capacity(edges.len());
            let mut parted_at: Vec<(usize, Vec<Vec2>)> = Vec::new();
            let mut twice: Option<String> = None;
            for (k, (e, runs)) in edges.iter().zip(runs_of).enumerate() {
                let from = setback_from.get(k).copied().unwrap_or_default();
                let (found, outside) = match flange_edge_pick(st, &before, f.edge_names.get(k), e.point.0, from) {
                    Ok(FlangePick { edge, gaps }) => (Ok(edge), gaps),
                    Err(why) => (Err(why), (0.0, 0.0)),
                };
                // A new pick's edge a closed corner holds says so, in place of another edge found
                // beside it or of none found.
                if open_picks.get(k) == Some(&true) {
                    refuse_closed_pick(st, &before, f.edge_names.get(k), e.point.0, found.as_ref().ok()).map_err(|why| match why {
                        DocError::Invalid(m) if edges.len() > 1 => DocError::Invalid(format!("edge {}: {m}", k + 1)),
                        why => why,
                    })?;
                }
                let edge = match found {
                    Ok(edge) => edge,
                    // A split edge picked on a curved edge: its stretches' fractions would follow
                    // no straight line.
                    Err(_) if runs.len() > 1 && before.curved_edge_at(e.point.0) => {
                        return Err(DocError::Invalid("not supported yet: segments on a curved edge (pick a straight edge of the sheet)".into()));
                    }
                    // The sheet was found only by a curved edge at the first pick: no free edge
                    // lies there.
                    Err(_) if k == 0 && body.is_none() && before.edge_off(e.point.0).is_none() => {
                        return Err(no_free_edge(doc, st, body, Some(e.point.0), f.component));
                    }
                    Err(why) => return Err(why),
                };
                let again = || picks.iter().zip(&place).filter(|((other, _), _)| other.is_same_edge(&edge));
                if again().any(|((other, had), _)| other.far_face == edge.far_face && *had == runs) {
                    continue;
                }
                if let Some((_, &j)) = again().next() {
                    let first = edges.get(j).map_or(e.point.0, |e| e.point.0);
                    twice.get_or_insert_with(|| {
                        picked_twice(
                            ["with different values or on its two faces", "flange", ", or give its parts their own `segments`"],
                            (j, first),
                            (k, e.point.0),
                        )
                    });
                }
                // What an earlier flange leaves of its edge is an edge of the outline while this
                // one is laid on it.
                parted_at.extend(sk.part_edge(&edge).map(|points| (edge.panel, points)));
                picks.push((edge, runs));
                place.push(k);
                gaps.push(outside);
            }
            // A named edge of the joined body can span both halves of a doubled sheet, while the
            // sheet's free edges are each half's own: bending there bends only the half picked.
            for (k, (edge, _)) in picks.iter().enumerate() {
                let Some(name) = f.edge_names.get(k).filter(|n| !n.is_empty()) else { continue };
                let Some((Some(mid), _)) = named_edge_at(st, &before, name, edges[k].point.0) else { continue };
                if before.free_edge_end_at(edge, mid) {
                    let at = edges[k].point.0;
                    append_warning(
                        warning,
                        format!(
                            "the edge at ({:.3}, {:.3}, {:.3}) is shared with the mirrored half: this flange bends only the half it was picked on",
                            at.x, at.y, at.z
                        ),
                    );
                }
            }
            // The corner relief these flanges ask for in place of the rule's, at the corners
            // their bends make.
            let own =
                match (corner_relief_shape, corner_relief) {
                    (None, None) => None,
                    (shape, size) => Some((
                        match shape {
                            Some(name) => crate::sheet_surface_convert::corner_relief(sheet::ReliefShape::parse(name).ok_or_else(|| {
                                DocError::Invalid(format!("unknown corner relief shape `{name}` (notch, round, rectangular or tear)"))
                            })?),
                            None => sk.reliefs.corner,
                        },
                        match size {
                            Some(e) => val(vals, e, Kind::Length)?,
                            None => sk.reliefs.corner_size,
                        },
                    )),
                };
            // The bend relief these flanges ask for in place of the rule's, at their bends' free ends.
            let own_bend = match bend_relief_shape {
                Some(name) => Some(
                    sheet::BendReliefShape::parse(name)
                        .ok_or_else(|| DocError::Invalid(format!("unknown bend relief shape `{name}` (rectangular, obround or tear)")))?,
                ),
                None => None,
            };
            let n0 = sk.sheet.panels.len();
            let several = picks.len() > 1;
            // Each edge's error names it, among several.
            let named = |k: usize| {
                let k = place.get(k).copied().unwrap_or(k);
                move |e: DocError| match e {
                    DocError::Invalid(m) if several => DocError::Invalid(format!("edge {}: {m}", k + 1)),
                    e => e,
                }
            };
            // Every flange is added before any corner is closed: a flange on a wall's end edge
            // is there when the flange beside the wall closes the corner the three bends make.
            // The feature's place in the timeline: where two features' reliefs meet at a corner,
            // the later one's is cut.
            let order = doc.feature_index(f.id).unwrap_or(usize::MAX);
            let mut made = Vec::with_capacity(picks.len());
            let mut square = Vec::with_capacity(picks.len());
            // The feature's own values are checked before any end drops them: a value no end uses
            // now stays on the feature, for an edge a later edit frees.
            ends.check()?;
            let picked: Vec<crate::sheet_surface_features::FreeEdge> = picks.iter().map(|(edge, _)| *edge).collect();
            let own_ends: Vec<crate::sheet_surface_features::FlangeEnds> = match copied {
                Some(copied) => place.iter().map(|&k| copied.get(k).copied().unwrap_or(ends)).collect(),
                None => picked.iter().zip(&gaps).map(|(edge, gaps)| ends.at(edge, &picked).measured_from_outside(*gaps)).collect(),
            };
            // Set-backs or extensions that no end takes, the edges closing a ring, would otherwise be
            // left out without a word (#44780). A copy says nothing: its source has. Asked before a
            // set-back is measured from outside the edge: one that ends short of it has an end.
            let given = |v: (f64, f64)| v.0 > 0.0 || v.1 > 0.0;
            let taken: Vec<_> = picked.iter().map(|edge| ends.at(edge, &picked)).collect();
            for (what, idle) in [
                ("set-backs", given(ends.setback) && !taken.iter().any(|e| given(e.setback))),
                ("extensions", given(ends.extension) && !taken.iter().any(|e| given(e.extension))),
            ] {
                if idle && copied.is_none() {
                    append_warning(
                        warning,
                        format!(
                            "the {what} are not used: every end of the feature's edges meets another of its edges, and such a corner closes as without them"
                        ),
                    );
                }
            }
            // Where two of the edges meet at an inside corner (a hole's, or one the outline turns
            // in at), their flanges laid flat would run into each other: a slit along the corner's
            // bisector parts them first, deeper than any of their bends' tangent lines lie inside
            // their edges (see `SurfaceSheet::slit_inside_corners`).
            let steepest = picks.iter().flat_map(|(_, runs)| runs.iter().map(|run| run.span.3)).fold(0.0, f64::max);
            let depth = solidcraft_feature_sheet_metal::flat::inside_corner_depth(rr, t, steepest, offset);
            // How much further toward the flange on the other edge each one reaches than its side,
            // the slit's carried on across its bend: the outside of the bend early in its turn, or
            // the flange laid flat (see `SurfaceSheet::slit_inside_corners`).
            let k = sk.sheet.k_factor;
            // The K-factor these flanges' bends unfold by in place of the rule's (#32315): the
            // one given, or the one a bend turning `angle` takes its given allowance from,
            // BA = θ (R + K T).
            let own_k = match (k_factor, bend_allowance) {
                (Some(_), Some(_)) => return Err(DocError::Invalid("give the flange a K-factor or a bend allowance, not both".into())),
                (Some(e), None) => {
                    let k = val(vals, e, Kind::Unitless)?;
                    if !(0.0..=1.0).contains(&k) {
                        return Err(DocError::Invalid(
                            "the flange's K-factor must be between 0 and 1 (a bend allowance may give one outside it)".into(),
                        ));
                    }
                    Some((k, false))
                }
                (None, Some(e)) => {
                    let ba = val(vals, e, Kind::Length)?;
                    if !(ba > 0.0 && ba.is_finite()) {
                        return Err(DocError::Invalid("the flange's bend allowance must be more than 0".into()));
                    }
                    Some((ba, true))
                }
                (None, None) => None,
            };
            let k_at = move |angle: f64| match own_k {
                Some((ba, true)) => Some((ba / angle - rr) / t),
                Some((k, false)) => Some(k),
                None => None,
            };
            let spread = picks
                .iter()
                .flat_map(|(edge, runs)| {
                    runs.iter().map(move |run| {
                        let (_, _, _, angle, flip) = run.span;
                        solidcraft_feature_sheet_metal::flat::corner_spread(angle, rr, t, k_at(angle).unwrap_or(k), edge.far_face != flip)
                    })
                })
                .fold(0.0, f64::max);
            let slit = sk.slit_inside_corners(&picked, depth, spread)?;
            // A profile's flange: its panel, and where its profile lies in the panel's chart.
            let mut profile_panel = None;
            // The relief each junction between a split edge's runs asks for: the pair of bends
            // there as `SurfaceSheet::junctions` has it (the later run's bend, then the earlier's),
            // the relief, and how the caller wrote it: its edge, and the segment before it.
            let mut asked: Vec<([usize; 2], sheet::JunctionRelief, usize, usize)> = Vec::new();
            for (k, (edge, runs)) in picks.into_iter().enumerate() {
                let spans: Vec<_> = runs.iter().map(|r| r.span).collect();
                let edge = slit.get(k).copied().unwrap_or(edge);
                // One bend for each run: a split edge's butt where its runs meet. A profile's
                // flange is one bend on the stretch its bottom line runs along, at the edge's
                // angle and to its side.
                let ends = own_ends.get(k).copied().unwrap_or(ends);
                let (joints, sides) = match (&outline, spans.first()) {
                    (Some((plane, region)), Some(&(_, _, _, angle, side))) => {
                        let (j, chart) = sk.profile_flange_on(edge, plane, region, angle, rr, position, side).map_err(named(k))?;
                        profile_panel = sk.sheet.joints.get(j).map(|joint| (joint.b.panel, chart));
                        (vec![j], Vec::new())
                    }
                    _ => sk.flanges_on(edge, &spans, rr, position, offset, ends, from).map_err(named(k))?,
                };
                if own_k.is_some() {
                    for &joint in &joints {
                        if let Some(solidcraft_feature_sheet_metal::JointKind::Bend(bend)) = sk.sheet.joints.get_mut(joint).map(|j| &mut j.kind) {
                            bend.k_factor = k_at(bend.angle);
                        }
                    }
                }
                square.push(sides);
                if let Some((relief, size)) = own {
                    for &joint in &joints {
                        sk.corner_reliefs.push((joint, relief, size, order));
                    }
                }
                if let Some(shape) = own_bend {
                    sk.bend_reliefs.extend(joints.iter().map(|&joint| (joint, shape)));
                }
                for (r, run) in runs.iter().enumerate() {
                    if let (Some((relief, j)), Some(&earlier), Some(&later)) = (run.relief, joints.get(r), joints.get(r + 1)) {
                        asked.push(([later, earlier], relief, place.get(k).copied().unwrap_or(k), j));
                    }
                }
                made.push(joints);
            }
            let mut open = Vec::new();
            for (k, joints) in made.iter().enumerate() {
                open.extend(sk.close_flange_corners(joints).map_err(named(k))?);
            }
            // A side laid on square no other bend met carries on the edge beside it again, now
            // that every corner of the feature is closed (#19833).
            for (k, sides) in square.iter().enumerate() {
                sk.slant_open_sides(sides).map_err(named(k))?;
            }
            // The corners on the outside of a bend that stay open (#20720): each pair of bends is
            // met once, so each corner once.
            for at in open {
                append_warning(warning, format!("the flanges at ({:.3}, {:.3}, {:.3}) {}", at.x, at.y, at.z, crate::OUTSIDE_BEND_OPEN));
            }
            let made: Vec<usize> = made.into_iter().flatten().collect();
            sk.clear_of_neighbours(&made)?;
            // The cuts those edges were left by don't take the flanges on them.
            sk.give_back_cuts(&before, &took, &picked)?;
            // The reliefs are cut once every bend is where it stands: a notch crosses the bends'
            // zones and both stretches' panels. A feature may not leave the blank in more pieces
            // than it found it, whatever its reliefs and the junctions it leaves unrelieved
            // combine to (a tear can meet an unrelieved junction's own cut from the other side).
            let parted = !asked.is_empty() || (!sk.junction_tears.is_empty() && sk.junctions.len() > before.junctions.len());
            let pieces = if parted { before.flat_pieces()? } else { 0 };
            for &(joints, relief, k, j) in &asked {
                let named = format!("edges[{k}].segments[{j}].relief");
                sk.relieve_junction(joints, &relief, &named, j)?;
                if relief.shape != sheet::JunctionShape::Notch && sk.flat_pieces()? > pieces {
                    return Err(DocError::Invalid(if relief.shape == sheet::JunctionShape::Tear {
                        format!(
                            "{named}: a depth of {:.3} mm runs the tear from one edge of the blank to another, together with the junction cuts already there; it would part the blank",
                            relief.depth
                        )
                    } else {
                        format!("{named} would cut the sheet apart; reduce its depth")
                    }));
                }
            }
            if parted && sk.flat_pieces()? > pieces {
                return Err(DocError::Invalid(
                    "the junction cuts part the blank: a tear reaches an edge that another junction's cut already reaches; reduce a depth".into(),
                ));
            }
            for (panel, points) in &parted_at {
                sk.join_edge(*panel, points)?;
            }
            tag_panels(sk, Some(&before), n0, f.id, PanelsBy::Bends(&[], offset.abs()));
            // The profile's holes are its panel's: their walls are named after the profile's
            // curves, as a cut's are (see `SurfaceSheet::name_hole`), under the flange and the key
            // its panel has just been given.
            let drawn = profile.as_ref().and_then(|s| st.sketch(s.0)).zip(outline.as_ref().map(|(_, region)| region));
            if let (Some((p, chart)), Some((ss, region))) = (profile_panel, drawn)
                && let Some(panel) = sk.sheet.panels.get(p)
            {
                let (key, holes) = (panel.name.clone(), panel.region.holes.clone());
                for hole in &holes {
                    sk.name_hole(&key, hole, f.id, ss, std::slice::from_ref(region), &|q| chart.point(q));
                }
            }
            if !corners.is_empty() {
                let prev = std::mem::take(&mut sk.parts);
                let solid = sk.build()?;
                sk.scaled = None;
                let mut built = st.body(&before.body).cloned().ok_or_else(|| DocError::reselect(&before.body))?;
                let depth = built.names.depth().unwrap_or(0).saturating_add(1);
                let lineage =
                    crate::lineage::SheetBefore::of(&built, &prev).and_then(|previous| crate::lineage::sheet_lineage(Some(previous), sk, &solid));
                replace_traced_sheet_body(&mut built, solid, lineage.clone(), &sk.frames);
                built.names = crate::naming::NameCell::traced(
                    Some(std::sync::Arc::new(crate::naming::NamingOrigin {
                        feature: f.clone(),
                        before: std::sync::Arc::new(st.clone()),
                        depth,
                        mats: Vec::new(),
                    })),
                    lineage.map(std::sync::Arc::new),
                );
                let sources = sk.clone();
                for corner in corners {
                    let joints = corner.joint_pair(|source| sources.bend_joint_for_edge_name(source, &built))?;
                    if !joints.iter().any(|joint| made.contains(joint)) {
                        return Err(DocError::Invalid("a flange corner choice must include one of this feature's bends".into()));
                    }
                    corner.apply(sk, |source| sources.bend_joint_for_edge_name(source, &built), |expr| val(vals, expr, Kind::Length))?;
                }
                sk.parts = prev;
            }
            // Last, on the flanges as they stand: what they reach past the panels beside them.
            for note in sk.clear_of_walls(&made)? {
                append_warning(warning, note);
            }
            front.warn_hem_overruns(warning);
            let had = st.body(&before.body).map_or(1, |b| lump_count(&b.body));
            let set_back = start_setback.is_some() || end_setback.is_some();
            build_picked(front, st, twice, warning).map_err(|e| if set_back { reliefs_meet(e) } else { e })?;
            // Reliefs cross only between two flanges, set back: a single one beside a cut may leave
            // a strip loose as drawn (#37295).
            if set_back
                && before.sheet.joints.len() + made.len() >= 2
                && let Some(note) = st.body(&before.body).and_then(|b| loose_pieces_note(b, had))
            {
                append_warning(warning, note);
            }
            for note in st.surface_sheets.get(i).map(|s| s.notes.clone()).unwrap_or_default() {
                // That one `sheet_eval` says, for every feature.
                if !note.starts_with(crate::LIES_OVER_ITSELF) {
                    append_warning(warning, note);
                }
            }
            Ok(())
        }
        FeatureKind::SheetPath { edge, sketch, curves, radius, body } => {
            let i = feature_sheet(doc, st, f)?.ok_or_else(|| no_free_edge(doc, st, body, Some(edge.0), f.component))?;
            let ss = st.sketch(sketch.0).ok_or_else(|| DocError::Unknown(format!("sketch {sketch}")))?.clone();
            if curves.is_empty() || curves.len() > sheet::MAX_PATH_LINES {
                return Err(DocError::Invalid(format!("a path flange's path must have 1…{} lines", sheet::MAX_PATH_LINES)));
            }
            for id in curves {
                let ci = ss.sketch.curve_index(id).ok_or_else(|| DocError::Unknown(format!("curve `{id}`")))?;
                if !ss.sketch.segs(ci).iter().all(|s| matches!(s, Seg2::Line { .. })) {
                    return Err(DocError::Invalid("not supported yet: arcs in a path flange's path (use lines; the bends are made for you)".into()));
                }
            }
            let order = ss.chain_order(curves)?;
            let path: Vec<Vec3> = chain_points(&ss, &order)?.into_iter().map(|p| ss.plane.to_world(p)).collect();
            // The path's lines, in its order: each panel past the first is keyed by its own.
            let lines = drawn_lines(&ss, &order);
            let mut front = SheetFront::open(doc, vals, f, st, i, Some("refold the sheet before adding flanges"))?;
            let rr = front.length_or(radius.as_ref(), |rule| rule.bend_radius)?;
            // The edge picked, by its name, wherever an upstream edit has moved it. Where the name
            // finds none (the edge cut into pieces by a notch, say), and for a design saved without
            // one, the point finds it, as before.
            let named = match f.edge_names.first().filter(|n| !n.is_empty()) {
                Some(name) => match named_free_edge(st, &front.sheet, name, edge.0) {
                    Some(found) => Some(found),
                    None if front.sheet.free_edge_at(edge.0)?.is_some() => None,
                    None => return Err(DocError::reselect(name.as_str())),
                },
                None => None,
            };
            front.keyed(PanelsBy::Bends(&lines, 0.0), |sk| sk.add_path_flange(edge.0, named, &path, rr))?;
            front.warn_hem_overruns(warning);
            front.build(st)
        }
        FeatureKind::SheetPerforate { diameter, pitch, margin, pattern, body, sketch, profiles, cut } => {
            let i = feature_sheet(doc, st, f)?.ok_or_else(|| no_sheet(body))?;
            let d = val(vals, diameter, Kind::Length)?;
            let pitch = val(vals, pitch, Kind::Length)?;
            let margin = match margin {
                Some(e) => val(vals, e, Kind::Length)?,
                None => d,
            };
            let square = match pattern.as_deref() {
                None | Some("staggered") => false,
                Some("square") => true,
                Some(o) => return Err(DocError::Invalid(format!("perforation pattern {o:?}: use \"staggered\" or \"square\""))),
            };
            if !(d > 0.0 && pitch > d && margin >= 0.0) {
                return Err(DocError::Invalid(format!(
                    "perforation needs diameter > 0, pitch > diameter and margin >= 0 (diameter {d}, pitch {pitch}, margin {margin})"
                )));
            }
            // Cut into the solid (#732): no hole may touch an edge, a cut-out or a bend there.
            let model = match cut.as_deref() {
                None | Some("annotate") => false,
                Some("model") => true,
                Some(o) => return Err(DocError::Invalid(format!("perforation cut {o:?}: use \"annotate\" or \"model\""))),
            };
            if model && margin < crate::sheet_surface_perforation::MODEL_MARGIN {
                return Err(DocError::Invalid(format!(
                    "a perforation cut into the solid keeps its holes clear of the sheet's edges, cut-outs and bends: give it a margin of at least {} mm (margin {margin})",
                    crate::sheet_surface_perforation::MODEL_MARGIN
                )));
            }
            let outline = match sketch {
                Some(sk) => {
                    let ss = st.sketch(sk.0).ok_or_else(|| DocError::Unknown(format!("sketch {sk}")))?;
                    let regions = select_profiles(ss, profiles.as_ref().unwrap_or(&ProfileSel::All))?;
                    let sh = st.surface_sheets.get(i).ok_or_else(|| DocError::Invalid("sheet".into()))?;
                    Some(sh.perforation_outline(&ss.plane, &regions)?)
                }
                None => None,
            };
            // An outline that reaches none of the sheet's panels holds no holes. A recompute keeps the
            // field, so an edit that moves the outline off the sheet still builds: it says so (#19631).
            if outline.as_ref().is_some_and(Vec::is_empty) {
                append_warning(warning, "the perforation's outline does not overlap the sheet, so it holds no holes".into());
            }
            let sh = st.surface_sheets.get_mut(i).ok_or_else(|| DocError::Invalid("sheet".into()))?;
            let field = crate::sheet::SheetPerforation { feature: f.id, diameter: d, pitch, margin, square, from_right: false, outline, model };
            if crate::sheet::perforation_over_limit(&sh.regions, &field) {
                return Err(DocError::Invalid(crate::sheet::perforation_too_many()));
            }
            sh.perforations.push(field);
            // It keeps clear of the bends the sheet has now; a bend made later runs through it.
            let joints = sh.sheet.joints.len();
            sh.perforation_joints.push((f.id, joints));
            // Cut into the solid: the body is built again with the holes (#732).
            if model { rebuild_surface_sheet(st, i) } else { Ok(()) }
        }
        FeatureKind::SheetHem { edges, length, gap, flip, body } => {
            let i = feature_sheet(doc, st, f)?.ok_or_else(|| no_free_edge(doc, st, body, edges.first().map(|p| p.0), f.component))?;
            let l = val(vals, length, Kind::Length)?;
            let mut front = SheetFront::open(doc, vals, f, st, i, Some("refold the sheet before adding hems"))?;
            let g = front.length_or(gap.as_ref(), |rule| rule.hem_gap)?;
            let before = &front.sheet;
            let mut found: Vec<(crate::sheet_surface_features::FreeEdge, [bool; 2], usize, crate::Position)> = Vec::with_capacity(edges.len());
            // An edge picked again on the same face is read once, as for a flange.
            let mut twice: Option<String> = None;
            for (k, p) in edges.iter().enumerate() {
                let whole = surface_edge_pick(st, before, f.edge_names.get(k), p.0)?;
                let edge = before.edge_left_by_cuts(whole, p.0)?;
                let again = || found.iter().filter(|(other, ..)| other.is_same_edge(&edge));
                if again().any(|(other, ..)| other.far_face == edge.far_face) {
                    continue;
                }
                if let Some((_, _, j, first)) = again().next() {
                    twice.get_or_insert_with(|| picked_twice(["on its two faces", "hem", ""], (*j, first.0), (k, p.0)));
                }
                found.push((edge, before.hole_corners(&whole, &edge), k, *p));
            }
            front.keyed(PanelsBy::Bends(&[], 0.0), |sk| {
                for (edge, corners, _, p) in found {
                    // An end at a bend across the edge: the hem stops where the bend starts (#29606).
                    let back = sk.bend_setbacks_at_ends(&edge);
                    if back.iter().any(|&s| s > 1e-9) {
                        append_warning(
                            warning,
                            format!(
                                "the hem on the edge at ({:.3}, {:.3}, {:.3}) {} ({:.3} mm short of the edge's end)",
                                p.0.x,
                                p.0.y,
                                p.0.z,
                                crate::HEM_STOPS_AT_BEND,
                                back[0].max(back[1])
                            ),
                        );
                    }
                    sk.add_hem_on(edge, corners, l, g, *flip)?;
                }
                Ok(())
            })?;
            front.warn_hem_overruns(warning);
            build_picked(front, st, twice, warning)
        }
        FeatureKind::SheetFold { sketch, curve, a: _, b: _, angle, radius, position, flip, fixed, stays, side_as_before, body } => {
            let (i, a, b) =
                surface_fold_sheet(doc, st, &f.kind, f.component, f.sheet_by_order)?.ok_or_else(|| no_fold_sheet(st, sketch, curve, body))?;
            let mut front = SheetFront::open(doc, vals, f, st, i, Some("refold the sheet before folding it"))?;
            let ang = val(vals, angle, Kind::Angle)?;
            let rr = front.length_or(radius.as_ref(), |rule| rule.bend_radius)?;
            let sk = &front.sheet;
            // The side that stays is the fold's own, decided when it was made; a fold saved
            // before it kept one decides it as it was made (and keeps it once opened), by its
            // fixed point where it has one, wherever that point lies now.
            let stays = match stays {
                Some(side) => *side,
                None => {
                    let sheet_comp = st.body(&sk.body).map(|b| doc.model_body_component(b)).unwrap_or(f.component);
                    let m = relative_transform(doc, f.component, sheet_comp).unwrap_or(crate::IDENTITY);
                    let fixed_sheet = fixed.map(|p| apply_point(&m, p.0));
                    sk.fold_side(a, b, ang, rr, position, *flip, fixed_sheet, *side_as_before)?
                }
            };
            let markers = sk.fold_markers(a, b, ang, rr, *flip, stays)?;
            let sheet_body = sk.body.clone();
            front.keyed(PanelsBy::Fold([a, b]), |sk| sk.add_fold(a, b, ang, rr, position, *flip, stays))?;
            st.fold_runs.insert(f.id, crate::eval::FoldRun { body: sheet_body, a, b, radius: rr, markers });
            front.build(st)
        }
        FeatureKind::SheetJog { sketch, curve, a: _, b: _, offset, measure, angle, radius, position, flip, fixed, stays, body: _ } => {
            // The sketch line must still be a line; the sheet then takes it in its own frame.
            if let (Some(sk), Some(c)) = (sketch, curve) {
                let ss = st.sketch(sk.0).ok_or_else(|| DocError::Unknown(format!("sketch {sk}")))?;
                let ci = ss.sketch.curve_index(c).ok_or_else(|| DocError::Unknown(format!("curve `{c}`")))?;
                if !matches!(ss.sketch.segs(ci).as_slice(), [Seg2::Line { .. }]) {
                    return Err(DocError::Invalid("the jog line must be a sketch line".into()));
                }
            }
            let (i, a, b) = surface_fold_sheet(doc, st, &f.kind, f.component, f.sheet_by_order)?
                .ok_or_else(|| DocError::Invalid("the jog line must lie on a flat face of a sheet metal body".into()))?;
            let mut front = SheetFront::open(doc, vals, f, st, i, Some("refold the sheet before jogging it"))?;
            let off = val(vals, offset, Kind::Length)?;
            let ang = val(vals, angle, Kind::Angle)?;
            // The rule's radius at the sheet's own thickness, as Fold takes it.
            let rr = front.length_or(radius.as_ref(), |rule| rule.bend_radius)?;
            let step = crate::sheet_surface_jog::JogStep { offset: off, measure, angle: ang, radius: rr, position, flip: *flip };
            // The side that stays is the jog's own, decided when it was made.
            let stays = match stays {
                Some(side) => *side,
                None => {
                    let sheet_comp = st.body(&front.sheet.body).map(|b| doc.model_body_component(b)).unwrap_or(f.component);
                    let m = relative_transform(doc, f.component, sheet_comp).unwrap_or(crate::IDENTITY);
                    front.sheet.jog_side(a, b, step, fixed.map(|p| apply_point(&m, p.0)))?
                }
            };
            // Each of the two folds keys its new panels as a fold does, on the panel it folds and
            // along its own line, so the jog keys its own rather than through the front's.
            let mut made = |sk: &mut crate::SurfaceSheet, before: &crate::SurfaceSheet, line: [Vec3; 2]| {
                tag_panels(sk, Some(before), before.sheet.panels.len(), f.id, PanelsBy::Fold(line));
            };
            front.sheet.add_jog(a, b, step, stays, &mut made)?;
            front.build(st)
        }
        FeatureKind::SheetTab { sketch, profiles, body } => {
            let ss = st.sketch(sketch.0).ok_or_else(|| DocError::Unknown(format!("sketch {sketch}")))?.clone();
            let regions = solidcraft_sketch::merge_regions(&select_profiles(&ss, profiles)?);
            // The named sheet, else the one sheet with a face that takes the profile: which is never
            // a matter of the sheets' order, so a tab two sheets would take is refused.
            let candidates: Vec<usize> = match body {
                Some(n) => vec![
                    st.surface_sheets
                        .iter()
                        .position(|s| &s.body == n)
                        .ok_or_else(|| DocError::Invalid(crate::sheet::not_sheet_metal(n.as_ref())))?,
                ],
                None => (0..st.surface_sheets.len()).collect(),
            };
            let mut first_error = None;
            let mut took = Vec::new();
            for i in candidates {
                let Some(mut sk) = st.surface_sheets.get(i).cloned() else { continue };
                match sk.add_tab(&ss.plane, &regions) {
                    Ok(_) => took.push((i, sk)),
                    Err(e) => {
                        first_error.get_or_insert(e);
                    }
                }
            }
            match <[(usize, crate::SurfaceSheet); 1]>::try_from(took) {
                Ok([(i, sk)]) => {
                    st.surface_sheets.set(i, sk);
                    rebuild_surface_sheet(st, i)
                }
                Err(took) if !took.is_empty() => Err(DocError::Invalid(sheet::TAB_SEVERAL.into())),
                Err(_) => Err(first_error.unwrap_or_else(|| DocError::Invalid(sheet::TAB_OFF_SHEET.into()))),
            }
        }
        FeatureKind::SheetBead {
            sketch,
            curves,
            shape,
            depth,
            width,
            angle,
            crown_width,
            base_radius,
            crown_radius,
            end_length,
            margin,
            flip,
            body,
        } => {
            if !matches!(shape.as_deref(), None | Some("trapezoid")) {
                return Err(DocError::Invalid(format!(
                    "not supported yet: a bead of shape {:?} (only \"trapezoid\")",
                    shape.as_deref().unwrap_or_default()
                )));
            }
            let ss = st.sketch(sketch.0).ok_or_else(|| DocError::Unknown(format!("sketch {sketch}")))?.clone();
            if curves.is_empty() || curves.len() > crate::sheet_surface_bead::MAX_BEADS {
                return Err(DocError::Invalid(format!("a bead feature needs 1…{} centrelines", crate::sheet_surface_bead::MAX_BEADS)));
            }
            let mut lines = Vec::with_capacity(curves.len());
            for id in curves {
                let ci = ss.sketch.curve_index(id).ok_or_else(|| DocError::Unknown(format!("curve `{id}`")))?;
                match ss.sketch.segs(ci).as_slice() {
                    [Seg2::Line { a, b }] => lines.push((id, ss.plane.to_world(*a), ss.plane.to_world(*b))),
                    _ => return Err(DocError::Invalid(format!("not supported yet: a bead along `{id}`, which is not a straight line"))),
                }
            }
            // A bead is a form on a planar panel of a sheet: the named sheet's, else the one sheet
            // with a planar panel the first centreline lies on. Which is never a matter of the
            // sheets' order, so a centreline two sheets would take is refused.
            let Some(&(_, a0, b0)) = lines.first() else {
                return Err(DocError::Invalid("a bead feature needs a centreline".into()));
            };
            // A line of the sketch on sheet `s`, read from the sketch's component into the sheet's
            // (its body's), as a fold's line is.
            let source = doc.feature(sketch.0).map(|x| x.component).unwrap_or(f.component);
            let on = |s: &crate::SurfaceSheet, a: Vec3, b: Vec3| {
                let comp = st.body(&s.body).map(|m| doc.model_body_component(m)).unwrap_or(source);
                let m = relative_transform(doc, source, comp).unwrap_or(crate::IDENTITY);
                let (origin, normal) = (crate::apply_point(&m, ss.plane.origin), crate::apply_vector(&m, ss.plane.normal()));
                s.bead_line(origin, normal, crate::apply_point(&m, a), crate::apply_point(&m, b))
            };
            let i = match body {
                Some(n) => {
                    st.surface_sheets.iter().position(|s| &s.body == n).ok_or_else(|| DocError::Invalid(crate::sheet::not_sheet_metal(n.as_ref())))?
                }
                None => {
                    let on: Vec<usize> =
                        (0..st.surface_sheets.len()).filter(|&i| st.surface_sheets.get(i).is_some_and(|s| on(s, a0, b0).is_ok())).collect();
                    match on.as_slice() {
                        [i] => *i,
                        [] => return Err(DocError::Invalid("a bead's centreline must lie on a planar panel of a sheet".into())),
                        _ => return Err(DocError::Invalid("a bead's centreline lies on more than one sheet: name the sheet with `body`".into())),
                    }
                }
            };
            let mut front = SheetFront::open(doc, vals, f, st, i, Some("refold the sheet before adding beads"))?;
            let rv = front.rule()?;
            let t = front.sheet.sheet.thickness;
            let d = val(vals, depth, Kind::Length)?;
            let w = val(vals, width, Kind::Length)?;
            let a = match (angle, crown_width) {
                (Some(_), Some(_)) => return Err(DocError::Invalid("a bead takes its flanks' angle or its crown width, not both".into())),
                (Some(e), None) => val(vals, e, Kind::Angle)?,
                (None, Some(e)) => {
                    let c = val(vals, e, Kind::Length)?;
                    solidcraft_feature_sheet_metal::bead_flank_angle(d, w, c)
                        .map_err(|_| DocError::Invalid(format!("a bead's crown width ({c}) must be at least 0 and less than its width ({w})")))?
                }
                (None, None) => std::f64::consts::FRAC_PI_4,
            };
            let or = |e: &Option<crate::Expr>, default: f64| -> Result<f64> {
                match e {
                    Some(e) => val(vals, e, Kind::Length),
                    None => Ok(default),
                }
            };
            let (rb, rc) = (or(base_radius, rv.bend_radius)?, or(crown_radius, rv.bend_radius)?);
            let (el, m) = (or(end_length, 3.0 * d)?, or(margin, 3.0 * t)?);
            if front.sheet.beads.len().saturating_add(lines.len()) > crate::sheet_surface_bead::MAX_BEADS {
                return Err(DocError::Invalid(format!("a sheet takes at most {} beads", crate::sheet_surface_bead::MAX_BEADS)));
            }
            let sk = &mut front.sheet;
            let mut notes = Vec::new();
            for (curve, pa, pb) in lines {
                let (panel, qa, qb, far) = on(sk, pa, pb)?;
                let bead = crate::SurfaceBead {
                    feature: f.id,
                    curve: curve.clone(),
                    panel,
                    a: qa,
                    b: qb,
                    // Out of the face it is sketched on; with `flip`, out of the other one.
                    far: far != *flip,
                    depth: d,
                    width: w,
                    angle: a,
                    base_radius: rb,
                    crown_radius: rc,
                    end_length: el,
                };
                sk.check_new_bead(&bead, m, &mut notes)?;
                sk.beads.push(bead);
            }
            notes.dedup();
            if !notes.is_empty() {
                append_warning(warning, notes.join("; "));
            }
            front.build(st)
        }
        FeatureKind::SheetUnfold { body, refold, fixed } => {
            let i = feature_sheet(doc, st, f)?.ok_or_else(|| match body {
                Some(_) => no_sheet(body),
                None => DocError::Invalid(if *refold { sheet::no_unfolded_sheet() } else { "no sheet metal body to unfold".into() }),
            })?;
            if let Some(sk) = st.surface_sheets.get_mut(i) {
                // The panel at `fixed` stays where it is: the flat lies in its plane from now on.
                if let (Some(at), false) = (fixed, *refold) {
                    sk.hold_flat_at(at.0).ok_or_else(|| DocError::Invalid("the fixed point lies on no flat panel of the sheet".into()))?;
                }
                sk.unfolded = !*refold;
            }
            rebuild_surface_sheet(st, i)
        }
        // Convert (#6748): the body becomes the folded sheet, and the model keeps the sheet.
        // Convert takes every face of the body but the skipped ones, or the faces picked and
        // every face a picked bend joins to them, however thin the body: each is a panel, and
        // the faces picked to engrave are engravings of the panels round them. Recognize alone
        // reads a body that is sheet metal already, one side of it.
        FeatureKind::SheetSurfaceConvert { body, rule, bends, skip, engrave, direction, keep_body, panel_clearance } => {
            let skip: Vec<Vec3> = skip.iter().map(|p| p.0).collect();
            let engrave: Vec<Vec3> = engrave.iter().map(|p| p.0).collect();
            let faces = crate::SheetFaces::AllBut(&skip);
            convert_to_sheet(doc, vals, f, st, warning, body, rule, bends, faces, &engrave, direction, Some(*keep_body), *panel_clearance)
        }
        FeatureKind::SheetConvert { body, face, faces, rule, bends, engrave, direction, keep_body, panel_clearance } => {
            let picked: Vec<Vec3> = std::iter::once(face.0).chain(faces.iter().map(|p| p.0)).collect();
            let engrave: Vec<Vec3> = engrave.iter().map(|p| p.0).collect();
            let faces = crate::SheetFaces::Picked(&picked);
            convert_to_sheet(doc, vals, f, st, warning, body, rule, bends, faces, &engrave, direction, Some(*keep_body), *panel_clearance)
        }
        FeatureKind::SheetRecognize { body, face, skip, bends, rule, keep_radii } => {
            let skip: Vec<Vec3> = skip.iter().map(|p| p.0).collect();
            let faces = crate::SheetFaces::Sheet { face: face.as_ref().map(|p| p.0), skip: &skip, keep_radii: *keep_radii };
            convert_to_sheet(doc, vals, f, st, warning, body, rule, bends, faces, &[], "", None, false)
        }
        _ => Err(DocError::Invalid(format!("{} is not a sheet metal feature", f.name))),
    }
}

/// The tool's depth along the sketch normal (from `source`), the roundoff of that depth and the
/// tool's current footprint where it differs from the profile: from its current unmodified
/// extrusion caps, including placement, else from its exact record proving it a uniform prism
/// along the normal (a To Object tool trimmed by the body it runs to, whose boolean leaves no
/// extrusion faces: its section is its footprint). Tessellation can drift in thickness at
/// distant coordinates and cannot certify a slab.
fn sheet_tool_span(body: &Body, source: &Plane) -> Option<(f64, f64, f64, Option<(Plane, Region2)>)> {
    extrusion_tool_span(body, source).or_else(|| {
        let prism = kernel::certified_prism_section(body, source).ok().flatten()?;
        (prism.tolerance <= 1e-7).then_some((prism.lo, prism.hi, prism.tolerance, Some((*source, prism.region))))
    })
}

/// [`sheet_tool_span`] from the tool's extrusion caps.
fn extrusion_tool_span(body: &Body, source: &Plane) -> Option<(f64, f64, f64, Option<(Plane, Region2)>)> {
    use kernel::FaceSource;
    #[derive(PartialEq)]
    enum Signature<'a> {
        Raw(&'a Region2),
        Certified(&'a [String], &'a [Vec<String>]),
    }
    let sources = body.face_sources()?;
    if sources.len() != body.face_count() || sources.len() > 16_384 {
        return None;
    }
    let n = source.normal();
    let mut family = None;
    let mut caps = [None, None];
    let mut projection_roundoff: f64 = 0.0;
    let mut footprint = None;
    for (index, entry) in sources.iter().enumerate() {
        let (group, cap) = match entry.as_ref()? {
            FaceSource::ExtrudeSide { .. } => (None, None),
            FaceSource::ExtrudeCap { high, region, plane } => (None, Some((*high, *plane, Signature::Raw(region)))),
            FaceSource::CertifiedExtrudeSide { producer, sketch, .. } => (Some((*producer, *sketch)), None),
            FaceSource::CertifiedExtrudeCap { producer, sketch, high, outer, holes, plane } => {
                (Some((*producer, *sketch)), Some((*high, *plane, Signature::Certified(outer, holes))))
            }
            _ => return None,
        };
        match family {
            None => family = Some(group),
            Some(previous) if previous != group => return None,
            _ => {}
        }
        if let Some((high, plane, signature)) = cap {
            if high && let Signature::Raw(region) = &signature {
                footprint = Some((plane, (*region).clone()));
            }
            let valid = |p: &Plane| {
                p.origin.is_finite()
                    && p.x.is_finite()
                    && p.y.is_finite()
                    && (p.x.len2() - 1.0).abs() <= 1e-10
                    && (p.y.len2() - 1.0).abs() <= 1e-10
                    && p.x.dot(p.y).abs() <= 1e-10
                    && p.normal().cross(n).len() <= 1e-10
            };
            let current = body.planar_face(index)?;
            if !valid(&plane) || !valid(&current) {
                return None;
            }
            // Bound floating point projection separately from model geometry tolerance.
            let roundoff = 128.0 * f64::EPSILON * (plane.origin.len() + current.origin.len() + source.origin.len()).max(1.0);
            // The cap's current point lies off the recorded plane by the noise of evaluating
            // its edges, which its fitted tilt shows across the distance between the two points
            // (8e-12 over 2.4 mm on a 45° flange's drill, #1255; none on axis-aligned caps).
            let noise = current.normal().cross(n).len() * (current.origin - plane.origin).len();
            if roundoff > 1e-7 || (current.origin - plane.origin).dot(n).abs() > roundoff + noise {
                return None;
            }
            projection_roundoff = projection_roundoff.max(roundoff);
            let distance = (plane.origin - source.origin).dot(n);
            if !distance.is_finite() || caps[usize::from(high)].is_some() {
                return None;
            }
            caps[usize::from(high)] = Some((distance, signature));
        }
    }
    let [Some((low, low_signature)), Some((high, high_signature))] = caps else { return None };
    (low_signature == high_signature && low != high).then_some((low.min(high), low.max(high), projection_roundoff, footprint))
}

/// What an untapered extrude cut (or intersect) machines into a sheet.
struct ExtrudeCut {
    plane: Plane,
    /// The profile as extruded: moved, where the extrude has a Profile Offset.
    regions: Vec<Region2>,
    /// The sides of a moved profile, each with a side it was drawn as (see
    /// [`solidcraft_sketch::OffsetRegions`]).
    moved: Option<Vec<(Seg2, Seg2)>>,
    /// The outlines of the sketch's text: the sheet remembers where its letters went.
    text: Vec<Seg2>,
    operation: Operation,
}

impl ExtrudeCut {
    /// The sides of the profile, each where the cut has it and as it was drawn: the same, but for
    /// a moved profile.
    fn sides(&self) -> impl Iterator<Item = (Seg2, Seg2)> + '_ {
        let as_drawn = self.regions.iter().filter(|_| self.moved.is_none()).flat_map(|r| r.loops()).flat_map(|l| &l.segs).map(|s| (*s, *s));
        as_drawn.chain(self.moved.iter().flatten().copied())
    }

    /// The regions of the cut that are letters of the sketch's text, with their counters: those
    /// whose outline was drawn as text, wherever a Profile Offset moved it.
    fn letters(&self) -> Option<(Plane, Vec<Region2>)> {
        if self.operation != Operation::Cut || self.text.is_empty() || self.text.len() > MAX_TEXT_CURVES {
            return None;
        }
        let letters = match &self.moved {
            None => sheet::letters_among(&self.regions, &self.text, MAX_LABELS),
            Some(moved) => {
                let drawn = |r: &Region2| Loop2 { segs: r.outer.segs.iter().flat_map(|s| crate::lineage::drawn_pieces(moved, s)).collect() };
                let outlines: Vec<Loop2> = self.regions.iter().map(drawn).collect();
                sheet::loops_of_text(&outlines, &self.text).take(MAX_LABELS).filter_map(|i| self.regions.get(i).cloned()).collect()
            }
        };
        (!letters.is_empty()).then_some((self.plane, letters))
    }
}

/// The sketch plane, regions and text of `f`'s extrude; None for any other feature, a tapered
/// extrude or a missing sketch. `moved` gives the profile its Profile Offset made of the drawn
/// regions it is handed.
fn extrude_cut(
    vals: &BTreeMap<String, Value>,
    st: &ModelState,
    f: &Feature,
    moved: impl FnOnce(&crate::Extent, &[Region2]) -> Result<Option<solidcraft_sketch::OffsetRegions>>,
) -> Result<Option<ExtrudeCut>> {
    let FeatureKind::Extrude { sketch, profiles, operation, extent, thin, .. } = &f.kind else { return Ok(None) };
    // A thin extrude's wall follows open curves, which have no closed profile to read here: the generic path takes it.
    if thin.is_some() {
        return Ok(None);
    }
    if extent.taper.as_deref().map(|e| val(vals, e, Kind::Angle)).transpose()?.is_some_and(|t| t != 0.0)
        || extent.taper2.as_deref().map(|e| val(vals, e, Kind::Angle)).transpose()?.is_some_and(|t| t != 0.0)
    {
        return Ok(None);
    }
    let Some(ss) = st.sketch(sketch.0) else { return Ok(None) };
    let drawn = solidcraft_sketch::merge_regions(&select_profiles(ss, profiles)?);
    let (regions, moved) = match moved(extent, &drawn)? {
        Some(moved) => (moved.regions, Some(moved.drawn)),
        None => (drawn, None),
    };
    let text: Vec<Seg2> = ss
        .sketch
        .links
        .iter()
        .filter(|l| matches!(l.source, solidcraft_sketch::LinkSource::Text { .. }))
        .flat_map(|l| ss.sketch.link_curves(&l.id))
        .flat_map(|ci| ss.sketch.exact_segs(ci).unwrap_or_else(|| ss.sketch.segs(ci)))
        .collect();
    Ok(Some(ExtrudeCut { plane: ss.plane, regions, moved, text, operation: *operation }))
}

/// The sketch of `f`, an extrude cut, with its plane and the sides it cuts along (see
/// [`extrude_cut`]): what names the walls a cut across a bend leaves (see
/// `sheet_surface_cuts::CutSketch`). None for any other feature.
pub(super) fn cut_sketch(vals: &BTreeMap<String, Value>, st: &ModelState, f: &Feature) -> Option<crate::sheet_surface_cuts::CutSketch> {
    // Asked first: the profile of any other extrude would be worked out for nothing.
    let FeatureKind::Extrude { sketch, operation: Operation::Cut, .. } = &f.kind else { return None };
    let cut = extrude_cut(vals, st, f, |extent, drawn| offset_profile(vals, extent, drawn, false, &mut None))
        .ok()
        .flatten()
        .filter(|c| c.operation == Operation::Cut)?;
    Some(crate::sheet_surface_cuts::CutSketch { feature: f.id, sketch: st.sketch(sketch.0)?.clone(), plane: cut.plane, sides: cut.sides().collect() })
}

/// Whether body `b` takes part in feature `f`, as `apply_traced_with` picks the bodies a boolean
/// changes: the feature's own `targets`, else its explicit participants (`*` for all),
/// else the bodies of its component and what it made itself. A sheet made from surfaces is one
/// body among them: a cut aimed at another component's body, or at bodies it names, leaves it be.
fn takes_part(f: &Feature, targets: &[String], b: &ModelBody) -> bool {
    let targets: &[String] = if targets.is_empty() { &f.participants } else { targets };
    let all = targets.len() == 1 && targets.first().is_some_and(|t| t == "*");
    all || if targets.is_empty() { b.component == f.component || b.feature == f.id } else { targets.contains(&b.name) }
}

/// What an extrude cut takes from the sheets made from surfaces it reaches, of the bodies it takes
/// part in (see [`takes_part`]), read straight into their outlines (#6748): each tool is a prism
/// square through the full thickness of each flat panel it cuts, with its box clear of all
/// other sheet material. A folded sheet can have several parallel panels in that path.
/// Reading the footprint gives what the cut takes in space without cutting a body the sheet
/// builds again. What lies inside a footprint (a letter's counter) stays, a
/// loose piece. A footprint through the panel's outline takes what it covers of the panel, the
/// curves of both kept as drawn; a piece it parts from the panel stays, a loose piece. The
/// sheets' bodies cut; none, and nothing changed, for any other cut, which the generic path
/// takes.
pub(super) fn surface_prism_cut(
    f: &Feature,
    vals: &BTreeMap<String, Value>,
    st: &mut ModelState,
    tools: &[Body],
    targets: &[String],
    constructor: Option<&ExtrudeConstructor>,
) -> Result<Vec<String>> {
    // Without its constructor the extrusion's own profile is not at hand: one that is moved is left
    // to the body's cut. An offset of zero, or of less than sides are told apart by, moves nothing.
    if constructor.is_none()
        && let FeatureKind::Extrude { extent, .. } = &f.kind
        && extent.profile_offset.as_deref().map(|e| val(vals, e, Kind::Length)).transpose()?.is_some_and(solidcraft_sketch::moves_profile)
    {
        return Ok(Vec::new());
    }
    let Some(cut) = extrude_cut(vals, st, f, |_, _| Ok(constructor.and_then(|c| c.moved.clone())))? else { return Ok(Vec::new()) };
    if cut.operation != Operation::Cut || tools.is_empty() || tools.len() > 10_000 {
        return Ok(Vec::new());
    }
    let n = cut.plane.normal();
    // The tools' span along the sketch's normal, one for all of them, and each footprint: the
    // tools' own, else the sketch's profiles.
    // The extrusion's own interval where it was built on the sketch's plane.
    let mut span: Option<(f64, f64)> =
        constructor.filter(|c| c.plane == cut.plane).map(|c| (c.interval.0.min(c.interval.1), c.interval.0.max(c.interval.1)));
    let mut footprints: Option<Vec<(Plane, Region2)>> = if span.is_some() { None } else { Some(Vec::with_capacity(tools.len())) };
    let read_tools = footprints.is_some();
    for tool in tools.iter().filter(|_| read_tools) {
        let Some((lo, hi, _, footprint)) = sheet_tool_span(tool, &cut.plane) else { return Ok(Vec::new()) };
        if span.is_some_and(|(a, b)| (a - lo).abs() > 1e-7 || (b - hi).abs() > 1e-7) {
            return Ok(Vec::new());
        }
        span = Some((lo, hi));
        match (footprint, footprints.as_mut()) {
            (Some(fp), Some(list)) => list.push(fp),
            _ => footprints = None,
        }
    }
    let Some((lo, hi)) = span else { return Ok(Vec::new()) };
    let footprints = footprints.unwrap_or_else(|| cut.regions.iter().map(|r| (cut.plane, r.clone())).collect());
    // Each footprint's prism's box.
    let spans: Vec<(f64, f64, Plane, Region2, Option<Aabb3>)> = footprints
        .into_iter()
        .map(|(plane, region)| {
            let mut b = Aabb3::EMPTY;
            for s in [lo, hi] {
                // The footprint carried along the normal onto the level `s`, an affine map: its box
                // there holds it (see [`crate::sheet_surface_cuts::loop_box_in`]).
                let onto = |q: Vec2| {
                    let w = plane.to_world(q);
                    w + n * (s - (w - cut.plane.origin).dot(n))
                };
                b = b.union(&crate::sheet_surface_cuts::loop_box_in(&region.outer, onto));
            }
            (lo, hi, plane, region, Some(b.inflated(1e-6)))
        })
        .collect();
    // The cut's sketch: the curves its holes' walls are named after (see `SurfaceSheet::name_hole`).
    let cut_sketch = match &f.kind {
        FeatureKind::Extrude { sketch, .. } => st.sketch(sketch.0),
        _ => None,
    };
    let mut plans: Vec<(usize, crate::SurfaceSheet)> = Vec::new();
    for (i, sk) in st.surface_sheets.iter().enumerate() {
        let Some(mb) = st.body(&sk.body) else { continue };
        // A body kept as it was saved is cut itself.
        if sk.kept_as_saved.is_some() || !takes_part(f, targets, mb) {
            continue;
        }
        let body_box = exact_box(&mb.body);
        let reaching: Vec<_> = spans.iter().filter(|s| !boxes_apart(&s.4, &body_box)).collect();
        if reaching.is_empty() {
            continue;
        }
        let Some((panels, boxes)) = sk.pieces_in_space() else { return Ok(Vec::new()) };
        let t = sk.thickness;
        let tol = 1e-7;
        let mut out = sk.clone();
        for (lo, hi, plane, region, tool_box) in reaching {
            // The panels the tool goes square through.
            let mut found: Vec<(usize, Region2, Rigid3, bool)> = Vec::new();
            for (p, frame, own) in &panels {
                if frame.z.cross(n).len() > 1e-9 {
                    continue;
                }
                let s0 = (frame.shift - cut.plane.origin).dot(n);
                let s1 = s0 + t * frame.z.dot(n);
                if !(*lo <= s0.min(s1) + tol && *hi >= s0.max(s1) - tol) {
                    continue;
                }
                let inv = frame.inverse();
                let chart = |q: Vec2| {
                    let w = inv.point(plane.to_world(q));
                    Vec2::new(w.x, w.y)
                };
                let mapped = crate::sheet_surface_convert::rigid_region(region, chart);
                let outline = Region2 { outer: mapped.outer.clone(), holes: Vec::new() };
                // Clear inside the panel's material, a hole of it; else through its outline or a
                // hole of it where it covers some of that material, and beside the panel where
                // it covers none.
                let clear = crate::sheet_surface::holds_clear(own, &outline);
                if !clear {
                    match kernel::planar_regions_boolean(std::slice::from_ref(own), std::slice::from_ref(&outline), kernel::BoolOp::Intersect, tol) {
                        Ok(on) if on.iter().map(Region2::area).sum::<f64>() > 1e-9 => {}
                        Ok(_) => continue,
                        // The boolean failing leaves the cut to the body's own, the 3D path, as
                        // each `Ok(Vec::new())` here does. That is the conservative choice, not an
                        // equivalent one: the body's cut brings the panel's curves back as splines
                        // fitted to them, which is what this path exists to avoid.
                        Err(_) => return Ok(Vec::new()),
                    }
                }
                // A footprint across several pieces of an unfolded sheet is left to the body's cut.
                if (sk.unfolded && !found.is_empty()) || found.iter().any(|(other, ..)| other == p) {
                    return Ok(Vec::new());
                }
                found.push((*p, mapped, *frame, clear));
            }
            // Only the full-thickness panels may meet the tool's box. In particular, a tool
            // that might reach a bend or stop partway through another panel needs the 3D path.
            if found.is_empty() || boxes.iter().any(|(k, b)| !found.iter().any(|(p, ..)| *k == Some(*p)) && !boxes_apart(tool_box, &Some(*b))) {
                return Ok(Vec::new());
            }
            for (p, mapped, frame, clear) in found {
                let near = |r: &Region2| {
                    let (a, b) = (crate::sheet_surface_cuts::loop_box(&r.outer), crate::sheet_surface_cuts::loop_box(&mapped.outer));
                    !(a.max.x < b.min.x || b.max.x < a.min.x || a.max.y < b.min.y || b.max.y < a.min.y)
                };
                if out.recesses.iter().any(|r| r.panel == p && near(&r.region))
                    || out.countersinks.iter().any(|c| c.panel == p && near(&Region2 { outer: c.outer_loop(), holes: Vec::new() }))
                    || out.loose.iter().any(|l| l.panel == p && near(&l.region))
                    || !out.sheet.cuts.is_empty()
                {
                    return Ok(Vec::new());
                }
                // What an overlap at a corner runs on past the panel's outline is metal the outline
                // doesn't hold: the body's cut keeps what is taken of it as a cut of the sheet's.
                let material: Vec<Region2> = panels.iter().filter(|(k, ..)| *k == p).map(|(_, _, own)| own.clone()).collect();
                let outline = Region2 { outer: mapped.outer.clone(), holes: Vec::new() };
                if crate::sheet_surface_cuts::cuts_overlap(sk, p, &material, &outline, tol).unwrap_or(true) {
                    return Ok(Vec::new());
                }
                if !clear {
                    // Through the panel's outline: the panel less the footprint, by the planar
                    // boolean, keeps the panel's curves and the tool's as drawn, where the body's cut
                    // brings both back as splines fitted to them. A piece it parts from the panel
                    // stays, a loose piece, as the body's cut reads it; pieces that each hold a joint
                    // are left to the body's cut, which keeps the panel whole. A bore runs in from the
                    // panel's edge, which the cut moves: the body's cut reads what it leaves of one.
                    if out.bores.iter().any(|b| b.panel == p) {
                        return Ok(Vec::new());
                    }
                    let Ok((kept, origins, parted, ended)) =
                        crate::sheet_surface_cuts::left_of_panel(sk, &out, p, std::slice::from_ref(&mapped), tol)
                    else {
                        return Ok(Vec::new());
                    };
                    out.set_panel_region(p, kept, origins)?;
                    out.kept_ends.retain(|end| !ended.contains(end));
                    out.loose.extend(parted.into_iter().map(|region| crate::Loose { panel: p, region }));
                    continue;
                }
                let mut origins = out.panel_origins(p);
                let Some(panel) = out.sheet.panels.get_mut(p) else { return Ok(Vec::new()) };
                if !crate::sheet_surface::holds_clear(&panel.region, &Region2 { outer: mapped.outer.clone(), holes: Vec::new() }) {
                    return Ok(Vec::new());
                }
                let hole = mapped.outer.ccw().reversed();
                if sheet::FlatWork::new().charge_history(
                    hole.segs
                        .len()
                        .checked_mul(std::mem::size_of::<Option<Vec<crate::sheet_surface::ConvertedEdge>>>())
                        .and_then(|n| n.checked_add(std::mem::size_of::<Vec<Option<Vec<crate::sheet_surface::ConvertedEdge>>>>())),
                ) {
                    origins.holes.push(vec![None; hole.segs.len()]);
                } else {
                    origins = crate::sheet_surface::RegionOrigins::default();
                }
                panel.region.holes.push(hole.clone());
                let holder = panel.name.clone();
                out.remember_panel_origins(p, origins);
                out.loose.extend(mapped.holes.iter().map(|h| crate::Loose { panel: p, region: Region2 { outer: h.ccw(), holes: Vec::new() } }));
                // Its walls are named after the curves of the cut's profiles they lie on, read in the
                // sketch's plane, which is parallel to the panel (the cut goes square through both),
                // not the tool's footprint, which lies on its cap when it cuts through all or both ways.
                if let Some(ss) = cut_sketch {
                    let inv = frame.inverse();
                    let chart = |q: Vec2| {
                        let w = inv.point(cut.plane.to_world(q));
                        Vec2::new(w.x, w.y)
                    };
                    out.name_hole_sides(&holder, &hole, f.id, ss, cut.sides(), &chart);
                }
            }
        }
        crate::sheet_surface_cuts::keep_overhangs(sk, &mut out, tol).map_err(|e| DocError::Invalid(e.to_string()))?;
        plans.push((i, out));
    }
    let letters = cut.letters();
    let mut handled = Vec::with_capacity(plans.len());
    for (i, mut sk) in plans {
        if let Some(flat) = letters.as_ref().and_then(|(plane, regions)| sk.flat_of(plane, regions)) {
            sk.labels.extend(flat);
        }
        handled.push(sk.body.clone());
        st.surface_sheets.set(i, sk);
        rebuild_surface_sheet(st, i)?;
    }
    Ok(handled)
}

/// Refuses a tapered extrude cut (or intersect) that changes a sheet made from surfaces it targets
/// (#6748) where the sheet can't keep it:
///
/// - a cut that stops inside a flat panel's thickness: a cap of the extrude (an end of the
///   interval `constructor` says it was drawn over) lies strictly between the faces of a flat
///   panel parallel to its plane, in a panel a tool reaches by their exact boxes. Its walls are
///   not square to the sheet, and read back only its floor would show: the panel would keep a
///   pocket at its floor's size;
/// - an intersect: what it keeps has walls that are not square to the sheet.
///
/// Any other tapered cut goes on to the reader as an untapered one does (see
/// `sheet_surface_cuts`): one through the sheet has walls from face to face, and the reader cuts
/// it as its shadow, square through as a shop cuts it, as it cuts a hole at a slant. A cut beside
/// the sheet changes nothing. Where the extrude's interval isn't known, a cut is refused wherever
/// it changes the sheet.
pub(super) fn surface_taper_refused(
    st: &ModelState,
    tools: &[Body],
    constructor: Option<&ExtrudeConstructor>,
    targets: &[String],
    op: Operation,
) -> Result<()> {
    let all = targets.len() == 1 && targets.first().is_some_and(|t| t == "*");
    let reach: Vec<Option<Aabb3>> = tools.iter().map(exact_box).collect();
    for sk in st.surface_sheets.iter().filter(|sk| all || targets.is_empty() || targets.contains(&sk.body)) {
        let Some(mb) = st.body(&sk.body) else { continue };
        if op == Operation::Cut && constructor.is_some_and(|c| !stops_inside(sk, &reach, &c.plane, c.interval)) {
            continue;
        }
        super::sheet_boolean_unchanged(&mb.body, tools, op)?;
    }
    Ok(())
}

/// Whether an extrude drawn on `plane` over `interval` (along the plane's normal) stops inside a
/// flat panel of `sk` that a tool reaches (`reach`: the tools' boxes): a cap of it strictly between
/// the panel's faces, parallel to them. Past a rounding of the numbers its depths come from, a cap
/// within a few units in the last place of a face is on it (see [`surface_thin_layer_refused`]).
/// Where the sheet's pieces can't be placed, it is taken to stop inside one.
fn stops_inside(sk: &crate::SurfaceSheet, reach: &[Option<Aabb3>], plane: &Plane, interval: (f64, f64)) -> bool {
    let Some((panels, boxes)) = sk.pieces_in_space() else { return true };
    let n = plane.normal();
    let t = sk.thickness;
    panels.iter().any(|(p, frame, _)| {
        if frame.z.cross(n).len() > 1e-9 {
            return false;
        }
        // The panel's faces along the normal.
        let s0 = (frame.shift - plane.origin).dot(n);
        let s1 = s0 + t * frame.z.dot(n);
        let (p0, p1) = (s0.min(s1), s0.max(s1));
        let ulps = 4.0 * f64::EPSILON * (frame.shift.len() + plane.origin.len() + interval.0.abs() + interval.1.abs() + t);
        [interval.0, interval.1].into_iter().any(|cap| cap - p0 > ulps && p1 - cap > ulps)
            && boxes.iter().any(|(k, b)| *k == Some(*p) && reach.iter().any(|r| !boxes_apart(r, &Some(*b))))
    })
}

/// What the drills of hole feature `f` take from the sheets made from surfaces they reach, of the
/// bodies the hole cuts (see [`takes_part`]) (#6748): a drill square across a flat panel, through
/// its thickness and clear inside its material, is a round hole in its outline; one along a flat
/// panel, inside its thickness, a bore of it (see [`crate::sheet::SheetBore`]), which takes of the
/// panel all that the drill's whole width does, at a slanted rim too (#41520). Each drill must
/// meet one panel so and nothing else of the sheet. The sheets' bodies drilled; none, and nothing
/// changed, for any other hole, which the generic path takes.
pub(super) fn surface_hole_cut(f: &Feature, st: &mut ModelState, tools: &[super::HoleTool]) -> Result<Vec<String>> {
    if tools.is_empty() || tools.len() > 10_000 {
        return Ok(Vec::new());
    }
    let mut drills = Vec::with_capacity(tools.len());
    for tool in tools {
        // A drill meets a panel by what the tool holds whole, and reaches all its cylinder may.
        let Some(PrimitivePrism::Cylinder { base, axis, radius, height, reach, part }) = tool.prism else { return Ok(Vec::new()) };
        let role = tool.point_role.as_ref().map(|point| format!("{point}:{part}"));
        // Where the tool holds its cylinder whole only up to `height`, material having been left out
        // of it past there.
        let left_out = reach > height + 1e-7;
        drills.push((base, axis, radius, height, drill_box(base, axis, radius, reach), role, left_out));
    }
    let mut plans: Vec<(usize, crate::SurfaceSheet)> = Vec::new();
    for (i, sk) in st.surface_sheets.iter().enumerate() {
        let Some(mb) = st.body(&sk.body) else { continue };
        // A hole has no targets of its own: its participants, else its component's bodies.
        // A body kept as it was saved is drilled itself.
        if sk.kept_as_saved.is_some() || !takes_part(f, &[], mb) {
            continue;
        }
        let body_box = exact_box(&mb.body);
        let reaching: Vec<_> = drills.iter().filter(|d| !boxes_apart(&d.4, &body_box)).collect();
        if reaching.is_empty() {
            continue;
        }
        let Some((panels, boxes)) = sk.pieces_in_space() else { return Ok(Vec::new()) };
        let t = sk.thickness;
        let tol = 1e-7;
        let mut out = sk.clone();
        for &(base, axis, radius, height, reach, ref role, left_out) in reaching {
            let mut found: Option<(usize, bool, Vec3, Vec3, (f64, f64), (f64, f64))> = None;
            for (p, frame, own) in &panels {
                let inv = frame.inverse();
                let (b, a) = (inv.point(base), inv.vector(axis));
                let Some(a) = a.normalized() else { return Ok(Vec::new()) };
                let across = a.z.abs() >= 1.0 - 1e-9;
                let mut span = (height.min(0.0), height.max(0.0));
                // How far a bore along the panel runs on past each end of `span`: a hair where the
                // panel's material ends there, so its end is no face of the panel's rim; none where
                // the drill ends inside the material (a blind hole's floor), which is as deep as drilled.
                let mut past = (0.0, 0.0);
                let meets = if across {
                    let (z0, z1) = (b.z.min(b.z + a.z * height), b.z.max(b.z + a.z * height));
                    let through = z0 <= tol && z1 >= t - tol && {
                        let circle = Region2 { outer: Loop2::circle(Vec2::new(b.x, b.y), radius), holes: Vec::new() };
                        crate::sheet_surface::holds_clear(own, &circle)
                    };
                    if own.contains(Vec2::new(b.x, b.y)) && !through {
                        return Ok(Vec::new());
                    }
                    through
                } else if a.z.abs() <= 1e-9 {
                    // Along the panel: through the panel's material, inside its thickness.
                    // A drill clear of the panel's slab meets nothing of it: one square across
                    // the base, beside a flange standing on it, runs along the flange's plane.
                    let (b2, a2) = (Vec2::new(b.x, b.y), Vec2::new(a.x, a.y));
                    let clear = b.z - radius > t + tol || b.z + radius < -tol;
                    let material = crate::sheet_surface_convert::extent_across(own, (b2, a2));
                    let within = b.z - radius > tol && b.z + radius < t - tol;
                    // The rims its whole width meets, not only those its axis crosses: at a slanted
                    // one a side of the drill leaves the material later than its axis (#41520), and a
                    // drill whose axis runs beside the panel may still cut into it. One that opens
                    // through a face of the panel goes the general way, as its axis alone tells.
                    let hair = t * 1e-2;
                    let band = if within && !clear {
                        let outline = own.loops().flat_map(|l| &l.segs);
                        panel_drill::stretches_in_band(outline, b2, a2, radius - panel_drill::SIDE_SLACK, hair * 0.25)
                    } else {
                        Vec::new()
                    };
                    let bore = if clear { None } else { panel_drill::bore_along(span, material, &band, hair) };
                    if bore.is_some() && !within {
                        return Ok(Vec::new());
                    }
                    // Past the material left out of the tool, the tool takes what is left of the
                    // slanted rim it comes out of, which no one cylinder says.
                    if bore.is_some() && left_out && panel_drill::rim_passes(height, material.map(|(_, s1)| s1), &band) {
                        return Ok(Vec::new());
                    }
                    if let Some(bore) = &bore {
                        (span, past) = (bore.at, bore.past);
                    }
                    bore.is_some()
                } else {
                    false
                };
                if meets {
                    if found.is_some() {
                        return Ok(Vec::new());
                    }
                    found = Some((*p, across, b, a, span, past));
                }
            }
            let Some((p, across, b, a, (u0, u1), (p0, p1))) = found else { return Ok(Vec::new()) };
            if boxes.iter().any(|(k, bx)| *k != Some(p) && !boxes_apart(&reach, &Some(*bx))) {
                return Ok(Vec::new());
            }
            // What the hole takes from its panel, in the panel's chart: its circle across it, or
            // the band its bore runs along inside it (as far as the bore runs, a hair past an end
            // where the material ends). It goes the general way where that meets a pocket on the
            // panel or a cut through the sheet, read exactly; clear of them, it is cut here.
            let footprint = if across {
                Loop2::circle(Vec2::new(b.x, b.y), radius)
            } else {
                let (o, d) = (Vec2::new(b.x, b.y), Vec2::new(a.x, a.y));
                let Some(d) = d.normalized() else { return Ok(Vec::new()) };
                let side = Vec2::new(-d.y, d.x) * radius;
                let (s, e) = (o + d * (u0 - p0), o + d * (u1 + p1));
                Loop2::polygon(&[s - side, e - side, e + side, s + side])
            };
            if out.recesses.iter().any(|r| r.panel == p && !crate::sheet_surface::loop_clear_of(&footprint, &r.region))
                || out
                    .countersinks
                    .iter()
                    .any(|c| c.panel == p && !crate::sheet_surface::loop_clear_of(&footprint, &Region2 { outer: c.outer_loop(), holes: Vec::new() }))
            {
                return Ok(Vec::new());
            }
            if !out.sheet.cuts.is_empty() {
                // The cuts are drawn in the chart of a panel each reaches, and may reach this one
                // across a joint: both are read in the flat, where the development places them.
                let Ok(dev) = sk.develop() else { return Ok(Vec::new()) };
                let Some(Some(here)) = dev.placements.get(p) else { return Ok(Vec::new()) };
                let laid = here.region(&Region2 { outer: footprint, holes: Vec::new() }).outer;
                for c in &out.sheet.cuts {
                    let Some(Some(there)) = dev.placements.get(c.panel) else { return Ok(Vec::new()) };
                    if !crate::sheet_surface::loop_clear_of(&laid, &there.region(&c.region)) {
                        return Ok(Vec::new());
                    }
                }
            }
            let mut origins = out.panel_origins(p);
            let Some(panel) = out.sheet.panels.get_mut(p) else { return Ok(Vec::new()) };
            if across {
                let circle = Region2 { outer: Loop2::circle(Vec2::new(b.x, b.y), radius), holes: Vec::new() };
                if !crate::sheet_surface::holds_clear(&panel.region, &circle) {
                    return Ok(Vec::new());
                }
                if let Some(role) = role {
                    out.holes.push(crate::sheet_surface_convert::HoleRecord {
                        panel: panel.name.clone(),
                        feature: f.id,
                        segs: circle.outer.segs.iter().map(|seg| (*seg, String::new(), Some(*seg))).collect(),
                        drill_role: Some(format!("{role}:side:0")),
                        unnamed_before: false,
                    });
                }
                if sheet::FlatWork::new().charge_history(
                    circle
                        .outer
                        .segs
                        .len()
                        .checked_mul(std::mem::size_of::<Option<Vec<crate::sheet_surface::ConvertedEdge>>>())
                        .and_then(|n| n.checked_add(std::mem::size_of::<Vec<Option<Vec<crate::sheet_surface::ConvertedEdge>>>>())),
                ) {
                    origins.holes.push(vec![None; circle.outer.segs.len()]);
                } else {
                    origins = crate::sheet_surface::RegionOrigins::default();
                }
                panel.region.holes.push(circle.outer.ccw().reversed());
                out.remember_panel_origins(p, origins);
            } else {
                // Through the panel's material only, a hair past it where its whole width is out of it.
                let source = role.as_ref().map(|role| crate::sheet::BoreSource { feature: f.id, role: role.clone() });
                out.bores.push(crate::sheet::SheetBore { panel: p, base: b + a * (u0 - p0), axis: a, radius, height: u1 - u0 + p0 + p1, source });
            }
        }
        plans.push((i, out));
    }
    let mut handled = Vec::with_capacity(plans.len());
    for (i, sk) in plans {
        handled.push(sk.body.clone());
        st.surface_sheets.set(i, sk);
        rebuild_surface_sheet(st, i)?;
    }
    Ok(handled)
}

/// An untapered extrude join one sheet thick in the plane of a flat panel of a sheet made from
/// surfaces (#6748), folded or flat, of the bodies the join takes part in (see [`takes_part`]),
/// that touches that panel's material and no other piece of the sheet: its footprint becomes part
/// of the panel's outline, so the flat, its DXF and a refold keep it, and it follows its sketch as
/// a cut there does. It may lie on the panel in part, as a profile drawn over the sheet's edge does
/// (#15191): only what it adds past the panel is new, and `tools`, the join's own solids, say whether
/// it adds anything else, such as the metal of a pocket it fills. The sheets' bodies it joined; none,
/// and nothing changed, for any other join, which the generic path takes.
pub(super) fn surface_sheet_join(
    f: &Feature,
    st: &mut ModelState,
    tools: &[Body],
    targets: &[String],
    constructor: Option<&ExtrudeConstructor>,
) -> Result<Vec<String>> {
    let FeatureKind::Extrude { sketch, profiles, extent, thin, .. } = &f.kind else { return Ok(Vec::new()) };
    if extent.taper.is_some() || extent.taper2.is_some() || thin.is_some() {
        return Ok(Vec::new());
    }
    let Some(c) = constructor else { return Ok(Vec::new()) };
    let Some(ss) = st.sketch(sketch.0) else { return Ok(Vec::new()) };
    if c.plane != ss.plane {
        return Ok(Vec::new());
    }
    let regions = match &c.moved {
        Some(moved) => moved.regions.clone(),
        None => solidcraft_sketch::merge_regions(&select_profiles(ss, profiles)?),
    };
    let plane = ss.plane;
    let n = plane.normal();
    let (lo, hi) = (c.interval.0.min(c.interval.1), c.interval.0.max(c.interval.1));
    for (i, sk) in st.surface_sheets.iter().enumerate() {
        if sk.kept_as_saved.is_some() || !st.body(&sk.body).is_some_and(|mb| takes_part(f, targets, mb)) {
            continue;
        }
        let Some((panels, _)) = sk.pieces_in_space() else { continue };
        let Ok(dev) = sk.develop() else { continue };
        let Ok(pieces) = crate::sheet_surface::pieces(&dev, &[], &[], &mut sheet::FlatWork::new()) else { continue };
        let pieces = pieces.geometry;
        let t = sk.thickness;
        let tol = 1e-7;
        // Each region into the one panel it is one sheet thick in, touches and joins, apart from
        // every other piece in the flat.
        let mut out = sk.clone();
        let mut placed = 0usize;
        let mut gained = 0.0;
        for region in &regions {
            let mut found = None;
            for (p, frame, own) in &panels {
                if frame.z.cross(n).len() > 1e-9 {
                    continue;
                }
                let s0 = (frame.shift - plane.origin).dot(n);
                let s1 = s0 + t * frame.z.dot(n);
                if (lo - s0.min(s1)).abs() > tol || (hi - s0.max(s1)).abs() > tol {
                    continue;
                }
                let inv = frame.inverse();
                let chart = |q: Vec2| {
                    let w = inv.point(plane.to_world(q));
                    Vec2::new(w.x, w.y)
                };
                let mapped = crate::sheet_surface_convert::rigid_region(region, chart);
                let Ok(joined) =
                    kernel::planar_regions_boolean(std::slice::from_ref(own), std::slice::from_ref(&mapped), kernel::BoolOp::Union, 1e-7)
                else {
                    continue;
                };
                let [whole] = joined.as_slice() else { continue };
                let gains = area_gained(own, whole);
                let Some(Some(at)) = dev.placements.get(*p) else { continue };
                let flat = at.region(&mapped);
                let others: Vec<Region2> =
                    pieces.iter().filter(|(k, _)| !matches!(k, crate::sheet_surface::Piece::Panel(q) if q == p)).map(|(_, r)| r.clone()).collect();
                let overlap = kernel::planar_regions_boolean(std::slice::from_ref(&flat), &others, kernel::BoolOp::Intersect, 1e-7)
                    .map(|r| r.iter().map(Region2::area).sum::<f64>());
                if !overlap.is_ok_and(|a| a <= 1e-9) {
                    return Ok(Vec::new());
                }
                found = Some((*p, mapped, gains));
                break;
            }
            let Some((p, mapped, gains)) = found else { break };
            gained += gains;
            let origins = out.panel_origins(p);
            let Some(panel) = out.sheet.panels.get(p) else { return Ok(Vec::new()) };
            let grown = crate::sheet_surface::compose_regions(
                kernel::planar_regions_boolean_with_history(
                    std::slice::from_ref(&panel.region),
                    std::slice::from_ref(&mapped),
                    kernel::BoolOp::Union,
                    1e-7,
                )?,
                &[origins],
                &[],
                &mut crate::sheet::FlatWork::new(),
            );
            let Ok([(one, origins)]) =
                <[(Region2, crate::sheet_surface::RegionOrigins); 1]>::try_from(grown.geometry.into_iter().zip(grown.origins).collect::<Vec<_>>())
            else {
                return Ok(Vec::new());
            };
            out.set_panel_region(p, one, origins)?;
            placed += 1;
        }
        if placed == 0 {
            continue;
        }
        if placed < regions.len() {
            return Ok(Vec::new());
        }
        // The flat grows by what was joined, or the sheet can't hold it (a tab beside a bend
        // that its zone's trim would take back).
        let mut built = out.clone();
        let solid = built.build()?;
        // Where some of it lies on the sheet, it may fill a pocket or a hole there, which the outline
        // doesn't show: the sheet built again must weigh what the two solids joined do.
        let joins = match gain(&sk.regions, &built.regions, &regions, gained) {
            Gain::Nothing => false,
            Gain::Whole => true,
            Gain::Part => weighs_joined(st, &sk.body, tools, &solid)?,
        };
        if !joins {
            return Ok(Vec::new());
        }
        let body = out.body.clone();
        st.surface_sheets.set(i, out);
        rebuild_surface_sheet(st, i)?;
        return Ok(vec![body]);
    }
    Ok(Vec::new())
}

/// Whether `built` weighs what `body` and `tools` joined to it do.
fn weighs_joined(st: &ModelState, body: &str, tools: &[Body], built: &Body) -> Result<bool> {
    let Some(mut joined) = st.body(body).map(|mb| mb.body.clone()) else { return Ok(false) };
    for tool in tools {
        let Some(next) = kernel::boolean(&joined, tool, BoolOp::Union)? else { return Ok(false) };
        joined = next;
    }
    Ok(weighs_the_same(kernel::measure_mass(built)?.volume, kernel::measure_mass(&joined)?.volume))
}

/// The letters `f` cut, where it is an extrude cut from a sketch with text: the sketch's plane
/// and the regions of the cut that are letters, with their counters.
///
/// Without the extrusion's constructor: a Profile Offset is worked out again, for a cut of text only.
pub(super) fn cut_letters(vals: &BTreeMap<String, Value>, st: &ModelState, f: &Feature) -> Option<(Plane, Vec<Region2>)> {
    let FeatureKind::Extrude { operation: Operation::Cut, sketch, .. } = &f.kind else { return None };
    st.sketch(sketch.0)?.sketch.links.iter().find(|l| matches!(l.source, solidcraft_sketch::LinkSource::Text { .. }))?;
    extrude_cut(vals, st, f, |extent, drawn| offset_profile(vals, extent, drawn, false, &mut None)).ok().flatten()?.letters()
}

/// [`exact_box`] of a hole's drill, the cylinder from `base` along `axis`; None (never apart) for
/// a drill that makes no cylinder.
fn drill_box(base: Vec3, axis: Vec3, radius: f64, height: f64) -> Option<Aabb3> {
    let axis = axis.normalized()?;
    if ![base.x, base.y, base.z, radius, height].iter().all(|v| v.is_finite()) || !(radius > 0.0) || height == 0.0 {
        return None;
    }
    exact_box(&kernel::cylinder(base, axis, radius, height).ok()?)
}

/// The largest size a cone takes (mm): beyond it the tessellation and booleans lose precision.
const MAX_CONE_SIZE: f64 = 1e7;

/// A cone or truncated cone (#5641): the base circle of `radius` centred on `base`, the top circle
/// of `top_radius` `height` along `axis` (a negative height goes the other way). A top radius of
/// 0 (or below a micrometre) makes a full cone ending in an apex; so does a base radius of 0, the
/// apex then at the base (#34610). Built, as the torus is, by revolving its half section, a
/// trapezoid (a triangle for a full cone) with an edge on the axis.
/// Its faces are named `bottom`, `side` and `top` ([`crate::lineage::cone_roles`]).
pub(super) fn cone(base: Vec3, axis: Vec3, radius: f64, top_radius: f64, height: f64) -> Result<Traced> {
    let in_range = |v: f64| v.is_finite() && v.abs() <= MAX_CONE_SIZE;
    if !(in_range(base.x) && in_range(base.y) && in_range(base.z)) {
        return Err(DocError::Invalid("the cone's base is out of range".into()));
    }
    if !(in_range(radius) && in_range(top_radius) && in_range(height)) {
        return Err(DocError::Invalid(format!("cone sizes must be finite and within {MAX_CONE_SIZE} mm")));
    }
    // Either end may be the apex (#34610); a cone with no radius at either end is no solid.
    if radius < 0.0 || !(radius.max(top_radius) > 1e-6) {
        return Err(DocError::Invalid("the cone's radius must be positive".into()));
    }
    if top_radius < 0.0 {
        return Err(DocError::Invalid("the cone's top radius must be 0 or more".into()));
    }
    if !(height.abs() > 1e-6) {
        return Err(DocError::Invalid("the cone's height must not be zero".into()));
    }
    let dir = axis.normalized().ok_or_else(|| DocError::Invalid("the cone's axis has no direction".into()))?;
    let (dir, h) = if height < 0.0 { (-dir, -height) } else { (dir, height) };
    // A base radius of 0 (or below a micrometre) puts the apex at the base: the same cone turned
    // over, built from its top circle back down the axis, its flat face named `top`.
    let flipped = !(radius > 1e-6);
    let (base, dir, radius, top_radius) = if flipped { (base + dir * h, -dir, top_radius, 0.0) } else { (base, dir, radius, top_radius) };
    // The half section in the XZ plane, the axis along +Z through the origin, revolved there
    // (where an apex on the axis comes out exact; built in a slanted frame directly, its side
    // surface measured too large) and then moved into place.
    let section = if top_radius > 1e-6 {
        vec![Vec2::ZERO, Vec2::new(radius, 0.0), Vec2::new(top_radius, h), Vec2::new(0.0, h)]
    } else {
        vec![Vec2::ZERO, Vec2::new(radius, 0.0), Vec2::new(0.0, h)]
    };
    let plane = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
    let region = Region2 { outer: Loop2::polygon(&section), holes: vec![] };
    let mut bodies = kernel::revolve(&plane, &[region], Vec2::ZERO, Vec2::Y, std::f64::consts::TAU)?;
    let body = match (bodies.pop(), bodies.is_empty()) {
        (Some(b), true) => b,
        _ => return Err(DocError::Invalid("the cone could not be built".into())),
    };
    // Read off the revolve's own history; moving the body keeps its faces' order.
    let mut roles = crate::lineage::cone_roles(&body);
    if flipped {
        for role in roles.iter_mut().flatten().flatten() {
            if *role == "bottom" {
                *role = "top".to_string();
            }
        }
    }
    if (dir - Vec3::Z).len() < 1e-12 && base.len() == 0.0 {
        return Ok(Traced::made(body, roles));
    }
    // A rotation taking +Z onto the axis (x and y square to it, right-handed), then the base.
    let x = Plane::from_normal(base, dir).ok_or_else(|| DocError::Invalid("the cone's axis has no direction".into()))?.x;
    let y = dir.cross(x);
    let m = [[x.x, x.y, x.z, 0.0], [y.x, y.y, y.z, 0.0], [dir.x, dir.y, dir.z, 0.0], [base.x, base.y, base.z, 1.0]];
    Ok(Traced::made(kernel::transform_matrix(&body, m)?, roles))
}

/// A hole tool's exact geometry, for [`surface_hole_cut`].
#[derive(Clone, Copy, Debug)]
pub(super) enum PrimitivePrism {
    /// A cylinder: base centre, unit axis, radius and signed height, which the tool holds whole.
    /// The tool lies within the cylinder of the same base `reach` long: longer than `height` where
    /// material above the hole's entry face was left out of the tool (see `hole_run_on`).
    Cylinder { base: Vec3, axis: Vec3, radius: f64, height: f64, reach: f64, part: &'static str },
}

/// The most outline segments of a sketch's text a cut tells letters by, and the most letters it
/// tells (see [`crate::SurfaceSheet::labels`]).
const MAX_TEXT_CURVES: usize = 20_000;
const MAX_LABELS: usize = 1000;

/// Refuses an extrude drawn on `plane` over `interval` (along the plane's normal) that would leave,
/// in a flat panel it reaches (`reach`: the tools' boxes) of a sheet made from surfaces, a layer
/// thinner than the extrusion resolution: the material it keeps or takes, or what it leaves
/// beside either face. Past a rounding of the numbers its depths come from, a cap within a few
/// units in the last place of a face is on it. The boolean doesn't resolve such a layer, so the
/// sheet would keep what the cut took or lose what it kept; the extrude's own interval shows it.
/// An extrude cut whose profile passes a hair off a corner of a sheet made from surfaces it cuts
/// (#15346), nearer it than the body's working tolerance but not through it, is refused. The
/// kernel's booleans and sew take two points that near for one (the record's tolerance, 10⁻⁶ of
/// the solid's size and at least 10⁻⁵ mm, as `sew` in crates/kernel/src/sew.rs sets it), so the
/// cut would build another part than the one drawn, or none; moving the cut onto the corner would
/// change what was drawn. Read exactly in the sketch plane: each corner the extrude runs past, its
/// distance from the profile's lines and arcs (other curves are not read here). "Through it" is
/// within the model's linear resolution, `LINEAR_TOL` (10⁻⁶ mm).
pub(super) fn surface_corner_graze_refused(f: &Feature, st: &ModelState, targets: &[String], c: &ExtrudeConstructor) -> Result<()> {
    let FeatureKind::Extrude { sketch, profiles, thin, .. } = &f.kind else { return Ok(()) };
    if thin.is_some() {
        return Ok(());
    }
    let Some(ss) = st.sketch(sketch.0) else { return Ok(()) };
    if c.plane != ss.plane {
        return Ok(());
    }
    let regions = match &c.moved {
        Some(moved) => moved.regions.clone(),
        None => select_profiles(ss, profiles)?,
    };
    let plane = ss.plane;
    let n = plane.normal();
    let (lo, hi) = (c.interval.0.min(c.interval.1), c.interval.0.max(c.interval.1));
    for sk in &st.surface_sheets {
        let Some(mb) = st.body(&sk.body) else { continue };
        if !takes_part(f, targets, mb) {
            continue;
        }
        let reach = (mb.body.size() * 1e-6).max(1e-5);
        for p in (0..mb.body.topology().vertex_count()).filter_map(|v| mb.body.vertex_point(v)) {
            let h = (p - plane.origin).dot(n);
            if h < lo - reach || h > hi + reach {
                continue;
            }
            let q = plane.to_local(p);
            let near = regions
                .iter()
                .flat_map(|r| std::iter::once(&r.outer).chain(&r.holes))
                .flat_map(|l| &l.segs)
                .filter_map(|s| match *s {
                    Seg2::Line { a, b } => Some(crate::sheet_surface_cuts::to_segment(q, a, b)),
                    Seg2::Arc { center, radius, start, sweep } => {
                        Some(crate::sheet_surface_cuts::to_arc(q, (center, radius, start, sweep), [s.start(), s.end()]))
                    }
                    _ => None,
                })
                .fold(f64::INFINITY, f64::min);
            // On the corner: within the model's linear resolution (a folded panel's corner lies
            // where its fold puts it, to a rounding far below that).
            if near > solidcraft_geom::LINEAR_TOL && near < reach {
                return Err(DocError::Invalid(format!(
                    "the cut passes {near:.1e} mm from a corner of `{}` at ({:.4}, {:.4}, {:.4}): nearer than the model's tolerance ({reach:.1e} mm) \
                     but not through it, so it can't be built as drawn. Draw the cut through the corner, or at least {reach:.1e} mm from it",
                    sk.body, p.x, p.y, p.z
                )));
            }
        }
    }
    Ok(())
}

pub(super) fn surface_thin_layer_refused(
    st: &ModelState,
    reach: &[Option<Aabb3>],
    plane: &Plane,
    interval: (f64, f64),
    targets: &[String],
) -> Result<()> {
    let n = plane.normal();
    let (lo, hi) = (interval.0.min(interval.1), interval.0.max(interval.1));
    let all = targets.len() == 1 && targets.first().is_some_and(|t| t == "*");
    for sk in st.surface_sheets.iter().filter(|sk| all || targets.is_empty() || targets.contains(&sk.body)) {
        let Some((panels, boxes)) = sk.pieces_in_space() else { continue };
        let t = sk.thickness;
        for (p, frame, _) in &panels {
            if frame.z.cross(n).len() > 1e-9 {
                continue;
            }
            // The panel's faces along the normal, and the part of them the extrude spans.
            let s0 = (frame.shift - plane.origin).dot(n);
            let s1 = s0 + t * frame.z.dot(n);
            let (p0, p1) = (s0.min(s1), s0.max(s1));
            let (z0, z1) = (lo.max(p0), hi.min(p1));
            if z1 <= z0 {
                continue;
            }
            let ulps = 4.0 * f64::EPSILON * (frame.shift.len() + plane.origin.len() + lo.abs() + hi.abs() + t);
            if ![z0 - p0, p1 - z1, z1 - z0].into_iter().any(|d| d > ulps && d < 1e-6) {
                continue;
            }
            if boxes.iter().any(|(k, b)| *k == Some(*p) && reach.iter().any(|r| !boxes_apart(r, &Some(*b)))) {
                return Err(DocError::Invalid(
                    "sheet machining depth is below the supported 0.000001 mm extrusion resolution; increase the layer depth".into(),
                ));
            }
        }
    }
    Ok(())
}

/// The exact box of `body`, grown by twice its tolerance: bodies whose boxes are apart do not
/// meet. None when it can't be worked out.
pub(super) fn exact_box(body: &Body) -> Option<Aabb3> {
    #[cfg(test)]
    cost_tests::count(|c| c.tight_boxes += 1);
    let b = body.exact_bounds().ok()?;
    (!b.is_empty() && b.min.is_finite() && b.max.is_finite()).then(|| b.inflated(2.0 * body.tolerance() + 1e-6))
}

/// Whether every tool of `reach` lies inside `mb`: its box is inside the box of the
/// body's mesh, which holds the body's points (a mesh's vertices are on the surface) and
/// is nearly free.
///
/// A tool inside the body is not apart from it, so the kernel's tight box of the body
/// cannot show the tool apart of it and need not be measured: measuring it costs the
/// kernel minutes on a body with many faces (#18821: 347 s for the cup of the report,
/// against 30 s for the cut the box was measured for). The cut is made all the same,
/// exactly as the tight box would have left it.
pub(super) fn tools_inside(mb: &ModelBody, reach: &[Option<Aabb3>]) -> bool {
    let b = mb.mesh_bounds();
    if b.is_empty() || !b.min.is_finite() || !b.max.is_finite() {
        return false;
    }
    let b = b.inflated(2.0 * mb.body.tolerance() + 1e-6);
    reach.iter().flatten().all(|tool| b.contains(tool.min) && b.contains(tool.max))
}

/// Whether some tool of `reach` meets the box of `mb`'s vertices, grown as [`exact_box`] grows
/// the exact box. Every vertex lies in the body's exact box, so such a tool meets the exact box
/// too and the exact box cannot show it apart of the body: it need not be measured. A tool cut
/// through a wall of a rounded spline body reaches out of its mesh box ([`tools_inside`]), and
/// measuring that body's exact box took the kernel over a minute for each of its holes.
pub(super) fn tools_meet_vertices(mb: &ModelBody, reach: &[Option<Aabb3>]) -> bool {
    let b = vertex_box(&mb.body);
    if b.is_empty() || !b.min.is_finite() || !b.max.is_finite() {
        return false;
    }
    let b = b.inflated(2.0 * mb.body.tolerance() + 1e-6);
    reach.iter().flatten().any(|tool| b.meets(tool))
}

/// The box of `body`'s vertices: it lies inside the exact box, and reading it measures nothing.
/// Empty for a body without vertices.
pub(super) fn vertex_box(body: &Body) -> Aabb3 {
    (0..body.topology().vertex_count()).filter_map(|v| body.vertex_point(v)).collect()
}

/// Whether the line through `at` along `dir` is known to pass farther than `reach` from the
/// exact box of `mb` ([`exact_box`]) everywhere, and so from every point of the body. Unknown is
/// never.
pub(super) fn line_beyond_reach(mb: &ModelBody, at: Vec3, dir: Vec3, reach: f64) -> bool {
    let Some(b) = exact_box(&mb.body) else { return false };
    let b = b.inflated(reach);
    let (mut lo, mut hi) = (f64::NEG_INFINITY, f64::INFINITY);
    for (a, d, min, max) in [(at.x, dir.x, b.min.x, b.max.x), (at.y, dir.y, b.min.y, b.max.y), (at.z, dir.z, b.min.z, b.max.z)] {
        if d == 0.0 {
            if a < min || a > max {
                return true;
            }
            continue;
        }
        let (t0, t1) = ((min - a) / d, (max - a) / d);
        lo = lo.max(t0.min(t1));
        hi = hi.min(t0.max(t1));
    }
    lo > hi
}

/// Whether [`kernel::cylinder_face_at`] is known to find no face of `mb` at `p`. It takes a face
/// only when its mesh of the body, made to a chord tolerance of `(size * 1e-3).max(1e-3)`, comes
/// within a twentieth of the body's size of the point. That mesh lies within its tolerance of
/// the exact faces, so of the body's exact box ([`exact_box`]): a box farther from the point
/// than a twentieth of the size and twice that tolerance holds no face for it. Working that out
/// from the exact box spares meshing every body in the design for each tap marking (#10227). A
/// mesh body, and a body whose box is unknown, are searched as before.
pub(super) fn beyond_cylinder_reach(mb: &ModelBody, p: Vec3) -> bool {
    if mb.body.is_mesh() {
        return false;
    }
    let Some(b) = exact_box(&mb.body) else { return false };
    let size = mb.body.size();
    let reach = size * 0.05 + 2.0 * (size * 1e-3).max(1e-3);
    let off = |at: f64, lo: f64, hi: f64| (lo - at).max(at - hi).max(0.0);
    let (dx, dy, dz) = (off(p.x, b.min.x, b.max.x), off(p.y, b.min.y, b.max.y), off(p.z, b.min.z, b.max.z));
    let dist = (dx * dx + dy * dy + dz * dz).sqrt();
    dist.is_finite() && reach.is_finite() && dist > reach
}

/// Whether two boxes are known to be apart (an unknown box is never apart).
pub(super) fn boxes_apart(a: &Option<Aabb3>, b: &Option<Aabb3>) -> bool {
    let (Some(a), Some(b)) = (a, b) else { return false };
    a.max.x < b.min.x || b.max.x < a.min.x || a.max.y < b.min.y || b.max.y < a.min.y || a.max.z < b.min.z || b.max.z < a.min.z
}

/// Whether `tools` may cover `body`: the body's exact box lies inside the box around the tools'
/// ([`exact_box`]), grown by twice the body's own tolerance, as it does for a body inside its
/// tools. A cut that leaves nothing of a body they cannot cover is a failed boolean, not an empty
/// result (#15700). Unknown is covered, and so is a mesh body or a body cut by a mesh, as such a
/// cut always was.
pub(super) fn tools_may_cover(body: &Body, tools: &[Traced]) -> bool {
    if body.is_mesh() || tools.iter().any(|t| t.body.is_mesh()) {
        return true;
    }
    let mut hull = Aabb3::EMPTY;
    for t in tools {
        let Some(b) = exact_box(&t.body) else { return true };
        hull = hull.union(&b);
    }
    let hull = hull.inflated(2.0 * body.tolerance());
    match body.exact_bounds() {
        Ok(b) if !b.is_empty() && b.min.is_finite() && b.max.is_finite() => hull.contains(b.min) && hull.contains(b.max),
        _ => true,
    }
}

/// The refusal of a cut that left nothing of `body` although its tools cannot cover it
/// ([`tools_may_cover`]): the body is kept instead of vanishing without a word (#15700).
pub(super) fn failed_cut(body: &str) -> DocError {
    DocError::Invalid(format!("the cut failed: it would remove all of `{body}`, which the tools do not cover"))
}

/// The body a placed plastic feature joins: by name, else the one under the point.
fn body_under(st: &ModelState, body: &Option<crate::BodyName>, p: Vec3) -> Result<String> {
    let i = body_at(st, body, &[p])?;
    let b = st.bodies.get(i).ok_or_else(|| DocError::Invalid("there is no body".into()))?;
    let tolerance = (b.body.size() * 1e-5).max(1e-4);
    if b.body.nearest_face(p).is_none_or(|(distance, _)| distance > tolerance) {
        return Err(DocError::Invalid("the plastic feature's placement is no longer on its body face".into()));
    }
    Ok(b.name.clone())
}

/// Axes with z along `z` (and x along `x` when given).
fn local_frame(z: Vec3, x: Option<Vec3>) -> Result<(Vec3, Vec3, Vec3)> {
    let z = z.normalized().ok_or_else(|| DocError::Invalid("direction".into()))?;
    let x = x.and_then(|x| (x - z * x.dot(z)).normalized()).unwrap_or_else(|| z.any_perp());
    let y = z.cross(x);
    Ok((x, y, z))
}

/// The smallest size a plastic feature's lengths may have, in millimetres. Thinner walls and
/// shorter arms than this are below what the solid booleans can resolve.
const PLASTIC_MIN_SIZE: f64 = 0.01;

/// `v`, the feature's `what`, when it is at least [`PLASTIC_MIN_SIZE`].
fn plastic_size(feature: &str, what: &str, v: f64) -> Result<f64> {
    if v.is_finite() && v >= PLASTIC_MIN_SIZE {
        Ok(v)
    } else {
        // Tiny values in exponent form: 1e-320 written out is hundreds of zeros.
        let got = if v != 0.0 && v.abs() < 1e-3 { format!("{v:e}") } else { format!("{v}") };
        Err(DocError::Invalid(format!("the {feature}'s {what} must be at least {PLASTIC_MIN_SIZE} mm (got {got} mm)")))
    }
}

pub(super) fn plastic_eval(doc: &Document, vals: &BTreeMap<String, Value>, f: &Feature, st: &mut ModelState) -> Result<()> {
    let len = |e: &str| val(vals, e, Kind::Length);
    // The plastic rule of the body a feature goes on gives its defaults (draft, clearance).
    let rule = |target: &str| -> Result<Option<crate::plastic::PlasticValues>> {
        doc.plastic_rule_for(target).map(|r| doc.plastic_values(vals, &r)).transpose()
    };
    // Each tool stands on the face as drawn: SMLib joins and cuts touching faces exactly.
    match &f.kind {
        FeatureKind::Boss {
            position,
            direction,
            diameter,
            height,
            hole_diameter,
            hole_depth,
            draft,
            fillet,
            ribs,
            rib_thickness,
            rib_length,
            rib_offset,
            body,
        } => {
            let target = body_under(st, body, position.0)?;
            let r0 = plastic_size("boss", "diameter", len(diameter)?)? / 2.0;
            let h = plastic_size("boss", "height", len(height)?)?;
            let dr = match draft {
                Some(e) => val(vals, e, Kind::Angle)?,
                None => rule(&target)?.map_or(0.0, |r| r.draft),
            };
            // A root fillet of 0 is none; any other is a size like the boss's others.
            let rf = match fillet {
                Some(e) => {
                    let r = len(e)?;
                    if r == 0.0 { 0.0 } else { plastic_size("boss", "fillet", r)? }
                }
                None => 0.0,
            };
            let r_top = r0 - h * dr.det_tan();
            if r_top <= 0.0 {
                return Err(DocError::Invalid("the draft closes the boss before its top".into()));
            }
            let (x, y, z) = local_frame(direction.0, None)?;
            // The post: a (tapered) cylinder standing on the face.
            let base = Plane::new(position.0, x, z.cross(x)).ok_or_else(|| DocError::Invalid("boss frame".into()))?;
            let disc = Region2 { outer: Loop2::circle(Vec2::ZERO, r0), holes: Vec::new() };
            let post = if dr.abs() > 1e-12 {
                vec![kernel::extrude_tapered(&base, &disc, h, 1.0, -dr, kernel::DraftCorner::default())?]
            } else {
                kernel::extrude(&base, &[disc], 0.0, h)?
            };
            let mut tools: Vec<Traced> = post.into_iter().map(|b| crate::lineage::part_tool(b, "post")).collect();
            // The root circle's pieces between the ribs, by a point half way between two: the
            // first rib stands on the circle at angle 0.
            let mut root = vec![position.0 + x * r0];
            if let Some(n) = ribs {
                let n = val(vals, n, Kind::Unitless)?.round();
                if !(0.0..=64.0).contains(&n) {
                    return Err(DocError::Invalid("0…64 ribs".into()));
                }
                let t = match rib_thickness {
                    Some(e) => len(e)?,
                    None => r0 * 0.3,
                };
                let l = match rib_length {
                    Some(e) => len(e)?,
                    None => r0,
                };
                let off = match rib_offset {
                    Some(e) => len(e)?,
                    None => 0.0,
                };
                let hr = h - off;
                // Half the post's radius at the face, inside the post all the way up unless a
                // draft narrows it past that: then half its radius at the top, where it is
                // narrowest. (Further in, a rib wider than the post would add to its end.)
                let inner = if r_top < 0.5 * r0 { 0.5 * r_top } else { 0.5 * r0 };
                if n > 0.0 {
                    plastic_size("boss", "rib_thickness", t)?;
                    plastic_size("boss", "rib_length", l)?;
                    plastic_size("boss", "rib height (height less rib_offset)", hr)?;
                    root = (0..n as usize)
                        .map(|k| {
                            let a = std::f64::consts::TAU * (k as f64 + 0.5) / n;
                            position.0 + (x * a.det_cos() + y * a.det_sin()) * r0
                        })
                        .collect();
                }
                for k in 0..n as usize {
                    let a = std::f64::consts::TAU * k as f64 / n;
                    let (u, v) = (x * a.det_cos() + z.cross(x) * a.det_sin(), z.cross(x) * a.det_cos() - x * a.det_sin());
                    let rp = Plane::new(position.0, u, v).ok_or_else(|| DocError::Invalid("rib frame".into()))?;
                    let rect = Region2 {
                        outer: Loop2::polygon(&[
                            Vec2::new(inner, -t / 2.0),
                            Vec2::new(r0 + l, -t / 2.0),
                            Vec2::new(r0 + l, t / 2.0),
                            Vec2::new(inner, t / 2.0),
                        ]),
                        holes: Vec::new(),
                    };
                    tools.extend(kernel::extrude(&rp, &[rect], 0.0, hr)?.into_iter().map(|b| crate::lineage::part_tool(b, &format!("rib{k}"))));
                }
            }
            apply_traced(doc, st, f, tools, Operation::Join, std::slice::from_ref(&target))?;
            // The root fillet: rounds the circle where the post meets the face.
            if rf > 1e-9 {
                let i = st.bodies.iter().position(|b| b.name == target).ok_or_else(|| DocError::Invalid("boss body".into()))?;
                let Some(mb) = st.bodies.get(i).cloned() else { return Err(DocError::Invalid("boss body".into())) };
                let mut warn = None;
                let edges: Vec<Vec3> = resolve_edges(&mb.body, &root, &[], false, &mut warn, &mut Vec::new())?.into_iter().map(|(_, p)| p).collect();
                let nb = mb.traced().then(kernel::fillet(&mb.body, &edges, rf)?);
                if let Some(slot) = st.bodies.get_mut(i) {
                    *slot = mb.remade(nb);
                }
            }
            if let Some(hd) = hole_diameter {
                let rh = plastic_size("boss", "hole_diameter", len(hd)?)? / 2.0;
                let depth = match hole_depth {
                    Some(e) => plastic_size("boss", "hole_depth", len(e)?)?,
                    None => h,
                };
                // The post's radius at the hole's bottom: a flared post (a negative draft) is
                // narrowest there, not at its top.
                let bottom = r0 + (r_top - r0) * (h - depth).max(0.0) / h;
                if !(rh > 0.0 && rh < r_top && rh < bottom && depth > 0.0) {
                    return Err(DocError::Invalid("the boss hole must fit inside the boss".into()));
                }
                let hp = Plane::new(position.0, x, z.cross(x)).ok_or_else(|| DocError::Invalid("hole frame".into()))?;
                let tool = kernel::extrude(&hp, &[Region2 { outer: Loop2::circle(Vec2::ZERO, rh), holes: Vec::new() }], h - depth, h)?;
                let tool = tool.into_iter().map(|b| crate::lineage::part_tool(b, "hole")).collect();
                apply_traced(doc, st, f, tool, Operation::Cut, std::slice::from_ref(&target))?;
            }
            Ok(())
        }
        FeatureKind::Lip { face, width, height, groove, gap, outside, body } => {
            let target = body_under(st, body, face.0)?;
            let mb = st.body(&target).cloned().ok_or_else(|| DocError::Invalid("body".into()))?;
            let n = planar_normal_at(&mb.body, face.0).ok_or_else(|| DocError::Invalid("pick the planar rim face".into()))?;
            let what = if *groove { "groove" } else { "lip" };
            let (w, h) = (plastic_size(what, "width", len(width)?)?, plastic_size(what, "height", len(height)?)?);
            let g = match gap {
                Some(e) => len(e)?,
                None if *groove => rule(&target)?.map_or(0.0, |r| r.clearance),
                None => 0.0,
            };
            if !(g >= 0.0) {
                return Err(DocError::Invalid("the groove's gap must not be negative".into()));
            }
            let plane = Plane::from_normal(face.0, n).ok_or_else(|| DocError::Invalid("rim plane".into()))?;
            let tol = (mb.body.size() * 1e-3).max(1e-3);
            let fi = mb.body.face_within(face.0, tol)?.ok_or_else(|| DocError::Invalid("pick the planar rim face".into()))?;
            let loops = mb.body.planar_boundary_openings(fi, &plane, (tol * 4.0).max(1e-3))?;
            let outer = loops.first();
            let openings: Vec<f64> = loops.iter().skip(1).filter_map(|(area, opening)| opening.then_some(*area)).collect();
            // A rim runs round one opening, the cavity; smaller ones (a screw hole) may sit in it.
            // Openings alike in size (a plate's holes) leave no edge that is the rim's.
            let alike = match openings.as_slice() {
                [a, b, ..] => *b > 0.5 * *a,
                _ => false,
            };
            let (Some(_), Some(_), false) = (outer, openings.first(), alike) else {
                // A solid box top has no opening: Shell that face first, then pick the rim
                // around the cavity (#10437).
                let what = match (loops.len(), openings.len()) {
                    (0 | 1, _) => "Lip needs the rim of a shelled body: Shell a face open first, then pick the rim around that opening (a face with an outer edge and an inner hole)"
                        .to_string(),
                    (_, 0) => "Lip needs a rim around an opening: this face's inner edges are where other features stand on it, not a shell cavity. Shell a face open, then pick that rim"
                        .to_string(),
                    (_, k) => format!(
                        "Lip needs one clear opening as the rim: this face has {k} openings alike in size (for example a plate of holes). Shell one cavity, or pick a rim that rings a single opening"
                    ),
                };
                return Err(DocError::Invalid(what));
            };
            // A lip: the band raised from the rim's own faces, its walls continuing the walls below.
            if !*groove {
                match solidcraft_feature_plastic::lip::raise_band(&mb.body, face.0, w, h, *outside) {
                    Ok(b) => {
                        let slot = st.bodies.find_mut(|x| x.name == target).ok_or_else(|| DocError::Invalid("body".into()))?;
                        *slot = ModelBody::traced_new(target.clone(), Traced::step(b, &[&mb.traced()]), slot.feature);
                        return Ok(());
                    }
                    // Along an ellipse or a spline, as a tube cut at a slope has: a body joined on.
                    Err(kernel::KernelError::Lip(kernel::api::LipRefusal::RimCurve(_))) => {
                        let band = solidcraft_feature_plastic::lip::rim_band_solid(&mb.body, face.0, w, h, *outside)?;
                        let tool = band.into_iter().map(|b| crate::lineage::part_tool(b, "lip")).collect();
                        return apply_traced(doc, st, f, tool, Operation::Join, std::slice::from_ref(&target));
                    }
                    Err(e) => return Err(e.into()),
                }
            }
            // A groove: the band along the chosen edge, inside the rim face, its gap included,
            // cut down from the face.
            let band = solidcraft_feature_plastic::lip::rim_band_solid(&mb.body, face.0, w + g, -(h + g), *outside)?;
            let tool = band.into_iter().map(|b| crate::lineage::part_tool(b, "groove")).collect();
            apply_traced(doc, st, f, tool, Operation::Cut, std::slice::from_ref(&target))
        }
        FeatureKind::SnapFit { position, direction, hook, length, thickness, width, catch_depth, catch_length, base_height, new_body, body } => {
            let target = body_under(st, body, position.0)?;
            let size = |what: &str, e: &str| plastic_size("snap fit", what, len(e)?);
            let (l, t, w) = (size("length", length)?, size("thickness", thickness)?, size("width", width)?);
            let (cd, cl) = (size("catch_depth", catch_depth)?, size("catch_length", catch_length)?);
            let bh = base_height.as_deref().map(|e| size("base_height", e)).transpose()?.unwrap_or(0.0);
            if !(cl < l) {
                return Err(DocError::Invalid("the snap fit's catch must be shorter than its arm".into()));
            }
            let (x, y, z) = local_frame(direction.0, Some(hook.0))?;
            // Side profile (x = toward the catch, y = up the arm), extruded across the width.
            // The base reaches `base_height` below the face, joined or a separate body.
            let y0 = -bh;
            let pts = [Vec2::new(-t, y0), Vec2::new(0.0, y0), Vec2::new(0.0, l - cl), Vec2::new(cd, l - cl), Vec2::new(0.0, l), Vec2::new(-t, l)];
            let o = position.0 - y * (w / 2.0);
            let pl = Plane::new(o, x, z).ok_or_else(|| DocError::Invalid("snap fit frame".into()))?;
            let mut lp = Loop2::polygon(&pts);
            if lp.signed_area() < 0.0 {
                lp = lp.reversed();
            }
            let sgn = if pl.normal().dot(y) >= 0.0 { 1.0 } else { -1.0 };
            let (lo, hi) = if sgn > 0.0 { (0.0, w) } else { (-w, 0.0) };
            let tool = kernel::extrude(&pl, &[Region2 { outer: lp, holes: Vec::new() }], lo, hi)?;
            let tool = tool.into_iter().map(|b| crate::lineage::part_tool(b, "arm")).collect();
            let op = if *new_body { Operation::NewBody } else { Operation::Join };
            apply_traced(doc, st, f, tool, op, std::slice::from_ref(&target))
        }
        FeatureKind::Rest { position, direction, along, width, length, height, draft, thickness, body } => {
            let target = body_under(st, body, position.0)?;
            let size = |what: &str, e: &str| plastic_size("rest", what, len(e)?);
            let (w, h) = (size("width", width)?, size("height", height)?);
            let l = length.as_deref().map(|e| size("length", e)).transpose()?;
            let dr = match draft {
                Some(e) => val(vals, e, Kind::Angle)?,
                None => rule(&target)?.map_or(0.0, |r| r.draft),
            };
            let t = thickness.as_deref().map(|e| size("thickness", e)).transpose()?;
            if t.is_some_and(|t| 2.0 * t >= w.min(l.unwrap_or(w))) {
                return Err(DocError::Invalid("the rest's wall must be thinner than half its width".into()));
            }
            if !(dr.abs() < 1.0) {
                return Err(DocError::Invalid("the rest's draft must be under 57°".into()));
            }
            let shrink = h * dr.det_tan();
            let closes = match t {
                Some(t) => 2.0 * shrink >= t,
                None => 2.0 * shrink >= w.min(l.unwrap_or(w)),
            };
            if closes {
                return Err(DocError::Invalid("the draft closes the rest before its top".into()));
            }
            let (x, y, _) = local_frame(direction.0, along.map(Vec3::from))?;
            // Sized at the face, where the tool starts.
            let shape = |grow: f64| match l {
                Some(l) => Loop2::polygon(&[
                    Vec2::new(-l / 2.0 - grow, -w / 2.0 - grow),
                    Vec2::new(l / 2.0 + grow, -w / 2.0 - grow),
                    Vec2::new(l / 2.0 + grow, w / 2.0 + grow),
                    Vec2::new(-l / 2.0 - grow, w / 2.0 + grow),
                ]),
                None => Loop2::circle(Vec2::ZERO, w / 2.0 + grow),
            };
            let holes = match t {
                Some(t) => vec![shape(-t).reversed()],
                None => Vec::new(),
            };
            let region = Region2 { outer: shape(0.0), holes };
            let base = Plane::new(position.0, x, y).ok_or_else(|| DocError::Invalid("rest frame".into()))?;
            let tool = if dr.abs() > 1e-12 {
                vec![kernel::extrude_tapered(&base, &region, h, 1.0, -dr, kernel::DraftCorner::default())?]
            } else {
                kernel::extrude(&base, &[region], 0.0, h)?
            };
            let tool = tool.into_iter().map(|b| crate::lineage::part_tool(b, "rest")).collect();
            apply_traced(doc, st, f, tool, Operation::Join, std::slice::from_ref(&target))
        }
        _ => Err(DocError::Invalid(format!("{} is not a plastic feature", f.name))),
    }
}

/// The sketch line each line of a chain drawn on the sketch lines `ids` (in that order) was
/// drawn on, and the line's key: the sketch line's id, with the line's place on it (`l3.2`, from
/// 1) where that sketch line is drawn in several.
fn drawn_lines(ss: &SolvedSketch, ids: &[String]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for id in ids {
        let n = ss.sketch.curve_index(id).map_or(0, |ci| ss.sketch.segs(ci).len());
        for k in 0..n {
            out.push((id.clone(), if n == 1 { id.clone() } else { format!("{id}.{}", k + 1) }));
        }
    }
    out
}

/// What made the panels [`tag_panels`] keys.
#[derive(Clone, Copy)]
enum PanelsBy<'a> {
    /// Bends on rims of the sheet before the feature (flanges, hems), and on each other along a
    /// path flange's path, whose lines these are (see [`drawn_lines`]), in its order; the second
    /// is how far a bend may stand past its position's setback (an edge flange's bend offset).
    Bends(&'a [(String, String)], f64),
    /// A fold along the line between these points (the body's coordinates), from the first to
    /// the second, parting panels of the sheet before it.
    Fold([Vec3; 2]),
}

/// Gives each panel a feature just added to a sheet made from surfaces (from the `from`th) its
/// key and what made it (see [`crate::sheet_surface_convert::PanelMade`]): the feature and what
/// the panel was made on, never its place among the panels, the picks or the joints, nor a
/// measure (#7990), so a panel keeps its key however the feature's picks are ordered, whatever
/// other panels come and go and whatever the sizes. A bend's panel is made on the rim of `before`
/// (the sheet as it was) that its bend lies along, by what made that rim's edge (`F15/F12/side.l2`: a
/// flange on the line `l2` of the panel the base flange `F12` made; `F17/F15/F12/side.l2/far`: a
/// return on that flange's far edge); a path flange's next panel on its path's line (`F18/l4`);
/// a fold's piece on its panel, numbered in the order the pieces start along the fold's line
/// (`F20/F12#1`). Panels that would share a key (bends on two pieces of one rim, or on rims
/// nothing says what made) are numbered in the order they stand along their bends' anchors. The
/// keys are never names: the model names the panels' faces (see `lineage::sheet_lineage`).
fn tag_panels(sk: &mut crate::SurfaceSheet, before: Option<&crate::SurfaceSheet>, from: usize, feature: u64, by: PanelsBy<'_>) {
    use crate::sheet_surface_convert::{PanelMade, RimEdge, SheetPart};
    use solidcraft_feature_sheet_metal::JointKind;
    let n = sk.sheet.panels.len();
    // The joints the feature made: those past the ones the sheet had.
    let had = before.map_or(0, |b| b.sheet.joints.len());
    let made_at = |p: usize| sk.sheet.joints.iter().skip(had).find(|j| j.b.panel == p && j.a.panel != p).cloned();
    let mut keys: Vec<String> = sk.sheet.panels.iter().map(|p| p.name.clone()).collect();
    // The fold's line in the chart of the panel it folds: its pieces are ordered along it.
    let fold_way = |panel: usize| -> Option<Vec2> {
        let (PanelsBy::Fold([a, b]), Some(before)) = (by, before) else { return None };
        let dev = before.develop().ok()?;
        let place = crate::sheet_surface_convert::fold_onto(&before.sheet, &dev, &before.places).ok()?.places.get(panel).copied().flatten()?;
        let (qa, qb) = (place.inverse().point(a), place.inverse().point(b));
        Some(Vec2::new(qb.x - qa.x, qb.y - qa.y))
    };
    // Each new panel: what made it, its key, and where it stands, which only orders panels that
    // would share a key.
    let mut made: Vec<(usize, PanelMade, String, f64)> = Vec::new();
    for p in from..n {
        let Some(j) = made_at(p) else { continue };
        let on_key = keys.get(j.a.panel).cloned().unwrap_or_default();
        let stands = j.a.origin.dot(j.a.dir);
        match by {
            PanelsBy::Fold(_) => {
                // Along the fold's own line: the anchor runs across the zone's start, the piece
                // starting where its anchor does.
                let along = fold_way(j.a.panel).map_or(j.b.origin.dot(j.b.dir), |way| j.b.origin.dot(way));
                made.push((p, PanelMade::Fold { feature, from: on_key.clone(), place: 0 }, format!("F{feature}/{on_key}"), along));
            }
            PanelsBy::Bends(lines, _) if j.a.panel >= from => {
                // Along a path flange's path: its line at the panel's place along the path.
                let mut depth = 1;
                let mut at = j.a.panel;
                while depth <= n {
                    match made_at(at) {
                        Some(k) if k.a.panel >= from => {
                            at = k.a.panel;
                            depth += 1;
                        }
                        _ => break,
                    }
                }
                let Some((curve, line)) = lines.get(depth) else { continue };
                made.push((p, PanelMade::Chain { feature, curve: curve.clone() }, format!("F{feature}/{line}"), stands));
            }
            PanelsBy::Bends(_, past) => {
                // On a rim of the sheet as it was: a bend's anchor lies inside the edge it was
                // drawn on by its setback, within the radius and a thickness, whichever way the
                // bend was placed on the edge, and past that by its offset.
                let band = match &j.kind {
                    JointKind::Bend(bend) => 2.0 * (bend.radius + sk.thickness) + past,
                    _ => 0.0,
                };
                let (on, edge) = match before.and_then(|b| b.rim_part_along(j.a.panel, j.a.origin, j.a.dir, band)) {
                    Some(rim @ SheetPart::Rim { edge: RimEdge::Converted { .. }, .. }) => (None, Some(rim)),
                    on => (on, None),
                };
                let key = match &on {
                    Some(SheetPart::Rim { panel, edge }) => format!("F{feature}/{panel}/{}", edge.role().replace(':', ".")),
                    _ => format!("F{feature}/{on_key}/?"),
                };
                made.push((p, PanelMade::Bend { feature, on, edge }, key, stands));
            }
        }
    }
    // Keys several panels would share, and a fold's pieces, numbered from 1 in the order they
    // stand: a rank, never the measure.
    let mut shared: std::collections::BTreeMap<String, Vec<(f64, usize)>> = std::collections::BTreeMap::new();
    for (k, (_, _, key, at)) in made.iter().enumerate() {
        shared.entry(key.clone()).or_default().push((*at, k));
    }
    for (key, mut members) in shared {
        let fold = matches!(by, PanelsBy::Fold(_));
        members.sort_by(|x, y| x.0.total_cmp(&y.0));
        // When a Pattern or Mirror applies several fold copies under one feature id, continue
        // numbering from the highest rank already tagged on the same source panel so every copy
        // keeps a distinct persistent panel key (#25429).
        let prefix = format!("{key}#");
        let existing = sk.sheet.panels.iter().take(from).filter_map(|p| p.name.strip_prefix(&prefix)?.parse::<usize>().ok()).max().unwrap_or(0);
        for (rank, (_, k)) in members.iter().enumerate() {
            let Some((p, recipe, _, _)) = made.get_mut(*k) else { continue };
            let place_rank = existing + rank + 1;
            let numbered = if fold || members.len() > 1 || existing > 0 { format!("{key}#{place_rank}") } else { key.clone() };
            if let PanelMade::Fold { place, .. } = recipe {
                *place = place_rank;
            }
            if let Some(slot) = keys.get_mut(*p) {
                *slot = numbered;
            }
        }
    }
    for (p, recipe, _, _) in made {
        let Some(key) = keys.get(p).cloned() else { continue };
        if let Some(panel) = sk.sheet.panels.get_mut(p) {
            if let Some(boundary) = sk.converted_boundaries.remove(&panel.name) {
                sk.converted_boundaries.insert(key.clone(), boundary);
            }
            panel.name.clone_from(&key);
        }
        sk.recipes.retain(|(k, _)| *k != key);
        sk.recipes.push((key, recipe));
    }
}

/// What a deboss of `depth` says when it cuts right through the body `name`.
fn deboss_through_note(name: &str, depth: f64) -> String {
    format!(
        "the deboss cuts through `{name}`: no material is left under its profile past {} mm, so it makes an opening, not a recess",
        show_mm(depth)
    )
}

/// Which faces of `tool` came from where `from` says, by the kernel's history of it; `None` where
/// it has none.
fn tool_faces(tool: &Body, from: impl Fn(&FaceOrigin) -> bool) -> Option<Vec<bool>> {
    Some(tool.history()?.faces.iter().map(|face| face.origins.iter().any(&from)).collect())
}

/// Whether `lineage` is of the body `name`, or of a piece of it, after a cut.
fn is_of(lineage: &Lineage, name: &str) -> bool {
    lineage.operands.first().is_some_and(|o| matches!(o.as_ref(), Operand::Body(n) if n == name))
}

/// Whether any face of the bodies a cut left (their `lineages`, each over the body cut and then
/// each tool) came from a tool's floor, `floors[k]` marking tool `k`'s: a recess keeps the floor,
/// a cut right through does not. `None` where the history cannot tell.
fn floor_left(lineages: &[Option<&Lineage>], floors: &[Vec<bool>]) -> Option<bool> {
    if lineages.is_empty() {
        return None;
    }
    let mut left = false;
    for lineage in lineages {
        let lineage = (*lineage)?;
        if lineage.operands.len() != floors.len() + 1 {
            return None;
        }
        left |= lineage.history.faces.iter().flat_map(|f| &f.origins).any(|o| {
            matches!(*o, FaceOrigin::Face { operand, face }
                if operand.checked_sub(1).and_then(|k| floors.get(k)).and_then(|f| f.get(face)) == Some(&true))
        });
    }
    Some(left)
}

/// Why an Emboss is refused whose raised material stands apart from the bodies it joins
/// (#34357): a plate raised from a sketch plane clear of the body, or over a body other than its
/// targets. `name` is the body it would leave in `n` pieces; `None` for a raised piece that would
/// be a body of its own. Unlike an Extrude Join, an Emboss has no New Body for a separate piece, so
/// it is never what was meant.
fn apart_message(name: Option<&str>, n: usize) -> String {
    let what = match name {
        Some(name) => format!("doesn't touch `{name}` and would leave it in {n} separate pieces"),
        None => "doesn't touch any body and would be a body of its own".to_owned(),
    };
    format!("emboss: the raised profile {what}; draw the profile over the body, or pick a Target Face to raise it onto")
}

/// How many pieces `made` has, when one of them holds none of the material of `olds`, the bodies
/// an Emboss joined into it: a piece raised clear of them. `None` when every piece holds some.
/// Asked of each piece, not of the count of pieces before and after: a join that merges two bodies
/// has one piece fewer, which would hide a piece apart. A piece the kernel cannot intersect counts
/// as holding some, so the check never refuses an Emboss it cannot decide.
fn pieces_apart(olds: &[&Body], made: &Body) -> Option<usize> {
    let pieces = made.lumps().ok()?;
    if pieces.len() < 2 && !olds.is_empty() {
        // One piece joined onto the bodies holds them: a Join removes nothing.
        return None;
    }
    let holds = |piece: &Body| olds.iter().any(|old| kernel::boolean(piece, old, BoolOp::Intersect).map_or(true, |hit| hit.is_some()));
    (!pieces.iter().all(holds)).then_some(pieces.len())
}

/// Why an Emboss that took the bodies from `before` to `after` would be refused if it were made now
/// (#34357): its raised profile leaves a piece clear of every body it changed or merged, or makes a
/// body of its own. `None` when every piece holds material the bodies had. Asked by the commands that
/// make or edit an Emboss, never by a rebuild: a saved design keeps such a piece, with a warning.
pub fn emboss_apart(before: &ModelState, after: &ModelState) -> Option<String> {
    let kept = |b: &ModelBody| after.body(&b.name).is_some_and(|now| now.body.same_shape(&b.body));
    let olds: Vec<&Body> = before.bodies.iter().filter(|b| !kept(b)).map(|b| &b.body).collect();
    after.bodies.iter().find_map(|now| {
        let was = before.body(&now.name);
        if was.is_some_and(|b| b.body.same_shape(&now.body)) {
            return None;
        }
        pieces_apart(&olds, &now.body).map(|n| apart_message(was.map(|_| now.name.as_str()), n))
    })
}

/// Join (`depth > 0`) or cut projected emboss pieces onto `body`, keeping kernel lineage across
/// either the joined tool or the per-piece fallback so shallow emboss/deboss faces do not collapse
/// onto the base face's geometric name (#26155).
/// With it, the floors of the tools the cut took: of the pieces as given (`floors`), or of the one
/// tool they were joined into.
fn apply_emboss_pieces(body: Traced, pieces: Vec<Body>, depth: f64, floors: Option<Vec<Vec<bool>>>) -> Result<(Traced, Option<Vec<Vec<bool>>>)> {
    if pieces.is_empty() {
        return Err(kernel::KernelError::Invalid("emboss: the profile does not meet the selected face".into()).into());
    }
    let op = if depth > 0.0 { BoolOp::Union } else { BoolOp::Cut };
    let traced = kernel::guard("emboss", || {
        if let Ok(Some(tool)) = kernel::ops::join_pieces(pieces.clone())
            && let Ok(Some(result)) = kernel::boolean(&body.body, &tool, op)
        {
            // A join moves faces about and may report no history: a face of the joined tool is a
            // floor where it lies on the very surface of a piece's floor.
            let joined = floors.as_ref().map(|floors| {
                let surface = |body: &Body, face: usize| body.face_exact(face).map(|f| f.surface.clone());
                let on: Vec<_> = pieces
                    .iter()
                    .zip(floors)
                    .flat_map(|(piece, floor)| floor.iter().enumerate().filter(|(_, f)| **f).filter_map(move |(i, _)| surface(piece, i)))
                    .collect();
                vec![(0..tool.face_count()).map(|i| surface(&tool, i).is_some_and(|s| on.contains(&s))).collect()]
            });
            return Ok((Traced::step(result, &[&body, &Traced::unnamed(tool)]), joined));
        }
        let mut current = body;
        for piece in pieces {
            let next = kernel::boolean(&current.body, &piece, op)
                .map_err(|e| kernel::KernelError::Failed(format!("emboss: a profile could not be applied to the face: {e}")))?
                .ok_or_else(|| kernel::KernelError::Invalid("emboss: a profile would leave nothing of the body".into()))?;
            current = Traced::step(next, &[&current, &Traced::unnamed(piece)]);
        }
        Ok((current, floors))
    })?;
    Ok(traced)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// At y = 3, the cylinder x-axis cross-section satisfies y² + (z + 10)² = 25,
    /// so the first entry below z = 0 is exactly z = -6 and the exit is -14.
    /// Thickness 2 gives overlap 1, hence the normal rib ends at -7. Mesh chords
    /// at y = 3 generally meet above/below -6 depending on tessellation density.
    #[test]
    fn rib_normal_extent_uses_exact_cylinder_crossings() {
        let mut sketch = solidcraft_sketch::Sketch::new();
        let a = sketch.add_point(Vec2::new(-0.5, 3.0), Some("a")).unwrap();
        let b = sketch.add_point(Vec2::new(0.5, 3.0), Some("b")).unwrap();
        sketch.add_curve(solidcraft_sketch::CurveKind::Line { a, b }, Some("line")).unwrap();
        let report = solidcraft_sketch::solve(&mut sketch);
        let ss = SolvedSketch {
            feature: 1,
            name: "Rib".into(),
            plane: Plane::XY,
            sketch,
            report,
            profiles: Vec::new(),
            profiles_3d: Vec::new(),
            ends: Default::default(),
            guessed_side_names: false,
        };
        let body = kernel::cylinder(Vec3::new(-2.0, 0.0, -10.0), Vec3::new(1.0, 0.0, 0.0), 5.0, 4.0).unwrap();
        let mut st = ModelState::default();
        st.bodies.push(ModelBody::new("Cylinder".into(), body, 2));
        let undrafted = RibDraft { angle: 0.0, pull: None, both_sides: None, at_support: false };
        let path = rib_path(&st, &ss, &["line".into()], [(RibEndMode::Auto, 0.0); 2], false, false).unwrap();
        let rib = rib_tool_normal(&st, &ss, &["line".into()], 2.0, None, false, path, false, false, crate::RibThicknessSide::Center, undrafted, None)
            .unwrap();
        let bounds = rib.0.body.exact_bounds().unwrap();
        assert!((bounds.min.z - (-7.0)).abs() < 1e-9, "{bounds:?}");
        assert_eq!(bounds.max.z, 0.0);
        // In-plane growth towards y = -10 probes z = ±4 at thickness 8.
        // There y = -10 + sqrt(25 - 16) = -7. Four intervals along the unit
        // curve give overlap 2 × (1/4) = 0.5, ending at y = -7.5.
        // A faceted circular section changes that entry just as for normal growth.
        st.bodies.clear();
        let body = kernel::cylinder(Vec3::new(-2.0, -10.0, 0.0), Vec3::new(1.0, 0.0, 0.0), 5.0, 4.0).unwrap();
        st.bodies.push(ModelBody::new("Cylinder".into(), body, 2));
        let path = rib_path(&st, &ss, &["line".into()], [(RibEndMode::Auto, 0.0); 2], false, false).unwrap();
        let rib = rib_tool(&st, &ss, &["line".into()], 8.0, None, false, path, false, false, crate::RibThicknessSide::Center, undrafted).unwrap();
        let bounds = rib.0.body.exact_bounds().unwrap();
        assert!((bounds.min.y - (-7.5)).abs() < 1e-9, "{bounds:?}");
        assert_eq!(bounds.max.y, 3.0);
    }

    #[test]
    fn rib_probe_falls_back_after_an_exact_failure_and_preserves_stops() {
        let positions = vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z];
        let body = kernel::mesh_body(&positions, &[[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]]).unwrap();
        let model = ModelBody::new("Mesh".into(), body, 1);
        let mesh = model.mesh();
        let probe = RibBodyProbe::new(&model.body, &mesh);
        // Force an exact query on a body with no exact form: a non-stop error must
        // take the same indexed mesh path as an imported mesh selected up front.
        probe.fallback.set(false);
        let mut cuts = Vec::new();
        probe.cuts(0, Vec3::new(0.1, 0.1, -1.0), Vec3::Z, 3.0, 1e-7, &mut cuts).unwrap();
        assert!(probe.fallback.get());
        assert_eq!(cuts.len(), 2);
        assert!((cuts[0].at - 1.0).abs() < 1e-9);
        assert!((cuts[1].at - 1.8).abs() < 1e-9);
        assert!(probe.contains(Vec3::new(0.1, 0.1, 0.1)).unwrap());
        let stopped = ray_entry(vec![1.0, 2.0], 1e-7, |_| Err(kernel::KernelError::Stopped("cancelled".into()).into()));
        assert!(matches!(stopped, Err(DocError::Kernel(kernel::KernelError::Stopped(_)))));
    }

    /// Between two crossings a ray is inside where it went in and goes out next. Crossings that
    /// contradict each other, or don't tell, leave it to the body, as does a ray that would start
    /// in the material; and another body's crossings say nothing of this one.
    #[test]
    fn rib_cuts_tell_the_inside_only_where_they_agree() {
        let cuts =
            |told: &[(f64, Option<bool>)]| -> Vec<RibCut> { told.iter().map(|&(at, enters)| RibCut { probe: 0, at, enters, face: None }).collect() };
        let through = cuts(&[(1.0, Some(true)), (2.0, Some(false)), (4.0, Some(true)), (5.0, Some(false))]);
        for (s, want) in [(0.5, false), (1.5, true), (3.0, false), (4.5, true), (6.0, false)] {
            assert_eq!(told_inside(&through, 0, s), Some(want), "{s}");
            assert_eq!(told_inside(&through, 1, s), None, "another body, {s}");
        }
        for (told, s) in [
            (cuts(&[(1.0, Some(true)), (2.0, Some(true))]), 1.5),
            (cuts(&[(1.0, None), (2.0, Some(false))]), 1.5),
            (cuts(&[(1.0, Some(true))]), 1.5),
            (cuts(&[(1.0, Some(false))]), 0.5),
            (Vec::new(), 0.5),
        ] {
            assert_eq!(told_inside(&told, 0, s), None);
        }
    }

    /// A flipped base's sketch region mirrors in the sketch's x axis exactly: its arc stays an arc
    /// and bulges the mirrored way, and the outline keeps its sense.
    #[test]
    fn a_flipped_region_mirrors_its_arcs_exactly() {
        let c = Vec2::new(40.0, 30.0);
        let r = Vec2::new(10.0, 0.0);
        let half =
            Loop2 { segs: vec![Seg2::Arc { center: c, radius: 10.0, start: 0.0, sweep: std::f64::consts::PI }, Seg2::Line { a: c - r, b: c + r }] };
        let mirrored = mirror_y(&Region2 { outer: half, holes: vec![] }).outer;
        let arc = mirrored.segs.iter().find(|s| matches!(s, Seg2::Arc { .. })).unwrap();
        assert!(
            mirrored.is_ccw()
                && matches!(arc, Seg2::Arc { center, radius, .. } if (*center - Vec2::new(40.0, -30.0)).len() < 1e-12 && *radius == 10.0)
        );
        assert!((arc.mid() - Vec2::new(40.0, -40.0)).len() < 1e-9, "{:?}", arc.mid());
    }

    /// An Emboss's placement (#20386) turns the picked regions about the middle of their bounds
    /// and then shifts them along the sketch's own axes. A hole goes with its outline, an arc
    /// stays an arc, a shift alone is exact, and with nothing asked the regions come back as
    /// they are.
    #[test]
    fn an_emboss_placement_turns_about_the_middle_of_the_bounds_then_shifts() {
        let square =
            |x: f64, y: f64| Loop2::polygon(&[Vec2::new(x, y), Vec2::new(x + 10.0, y), Vec2::new(x + 10.0, y + 10.0), Vec2::new(x, y + 10.0)]);
        // Two squares over x 0..30 and y 0..10, the first with a round hole: the middle is (15, 5).
        let regions = vec![
            Region2 { outer: square(0.0, 0.0), holes: vec![Loop2::circle(Vec2::new(5.0, 5.0), 2.0)] },
            Region2 { outer: square(20.0, 0.0), holes: vec![] },
        ];
        assert_eq!(emboss_placement(regions.clone(), Vec2::ZERO, 0.0).unwrap(), regions);
        // A quarter turn about (15, 5) takes (x, y) to (20 - y, x - 10); then 100 along x.
        let placed = emboss_placement(regions.clone(), Vec2::new(100.0, 0.0), std::f64::consts::FRAC_PI_2).unwrap();
        let want = |p: Vec2| Vec2::new(120.0 - p.y, p.x - 10.0);
        assert_eq!(placed.len(), 2);
        for (was, now) in regions.iter().zip(&placed) {
            assert_eq!(was.holes.len(), now.holes.len());
            for (a, b) in was.loops().zip(now.loops()) {
                assert_eq!(a.segs.len(), b.segs.len());
                for (s, t) in a.segs.iter().zip(&b.segs) {
                    assert_eq!(std::mem::discriminant(s), std::mem::discriminant(t), "{s:?} became {t:?}");
                    for (p, q) in [(s.start(), t.start()), (s.mid(), t.mid()), (s.end(), t.end())] {
                        assert!((want(p) - q).len() < 1e-12, "{p:?} went to {q:?}");
                    }
                }
            }
        }
        // A whole turn more is the same placement.
        let again = emboss_placement(regions.clone(), Vec2::new(100.0, 0.0), 2.5 * std::f64::consts::PI).unwrap();
        assert!((again[1].outer.segs[0].start() - placed[1].outer.segs[0].start()).len() < 1e-9);
        let shifted = emboss_placement(regions.clone(), Vec2::new(3.0, -4.0), 0.0).unwrap();
        assert_eq!(shifted[1].outer.segs[0].start(), Vec2::new(23.0, -4.0));
        assert!(
            matches!(shifted[0].holes[0].segs[0], Seg2::Arc { center, radius, start, .. } if center == Vec2::new(8.0, 1.0) && radius == 2.0 && start == 0.0)
        );
        assert!(emboss_placement(regions.clone(), Vec2::new(f64::NAN, 0.0), 0.0).is_err());
        assert!(emboss_placement(regions, Vec2::ZERO, f64::INFINITY).is_err());
    }

    /// #40025: a recognized sheet is refused for what it lacks of its body only by a bend end kept set
    /// back, and where no skipped face or sharp edge explains it; anywhere else a warning says how much
    /// it lacks. The body is a 100 x 80 plate 2 thick with a 2 x 100 x 30 wall (6000 mm³) and a
    /// 2 x 2 x 2 block (8 mm³) on it, 70 mm from the wall; the sheet is the plate with either or
    /// neither. The kept end is by the block.
    #[test]
    fn a_recognized_sheet_is_refused_only_for_what_no_skip_or_sharp_edge_explains() {
        use crate::sheet_surface_convert::Departures;
        let bar = |x: f64, y: f64, w: f64, d: f64, z0: f64, z1: f64| {
            let outer = Loop2::polygon(&[Vec2::new(x, y), Vec2::new(x + w, y), Vec2::new(x + w, y + d), Vec2::new(x, y + d)]);
            let plane = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Y).unwrap();
            kernel::extrude_planar_regions(&plane, &[Region2 { outer, holes: vec![] }], z0, z1).unwrap()
        };
        let join = |a: &Body, b: &Body| kernel::boolean(a, b, kernel::BoolOp::Union).unwrap().unwrap();
        let plate = bar(0.0, 0.0, 100.0, 80.0, 0.0, 2.0);
        let (walled, blocked) = (join(&plate, &bar(0.0, 0.0, 100.0, 2.0, 2.0, 32.0)), join(&plate, &bar(98.0, 72.0, 2.0, 2.0, 2.0, 4.0)));
        let body = join(&walled, &blocked);
        // The other kept end, by the wall, reaches less far than to it.
        let corner = vec![(Vec3::new(100.0, 78.0, 2.0), 5.0), (Vec3::new(50.0, 10.0, 2.0), 5.0)];
        let kept = Departures { kept: corner.clone(), ..Departures::default() };
        let on_wall = [Vec3::new(50.0, 0.0, 20.0)];
        let refused = |r: Result<std::result::Result<Option<String>, String>>| r.unwrap().unwrap_err();
        let said = |r: Result<std::result::Result<Option<String>, String>>| r.unwrap().unwrap().unwrap_or_default();
        let check = |body: &Body, made: &Body, skip: &[Vec3], meant: &Departures| {
            unlike(body, made, skip, meant, &|| Err(DocError::Invalid("no sheet".into())))
        };
        assert_eq!(said(check(&body, &body, &[], &kept)), "");
        // The wall left out: its own face explains it. With no other face doing so it is said, and no
        // flange is blamed.
        assert_eq!(said(check(&body, &blocked, &on_wall, &kept)), "");
        for skip in [&[][..], &[Vec3::new(50.0, 80.0, 1.0)]] {
            let w = said(check(&body, &blocked, skip, &kept));
            assert!(w.contains("6000.000 mm³ less than the body") && !w.contains("flange"), "{w}");
        }
        // The block gone by the kept end is refused, alone, with the wall skipped, and with the wall
        // gone too; there for the block alone.
        for (made, skip) in [(&walled, &[][..]), (&plate, &on_wall), (&plate, &[])] {
            let e = refused(check(&body, made, skip, &kept));
            assert!(e.contains("have 8.000 mm³ less"), "{e}");
        }
        // Nor does the whole body as a sheet, 8 mm³ less, excuse it; coming back as it is, it does.
        let whole = |more: f64| unlike(&body, &plate, &on_wall, &kept, &|| Ok(more));
        assert!(refused(whole(-8.0)).contains("have 8.000 mm³ less"));
        assert_eq!(said(whole(0.0)), "");
        // More than the body is told as such.
        let e = refused(check(&walled, &blocked, &on_wall, &kept));
        assert!(e.contains("have 8.000 mm³ more"), "{e}");
        // The block at a sharp edge is what bending it takes; on a kept flange, or by a kept end,
        // that can't be told.
        let edge = vec![Vec3::new(100.0, 60.0, 2.0), Vec3::new(100.0, 80.0, 2.0)];
        let sharp = |flange: bool, kept: Vec<(Vec3, f64)>| Departures { sharp: vec![(edge.clone(), flange, 5.0)], kept };
        assert_eq!(said(check(&body, &walled, &[], &sharp(false, Vec::new()))), "");
        for near in [sharp(true, Vec::new()), sharp(false, corner)] {
            assert!(said(check(&body, &walled, &[], &near)).contains("may meet its neighbour"));
        }
        let w = said(check(&body, &blocked, &[], &sharp(false, Vec::new())));
        assert!(w.contains("6000.000 mm³ less than the body, its sharp edges apart"), "{w}");
        // Each edge explains what lies in its own reach: an edge 20 mm from the block does with 25 mm,
        // not with 5 beside another edge of 25 that is 90 mm away.
        let (near, far) = (vec![Vec3::new(98.0, 52.0, 2.0), Vec3::new(100.0, 52.0, 2.0)], vec![Vec3::new(5.0, 60.0, 2.0), Vec3::new(5.0, 80.0, 2.0)]);
        let edges = |a: f64, b: f64| Departures { sharp: vec![(near.clone(), false, a), (far.clone(), false, b)], kept: Vec::new() };
        assert_eq!(said(check(&body, &walled, &[], &edges(25.0, 5.0))), "");
        let w = said(check(&body, &walled, &[], &edges(5.0, 25.0)));
        assert!(w.contains(" 8.000 mm³ less than the body, its sharp edges apart"), "{w}");
    }
}
