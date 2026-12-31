//! The Midsurface dialog (#11439): the solid, the thickest and thinnest wall to pair across, Find
//! Pairs, one card per wall pair the analysis proposes, the options, what the result leaves out,
//! and the advanced limits. It builds `surface.midsurface`'s parameters with the pairs whose cards
//! are ticked.
//!
//! The dialog keeps three rules:
//! - A field changes its own value and nothing else. Typing a limit does not ask for the pairs
//!   again, and nothing but the user writes a box: an empty Max thickness means the analysis's
//!   suggestion, which the pairs' section shows.
//! - A button is an action that changes no other control. Find Pairs asks the read-only
//!   `surface.midsurface_analyze` for the pairs (it reads every face of the solid, so it is not
//!   asked on every keystroke) and shows them as cards. It writes no field, and a pair that
//!   already has a card keeps its Build value.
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
use crate::tool_form::{Field, Numeric};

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
    /// The two face points `surface.midsurface` takes for it. They are the pair's identity: Find
    /// Pairs keeps the card's Build value while it finds the same two points again.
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
    /// The thinnest wall to pair across, as typed; empty means 0. Sent to the analysis too, so Find
    /// Pairs proposes what the command will accept.
    pub min_thickness: String,
    /// How many times its thickness a wall's span must be before it needs no decision; `None` is
    /// the engine's default, which the row shows. Sent to the analysis too, so Find Pairs ticks
    /// what the feature was made with.
    pub min_aspect: Option<f64>,
    /// How far a freeform wall's sheet may lie from the true mid-surface, as typed; empty is the
    /// engine's default for each wall. Sent to the analysis too.
    pub tolerance: String,
    /// Open Advanced when the rows are next drawn: an edited feature uses a value in it. Taken by
    /// that frame, so the user can fold it again.
    pub show_advanced: bool,
    pub carry_holes: bool,
    /// Holes no wider than this are filled; empty keeps all.
    pub suppress_holes_below: String,
    pub keep_original: bool,
    pub stitch: bool,
    /// The cards: the pairs found for `analysed`, or an edited feature's stored pairs.
    pub pairs: Vec<Proposed>,
    /// The body the pairs were found for.
    pub analysed: Option<String>,
    /// The [`MidOpts::limits`] the pairs were found with: different ones ask for Find Pairs again
    /// (the ticked pairs may not be pairs under the new limits).
    pub proposed_with: [String; 3],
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
            show_advanced: false,
            carry_holes: true,
            suppress_holes_below: String::new(),
            keep_original: true,
            stitch: true,
            pairs: Vec::new(),
            analysed: None,
            proposed_with: Default::default(),
            found_up_to: String::new(),
            uncovered: Vec::new(),
            error: None,
        }
    }
}

impl MidOpts {
    /// What decides whether two faces are a pair the command builds: the thickest and the thinnest
    /// wall and the tolerance, as typed. `min_aspect` is not among them: it only decides which
    /// pairs start unticked, and a ticked pair is built whatever it says.
    fn limits(&self) -> [String; 3] {
        [&self.max_thickness, &self.min_thickness, &self.tolerance].map(|text| text.trim().to_string())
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
/// found with, and the faces left uncovered. It writes no field: every limit stays as typed,
/// and a pair that already has a card (the same two points) keeps its Build value, so only a pair
/// new to the list starts with the analysis's answer (ticked when it is sure of the pair).
fn propose(o: &mut MidOpts, reply: &Value) {
    // Rounded to a nanometre: a coarser rounding would show a tiny part's limit as 0 mm.
    o.found_up_to = format!("{} mm", (number(reply, "max_thickness") * 1e6).round() / 1e6);
    o.proposed_with = o.limits();
    let shown = std::mem::take(&mut o.pairs);
    o.pairs = reply
        .get("pairs")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|p| {
            let points = p.get("points").cloned().unwrap_or(Value::Null);
            let face = |i: usize| p.get("faces").and_then(|f| f.get(i)).and_then(Value::as_u64).unwrap_or(0);
            let notes: Vec<String> = p
                .get("notes")
                .and_then(Value::as_array)
                .map(|n| n.iter().filter_map(Value::as_str).map(str::to_string).collect())
                .unwrap_or_default();
            let sure = p.get("confidence").and_then(Value::as_str) == Some("high");
            let build = shown.iter().find(|card| card.points == points).map_or(sure, |card| card.build);
            let found = Found {
                faces: [face(0), face(1)],
                thickness: number(p, "thickness"),
                area: number(p, "area"),
                round: p.get("round").and_then(Value::as_bool).unwrap_or(false),
            };
            Proposed { points, found: Some(found), notes, build }
        })
        .collect();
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
            propose(o, &reply);
        }
        Err(e) => o.error = Some(e.to_string()),
    }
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

/// The rows: the limits, Find Pairs, the pairs' cards, the options, what is left uncovered and the
/// advanced limits. True when Enter was pressed in a field.
pub fn rows(app: &mut SolveApp, host: &mut impl ToolBody, o: &mut MidOpts, inputs: &[SelInput]) -> bool {
    let body = body_of(inputs);
    // The cards are the picked solid's pairs: another solid (or none) has none of them.
    if body != o.analysed {
        o.analysed = body.clone();
        o.pairs.clear();
        o.found_up_to.clear();
        o.uncovered.clear();
        o.error = None;
        if let Some(body) = &body {
            find_pairs(app, o, body);
        }
    }
    let mut enter = render(
        host,
        [
            Field::expr("midsurface_max_thickness", "ui.midsurface.max_thickness", &mut o.max_thickness, tr!(app, "ui.midsurface.suggested")),
            Field::expr("midsurface_min_thickness", "ui.midsurface.min_thickness", &mut o.min_thickness, "0")
                .with_help(tr!(app, "ui.midsurface.min_thickness_tip")),
        ],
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
        [Field::options(
            "midsurface_options",
            vec![
                Field::toggle("midsurface_carry_holes", "ui.midsurface.carry_holes", &mut o.carry_holes),
                Field::toggle("midsurface_stitch", "ui.midsurface.stitch", &mut o.stitch),
                Field::toggle("midsurface_keep_original", "ui.midsurface.keep_original", &mut o.keep_original),
            ],
        )],
    );
    if !o.uncovered.is_empty() {
        let ids: Vec<String> = (0..o.uncovered.len()).map(|i| format!("line_{i}")).collect();
        let lines = o.uncovered.iter().zip(&ids).map(|(line, id)| Field::hint(id, line)).collect();
        render(host, [Field::section("midsurface_uncovered", "ui.midsurface.uncovered_faces", true, lines)]);
    }
    enter | advanced(app, host, o)
}

/// The limits few parts need, folded unless an edited feature uses one.
fn advanced(app: &SolveApp, host: &mut impl ToolBody, o: &mut MidOpts) -> bool {
    // A value left alone stays unsent, the command's default: the row shows that default.
    let shown = o.min_aspect.unwrap_or(solidcraft_engine::doc::midsurface::Options::default().min_aspect);
    let (mut aspect, mut reset) = (shown, false);
    let limit = crate::length_input::shown(&app.session.doc, solidcraft_engine::doc::midsurface::FREE_TOLERANCE_CAP);
    let tolerance_tip = tr!(app, "ui.midsurface.tolerance_tip", limit = &limit);
    let enter = render(
        host,
        [Field::advanced(
            "midsurface_advanced",
            vec![
                Field::numeric(
                    "midsurface_min_aspect",
                    Numeric::Resettable("ui.midsurface.min_aspect", &mut aspect, 0.0..=f64::MAX, 0.1, "", o.min_aspect.is_some(), &mut reset),
                )
                .with_help(tr!(app, "ui.midsurface.min_aspect_tip")),
                Field::expr("midsurface_tolerance", "Tolerance", &mut o.tolerance, tr!(app, "Automatic")).with_help(&tolerance_tip),
            ],
        )
        .reveal(std::mem::take(&mut o.show_advanced))],
    );
    if reset {
        o.min_aspect = None;
    } else if aspect != shown {
        o.min_aspect = Some(aspect);
    }
    enter
}

/// `surface.midsurface`'s parameters: the solid, the ticked pairs, the limits and the options.
pub fn command(o: &MidOpts, inputs: &[SelInput]) -> Result<(&'static str, Value), String> {
    let body = body_of(inputs).ok_or_else(|| tr!("ui.midsurface.pick_solid"))?;
    let mut p = json!({"body": body, "carry_holes": o.carry_holes, "keep_original": o.keep_original, "stitch": o.stitch});
    // Always the ticked pairs: with none (nothing proposed, or none ticked) the engine would build
    // the pairs it is sure of, which the user has not seen.
    let ticked: Vec<Value> = o.pairs.iter().filter(|x| x.build).map(|x| x.points.clone()).collect();
    if ticked.is_empty() {
        return Err(tr!("ui.midsurface.tick_a_pair").to_string());
    }
    let limits = o.limits();
    if limits != o.proposed_with {
        let thickest = limits.first() != o.proposed_with.first();
        let why = if thickest { tr!("ui.midsurface.find_pairs_again") } else { tr!("ui.midsurface.find_pairs_again_limits") };
        return Err(why.to_string());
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
    Ok(("surface.midsurface", p))
}

/// The dialog of a Midsurface feature being edited: a ticked card per stored pair (Find Pairs
/// then shows what the analysis says of them, and the other pairs), its limits and options, and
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
        // an edit keeps them (`timeline.redefine`)
        faces_one_way: _,
        bridge_root_fillets: _,
        sheet_sides: _,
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
    let mut o = MidOpts {
        max_thickness: max_thickness.to_string(),
        proposed_with: Default::default(),
        min_thickness: min_thickness.as_ref().map(|e| e.to_string()).unwrap_or_default(),
        min_aspect: *min_aspect,
        tolerance: tolerance.as_ref().map(|e| e.to_string()).unwrap_or_default(),
        show_advanced: min_aspect.is_some() || tolerance.is_some(),
        carry_holes: *carry_holes,
        suppress_holes_below: suppress_holes_below.as_ref().map(|e| e.to_string()).unwrap_or_default(),
        keep_original: !*remove_original,
        stitch: *stitch,
        pairs,
        analysed: body.as_ref().map(|b| b.to_string()),
        found_up_to: String::new(),
        uncovered: Vec::new(),
        error: None,
    };
    // The stored pairs go with the stored limits.
    o.proposed_with = o.limits();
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
        propose(&mut o, &reply());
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
        propose(&mut o, &reply());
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
        propose(&mut tiny, &json!({"max_thickness": 0.00045, "pairs": []}));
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

    /// Each limit goes to the command and to Find Pairs as typed, so the cards are the pairs the
    /// command accepts; one left empty is left out (the engine's default).
    #[test]
    fn every_limit_is_sent_with_the_command_and_with_find_pairs() {
        let mut ins = inputs();
        ins[0].items = vec![Sel::Body { name: "Plate".into() }];
        let card = Proposed { points: json!([[1, 1, 2], [1, 1, 0]]), found: None, notes: Vec::new(), build: true };
        let sent = |min: &str, aspect: Option<f64>, tolerance: &str| {
            let mut o = MidOpts {
                min_thickness: min.into(),
                min_aspect: aspect,
                tolerance: tolerance.into(),
                pairs: vec![card.clone()],
                ..MidOpts::default()
            };
            o.proposed_with = o.limits();
            [command(&o, &ins).unwrap().1, analyze_params(&o, "Plate")]
        };
        for p in sent("1.5 mm", Some(8.0), "0.01 mm") {
            assert_eq!((&p["min_thickness"], &p["min_aspect"], &p["tolerance"]), (&json!("1.5 mm"), &json!(8.0), &json!("0.01 mm")));
        }
        for p in sent("", None, " ") {
            assert!(["min_thickness", "min_aspect", "tolerance", "max_thickness"].iter().all(|key| p.get(key).is_none()), "{p}");
        }
    }

    /// The ticked pairs were found with the limits then typed: a different thickness or tolerance
    /// asks for Find Pairs, the same one typed back doesn't, and Min width ratio never does (a
    /// ticked pair is built whatever the ratio says).
    #[test]
    fn a_changed_limit_asks_for_find_pairs_again() {
        let mut ins = inputs();
        ins[0].items = vec![Sel::Body { name: "Plate".into() }];
        let mut o = MidOpts::default();
        propose(&mut o, &reply());
        assert!(command(&o, &ins).is_ok());
        let refused = |o: &MidOpts| command(o, &ins).unwrap_err();
        let changed = MidOpts { max_thickness: "4 mm".into(), ..o.clone() };
        assert_eq!(refused(&changed), tr!("ui.midsurface.find_pairs_again"));
        for changed in [MidOpts { min_thickness: "1 mm".into(), ..o.clone() }, MidOpts { tolerance: "0.02 mm".into(), ..o.clone() }] {
            assert_eq!(refused(&changed), tr!("ui.midsurface.find_pairs_again_limits"));
            let mut again = changed.clone();
            propose(&mut again, &reply());
            assert!(command(&again, &ins).is_ok());
            assert!(command(&MidOpts { min_thickness: String::new(), tolerance: "  ".into(), ..changed }, &ins).is_ok());
        }
        assert!(command(&MidOpts { min_aspect: Some(2.0), ..o }, &ins).is_ok());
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
                    Element::Numeric(Numeric::Resettable(_, value, _, _, _, _, reset)) => {
                        self.editable.push(path);
                        match act {
                            Some(Act::Type(text)) => *value = text.parse().unwrap(),
                            // Its small button: the usual value again.
                            Some(Act::Press) => *reset = true,
                            _ => continue,
                        }
                        self.acted += 1;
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
            show_advanced,
            carry_holes,
            suppress_holes_below,
            keep_original,
            stitch,
            pairs,
            analysed,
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
            format!("show_advanced {show_advanced}"),
            format!("carry_holes {carry_holes}"),
            format!("suppress_holes_below {suppress_holes_below:?}"),
            format!("keep_original {keep_original}"),
            format!("stitch {stitch}"),
            format!("analysed {analysed:?}"),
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
        // The three lengths, the hole size, the ratio, the three options and a Build box per card.
        assert_eq!(shown.editable.len(), 8 + o.pairs.len(), "{:?}", shown.editable);
        for at in &shown.editable {
            let length = ["_thickness", "_suppress_holes_below", "_tolerance"].iter().any(|row| at.ends_with(row));
            let act = if at.ends_with("_min_aspect") {
                Act::Type("7")
            } else if length {
                Act::Type("7 mm")
            } else {
                Act::Toggle
            };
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
        (o.min_thickness, o.min_aspect, o.tolerance) = ("0.5 mm".into(), Some(3.0), "0.02 mm".into());
        (o.carry_holes, o.stitch, o.keep_original) = (false, false, false);
        let before = o.clone();
        frame(&mut app, &mut o, &ins, Some(("/midsurface_find_pairs", Act::Press)));
        assert_eq!(
            (&o.max_thickness, &o.suppress_holes_below, o.carry_holes, o.stitch, o.keep_original),
            (&before.max_thickness, &before.suppress_holes_below, false, false, false)
        );
        assert_eq!((&o.min_thickness, o.min_aspect, &o.tolerance), (&before.min_thickness, before.min_aspect, &before.tolerance));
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

    /// The rows in order: the two thicknesses and Find Pairs, the cards, the switches in Options,
    /// and the rare limits last, in Advanced.
    #[test]
    fn the_rows_follow_the_shared_order() {
        let (mut app, mut o, ins) = plate();
        let shown = frame(&mut app, &mut o, &ins, None);
        let top: Vec<&str> = shown.paths.iter().filter(|path| path.matches('/').count() == 1).map(|path| path.trim_start_matches('/')).collect();
        let rows = [
            "midsurface_max_thickness",
            "midsurface_min_thickness",
            "midsurface_find_pairs",
            "midsurface_pairs",
            "midsurface_suppress_holes_below",
            "midsurface_options",
            "midsurface_uncovered",
            "midsurface_advanced",
        ];
        assert_eq!(top, rows);
        let inside = |section: &str| shown.paths.iter().filter_map(|path| path.strip_prefix(&format!("/{section}/"))).collect::<Vec<_>>();
        assert_eq!(inside("midsurface_options"), ["midsurface_carry_holes", "midsurface_stitch", "midsurface_keep_original"]);
        assert_eq!(inside("midsurface_advanced"), ["midsurface_min_aspect", "midsurface_tolerance"]);
    }

    /// Min width ratio shows the command's default and stays unsent until it is changed; its small
    /// button takes the user's own value off again and touches nothing else.
    #[test]
    fn min_width_ratio_is_sent_only_when_it_is_the_users_own() {
        const ROW: &str = "/midsurface_advanced/midsurface_min_aspect";
        let (mut app, mut o, ins) = plate();
        frame(&mut app, &mut o, &ins, None);
        assert_eq!(o.min_aspect, None);
        let before = o.clone();
        frame(&mut app, &mut o, &ins, Some((ROW, Act::Type("30"))));
        assert_eq!(o.min_aspect, Some(30.0));
        // Find Pairs asks with it (the plate is 17.3 times as wide as thick) and says so in the
        // card, which keeps its tick.
        frame(&mut app, &mut o, &ins, Some(("/midsurface_find_pairs", Act::Press)));
        assert!(matches!(&o.pairs[..], [pair] if pair.build && !pair.notes.is_empty()), "{:?}", o.pairs);
        frame(&mut app, &mut o, &ins, Some((ROW, Act::Press)));
        assert_eq!(o.min_aspect, None);
        frame(&mut app, &mut o, &ins, Some(("/midsurface_find_pairs", Act::Press)));
        assert_eq!(o, before);
        // A solid picked with the ratio set: its pair starts unticked.
        let mut fresh = MidOpts { min_aspect: Some(30.0), ..MidOpts::default() };
        frame(&mut app, &mut fresh, &ins, None);
        assert!(matches!(&fresh.pairs[..], [pair] if !pair.build), "{:?}", fresh.pairs);
    }

    /// A 60 x 40 x 3 plate with a 2 mm wall, a 0.8 mm fin and a 6 mm post on it, and the
    /// midsurface "Mid" (the body "Sheet") a script made of it with `params`.
    fn bracket(params: Value) -> crate::scenario::Harness {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.call("ui.resize", json!({"width": 1600, "height": 2200}));
        for (corner, size, name) in [
            ([0, 0, 0], [60.0, 40.0, 3.0], "Bracket"),
            ([0, 0, 3], [60.0, 2.0, 25.0], "Wall"),
            ([15, 14, 3], [0.8, 18.0, 15.0], "Fin"),
            ([45, 20, 3], [6.0, 14.0, 12.0], "Post"),
        ] {
            let [length, width, height] = size;
            h.app.run("solid.box", json!({"corner": corner, "length": length, "width": width, "height": height, "body_name": name})).unwrap();
        }
        h.app.run("solid.combine", json!({"target": "Bracket", "tools": ["Wall", "Fin", "Post"], "operation": "join"})).unwrap();
        let mut p = json!({"body": "Bracket", "name": "Mid", "body_name": "Sheet"});
        p.as_object_mut().unwrap().extend(params.as_object().unwrap().clone());
        h.app.run("surface.midsurface", p).unwrap();
        h.frames(4);
        h
    }

    fn edit(h: &mut crate::scenario::Harness) {
        h.step(&json!({"call": "ui.editFeature", "params": {"feature": "Mid"}})).unwrap();
        h.frames(8);
    }

    fn ok(h: &mut crate::scenario::Harness) {
        h.step(&json!({"widget": "OK"})).unwrap();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
        h.frames(4);
    }

    fn click(h: &mut crate::scenario::Harness, handle: &str) {
        h.step(&json!({"click": {"handle": handle}})).unwrap();
        h.frames(3);
    }

    /// Replaces a row's text; empty text clears it.
    fn type_in(h: &mut crate::scenario::Harness, row: &str, text: &str) {
        click(h, &format!("dialog:{row}"));
        h.step(&json!({"key": "A", "cmd": true})).unwrap();
        h.step(&if text.is_empty() { json!({"key": "Backspace"}) } else { json!({"text": text}) }).unwrap();
        h.frames(3);
    }

    fn opts(h: &crate::scenario::Harness) -> MidOpts {
        match h.app.dialog.as_ref().map(|d| &d.kind) {
            Some(crate::dialogs::Kind::Surface(crate::dialogs_surface::Surf::Midsurface(o))) => o.clone(),
            _ => panic!("the Midsurface dialog is not open"),
        }
    }

    fn saved(h: &crate::scenario::Harness) -> FeatureKind {
        h.app.session.doc.find_feature("Mid").unwrap().kind.clone()
    }

    fn advanced_is_open() -> bool {
        crate::scenario::rect_of("dialog:row:Tolerance").is_some()
    }

    /// The saved thinnest wall, ratio and tolerance, and how many pairs are built.
    fn saved_limits(h: &crate::scenario::Harness) -> (Option<String>, Option<f64>, Option<String>, usize) {
        let FeatureKind::SurfaceMidsurface { min_thickness, min_aspect, tolerance, faces, .. } = saved(h) else { panic!("a midsurface") };
        (min_thickness.map(|e| e.to_string()), min_aspect, tolerance.map(|e| e.to_string()), faces.len() / 2)
    }

    /// A midsurface a script saved, opened and closed with OK, is the same feature: with each
    /// limit, with a ratio equal to the default, and with one far past any useful value.
    #[test]
    fn a_saved_midsurface_opened_and_closed_keeps_every_value() {
        let wall = json!([[[30, 0, 14], [30, 2, 15.5]]]);
        for (params, open) in [
            (json!({}), false),
            (json!({"min_thickness": "1 mm"}), false),
            (json!({"max_thickness": "8 mm", "min_aspect": 2}), true),
            (json!({"min_aspect": 5}), true),
            (json!({"min_aspect": 1e7, "pairs": wall}), true),
            (json!({"tolerance": "0.02 mm"}), true),
            (json!({"max_thickness": "8 mm", "min_thickness": "1 mm", "min_aspect": 2, "tolerance": "0.02 mm", "stitch": false}), true),
        ] {
            let mut h = bracket(params.clone());
            let before = saved(&h);
            edit(&mut h);
            assert_eq!(advanced_is_open(), open, "{params}: Advanced opens when a value in it is used");
            ok(&mut h);
            assert_eq!(saved(&h), before, "{params}");
        }
    }

    /// Every Midsurface window shares Advanced's remembered state. One that uses a value in it opens
    /// it all the same, also after a plain one left it folded, and the user can fold it again.
    #[test]
    fn advanced_opens_for_a_saved_value_after_a_plain_midsurface_left_it_folded() {
        let mut h = bracket(json!({}));
        let second = json!({"body": "Bracket", "name": "Second", "body_name": "Other", "tolerance": "0.02 mm"});
        h.app.run("surface.midsurface", second).unwrap();
        h.frames(4);
        edit(&mut h);
        assert!(!advanced_is_open());
        ok(&mut h);
        h.step(&json!({"call": "ui.editFeature", "params": {"feature": "Second"}})).unwrap();
        h.frames(8);
        assert_eq!(opts(&h).tolerance, "0.02 mm");
        assert!(advanced_is_open());
        click(&mut h, "dialog:section:Advanced");
        assert!(!advanced_is_open(), "folded by the user, it stays folded");
        ok(&mut h);
    }

    /// Each limit is typed in the window, OK waits for Find Pairs, and the feature gets it. Taken
    /// off again, each stays off when the feature is opened once more.
    #[test]
    fn the_limits_are_set_and_taken_off_in_the_window() {
        let mut h = bracket(json!({"max_thickness": "8 mm"}));
        // The plate, the wall and the fin; the post needs a decision.
        assert_eq!(saved_limits(&h), (None, None, None, 3));
        edit(&mut h);
        type_in(&mut h, "ui.midsurface.min_thickness", "1 mm");
        click(&mut h, "dialog:section:Advanced");
        type_in(&mut h, "ui.midsurface.min_aspect", "2");
        type_in(&mut h, "Tolerance", "0.02 mm");
        let o = opts(&h);
        assert_eq!((o.min_thickness.as_str(), o.min_aspect, o.tolerance.as_str()), ("1 mm", Some(2.0), "0.02 mm"));
        let d = h.app.dialog.clone().unwrap();
        assert_eq!(crate::dialogs::apply_commands(&h.app, &d).unwrap_err(), tr!("ui.midsurface.find_pairs_again_limits"));
        click(&mut h, "dialog:action:midsurface_find_pairs");
        ok(&mut h);
        // The fin is thinner than 1 mm; the post, 2.2 times as wide as thick, counts as a wall.
        assert_eq!(saved_limits(&h), (Some("1 mm".into()), Some(2.0), Some("0.02 mm".into()), 3));

        edit(&mut h);
        type_in(&mut h, "ui.midsurface.min_thickness", "");
        type_in(&mut h, "Tolerance", "");
        h.step(&json!({"widget": "Reset"})).unwrap();
        h.frames(3);
        let o = opts(&h);
        assert_eq!((o.min_thickness.as_str(), o.min_aspect, o.tolerance.as_str()), ("", None, ""));
        click(&mut h, "dialog:action:midsurface_find_pairs");
        ok(&mut h);
        // The fin is back; the post keeps the tick it had.
        assert_eq!(saved_limits(&h), (None, None, None, 4));
        let off = saved(&h);
        edit(&mut h);
        let o = opts(&h);
        assert_eq!((o.min_thickness.as_str(), o.min_aspect, o.tolerance.as_str()), ("", None, ""));
        ok(&mut h);
        assert_eq!(saved(&h), off, "the limits stay off");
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
