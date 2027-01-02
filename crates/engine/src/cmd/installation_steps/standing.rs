//! What holds each group of parts between two steps: the contacts that are there, balanced
//! against the weights ([`cad_geom::standing::standing`]), and why it can't be told where the
//! contacts don't say.

use cad_geom::standing::{Held, Load, Patch, Push, Standing, standing};

use super::sequence::{On, Sequence, State};
use super::site::{GROUND, Site, pieces};
use super::{Result, stop_if_cancelled};
use crate::schema::installation_steps::{ContactKind, GroupStanding, GroupState, HeldBy, StepContact};

/// A mass (kg) for parts whose own is not known, so that what they rest on can still be judged.
const NO_MASS: f64 = 1e-6;

/// What a group rests on or carries.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    /// A fixture, a held part or a support: it bears anything.
    Fixed,
    Group(usize),
}

/// A flat or given contact between two parts, pushing `on`.
struct Contact {
    /// The part it pushes.
    on: usize,
    by: By,
    kind: ContactKind,
    patch: Patch,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum By {
    Ground,
    Part(usize),
    Support(usize),
}

/// How everything is held: the groups that are free to move.
pub(super) struct Picture {
    pub groups: Vec<Group>,
}

pub(super) struct Group {
    pub parts: Vec<usize>,
    pub row: GroupStanding,
}

/// The parts in place, the temporary supports' own included.
fn there(plan: &Sequence, state: &State) -> Vec<bool> {
    let mut all = state.here.clone();
    for p in plan.prop_parts(state) {
        if let Some(there) = all.get_mut(p) {
            *there = true;
        }
    }
    all
}

/// Whether the call gives the contact of parts `a` and `b`, so that none is read off them.
fn is_given(plan: &Sequence, a: usize, b: usize) -> bool {
    plan.given.iter().any(|g| {
        let rests = |part: usize, on: usize| g.part.contains(&part) && g.on.iter().any(|x| is_on(plan, *x, on));
        rests(a, b) || rests(b, a)
    })
}

/// The flat contacts of part `a` with part `b`, pushing `a`.
fn between(site: &mut Site, plan: &Sequence, a: usize, b: usize) -> Vec<Contact> {
    if is_given(plan, a, b) {
        return Vec::new();
    }
    let mut out = Vec::new();
    for (x, y) in site.near(a, b) {
        let Ok(flat) = site.flat(x, y) else { continue };
        out.extend(flat.iter().map(|patch| Contact { on: a, by: By::Part(b), kind: ContactKind::Flat, patch: patch.clone() }));
    }
    out
}

fn is_on(plan: &Sequence, on: On, part: usize) -> bool {
    match on {
        On::Ground => false,
        On::Part(p) => p == part,
        On::Support(s) => plan.supports.get(s).is_some_and(|s| s.parts.contains(&part)),
    }
}

/// The contacts given by hand that are there.
fn by_hand(plan: &Sequence, state: &State) -> Vec<Contact> {
    let mut out = Vec::new();
    for g in &plan.given {
        let Some(on) = g.part.iter().copied().find(|p| state.here.get(*p) == Some(&true)) else { continue };
        let by = g.on.iter().find_map(|x| match x {
            On::Ground => Some(By::Ground),
            On::Part(p) => (state.here.get(*p) == Some(&true)).then_some(By::Part(*p)),
            On::Support(s) => (state.props.get(*s) == Some(&true)).then_some(By::Support(*s)),
        });
        if let Some(by) = by {
            out.push(Contact { on, by, kind: ContactKind::Given, patch: Patch::up(g.points.clone()) });
        }
    }
    out
}

/// The name a contact's other side has in the reply: a temporary support goes by its own.
fn by_name(site: &Site, plan: &Sequence, by: By) -> String {
    match by {
        By::Ground => GROUND.into(),
        By::Part(p) => part_name(site, plan, p),
        By::Support(s) => plan.supports.get(s).map(|s| s.name.clone()).unwrap_or_default(),
    }
}

pub(super) fn part_name(site: &Site, plan: &Sequence, part: usize) -> String {
    plan.supports.iter().find(|s| s.parts.contains(&part)).map_or_else(|| site.label(part), |s| s.name.clone())
}

/// Every group that can move, and what holds it.
pub(super) fn picture(site: &mut Site, plan: &Sequence, state: &State) -> Result<Picture> {
    let all = there(plan, state);
    let props: Vec<usize> = plan.prop_parts(state).collect();
    let bears = |p: &usize| {
        props.contains(p)
            || state.held.get(*p).is_some_and(Option::is_some)
            || plan.roles.get(*p) == Some(&crate::schema::installation_steps::PartRole::Fixture)
    };
    let groups: Vec<Vec<usize>> = pieces(&all, &state.ties).into_iter().filter(|piece| !piece.iter().any(bears)).collect();
    let mut side = vec![Side::Fixed; all.len()];
    for (g, piece) in groups.iter().enumerate() {
        for p in piece {
            if let Some(s) = side.get_mut(*p) {
                *s = Side::Group(g);
            }
        }
    }
    let of = |p: usize| side.get(p).copied().unwrap_or(Side::Fixed);
    let index = |s: Side| match s {
        Side::Fixed => None,
        Side::Group(g) => Some(g),
    };
    // The contacts between things that can move against each other.
    let mut contacts = by_hand(plan, state);
    let parts: Vec<usize> = (0..all.len()).filter(|p| all.get(*p) == Some(&true)).collect();
    for (i, a) in parts.iter().enumerate() {
        for b in parts.iter().skip(i + 1).filter(|b| of(*a) != of(**b)) {
            stop_if_cancelled()?;
            contacts.extend(between(site, plan, *a, *b));
        }
    }
    let other = |by: By| match by {
        By::Part(p) => of(p),
        By::Ground | By::Support(_) => Side::Fixed,
    };
    let ends: Vec<(Side, Side)> = contacts.iter().map(|c| (of(c.on), other(c.by))).collect();
    let pushes: Vec<Push> =
        contacts.iter().zip(&ends).filter(|(_, (a, b))| a != b).flat_map(|(c, (a, b))| c.patch.pushes(index(*a), index(*b))).collect();
    // The weights.
    let masses: Vec<Option<(f64, [f64; 3])>> = groups.iter().map(|g| together(site, g)).collect();
    let loads: Vec<Load> = groups
        .iter()
        .zip(&masses)
        .map(|(g, m)| {
            let (mass, centre) = m.unwrap_or_else(|| (NO_MASS, middle(site, g)));
            Load { centre, mass }
        })
        .collect();
    let held: Option<Vec<Held>> = standing(&loads, &pushes, &mut site.effort);
    stop_if_cancelled()?;
    // What each group is connected to through contacts that are there.
    let mut near: Vec<Vec<Side>> = vec![Vec::new(); groups.len()];
    let mut rests: Vec<Vec<String>> = vec![Vec::new(); groups.len()];
    for (c, (a, b)) in contacts.iter().zip(&ends).filter(|(_, (a, b))| a != b) {
        for (one, two) in [(a, b), (b, a)] {
            if let Side::Group(g) = one
                && let Some(near) = near.get_mut(*g)
            {
                near.push(*two);
            }
        }
        // The one pushed up rests on the other.
        let (up, name) = if c.patch.normal[2] >= 0.0 { (a, by_name(site, plan, c.by)) } else { (b, part_name(site, plan, c.on)) };
        if let Side::Group(g) = up
            && c.patch.normal[2].abs() > 1e-9
            && let Some(rests) = rests.get_mut(*g)
            && !rests.contains(&name)
        {
            rests.push(name);
        }
    }
    let mut out: Vec<Group> = Vec::new();
    for (g, piece) in groups.iter().enumerate() {
        let of = held.as_ref().and_then(|h| h.get(g));
        let own = masses.get(g).copied().flatten();
        let (state_now, why) = match of.map(|h| h.standing) {
            None => (GroupState::Unresolved, vec!["there are too many contacts to weigh up".to_string()]),
            Some(Standing::Stands) => (GroupState::Stands, Vec::new()),
            Some(Standing::ByFrictionOnly) => {
                (GroupState::Unresolved, vec!["its contacts hold it only if there is friction, which is not judged".to_string()])
            }
            Some(Standing::Falls) => (GroupState::Falls, Vec::new()),
        };
        let names = |parts: &[usize]| parts.iter().map(|p| site.label(*p)).collect::<Vec<_>>();
        let mut row = GroupStanding {
            parts: names(piece),
            state: state_now,
            margin_mm: of.and_then(|h| h.margin),
            mass_kg: own.map(|(mass, _)| mass),
            center_of_mass_mm: of.filter(|_| own.is_some()).map(|h| h.centre),
            rests_on: rests.get(g).cloned().unwrap_or_default(),
            carries: of.iter().flat_map(|h| &h.carries).filter_map(|c| groups.get(*c)).flat_map(|c| names(c)).collect(),
            lost: Vec::new(),
            not_fastened_to: Vec::new(),
            with_support: Vec::new(),
            why,
        };
        if own.is_none() {
            row.state = GroupState::Unresolved;
            row.margin_mm = None;
            let unknown: Vec<usize> = piece.iter().copied().filter(|p| site.atoms.get(*p).is_some_and(|a| a.mass.is_none())).collect();
            let of = if unknown.is_empty() || unknown.len() == piece.len() {
                "its mass".into()
            } else {
                format!("the mass of {}", names(&unknown).join(", "))
            };
            row.why.push(format!("{of} is not known: no closed body with a mass"));
        }
        out.push(Group { parts: piece.clone(), row });
    }
    doubts(site, plan, state, &parts, &mut out, &near)?;
    Ok(Picture { groups: out })
}

/// What can keep a group from being told: contacts that are not flat or can't be read, joints that
/// move, and touching another group that is undecided itself, in `near` or by one of those.
fn doubts(site: &mut Site, plan: &Sequence, state: &State, parts: &[usize], groups: &mut [Group], near: &[Vec<Side>]) -> Result<()> {
    let of = |groups: &[Group], p: usize| groups.iter().position(|g| g.parts.contains(&p));
    let mut links: Vec<(usize, usize)> = Vec::new();
    for (g, near) in near.iter().enumerate() {
        links.extend(near.iter().filter_map(|s| if let Side::Group(h) = s { Some((g, *h)) } else { None }));
    }
    for g in 0..groups.len() {
        let Some(group) = groups.get(g).filter(|g| g.row.state == GroupState::Falls) else { continue };
        let mut why: Vec<String> = Vec::new();
        let mut doubt = |with: usize, told: String| {
            links.extend(of(groups, with).map(|h| (g, h)));
            if !why.contains(&told) {
                why.push(told);
            }
        };
        let inside = |p: usize| group.parts.contains(&p);
        for (a, b) in group.parts.iter().flat_map(|a| parts.iter().map(move |b| (*a, *b))).filter(|(a, b)| !inside(*b) && !is_given(plan, *a, *b)) {
            stop_if_cancelled()?;
            let name = part_name(site, plan, b);
            for (x, y) in site.near(a, b) {
                match site.touches_otherwise(x, y) {
                    Ok(true) => doubt(b, format!("it also touches {name} where the contact is not flat, and what that bears is not worked out")),
                    Ok(false) => {}
                    Err(e) => doubt(b, format!("its contact with {name} could not be read: {e}")),
                }
            }
        }
        for (a, b, name) in state.joints.iter().filter_map(|j| site.moving.get(*j)).filter(|(a, b, _)| inside(*a) != inside(*b)) {
            let other = if inside(*a) { *b } else { *a };
            doubt(other, format!("the joint `{name}` with {} may hold it, and what a joint that moves holds is not worked out", site.label(other)));
        }
        if let Some(group) = groups.get_mut(g).filter(|_| !why.is_empty()) {
            group.row.state = GroupState::Unresolved;
            group.row.why = why;
        }
    }
    // What touches an undecided group may carry some of its weight, or lean on it.
    let mut changed = true;
    while changed {
        changed = false;
        for (a, b) in links.iter().flat_map(|(a, b)| [(*a, *b), (*b, *a)]) {
            let Some(on) = groups.get(b).filter(|g| g.row.state == GroupState::Unresolved).map(|g| g.row.parts.join(", ")) else { continue };
            if let Some(group) = groups.get_mut(a).filter(|g| g.row.state != GroupState::Unresolved) {
                group.row.state = GroupState::Unresolved;
                group.row.why.push(format!("it touches {on}, which is undecided, so what it carries is not known"));
                changed = true;
            }
        }
    }
    // One that no chain of contacts joins to anything that bears is free.
    let mut joined: Vec<bool> = near.iter().map(|n| n.contains(&Side::Fixed)).collect();
    let mut grew = true;
    while grew {
        grew = false;
        for (a, b) in links.iter().flat_map(|(a, b)| [(*a, *b), (*b, *a)]) {
            if joined.get(b) == Some(&true)
                && let Some(j) = joined.get_mut(a).filter(|j| !**j)
            {
                *j = true;
                grew = true;
            }
        }
    }
    for (group, joined) in groups.iter_mut().zip(joined) {
        match group.row.state {
            GroupState::Falls if !joined => group.row.state = GroupState::Free,
            GroupState::Unresolved => group.row.margin_mm = None,
            _ => {}
        }
    }
    Ok(())
}

/// The mass and centre of mass of parts taken as one: none when that of any of them is not known.
fn together(site: &Site, parts: &[usize]) -> Option<(f64, [f64; 3])> {
    use crate::cmd::mass_properties::MassBody;
    let own = |p: &usize| site.atoms.get(*p)?.mass.map(|(mass, center)| MassBody { mass, center: center.into(), inertia: None });
    let own: Vec<MassBody> = parts.iter().map(own).collect::<Option<_>>()?;
    MassBody::combine(&own).map(|m| (m.mass, m.center.into()))
}

/// The middle of the parts' boxes.
fn middle(site: &Site, parts: &[usize]) -> [f64; 3] {
    let bodies = parts.iter().filter_map(|p| site.atoms.get(*p)).flat_map(|a| &a.bodies);
    let bounds = bodies.filter_map(|b| site.bodies.get(*b)).fold(solidcraft_geom::Aabb3::EMPTY, |all, b| all.union(&b.bounds));
    bounds.center().into()
}

fn row(site: &Site, plan: &Sequence, c: &Contact) -> StepContact {
    let bounds = c.patch.bounds();
    StepContact {
        part: part_name(site, plan, c.on),
        on: by_name(site, plan, c.by),
        kind: c.kind,
        min: Some(bounds.min.into()),
        max: Some(bounds.max.into()),
    }
}

/// The contacts given by hand that are there, for the reply.
pub(super) fn given_rows(site: &Site, plan: &Sequence, state: &State) -> Vec<StepContact> {
    by_hand(plan, state).iter().map(|c| row(site, plan, c)).collect()
}

/// The contacts of `parts` with everything else in place, for the reply, and the hand on them.
pub(super) fn contacts_of(site: &mut Site, plan: &Sequence, state: &State, parts: &[usize]) -> Result<Vec<StepContact>> {
    let all = there(plan, state);
    let mine = |p: usize| parts.contains(&p);
    let mut out: Vec<StepContact> = Vec::new();
    for c in by_hand(plan, state) {
        let by = match c.by {
            By::Part(p) => mine(p),
            By::Support(s) => plan.supports.get(s).is_some_and(|s| s.parts.iter().any(|p| mine(*p))),
            By::Ground => false,
        };
        if mine(c.on) != by {
            out.push(row(site, plan, &c));
        }
    }
    for a in parts.iter().filter(|a| all.get(**a) == Some(&true)) {
        for b in (0..all.len()).filter(|b| all.get(*b) == Some(&true) && !mine(*b)) {
            stop_if_cancelled()?;
            let flat = between(site, plan, *a, b);
            if flat.is_empty() && !is_given(plan, *a, b) {
                let touch = site.near(*a, b).into_iter().any(|(x, y)| site.touches_otherwise(x, y) == Ok(true));
                if touch {
                    let names = (part_name(site, plan, *a), part_name(site, plan, b));
                    out.push(StepContact { part: names.0, on: names.1, kind: ContactKind::Other, min: None, max: None });
                }
            }
            out.extend(flat.iter().map(|c| row(site, plan, c)));
        }
    }
    for (p, hold) in parts.iter().filter_map(|p| Some((*p, state.held.get(*p).copied().flatten()?))) {
        if hold.by == HeldBy::Hand {
            out.push(StepContact { part: site.label(p), on: "hand".into(), kind: ContactKind::Hold, min: None, max: None });
        }
    }
    Ok(out)
}
