//! Support selection is a draft until Section Analysis applies its usual command.
//! The existing multiple picks still define the cut. One exact support carries that
//! frame, so the other picks need not be features of the same component.
use super::{Dialog, Field, Kind, Plane, Sel, Session, ToolBody, Vec3, json, render, sels};
use solidcraft_engine::{
    doc::{self, Mat, SavedSectionPlane, saved_sections::SectionSupport},
    geom::prelude::*,
    schema::section::SectionReference as Pick,
};

#[derive(Clone, Debug)]
pub(super) struct Binding {
    pick: Pick,
    support: SectionSupport,
    frame: Mat,
    lost_offset: Option<String>,
}

fn pick_of(s: &Session, item: &Sel) -> Option<Pick> {
    match item {
        Sel::Plane { name, feature } | Sel::Axis { name, feature } => {
            let f = match feature {
                Some(id) => s.doc.feature(*id)?,
                None if !matches!(name.as_str(), "X" | "Y" | "Z" | "XY" | "XZ" | "YZ") => s.doc.find_feature(name)?,
                _ => return None,
            };
            Some(Pick::Construction { feature: f.id, path: s.doc.first_placed_path(f.component) })
        }
        Sel::Face { body, index, .. } => Some(Pick::Face { body: body.clone(), face: *index }),
        Sel::Edge { body, index, .. } => Some(Pick::Edge { body: body.clone(), edge: *index }),
        _ => None,
    }
}

fn binding(s: &Session, pick: Pick) -> Option<Binding> {
    let (support, frame) = s.section_support(&pick)?;
    Some(Binding { pick, support, frame, lost_offset: None })
}

fn set_frame(d: &mut Dialog, frame: Plane, pivot: Option<Vec3>, source: Binding) {
    let Kind::Section { placement, .. } = &mut d.kind else { return };
    placement.frame = Some(frame);
    placement.follow = Some(source);
    placement.reattach = false;
    placement.target = 0;
    placement.xy = None;
    d.error = None;
    d.extra.insert("plane".into(), json!({"origin":frame.origin,"normal":frame.normal()}));
    d.extra.remove("pivot");
    if let Some(p) = pivot {
        super::set_pivot(d, p);
    }
    if let Some(input) = d.inputs.first_mut() {
        input.items.clear();
    }
    super::sync_list(d);
}

pub(in crate::dialogs) fn restore(s: &Session, d: &mut Dialog, saved: u64, plane: &SavedSectionPlane) {
    let Some(a) = &plane.attachment else { return };
    let pick = Pick::Saved { saved, plane: plane.id };
    let kept = s.kept_length_text(&a.offset, "mm");
    let source = Binding { pick, support: a.support.clone(), frame: a.last_support, lost_offset: a.stale.then(|| kept.clone()) };
    // A matching draft still has the unturned frame and the editable angle expressions.
    if !a.stale
        && let Kind::Section { placement, .. } = &mut d.kind
        && placement.follow.as_ref().is_some_and(|old| old.support == a.support && old.frame == a.last_support)
    {
        placement.follow = Some(source);
        return;
    }
    let Some((frame, pivot)) = a.placed(&a.last_support) else { return };
    let Kind::Section { offset, flip, rx, ry, .. } = &mut d.kind else { return };
    // If the support vanished, even a changed (or now invalid) parameter must
    // not move the display snapshot when editing or detaching it.
    *offset = if a.stale {
        let depth = cad_geom::affine::distance_along(plane.origin.into(), frame.normal().into(), frame.origin.into());
        crate::length_input::model(&s.doc, depth)
    } else {
        kept
    };
    *flip = a.flip;
    *rx = "0 deg".into();
    *ry = "0 deg".into();
    set_frame(d, frame, pivot, source);
}

fn replacement(s: &Session, d: &Dialog, next: &Binding) -> Option<(Plane, Option<Vec3>)> {
    let Kind::Section { placement, .. } = &d.kind else { return None };
    let pivot = super::super::section_pivot(d);
    if placement.keep_world {
        return Some((super::base(s, d, false).ok()?, pivot));
    }
    let Some(old) = &placement.follow else {
        return Some((doc::map_plane(&next.frame, &Plane::named("XY")?)?, None));
    };
    let base = super::base(s, d, false).ok()?;
    let delta = doc::mat_mul(&next.frame, &doc::mat_inverse(&old.frame)?);
    Some((doc::map_plane(&delta, &base)?, pivot.map(|p| doc::apply_point(&delta, p))))
}

pub(super) fn ghost(s: &Session, d: &Dialog, item: &Sel) -> Option<Plane> {
    let next = binding(s, pick_of(s, item)?)?;
    replacement(s, d, &next).map(|p| p.0)
}

/// Hover and click must use the same distance. A fixed world plane has no
/// local distance. A lost support remembers its original expression.
pub(super) fn replacement_offset(placement: &super::Placement) -> Option<&str> {
    if placement.keep_world {
        return None;
    }
    match &placement.follow {
        Some(old) => old.lost_offset.as_deref(),
        None => Some("0 mm"),
    }
}

fn replace(s: &Session, d: &mut Dialog, pick: Option<Pick>) {
    if let Some(next) = pick.and_then(|p| binding(s, p))
        && let Some((frame, pivot)) = replacement(s, d, &next)
    {
        if let Kind::Section { placement, offset, .. } = &mut d.kind
            && let Some(expression) = replacement_offset(placement)
        {
            *offset = expression.to_owned();
        }
        set_frame(d, frame, pivot, next);
    } else {
        d.error = Some(tr!("section.pick_support").into());
    }
}

pub(super) fn pick(s: &Session, d: &mut Dialog, item: &Sel) {
    replace(s, d, pick_of(s, item));
}

pub(in crate::dialogs) fn params(app: &super::SolveApp, d: &Dialog, cut: Plane, p: &mut serde_json::Value) -> Result<(), String> {
    let Kind::Section { placement, .. } = &d.kind else { return Ok(()) };
    if placement.reattach {
        return Err(tr!("section.pick_support").into());
    }
    if let Some(source) = &placement.follow {
        // Known by a saved section that was deleted since, the support is picked by itself (#46082).
        let own = match &source.pick {
            Pick::Saved { saved, plane } if app.session.saved_section_plane(*saved, *plane).is_none() => {
                app.session.section_support_pick(&source.support)
            }
            _ => None,
        };
        let pick = own.as_ref().unwrap_or(&source.pick);
        // The model may have changed since the pick. Refuse an index which
        // now denotes a different face, edge or copy before saving the draft.
        if source.lost_offset.is_some()
            || !app
                .session
                .section_support(pick)
                .is_some_and(|(current, frame)| (own.is_some() || current == source.support) && frame == source.frame)
        {
            return Err(tr!("section.stale").into());
        }
        p["follow"] = json!(pick);
        p["x_direction"] = json!(cut.x);
        if let Some(pivot) = super::super::section_pivot(d).or_else(|| super::section_shown(app, d).map(|(p, _)| p)) {
            p["pivot"] = json!(pivot);
        }
    }
    Ok(())
}

pub(super) fn follow(s: &Session, d: &mut Dialog) {
    let source = sels(d, 0).iter().find_map(|sel| pick_of(s, sel)).and_then(|pick| binding(s, pick));
    let Kind::Section { placement, .. } = &mut d.kind else { return };
    placement.reattach = source.is_none();
    placement.follow = source;
    placement.target = 0;
    d.error = None;
}

pub(in crate::dialogs) fn detach(d: &mut Dialog) {
    let Kind::Section { placement, .. } = &mut d.kind else { return };
    placement.follow = None;
    placement.reattach = false;
    placement.keep_world = false;
    d.error = None;
}

pub(super) fn rows(s: &Session, d: &mut Dialog, host: &mut impl ToolBody) {
    let Kind::Section { placement, .. } = &d.kind else { return };
    if placement.follow.is_none() && !placement.reattach {
        if d.extra.contains_key("plane") || sels(d, 0).iter().any(|i| pick_of(s, i).is_some()) {
            let mut mode = 0;
            render(
                host,
                [Field::segments(
                    "section_binding",
                    "section.binding",
                    &mut mode,
                    &["section.fixed", "section.follow"],
                    &["section:fixed", "section:follow"],
                )],
            );
            if mode == 1 {
                follow(s, d);
            }
        }
        return;
    }
    if let Some(source) = &placement.follow {
        let label = format!("{} · {}", tr!("section.follow"), s.section_support_label(&source.support));
        render(host, [Field::hint("section_source", &label)]);
        if source.lost_offset.is_some() {
            render(host, [Field::warning("section_stale", tr!("section.stale"))]);
        }
        if matches!(source.support.geometry, doc::saved_sections::SectionGeometry::Plane | doc::saved_sections::SectionGeometry::Axis)
            && source.lost_offset.is_none()
            && let Some(paths) = s.doc.component_placement_paths(source.support.component)
            && paths.len() > 1
            && let Some(current) = paths.iter().position(|p| p == &source.support.path)
        {
            let labels: Vec<_> = paths
                .iter()
                .map(|path| {
                    path.iter()
                        .filter_map(|id| s.doc.occurrences.iter().find(|o| o.id == *id).map(|o| o.name.as_str()))
                        .collect::<Vec<_>>()
                        .join(" / ")
                })
                .collect();
            let mut index = current;
            render(host, [Field::choice("section_instance", "section.instance", &mut index, &labels.iter().map(String::as_str).collect::<Vec<_>>())]);
            if index != current
                && let Some(path) = paths.get(index)
            {
                replace(s, d, Some(Pick::Construction { feature: source.support.feature, path: path.clone() }));
                return;
            }
        }
    }
    let Kind::Section { placement, .. } = &mut d.kind else { return };
    let (mut change, mut fixed) = (false, false);
    if placement.reattach {
        render(
            host,
            [
                Field::hint("section_pick_support", tr!("section.pick_support")),
                Field::toggle("section_keep_world", "section.keep_world", &mut placement.keep_world),
            ],
        );
    } else {
        render(host, [Field::action("section_reattach", "section.reattach", true, &mut change)]);
    }
    render(host, [Field::action("section_detach", "section.detach", true, &mut fixed)]);
    if change {
        placement.reattach = true;
        placement.target = 0;
        d.error = None;
    } else if fixed {
        detach(d);
    }
}
