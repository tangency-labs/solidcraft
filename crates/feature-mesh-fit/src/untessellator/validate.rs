//! VALIDATOR: checks a painted part for what is wrong besides deviation. Each issue is a bug (the painting
//! contradicts itself) or a warning (it is probably not what a CAD model has). Deviation is measured by
//! deviation.rs; its likely-wrong groups are reported here too, so one list holds everything to look at.
//!
//! Bugs:
//! - `owner`: a facet's owner and its group's facet list disagree, or a facet is in two groups.
//! - `same-surface-edge`: two groups of one supergroup share an edge. They lie on one surface and touch, so they are
//!   one face: joining them was missed.
//!
//! Warnings:
//! - `unpainted`: facets in no group.
//! - `split`: a group in pieces that share no edge (a CAD face is one piece).
//! - `sliver`: a group of at most SLIVER facets.
//! - `same-surface-neighbour`: two touching groups, not one supergroup, where one's surface holds the other within
//!   the tolerance (Mesh::exact): probably one face.
//! - `likely-wrong`: a group further than DOUBT_DEV x the diagonal from its surface, or twice the tolerance when
//!   that is more (deviation::doubt_rel).

use super::deviation::{Deviation, Verdict};
use super::mesh::Mesh;
use super::paint::Painted;
use super::supergroup::holds;
use solidcraft_math::sort::SliceSort as _;
use std::collections::BTreeMap;

/// Groups of at most this many facets are slivers.
pub const SLIVER: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Bug,
    Warning,
}

impl Severity {
    pub fn name(self) -> &'static str {
        match self {
            Severity::Bug => "bug",
            Severity::Warning => "warning",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Issue {
    pub severity: Severity,
    /// The check's name (module docs).
    pub check: &'static str,
    /// The groups concerned, ascending.
    pub groups: Vec<usize>,
    pub message: String,
}

/// Every issue of the painted part: bugs first, then by check and groups.
pub fn validate(mesh: &Mesh, p: &Painted, dev: &Deviation) -> Vec<Issue> {
    let mut out = Vec::new();
    let mut issue = |severity, check, groups: Vec<usize>, message: String| out.push(Issue { severity, check, groups, message });

    // owner and the groups' facet lists agree, every facet once
    let mut seen = vec![usize::MAX; mesh.count];
    for g in &p.groups {
        for &t in &g.tris {
            if seen[t] != usize::MAX {
                issue(Severity::Bug, "owner", vec![seen[t], g.id], format!("facet {t} is in groups {} and {}", seen[t], g.id));
            }
            seen[t] = g.id;
            if p.owner[t] != g.id as i64 {
                issue(Severity::Bug, "owner", vec![g.id], format!("facet {t} is in group {} but owned by {}", g.id, p.owner[t]));
            }
        }
    }
    let unpainted: Vec<usize> = (0..mesh.count).filter(|&t| seen[t] == usize::MAX).collect();
    if !unpainted.is_empty() {
        issue(Severity::Warning, "unpainted", vec![], format!("{} facets in no group", unpainted.len()));
    }

    // touching pairs of groups and the edges they share
    let mut touch: BTreeMap<(usize, usize), (usize, f64)> = BTreeMap::new();
    for t in 0..mesh.count {
        for e in &mesh.adjacency[t] {
            let (a, b) = (seen[t], seen[e.neighbor]);
            if e.neighbor > t && a != b && a != usize::MAX && b != usize::MAX {
                let x = touch.entry((a.min(b), a.max(b))).or_insert((0, 0.0));
                x.0 += 1;
                x.1 = x.1.max(e.angle);
            }
        }
    }
    let tol = mesh.exact();
    for (&(a, b), &(edges, steepest)) in &touch {
        let (ga, gb) = (&p.groups[a], &p.groups[b]);
        match (ga.supergroup, gb.supergroup) {
            (Some(x), Some(y)) if x == y => issue(
                Severity::Bug,
                "same-surface-edge",
                vec![a, b],
                format!(
                    "groups {a} and {b} of supergroup {x} ({}) share {edges} edges (steepest {steepest:.1} deg): one surface, one face",
                    p.supergroups[x].kind().name()
                ),
            ),
            _ => {
                let on = |g: &super::paint::Group, h: &super::paint::Group| {
                    g.fit.is_some_and(|f| g.max_deviation <= tol && holds(&h.tris, mesh, &f.surface, tol))
                };
                if on(ga, gb) || on(gb, ga) {
                    issue(
                        Severity::Warning,
                        "same-surface-neighbour",
                        vec![a, b],
                        format!("groups {a} and {b} share {edges} edges (steepest {steepest:.1} deg) and one surface holds both exactly"),
                    );
                }
            }
        }
    }

    for g in &p.groups {
        if g.tris.len() <= SLIVER {
            issue(Severity::Warning, "sliver", vec![g.id], format!("group {} has {} facets", g.id, g.tris.len()));
        }
        let pieces = mesh.parts(&g.tris).len();
        if pieces > 1 {
            issue(Severity::Warning, "split", vec![g.id], format!("group {} is in {pieces} pieces", g.id));
        }
        if dev.groups.get(g.id).is_some_and(|d| d.verdict == Verdict::Off) {
            issue(
                Severity::Warning,
                "likely-wrong",
                vec![g.id],
                format!("group {} is {:.2e} x the diagonal from its surface", g.id, dev.groups[g.id].max_rel),
            );
        }
    }
    out.sort_by_erased(|x, y| (x.severity, x.check, &x.groups).cmp(&(y.severity, y.check, &y.groups)));
    out
}

/// Issue counts per severity: (bugs, warnings).
pub fn counts(issues: &[Issue]) -> (usize, usize) {
    let bugs = issues.iter().filter(|i| i.severity == Severity::Bug).count();
    (bugs, issues.len() - bugs)
}
