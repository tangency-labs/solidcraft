//! The weld check's vent and drain holes (#24180 W70, [`solidcraft_feature_weld::weld_vents`]): of the welded parts the
//! user marked as hot dip galvanised by their finish. Joining a large weldment is slow, so they are read only when the
//! user asks, on a thread of its own that he can stop, and what was read stays until a part or a bead changes.
use super::{WeldBeads, members};
use crate::Session;
use crate::schema::weld_check::WeldVents;
use solidcraft_doc::Document;
use solidcraft_feature_holes::hole_stacks_data::{Lone, Options};
use solidcraft_feature_holes::hole_stacks_route::hole_stacks;
use solidcraft_feature_weld::weld_grade::{Finding, Grade};
use solidcraft_feature_weld::weld_vents::{Bore, hot_dip, overlaps, spaces};
use solidcraft_kernel::{Body, Stop};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, Weak};

/// What was found, each with the weld it is told of.
type Rows = Arc<[(u64, Finding)]>;

/// The galvanised weldments as they were last looked at, and what was read of them.
pub(super) struct Vents {
    of: Arc<[Weldment]>,
    rows: Option<Rows>,
    reading: Option<Reading>,
}

/// A reading that goes on. It stops when this is let go of: the user stopped it, a part or a bead changed, or the
/// design was closed.
struct Reading(Stop);

impl Drop for Reading {
    fn drop(&mut self) {
        self.0.stop();
    }
}

/// Galvanised parts joined by welds, the beads that join them, and each weld with the places of its parts.
#[derive(Default)]
struct Weldment {
    parts: Vec<(String, Body)>,
    beads: Vec<Body>,
    welds: Vec<(u64, BTreeSet<usize>)>,
}

/// Whether the finish of component `id` is hot dip galvanising: its own, else that of the component it stands in, at
/// last the design's.
fn galvanised(doc: &Document, mut id: u64) -> bool {
    // (no more steps than components: a file may hold a circle of them)
    for _ in 0..=doc.components.len() {
        let Some(component) = doc.components.iter().find(|c| c.id == id) else { break };
        let own = component.metadata.finish().or_else(|| component.properties.get("finish").map(String::as_str));
        if let Some(finish) = own.filter(|finish| !finish.trim().is_empty()) {
            return hot_dip(finish);
        }
        id = component.parent;
    }
    doc.metadata.finish().is_some_and(hot_dip)
}

/// A weld's id, its parts' names and its beads.
type Weld = (u64, BTreeSet<String>, Vec<Body>);

/// The weldments of `welds` among `bodies` by name.
fn weldments(bodies: &BTreeMap<&str, &Body>, welds: Vec<Weld>) -> Vec<Weldment> {
    let mut groups: Vec<(BTreeSet<String>, Vec<Weld>)> = Vec::new();
    for weld in welds {
        let (joined, apart): (Vec<_>, Vec<_>) = groups.into_iter().partition(|(names, _)| !names.is_disjoint(&weld.1));
        groups = apart;
        let mut one = (weld.1.clone(), vec![weld]);
        for (names, welds) in joined {
            one.0.extend(names);
            one.1.extend(welds);
        }
        groups.push(one);
    }
    let weldment = |(names, welds): (BTreeSet<String>, Vec<Weld>)| {
        let places: BTreeMap<&String, usize> = names.iter().enumerate().map(|(i, name)| (name, i)).collect();
        let parts = names.iter().filter_map(|name| Some((name.clone(), Body::clone(bodies.get(name.as_str())?)))).collect();
        let mut out = Weldment { parts, ..Weldment::default() };
        for (id, on, beads) in welds {
            out.welds.push((id, on.iter().filter_map(|name| places.get(name).copied()).collect()));
            out.beads.extend(beads);
        }
        out.welds.sort_unstable();
        out
    };
    groups.into_iter().map(weldment).collect()
}

impl Weldment {
    /// Whether `other` has the very same parts, beads and welds.
    fn same(&self, other: &Self) -> bool {
        let (mut parts, mut beads) = (self.parts.iter().zip(&other.parts), self.beads.iter().zip(&other.beads));
        (self.parts.len(), self.beads.len(), &self.welds) == (other.parts.len(), other.beads.len(), &other.welds)
            && parts.all(|((name, a), (other, b))| name == other && a.same_shape(b))
            && beads.all(|(a, b)| a.same_shape(b))
    }

    /// The first weld between parts of `round`, else the weldment's first.
    fn weld(&self, round: &[usize]) -> Option<u64> {
        let between = |on: &BTreeSet<usize>| on.iter().filter(|part| round.contains(part)).count() > 1;
        self.welds.iter().find(|(_, on)| between(on)).or(self.welds.first()).map(|(id, _)| *id)
    }

    /// That the holes could not be read, or not all of them, for the reasons `why`; `None` for no reason.
    fn unread(&self, why: &[String]) -> Option<(u64, Finding)> {
        if why.is_empty() {
            return None;
        }
        let names: Vec<&str> = self.parts.iter().map(|(name, _)| name.as_str()).collect();
        let text = format!(
            "Whether \"{}\" close hollow spaces without the right holes could not be read in full ({}): look at their vent and drain holes yourself.",
            names.join("\", \""),
            why.join("; ")
        );
        Some((self.weld(&[])?, Finding::plain("vent_unread", Grade::Notice, text)))
    }

    /// What is wrong with its vent and drain holes, each told of the first weld between the parts it lies between.
    fn read(&self) -> Vec<(u64, Finding)> {
        let parts: Vec<&Body> = self.parts.iter().map(|(_, body)| body).collect();
        let names: Vec<&str> = self.parts.iter().map(|(name, _)| name.as_str()).collect();
        let beads: Vec<&Body> = self.beads.iter().collect();
        let options = Options { touching: 0.05, axis_tolerance: 0.1, slots: false, diameters: Vec::new() };
        let bore = |b: &Lone| Bore { at: [b.at.x, b.at.y, b.at.z], axis: [b.axis.x, b.axis.y, b.axis.z], d: b.d, depth: b.depth };
        let (mut bores, mut why): (Vec<Bore>, Vec<String>) = (Vec::new(), Vec::new());
        for (name, body) in &self.parts {
            match hole_stacks(&[body], &options) {
                Ok(read) => bores.extend(read.lone.iter().map(bore)),
                Err(_) => why.push(format!("the holes in \"{name}\" are not read")),
            }
        }
        let mut rows: Vec<(u64, Finding)> = Vec::new();
        match spaces(&parts, &beads, &bores) {
            Ok((found, with_beads)) => {
                rows.extend(found.iter().filter_map(|space| Some((self.weld(&space.parts)?, space.finding(&names)?))));
                if !with_beads {
                    why.push("the beads could not be joined to the parts, so a space that only a bead closes is not seen".to_owned());
                }
            }
            Err(_) => why.push("the parts could not be joined".to_owned()),
        }
        rows.extend(overlaps(&parts, &beads, &bores).iter().filter_map(|lap| Some((self.weld(&lap.parts)?, lap.finding(&names)))));
        rows.extend(self.unread(&why));
        rows
    }
}

/// What is wrong with the holes of the weldments `of`, as far as it was read when `stop` stopped it.
fn read(of: &[Weldment], stop: &Stop) -> Rows {
    let one = |weldment: &Weldment| {
        let read = || stop.within(|| weldment.read());
        let broke_off = |_| weldment.unread(&["the reading broke off".to_owned()]).into_iter().collect();
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(read)).unwrap_or_else(broke_off)
    };
    of.iter().take_while(|_| !stop.is_stopped()).flat_map(one).collect()
}

/// Keep `rows`, the end of the reading that `stop` stops; not where it was stopped, or its design closed.
fn keep(shared: &Weak<Mutex<WeldBeads>>, stop: &Stop, rows: Rows) {
    let Some(shared) = shared.upgrade() else { return };
    let Ok(mut held) = shared.lock() else { return };
    if stop.is_stopped() {
        return;
    }
    // (the check asks again)
    held.told = held.told.wrapping_add(1);
    if let Some(vents) = &mut held.check.vents {
        (vents.rows, vents.reading) = (Some(rows), None);
    }
}

impl Session {
    /// How far the vent and drain holes of the weld check are read, as they were last looked at; `None` where no parts
    /// marked as hot dip galvanised are welded.
    pub fn weld_vents(&self) -> Option<WeldVents> {
        let held = self.weld_beads.lock().ok()?;
        let vents = held.check.vents.as_ref().filter(|vents| !vents.of.is_empty())?;
        Some(match (&vents.rows, &vents.reading) {
            (Some(_), _) => WeldVents::Read,
            (None, Some(_)) => WeldVents::Reading,
            (None, None) => WeldVents::Unread,
        })
    }

    /// Whether they are being read now.
    pub fn weld_vents_reading(&self) -> bool {
        self.weld_vents() == Some(WeldVents::Reading)
    }

    /// Read the vent and drain holes of the galvanised weldments as they are now, on a thread of its own:
    /// [`Session::weld_beads_told`] goes up when they are read. Nothing to do where they are read already, or being
    /// read; not while beads are being built, which may close other spaces, nor while an exploded view draws the parts
    /// apart.
    pub fn read_weld_vents(&self) {
        if self.shown_apart() {
            return;
        }
        let _ = self.vent_findings();
        let stop = Stop::new();
        let of = {
            let Ok(mut held) = self.weld_beads.lock() else { return };
            let building = held.building;
            let open = |vents: &&mut Vents| !building && !vents.of.is_empty() && vents.rows.is_none() && vents.reading.is_none();
            let Some(vents) = held.check.vents.as_mut().filter(open) else { return };
            vents.reading = Some(Reading(stop.clone()));
            vents.of.clone()
        };
        // (the thread does not hold the design's beads: when it is closed they go, and the reading stops)
        let shared = Arc::downgrade(&self.weld_beads);
        let work = Arc::new(move || keep(&shared, &stop, read(&of, &stop)));
        let on_thread = work.clone();
        // (on the design's kernel, there too)
        let on_thread = self.doc.runs_on.run(|| solidcraft_kernel::held_kernel::carrying(move || on_thread()));
        if solidcraft_kernel::kernel_thread("weld-vents").spawn(on_thread).is_err() {
            // (no thread in the web build: read in place)
            self.doc.runs_on.run(|| work());
        }
    }

    /// Stop reading them: they are unread again.
    pub fn stop_weld_vents(&self) {
        if let Ok(mut held) = self.weld_beads.lock()
            && let Some(vents) = &mut held.check.vents
        {
            vents.reading = None;
        }
    }

    /// What was read of the vent and drain holes of the galvanised weldments as they are now. Nothing where they are
    /// not read; a part or a bead that changed makes them unread, and stops their reading.
    pub(super) fn vent_findings(&self) -> Rows {
        let none = Rows::from([]);
        // (an exploded view only draws the parts apart: what was read stays, looked at again once it is left)
        if self.shown_apart() {
            let Ok(held) = self.weld_beads.lock() else { return none };
            return held.check.vents.as_ref().and_then(|vents| vents.rows.clone()).unwrap_or(none);
        }
        let now = self.galvanised_weldments();
        let Ok(mut held) = self.weld_beads.lock() else { return none };
        if let Some(vents) = &held.check.vents
            && vents.of.len() == now.len()
            && vents.of.iter().zip(&now).all(|(was, now)| was.same(now))
        {
            return vents.rows.clone().unwrap_or(none);
        }
        held.check.vents = Some(Vents { of: now.into(), rows: None, reading: None });
        none
    }

    /// The parts marked as hot dip galvanised that welds join, as they stand in the world, where the beads are.
    fn galvanised_weldments(&self) -> Vec<Weldment> {
        let Ok(world) = self.world_state() else { return Vec::new() };
        let owners = self.doc.model_body_components(&world);
        let marked = world.bodies.iter().zip(owners).filter(|(b, owner)| !b.body.is_mesh() && galvanised(&self.doc, *owner));
        let bodies: BTreeMap<&str, &Body> = marked.map(|(b, _)| (b.name.as_str(), &b.body)).collect();
        if bodies.is_empty() {
            return Vec::new();
        }
        let converted = self.converted_welds();
        let Ok(held) = self.weld_beads.lock() else { return Vec::new() };
        let welds = self.doc.welds.iter().filter(|w| !w.suppressed && !converted.contains(&w.id) && !held.early.contains(&w.id));
        let welds = welds.filter_map(|w| {
            let built = held.built.get(&w.id).filter(|b| b.failed.is_none())?;
            let beads = built.beads.as_ref().ok()?.iter().map(|b| b.body.clone()).collect();
            // (the parts found under the beads too: a click on a tube's foot names the tube alone)
            let on = members(&w.settings, &built.touches, &world).into_iter().map(|(name, _)| name);
            let on: BTreeSet<String> = on.filter(|name| bodies.contains_key(name.as_str())).collect();
            (!on.is_empty()).then_some((w.id, on, beads))
        });
        weldments(&bodies, welds.collect())
    }
}

/// A base plate and a cover plate on it, 100 x 60, whose corner nearest the origin is at (-50, -30).
#[cfg(test)]
fn cover_on_base(s: &mut Session) {
    use serde_json::json;
    for (name, size, corner) in [("Base", [200, 120, 8], [-100, -60, -8]), ("Cover", [100, 60, 8], [-50, -30, 0])] {
        let p = json!({"length":size[0],"width":size[1],"height":size[2],"corner":corner,"operation":"new","body_name":name});
        s.execute("solid.box", &p).unwrap();
    }
}

/// The cover welded all round, picked by one edge of it, with the middle of the cover at `x`.
#[cfg(test)]
fn weld_cover(s: &mut Session, x: f64) -> u64 {
    use serde_json::json;
    let edge = s.world_state().unwrap().body("Cover").unwrap().body.nearest_edge([x, -30.0, 0.0].into(), 1e-6).unwrap().unwrap().0;
    let picks = json!({"line":[{"body":"Cover","index":edge,"edge":[x,-30.0,0.0]}]});
    s.execute("weld.create", &json!({"weld_type":"fillet","size":{"a":4},"picks":picks,"all_around":true})).unwrap();
    s.doc.welds[0].id
}

/// What the weld check says of the holes: how far they are read, and its rows on them. `asked`: read them first.
#[cfg(test)]
fn vents_told(s: &mut Session, asked: bool) -> (serde_json::Value, Vec<serde_json::Value>) {
    use serde_json::json;
    if asked {
        s.execute("inspect.weld_check", &json!({"enabled": true, "vents": true})).unwrap();
    }
    for _ in 0..12_000 {
        let reply = s.execute("inspect.weld_check", &json!({"enabled": true})).unwrap();
        if reply["vents"] != "reading" {
            let rows = reply["findings"].as_array().unwrap().iter().filter(|f| f["rule"].as_str().unwrap().starts_with("vent"));
            return (reply["vents"].clone(), rows.map(|f| json!([f["weld"], f["rule"], f["grade"]])).collect());
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    panic!("the holes were never read");
}

/// A cover plate welded all round on a base, picked by its edge alone: once the design's finish says hot dip galvanised
/// its shut overlap is a fault, but it is read only when asked for. What was read stays when another part is added far
/// away, and is unread when the base changes; with another finish there is nothing to read.
#[test]
fn a_galvanised_overlap_welded_all_round_is_told_w70() {
    use serde_json::{Value, json};
    let mut s = Session::default();
    cover_on_base(&mut s);
    let id = weld_cover(&mut s, 0.0);
    assert_eq!(vents_told(&mut s, true), (Value::Null, vec![]), "nothing says galvanised");
    s.execute("document.metadata.set", &json!({"values": {"finish": "Hot dip galvanised, ISO 1461"}})).unwrap();
    assert_eq!(vents_told(&mut s, false), (json!("unread"), vec![]), "not asked for");
    let row = json!([id, "vent_overlap", "fault"]);
    assert_eq!(vents_told(&mut s, true), (json!("read"), vec![row.clone()]));
    s.execute("solid.box", &json!({"length":10,"width":10,"height":10,"corner":[900,0,0],"operation":"new","body_name":"Far"})).unwrap();
    assert_eq!(vents_told(&mut s, false), (json!("read"), vec![row]), "kept");
    let base = s.doc.features[0].id;
    s.execute("timeline.edit", &json!({"feature": base, "set": {"corner": [-101, -60, -8]}})).unwrap();
    assert_eq!(vents_told(&mut s, false), (json!("unread"), vec![]), "the base changed");
    s.execute("document.metadata.set", &json!({"values": {"finish": "Powder coat, RAL 9005"}})).unwrap();
    assert_eq!(vents_told(&mut s, true), (Value::Null, vec![]));
}

/// The same plates in a component that stands 500 from where they were drawn: read where the beads are.
#[test]
fn the_holes_of_a_moved_component_are_read_where_it_stands_w70() {
    use serde_json::json;
    let mut s = Session::default();
    let frame = s.execute("component.create", &json!({"name": "Frame", "grounded": false})).unwrap()["occurrence"].clone();
    cover_on_base(&mut s);
    s.execute("occurrence.move", &json!({"occurrence": frame, "translate": [500, 0, 0]})).unwrap();
    s.execute("component.activate", &json!({"component": "root"})).unwrap();
    let id = weld_cover(&mut s, 500.0);
    s.execute("document.metadata.set", &json!({"values": {"finish": "Hot dip galvanised"}})).unwrap();
    assert_eq!(vents_told(&mut s, true), (json!("read"), vec![json!([id, "vent_overlap", "fault"])]));
}

/// An exploded view draws a component apart from where its beads are and says nothing of its holes: what was read stays, and
/// nothing is read there. Once it is left, a base changed meanwhile is unread.
#[test]
fn an_exploded_view_leaves_what_was_read_of_the_holes_w70() {
    use serde_json::json;
    let mut s = Session::default();
    let frame = s.execute("component.create", &json!({"name": "Frame", "grounded": false})).unwrap()["occurrence"].clone();
    cover_on_base(&mut s);
    // (an exploded view needs two placements)
    s.execute("component.create", &json!({"name": "Other", "parent": 0, "activate": false})).unwrap();
    s.execute("component.activate", &json!({"component": "root"})).unwrap();
    let id = weld_cover(&mut s, 0.0);
    s.execute("document.metadata.set", &json!({"values": {"finish": "Hot dip galvanised"}})).unwrap();
    let row = json!([id, "vent_overlap", "fault"]);
    assert_eq!(vents_told(&mut s, true), (json!("read"), vec![row.clone()]));
    let moves = json!([{"occurrence": frame, "translate": [0, 0, 40]}]);
    let view = s.execute("explode.create", &json!({"name": "Apart", "moves": moves})).unwrap()["view"].clone();
    s.execute("explode.show", &json!({"view": view})).unwrap();
    assert!(s.shown_apart());
    assert_eq!(vents_told(&mut s, true), (json!("read"), vec![row]), "apart");
    let base = s.doc.features[0].id;
    s.execute("timeline.edit", &json!({"feature": base, "set": {"corner": [-101, -60, -8]}})).unwrap();
    s.execute("explode.show", &json!({})).unwrap();
    assert_eq!(vents_told(&mut s, false), (json!("unread"), vec![]), "left, the base changed");
}

/// A reading stopped by the user, or because its parts changed or its design closed, reads nothing on and keeps nothing.
#[test]
fn a_stopped_reading_of_the_holes_keeps_nothing_w70() {
    let mut s = Session::default();
    cover_on_base(&mut s);
    weld_cover(&mut s, 0.0);
    s.execute("document.metadata.set", &serde_json::json!({"values": {"finish": "Hot dip galvanised"}})).unwrap();
    assert_eq!(vents_told(&mut s, false).0, "unread");
    let stop = Stop::new();
    let of = {
        let mut held = s.weld_beads.lock().unwrap();
        let vents = held.check.vents.as_mut().unwrap();
        vents.reading = Some(Reading(stop.clone()));
        vents.of.clone()
    };
    let rows = read(&of, &stop);
    assert!(rows.len() == 1 && s.weld_vents_reading());
    s.stop_weld_vents();
    assert!(stop.is_stopped() && read(&of, &stop).is_empty());
    keep(&Arc::downgrade(&s.weld_beads), &stop, rows);
    assert_eq!(s.weld_vents(), Some(WeldVents::Unread));
    // (closed: the beads go with the design, and with them what stops the reading)
    let stop = Stop::new();
    s.weld_beads.lock().unwrap().check.vents.as_mut().unwrap().reading = Some(Reading(stop.clone()));
    drop(s);
    assert!(stop.is_stopped());
}
