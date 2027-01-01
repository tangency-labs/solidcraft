//! A Cable feature's body ([`FeatureKind::CableBody`]): its saved route's outside diameter swept
//! along the cable where the parts are placed now. A route that holds its cable's lengths lays
//! the cable as the least-bending curve of those lengths through its anchors
//! ([`solidcraft_feature_route::shape`]), swept along tangent circular arcs fitted to it; a route
//! without lays it along its anchors, straight between them and round at the corners it rounds
//! ([`solidcraft_feature_route::laid_arcs`]); a Cable feature with a corner radius also rounds
//! the corners the route leaves sharp, for its body only
//! ([`solidcraft_feature_route::body_corners`]).
//!
//! The anchors where they are and the accepted installation, if any, determine the shape, not
//! the pose before: the body is the same wherever the design was moved from. A study that
//! follows a loop from pose to pose (`route.check`) can find it on the other side of a pose
//! where both sides bend the cable alike.
//!
//! A cable is solved in the frame of its first anchor's part ([`part_frame`]), so where its
//! anchors sit as before relative to that part, the cable is the one before, moved with it: a
//! joint drive that carries a whole leg moves the leg's cables rather than laying them again
//! ([`CABLES_KEPT`]).

use super::*;
use crate::routes::{AcceptedInstallation, AcceptedSpan, BranchStart, CableRoute, RouteAnchor, RouteSection};
use cad_geom::lean_geom::GuideProfile;
use cad_geom::ribbon::{Lay, Station};
use solidcraft_feature_route::shape::{
    Grip, Hold, Rigid3, SWEEP_ARC_TURN, Shape, ShapeAnchor, ShapeError, ShapeOptions, WallError, equilibrium, grip_shape, hold_shape,
};
use solidcraft_feature_route::{LaidError, RibbonLaidError, RoundedOutcome, Unrounded, body_corners, laid_arcs};

fn invalid(why: impl Into<String>) -> DocError {
    DocError::Invalid(why.into())
}

/// The body of Cable feature `f` along route `route`, rounding the corners a route without
/// lengths leaves sharp at `corner_radius` where the feature gives one; `warning` names the
/// corners rounded smaller to fit.
pub(super) fn tool(doc: &Document, f: &Feature, route: u64, corner_radius: Option<f64>, warning: &mut Option<String>) -> Result<Traced> {
    if f.component != 0 {
        return Err(invalid("a cable's body is made in the top assembly, where its route's anchors are placed"));
    }
    let route = doc.cable_routes.iter().find(|r| r.id == route).ok_or_else(|| invalid("the cable route this body follows was deleted"))?;
    if let Some(RouteSection::Ribbon { width, thickness }) = route.section {
        return ribbon_tool(doc, route, width, thickness, corner_radius, warning);
    }
    let radius = route
        .od
        .filter(|d| d.is_finite() && *d > 0.0)
        .map(|d| d / 2.0)
        .ok_or_else(|| invalid(format!("cable route `{}` needs the cable's outside diameter for its body", route.name)))?;
    let (anchors, placed) = placed_route(doc, route)?;
    let frame = first_part_frame(doc, &anchors, &placed);
    let accepted = route.accepted.as_ref().and_then(|a| a.seed_at(frame));
    // The anchor-only key cannot distinguish installations, nor can it stand in for placing
    // a guide that moves independently and checking its linked source.
    let key = frame
        .filter(|_| route.accepted.is_none() && route.support.is_none())
        .map(|frame| CableKey::of(route, &anchors, radius, corner_radius, &placed, frame));
    let kept = key.as_ref().and_then(|key| CABLES.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(|k| k.matches(key)));
    let body = match (kept, &key) {
        (Some((body, then, smaller)), Some(key)) => {
            // The corners rounded smaller, named for this route: another route of the same
            // numbers can have put the body.
            if let Some(said) = smaller_corners_warning(route, corner_radius, &smaller) {
                *warning = Some(said);
            }
            moved(&body, then, key.frame)?
        }
        _ => {
            let (segs, smaller): (Vec<kernel::PathSeg>, Vec<(usize, f64)>) = match &route.lengths {
                Some(lengths) => (solved(doc, route, &anchors, &placed, lengths, accepted.as_ref(), frame)?, Vec::new()),
                None => laid(route, &anchors, &placed, corner_radius)?,
            };
            if let Some(said) = smaller_corners_warning(route, corner_radius, &smaller) {
                *warning = Some(said);
            }
            let body = swept_cable_body(radius, &segs)?;
            if let Some(key) = key {
                let frame = key.frame;
                // Dropped after the lock: the cable another thread put meanwhile, or the oldest.
                let dropped =
                    CABLES.lock().unwrap_or_else(std::sync::PoisonError::into_inner).put(key, (body.clone(), frame, smaller), CableKey::matches);
                drop(dropped);
            }
            body
        }
    };
    Ok(crate::lineage::pipe_tool(body, Loop2::circle(Vec2::ZERO, radius).segs.len()))
}

/// The cable's body: a round section of `radius` swept along `segs`, starting square to the path
/// at its first point. The Cable feature's body and a route check's overlap analysis share this,
/// so both sweep the same cable the same way.
pub fn swept_cable_body(radius: f64, segs: &[kernel::PathSeg]) -> Result<kernel::Body> {
    let first = segs.first().ok_or_else(|| invalid("the cable has no length"))?;
    let (t, _) = first.tangents().ok_or_else(|| invalid("the cable's first anchors are at one point"))?;
    let plane = Plane::from_normal(first.start(), t).ok_or_else(|| invalid("the cable's section plane"))?;
    let region = Region2 { outer: Loop2::circle(Vec2::ZERO, radius), holes: Vec::new() };
    Ok(kernel::sweep(&plane, &region, segs)?)
}

/// The most a flat cable's face turns between two neighbouring sections of its body where it
/// twists: 10°, so a straight between them is within 0.4 % of the ribbon's width of the twisted
/// surface (1 − cos 5°).
const RIBBON_SECTION_TURN: f64 = std::f64::consts::PI / 18.0;

/// The most sections a twisting ribbon's body is lofted through (the kernel's loft along a
/// centreline takes 50).
const RIBBON_SECTIONS: usize = 50;

/// The salt a Cable feature whose route holds its cable's lengths adds to its fingerprint (a
/// saved model's old fingerprint is the new one XOR this; a test of a saved design reads it).
/// Such a cable is now solved in its first anchor's part's frame, where it was solved in the
/// world's, and can bow to its other side: a design saved before evaluates it once again, with
/// the changed-result note where it does.
#[doc(hidden)]
pub fn cable_part_frame_salt() -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    "cable-solved-in-part-frame".hash(&mut h);
    h.finish()
}

/// Whether `f` is a Cable feature whose route's shape is solved from its lengths
/// ([`cable_part_frame_salt`]); one laid along its anchors does not pick a side, and is not.
pub(super) fn solved_in_part_frame(doc: &Document, f: &Feature) -> bool {
    let FeatureKind::CableBody { route, .. } = &f.kind else { return false };
    doc.cable_routes.iter().any(|r| r.id == *route && r.lengths.is_some())
}

/// The body of a flat cable along `route`: its rectangle swept along the route as laid along its
/// anchors, its face turned as [`solidcraft_feature_route::laid_ribbon`] lays it. With
/// `corner_radius` it also rounds the corners the route leaves sharp, as a round cable's body
/// does ([`laid`]); the ribbon lies flat around each of those unless an anchor there holds its face.
fn ribbon_tool(
    doc: &Document,
    route: &CableRoute,
    width: f64,
    thickness: f64,
    corner_radius: Option<f64>,
    warning: &mut Option<String>,
) -> Result<Traced> {
    let name = &route.name;
    if !(width.is_finite() && thickness.is_finite() && width > 0.0 && thickness > 0.0) {
        return Err(invalid(format!("cable route `{name}`'s ribbon needs a width and a thickness above 0")));
    }
    if route.lengths.is_some() {
        return Err(invalid(format!(
            "cable route `{name}` is a flat cable of set lengths, whose shape is not solved yet: clear its lengths to lay it along its anchors"
        )));
    }
    let (anchors, placed) = placed_route(doc, route)?;
    let normals = anchors.iter().map(|a| placed_normal(doc, a)).collect::<Vec<_>>();
    let (path, lay) = laid_ribbon(route, &anchors, &placed, &normals, corner_radius, warning)?;
    let body = swept_ribbon_body(&path, &lay, width, thickness).map_err(|e| invalid(format!("the flat cable of route `{name}`: {e}")))?;
    Ok(crate::lineage::pipe_tool(body, 4))
}

/// A flat cable along `route` through its placed anchors, its face held by `normals` (world),
/// its corners as [`corners`] rounds them. The errors name the route and the anchor.
fn laid_ribbon(
    route: &CableRoute,
    anchors: &[RouteAnchor],
    placed: &[(Vec3, Option<Vec3>)],
    normals: &[Option<Vec3>],
    corner_radius: Option<f64>,
    warning: &mut Option<String>,
) -> Result<(Vec<kernel::PathSeg>, Lay)> {
    let pose: Vec<Vec3> = placed.iter().map(|&(p, _)| p).collect();
    let (corners, smaller) = corners(route, anchors, &pose, corner_radius)?;
    if let Some(said) = smaller_corners_warning(route, corner_radius, &smaller) {
        *warning = Some(said);
    }
    let name = &route.name;
    match solidcraft_feature_route::laid_ribbon(&pose, &corners, normals) {
        Ok(laid) => Ok((laid.path, laid.lay)),
        Err(RibbonLaidError::Laid(e)) => Err(laid_error(name, e)),
        Err(RibbonLaidError::Unheld) => Err(invalid(format!(
            "the flat cable of route `{name}` has nothing holding its face: give an anchor its `normal`, or round a corner it lies flat around"
        ))),
        Err(RibbonLaidError::AlongPath { anchor }) => Err(invalid(format!(
            "anchor {} of cable route `{name}` has a `normal` along the route there: a ribbon's face looks across it",
            anchor + 1
        ))),
        Err(RibbonLaidError::Conflicting { anchor }) => Err(invalid(format!(
            "anchor {} of cable route `{name}` sits where the anchor before it does, and its `normal` holds the ribbon's face another way",
            anchor + 1
        ))),
    }
}

/// A flat cable's body: a `width` × `thickness` rectangle square to `path`, its face as `lay`
/// turns it. Where it does not twist, one sweep (the kernel's sweep carries its section by the
/// path's rotation-minimising frame, as the lay does); where it twists, a loft along the path
/// through sections at most [`RIBBON_SECTION_TURN`] apart.
pub fn swept_ribbon_body(path: &[kernel::PathSeg], lay: &Lay, width: f64, thickness: f64) -> Result<kernel::Body> {
    let (w, t) = (width / 2.0, thickness / 2.0);
    let rectangle = Loop2::polygon(&[Vec2::new(-w, -t), Vec2::new(w, -t), Vec2::new(w, t), Vec2::new(-w, t)]);
    // The section's plane: its x across the ribbon's width, its y through its thickness, so its
    // normal is the direction of travel.
    let plane = |s: &Station| Plane { origin: s.point, x: s.width, y: s.normal };
    if !lay.twisted() {
        let first = lay.station(0, 0.0).ok_or_else(|| invalid("the cable has no length"))?;
        return Ok(kernel::sweep(&plane(&first), &Region2 { outer: rectangle, holes: Vec::new() }, path)?);
    }
    // Sections evenly spaced along the whole ribbon, as closely as the loft takes them: the loft
    // interpolates them as one smooth law, and a held stretch spanned by few sections would bend
    // towards the twist beside it.
    let length = lay.length();
    let mut spacing = length / (RIBBON_SECTIONS - 10) as f64;
    let stations = loop {
        let stations = lay.stations(RIBBON_SECTION_TURN, spacing).ok_or_else(|| invalid("the ribbon's sections"))?;
        if stations.len() <= RIBBON_SECTIONS || spacing >= length {
            break stations;
        }
        spacing *= 1.25;
    };
    if stations.len() > RIBBON_SECTIONS {
        return Err(invalid(format!(
            "it twists through more than {RIBBON_SECTIONS} sections ({}): hold its face at fewer anchors, or with less twist between them",
            stations.len()
        )));
    }
    let sections: Vec<(Plane, Loop2)> = stations.iter().map(|s| (plane(s), rectangle.clone())).collect();
    Ok(kernel::loft_along_centerline(&sections, path, false)?)
}

/// A flat cable's face normal at anchor `a` in the world, where its part is placed (of any
/// length), or `None`: the anchor holds none, or its part is not placed (the anchor's point says
/// so first).
fn placed_normal(doc: &Document, a: &RouteAnchor) -> Option<Vec3> {
    let n = a.normal?;
    let m = anchor_frame(doc, &a.occurrence, a.component)?;
    Some(crate::apply_point(&m, n) - crate::apply_point(&m, Vec3::ZERO))
}

/// Anchor `i` of `route` in the world, where its part is placed in the design: its point and,
/// when it has one, its direction (of any length: the shape takes its unit).
fn placed_anchor(doc: &Document, route: &CableRoute, i: usize, a: &RouteAnchor) -> Result<(Vec3, Option<Vec3>)> {
    let broken = |why: &str| invalid(format!("anchor {} of cable route `{}` {why}", i + 1, route.name));
    let m = anchor_frame(doc, &a.occurrence, a.component).ok_or_else(|| broken("is not on its part any more; attach it again"))?;
    // As the route reader has it: a linked source re-read under the anchor may have moved the
    // point it was attached to.
    let sources = doc.route_sources(&a.occurrence);
    if sources.iter().any(|source| !source.is_known()) || sources != a.sources {
        return Err(broken("is on a linked source that changed or could not be verified: update the link or attach it again"));
    }
    let point = crate::apply_point(&m, a.point);
    let direction = a.direction.map(|d| crate::apply_point(&m, d) - crate::apply_point(&m, Vec3::ZERO));
    Ok((point, direction))
}

/// The world frame of the part anchor `a` sits on: its occurrence path walked from the root,
/// where the design places each occurrence (an inactive pattern copy places nothing). `None`
/// when the path no longer leads to the component the anchor was made on.
fn anchor_frame(doc: &Document, occurrence: &[u64], made_on: u64) -> Option<Mat> {
    let m = doc.placement_frame(occurrence).ok()?;
    let placed = match occurrence.last() {
        Some(id) => doc.occurrences.iter().find(|o| o.id == *id)?.component,
        None => 0,
    };
    (placed == made_on).then_some(m)
}

/// Resolve the inherited start before placing any anchors. The span flags, frame and placed
/// points must all refer to this same list, including when the branch has only one own anchor.
fn placed_route<'a>(doc: &Document, route: &'a CableRoute) -> Result<(Cow<'a, [RouteAnchor]>, Vec<(Vec3, Option<Vec3>)>)> {
    let anchors = doc.route_body_anchors(route).ok_or_else(|| {
        invalid(format!(
            "cable route `{}` branches from a parent route or anchor that is missing or forms a cycle: edit its `from` anchor",
            route.name
        ))
    })?;
    let placed = anchors.iter().enumerate().map(|(i, a)| placed_anchor(doc, route, i, a)).collect::<Result<Vec<_>>>()?;
    Ok((anchors, placed))
}

/// The least-bending cable of `lengths` through the placed anchors, as tangent arcs through its
/// solved centreline: each anchor and evenly spaced points of each span between.
fn solved(
    doc: &Document,
    route: &CableRoute,
    anchors: &[RouteAnchor],
    placed: &[(Vec3, Option<Vec3>)],
    lengths: &[f64],
    seed: Option<&Shape>,
    frame: Option<Rigid3>,
) -> Result<Vec<kernel::PathSeg>> {
    solved_shape(doc, route, anchors, placed, lengths, seed, frame)?
        .arcs(SWEEP_ARC_TURN)
        .ok_or_else(|| invalid(format!("the shape of the cable of route `{}` turns too sharply to sweep where the parts are now", route.name)))
}

/// The route's cable solved where `placed` puts its anchors: what the Cable feature sweeps,
/// what `route.accept` saves, and what a route check walks pose by pose. Seeded with the
/// installation the user accepted where the route holds one, so the solve follows the cable
/// the user installed; the errors name the route and its anchors. Solved in `frame`, the
/// first anchor's part ([`part_frame`]), where it is given.
pub fn solved_shape(
    doc: &Document,
    route: &CableRoute,
    anchors: &[RouteAnchor],
    placed: &[(Vec3, Option<Vec3>)],
    lengths: &[f64],
    seed: Option<&Shape>,
    frame: Option<Rigid3>,
) -> Result<Shape> {
    let anchors = shape_anchors(anchors, placed);
    let options = ShapeOptions { frame, ..ShapeOptions::default() };
    equilibrium(&anchors, lengths, seed, route.support_placed(doc)?, options).map_err(|e| shape_error(route, e))
}

fn shape_anchors(anchors: &[RouteAnchor], placed: &[(Vec3, Option<Vec3>)]) -> Vec<ShapeAnchor> {
    anchors
        .iter()
        .zip(placed)
        .map(|(a, &(point, direction))| ShapeAnchor { point, hold: if a.slides { Hold::Sliding } else { Hold::Tied }, direction })
        .collect()
}

fn shape_error(route: &CableRoute, error: WallError) -> DocError {
    match error {
        WallError::Free(e) => match e {
            ShapeError::Invalid(why) => invalid(format!("cable route `{}`: {why}", route.name)),
            ShapeError::TooShort { first, last, deficit_mm } => invalid(format!(
                "the cable of route `{}` is {deficit_mm:.1} mm too short to reach from anchor {} to anchor {} where the parts are now",
                route.name,
                first + 1,
                last + 2
            )),
            ShapeError::Straightened { span, anchor } => invalid(format!(
                "the cable of route `{}` is pulled straight from anchor {} to anchor {} where the parts are now, so it cannot leave anchor {} along its direction",
                route.name,
                span + 1,
                span + 2,
                anchor + 1
            )),
            ShapeError::Unsettled { .. } => {
                invalid(format!("the shape of the cable of route `{}` did not settle where the parts are now", route.name))
            }
        },
        WallError::GuideTooShort { deficit_mm, .. } => {
            invalid(format!("the cable of route `{}` is {deficit_mm:.1} mm too short to wrap its rounded guide where the parts are now", route.name))
        }
        WallError::Unsupported(why) => invalid(format!("cable route `{}` against its rounded guide: {why}", route.name)),
        WallError::Unsettled { .. } => invalid(format!("the shape of the cable of route `{}` did not settle against its rounded guide", route.name)),
    }
}

fn guide_at(route: &CableRoute, point: Vec3, along: Vec3, normal: Vec3) -> Result<GuideProfile> {
    let broken = |why: &str| invalid(format!("the rounded guide of cable route `{}` {why}", route.name));
    let support = route.support.as_ref().ok_or_else(|| broken("is missing"))?;
    let radius = route
        .od
        .filter(|d| d.is_finite() && *d > 0.0)
        .map(|d| d / 2.0)
        .ok_or_else(|| broken("needs the cable's outside diameter to hold the centreline a cable radius off the surface"))?;
    GuideProfile::over_edge(point, along, normal, support.radius, radius).ok_or_else(|| broken("needs an `along` perpendicular to its `normal`"))
}

/// The route's installation where the parts are placed now, for `route.accept` to save: the
/// solved shape, and the anchors' world points and directions it was solved at. Needs the
/// route's own lengths; solves cold (the acceptance is the first shape, not a follower).
pub fn installation_now(doc: &Document, route: &CableRoute) -> Result<(Shape, Vec<(Vec3, Option<Vec3>)>)> {
    let lengths = route.lengths.as_deref().ok_or_else(|| {
        invalid(format!("cable route `{}` holds no lengths: there is no cable shape to accept — give it `lengths` or `cut_length`", route.name))
    })?;
    let (anchors, placed) = placed_route(doc, route)?;
    let solved = solved_shape(doc, route, &anchors, &placed, lengths, None, first_part_frame(doc, &anchors, &placed))?;
    Ok((solved, placed))
}

impl CableRoute {
    /// Effective points and directions at the design pose, after checking each anchor's identity.
    pub fn placed_anchors(&self, doc: &Document) -> Result<Vec<(Vec3, Option<Vec3>)>> {
        Ok(placed_route(doc, self)?.1)
    }

    /// The frame the cable is solved in, with the anchors from [`Self::placed_anchors`].
    pub fn first_part_frame(&self, doc: &Document, placed: &[(Vec3, Option<Vec3>)]) -> Option<Rigid3> {
        match doc.route_start_anchor(self) {
            BranchStart::None => first_part_frame(doc, &self.anchors, placed),
            BranchStart::Anchor(start) => first_part_frame(doc, &[start], placed),
            BranchStart::Broken => None,
        }
    }

    /// The rounded support at the design pose, offset by the cable radius, or `None` when
    /// the route has no support. Check its identity just as for the anchors.
    pub fn support_placed(&self, doc: &Document) -> Result<Option<GuideProfile>> {
        let Some(support) = &self.support else { return Ok(None) };
        let name = &self.name;
        let broken = |why: &str| invalid(format!("the rounded guide of cable route `{name}` {why}"));
        let m = anchor_frame(doc, &support.occurrence, support.component).ok_or_else(|| broken("is not on its part any more; attach it again"))?;
        let sources = doc.route_sources(&support.occurrence);
        if sources.iter().any(|source| !source.is_known()) || sources != support.sources {
            return Err(broken("is on a linked source that changed or could not be verified: update the link or attach it again"));
        }
        let point = crate::apply_point(&m, support.point);
        let along = crate::apply_vector(&m, support.along);
        let normal = crate::apply_vector(&m, support.normal);
        guide_at(self, point, along, normal).map(Some)
    }

    /// The preview at the design pose, following the accepted installation if there is one.
    /// A grip is still held here; these points must not be saved as the installation.
    pub fn preview_shape(&self, doc: &Document, grip: Option<Grip>) -> Result<Arc<Shape>> {
        let (anchors, placed) = placed_route(doc, self)?;
        let frame = first_part_frame(doc, &anchors, &placed);
        let guide = self.support_placed(doc)?;
        self.follow(&anchors, &placed, frame, guide, grip.map(Pull::Hold))
    }

    /// Pull, release, and solve again without the grip. Return the original anchor placements
    /// alongside the equilibrium, just as [`installation_now`] does for a cold installation.
    pub fn pulled_installation(&self, doc: &Document, grip: Grip) -> Result<(Shape, Vec<(Vec3, Option<Vec3>)>)> {
        let (anchors, placed) = placed_route(doc, self)?;
        let frame = first_part_frame(doc, &anchors, &placed);
        let guide = self.support_placed(doc)?;
        let solved = self.follow(&anchors, &placed, frame, guide, Some(Pull::Release(grip)))?;
        Ok((Arc::unwrap_or_clone(solved), placed))
    }

    /// As [`Self::preview_shape`], but following placements shown in a view (including a drag).
    /// The caller resolves the effective anchors and guide before passing their world values.
    pub fn shown_shape(
        &self,
        anchors: &[RouteAnchor],
        placed: &[(Vec3, Option<Vec3>)],
        frame: Option<Rigid3>,
        support: Option<(Vec3, Vec3, Vec3)>,
    ) -> Result<Arc<Shape>> {
        if support.is_some() != self.support.is_some() {
            return Err(invalid("the cable's rounded guide could not be placed"));
        }
        let guide = support.map(|(point, along, normal)| guide_at(self, point, along, normal)).transpose()?;
        self.follow(anchors, placed, frame, guide, None)
    }

    fn follow(
        &self,
        anchors: &[RouteAnchor],
        placed: &[(Vec3, Option<Vec3>)],
        frame: Option<Rigid3>,
        guide: Option<GuideProfile>,
        pull: Option<Pull>,
    ) -> Result<Arc<Shape>> {
        let lengths = self.lengths.as_deref().ok_or_else(|| invalid(format!("cable route `{}` holds no lengths", self.name)))?;
        let spans = lengths.len();
        if placed.len() != anchors.len() || placed.len().checked_sub(1) != Some(spans) {
            return Err(invalid("a cable needs one length a span"));
        }
        // Bound the installation before copying it into the preview key.
        let accepted = self.accepted.as_ref();
        if accepted.is_some_and(|a| a.spans.len() != spans || !a.fits_seed_budget()) {
            return Err(invalid(format!("cable route `{}` has an invalid installation", self.name)));
        }
        let options = ShapeOptions { frame, ..ShapeOptions::default() };
        let error = |e| shape_error(self, e);
        if let Some(pull) = pull {
            let anchors = shape_anchors(anchors, placed);
            let seed = accepted.and_then(|a| a.seed_at(frame));
            return match pull {
                Pull::Hold(grip) => hold_shape(&anchors, lengths, seed.as_ref(), guide, grip, options),
                Pull::Release(grip) => grip_shape(&anchors, lengths, seed.as_ref(), guide, grip, options),
            }
            .map(Arc::new)
            .map_err(error);
        }

        // A repaint must not solve again, even for a pose at which the cable cannot reach.
        // Only the plain preview is cached. Neither a pull nor a save trusts cached points.
        let profile = guide.map(|g| (g.join, g.along, g.centre, g.radius));
        let installed_frame = accepted.and_then(AcceptedInstallation::first_frame);
        let cached = PREVIEWS.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(|k| {
            k.frame == frame
                && k.installed_frame == installed_frame
                && k.guide == profile
                && k.placed == placed
                && k.lengths == lengths
                && k.slides.iter().copied().eq(anchors.iter().map(|a| a.slides))
                && k.seed.as_ref() == accepted.map(|a| &a.spans)
        });
        if let Some(cached) = cached {
            return cached.map_err(error);
        }
        // Copy the key only on a miss. Keep the solve outside the lock: the window and an
        // editor preview on a worker may need different poses at the same time.
        let key = PreviewKey {
            placed: placed.to_vec(),
            slides: anchors.iter().map(|a| a.slides).collect(),
            frame,
            installed_frame,
            lengths: lengths.to_vec(),
            guide: profile,
            seed: accepted.map(|a| a.spans.clone()),
        };
        let anchors = shape_anchors(anchors, placed);
        let seed = accepted.and_then(|a| a.seed_at(frame));
        let solved = equilibrium(&anchors, lengths, seed.as_ref(), guide, options).map(Arc::new);
        let dropped = PREVIEWS.lock().unwrap_or_else(std::sync::PoisonError::into_inner).put(key, solved.clone(), PartialEq::eq);
        drop(dropped);
        solved.map_err(error)
    }
}

enum Pull {
    Hold(Grip),
    Release(Grip),
}

/// All inputs to the equilibrium, exactly. In particular the guide can move independently of
/// the anchors and the accepted branch can change with every placement unchanged.
#[derive(PartialEq)]
struct PreviewKey {
    placed: Vec<(Vec3, Option<Vec3>)>,
    slides: Vec<bool>,
    frame: Option<Rigid3>,
    installed_frame: Option<Rigid3>,
    lengths: Vec<f64>,
    guide: Option<(Vec3, Vec3, Vec3, f64)>,
    seed: Option<Vec<AcceptedSpan>>,
}

static PREVIEWS: std::sync::Mutex<crate::end_plate::Recent<PreviewKey, std::result::Result<Arc<Shape>, WallError>>> =
    std::sync::Mutex::new(crate::end_plate::Recent::new(CABLES_KEPT));

/// The centreline a Cable feature with `corner_radius` lays `route` along where the parts are
/// placed now, as points along it (`steps` to each rounded corner): the solved shape of a route
/// with lengths, the accepted installation followed as the body follows it, else the anchors with
/// their corners rounded.
pub fn cable_centreline_now(doc: &Document, route: &CableRoute, corner_radius: Option<f64>, steps: usize) -> Result<Vec<Vec3>> {
    let (anchors, placed) = placed_route(doc, route)?;
    if let Some(lengths) = &route.lengths {
        let frame = first_part_frame(doc, &anchors, &placed);
        let accepted = route.accepted.as_ref().and_then(|a| a.seed_at(frame));
        return Ok(solved_shape(doc, route, &anchors, &placed, lengths, accepted.as_ref(), frame)?.points());
    }
    let pose: Vec<Vec3> = placed.iter().map(|&(p, _)| p).collect();
    let (corners, _) = corners(route, &anchors, &pose, corner_radius)?;
    solidcraft_feature_route::centreline(&pose, &corners, steps)
        .ok_or_else(|| invalid(format!("the rounded corners of cable route `{}` do not fit where the parts are now", route.name)))
}

/// The frame a cable is solved in: the part placed by `m` (its first anchor's), at `origin`
/// (that anchor's point). `None` where the placement does not keep three axes apart.
pub fn part_frame(m: &Mat, origin: Vec3) -> Option<Rigid3> {
    let [x, y] = [m[0], m[1]].map(|[x, y, z, _]| [x, y, z]);
    let [x, y, _] = cad_geom::frame::frame(x, y)?;
    Rigid3::frame(origin, Vec3::from(x), Vec3::from(y))
}

/// The frame a route's cable is solved in, with its effective `anchors` placed at `placed`.
fn first_part_frame(doc: &Document, anchors: &[RouteAnchor], placed: &[(Vec3, Option<Vec3>)]) -> Option<Rigid3> {
    let a = anchors.first()?;
    let m = anchor_frame(doc, &a.occurrence, a.component)?;
    part_frame(&m, placed.first()?.0)
}

/// The most Cable bodies kept to be moved again.
const CABLES_KEPT: usize = 128;

/// Cable bodies lately swept, each with the frame it was solved in and the corners it rounded
/// smaller than the feature's corner radius (each anchor and radius), which the warning names.
static CABLES: std::sync::Mutex<crate::end_plate::Recent<CableKey, (kernel::Body, Rigid3, Vec<(usize, f64)>)>> =
    std::sync::Mutex::new(crate::end_plate::Recent::new(CABLES_KEPT));

/// How near, in mm (and as a part of a unit direction), an anchor must sit where it sat
/// before, in its first anchor's part, for the cable to be the one before: rounding a
/// placement's turn leaves; far below anything the solve or the sweep resolves.
const SAME_PLACE: f64 = 1e-9;

/// What a cable's body is made from, in the frame of its first anchor's part: the route's own
/// numbers exactly, and its anchors where they sit in that frame. With the kernel, its rigor and
/// healing, as the end plates key theirs, and in tests the thread.
struct CableKey {
    bits: Vec<u64>,
    /// Each anchor's point, and its direction where it has one, in the frame.
    local: Vec<(Vec3, Option<Vec3>)>,
    /// Where the frame is now: not compared, it says where to move the cable to.
    frame: Rigid3,
    made_by: crate::kernel_stamp::KernelKey,
    rigor: kernel::rigor::Rigor,
    heals: bool,
    #[cfg(test)]
    thread: std::thread::ThreadId,
}

impl CableKey {
    fn of(
        route: &CableRoute,
        anchors: &[RouteAnchor],
        radius: f64,
        corner_radius: Option<f64>,
        placed: &[(Vec3, Option<Vec3>)],
        frame: Rigid3,
    ) -> CableKey {
        let mut bits = vec![radius.to_bits(), corner_radius.map_or(u64::MAX, f64::to_bits)];
        match &route.lengths {
            Some(lengths) => {
                bits.push(1);
                bits.extend(lengths.iter().map(|l| l.to_bits()));
            }
            None => bits.push(0),
        }
        for a in anchors {
            bits.extend([u64::from(a.slides), u64::from(a.round), a.radius.map_or(u64::MAX, f64::to_bits)]);
        }
        let back = frame.inverse();
        let local = placed.iter().map(|&(p, d)| (back.point(p), d.map(|d| back.vector(d)))).collect();
        CableKey {
            bits,
            local,
            frame,
            made_by: crate::kernel_stamp::KernelKey::here(),
            rigor: kernel::rigor::rigor(),
            heals: kernel::heals_tolerance_defects(),
            #[cfg(test)]
            thread: std::thread::current().id(),
        }
    }

    fn matches(&self, other: &CableKey) -> bool {
        let near = |a: Vec3, b: Vec3| (a - b).len() <= SAME_PLACE;
        #[cfg(test)]
        if self.thread != other.thread {
            return false;
        }
        self.bits == other.bits
            && self.made_by == other.made_by
            && self.rigor == other.rigor
            && self.heals == other.heals
            && self.local.len() == other.local.len()
            && self.local.iter().zip(&other.local).all(|(&(p, d), &(q, e))| {
                near(p, q)
                    && match (d, e) {
                        (Some(d), Some(e)) => near(d, e),
                        (None, None) => true,
                        _ => false,
                    }
            })
    }
}

/// A rigid motion as a placement matrix: its axes the columns, its shift the move.
fn rigid_mat(r: &Rigid3) -> Mat {
    let column = |v: Vec3, w: f64| [v.x, v.y, v.z, w];
    [column(r.x, 0.0), column(r.y, 0.0), column(r.z, 0.0), column(r.shift, 1.0)]
}

/// `body`, swept where its frame was `then`, moved with the frame to `now`.
fn moved(body: &kernel::Body, then: Rigid3, now: Rigid3) -> Result<kernel::Body> {
    if then == now {
        return Ok(body.clone());
    }
    Ok(kernel::transform_matrix(body, rigid_mat(&then.inverse().then(&now)))?)
}

/// The cable along its placed anchors: straight between them, round at each corner it rounds,
/// and with `corner_radius` round at each other corner it turns at, as large as fits up to that
/// radius (with the corners rounded smaller, each anchor and radius). A corner it turns without
/// rounding, or rounds more widely than its spans hold, is the feature's error, naming the
/// anchor: a tube swept through either would not keep the route.
fn laid(
    route: &CableRoute,
    anchors: &[RouteAnchor],
    placed: &[(Vec3, Option<Vec3>)],
    corner_radius: Option<f64>,
) -> Result<(Vec<kernel::PathSeg>, Vec<(usize, f64)>)> {
    let pose: Vec<Vec3> = placed.iter().map(|&(p, _)| p).collect();
    let (corners, smaller) = corners(route, anchors, &pose, corner_radius)?;
    Ok((laid_arcs(&pose, &corners).map_err(|e| laid_error(&route.name, e))?, smaller))
}

/// The corners a cable's body rounds along `pose`, each its anchor and radius: the route's own
/// rounded corners, and with `corner_radius` every other corner it turns at, as large as fits up
/// to that radius, and those rounded smaller ([`body_corners`]; [`smaller_corners_warning`]).
fn corners(route: &CableRoute, anchors: &[RouteAnchor], pose: &[Vec3], corner_radius: Option<f64>) -> Result<(Vec<(usize, f64)>, Vec<(usize, f64)>)> {
    let corners: Vec<(usize, f64)> = anchors.iter().enumerate().filter_map(|(i, a)| a.round.then_some((i, a.radius?))).collect();
    let Some(radius) = corner_radius else { return Ok((corners, Vec::new())) };
    body_corners(pose, &corners, radius)
        .ok_or_else(|| invalid(format!("the Cable feature of route `{}` needs a corner radius above 0 mm", route.name)))
}

/// The warning naming the corners of `route` its Cable feature rounds smaller than its
/// `corner_radius`, each anchor and the radius it is rounded at; none where none is.
fn smaller_corners_warning(route: &CableRoute, corner_radius: Option<f64>, smaller: &[(usize, f64)]) -> Option<String> {
    let radius = corner_radius.filter(|_| !smaller.is_empty())?;
    let at: Vec<String> = smaller.iter().map(|&(i, r)| format!("anchor {} at {r:.2} mm", i + 1)).collect();
    Some(format!(
        "cable route `{}`: the corner radius of {radius} mm does not fit every corner where the parts are now, so the body rounds smaller there: {}",
        route.name,
        at.join(", ")
    ))
}

/// Why route `name` cannot be laid along its anchors, naming the anchor.
fn laid_error(name: &str, e: LaidError) -> DocError {
    match e {
        LaidError::Invalid => invalid(format!("cable route `{name}` needs two anchors apart, and its rounded corners between them")),
        LaidError::Sharp { corner } => invalid(format!(
            "cable route `{name}` turns at anchor {} without rounding it, which a swept cable cannot follow: round that corner, give the Cable feature a `corner_radius`, or give the route its cable's lengths",
            corner + 1
        )),
        LaidError::Rounding(outcome) => invalid(match outcome {
            RoundedOutcome::Short { span, deficit_mm } => format!(
                "the rounded corners of cable route `{name}` do not fit between anchors {} and {} where the parts are now: {deficit_mm:.2} mm short; reduce their radii",
                span + 1,
                span + 2
            ),
            RoundedOutcome::UnresolvedSpan { span, .. } => format!(
                "the rounded corners of cable route `{name}` only just meet between anchors {} and {} where the parts are now; reduce their radii",
                span + 1,
                span + 2
            ),
            RoundedOutcome::Unrounded { corner, reason: Unrounded::FoldBack } => {
                format!("cable route `{name}` folds straight back at anchor {} where the parts are now, which no arc rounds", corner + 1)
            }
            RoundedOutcome::Unrounded { corner, .. } | RoundedOutcome::UnresolvedCorner { corner, .. } => {
                format!("the corner of cable route `{name}` at anchor {} cannot be rounded where the parts are now", corner + 1)
            }
            RoundedOutcome::Fits(_) => format!("cable route `{name}`'s rounded corners"),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(x: f64, y: f64, z: f64) -> Vec3 {
        Vec3::new(x, y, z)
    }

    fn anchor(point: Vec3, direction: Option<Vec3>) -> RouteAnchor {
        RouteAnchor {
            occurrence: vec![7],
            component: 2,
            point,
            radius: None,
            round: false,
            direction,
            slides: false,
            normal: None,
            sources: Vec::new(),
        }
    }

    #[test]
    fn an_installed_seed_changes_frames_without_moving_the_displacement_baseline() {
        // A 3 mm step along the part's x, then 4 mm along its y. The accepted part
        // has turned about world Z and the new one about X, both by a quarter turn.
        let old = [v(10.0, 20.0, 30.0), v(10.0, 23.0, 30.0), v(6.0, 23.0, 30.0)];
        let new = [v(-6.0, 7.0, 2.0), v(-3.0, 7.0, 2.0), v(-3.0, 7.0, 6.0)];
        let mut accepted = AcceptedInstallation {
            anchors: old.to_vec(),
            directions: Vec::new(),
            spans: vec![AcceptedSpan { length_mm: 3.0, points: old[..2].to_vec() }, AcceptedSpan { length_mm: 4.0, points: old[1..].to_vec() }],
            first_axes: Some([Vec3::Y, -Vec3::X]),
        };
        let now = Rigid3::frame(new[0], Vec3::X, Vec3::Z);
        let carried = accepted.seed_at(now).unwrap();
        assert_eq!(carried.points(), new);
        assert_eq!(carried.length_mm(), 7.0);
        assert_eq!(accepted.seed().unwrap().points(), old);
        assert_eq!(accepted.anchors, old);
        accepted.first_axes = None;
        assert_eq!(accepted.seed_at(now).unwrap().points(), old);
    }

    #[test]
    fn the_seed_keeps_its_tangents_when_moved_stations_round_to_one_point() {
        // Near 1e9 mm, 1e-8 mm is below half an f64 spacing. Recover the tangent before
        // translating the two stations, not by differencing the translated points.
        let ends = vec![Vec3::ZERO, v(1e-8, 0.0, 0.0)];
        let accepted = AcceptedInstallation {
            anchors: ends.clone(),
            directions: Vec::new(),
            spans: vec![AcceptedSpan { length_mm: 1e-8, points: ends }],
            first_axes: Some([Vec3::X, Vec3::Y]),
        };
        let origin = v(1e9, 0.0, 0.0);
        let carried = accepted.seed_at(Rigid3::frame(origin, Vec3::X, Vec3::Y)).unwrap();
        assert_eq!(carried.points(), [origin, origin]);
        assert_eq!(carried.length_mm(), 1e-8);
    }

    #[test]
    fn an_oversized_legacy_installation_reads_but_cannot_seed_a_solve() {
        use solidcraft_feature_route::shape::MAX_SEGMENTS;

        let points: Vec<_> = (0..MAX_SEGMENTS + 3).map(|i| v(i as f64, 0.0, 0.0)).collect();
        let saved = serde_json::json!({
            "anchors": [points.first(), points.last()],
            "spans": [{"length_mm": points.len() - 1, "points": points}],
        });
        let installed: AcceptedInstallation = serde_json::from_value(saved).unwrap();
        assert!(installed.seed().is_none());
        assert!(installed.seed_at(Some(Rigid3::IDENTITY)).is_none());
    }

    #[test]
    fn a_body_fingerprints_the_route_as_saved_without_a_bend_target() {
        let mut route: CableRoute = serde_json::from_value(serde_json::json!({
            "id": 1, "name": "Loop", "anchors": [anchor(Vec3::ZERO, None), anchor(Vec3::X, None)],
        }))
        .unwrap();
        let bytes = |r: &CableRoute| serde_json::to_string(&r.body_inputs()).unwrap();
        assert_eq!(bytes(&route), serde_json::to_string(&route).unwrap());
        route.od = Some(0.1);
        route.lengths = Some(vec![1.0]);
        route.accepted = Some(AcceptedInstallation {
            spans: vec![AcceptedSpan { length_mm: 1.0, points: vec![Vec3::ZERO, Vec3::X] }],
            anchors: vec![Vec3::ZERO, Vec3::X],
            directions: Vec::new(),
            first_axes: Some([Vec3::X, Vec3::Y]),
        });
        let mut edited = route.clone();
        edited.min_bend_radius = Some(2.0);
        assert!(route.body_inputs() == edited.body_inputs());
        assert_eq!(bytes(&edited), serde_json::to_string(&route).unwrap());
        edited.accepted.as_mut().unwrap().first_axes = None;
        assert!(route.body_inputs() != edited.body_inputs());
        assert_ne!(bytes(&route), bytes(&edited));
    }

    /// Rolling just the split's part about a branch's chord leaves both points fixed, but
    /// carries the accepted bow to the other side. The branch itself stores only the far end.
    #[test]
    fn a_branch_follows_the_installed_roll_of_its_inherited_start() {
        let mut doc = Document::new("Harness");
        let part = doc.add_component(Some("Split"), 0).unwrap();
        let occurrence = doc.occurrence_of(part).unwrap().id;
        let trunk = doc.allocate_id().unwrap();
        let branch = doc.allocate_id().unwrap();
        let root = |p| RouteAnchor { occurrence: vec![], component: 0, ..anchor(p, None) };
        let split = RouteAnchor { occurrence: vec![occurrence], component: part, ..anchor(Vec3::ZERO, Some(Vec3::Y)) };
        let end = v(100.0, 0.0, 0.0);
        doc.cable_routes = serde_json::from_value(serde_json::json!([
            {"id": trunk, "name": "Trunk", "anchors": [root(-Vec3::Y), split]},
            {"id": branch, "name": "Branch", "from": {"route": trunk, "anchor": 1}, "anchors": [root(end)], "lengths": [110], "od": 3}
        ]))
        .unwrap();
        let feature = doc.add_feature(FeatureKind::CableBody { route: branch, corner_radius: None }, None).unwrap();
        let digest = |doc: &Document| placement_digest(doc, doc.feature(feature).unwrap(), None, &FeatureComponents::new(doc));
        let (cold, placed) = installation_now(&doc, &doc.cable_routes[1]).unwrap();
        assert_eq!(placed, [(Vec3::ZERO, None), (end, None)]);
        doc.cable_routes[1].accepted = Some(AcceptedInstallation {
            spans: vec![AcceptedSpan { length_mm: 110.0, points: cold.points() }],
            anchors: vec![Vec3::ZERO, end],
            directions: Vec::new(),
            first_axes: Some([Vec3::X, Vec3::Y]),
        });
        let pose = digest(&doc);
        let before = doc.cable_routes[1].preview_shape(&doc, None).unwrap().points();
        doc.cable_routes[0].min_bend_radius = Some(12.0);
        doc.cable_routes[1].min_bend_radius = Some(8.0);
        assert_eq!(digest(&doc), pose);

        let roll = Rigid3::frame(Vec3::ZERO, Vec3::X, -Vec3::Y).unwrap();
        doc.occurrences.iter_mut().find(|o| o.id == occurrence).unwrap().transform = rigid_mat(&roll);
        assert_ne!(digest(&doc), pose);
        let route = &doc.cable_routes[1];
        assert_eq!(route.placed_anchors(&doc).unwrap(), placed);
        assert_eq!(route.first_part_frame(&doc, &placed), Some(roll));
        let preview = route.preview_shape(&doc, None).unwrap().points();
        let body = cable_centreline_now(&doc, route, None, 16).unwrap();
        for after in [preview, body] {
            assert_eq!(after.len(), before.len());
            for (p, q) in before.iter().zip(after) {
                assert!((q - v(p.x, -p.y, -p.z)).len() < 1e-6);
            }
        }
    }

    /// Two installations can have identical world points but opposite rolls of the part.
    /// At the same pose they must not share a preview, even with both ends on the turn axis.
    #[test]
    fn a_plain_preview_distinguishes_the_installed_roll_about_the_chord() {
        let a = v(7.0, -4.0, 13.0);
        let b = v(107.0, -4.0, 13.0);
        let placed = [(a, None), (b, None)];
        let frame = Rigid3::frame(a, Vec3::X, Vec3::Y);
        let mut route = CableRoute {
            id: 1,
            name: "Loop".into(),
            anchors: vec![anchor(a, None), anchor(b, None)],
            from: None,
            od: Some(3.0),
            min_bend_radius: None,
            lengths: Some(vec![110.0]),
            section: None,
            support: None,
            accepted: None,
        };
        let cold = route.shown_shape(&route.anchors, &placed, frame, None).unwrap();
        let mut installed = serde_json::json!({
            "anchors": [a, b],
            "spans": [{"length_mm": 110, "points": cold.spans[0].points}],
        });
        route.accepted = Some(serde_json::from_value(installed.clone()).unwrap());
        let legacy = route.shown_shape(&route.anchors, &placed, frame, None).unwrap();
        installed["first_axes"] = serde_json::json!([Vec3::X, -Vec3::Y]);
        route.accepted = Some(serde_json::from_value(installed).unwrap());
        let rolled = route.shown_shape(&route.anchors, &placed, frame, None).unwrap();
        let points = &legacy.spans[0].points;
        assert_eq!(rolled.spans[0].points.len(), points.len());
        for (p, q) in points.iter().zip(&rolled.spans[0].points) {
            let expected = v(p.x, 2.0 * a.y - p.y, 2.0 * a.z - p.z);
            assert!((*q - expected).len() < 1e-6, "{q:?} vs {expected:?}");
        }
    }

    /// The cable a part carries, solved in the part's frame, is the cable before moved with the
    /// part: the key says so for anchors that sit as before in it (and not for one a micron
    /// off, nor another length), and the moved body is the body swept there afresh.
    #[test]
    fn a_cable_whose_anchors_sit_as_before_on_its_part_is_moved_with_it() {
        let local = [(v(0.0, 0.0, 0.0), None), (v(20.0, 0.0, 0.0), Some(v(1.0, 0.5, 0.3))), (v(30.0, 10.0, 0.0), None)];
        let route = CableRoute {
            id: 1,
            name: "Loop".into(),
            anchors: local.iter().map(|&(p, d)| anchor(p, d)).collect(),
            from: None,
            od: Some(3.0),
            min_bend_radius: None,
            lengths: Some(vec![30.0, 20.0]),
            section: None,
            support: None,
            accepted: None,
        };
        let home = Rigid3::IDENTITY;
        let [x, y, _] = cad_geom::frame::frame([0.3, -0.8, 0.5], [0.9, 0.4, 0.1]).unwrap();
        let turn = Rigid3::frame(v(40.0, -7.0, 3.0), Vec3::from(x), Vec3::from(y)).unwrap();
        let placed = |f: Rigid3| local.iter().map(|&(p, d)| (f.point(p), d.map(|d| f.vector(d)))).collect::<Vec<_>>();
        let lengths = [30.0, 20.0];
        let doc = Document::default();
        let body = |f: Rigid3| swept_cable_body(1.5, &solved(&doc, &route, &route.anchors, &placed(f), &lengths, None, Some(f)).unwrap()).unwrap();
        let key = |f: Rigid3, at: &[(Vec3, Option<Vec3>)]| CableKey::of(&route, &route.anchors, 1.5, None, at, f);
        assert!(key(home, &placed(home)).matches(&key(turn, &placed(turn))));
        let probe = kernel::held_kernel::WorkKernel::only(std::sync::Arc::new(solidcraft_kernel_probe::ProbeKernel));
        assert!(!key(home, &placed(home)).matches(&probe.run(|| key(home, &placed(home)))), "another kernel's cable");
        let mut nudged = placed(turn);
        nudged[2].0 += v(0.0, 0.0, 1e-6);
        assert!(!key(home, &placed(home)).matches(&key(turn, &nudged)), "a micron off is another cable");
        let longer = CableRoute { lengths: Some(vec![31.0, 20.0]), ..route.clone() };
        assert!(!key(home, &placed(home)).matches(&CableKey::of(&longer, &longer.anchors, 1.5, None, &placed(turn), turn)));
        let moved = moved(&body(home), home, turn).unwrap();
        let (moved, fresh) = (kernel::measure_mass(&moved).unwrap(), kernel::measure_mass(&body(turn)).unwrap());
        assert!((moved.volume - fresh.volume).abs() < 1e-6 * fresh.volume, "{} vs {}", moved.volume, fresh.volume);
        assert!((moved.centroid - fresh.centroid).len() < 1e-6, "{:?} vs {:?}", moved.centroid, fresh.centroid);
    }
}
