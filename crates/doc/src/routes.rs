//! Saved cable routes: ordered anchors on parts, kept as the parts see them, with the bends
//! the cable may round past. The engine resolves them against the assembly's placements and
//! checks them along a motion; this crate holds only what a design saves.

use cad_values::Vec3;
use serde::{Deserialize, Serialize};
pub use solidcraft_feature_route::shape::lengths_for_cut;
use solidcraft_feature_route::shape::{MAX_SEGMENTS, Rigid3, Shape, SpanShape, moved_shape};
use solidcraft_geom::Vec3Geom as _;
use std::borrow::Cow;

use crate::Document;

/// One anchor of a saved cable route: a point on a part, in that part's own frame.
///
/// The anchor keeps the exact placement it sits on — the occurrence path, one instance of
/// each, so two placed copies of one subassembly never stand for each other — and the
/// component that path's leaf is expected to place. A part deleted, suppressed, reparented
/// or replaced leaves the anchor broken, named by its index, until it is re-attached; the
/// route is never silently shortened or re-bound to another copy.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RouteAnchor {
    /// The occurrence path the point sits on, root to leaf, one instance of each. Empty: a
    /// point of the root itself.
    pub occurrence: Vec<u64>,
    /// The component the path's leaf is expected to place. A relink or a replacement that
    /// changes it breaks the anchor rather than moving the point.
    pub component: u64,
    /// The point in that component's own frame, in mm.
    pub point: Vec3,
    /// The bend radius this anchor's corner allows, in mm. A saved rounded corner needs its
    /// own radius: a route's minimum bend radius is a check, not a corner rounding.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radius: Option<f64>,
    /// Whether the cable may round past this corner at its radius, instead of passing
    /// through it. Only a corner between two anchors can be true; the ends never are.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub round: bool,
    /// The direction the cable must have at this anchor, travelling from the route's first
    /// anchor towards its last (a clip's or gland's axis), in the component's own frame: it
    /// turns with the part. Unit length. `None`: the cable takes whatever direction bends it
    /// least. Read only where the route holds lengths.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direction: Option<Vec3>,
    /// Whether the cable slides through this anchor (a ring or guide), so length can move
    /// between the spans on either side, instead of being tied there. Only a corner between two
    /// spans can slide. Read only where the route holds lengths.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub slides: bool,
    /// A flat cable's face normal at this anchor, in the component's own frame: it turns with
    /// the part. Unit length. Read only on a route with a ribbon [`RouteSection`]
    /// (`format/pending/route-ribbon-section.rs`). `None`: the ribbon's face is held elsewhere.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub normal: Option<Vec3>,
    /// The linked sources the anchor was made against: for every link that keeps a
    /// component the occurrence path places, the link's component and the source
    /// fingerprint as the document last read it. A link gone, a fingerprint changed, or a
    /// link that did not keep the path then and does now breaks the anchor — the part under
    /// the point has been re-sourced, and re-attaching it accepts the new source.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<RouteSource>,
}

/// One linked source an anchor was made against. This guards a component frame, not a
/// particular face on one of its bodies.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouteSource {
    /// The component the link belongs to (the linked subassembly, not the parts inside it).
    pub link: u64,
    /// The source fingerprint the link last read (`DesignLink::file_sha256`).
    pub fingerprint: Option<String>,
    /// A configured link can change what it reads without changing the source file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub configuration: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub configuration_identity: Option<u64>,
    /// A native file saved without its own linked bodies may read a changed dependency even
    /// when its authored file did not change. Pin the exact imported payload as well. The
    /// native import's digest is cached, and the payload does not move with the host's joints.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub records_sha256: Option<String>,
    /// The linked source is a STEP file linked directly, whose payload the Import feature
    /// keeps as its text: the source file is the payload, so the fingerprint above pins both
    /// and no separate payload digest exists. False for every other source, whose exact
    /// payload `records_sha256` must pin.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub payload_is_file: bool,
}

impl RouteSource {
    /// The identity can be checked without relying on an unknown source or payload: the
    /// fingerprint plus the pinned payload, or — for a directly linked STEP file — the
    /// fingerprint alone, because the file is the payload.
    pub fn is_known(&self) -> bool {
        self.fingerprint.as_ref().is_some_and(|f| !f.is_empty()) && (self.records_sha256.is_some() || self.payload_is_file)
    }
}

/// Where a branch route starts on its parent route (`format/pending/route-branches.rs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RouteBranch {
    /// The parent route's id ([`CableRoute::id`]).
    pub route: u64,
    /// The anchor index on the parent route where this branch starts (0 first, in the parent's
    /// effective anchor list).
    pub anchor: usize,
}

/// How a route's inherited start anchor resolves from [`CableRoute::from`].
#[derive(Clone, Debug, PartialEq)]
pub enum BranchStart {
    /// Standalone route (no parent).
    None,
    /// Resolved to the parent's anchor, with corner/span flags cleared so it acts as the
    /// branch's start end.
    Anchor(RouteAnchor),
    /// The parent route is missing, forms a cycle, or has no anchor at the requested index.
    Broken,
}

/// A saved cable route: an ordered list of anchors on parts, with the bends the cable may
/// round past. `route.check` walks it along a motion and reports what the motion asks of it;
/// the viewport draws its centreline at the pose the world shows.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CableRoute {
    pub id: u64,
    pub name: String,
    pub anchors: Vec<RouteAnchor>,
    /// The parent route and anchor this branch starts from (`format/pending/route-branches.rs`).
    /// `None`: a standalone route (or trunk). When `Some`, anchor 0 of this route follows that
    /// parent anchor whenever the parent or assembly moves, and `anchors` lists the branch's own
    /// anchors after the split.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<RouteBranch>,
    /// The cable's outside diameter, in mm. `None`: not given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub od: Option<f64>,
    /// The minimum bend radius to check, in mm. It changes neither the route's corners nor
    /// the shape solved from its lengths. `None`: no saved target.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_bend_radius: Option<f64>,
    /// The cable's length on each span, in mm, one a span in order: what a cable cut to length
    /// and tied at the anchors holds as the parts move (across a sliding anchor, only the sum
    /// of its two spans is held). `None`: the route is a path, not a cable of a set length, and
    /// no shape is solved for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lengths: Option<Vec<f64>>,
    /// The cable's cross-section when it is not round: a flat cable's width and thickness
    /// (`format/pending/route-ribbon-section.rs`). `None`: a round cable of [`Self::od`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section: Option<RouteSection>,
    /// The installation the user accepted (`route.accept`): the cable's solved shape where the
    /// parts were placed when it was accepted (`format/v86/route-accepted-shape.rs`), kept
    /// so a later solve follows the cable the user installed instead of starting cold — a fold
    /// with two mirror shapes comes up on whichever side the solver lands. `None`: none was
    /// accepted, or the route was edited past it (its anchors or lengths changed).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accepted: Option<AcceptedInstallation>,
    /// The rounded-edge support the cable was installed against (`route.create`'s `guide`,
    /// the parameters `route.check` reads), kept so solving, accepting and the Cable body
    /// keep the cable around the corner as the parts move — pushed, never pulled. `None`:
    /// the cable is solved free of supports.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub support: Option<RouteSupport>,
}

impl CableRoute {
    /// Compare and fingerprint the same inputs without copying installed centrelines. Keep
    /// the field order and omissions of a route with no bend target for existing model caches.
    pub(crate) fn body_inputs(&self) -> impl PartialEq + Serialize + '_ {
        #[derive(PartialEq, Serialize)]
        struct Inputs<'a> {
            id: &'a u64,
            name: &'a str,
            anchors: &'a [RouteAnchor],
            #[serde(skip_serializing_if = "Option::is_none")]
            from: &'a Option<RouteBranch>,
            #[serde(skip_serializing_if = "Option::is_none")]
            od: &'a Option<f64>,
            #[serde(skip_serializing_if = "Option::is_none")]
            lengths: &'a Option<Vec<f64>>,
            #[serde(skip_serializing_if = "Option::is_none")]
            section: &'a Option<RouteSection>,
            #[serde(skip_serializing_if = "Option::is_none")]
            accepted: &'a Option<AcceptedInstallation>,
            #[serde(skip_serializing_if = "Option::is_none")]
            support: &'a Option<RouteSupport>,
        }
        let Self { id, name, anchors, from, od, min_bend_radius: _, lengths, section, accepted, support } = self;
        Inputs { id, name, anchors, from, od, lengths, section, accepted, support }
    }
}

/// A saved route's rounded-edge support: the guide its cable was installed against. The
/// parameters are kept as the part they sit on sees them — the exact instance path, the
/// component it expects at the leaf, the point and directions in that component's own
/// frame, and the linked sources the support was made against — so a part deleted,
/// suppressed, reparented or replaced leaves the support broken and named, and the cable is
/// never silently bent by a stale corner.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RouteSupport {
    pub occurrence: Vec<u64>,
    pub component: u64,
    /// The edge's point before rounding, in the occurrence's own frame.
    pub point: Vec3,
    /// Across the edge from the support towards the far side, in the occurrence's own frame.
    pub along: Vec3,
    /// Out of the support face, in the occurrence's own frame.
    pub normal: Vec3,
    /// The corner's rounding, in mm.
    pub radius: f64,
    pub sources: Vec<RouteSource>,
}

/// A cable's cross-section that is not round.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RouteSection {
    /// A flat cable (a ribbon, such as a flat flexible cable): `width` across its face and
    /// `thickness` through it, in mm. It bends over its face; a bend in its own plane
    /// (edgewise) is what `route.check` flags, and it twists between the anchors that hold its
    /// face ([`RouteAnchor::normal`]).
    Ribbon { width: f64, thickness: f64 },
}

/// The installation a route's user accepted, as it stood where it was accepted.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "InstallationRecord")]
pub struct AcceptedInstallation {
    /// Each span's centreline, in world mm at the accepted pose: its length and its points,
    /// one a segment end.
    pub spans: Vec<AcceptedSpan>,
    /// Each anchor's world point at the accepted pose, in route order: the record of where the
    /// parts were placed when the user accepted the installation.
    pub anchors: Vec<Vec3>,
    /// Each anchor's world direction there, where it had one: the record of how the cable left
    /// and arrived.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub directions: Vec<Option<Vec3>>,
    /// The first anchor's part's world x and y axes at acceptance. Its origin is the first
    /// saved anchor. Older installations have no axes and keep their world-space seed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_axes: Option<[Vec3; 2]>,
}

#[derive(Deserialize)]
struct InstallationRecord {
    spans: Vec<AcceptedSpan>,
    anchors: Vec<Vec3>,
    #[serde(default)]
    directions: Vec<Option<Vec3>>,
    first_axes: Option<[Vec3; 2]>,
}

impl TryFrom<InstallationRecord> for AcceptedInstallation {
    type Error = &'static str;

    fn try_from(record: InstallationRecord) -> Result<Self, Self::Error> {
        let InstallationRecord { spans, anchors, directions, first_axes } = record;
        let saved = Self { spans, anchors, directions, first_axes };
        if first_axes.is_some() && saved.first_frame().is_none() {
            return Err("the cable installation needs a first anchor and two perpendicular unit axes");
        }
        Ok(saved)
    }
}

/// One span of an accepted installation's centreline.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AcceptedSpan {
    /// The span's length, in mm.
    pub length_mm: f64,
    /// The span's points, one a segment end, in world mm at the accepted pose.
    pub points: Vec<Vec3>,
}

impl AcceptedInstallation {
    /// Bound the work before copying any stations. A solve can add one rounding segment
    /// and one extra endpoint per span to the route's segment budget.
    pub(crate) fn fits_seed_budget(&self) -> bool {
        let count = self.spans.len();
        count <= MAX_SEGMENTS && self.spans.iter().fold(0usize, |n, s| n.saturating_add(s.points.len())) <= MAX_SEGMENTS + 2 * count
    }

    pub(crate) fn first_frame(&self) -> Option<Rigid3> {
        let [x, y] = self.first_axes?;
        Rigid3::frame(*self.anchors.first()?, x, y)
    }

    /// The original world shape, including for measuring displacement from the installation.
    /// `None` for a broken centreline: the caller solves cold and says so. Consecutive
    /// points may coincide only on a zero-length span, where they must all coincide.
    pub fn seed(&self) -> Option<Shape> {
        if !self.fits_seed_budget() {
            return None;
        }
        let spans = self.spans.iter().map(|span| SpanShape::from_points(span.length_mm, span.points.clone())).collect::<Option<Vec<_>>>()?;
        Some(Shape { spans, energy: 0.0, iterations: 0, taut: false })
    }

    /// Carry the seed and its tangents with the first anchor's part before solving for
    /// relative movement. Keep the original points when either frame is unknown or unchanged.
    pub fn seed_at(&self, frame: Option<Rigid3>) -> Option<Shape> {
        let seed = self.seed()?;
        match (self.first_frame(), frame) {
            (Some(then), Some(now)) if then != now => Some(moved_shape(&seed, &then.inverse().then(&now))),
            _ => Some(seed),
        }
    }
}

/// How near two anchor points on one part must be, in mm, to be one place: an anchor read back
/// from `route.list` in world coordinates and given again rounds far less than this.
const SAME_ANCHOR: f64 = 1e-6;

/// Where the anchor a branch starts from stands once its parent's effective anchors change from
/// `old` to `new`, so an anchor added, taken out or reordered before it does not move the branch
/// to another place. `inherited` says whether anchor 0 came from the parent's own parent, before
/// and after.
///
/// While the parent's own anchors are the same as before, a branch on one of them keeps it, moved
/// by one where an inherited start was added or taken away, whatever place that start is at.
///
/// Otherwise the branch stays with its place. Where no anchor is there any more, but the parent has as many
/// anchors as before and the one now at `split` is new, the split point itself was moved and the
/// branch goes with it. Where the parent passes the split's place more often or less often than
/// before, only an edit past the split leaves it known: an anchor added or taken out up to it
/// could be any one of the passes. `None`: the split was taken out, or could be one of several
/// anchors.
pub fn moved_split(old: &[RouteAnchor], new: &[RouteAnchor], inherited: (bool, bool), split: usize) -> Option<usize> {
    if split == 0 && inherited == (true, true) {
        return Some(0);
    }
    let same = |a: &RouteAnchor, b: &RouteAnchor| a.occurrence == b.occurrence && a.component == b.component && a.point.dist(b.point) <= SAME_ANCHOR;
    let start = old.get(split)?;
    let (own_before, own_after) = (old.get(usize::from(inherited.0)..)?, new.get(usize::from(inherited.1)..)?);
    if let Some(own) = split.checked_sub(usize::from(inherited.0))
        && own_before.len() == own_after.len()
        && own_before.iter().zip(own_after).all(|(a, b)| same(a, b))
    {
        return Some(own + usize::from(inherited.1));
    }
    let places = |anchors: &[RouteAnchor]| -> Vec<usize> { (0..anchors.len()).filter(|&i| anchors.get(i).is_some_and(|a| same(a, start))).collect() };
    let (before, after) = (places(old), places(new));
    if after.is_empty() {
        let moved = new.get(split).is_some_and(|a| !old.iter().any(|o| same(o, a)));
        return (moved && old.len() == new.len() && inherited.0 == inherited.1).then_some(split);
    }
    // A route may pass one place more than once: the split is the same pass of it as before.
    if before.len() == after.len() {
        return after.get(before.iter().position(|&i| i == split)?).copied();
    }
    let kept = old.iter().zip(new).take(split + 1).filter(|(a, b)| same(a, b)).count();
    (kept == split + 1).then_some(split)
}

impl Document {
    /// The linked sources an occurrence path is made against: for every link that keeps a
    /// component the path places — a linked component itself, or a part inside one — the
    /// link's component and the source fingerprint as this document last read it. An anchor
    /// made against these breaks when the document's set differs: a link gone, a source
    /// re-read, or a link that kept none of the path then and keeps some of it now.
    pub fn route_sources(&self, path: &[u64]) -> Vec<RouteSource> {
        let mut out: Vec<RouteSource> = Vec::new();
        for &occurrence in path {
            let Some(component) = self.occurrences.iter().find(|o| o.id == occurrence).map(|o| o.component) else {
                continue; // A path that no longer resolves is the anchor's own break.
            };
            // The path may place the linked component itself, whose own link keeps it (its
            // tree lists only the parts inside it), or a part a link keeps.
            let link = if self.links.contains_key(&component) {
                component
            } else {
                let Some(link) = self.link_keeping_component(component) else { continue };
                link
            };
            if out.iter().any(|source| source.link == link) {
                continue;
            }
            let Some(source) = self.links.get(&link) else { continue };
            // The exact payload the link last read: the native import's records, or — for a
            // directly linked STEP file, which the Import feature keeps as its text — the
            // source file itself, which the fingerprint already pins.
            let (records_sha256, payload_is_file) = self.feature(source.feature).map_or((None, false), |feature| match &feature.kind {
                crate::FeatureKind::Import { records: Some(records), .. } => {
                    (solidcraft_kernel::records_digest(records).ok().map(|digest| digest.sha256.clone()), false)
                }
                crate::FeatureKind::Import { records: None, step, .. } if !step.is_empty() && source.step_names.is_some() => (None, true),
                _ => (None, false),
            });
            out.push(RouteSource {
                link,
                fingerprint: source.file_sha256.clone(),
                configuration: source.configuration,
                configuration_identity: source.configuration_identity,
                records_sha256,
                payload_is_file,
            });
        }
        out
    }

    /// The saved route with id `id`, if present.
    pub fn cable_route(&self, id: u64) -> Option<&CableRoute> {
        self.cable_routes.iter().find(|r| r.id == id)
    }

    /// Direct child routes that branch off route `id`.
    pub fn route_branch_children(&self, id: u64) -> Vec<&CableRoute> {
        self.cable_routes.iter().filter(|r| r.from.is_some_and(|b| b.route == id)).collect()
    }

    /// Whether making route `route_id` branch from `parent_id` would branch from itself or form a
    /// cycle in the branch graph.
    pub fn route_branch_creates_cycle(&self, route_id: u64, parent_id: u64) -> bool {
        if parent_id == route_id {
            return true;
        }
        let mut seen = std::collections::BTreeSet::new();
        let mut cur = parent_id;
        while seen.insert(cur) {
            if cur == route_id {
                return true;
            }
            let Some(next) = self.cable_route(cur).and_then(|r| r.from.map(|b| b.route)) else {
                return false;
            };
            cur = next;
        }
        true
    }

    /// How many effective anchors `route` has, including its inherited start anchor when it
    /// branches from a parent route.
    pub fn route_effective_anchor_count(&self, route: &CableRoute) -> usize {
        route.anchors.len().saturating_add(usize::from(route.from.is_some()))
    }

    /// Resolve `branch` to its canonical `(route_id, anchor_index)` where the anchor actually
    /// lives (walking past any parent whose own anchor 0 is inherited from an earlier route).
    /// `None` if a parent is missing, forms a cycle, or the anchor index is out of range.
    pub fn route_resolved_split(&self, mut branch: RouteBranch) -> Option<(u64, usize)> {
        let mut seen = std::collections::BTreeSet::new();
        loop {
            if !seen.insert(branch.route) {
                return None;
            }
            let parent = self.cable_route(branch.route)?;
            match parent.from {
                Some(up) if branch.anchor == 0 => branch = up,
                Some(_) => {
                    let own_index = branch.anchor.checked_sub(1)?;
                    parent.anchors.get(own_index)?;
                    return Some((parent.id, branch.anchor));
                }
                None => {
                    parent.anchors.get(branch.anchor)?;
                    return Some((parent.id, branch.anchor));
                }
            }
        }
    }

    /// The anchor `branch` starts from as its owning route keeps it, corner and span flags
    /// included (a split past a rounded or sliding corner is not at a fixed length along the
    /// parent). `None` where [`Self::route_resolved_split`] is.
    pub fn route_split_anchor(&self, branch: RouteBranch) -> Option<&RouteAnchor> {
        let (id, index) = self.route_resolved_split(branch)?;
        let owner = self.cable_route(id)?;
        owner.anchors.get(index.checked_sub(usize::from(owner.from.is_some()))?)
    }

    /// Resolve a prospective [`RouteBranch`] to the parent anchor it inherits, with corner/span
    /// flags cleared so it acts as a branch's start end: it keeps the parent anchor's part, point
    /// and linked sources. `None` if a parent is missing, forms a cycle, or the anchor index is
    /// out of range.
    pub fn route_branch_anchor(&self, branch: RouteBranch) -> Option<RouteAnchor> {
        let anchor = self.route_split_anchor(branch)?;
        Some(RouteAnchor { radius: None, round: false, direction: None, slides: false, normal: None, ..anchor.clone() })
    }

    /// Where each branch that starts from `route` stands once the route's effective anchors are
    /// `new`, the first of them inherited where `inherited` ([`moved_split`]).
    pub fn route_moved_splits(&self, route: &CableRoute, new: &[RouteAnchor], inherited: bool) -> Vec<(&CableRoute, Option<usize>)> {
        let children = self.route_branch_children(route.id);
        if children.is_empty() {
            return Vec::new();
        }
        let old = self.route_effective_anchors(route).unwrap_or_else(|| {
            // An inherited start that cannot be read is no place, but the anchors after it are.
            let unread = route.anchors.first().map(|a| RouteAnchor { point: Vec3::new(f64::NAN, f64::NAN, f64::NAN), ..a.clone() });
            unread.into_iter().chain(route.anchors.iter().cloned()).collect()
        });
        let inherited = (route.from.is_some(), inherited);
        children.into_iter().map(|child| (child, child.from.and_then(|b| moved_split(&old, new, inherited, b.anchor)))).collect()
    }

    /// Resolve the inherited start anchor of `route` from its `from` parent chain.
    pub fn route_start_anchor(&self, route: &CableRoute) -> BranchStart {
        let Some(branch) = route.from else {
            return BranchStart::None;
        };
        if self.route_branch_creates_cycle(route.id, branch.route) {
            return BranchStart::Broken;
        }
        match self.route_branch_anchor(branch) {
            Some(anchor) => BranchStart::Anchor(anchor),
            None => BranchStart::Broken,
        }
    }

    /// The full ordered anchors of `route`: its inherited start anchor (when it is a branch)
    /// followed by its own anchors. `None` when `route.from` is broken.
    pub fn route_effective_anchors(&self, route: &CableRoute) -> Option<Vec<RouteAnchor>> {
        self.route_body_anchors(route).map(Cow::into_owned)
    }

    /// The effective anchors for placement and evaluation. A standalone route already stores
    /// them in order, so a pose change need not copy all its paths and linked sources.
    pub(crate) fn route_body_anchors<'a>(&self, route: &'a CableRoute) -> Option<Cow<'a, [RouteAnchor]>> {
        match self.route_start_anchor(route) {
            BranchStart::None => Some(Cow::Borrowed(&route.anchors)),
            BranchStart::Anchor(start) => {
                let mut out = Vec::with_capacity(route.anchors.len() + 1);
                out.push(start);
                out.extend(route.anchors.iter().cloned());
                Some(Cow::Owned(out))
            }
            BranchStart::Broken => None,
        }
    }

    /// Ancestor chain of `route`, closest parent first: `[(parent_id, split_anchor), ...]`,
    /// cycle-safe. Empty for standalone routes.
    pub fn route_ancestors(&self, route: &CableRoute) -> Vec<(u64, usize)> {
        let mut out = Vec::new();
        if route.from.is_none() {
            return out;
        }
        let mut seen = std::collections::BTreeSet::new();
        seen.insert(route.id);
        let mut next = route.from;
        while let Some(branch) = next {
            if !seen.insert(branch.route) {
                break;
            }
            out.push((branch.route, branch.anchor));
            next = self.cable_route(branch.route).and_then(|r| r.from);
        }
        out
    }

    /// Every descendant route id branching directly or indirectly off `id`, in breadth-first
    /// document order, cycle-safe.
    pub fn route_descendants(&self, id: u64) -> Vec<u64> {
        let mut out = Vec::new();
        let mut seen = std::collections::BTreeSet::new();
        seen.insert(id);
        let mut queue = std::collections::VecDeque::new();
        queue.push_back(id);
        while let Some(parent) = queue.pop_front() {
            for child in self.route_branch_children(parent) {
                if seen.insert(child.id) {
                    out.push(child.id);
                    queue.push_back(child.id);
                }
            }
        }
        out
    }

    /// Whether a Cable feature ([`crate::FeatureKind::CableBody`]) of this design follows a route
    /// (or any ancestor route it branches from) that differs in `other` (changed, added or gone).
    /// A change to the bend check alone cannot move a part or change a cable body.
    pub fn cable_body_reads_changed_route(&self, other: &Document) -> bool {
        fn chain(doc: &Document, id: u64) -> impl Iterator<Item = &CableRoute> {
            let route = doc.cable_route(id);
            let ancestors = route.map(|r| doc.route_ancestors(r)).unwrap_or_default();
            route.into_iter().chain(ancestors.into_iter().filter_map(move |(id, _)| doc.cable_route(id)))
        }
        self.features.iter().chain(&other.features).any(|f| match f.kind {
            crate::FeatureKind::CableBody { route: id, .. } => {
                chain(self, id).map(CableRoute::body_inputs).ne(chain(other, id).map(CableRoute::body_inputs))
            }
            _ => false,
        })
    }

    /// Whether `self` and `other` differ only in the saved cable routes and the shared id
    /// counter: a route-only edit, or a net-zero one (a route created and deleted again
    /// leaves the routes as they were and only the counter moved). Motion playback keeps
    /// its pre-study baseline across such an edit (with the edit carried in); any other
    /// difference still discards it.
    pub fn differs_only_in_routes(&self, other: &Document) -> bool {
        if self.cable_routes == other.cable_routes && self.next_id == other.next_id {
            return false; // Nothing differs: the pointer check in the caller covers this.
        }
        if self.cable_body_reads_changed_route(other) {
            return false; // A cable's body is built from the route: the model changes with it.
        }
        let mut normalized = other.clone();
        normalized.cable_routes.clone_from(&self.cable_routes);
        normalized.next_id = self.next_id;
        normalized == *self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pt(x: f64, y: f64) -> RouteAnchor {
        RouteAnchor {
            occurrence: vec![],
            component: 0,
            point: Vec3::new(x, y, 0.0),
            radius: None,
            round: false,
            direction: None,
            slides: false,
            normal: None,
            sources: Vec::new(),
        }
    }

    fn route(id: u64, name: &str, from: Option<RouteBranch>, anchors: Vec<RouteAnchor>) -> CableRoute {
        CableRoute {
            id,
            name: name.into(),
            anchors,
            from,
            od: Some(4.0),
            min_bend_radius: None,
            lengths: None,
            section: None,
            support: None,
            accepted: None,
        }
    }

    #[test]
    fn branch_resolution_follows_parent_strips_corner_flags_and_detects_cycles() {
        let mut doc = Document::new("Harness");
        let mut split = pt(120.0, 0.0);
        split.round = true;
        split.radius = Some(10.0);
        split.slides = true;
        split.direction = Some(Vec3::X);
        doc.cable_routes.push(route(1, "Trunk", None, vec![pt(0.0, 0.0), split, pt(200.0, 0.0)]));
        doc.cable_routes.push(route(2, "BranchA", Some(RouteBranch { route: 1, anchor: 1 }), vec![pt(120.0, 60.0)]));
        doc.cable_routes.push(route(3, "SubBranch", Some(RouteBranch { route: 2, anchor: 1 }), vec![pt(160.0, 60.0)]));
        doc.cable_routes.push(route(4, "AtZero", Some(RouteBranch { route: 2, anchor: 0 }), vec![pt(120.0, -40.0)]));

        let b_a = doc.cable_route(2).unwrap();
        let eff_a = doc.route_effective_anchors(b_a).unwrap();
        assert_eq!(eff_a.len(), 2);
        assert_eq!(eff_a[0].point, Vec3::new(120.0, 0.0, 0.0));
        assert!(doc.route_split_anchor(b_a.from.unwrap()).is_some_and(|a| a.round && a.slides), "the split as the trunk keeps it");
        assert!(!eff_a[0].round && !eff_a[0].slides && eff_a[0].radius.is_none() && eff_a[0].direction.is_none());
        assert_eq!(eff_a[1].point, Vec3::new(120.0, 60.0, 0.0));

        let sub = doc.cable_route(3).unwrap();
        let eff_sub = doc.route_effective_anchors(sub).unwrap();
        assert_eq!(eff_sub.len(), 2);
        assert_eq!(eff_sub[0].point, Vec3::new(120.0, 60.0, 0.0));
        assert_eq!(doc.route_ancestors(sub), vec![(2, 1), (1, 1)]);

        // A branch from anchor 0 of a branch resolves to the canonical trunk split.
        assert_eq!(doc.route_resolved_split(RouteBranch { route: 2, anchor: 0 }), Some((1, 1)));
        let at_zero = doc.cable_route(4).unwrap();
        assert_eq!(doc.route_effective_anchors(at_zero).unwrap()[0].point, Vec3::new(120.0, 0.0, 0.0));

        // Cycle checks: self, direct descendant, indirect descendant.
        assert!(doc.route_branch_creates_cycle(1, 1));
        assert!(doc.route_branch_creates_cycle(1, 2));
        assert!(doc.route_branch_creates_cycle(1, 3));
        assert!(!doc.route_branch_creates_cycle(3, 1));
        assert_eq!(doc.route_descendants(1), vec![2, 3, 4]);

        // Standalone route omits `from` from JSON completely.
        let trunk_json = serde_json::to_value(doc.cable_route(1).unwrap()).unwrap();
        assert!(trunk_json.get("from").is_none(), "{trunk_json}");
        let branch_json = serde_json::to_value(b_a).unwrap();
        assert_eq!(branch_json["from"], serde_json::json!({"route": 1, "anchor": 1}));
        assert_eq!(serde_json::to_string(&b_a.body_inputs()).unwrap(), serde_json::to_string(b_a).unwrap());
    }

    #[test]
    fn cable_body_reads_changed_route_detects_ancestor_edits() {
        let mut doc = Document::new("Harness");
        doc.cable_routes.push(route(1, "Trunk", None, vec![pt(0.0, 0.0), pt(120.0, 0.0)]));
        doc.cable_routes.push(route(2, "Branch", Some(RouteBranch { route: 1, anchor: 1 }), vec![pt(120.0, 60.0)]));
        doc.add_feature(crate::FeatureKind::CableBody { route: 2, corner_radius: None }, Some("BranchBody")).unwrap();
        let mut edited = doc.clone();
        edited.cable_routes[0].anchors[1].point = Vec3::new(140.0, 0.0, 0.0);
        assert!(doc.cable_body_reads_changed_route(&edited));
        assert!(!doc.differs_only_in_routes(&edited));

        let mut checks = doc.clone();
        checks.cable_routes[0].min_bend_radius = Some(12.0);
        checks.cable_routes[1].min_bend_radius = Some(8.0);
        assert!(doc.differs_only_in_routes(&checks));
        checks.cable_routes[1].from.as_mut().unwrap().anchor = 0;
        assert!(doc.cable_body_reads_changed_route(&checks));
    }

    /// A branch stays with the place it starts from through each kind of parent edit, moves with
    /// a split point that was moved, and is not guessed at where the split was taken out.
    #[test]
    fn a_split_stays_with_its_place_when_the_parent_anchors_change() {
        let (a, b, c, d) = (pt(0.0, 0.0), pt(50.0, 0.0), pt(100.0, 0.0), pt(75.0, 9.0));
        let on = |list: &[&RouteAnchor]| list.iter().map(|&x| x.clone()).collect::<Vec<_>>();
        let old = on(&[&a, &b, &c]);
        let own = (false, false);
        assert_eq!(moved_split(&old, &on(&[&a, &d, &b, &c]), own, 1), Some(2), "one added before it");
        assert_eq!(moved_split(&old, &on(&[&b, &c]), own, 1), Some(0), "the one before it taken out");
        assert_eq!(moved_split(&old, &on(&[&c, &b, &a]), own, 2), Some(0), "reversed");
        assert_eq!(moved_split(&old, &on(&[&a, &d, &c]), own, 1), Some(1), "the split itself moved");
        assert_eq!(moved_split(&old, &on(&[&a, &c]), own, 1), None, "taken out");
        assert_eq!(moved_split(&old, &on(&[&a, &c, &d]), own, 1), None, "taken out, and another added at the end");
        // The parent attached to a parent of its own, and detached again.
        assert_eq!(moved_split(&old, &on(&[&d, &a, &b, &c]), (false, true), 1), Some(2));
        assert_eq!(moved_split(&on(&[&d, &a, &b]), &on(&[&a, &b]), (true, false), 2), Some(1));
        assert_eq!(moved_split(&on(&[&d, &a]), &on(&[&c, &a]), (true, true), 0), Some(0), "the inherited start, wherever it is");
        // A loop through one place twice: the same pass of it.
        assert_eq!(moved_split(&on(&[&a, &b, &a]), &on(&[&a, &d, &b, &a]), own, 2), Some(3));
        assert_eq!(moved_split(&old, &on(&[&b, &a, &b]), own, 1), None, "two could be it");
        let (e, loops) = (pt(20.0, 40.0), on(&[&a, &b, &c, &d, &a]));
        let old_loops = [loops, on(&[&e])].concat();
        assert_eq!(moved_split(&old_loops, &on(&[&a, &b, &a, &c, &a, &d, &a, &e]), own, 4), None, "another pass is at its index");
        assert_eq!(moved_split(&old_loops, &on(&[&b, &c, &d, &a, &e]), own, 4), None, "either pass could be the one left");
        // Passes that come or go after the split leave it known.
        assert_eq!(moved_split(&on(&[&a, &b]), &on(&[&a, &b, &a]), own, 0), Some(0));
        assert_eq!(moved_split(&on(&[&a, &b, &a]), &on(&[&a, &b]), own, 0), Some(0));
        // The same numbers on another part are another place.
        let other = RouteAnchor { occurrence: vec![7], component: 2, ..b.clone() };
        assert_eq!(moved_split(&old, &on(&[&a, &c, &other]), own, 1), None);
        assert_eq!(moved_split(&old, &old, own, 9), None);
    }

    /// Only the inherited start changes, to or from the very place the branch is at: the branch
    /// keeps its anchor. That start itself, or an own anchor among edited ones, is not guessed at.
    #[test]
    fn a_split_on_an_own_anchor_is_kept_when_only_the_inherited_start_changes() {
        let (a, b, c, d) = (pt(0.0, 0.0), pt(50.0, 0.0), pt(100.0, 0.0), pt(75.0, 9.0));
        let on = |list: &[&RouteAnchor]| list.iter().map(|&x| x.clone()).collect::<Vec<_>>();
        let (abc, cbc, bc) = (on(&[&a, &b, &c]), on(&[&c, &b, &c]), on(&[&b, &c]));
        assert_eq!(moved_split(&abc, &cbc, (true, true), 2), Some(2), "a new start at the split's place");
        assert_eq!(moved_split(&cbc, &abc, (true, true), 2), Some(2), "and back");
        assert_eq!(moved_split(&bc, &cbc, (false, true), 1), Some(2), "a start added");
        assert_eq!(moved_split(&cbc, &bc, (true, false), 2), Some(1), "the start taken away");
        assert_eq!(moved_split(&abc, &bc, (true, false), 0), None, "the split was the start taken away");
        assert_eq!(moved_split(&abc, &on(&[&c, &d, &c]), (true, true), 2), None, "own anchors changed: two could be it");
    }
}
