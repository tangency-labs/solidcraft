use super::refusal::{Refusal, size_word};
use super::*;
use crate::blend_corner::OnRecord;

/// The most edges or corners one blend takes.
const MAX_POINTS: usize = crate::blend::MAX_BLEND_EDGES;

/// How far a pick may lie from its edge.
pub(super) fn pick_tolerance(body: &Body) -> f64 {
    body.size() * 0.05 + 1e-3
}

fn v3(p: scx_num::vector3d::Point3) -> Vec3 {
    Vec3::new(p.x, p.y, p.z)
}

fn dist(a: Vec3, b: Vec3) -> f64 {
    let d = a - b;
    (d.x * d.x + d.y * d.y + d.z * d.z).sqrt()
}

pub(super) struct Picked {
    /// Each pick's edge in the body's edge order.
    pub(super) edges: Vec<usize>,
    /// Each pick's scx edge.
    pub(super) ids: Vec<EdgeId>,
    /// A point halfway along each, on its curve.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) points: Vec<[f64; 3]>,
}

/// The edges `picks` select (`scx_bodyq::pick_by_points`): the nearest within the pick
/// tolerance, the first of two as near, and a pick as near to a smooth join (a seam, or faces
/// meeting tangentially, never a line Split Face made) as to a sharp edge takes the sharp edge.
pub(super) fn resolve(body: &Body, picks: &[Vec3]) -> Result<Picked> {
    if picks.iter().any(|p| !p.is_finite()) {
        return Err(KernelError::Invalid("edge picks must be finite points".into()));
    }
    let held = body.scx_held()?;
    let brep = held.brep();
    let points: Vec<scx_num::vector3d::Point3> = picks.iter().map(|p| scx_num::vector3d::Point3::new(p.x, p.y, p.z)).collect();
    // The body's own Split Face lines (scx does not record them): an edge along one is an
    // authored split, which the pick never passes over as a smooth join (as heal and offset
    // read them).
    let keep = body.split_keep();
    let splits: Vec<EdgeId> = if keep.is_empty() {
        Vec::new()
    } else {
        brep.edges().map(|e| e.id()).filter(|&e| crate::heal::on_split_line(&crate::heal::edge_points(brep, e), keep)).collect()
    };
    let rule = scx_bodyq::PickRule { tie: scx_bodyq::Tie::First, smooth: Some(crate::smooth_edges::ANGLE), splits: &splits };
    let tol = Length::from_mm(pick_tolerance(body).min(scx_bodyq::MAX_PICK_TOLERANCE * 0.5));
    let found = crate::scx::with_cx(|cx| {
        let mut budget = cx.budget();
        scx_bodyq::pick_by_points(brep, &points, scx_brep::EntityKind::Edge, tol, rule, &mut budget, cx.stop)
    })
    .map_err(|e| match e {
        scx_bodyq::BodyqError::Refused(scx_bodyq::BodyqRefusal::PickNone { point, .. }) => match picks.get(point) {
            Some(p) => KernelError::Invalid(format!("{} the pick at ({:.3}, {:.3}, {:.3})", super::NO_EDGE_NEAR, p.x, p.y, p.z))
                .at(crate::failure::location::Site::at([p.x, p.y, p.z])),
            None => KernelError::Invalid(format!("{} a pick", super::NO_EDGE_NEAR)),
        },
        scx_bodyq::BodyqError::Cancelled => KernelError::Stopped("picking the edges to blend: stopped".into()),
        e => KernelError::Failed(format!("picking the edges to blend: {e}")),
    })?;
    let mut out = Picked { edges: Vec::with_capacity(picks.len()), ids: Vec::with_capacity(picks.len()), points: Vec::with_capacity(picks.len()) };
    for i in 0..picks.len() {
        let Some(scx_brep::Entity::Edge(e)) = found.entity_of(i) else {
            return Err(KernelError::Failed("picking the edges to blend: a pick took no edge".into()));
        };
        let index = held.ids().edge_index(e).ok_or_else(|| KernelError::Failed("picking the edges to blend: an edge not in the body".into()))?;
        let mid = scx_bodyq::edge_middle(brep, e).map(v3).or_else(|| picks.get(i).copied()).unwrap_or(Vec3::new(0.0, 0.0, 0.0));
        out.edges.push(index);
        out.ids.push(e);
        out.points.push([mid.x, mid.y, mid.z]);
    }
    Ok(out)
}

fn sizes_ok(what: &str, sizes: &[f64]) -> Result<()> {
    if sizes.is_empty() || sizes.len() > MAX_POINTS {
        return Err(KernelError::Invalid(format!("{what}: select 1…{MAX_POINTS} edges")));
    }
    if let Some(bad) = sizes.iter().copied().find(|s| !size_ok(*s)) {
        let (subject, positive) = (format!("{what}: the size"), format!("{what}: the size must be positive and finite"));
        return Err(crate::checks::blend_size_refusal(bad, &subject, &positive));
    }
    Ok(())
}

fn section(kind: Kind) -> Section {
    match kind {
        Kind::Round(_) | Kind::Chord => Section::Circle,
        Kind::Curvature => Section::Smooth { order: SmoothOrder::G2, fullness: Fullness::EqualArea },
        Kind::Chamfer => Section::Chord,
    }
}

fn size(kind: Kind, x: f64) -> Size {
    match kind {
        Kind::Round(_) | Kind::Curvature => Size::Radius(Length::from_mm(x)),
        Kind::Chord => Size::ChordWidth(Length::from_mm(x)),
        Kind::Chamfer => Size::Chamfer(Chamfer::Equal(Length::from_mm(x))),
    }
}

/// One ask per size, the edges of each size together, each edge once (its first size).
pub(super) fn asks(kind: Kind, edges: &[EdgeId], sizes: &[f64]) -> Vec<BlendAsk> {
    let mut seen: Vec<EdgeId> = Vec::new();
    let mut out: Vec<(u64, Vec<EdgeId>)> = Vec::new();
    for (e, x) in edges.iter().zip(sizes) {
        if seen.contains(e) {
            continue;
        }
        seen.push(*e);
        match out.iter_mut().find(|g| g.0 == x.to_bits()) {
            Some(g) => g.1.push(*e),
            None => out.push((x.to_bits(), vec![*e])),
        }
    }
    out.into_iter().map(|(x, edges)| BlendAsk { edges, size: size(kind, f64::from_bits(x)), section: section(kind) }).collect()
}

/// The radius below which a refused end reaches its side edge ([`scx_blend::GeomError::PastSideEdge`],
/// [`scx_blend::GeomError::OverflowsSideEdge`]).
fn side_edge_fit(e: &InsertError) -> Option<f64> {
    match e {
        InsertError::Geom {
            cause: scx_blend::GeomError::PastSideEdge { fits, .. } | scx_blend::GeomError::OverflowsSideEdge { fits, .. }, ..
        } if *fits > 0.0 && fits.is_finite() => Some(*fits),
        _ => None,
    }
}

/// Any size a refusal names as fitting below it.
fn any_fit(e: &InsertError) -> Option<f64> {
    side_edge_fit(e).or(match e {
        InsertError::Geom { cause: scx_blend::GeomError::PassesOverEndFace { fits, .. }, .. } if *fits > 0.0 && fits.is_finite() => Some(*fits),
        _ => None,
    })
}

/// The size `ask` asks, set to `x` mm: only one constant size.
fn resized(ask: &BlendAsk, x: f64) -> Option<BlendAsk> {
    let size = match &ask.size {
        Size::Radius(_) => Size::Radius(Length::from_mm(x)),
        Size::ChordWidth(_) => Size::ChordWidth(Length::from_mm(x)),
        Size::Chamfer(Chamfer::Equal(_)) => Size::Chamfer(Chamfer::Equal(Length::from_mm(x))),
        _ => return None,
    };
    Some(BlendAsk { edges: ask.edges.clone(), size, section: ask.section })
}

/// Most blends [`side_edge_search`] tries.
const SIDE_EDGE_TRIES: usize = 4;

/// The largest size below `fits` that builds, of a few tried: each a thousandth below the bound
/// (rounded down to the micrometre), the next below the bound the last refusal names, or a
/// tenth less. `None` for more than one size, or where none tried builds.
fn side_edge_search(brep: &scx_brep::Brep, asks: &[BlendAsk], opts: &BlendOptions, fits: f64) -> Option<f64> {
    let [ask] = asks else { return None };
    // Its ends' rules go by the edges and vertices, which are the same at every size.
    let opts = &super::ends::asked(brep, asks, opts).ok()?.opts;
    let mut bound = fits;
    for _ in 0..SIDE_EDGE_TRIES {
        let x = (bound * (1.0 - 1e-3) * 1e6).floor() / 1e6;
        if x.is_nan() || x <= 0.0 {
            return None;
        }
        let tried = [resized(ask, x)?];
        match super::kept_alone::chosen(brep, &tried, opts).map(|(done, _)| done) {
            Ok(done) if !done.made.is_empty() => return Some(x),
            Ok(_) => bound = x * 0.9,
            Err(e) => bound = any_fit(&e).filter(|f| *f < x).unwrap_or(x * 0.9),
        }
        if crate::watch::cancelled() {
            return None;
        }
    }
    None
}

/// scx's refusal of a blend as the kernel's error ([`super::refusal::sort_on`]); `brep` is the body blended.
pub(super) fn refusal(brep: &scx_brep::Brep, what: &str, chamfer_scale: bool, e: &InsertError) -> KernelError {
    match super::refusal::sort_on(Some(brep), what, chamfer_scale, e) {
        Refusal::TooLarge { why, .. } => KernelError::TooLarge(why.into()).at(super::refusal::edge_place(brep, e)),
        Refusal::TooSmall(why) => KernelError::Invalid(why),
        Refusal::Refused(why) => KernelError::Refused(why),
        Refusal::Unported(why) => KernelError::from(unported(Gap::ScxRefuses, why)),
        Refusal::Cancelled => crate::watch::cancelled_error(what),
        Refusal::Exhausted(why) | Refusal::Failed(why) => KernelError::Failed(why),
    }
}

/// A corner style the user chose that scx refused at one corner (decision 93, Brett D85, D90):
/// its words name the corner's vertex (t2 1218zz29), and its place carries the refusal's name,
/// the style and the vertex as data ([`crate::CornerStyleRefusal`]), so the application offers
/// Auto for that corner. One arm per refusal: the rolling ball's, the setback's (scx PF5890) and
/// a style picked where its corner has nothing to style (`inapplicable_pick`, D90), and picks of
/// different styles that one corner of a later pass joins (`blend_corner_pick_disputed`, scx
/// PF5961), named by the style picked at the refused vertex. The failure keeps its code ([`crate::failure::remember`]).
///
/// `picks` are the points of the user's per-corner picks (`corners.at`), resolved on `brep` within
/// `reach` as [`styled_corners`] resolves them: the indices of those that land on the refused
/// vertex go with the refusal ([`crate::CornerStyleRefusal::picks`]), so Use Auto clears a pick
/// made off the vertex, in whatever frame the application holds it.
fn corner_style_named(brep: &scx_brep::Brep, reach: f64, picks: &[Vec3], e: &InsertError, refused: KernelError) -> KernelError {
    use solidcraft_kernel_api::modelling::CornerStyle;
    let (vertex, style, name) = match e {
        InsertError::Fill { cause: scx_blend::FillError::RollingBall { vertex, why }, .. } => (vertex, CornerStyle::RollingBall, why.name()),
        InsertError::Fill { cause: scx_blend::FillError::Setback { vertex, why }, .. } => (vertex, CornerStyle::Setback, why.name()),
        InsertError::CornerPick { vertex, why: why @ scx_blend::CornerPickWhy::Inapplicable(c) } => {
            let style = if *c == scx_blend::CornerChoice::RollingBall { CornerStyle::RollingBall } else { CornerStyle::Setback };
            (vertex, style, why.code())
        }
        // Picks of different styles that one corner of a later pass joins (scx PF5961): the
        // style picked at the refused vertex, named by the pick's refusal code.
        InsertError::CornerPick { vertex, why: why @ scx_blend::CornerPickWhy::Disputed { corner, .. } } => {
            let style = match corner {
                scx_blend::CornerChoice::RollingBall => CornerStyle::RollingBall,
                scx_blend::CornerChoice::Setback => CornerStyle::Setback,
                _ => CornerStyle::Auto,
            };
            (vertex, style, why.code())
        }
        _ => return refused,
    };
    let (KernelError::Refused(words), Some(p)) = (&refused, brep.vertex(*vertex).map(|v| v.point())) else { return refused };
    let code = crate::failure::code_for(&refused);
    let at = [p.x, p.y, p.z];
    let picks = picks.iter().enumerate().filter(|(_, q)| nearest_vertex(brep, reach, **q) == Some(*vertex)).map(|(i, _)| i).collect();
    let place = crate::FailureLocation {
        point: Some(at),
        corner: Some(crate::CornerStyleRefusal { name: name.to_owned(), style, vertex: at, picks }),
        ..Default::default()
    };
    let named = KernelError::Refused(match style {
        CornerStyle::RollingBall if !matches!(e, InsertError::CornerPick { .. }) => {
            format!(
                "{}; choose Setback or Auto for that corner",
                words.replacen("rolling-ball corner", &format!("rolling-ball corner at ({:.3}, {:.3}, {:.3})", p.x, p.y, p.z), 1)
            )
        }
        _ => format!("{words} (the corner at ({:.3}, {:.3}, {:.3}))", p.x, p.y, p.z),
    })
    .at(place);
    crate::failure::remember(named, code)
}

/// [`refusal`] of a blend on `brep`, which says how many faces an edge joins where it joins
/// three or more.
fn refusal_on(brep: &scx_brep::Brep, what: &str, chamfer_scale: bool, e: &InsertError) -> KernelError {
    if let Some(why) = super::refusal::of_many_faces(brep, what, e) {
        return KernelError::Refused(why);
    }
    let refused = refusal(brep, what, chamfer_scale, e);
    // A blend has several ends: which one can't be as asked is said, with its place (decision 206).
    match (e, refused) {
        (InsertError::EndStyle { vertex, .. } | InsertError::RunOn { vertex, .. }, KernelError::Refused(words)) => {
            let at = brep.vertex(*vertex).map(|v| v.point());
            let end = at.map(|p| format!(" (the end at ({:.3}, {:.3}, {:.3}))", p.x, p.y, p.z)).unwrap_or_default();
            KernelError::Refused(format!("{words}{end}")).at(at.map(|p| crate::failure::location::Site::at([p.x, p.y, p.z])).unwrap_or_default())
        }
        (_, refused) => refused,
    }
}

pub(super) fn held_result(body: &Body, brep: scx_brep::Brep, changes: &scx_brep::Changes) -> Result<Body> {
    let before = body.scx_held()?;
    let mut out = ScxBody::hold_with(brep, None);
    out.history = Some(crate::scx::history::of(&out, changes, &[before]));
    Ok(Body::of_scx(out))
}

/// `asks` blended on `body` under `opts`: the result and the asked edges a larger round
/// took away whole.
/// `picks` are the points of the user's per-corner style picks, if any ([`corner_style_named`]).
fn run(body: &Body, what: &str, chamfer_scale: bool, asks: &[BlendAsk], opts: &BlendOptions, picks: &[Vec3]) -> Result<(Body, Vec<EdgeId>)> {
    run_ends(body, what, chamfer_scale, asks, opts, picks, &[]).map(|(out, removed, _)| (out, removed))
}

/// [`run`], with the ends on `new` that were built by a style asked by name
/// ([`super::ends::named`]).
fn run_ends(
    body: &Body,
    what: &str,
    chamfer_scale: bool,
    asks: &[BlendAsk],
    opts: &BlendOptions,
    picks: &[Vec3],
    new: &[EdgeId],
) -> Result<(Body, Vec<EdgeId>, Vec<crate::EndRule>)> {
    let brep = body.scx()?;
    let done = super::blend_keeping_or_rolling_past(brep, asks, opts).map_err(|e| {
        let refused = corner_style_named(brep, pick_tolerance(body), picks, &e, refusal_on(brep, what, chamfer_scale, &e));
        // scx names the radius below which the end reaches the side edge, not one that builds:
        // the largest a short search builds is the one offered.
        let refused = match (side_edge_fit(&e), &refused) {
            (Some(fits), KernelError::TooLarge(why)) if !chamfer_scale => match side_edge_search(brep, asks, opts, fits) {
                Some(found) => KernelError::TooLarge(format!("{why}; {}", crate::blend::found_fit_note(size_word(what), found)).into()),
                None => refused,
            },
            _ => refused,
        };
        // Where it is refused, from the refusal's own fields (decision 86).
        refused.at(super::site::of(&e, body))
    })?;
    if done.made.is_empty() {
        return Err(KernelError::Failed(format!("scx made no change: the {what} built no face")));
    }
    if let Some((why, at)) = super::at_another_size(brep, body, &done.done.report.warnings) {
        return Err(KernelError::TooLarge(why.into()).at(at));
    }
    // scx carries an asked edge a larger round swallows (PF2798, decision 18), and says so where
    // its own round then adds nothing (PF3045): that edge is removed, not rounded.
    let removed = super::unhonoured(brep, body, what, &done.done.report.warnings);
    let ends = super::ends::named(&done, new);
    let out = held_result(body, done.done.body, &done.done.changes)?;
    Ok((out, removed, ends))
}

pub(super) fn blend(body: &Body, what: &str, kind: Kind, edges: &[Vec3], sizes: &[f64]) -> Result<Body> {
    blend_dropping(body, what, kind, edges, sizes).map(|(b, _)| b)
}

/// [`blend`], with whether each of `edges` picked an edge a larger round removed whole.
pub(super) fn blend_dropping(body: &Body, what: &str, kind: Kind, edges: &[Vec3], sizes: &[f64]) -> Result<(Body, Vec<bool>)> {
    body.require_brep(what)?;
    sizes_ok(what, sizes)?;
    let picked = resolve(body, edges)?;
    let next = crate::blend::unfinished_chain(body, edges, &picked.edges, &[])?;
    let Kind::Round(turn) = kind else {
        // An equal chamfer's corners close as this thread's scope says (#14244); chord and
        // curvature rounds keep scx's default there.
        let opts = match kind {
            Kind::Chamfer => BlendOptions { chamfer_corner: super::chamfer_corner(), ..super::chamfer_options() },
            _ => BlendOptions::default(),
        };
        return run(body, what, false, &asks(kind, &picked.ids, sizes), &opts, &[])
            .and_then(|(out, removed)| Ok((crate::blend::sound_beside_loose_edge(what, body, &picked.edges, out)?, removed)))
            .map(|(out, removed)| (out, picked.ids.iter().map(|e| removed.contains(e)).collect()))
            .map_err(|e| crate::blend::noting_causes(e, next, body, &picked.edges));
    };
    // Constant-radius rounds: the body keeps what they were made on, and a later round at a
    // corner where they meet blends them again with it (crate::blend_corner).
    let with = |on_record: OnRecord| match crate::blend_corner::later_corners(body, &picked.edges, sizes, turn, on_record)? {
        Some((later, new)) => reblend(body, what, &later, turn).map(|(b, dropped_new, ends)| {
            let dropped = picked
                .edges
                .iter()
                .map(|e| new.iter().position(|(n, _)| n == e).is_some_and(|j| dropped_new.get(j).copied().unwrap_or(false)))
                .collect();
            (b.with_rounds(body, new, turn, ends), dropped)
        }),
        None => {
            let opts = BlendOptions { turn: turn_choice(turn), ..BlendOptions::default() };
            run_ends(body, what, false, &asks(kind, &picked.ids, sizes), &opts, &[], &picked.ids).map(|(out, removed, ends)| {
                let dropped = picked.ids.iter().map(|e| removed.contains(e)).collect();
                (out.with_rounds(body, picked.edges.iter().copied().zip(sizes.iter().copied()).collect(), turn, ends), dropped)
            })
        }
    };
    let out = with(OnRecord::All).or_else(|e| or_own_rounds(e, body, &picked.edges, sizes, turn, || with(OnRecord::Own)));
    out.and_then(|(b, dropped)| Ok((crate::blend::sound_beside_loose_edge(what, body, &picked.edges, b)?, dropped)))
        .map_err(|e| crate::blend::noting_causes(e, next, body, &picked.edges))
}

/// What `own` builds after a round of `picked` failed with `e` on a copy whose carried rounds are
/// blended again with it (a move or a mirror carries a body's rounds, #34474), where the copy's own
/// rounds alone make another blend ([`crate::blend_corner::own_rounds_differ`]): the round it took
/// before its rounds were carried. Else `e`.
fn or_own_rounds<T>(e: KernelError, body: &Body, picked: &[usize], sizes: &[f64], turn: FilletTurn, own: impl FnOnce() -> Result<T>) -> Result<T> {
    else_own(e, sizes, || crate::blend_corner::own_rounds_differ(body, picked, sizes, turn).unwrap_or(false), own)
}

/// [`or_own_rounds`] by whether the copy's own rounds `differ`. Stopped work (cancelled, or out of
/// work) is passed on, never tried again. Where both fail, the refusal is `own`'s, the round the
/// copy is left with, but for two cases:
/// - `e` names a larger size that fits, under every one of `sizes`. That is a size of the blend
///   with the carried rounds: it says where to look, not that the copy's round builds there.
/// - `own` is refused as input ([`KernelError::Invalid`]) and `e` is a failure of the operation, or
///   too large without a size: the callers' search for the largest size that fits, and their other
///   ways to build the round, go on from `e` and would stop at `own`'s.
fn else_own<T>(e: KernelError, sizes: &[f64], differ: impl FnOnce() -> bool, own: impl FnOnce() -> Result<T>) -> Result<T> {
    let stopped = |e: &KernelError| matches!(e.peeled(), KernelError::Stopped(_)) || crate::blend::cancelled();
    if stopped(&e) || !differ() {
        return Err(e);
    }
    let code = crate::failure::code_for(&e);
    let named = e.largest_fit().filter(|fit| sizes.iter().all(|size| fit < size));
    let goes_on = match e.peeled() {
        KernelError::Failed(_) => true,
        KernelError::TooLarge(_) => e.largest_fit().is_none(),
        _ => false,
    };
    let stands = |last: &KernelError| {
        named.is_some_and(|fit| last.largest_fit().is_none_or(|other| fit > other)) || (goes_on && matches!(last.peeled(), KernelError::Invalid(_)))
    };
    match own() {
        Err(last) if !stopped(&last) && stands(&last) => {
            // As in `crate::blend::or_refused`: without the proofs `e` is not the last word.
            if crate::rigor::rigor() == crate::rigor::Rigor::Fast {
                crate::rigor::worded_by_rigor();
            }
            Err(crate::failure::remember(e, code))
        }
        out => out,
    }
}

/// The blend `later` makes of its base, every round from the earliest meeting the new edges'
/// corners on and the new edges in one, with its history over `body`
/// ([`crate::blend_corner::rebase`]), and whether each new edge (in `later`'s order) was
/// removed whole by a larger round. Each edge keeps the turn choice and group of the feature
/// that made it.
fn reblend(body: &Body, what: &str, later: &crate::blend_corner::Later, turn: FilletTurn) -> Result<(Body, Vec<bool>, Vec<crate::EndRule>)> {
    reblend_styled(body, what, later, turn, &crate::CornerStyles::default())
}

/// [`reblend`] in `corners`' styles: `corners.all` blend-wide, the earlier rounds' corners
/// included, and those at `corners.at` their own ([`styled_corners`]; decision 93, Brett D90).
fn reblend_styled(
    body: &Body,
    what: &str,
    later: &crate::blend_corner::Later,
    turn: FilletTurn,
    corners: &crate::CornerStyles,
) -> Result<(Body, Vec<bool>, Vec<crate::EndRule>)> {
    let base = &later.base;
    let mut ids = Vec::with_capacity(later.edges.len());
    let mut radii = Vec::with_capacity(later.edges.len());
    let mut edge_turns = Vec::with_capacity(later.edges.len());
    for (e, r, edge_turn, group) in &later.edges {
        let id = base.edge_id(*e).map_err(|_| KernelError::Failed(format!("{what}: an earlier round's edge is not in the body it was made on")))?;
        ids.push(id);
        radii.push(*r);
        edge_turns.push(scx_blend::EdgeTurn::new(id, turn_choice(*edge_turn), *group));
    }
    sizes_ok(what, &radii)?;
    // The new edges are the last of `later.edges`.
    let (earlier, new) = ids.split_at_checked(ids.len().saturating_sub(later.new_count())).unwrap_or_default();
    let corner_at = if corners.is_auto() { Vec::new() } else { styled_corners(base, &ids, corners)? };
    let opts = BlendOptions { turn: turn_choice(turn), edge_turns, corner: corner_choice(corners.all), corner_at, ..BlendOptions::default() };
    let asks = asks(Kind::Round(turn), &ids, &radii);
    // The earlier rounds end as their own features say, not as this one does (decision 206).
    let brep = base.scx()?;
    let end_at = super::ends::earlier_ends(brep, &asks, &opts, earlier, &later.ends).map_err(|e| refusal_on(brep, what, false, &e))?;
    let opts = BlendOptions { end_at, ..opts };
    let (out, removed, ends) = run_ends(base, what, false, &asks, &opts, &pick_points(corners), new)?;
    let dropped_new = new.iter().map(|e| removed.contains(e)).collect();
    let history = out.history().and_then(|h| crate::blend_corner::rebase(h, later, body));
    Ok((out.with_checked_history(history, &[(body.face_count(), body.edge_count())]).inherit_regularization_protection(body), dropped_new, ends))
}

/// scx's corner style for `style`.
fn corner_choice(style: crate::CornerStyle) -> scx_blend::CornerChoice {
    match style {
        crate::CornerStyle::Auto => scx_blend::CornerChoice::Auto,
        crate::CornerStyle::Setback => scx_blend::CornerChoice::Setback,
        crate::CornerStyle::RollingBall => scx_blend::CornerChoice::RollingBall,
    }
}

/// The per-vertex corner styles of a blend of `blended` on `body`: each of `corners.at` at the
/// vertex nearest its point, the user's picks and nothing else. `corners.all` goes to scx
/// blend-wide ([`BlendOptions::corner`]) on every path, rounds blended again with earlier ones
/// included, so a vertex it has nothing to style (one round ending alone) is left alone rather
/// than refused as a pick (decision 93, Brett D90). Two picks at one vertex both go to scx,
/// which refuses the second by name (`blend_corner_pick_twice`). A point at no vertex where a
/// blended edge ends styles nothing: the rounds are built without it, and the feature says so
/// (decision 29).
fn styled_corners(body: &Body, blended: &[EdgeId], corners: &crate::CornerStyles) -> Result<Vec<scx_blend::CornerAt>> {
    let brep = body.scx()?;
    let ends = |e: &EdgeId| brep.edge(*e).map(|x| x.ends()).into_iter().flatten();
    let reach = pick_tolerance(body);
    let mut picked: Vec<scx_blend::CornerAt> = Vec::with_capacity(corners.at.len());
    for (i, (p, style)) in corners.at.iter().enumerate() {
        match nearest_vertex(brep, reach, *p).filter(|v| blended.iter().flat_map(ends).any(|w| w == *v)) {
            Some(vertex) => picked.push(scx_blend::CornerAt { vertex, corner: corner_choice(*style) }),
            None => {
                // The warning's place names the pick by its index too, for the Fillet window to
                // list it for a repair (decision 93).
                let mut place = crate::FailureLocation::from(crate::failure::location::Site::at([p.x, p.y, p.z]));
                place.unused_corner_picks = vec![i];
                let at = crate::validation::warned_at(format!(" at ({:.3}, {:.3}, {:.3})", p.x, p.y, p.z), place);
                crate::validation::notice(format!("the corner style{at} is at a corner where no rounded edge ends, so it was not used"));
            }
        }
    }
    Ok(picked)
}

/// The points of `corners`' per-corner picks.
fn pick_points(corners: &crate::CornerStyles) -> Vec<Vec3> {
    corners.at.iter().map(|(p, _)| *p).collect()
}

/// The vertex of `brep` nearest `p`, within `reach`: where a corner pick lands.
fn nearest_vertex(brep: &scx_brep::Brep, reach: f64, p: Vec3) -> Option<VertexId> {
    brep.vertices().map(|v| (dist(v3(v.point()), p), v.id())).filter(|(d, _)| *d <= reach).min_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, v)| v)
}

/// Rounds whose corners take `corners`' styles, those at `setbacks` set back by their distances
/// ([`crate::fillet_cornered`]). Rounds meeting earlier rounds at a corner are blended again with
/// them ([`crate::blend_corner`]), the new edges' corners in these styles. A styled round is not
/// kept on record for a later round to blend again: a later round meeting it rounds the body as
/// it is, keeping these corners.
pub(super) fn blend_cornered(
    body: &Body,
    edges: &[Vec3],
    sizes: &[f64],
    setbacks: &[(Vec3, f64)],
    corners: &crate::CornerStyles,
    turn: FilletTurn,
) -> Result<Body> {
    let what = "fillet";
    body.require_brep(what)?;
    sizes_ok(what, sizes)?;
    if !setbacks.is_empty() {
        setbacks_ok(what, setbacks)?;
    }
    if corners.at.len() > MAX_POINTS || corners.at.iter().any(|(p, _)| !p.is_finite()) {
        return Err(KernelError::Invalid(format!("{what}: each corner style is at a finite point, 1…{MAX_POINTS} of them")));
    }
    let picked = resolve(body, edges)?;
    let next = crate::blend::unfinished_chain(body, edges, &picked.edges, &[])?;
    if setbacks.is_empty() {
        let with = |on_record: OnRecord| match crate::blend_corner::later_corners(body, &picked.edges, sizes, turn, on_record)? {
            Some((later, _)) => reblend_styled(body, what, &later, turn, corners).map(|(b, ..)| b),
            None => {
                let opts = BlendOptions {
                    turn: turn_choice(turn),
                    corner: corner_choice(corners.all),
                    corner_at: styled_corners(body, &picked.ids, corners)?,
                    ..BlendOptions::default()
                };
                run(body, what, false, &asks(Kind::Round(turn), &picked.ids, sizes), &opts, &pick_points(corners)).map(|(b, _)| b)
            }
        };
        let out = with(OnRecord::All).or_else(|e| or_own_rounds(e, body, &picked.edges, sizes, turn, || with(OnRecord::Own)));
        return out.map_err(|e| crate::blend::noting_causes(e, next, body, &picked.edges));
    }
    let (asks, opts, next) = setback_plan(body, what, Kind::Round(FilletTurn::Mitre), edges, sizes, setbacks)?;
    let opts = BlendOptions { corner: corner_choice(corners.all), corner_at: styled_corners(body, &picked.ids, corners)?, ..opts };
    let brep = body.scx()?;
    let asked = super::ends::asked(brep, &asks, &opts).map_err(|e| refusal_on(brep, what, false, &e))?;
    let opts = &asked.opts;
    let done = super::kept_alone::blend_by_rule(brep, &asks, opts)
        .map_err(|e| {
            setback_too_short(brep, what, opts, &e)
                .or_else(|| setback_too_long(brep, what, &e))
                .unwrap_or_else(|| corner_style_named(brep, pick_tolerance(body), &pick_points(corners), &e, refusal_on(brep, what, false, &e)))
        })
        .map_err(|e| crate::blend::noting_causes(e, next, body, &picked.edges))?;
    if done.made.is_empty() {
        return Err(KernelError::Failed(format!("scx made no change: the {what} built no face")));
    }
    asked.built(what, Some(&done));
    super::unhonoured(brep, body, what, &done.done.report.warnings);
    held_result(body, done.done.body, &done.done.changes)
}

/// The vertex of `body` nearest each point, within the pick tolerance.
fn corner_vertices(body: &Body, picks: impl Iterator<Item = Vec3>) -> Result<Vec<VertexId>> {
    let brep = body.scx()?;
    let reach = pick_tolerance(body);
    picks
        .map(|p| {
            brep.vertices()
                .map(|v| (dist(v3(v.point()), p), v.id()))
                .filter(|(d, _)| *d <= reach)
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .map(|(_, v)| v)
                .ok_or_else(|| {
                    KernelError::Invalid(format!("no corner near the setback point ({:.3}, {:.3}, {:.3})", p.x, p.y, p.z))
                        .at(crate::failure::location::Site::at([p.x, p.y, p.z]))
                })
        })
        .collect()
}

/// The setbacks asked: each picked edge ending at a corner, set back there by its distance.
fn setbacks_of(body: &Body, edges: &[EdgeId], corners: &[VertexId], distances: &[f64]) -> Result<Vec<SetBack>> {
    let brep = body.scx()?;
    let mut out: Vec<SetBack> = Vec::new();
    for (&v, &d) in corners.iter().zip(distances) {
        let mut rounded = false;
        for &e in edges {
            let at = brep.edge(e).is_some_and(|x| x.ends().contains(&v));
            rounded |= at;
            if at && !out.iter().any(|s| s.edge == e && s.vertex == Some(v)) {
                out.push(SetBack { edge: e, vertex: Some(v), distance: Length::from_mm(d) });
            }
        }
        // A setback at a corner where no rounded edge ends sets nothing back: the rounds are
        // built without it, and the feature says so (decision 29: a pick no geometry honours
        // gives a valid body and a visible notice, never a silent drop).
        if !rounded {
            let at = brep
                .vertex(v)
                .map(|x| v3(x.point()))
                .map(|p| {
                    crate::validation::warned_at(
                        format!(" at ({:.3}, {:.3}, {:.3})", p.x, p.y, p.z),
                        crate::failure::location::Site::at([p.x, p.y, p.z]),
                    )
                })
                .unwrap_or_default();
            crate::validation::notice(format!("the setback{at} is at a corner where no rounded edge ends, so it was not used"));
        }
    }
    Ok(out)
}

fn setbacks_ok(what: &str, setbacks: &[(Vec3, f64)]) -> Result<()> {
    if setbacks.is_empty() || setbacks.len() > MAX_POINTS {
        return Err(KernelError::Invalid(format!("{what}: give 1…{MAX_POINTS} corners")));
    }
    if setbacks.iter().any(|(p, d)| !p.is_finite() || !size_ok(*d)) {
        return Err(KernelError::Invalid(format!("{what}: each corner is a finite point with a positive, finite setback")));
    }
    Ok(())
}

/// The edges `asks` blend, by their indices in `body`.
fn asked_edges(body: &Body, asks: &[BlendAsk]) -> Vec<usize> {
    asks.iter().flat_map(|a| &a.edges).filter_map(|e| body.edge_index(*e)).collect()
}

/// The asks and options of rounds with corner setbacks: each corner point picks the body's
/// nearest vertex (within the pick tolerance).
fn setback_plan(
    body: &Body,
    what: &str,
    kind: Kind,
    edges: &[Vec3],
    sizes: &[f64],
    setbacks: &[(Vec3, f64)],
) -> Result<(Vec<BlendAsk>, BlendOptions, Option<Vec3>)> {
    body.require_brep(what)?;
    sizes_ok(what, sizes)?;
    setbacks_ok(what, setbacks)?;
    let picked = resolve(body, edges)?;
    let next = crate::blend::unfinished_chain(body, edges, &picked.edges, &[])?;
    let corners = corner_vertices(body, setbacks.iter().map(|(p, _)| *p))?;
    let distances: Vec<f64> = setbacks.iter().map(|(_, d)| *d).collect();
    let opts = BlendOptions { setbacks: setbacks_of(body, &picked.ids, &corners, &distances)?, turn: TurnChoice::Mitre, ..BlendOptions::default() };
    Ok((asks(kind, &picked.ids, sizes), opts, next))
}

pub(super) fn blend_setback(body: &Body, kind: Kind, edges: &[Vec3], sizes: &[f64], setbacks: &[(Vec3, f64)]) -> Result<Body> {
    let what = "fillet with corner setbacks";
    let (asks, opts, next) = setback_plan(body, what, kind, edges, sizes, setbacks)?;
    let brep = body.scx()?;
    let asked = super::ends::asked(brep, &asks, &opts).map_err(|e| refusal_on(brep, what, false, &e))?;
    let opts = &asked.opts;
    let done = super::kept_alone::blend_by_rule(brep, &asks, opts)
        .map_err(|e| {
            setback_too_short(brep, what, opts, &e)
                .or_else(|| setback_too_long(brep, what, &e))
                .unwrap_or_else(|| corner_style_named(brep, pick_tolerance(body), &[], &e, refusal_on(brep, what, false, &e)))
        })
        .map_err(|e| crate::blend::noting_causes(e, next, body, &asked_edges(body, &asks)))?;
    if done.made.is_empty() {
        return Err(KernelError::Failed(format!("scx made no change: the {what} built no face")));
    }
    // A setback no corner reads builds the rest, with a notice (decision 29).
    asked.built(what, Some(&done));
    super::unhonoured(brep, body, what, &done.done.report.warnings);
    held_result(body, done.done.body, &done.done.changes)
}

/// A setback too short for its corner's fill, naming the least that builds: scx's scale of
/// the asked setbacks at which the fill certifies, times the setback asked there.
fn setback_too_short(brep: &scx_brep::Brep, what: &str, opts: &BlendOptions, e: &InsertError) -> Option<KernelError> {
    let InsertError::Fill { vertex, cause: scx_blend::FillError::SetbackTooShort { builds: Some(k), .. }, .. } = e else {
        return None;
    };
    let asked = opts.setbacks.iter().filter(|s| s.vertex == Some(*vertex)).map(|s| s.distance.mm()).fold(0.0, f64::max);
    let least = k * asked;
    if !(least.is_finite() && least > 0.0) {
        return None;
    }
    // The corner's point, as the refusal's place (decision 86).
    let (at, place) = brep
        .vertex(*vertex)
        .map(|v| v3(v.point()))
        .map(|p| crate::failure::location::place(format!(" at ({:.3}, {:.3}, {:.3})", p.x, p.y, p.z), crate::failure::location::Site::point(p)))
        .unwrap_or_default();
    Some(
        KernelError::Invalid(format!(
            "the setback{at} of the {what} is too short for its corner's fill; {}{} mm",
            crate::blend::SETBACK_AT_LEAST,
            crate::blend::trimmed_mm(least)
        ))
        .at(place),
    )
}

/// A setback too short for its corner's fill, where the corner is left open for a patch: the
/// least setback the fill needs, named without claiming that it builds the corner, since the
/// patch that replaces the fill has its own reach (#14427; scx PF2026).
fn fill_setback_too_short(brep: &scx_brep::Brep, what: &str, opts: &BlendOptions, e: &InsertError) -> Option<KernelError> {
    let InsertError::Fill { vertex, cause: scx_blend::FillError::SetbackTooShort { builds: Some(k), .. }, .. } = e else {
        return None;
    };
    let asked = opts.setbacks.iter().filter(|s| s.vertex == Some(*vertex)).map(|s| s.distance.mm()).fold(0.0, f64::max);
    let least = k * asked;
    if !(least.is_finite() && least > 0.0) {
        return None;
    }
    // The corner's point, as the refusal's place (decision 86).
    let (at, place) = brep
        .vertex(*vertex)
        .map(|v| v3(v.point()))
        .map(|p| crate::failure::location::place(format!(" at ({:.3}, {:.3}, {:.3})", p.x, p.y, p.z), crate::failure::location::Site::point(p)))
        .unwrap_or_default();
    Some(
        KernelError::Invalid(format!(
            "the setback{at} of the {what} is too short for its corner's fill: the fill needs a setback of at least {} mm",
            crate::blend::trimmed_mm(least)
        ))
        .at(place),
    )
}

/// A setback longer than the room along its edge (scx's `SetbackError::TooLong`): too large,
/// naming the most that fits.
fn setback_too_long(brep: &scx_brep::Brep, what: &str, e: &InsertError) -> Option<KernelError> {
    let InsertError::Fill {
        vertex,
        cause: scx_blend::FillError::Hole(scx_blend::HoleError::Setback(scx_blend::SetbackError::TooLong { largest, .. })),
        ..
    } = e
    else {
        return None;
    };
    // The corner's point, as the refusal's place (decision 86).
    let (at, place) = brep
        .vertex(*vertex)
        .map(|v| v3(v.point()))
        .map(|p| crate::failure::location::place(format!(" at ({:.3}, {:.3}, {:.3})", p.x, p.y, p.z), crate::failure::location::Site::point(p)))
        .unwrap_or_default();
    Some(
        KernelError::TooLarge(
            format!("the setback{at} of the {what} reaches past the room along its edge: at most {} mm fits", crate::blend::trimmed_mm(largest.mm()))
                .into(),
        )
        .at(place),
    )
}

/// [`blend_setback`] with the set-back corners left open (`super::OpenCorners`).
pub(super) fn blend_setback_open(body: &Body, kind: Kind, edges: &[Vec3], sizes: &[f64], setbacks: &[(Vec3, f64)]) -> Result<super::OpenCorners> {
    let what = "fillet with open setback corners";
    let (asks, opts, next) = setback_plan(body, what, kind, edges, sizes, setbacks)?;
    let brep = body.scx()?;
    let asked = super::ends::asked(brep, &asks, &opts).map_err(|e| refusal_on(brep, what, false, &e))?;
    // It rolls past a face's far edge, as it did before the choice.
    let opts = BlendOptions { edge_overflow: opts.edge_overflow, ..asked.opts.clone().into_owned() };
    let open = crate::scx::with_cx(|cx| scx_blend::blend_open(brep, &asks, &opts, cx));
    #[cfg(test)]
    {
        let ends = |e: EdgeId| {
            brep.edge(e).map(|x| x.ends().map(|v| brep.vertex(v).map(|p| v3(p.point())))).map_or_else(|| "?".to_owned(), |e| format!("{e:?}"))
        };
        let asked: Vec<String> = asks.iter().flat_map(|a| a.edges.iter().map(|e| format!("  {e:?}: ends {}", ends(*e)))).collect();
        let answer = match &open {
            Ok(o) => format!("Ok: sheet of {} faces; holes {:#?}; made {:#?}", o.done.body.faces().count(), o.holes, o.made),
            Err(e) => format!("Err: {e:#?}"),
        };
        crate::test_repro::call(
            "blend_open",
            &[("body", brep)],
            &format!(
                "scx_blend::blend_open(body, &asks, &opts, cx) on with_cx (PlainCx::with_budget(work_budget()))\nedge picks {edges:?}, sizes {sizes:?}, setbacks (corner point, mm) {setbacks:?}\nasked edges:\n{}\nasks = {asks:#?}\nopts = {opts:#?}\n{answer}\n",
                asked.join("\n"),
            ),
        );
        if let Ok(o) = &open {
            crate::test_repro::call("blend_open-result", &[("sheet", &o.done.body)], "the sheet scx_blend::blend_open returned\n");
        }
    }
    let open = open
        .map_err(|e| match e {
            scx_blend::OpenError::Blend(e) => fill_setback_too_short(brep, what, &opts, &e).unwrap_or_else(|| refusal_on(brep, what, false, &e)),
            e => KernelError::Failed(format!("scx refuses the {what}: {e:?}")),
        })
        .map_err(|e| crate::blend::noting_causes(e, next, body, &asked_edges(body, &asks)))?;
    asked.built(what, None);
    super::unhonoured(brep, body, what, &open.done.report.warnings);
    let sheet = held_result(body, open.done.body, &open.done.changes)?;
    let holes = {
        let ids = sheet.scx_held()?.ids();
        open.holes
            .iter()
            .map(|hole| {
                hole.edges
                    .iter()
                    .map(|h| {
                        ids.edge_index(h.edge)
                            .map(|e| (e, h.forward))
                            .ok_or_else(|| KernelError::Failed(format!("{what}: an edge round a hole is not in the sheet")))
                    })
                    .collect::<Result<Vec<_>>>()
            })
            .collect::<Result<Vec<_>>>()?
    };
    Ok(super::OpenCorners { sheet, holes })
}

pub(super) fn sides(body: &Body, edges: &[Vec3], d1: f64, side: crate::ChamferSide, flip: bool) -> Result<Body> {
    sides_along(body, edges, d1, side, Vec3::new(0.0, 0.0, if flip { -1.0 } else { 1.0 }))
}

pub(super) fn face_along(body: &Body, edge: EdgeId, dir: Vec3) -> Result<FaceId> {
    let brep = body.scx()?;
    let pair = crate::scx::with_cx(|cx| {
        let mut budget = cx.budget();
        scx_blend::edge_faces_along(brep, edge, scx_num::vector3d::Vec3::new(dir.x, dir.y, dir.z), &mut budget, cx.stop)
    })
    .map_err(|e| KernelError::Failed(format!("the faces of a chamfer's edge: {e}")))?;
    Ok(if pair[1].1 > pair[0].1 + scx_blend::SIDES_LEAN_APART { pair[1].0 } else { pair[0].0 })
}

pub(super) fn sides_along(body: &Body, edges: &[Vec3], d1: f64, side: crate::ChamferSide, first: Vec3) -> Result<Body> {
    sides_each_along(body, edges, d1, side, &vec![first; edges.len()])
}

/// [`sides_along`] with a direction of its own for each pick (`firsts` in `edges`' order; a second
/// pick of one edge takes the first's).
pub(super) fn sides_each_along(body: &Body, edges: &[Vec3], d1: f64, side: crate::ChamferSide, firsts: &[Vec3]) -> Result<Body> {
    body.require_brep("chamfer")?;
    if firsts.len() != edges.len() {
        return Err(KernelError::Invalid("one direction per edge".into()));
    }
    sizes_ok("chamfer", &vec![d1; edges.len()])?;
    let picked = resolve(body, edges)?;
    let next = crate::blend::unfinished_chain(body, edges, &picked.edges, &[])?;
    let mut asks: Vec<BlendAsk> = Vec::new();
    let mut seen: Vec<EdgeId> = Vec::new();
    for (&e, &first) in picked.ids.iter().zip(firsts) {
        if seen.contains(&e) {
            continue;
        }
        seen.push(e);
        let along = face_along(body, e, first)?;
        let chamfer = match side {
            crate::ChamferSide::Distance(d2) => Chamfer::Distances { first: Length::from_mm(d1), second: Length::from_mm(d2), along },
            crate::ChamferSide::Angle(angle) => Chamfer::DistanceAngle { distance: Length::from_mm(d1), angle, along },
        };
        asks.push(BlendAsk { edges: vec![e], size: Size::Chamfer(chamfer), section: Section::Chord });
    }
    run(body, "chamfer", true, &asks, &super::chamfer_options(), &[])
        .map(|(out, _)| out)
        .map_err(|e| crate::blend::noting_causes(e, next, body, &picked.edges))
}

pub(super) fn two_distances(body: &Body, edges: &[Vec3], distances: [f64; 2], flip: bool) -> Result<Body> {
    let what = "two-distance fillet";
    body.require_brep(what)?;
    sizes_ok(what, &distances)?;
    let picked = resolve(body, edges)?;
    let brep = body.scx()?;
    let asks = crate::scx::with_cx(|cx| {
        let mut budget = cx.budget();
        scx_blend::two_distance_conic(brep, &picked.ids, distances.map(Length::from_mm), flip, &mut budget, cx.stop)
    })
    .map_err(|e| KernelError::Invalid(format!("the {what}: {e}")))?;
    let opts = BlendOptions { turn: TurnChoice::Mitre, ..BlendOptions::default() };
    run(body, what, false, &asks, &opts, &[]).map(|(out, _)| out).map_err(|e| crate::blend::noting_loose_edge(e, body, &picked.edges))
}

/// The radius law of `spline` on `edge`, running from its end nearest `start`.
fn law(body: &Body, edge: EdgeId, start: Vec3, spline: &RadiusSpline) -> Result<EdgeLaw> {
    let brep = body.scx()?;
    let ends = brep.edge(edge).ok_or_else(|| KernelError::Failed("variable fillet: the edge is not in the body".into()))?.ends();
    let far = |v: VertexId| brep.vertex(v).map_or(f64::INFINITY, |x| dist(v3(x.point()), start));
    let from = if far(ends[0]) <= far(ends[1]) { ends[0] } else { ends[1] };
    let values: Vec<Length> = spline.radii.iter().map(|&r| Length::from_mm(r)).collect();
    EdgeLaw::bspline(Measure::Radius, LawRound::RollingBall, spline.degree, &spline.knots, &values, from)
        .map_err(|e| KernelError::Invalid(format!("variable fillet: the radius law: {e}")))
}

fn one_law(body: &Body, e: EdgeId, start: Vec3, spline: &RadiusSpline) -> Result<Body> {
    let law = law(body, e, start, spline)?;
    let asks = [BlendAsk { edges: vec![e], size: Size::law(law), section: Section::Circle }];
    run(body, "variable fillet", false, &asks, &BlendOptions::default(), &[]).map(|(out, _)| out)
}

pub(super) fn variable(body: &Body, edge_at: Vec3, start: Vec3, spline: &RadiusSpline) -> Result<Body> {
    body.require_brep("fillet")?;
    if !start.is_finite() {
        return Err(KernelError::Invalid("the start point must be finite".into()));
    }
    let picked = resolve(body, &[edge_at])?;
    let next = crate::blend::unfinished_chain(body, &[edge_at], &picked.edges, &[])?;
    let [e] = picked.ids[..] else { return Err(KernelError::Invalid("one edge".into())) };
    one_law(body, e, start, spline).map_err(|err| crate::blend::noting_causes(err, next, body, &picked.edges))
}

pub(super) fn variable_chain(body: &Body, edges: &[Vec3], start: Vec3, spline: &RadiusSpline) -> Result<Body> {
    body.require_brep("fillet")?;
    if !start.is_finite() {
        return Err(KernelError::Invalid("the start point must be finite".into()));
    }
    let picked = resolve(body, edges)?;
    let mut once = picked.ids.clone();
    once.sort();
    once.dedup();
    match once[..] {
        [e] => one_law(body, e, start, spline),
        _ => chain_law(body, &once, start, spline),
    }
    .map_err(|err| crate::blend::noting_loose_edge(err, body, &picked.edges))
}

/// An edge of a round along picked edges: the edge, its body index, its ends and a point
/// halfway along it.
#[derive(Clone, Copy)]
struct AlongEdge {
    id: EdgeId,
    index: usize,
    ends: [VertexId; 2],
    mid: Vec3,
}

/// An edge in the order a law runs along a chain: the edge and the vertex it is entered at.
#[derive(Clone, Copy)]
struct Step {
    edge: AlongEdge,
    from: VertexId,
    to: VertexId,
}

/// The edges of `edges` joined end to end with `seed`, `seed` first.
fn joined(edges: &[AlongEdge], seed: usize, taken: &mut [bool]) -> Vec<AlongEdge> {
    let mut out = Vec::new();
    let mut stack = vec![seed];
    while let Some(i) = stack.pop() {
        match taken.get_mut(i) {
            Some(t) if !*t => *t = true,
            _ => continue,
        }
        let Some(e) = edges.get(i).copied() else { continue };
        out.push(e);
        for (j, f) in edges.iter().enumerate() {
            if taken.get(j) == Some(&false) && f.ends.iter().any(|v| e.ends.contains(v)) {
                stack.push(j);
            }
        }
    }
    out
}

/// The edges `group` (joined end to end) in order along them: from the end nearest `start` of
/// an open chain, or round a closed loop from its vertex nearest `start`, running anticlockwise
/// about +z (else +y, else +x) as the loop's area turns (decision 103), so neither the order of
/// the picks nor the kernel's edge order sets the way round. None where the edges branch (a
/// vertex of three or more of them).
fn along_order(brep: &scx_brep::Brep, group: &[AlongEdge], start: Vec3) -> Option<Vec<Step>> {
    let mut uses: Vec<(VertexId, usize)> = Vec::new();
    for e in group {
        for v in e.ends {
            match uses.iter_mut().find(|(w, _)| *w == v) {
                Some((_, n)) => *n += 1,
                None => uses.push((v, 1)),
            }
        }
    }
    if uses.iter().any(|(_, n)| *n > 2) {
        return None;
    }
    let point = |v: VertexId| brep.vertex(v).map(|x| v3(x.point()));
    let far = |v: VertexId| point(v).map_or(f64::INFINITY, |p| dist(p, start));
    let ends: Vec<VertexId> = uses.iter().filter(|(_, n)| *n == 1).map(|(v, _)| *v).collect();
    let closed = ends.is_empty();
    let candidates: Vec<VertexId> = if closed { uses.iter().map(|(v, _)| *v).collect() } else { ends };
    let from = candidates.into_iter().min_by(|a, b| far(*a).total_cmp(&far(*b)))?;
    let mut steps: Vec<Step> = Vec::with_capacity(group.len());
    let mut at = from;
    while let Some(e) = group.iter().find(|e| e.ends.contains(&at) && !steps.iter().any(|s| s.edge.id == e.id)) {
        let to = if e.ends[0] == at { e.ends[1] } else { e.ends[0] };
        steps.push(Step { edge: *e, from: at, to });
        at = to;
    }
    if steps.len() != group.len() {
        return None;
    }
    if closed {
        // The loop's area vector (Newell, scx_num), through each vertex and each edge's middle.
        let mut pts = Vec::with_capacity(2 * steps.len());
        for s in &steps {
            pts.push(brep.vertex(s.from)?.point());
            pts.push(scx_num::vector3d::Point3::new(s.edge.mid.x, s.edge.mid.y, s.edge.mid.z));
        }
        let n = scx_num::polygon::vector_area(&pts);
        let scale = n.x.abs().max(n.y.abs()).max(n.z.abs());
        let lean = [n.z, n.y, n.x].into_iter().find(|c| c.abs() > scale * 1e-9).unwrap_or(0.0);
        if lean < 0.0 {
            steps.reverse();
            for s in &mut steps {
                std::mem::swap(&mut s.from, &mut s.to);
            }
        }
    }
    Some(steps)
}

/// The radius law `spline` along the edges `picks` select, in one blend (decision 103): each
/// run of picked edges joined end to end takes the whole law over its length, from its end
/// nearest `start` (a closed loop: from its vertex nearest `start`, round as [`along_order`]
/// says, the law's end meeting its start there). Each edge's part is the law over its own span
/// of the run, measured on the edges as picked, so where two edges meet both take the radius
/// the law has at that point, and the order of the picks does not matter. Edges joined smoothly
/// take their part in one ask, as a tangent chain does ([`chain_law`]); a run of one tangent
/// chain is [`chain_law`]'s round. Picked edges that branch at a vertex each take the whole
/// law from their end nearest `start`. The result, and whether an ask held more than one edge.
pub(super) fn variable_along(body: &Body, picks: &[Vec3], start: Vec3, spline: &RadiusSpline) -> Result<(Body, bool)> {
    body.require_brep("fillet")?;
    if !start.is_finite() {
        return Err(KernelError::Invalid("the start point must be finite".into()));
    }
    let picked = resolve(body, picks)?;
    let next = crate::blend::unfinished_chain(body, picks, &picked.edges, &[])?;
    let brep = body.scx()?;
    let mut edges: Vec<AlongEdge> = Vec::with_capacity(picked.ids.len());
    for (i, &id) in picked.ids.iter().enumerate() {
        if edges.iter().any(|e| e.id == id) {
            continue;
        }
        let ends = brep.edge(id).ok_or_else(|| KernelError::Failed("variable fillet: an edge is not in the body".into()))?.ends();
        let index = picked.edges.get(i).copied().ok_or_else(|| KernelError::Failed("variable fillet: a pick took no edge".into()))?;
        let mid = picked.points.get(i).map(|p| Vec3::new(p[0], p[1], p[2])).unwrap_or(start);
        edges.push(AlongEdge { id, index, ends, mid });
    }
    let mut taken = vec![false; edges.len()];
    let mut asks: Vec<BlendAsk> = Vec::new();
    for seed in 0..edges.len() {
        if taken.get(seed) != Some(&false) {
            continue;
        }
        let group = joined(&edges, seed, &mut taken);
        match along_order(brep, &group, start) {
            Some(steps) => asks.extend(along_asks(body, brep, &steps, spline)?),
            None => {
                for e in &group {
                    let law = law(body, e.id, start, spline)?;
                    asks.push(BlendAsk { edges: vec![e.id], size: Size::law(law), section: Section::Circle });
                }
            }
        }
    }
    let chained = asks.iter().any(|a| a.edges.len() > 1);
    run(body, "variable fillet", false, &asks, &BlendOptions::default(), &[])
        .map(|(out, _)| (out, chained))
        .map_err(|err| crate::blend::noting_causes(err, next, body, &picked.edges))
}

/// The asks of one run of edges in order (`steps`): the law `spline` over the run's length,
/// each stretch of edges joined smoothly one ask with the law's part over its span.
fn along_asks(body: &Body, brep: &scx_brep::Brep, steps: &[Step], spline: &RadiusSpline) -> Result<Vec<BlendAsk>> {
    let mut lengths = Vec::with_capacity(steps.len());
    for s in steps {
        let edge = brep.edge(s.edge.id).ok_or_else(|| KernelError::Failed("variable fillet: an edge is not in the body".into()))?;
        let acc = scx_mass::RelAccuracy::new(1e-12).map_err(|e| KernelError::Failed(format!("variable fillet: an edge's length: {e}")))?;
        let length = crate::scx::with_cx(|cx| {
            let mut budget = cx.budget();
            scx_mass::edge_length(edge, acc, &mut budget, cx.stop)
        })
        .map_err(|e| KernelError::Failed(format!("variable fillet: an edge's length: {e}")))?
        .value;
        if !(length.is_finite() && length > 0.0) {
            return Err(KernelError::Failed("variable fillet: an edge has no length".into()));
        }
        lengths.push(length);
    }
    let total: f64 = lengths.iter().sum();
    // Stretches joined smoothly: an edge continues the one before when it is in that one's
    // tangent chain.
    let mut stretches: Vec<std::ops::Range<usize>> = Vec::new();
    let mut first = 0;
    for i in 1..=steps.len() {
        let smooth = match (steps.get(i - 1), steps.get(i)) {
            (Some(a), Some(b)) => crate::tangent_chain_edges(body, &[a.edge.mid])?.contains(&b.edge.index),
            _ => false,
        };
        if !smooth {
            stretches.push(first..i);
            first = i;
        }
    }
    let mut asks = Vec::with_capacity(stretches.len());
    let mut at = 0.0;
    for range in stretches {
        let length: f64 = lengths.get(range.clone()).map_or(0.0, |l| l.iter().sum());
        let a = if range.start == 0 { 0.0 } else { at / total };
        let b = if range.end == steps.len() { 1.0 } else { ((at + length) / total).min(1.0) };
        at += length;
        let part = if (a, b) == (0.0, 1.0) {
            spline.clone()
        } else {
            spline.slice(a, b).ok_or_else(|| KernelError::Failed("variable fillet: the law's part along an edge".into()))?
        };
        let run = steps.get(range).unwrap_or_default();
        let Some(head) = run.first() else { continue };
        let values: Vec<Length> = part.radii.iter().map(|&r| Length::from_mm(r)).collect();
        let law = EdgeLaw::bspline(Measure::Radius, LawRound::RollingBall, part.degree, &part.knots, &values, head.from)
            .map_err(|e| KernelError::Invalid(format!("variable fillet: the radius law: {e}")))?;
        asks.push(BlendAsk { edges: run.iter().map(|s| s.edge.id).collect(), size: Size::law(law), section: Section::Circle });
    }
    Ok(asks)
}

/// One radius law along the tangent chain `edges`, from its end nearest `start` to the
/// other (`scx_blend::blend` with the whole chain in one ask): each edge takes its share.
fn chain_law(body: &Body, edges: &[EdgeId], start: Vec3, spline: &RadiusSpline) -> Result<Body> {
    let brep = body.scx()?;
    // The chain's ends: the vertices only one of its edges has.
    let mut uses: Vec<(VertexId, usize)> = Vec::new();
    for &e in edges {
        let ends = brep.edge(e).ok_or_else(|| KernelError::Failed("variable fillet: an edge is not in the body".into()))?.ends();
        for v in ends {
            match uses.iter_mut().find(|(w, _)| *w == v) {
                Some((_, n)) => *n += 1,
                None => uses.push((v, 1)),
            }
        }
    }
    let far = |v: VertexId| brep.vertex(v).map_or(f64::INFINITY, |x| dist(v3(x.point()), start));
    let from =
        uses.iter().filter(|(_, n)| *n == 1).map(|(v, _)| *v).min_by(|a, b| far(*a).total_cmp(&far(*b))).ok_or_else(|| {
            KernelError::Invalid("variable fillet: a radius law runs along an open chain of edges, from one end to the other".into())
        })?;
    let values: Vec<Length> = spline.radii.iter().map(|&r| Length::from_mm(r)).collect();
    let law = EdgeLaw::bspline(Measure::Radius, LawRound::RollingBall, spline.degree, &spline.knots, &values, from)
        .map_err(|e| KernelError::Invalid(format!("variable fillet: the radius law: {e}")))?;
    // The edges in order along the chain from `from`; any left over are scx's to refuse.
    let mut chain: Vec<EdgeId> = Vec::with_capacity(edges.len());
    let mut at = from;
    while let Some(&(e, [a, b])) = edges
        .iter()
        .filter(|e| !chain.contains(e))
        .filter_map(|&e| brep.edge(e).map(|x| (e, x.ends())))
        .collect::<Vec<_>>()
        .iter()
        .find(|(_, [a, b])| *a == at || *b == at)
    {
        chain.push(e);
        at = if a == at { b } else { a };
    }
    chain.extend(edges.iter().filter(|e| !chain.contains(e)).copied().collect::<Vec<_>>());
    let asks = [BlendAsk { edges: chain, size: Size::law(law), section: Section::Circle }];
    run(body, "variable fillet", false, &asks, &BlendOptions::default(), &[]).map(|(out, _)| out)
}

#[cfg(test)]
mod corner_named_tests {
    use super::*;

    /// Picks of different styles that a later pass makes one corner of (scx PF5961) are refused by
    /// name at the refused vertex, with the style picked there and the picks that land on it, as
    /// the other corner refusals are (decision 93), so the window offers Use Auto there.
    #[test]
    fn a_disputed_corner_pick_is_named_at_its_vertex() {
        let body = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(20.0, 20.0, 20.0)).unwrap();
        let brep = body.scx().unwrap();
        let reach = pick_tolerance(&body);
        let at = |p: Vec3| nearest_vertex(brep, reach, p).unwrap();
        let (origin, far) = (Vec3::new(0.0, 0.0, 0.0), Vec3::new(20.0, 0.0, 0.0));
        let e = InsertError::CornerPick {
            vertex: at(origin),
            why: scx_blend::CornerPickWhy::Disputed {
                corner: scx_blend::CornerChoice::Setback,
                other: at(far),
                other_corner: scx_blend::CornerChoice::RollingBall,
            },
        };
        let named = corner_style_named(brep, reach, &[far, origin], &e, refusal(brep, "fillet", false, &e));
        let place = named.location().unwrap_or_else(|| panic!("no place: {named}"));
        let want = crate::CornerStyleRefusal {
            name: "blend_corner_pick_disputed".into(),
            style: solidcraft_kernel_api::modelling::CornerStyle::Setback,
            vertex: [0.0, 0.0, 0.0],
            picks: vec![1],
        };
        assert_eq!(place.corner, Some(want), "{named}");
        assert_eq!(place.point, Some([0.0, 0.0, 0.0]));
        assert!(named.to_string().contains("(the corner at (0.000, 0.000, 0.000))"), "{named}");
    }
}

#[cfg(test)]
mod own_rounds_tests {
    use super::*;

    /// #34474 review: after a blend with the rounds a move carried to a copy failed, the copy's own
    /// rounds are tried, but not after a stop, nor where they would only make the same blend again.
    /// Where both fail, the refusal is the one that names the larger size that fits, else the copy's
    /// own; a size that is not under the one asked for names nothing. The copy's own refusal as
    /// input does not replace a failure the callers go on from.
    #[test]
    fn a_failed_blend_with_carried_rounds_is_tried_with_the_copys_own_unless_stopped() {
        let large = |r: f64| KernelError::TooLarge(format!("too large; {}", crate::blend::largest_fit_note("radius", r)).into());
        let open = || KernelError::Failed("not a closed solid".into());
        let corner = || KernelError::Invalid("a corner of this kind".into());
        assert_eq!(else_own(open(), &[4.0], || true, || Ok(3_u8)), Ok(3));

        let never = || -> Result<u8> { panic!("tried again") };
        let spent = KernelError::Stopped("the work budget ran out".into());
        assert_eq!(else_own(spent.clone(), &[4.0], || true, never), Err(spent.clone()));
        assert_eq!(else_own(open(), &[4.0], || false, never), Err(open()));
        let stop = crate::stop::Stop::new();
        stop.stop();
        assert_eq!(stop.within(|| else_own(open(), &[4.0], || true, never)), Err(open()));

        for (carried, own, said) in [
            (large(2.5), corner(), large(2.5)),
            (large(2.5), large(1.5), large(2.5)),
            (large(1.5), large(2.5), large(2.5)),
            (open(), large(1.5), large(1.5)),
            (corner(), open(), open()),
            (open(), corner(), open()),
            (large(5.0), open(), open()),
            (large(2.5), spent.clone(), spent),
        ] {
            assert_eq!(else_own(carried, &[4.0, 6.0], || true, || Err::<u8, _>(own)), Err(said));
        }
    }
}
