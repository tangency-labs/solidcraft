//! The Midsurface dialog (#11439): the solid, the thickest wall to pair across, Find Pairs, one
//! card per wall pair the analysis proposes, the options, and what the result leaves out. It
//! builds `surface.midsurface`'s parameters with the pairs whose cards are ticked.
//!
//! The dialog keeps three rules:
//! - A field changes its own value and nothing else. Typing a limit does not ask for the pairs
//!   again, and nothing but the user writes a box: an empty Max thickness means the analysis's
//!   suggestion, which the pairs' section shows.
//! - A button is an action that changes no other control. Find Pairs asks the read-only
//!   `surface.midsurface_analyze` for the pairs (it reads every face of the solid, so it is not
//!   asked on every keystroke) and shows them as cards. It writes no field, and a pair that
//!   already has a card keeps its Build value, also while a limit hides the card.
//! - The pairs are a variable number of references, so each is a card ([`Field::reference_card`],
//!   the card a flange's corners use) with its own Build box and what the analysis says of it.
//!
//! The cards belong to the picked solid, as a flange's corner cards belong to its picked edges:
//! picking another solid shows that solid's pairs.

use serde_json::{Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::doc::FeatureKind;

use crate::SolveApp;
use crate::dialogs::tool_body::{ToolBody, render};
use crate::selection::{BODIES, FACES, SelInput, items};
use crate::tool_form::Field;

/// What the analysis says of a pair it proposes.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    /// The two faces' indices in the body.
    pub faces: [u64; 2],
    /// The wall's thickness, mm.
    pub thickness: f64,
    /// The sheet's area, mm².
    pub area: f64,
    /// Whether the wall is round (two coaxial cylinders).
    pub round: bool,
}

/// A wall pair: one card.
#[derive(Clone, Debug, PartialEq)]
pub struct Proposed {
    /// The two face points `surface.midsurface` takes for it. The two faces they lie on are the
    /// pair's identity: Find Pairs keeps the card's Build value while it finds the same two again,
    /// though a change to the solid may have moved the points it names on them.
    pub points: Value,
    /// What the analysis says of it; `None` for a stored pair of an edited feature, which holds
    /// its points only.
    pub found: Option<Found>,
    /// Why it needs a decision (empty for a confident pair).
    pub notes: Vec<String>,
    /// Whether to build it: the card's own box.
    pub build: bool,
}

/// The dialog's values.
#[derive(Clone, Debug, PartialEq)]
pub struct MidOpts {
    /// The thickest wall to pair across, as typed; empty means the analysis's suggestion. Only
    /// the user writes it.
    pub max_thickness: String,
    /// The thinnest wall to pair across, kept from an edited feature (no box); empty means 0. Sent
    /// to the analysis too, so Find Pairs proposes what the command will accept.
    pub min_thickness: String,
    /// How many times its thickness a wall's span must be before it needs no decision, kept from
    /// an edited feature (no box); `None` is the engine's default. Sent to the analysis too, so
    /// Find Pairs ticks what the feature was made with.
    pub min_aspect: Option<f64>,
    /// How far the sheets may lie from the true mid-surface, kept from an edited feature (no box);
    /// empty is the engine's default for each wall. Sent with the command so a rebuild keeps it.
    pub tolerance: String,
    /// What the sheets do where a wall steps in thickness, and the level of a sheet that runs
    /// through, kept from an edited feature (no box): sent back as they are, so that an edit here
    /// changes neither.
    pub steps: solidcraft_engine::doc::MidsurfaceSteps,
    pub level: String,
    pub carry_holes: bool,
    /// Holes no wider than this are filled; empty keeps all.
    pub suppress_holes_below: String,
    pub keep_original: bool,
    pub stitch: bool,
    /// The cards: the pairs found for `analysed`, or an edited feature's stored pairs.
    pub pairs: Vec<Proposed>,
    /// The cards the last Find Pairs found no pair for, as its limits leave them out: not shown and
    /// not sent, but a pair found again later has its card's Build value.
    pub hidden: Vec<Proposed>,
    /// The body the pairs were found for.
    pub analysed: Option<String>,
    /// The `max_thickness` the pairs were found with: a different one asks for Find Pairs again
    /// (the ticked pairs may not be pairs under the new limit).
    pub proposed_with: String,
    /// Whether the cards began as an edited feature's stored pairs: on one level, a pair found now
    /// that it was made without starts with Build off. Another solid's pairs are all new.
    pub stored: bool,
    /// The limit the analysis used for the cards (the typed one, or its suggestion), as text;
    /// empty before any analysis (an edited feature's stored pairs).
    pub found_up_to: String,
    /// What building the pairs the analysis is sure of leaves out, in its words.
    pub uncovered: Vec<String>,
    /// Why the last Find Pairs found nothing new (the analysis's refusal, or no solid picked).
    pub error: Option<String>,
}

impl Default for MidOpts {
    fn default() -> MidOpts {
        MidOpts {
            max_thickness: String::new(),
            min_thickness: String::new(),
            min_aspect: None,
            tolerance: String::new(),
            steps: solidcraft_engine::doc::MidsurfaceSteps::Apart,
            level: String::new(),
            carry_holes: true,
            suppress_holes_below: String::new(),
            keep_original: true,
            stitch: true,
            pairs: Vec::new(),
            hidden: Vec::new(),
            analysed: None,
            stored: false,
            proposed_with: String::new(),
            found_up_to: String::new(),
            uncovered: Vec::new(),
            error: None,
        }
    }
}

/// The dialog's one pick: the solid (or a face of it), under the catalog's existing "Body" label.
pub fn inputs() -> Vec<SelInput> {
    vec![SelInput::new("Body", BODIES | FACES, false)]
}

fn body_of(inputs: &[SelInput]) -> Option<String> {
    items(inputs, 0).first().and_then(|s| match s {
        Sel::Body { name } => Some(name.clone()),
        Sel::Face { body, .. } => Some(body.clone()),
        _ => None,
    })
}

fn number(v: &Value, key: &str) -> f64 {
    v.get(key).and_then(Value::as_f64).unwrap_or(0.0)
}

/// Reads `surface.midsurface_analyze`'s reply into the cards: one per pair, the limit they were
/// found with, and the faces left uncovered. It writes no field: Max thickness stays as typed,
/// and a pair that already has a card (the same two points, or two on the same faces: `faces_of`),
/// shown or hidden by the limits before, keeps its Build value. So only a pair new to the dialog
/// starts with the analysis's answer (ticked when it is sure of the pair). In an edit of a feature
/// on one level that pair is one it was made without, and starts unticked: sending it would run the
/// sheet on through it, and nobody asked for that.
fn propose(o: &mut MidOpts, reply: &Value, faces_of: impl Fn(&Value) -> Option<[u64; 2]>) {
    // Rounded to a nanometre: a coarser rounding would show a tiny part's limit as 0 mm.
    o.found_up_to = format!("{} mm", (number(reply, "max_thickness") * 1e6).round() / 1e6);
    o.proposed_with = o.max_thickness.trim().to_string();
    let proposed = reply.get("pairs").and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
    // The cards so far. Where the analysis names other points than a card has, the card's faces say
    // which pair it is.
    let mut cards: Vec<(Proposed, Option<[u64; 2]>)> = std::mem::take(&mut o.pairs)
        .into_iter()
        .chain(std::mem::take(&mut o.hidden))
        .map(|card| {
            let named = proposed.iter().any(|p| p.get("points") == Some(&card.points));
            let faces = if named { None } else { faces_of(&card.points) };
            (card, faces)
        })
        .collect();
    let left_out = o.stored && o.steps == solidcraft_engine::doc::MidsurfaceSteps::OneLevel;
    o.pairs = proposed
        .iter()
        .map(|p| {
            let points = p.get("points").cloned().unwrap_or(Value::Null);
            let face = |i: usize| p.get("faces").and_then(|f| f.get(i)).and_then(Value::as_u64).unwrap_or(0);
            let notes: Vec<String> = p
                .get("notes")
                .and_then(Value::as_array)
                .map(|n| n.iter().filter_map(Value::as_str).map(str::to_string).collect())
                .unwrap_or_default();
            let sure = p.get("confidence").and_then(Value::as_str) == Some("high");
            let faces = [face(0), face(1)];
            let same = |on: Option<[u64; 2]>| on.is_some_and(|[a, b]| [a, b] == faces || [b, a] == faces);
            let at = cards.iter().position(|(card, _)| card.points == points).or_else(|| cards.iter().position(|(_, on)| same(*on)));
            let build = at.map_or(sure && !left_out, |at| cards.remove(at).0.build);
            let found = Found {
                faces,
                thickness: number(p, "thickness"),
                area: number(p, "area"),
                round: p.get("round").and_then(Value::as_bool).unwrap_or(false),
            };
            Proposed { points, found: Some(found), notes, build }
        })
        .collect();
    o.hidden = cards.into_iter().map(|(card, _)| card).collect();
    let c = reply.get("completeness");
    let uncovered = c.and_then(|c| c.get("uncovered")).and_then(Value::as_array).map_or(0, Vec::len);
    let faces = c.and_then(|c| c.get("faces")).and_then(Value::as_u64).unwrap_or(0);
    o.uncovered = vec![tr!("ui.midsurface.uncovered", uncovered = &uncovered.to_string(), faces = &faces.to_string())];
    for u in c.and_then(|c| c.get("uncovered")).and_then(Value::as_array).into_iter().flatten().take(8) {
        let face = u.get("face").and_then(Value::as_u64).unwrap_or(0);
        let why = u.get("why").and_then(Value::as_str).unwrap_or("");
        o.uncovered.push(format!("{face}: {why}"));
    }
}

/// Asks the engine for the pairs of `body` (read-only: the design does not change) and shows
/// them. A refusal is shown under the button and changes no card.
fn find_pairs(app: &mut SolveApp, o: &mut MidOpts, body: &str) {
    let p = analyze_params(o, body);
    match app.session.execute("surface.midsurface_analyze", &p) {
        Ok(reply) => {
            o.error = None;
            propose(o, &reply, |points| faces_at(app, body, points));
        }
        Err(e) => o.error = Some(e.to_string()),
    }
}

/// The faces of `body`, as the analysis reads it, that the two points of a card lie on, by their
/// indices; `None` when one lies on none.
fn faces_at(app: &SolveApp, body: &str, points: &Value) -> Option<[u64; 2]> {
    let state = app.session.model.state();
    let body = &state.body(body)?.body;
    let face = |at: &Value| {
        let [x, y, z] = at.as_array()?.as_slice() else { return None };
        let face = solidcraft_engine::doc::midsurface::face_at(body, [x.as_f64()?, y.as_f64()?, z.as_f64()?])?;
        u64::try_from(face).ok()
    };
    let [a, b] = points.as_array()?.as_slice() else { return None };
    Some([face(a)?, face(b)?])
}

/// Find Pairs' request for `body`: the limits and the tolerance the command will be sent with
/// ([`command`]), so the cards show the pairs it accepts. Empty fields are left out (the engine's
/// defaults).
fn analyze_params(o: &MidOpts, body: &str) -> Value {
    let mut p = json!({"body": body});
    if !o.max_thickness.trim().is_empty() {
        p["max_thickness"] = json!(o.max_thickness);
    }
    if !o.min_thickness.trim().is_empty() {
        p["min_thickness"] = json!(o.min_thickness);
    }
    if let Some(a) = o.min_aspect {
        p["min_aspect"] = json!(a);
    }
    if !o.tolerance.trim().is_empty() {
        p["tolerance"] = json!(o.tolerance);
    }
    p
}

/// A card's words, made before its fields borrow them.
struct CardText {
    /// The card's identity among the cards: the pair's two faces, or a stored pair's place.
    id: String,
    title: String,
    /// The thickness, the area and the wall's shape; none for a stored pair.
    facts: Option<(String, String, &'static str)>,
    note_ids: Vec<String>,
}

impl CardText {
    fn new(app: &SolveApp, index: usize, pair: &Proposed) -> CardText {
        let note_ids = (0..pair.notes.len()).map(|n| format!("note_{n}")).collect();
        match &pair.found {
            Some(found) => {
                let [a, b] = found.faces;
                let thickness = crate::prefs::show_mm(app, found.thickness, 1);
                CardText {
                    id: format!("pair:{a}:{b}"),
                    title: tr!(app, "ui.midsurface.pair", a = &a.to_string(), b = &b.to_string(), thickness = &thickness),
                    facts: Some((
                        thickness,
                        crate::prefs::show_mm(app, found.area, 2),
                        if found.round { tr!(app, "ui.midsurface.wall_round") } else { tr!(app, "ui.midsurface.wall_flat") },
                    )),
                    note_ids,
                }
            }
            None => CardText {
                id: format!("stored:{}", index + 1),
                title: tr!(app, "ui.midsurface.stored_pair", number = &(index + 1).to_string()),
                facts: None,
                note_ids,
            },
        }
    }
}

/// The pairs' section: the limit the pairs were found with, then one card per pair. A card holds
/// the pair's own Build box, what the analysis says of the pair, and its notes; closed, its icon
/// says whether the pair is built.
fn pair_cards(app: &SolveApp, host: &mut impl ToolBody, o: &mut MidOpts) {
    if o.pairs.is_empty() && o.found_up_to.is_empty() {
        return;
    }
    let texts: Vec<CardText> = o.pairs.iter().enumerate().map(|(index, pair)| CardText::new(app, index, pair)).collect();
    // A few cards start open; among many, the ones that need a decision.
    let few = texts.len() <= 4;
    let mut section = Vec::with_capacity(texts.len() + 2);
    if !o.found_up_to.is_empty() {
        section.push(Field::value("found_up_to", tr!(app, "ui.midsurface.found_up_to"), &o.found_up_to));
    }
    section.push(Field::hint("hint", if texts.is_empty() { tr!(app, "ui.midsurface.no_pairs") } else { tr!(app, "ui.midsurface.pairs_hint") }));
    for (Proposed { notes, build, .. }, text) in o.pairs.iter_mut().zip(&texts) {
        let icon = if *build { "surface_midsurface" } else { "suppress" };
        let mut fields = vec![Field::toggle("build", "ui.midsurface.build", build)];
        if let Some((thickness, area, wall)) = &text.facts {
            fields.push(Field::value("thickness", tr!(app, "ui.thickness"), thickness));
            fields.push(Field::value("area", tr!(app, "Area"), area));
            fields.push(Field::value("wall", tr!(app, "ui.midsurface.wall"), wall));
        }
        fields.extend(notes.iter().zip(&text.note_ids).map(|(note, id)| Field::hint(id, note)));
        section.push(Field::reference_card(&text.id, &text.title, icon, few || !notes.is_empty(), fields));
    }
    render(host, [Field::section("midsurface_pairs", "ui.midsurface.pairs", true, section)]);
}

/// The rows: the limit, Find Pairs, the pairs' cards, the options and what is left uncovered.
/// True when Enter was pressed in a field.
pub fn rows(app: &mut SolveApp, host: &mut impl ToolBody, o: &mut MidOpts, inputs: &[SelInput]) -> bool {
    let body = body_of(inputs);
    // The cards are the picked solid's pairs: another solid (or none) has none of them.
    if body != o.analysed {
        o.analysed = body.clone();
        o.pairs.clear();
        o.hidden.clear();
        o.stored = false;
        o.found_up_to.clear();
        o.uncovered.clear();
        o.error = None;
        if let Some(body) = &body {
            find_pairs(app, o, body);
        }
    }
    let mut enter = render(
        host,
        [Field::expr("midsurface_max_thickness", "ui.midsurface.max_thickness", &mut o.max_thickness, tr!(app, "ui.midsurface.suggested"))],
    );
    let mut find = false;
    render(host, [Field::action("midsurface_find_pairs", "ui.midsurface.find_pairs", true, &mut find)]);
    if find {
        match &body {
            Some(body) => find_pairs(app, o, body),
            None => o.error = Some(tr!(app, "ui.midsurface.pick_solid").to_string()),
        }
    }
    if let Some(error) = &o.error {
        render(host, [Field::error_status("midsurface_error", error)]);
    }
    pair_cards(app, host, o);
    enter |= render(host, [Field::expr("midsurface_suppress_holes_below", "ui.midsurface.suppress_holes_below", &mut o.suppress_holes_below, "")]);
    render(
        host,
        [
            Field::toggle("midsurface_carry_holes", "ui.midsurface.carry_holes", &mut o.carry_holes),
            Field::toggle("midsurface_stitch", "ui.midsurface.stitch", &mut o.stitch),
            Field::toggle("midsurface_keep_original", "ui.midsurface.keep_original", &mut o.keep_original),
        ],
    );
    if !o.uncovered.is_empty() {
        let ids: Vec<String> = (0..o.uncovered.len()).map(|i| format!("line_{i}")).collect();
        let lines = o.uncovered.iter().zip(&ids).map(|(line, id)| Field::hint(id, line)).collect();
        render(host, [Field::section("midsurface_uncovered", "ui.midsurface.uncovered_faces", true, lines)]);
    }
    enter
}

/// `surface.midsurface`'s parameters: the solid, the ticked pairs, the limit and the options.
pub fn command(o: &MidOpts, inputs: &[SelInput]) -> Result<(&'static str, Value), String> {
    let body = body_of(inputs).ok_or_else(|| tr!("ui.midsurface.pick_solid"))?;
    let mut p = json!({"body": body, "carry_holes": o.carry_holes, "keep_original": o.keep_original, "stitch": o.stitch});
    // Always the ticked pairs: with none (nothing proposed, or none ticked) the engine would build
    // the pairs it is sure of, which the user has not seen.
    let ticked: Vec<Value> = o.pairs.iter().filter(|x| x.build).map(|x| x.points.clone()).collect();
    if ticked.is_empty() {
        return Err(tr!("ui.midsurface.tick_a_pair").to_string());
    }
    if o.max_thickness.trim() != o.proposed_with {
        return Err(tr!("ui.midsurface.find_pairs_again").to_string());
    }
    p["pairs"] = json!(ticked);
    // An empty limit is left out: the command then takes the analysis's suggestion, the limit
    // the cards were found with.
    if !o.max_thickness.trim().is_empty() {
        p["max_thickness"] = json!(o.max_thickness);
    }
    if !o.min_thickness.trim().is_empty() {
        p["min_thickness"] = json!(o.min_thickness);
    }
    if let Some(a) = o.min_aspect {
        p["min_aspect"] = json!(a);
    }
    if !o.suppress_holes_below.trim().is_empty() {
        p["suppress_holes_below"] = json!(o.suppress_holes_below);
    }
    if !o.tolerance.trim().is_empty() {
        p["tolerance"] = json!(o.tolerance);
    }
    if !o.steps.is_apart() {
        p["steps"] = json!(o.steps);
    }
    // A sheet on one level runs on through every thickness its wall steps to, ticked or not: one
    // whose Build is off is left out by name.
    if o.steps == solidcraft_engine::doc::MidsurfaceSteps::OneLevel {
        let unticked: Vec<Value> = o.pairs.iter().filter(|x| !x.build).map(|x| x.points.clone()).collect();
        if !unticked.is_empty() {
            p["exclude_pairs"] = json!(unticked);
        }
    }
    if !o.level.trim().is_empty() {
        p["level"] = json!(o.level);
    }
    Ok(("surface.midsurface", p))
}

/// The dialog of a Midsurface feature being edited: a ticked card per stored pair (Find Pairs
/// then shows what the analysis says of them, and the other pairs), its limit and options, and
/// its solid picked.
pub fn for_feature(kind: &FeatureKind) -> Option<(MidOpts, Vec<SelInput>)> {
    let FeatureKind::SurfaceMidsurface {
        body,
        faces,
        max_thickness,
        min_thickness,
        min_aspect,
        carry_holes,
        suppress_holes_below,
        stitch,
        remove_original,
        tolerance,
        steps,
        level,
        // an edit keeps it (`timeline.redefine`)
        faces_one_way: _,
    } = kind
    else {
        return None;
    };
    let pairs = faces
        .as_chunks::<2>()
        .0
        .iter()
        .map(|[a, b]| Proposed { points: json!([[a.0.x, a.0.y, a.0.z], [b.0.x, b.0.y, b.0.z]]), found: None, notes: Vec::new(), build: true })
        .collect();
    let o = MidOpts {
        max_thickness: max_thickness.to_string(),
        proposed_with: max_thickness.to_string().trim().to_string(),
        min_thickness: min_thickness.as_ref().map(|e| e.to_string()).unwrap_or_default(),
        min_aspect: *min_aspect,
        tolerance: tolerance.as_ref().map(|e| e.to_string()).unwrap_or_default(),
        steps: *steps,
        level: level.as_ref().map(|e| e.to_string()).unwrap_or_default(),
        carry_holes: *carry_holes,
        suppress_holes_below: suppress_holes_below.as_ref().map(|e| e.to_string()).unwrap_or_default(),
        keep_original: !*remove_original,
        stitch: *stitch,
        pairs,
        hidden: Vec::new(),
        analysed: body.as_ref().map(|b| b.to_string()),
        stored: true,
        found_up_to: String::new(),
        uncovered: Vec::new(),
        error: None,
    };
    let mut ins = inputs();
    if let (Some(input), Some(name)) = (ins.first_mut(), body) {
        input.items = vec![Sel::Body { name: name.to_string() }];
    }
    Some((o, ins))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Services;
    use crate::dialogs::tool_body::Picks;
    use solidcraft_engine::Session;
    use solidcraft_ui_intent::form::Element;

    /// An analysis reply for a 40 x 30 x 2 plate: the wall the analysis is sure of, and the
    /// plate's 40 mm length as a pair that needs a decision.
    fn reply() -> Value {
        json!({
            "body": "Plate", "max_thickness": 6.0, "min_thickness": 0.0,
            "pairs": [
                {"faces": [0, 1], "points": [[1, 1, 2], [1, 1, 0]], "thickness": 2.0, "area": 1200.0, "coverage": 1.0, "aspect": 17.3,
                 "confidence": "high", "round": false, "filled_over": 0.0, "notes": []},
                {"faces": [2, 3], "points": [[0, 1, 1], [40, 1, 1]], "thickness": 40.0, "area": 60.0, "coverage": 1.0, "aspect": 0.2,
                 "confidence": "review", "round": false, "filled_over": 0.0, "notes": ["chunky"]}
            ],
            "leftovers": [], "clusters": [],
            "completeness": {"faces": 6, "paired": 2, "rims": 4, "uncovered": []}
        })
    }

    #[test]
    fn an_analysis_reply_makes_a_card_per_pair_and_writes_no_field() {
        let mut o = MidOpts::default();
        propose(&mut o, &reply(), |_| None);
        // The limit the analysis used is shown with the cards; the box stays as the user left it.
        assert_eq!(o.max_thickness, "");
        assert_eq!(o.found_up_to, "6 mm");
        assert_eq!(o.pairs.len(), 2);
        assert!(o.pairs[0].build && !o.pairs[1].build);
        assert_eq!(o.pairs[0].found, Some(Found { faces: [0, 1], thickness: 2.0, area: 1200.0, round: false }));
        assert_eq!(o.pairs[1].notes, vec!["chunky".to_string()]);
        let mut ins = inputs();
        ins[0].items = vec![Sel::Body { name: "Plate".into() }];
        let (cmd, p) = command(&o, &ins).unwrap();
        assert_eq!(cmd, "surface.midsurface");
        assert_eq!(p["pairs"], json!([[[1, 1, 2], [1, 1, 0]]]));
        // No limit typed: none is sent, and the command takes the same suggestion the cards
        // were found with.
        assert!(p.get("max_thickness").is_none());
        // A limit typed and the pairs found with it: it is sent as typed.
        o.max_thickness = "6 mm".into();
        propose(&mut o, &reply(), |_| None);
        let (_, p) = command(&o, &ins).unwrap();
        assert_eq!(p["max_thickness"], json!("6 mm"));
        // The limit changed after Find Pairs: the ticked pairs were found with 6 mm, so they are
        // not sent with 1 mm (they may be no pair under it); the same limit typed back is sent.
        o.max_thickness = "1 mm".into();
        assert!(command(&o, &ins).is_err());
        o.max_thickness = " 6 mm".into();
        assert!(command(&o, &ins).is_ok());
        // A tiny part's limit keeps its value: 0.00045 mm rounded to a micrometre would read
        // 0 mm.
        let mut tiny = MidOpts::default();
        propose(&mut tiny, &json!({"max_thickness": 0.00045, "pairs": []}), |_| None);
        assert_eq!(tiny.found_up_to, "0.00045 mm");
        // Nothing ticked: refused, not built from the defaults.
        o.pairs[0].build = false;
        assert!(command(&o, &ins).is_err());
        assert!(command(&MidOpts::default(), &inputs()).is_err());
        // A solid picked but nothing proposed (say an empty proposal, then a larger limit typed
        // without Find Pairs): refused too, never sent without `pairs` (the engine would then
        // build its confident pairs unseen).
        let unproposed = MidOpts { max_thickness: "10 mm".into(), ..MidOpts::default() };
        assert!(command(&unproposed, &ins).is_err());
    }

    /// A feature on one level holds one of a wall's two thicknesses, and Find Pairs finds the other
    /// again: its card starts with Build off, however sure the analysis is, and stays so. In a new
    /// midsurface, and with each thickness on its own, it starts ticked.
    #[test]
    fn a_pair_a_feature_on_one_level_was_made_without_starts_unticked() {
        use solidcraft_engine::doc::MidsurfaceSteps;
        let mut found = reply();
        found["pairs"][1]["confidence"] = json!("high");
        let own = Proposed { points: json!([[1, 1, 2], [1, 1, 0]]), found: None, notes: Vec::new(), build: true };
        let ticked = |o: &MidOpts| o.pairs.iter().map(|x| x.build).collect::<Vec<_>>();
        for (stored, steps, second) in
            [(true, MidsurfaceSteps::OneLevel, false), (false, MidsurfaceSteps::OneLevel, true), (true, MidsurfaceSteps::Apart, true)]
        {
            let mut o = MidOpts { stored, steps, pairs: vec![own.clone()], ..MidOpts::default() };
            propose(&mut o, &found, |_| None);
            assert_eq!(ticked(&o), [true, second], "{stored} {steps:?}");
            propose(&mut o, &found, |_| None);
            assert_eq!(ticked(&o), [true, second], "{stored} {steps:?}");
        }
    }

    /// A plate 100 x 60, 4 thick up to x = 50 and 2 thick past it, with a midsurface on one level of
    /// its thick half (`both`: of both), opened to be edited.
    fn stepped(both: bool) -> (SolveApp, MidOpts, Vec<SelInput>) {
        let mut app = SolveApp::new(Session::default(), Services::default());
        app.run("solid.box", json!({"length": 50, "width": 60, "height": 4, "body_name": "Part"})).unwrap();
        let thin = json!({"corner": [50, 0, 0], "length": 50, "width": 60, "height": 2, "operation": "join", "targets": ["Part"]});
        app.run("solid.box", thin).unwrap();
        let mut p = json!({"body": "Part", "name": "M", "steps": "one_level", "max_thickness": "5 mm", "pairs": [[[25, 30, 4], [25, 30, 0]]]});
        if !both {
            p["exclude_pairs"] = json!([[[75, 30, 2], [75, 30, 0]]]);
        }
        app.run("surface.midsurface", p).unwrap();
        let kind = app.session.doc.features.iter().find(|f| f.name == "M").map(|f| f.kind.clone()).unwrap();
        let (o, ins) = for_feature(&kind).unwrap();
        assert_eq!(o.pairs.len(), if both { 2 } else { 1 });
        (app, o, ins)
    }

    /// The thickness of each card and whether it is built, the thickest first.
    fn built(o: &MidOpts) -> Vec<(f64, bool)> {
        let mut out: Vec<(f64, bool)> = o.pairs.iter().map(|x| ((x.found.as_ref().unwrap().thickness * 1e6).round() / 1e6, x.build)).collect();
        out.sort_by(|a, b| b.0.total_cmp(&a.0));
        out
    }

    /// Find Pairs with a limit of 3 mm finds the thin half only, and with 5 mm both again. The thick
    /// half's card, gone in between, comes back as it was: ticked, or not where the user took the
    /// tick away. So does the thin half's: ticked where the feature has it.
    #[test]
    fn a_pair_that_a_limit_hid_comes_back_with_its_build_value() {
        for (both, thick) in [(true, true), (false, true), (true, false)] {
            let (mut app, mut o, ins) = stepped(both);
            let mut find = |o: &mut MidOpts, limit: &str| {
                o.max_thickness = limit.into();
                frame(&mut app, o, &ins, Some(("/midsurface_find_pairs", Act::Press)));
                built(o)
            };
            assert_eq!(find(&mut o, "5 mm"), [(4.0, true), (2.0, both)]);
            o.pairs.iter_mut().filter(|x| x.found.as_ref().is_some_and(|f| f.thickness > 3.0)).for_each(|x| x.build = thick);
            for _ in 0..2 {
                assert_eq!(find(&mut o, "3 mm"), [(2.0, both)]);
            }
            assert_eq!(find(&mut o, "5 mm"), [(4.0, thick), (2.0, both)]);
            assert!(o.hidden.is_empty(), "{:?}", o.hidden);
        }
    }

    /// A stored pair whose points are no longer the ones the analysis names, as after a change to the
    /// solid, in either order: its card is found by the faces they lie on, and stays ticked. The
    /// other half's pair, which the feature was made without, starts unticked, and the command
    /// leaves out that one only.
    #[test]
    fn a_stored_pair_is_found_again_by_its_faces() {
        for points in [json!([[10, 10, 4], [10, 10, 0]]), json!([[10, 10, 0], [10, 10, 4]])] {
            let (mut app, mut o, ins) = stepped(false);
            o.pairs[0].points = points;
            frame(&mut app, &mut o, &ins, Some(("/midsurface_find_pairs", Act::Press)));
            assert_eq!(built(&o), [(4.0, true), (2.0, false)]);
            let (_, p) = command(&o, &ins).unwrap();
            let height = |key: &str| {
                let pairs = p[key].as_array().unwrap();
                assert_eq!(pairs.len(), 1, "{key}: {pairs:?}");
                (pairs[0][0][2].as_f64().unwrap() - pairs[0][1][2].as_f64().unwrap()).abs()
            };
            assert!((height("pairs") - 4.0).abs() < 1e-9 && (height("exclude_pairs") - 2.0).abs() < 1e-9, "{p}");
        }
        // Points on no face are no pair's: nothing says that its Build is one of these.
        let (mut app, mut o, ins) = stepped(false);
        o.pairs[0].points = json!([[10, 10, 9], [10, 10, 0]]);
        frame(&mut app, &mut o, &ins, Some(("/midsurface_find_pairs", Act::Press)));
        assert_eq!(built(&o), [(4.0, false), (2.0, false)]);
    }

    #[test]
    fn a_stored_min_thickness_is_sent_with_the_command() {
        // An edited feature's thinnest wall has no box but must reach the command, so the pairs
        // ticked from Find Pairs (asked with the same bound) are ones the command accepts.
        let o = MidOpts {
            min_thickness: "1.5 mm".into(),
            pairs: vec![Proposed { points: json!([[1, 1, 2], [1, 1, 0]]), found: None, notes: Vec::new(), build: true }],
            ..MidOpts::default()
        };
        let mut ins = inputs();
        ins[0].items = vec![Sel::Body { name: "Plate".into() }];
        let (_, p) = command(&o, &ins).unwrap();
        assert_eq!(p["min_thickness"], json!("1.5 mm"));
        // None stored: the key is left out (the engine's default of 0).
        let (_, p) = command(&MidOpts { min_thickness: String::new(), ..o.clone() }, &ins).unwrap();
        assert!(p.get("min_thickness").is_none());
        // A stored choice at the steps (no box either) goes back the same way, and the default is
        // left out.
        assert!(p.get("steps").is_none() && p.get("level").is_none());
        let kept = MidOpts { steps: solidcraft_engine::doc::MidsurfaceSteps::OneLevel, level: "1 mm".into(), ..o.clone() };
        let (_, p) = command(&kept, &ins).unwrap();
        assert_eq!((&p["steps"], &p["level"]), (&json!("one_level"), &json!("1 mm")));
        assert!(p.get("exclude_pairs").is_none());
        // On one level the engine adds the thicknesses a ticked wall steps to: a card whose Build
        // is off is named, so that it stays out. With each thickness on its own nothing is added.
        let mut two = kept.clone();
        two.pairs.push(Proposed { points: json!([[9, 1, 4], [9, 1, 0]]), found: None, notes: Vec::new(), build: false });
        let (_, p) = command(&two, &ins).unwrap();
        assert_eq!((&p["pairs"], &p["exclude_pairs"]), (&json!([[[1, 1, 2], [1, 1, 0]]]), &json!([[[9, 1, 4], [9, 1, 0]]])));
        two.steps = solidcraft_engine::doc::MidsurfaceSteps::Connected;
        assert!(command(&two, &ins).unwrap().1.get("exclude_pairs").is_none());
        let (_, p) = command(&o, &ins).unwrap();
        // A stored tolerance (no box either) goes back the same way, and none stored is left out.
        assert!(p.get("tolerance").is_none());
        let (_, p) = command(&MidOpts { tolerance: "0.01 mm".into(), ..o.clone() }, &ins).unwrap();
        assert_eq!(p["tolerance"], json!("0.01 mm"));
        // and Find Pairs asks with it too, so its cards are the pairs the command accepts
        assert!(analyze_params(&o, "Plate").get("tolerance").is_none());
        let stored = MidOpts { tolerance: "0.01 mm".into(), ..o.clone() };
        assert_eq!(analyze_params(&stored, "Plate")["tolerance"], json!("0.01 mm"));
        assert_eq!(analyze_params(&stored, "Plate")["min_thickness"], json!("1.5 mm"));
        // A stored min_aspect (no box either) is sent back unchanged; none stored leaves it out.
        assert!(p.get("min_aspect").is_none());
        let (_, p) = command(&MidOpts { min_aspect: Some(8.0), ..o }, &ins).unwrap();
        assert_eq!(p["min_aspect"], json!(8.0));
    }

    /// What a click or a keystroke does to the one control it lands on.
    #[derive(Clone, Copy, Debug)]
    enum Act {
        Toggle,
        Type(&'static str),
        Press,
    }

    /// A host without widgets: it lists the fields it is shown, and acts on one of them.
    #[derive(Default)]
    struct Host {
        act: Option<(String, Act)>,
        acted: usize,
        paths: Vec<String>,
        /// The boxes and text fields: every control that holds a value.
        editable: Vec<String>,
        cards: Vec<String>,
    }

    impl Host {
        fn walk(&mut self, parent: &str, fields: Vec<Field<'_>>) {
            for field in fields {
                let path = format!("{parent}/{}", field.id);
                let act = self.act.as_ref().filter(|(at, _)| *at == path).map(|(_, act)| *act);
                self.paths.push(path.clone());
                match field.element {
                    Element::Section { children, .. } => self.walk(&path, children),
                    Element::Reference { children, .. } => {
                        self.cards.push(path.clone());
                        self.walk(&path, children);
                    }
                    Element::Toggle(_, value) => {
                        self.editable.push(path);
                        if let Some(Act::Toggle) = act {
                            *value = !*value;
                            self.acted += 1;
                        }
                    }
                    Element::Expression { value, .. } => {
                        self.editable.push(path);
                        if let Some(Act::Type(text)) = act {
                            *value = text.to_string();
                            self.acted += 1;
                        }
                    }
                    Element::Action { clicked, .. } => {
                        if let Some(Act::Press) = act {
                            *clicked = true;
                            self.acted += 1;
                        }
                    }
                    // Read-only rows; the test below fails on a kind of control it does not know.
                    Element::Hint(_) | Element::Status(..) | Element::Value(..) => {}
                    _ => panic!("{path}: a control this test does not know"),
                }
            }
        }
    }

    impl ToolBody for Host {
        fn picks(&mut self, _: Picks<'_>) {}

        fn fields(&mut self, fields: Vec<Field<'_>>) {
            solidcraft_ui_intent::form::validate(&fields).unwrap();
            self.walk("", fields);
        }
    }

    /// One frame of the dialog's rows, with `act` done to the control at its path on the way.
    fn frame(app: &mut SolveApp, o: &mut MidOpts, ins: &[SelInput], act: Option<(&str, Act)>) -> Host {
        let mut host = Host { act: act.map(|(at, act)| (at.to_string(), act)), ..Host::default() };
        rows(app, &mut host, o, ins);
        assert_eq!(host.acted, usize::from(host.act.is_some()), "{:?} among {:?}", host.act, host.paths);
        host
    }

    /// A 40 x 30 x 2 plate named Plate, picked in the dialog.
    fn plate() -> (SolveApp, MidOpts, Vec<SelInput>) {
        let mut app = SolveApp::new(Session::default(), Services::default());
        app.run("solid.box", json!({"length": 40, "width": 30, "height": 2, "body_name": "Plate"})).unwrap();
        let mut ins = inputs();
        ins[0].items = vec![Sel::Body { name: "Plate".into() }];
        (app, MidOpts::default(), ins)
    }

    /// Every value the dialog holds, one line each (a card is one line).
    fn values(o: &MidOpts) -> Vec<String> {
        let MidOpts {
            max_thickness,
            min_thickness,
            min_aspect,
            tolerance,
            steps,
            level,
            carry_holes,
            suppress_holes_below,
            keep_original,
            stitch,
            pairs,
            hidden,
            analysed,
            stored,
            proposed_with,
            found_up_to,
            uncovered,
            error,
        } = o;
        let mut lines = vec![
            format!("max_thickness {max_thickness:?}"),
            format!("min_thickness {min_thickness:?}"),
            format!("min_aspect {min_aspect:?}"),
            format!("tolerance {tolerance:?}"),
            format!("steps {steps:?}"),
            format!("level {level:?}"),
            format!("carry_holes {carry_holes}"),
            format!("suppress_holes_below {suppress_holes_below:?}"),
            format!("keep_original {keep_original}"),
            format!("stitch {stitch}"),
            format!("analysed {analysed:?}"),
            format!("stored {stored}"),
            format!("hidden {hidden:?}"),
            format!("proposed_with {proposed_with:?}"),
            format!("found_up_to {found_up_to:?}"),
            format!("uncovered {uncovered:?}"),
            format!("error {error:?}"),
        ];
        lines.extend(pairs.iter().map(|pair| format!("{pair:?}")));
        lines
    }

    /// Rule 3: the pairs are a variable number of references, so each one is a reference card
    /// (the card a flange's corners use), holding its own Build box and what the analysis says.
    #[test]
    fn each_wall_pair_is_one_reference_card_with_its_own_build_box() {
        let (mut app, mut o, ins) = plate();
        // Picking the solid shows its pairs: the plate's two large faces, 2 mm apart.
        let shown = frame(&mut app, &mut o, &ins, None);
        assert_eq!(o.pairs.len(), 1, "{:?}", o.pairs);
        let found = o.pairs[0].found.clone().unwrap();
        assert!((found.thickness - 2.0).abs() < 1e-9 && (found.area - 1200.0).abs() < 1e-6, "{found:?}");
        let [a, b] = found.faces;
        let card = format!("/midsurface_pairs/pair:{a}:{b}");
        assert_eq!(shown.cards, vec![card.clone()]);
        for row in ["build", "thickness", "area", "wall"] {
            assert!(shown.paths.contains(&format!("{card}/{row}")), "{row} in {:?}", shown.paths);
        }
        // Thicker walls asked for: the plate's edge faces pair too, and every pair has its card.
        o.max_thickness = "50 mm".into();
        let shown = frame(&mut app, &mut o, &ins, Some(("/midsurface_find_pairs", Act::Press)));
        assert!(o.pairs.len() > 1, "{:?}", o.pairs);
        assert_eq!(shown.cards.len(), o.pairs.len());
        for (card, pair) in shown.cards.iter().zip(&o.pairs) {
            assert!(shown.paths.contains(&format!("{card}/build")));
            // A pair's notes are in its own card.
            assert_eq!(shown.paths.iter().filter(|path| path.starts_with(&format!("{card}/note_"))).count(), pair.notes.len());
        }
        // An edited feature's stored pairs are cards too.
        let stored = Proposed { points: json!([[1, 1, 2], [1, 1, 0]]), found: None, notes: Vec::new(), build: true };
        let mut edited = MidOpts { pairs: vec![stored.clone(), stored], analysed: Some("Plate".into()), ..MidOpts::default() };
        let shown = frame(&mut app, &mut edited, &ins, None);
        assert_eq!(shown.cards, vec!["/midsurface_pairs/stored:1".to_string(), "/midsurface_pairs/stored:2".to_string()]);
    }

    /// Rule 1: a box or a text field changes its own value and nothing else. No field asks for
    /// the pairs again, ticks another pair or writes another field.
    #[test]
    fn a_field_changes_only_its_own_value() {
        let (mut app, mut o, ins) = plate();
        o.max_thickness = "50 mm".into();
        let shown = frame(&mut app, &mut o, &ins, None);
        assert!(o.pairs.len() > 1, "several cards, to see that a card's box leaves the others alone: {:?}", o.pairs);
        // The limit, the hole size, the three options and a Build box per card.
        assert_eq!(shown.editable.len(), 5 + o.pairs.len(), "{:?}", shown.editable);
        for at in &shown.editable {
            let act = if at.ends_with("max_thickness") || at.ends_with("suppress_holes_below") { Act::Type("7 mm") } else { Act::Toggle };
            let before = values(&o);
            frame(&mut app, &mut o, &ins, Some((at.as_str(), act)));
            let after = values(&o);
            let changed = before.iter().zip(&after).filter(|(was, is)| was != is).count();
            assert_eq!((changed, after.len()), (1, before.len()), "{at}: {before:#?} became {after:#?}");
            // Nor does a later frame follow it up: the dialog does nothing until a button is pressed.
            frame(&mut app, &mut o, &ins, None);
            assert_eq!(values(&o), after, "{at}, a frame later");
        }
        // A card's box is that pair's `build` and no other pair's.
        let boxes: Vec<&String> = shown.editable.iter().filter(|at| at.ends_with("/build")).collect();
        let was: Vec<bool> = o.pairs.iter().map(|pair| pair.build).collect();
        frame(&mut app, &mut o, &ins, Some((boxes[1].as_str(), Act::Toggle)));
        let is: Vec<bool> = o.pairs.iter().map(|pair| pair.build).collect();
        assert_eq!(is.iter().zip(&was).map(|(is, was)| is != was).collect::<Vec<_>>(), (0..was.len()).map(|i| i == 1).collect::<Vec<_>>());
    }

    /// Rule 2: a button is an action that changes no other control. Find Pairs shows the pairs
    /// as cards: it writes no field, and a pair that already has a card keeps its Build value.
    #[test]
    fn find_pairs_changes_no_field_and_no_card_already_shown() {
        let (mut app, mut o, ins) = plate();
        frame(&mut app, &mut o, &ins, None);
        assert!(o.pairs.len() == 1 && o.pairs[0].build, "the wall the analysis is sure of starts ticked: {:?}", o.pairs);
        // The suggested limit is shown with the cards, not written into the box.
        assert_eq!(o.max_thickness, "");
        assert!(o.found_up_to.ends_with(" mm"), "{:?}", o.found_up_to);
        // Pressed again with nothing changed: nothing changes.
        let before = o.clone();
        frame(&mut app, &mut o, &ins, Some(("/midsurface_find_pairs", Act::Press)));
        assert_eq!(o, before);
        // The user leaves that pair out, changes every field, and asks for thicker walls.
        o.pairs[0].build = false;
        o.max_thickness = "50 mm".into();
        o.suppress_holes_below = "3 mm".into();
        (o.carry_holes, o.stitch, o.keep_original) = (false, false, false);
        let before = o.clone();
        frame(&mut app, &mut o, &ins, Some(("/midsurface_find_pairs", Act::Press)));
        assert_eq!(
            (&o.max_thickness, &o.suppress_holes_below, o.carry_holes, o.stitch, o.keep_original, &o.min_thickness, o.min_aspect),
            (&before.max_thickness, &before.suppress_holes_below, false, false, false, &before.min_thickness, before.min_aspect)
        );
        // The action's result: the limit used, and more cards. The card already shown is the
        // user's still; the new ones start as the analysis answers (these need a decision).
        assert_eq!(o.found_up_to, "50 mm");
        assert!(o.pairs.len() > 1, "{:?}", o.pairs);
        let kept: Vec<&Proposed> = o.pairs.iter().filter(|pair| pair.points == before.pairs[0].points).collect();
        assert!(matches!(kept[..], [pair] if !pair.build), "{kept:?}");
        // A refused Find Pairs (a limit that is no length) says why and changes no card or field.
        o.max_thickness = "nonsense(".into();
        let before = o.clone();
        frame(&mut app, &mut o, &ins, Some(("/midsurface_find_pairs", Act::Press)));
        assert!(o.error.is_some());
        assert_eq!(MidOpts { error: None, ..o.clone() }, before);
        // Another solid picked: the cards are that solid's pairs, so none of these carries over.
        app.run("solid.box", json!({"corner": [100, 0, 0], "length": 20, "width": 20, "height": 1, "body_name": "Shim"})).unwrap();
        let mut other = inputs();
        other[0].items = vec![Sel::Body { name: "Shim".into() }];
        o.max_thickness = String::new();
        frame(&mut app, &mut o, &other, None);
        assert_eq!(o.analysed.as_deref(), Some("Shim"));
        assert!(o.pairs.len() == 1 && o.pairs[0].build && o.error.is_none(), "{o:?}");
    }

    /// The window draws the cards with the kit's card: one header per pair, under Find Pairs.
    #[test]
    fn the_window_draws_a_card_per_pair() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.call("ui.resize", json!({"width": 1600, "height": 2200}));
        h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 2, "body_name": "Plate"})).unwrap();
        h.app.start("surface.midsurface");
        h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::Body { name: "Plate".into() }];
        h.frames(5);
        let button = crate::scenario::rect_of("dialog:action:midsurface_find_pairs").expect("Find Pairs is drawn");
        let headers = crate::scenario::rects("dialog:card_header:");
        assert_eq!(headers.len(), 1, "{headers:?}");
        assert!(button.bottom() <= headers[0].1.top(), "the cards are the button's result, under it: {button:?} {headers:?}");
        let build = crate::scenario::rect_of("dialog:checkbox:ui.midsurface.build").expect("the card's own box is drawn");
        let card = crate::scenario::rects("dialog:card:").into_iter().next().expect("the card is drawn").1;
        assert!(card.contains_rect(build), "the box is inside its card: {build:?} {card:?}");
    }
}
