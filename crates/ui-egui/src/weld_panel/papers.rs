//! The user's own weld papers in the panel (#24180 W38, W72): a procedure or a filler picked from them,
//! where the weld is not as the procedure it names says, what that covers, and the welder certificates
//! that cover the weld. Nothing is shown to one who has entered none. What is typed is compared; nothing
//! says that a procedure or a welder is qualified, and nothing here stops a weld.
use super::*;
use solidcraft_engine::cmd::weld_papers::{CertificateOffer, ProcedureOffer, WeldPapers};
use solidcraft_engine::doc::weld::{WeldSettings, WeldTreatment};
use solidcraft_engine::doc::weld_cover::{Fit, Point, worst};
use solidcraft_engine::doc::weld_procedure::{Filler, KeptProcedure};
use std::sync::Arc;

/// The certificates told one by one, and the parts named of one point: more would fill the column.
const MOST: usize = 4;

/// The weld papers of one panel.
#[derive(Clone, Default)]
pub struct Papers {
    /// What was read last ([`WeldPapers`]); none while nothing is kept. The dialog fills it.
    pub(crate) offered: Option<Arc<WeldPapers>>,
    /// The number of a procedure picked or applied here: the dialog gives it to the weld once the papers
    /// are read for the weld as it is ([`WeldPanelState::take_procedure`]).
    pub(crate) wanted: Option<String>,
    /// The procedure the weld was given here.
    taken: Option<Box<Taken>>,
    /// The user asked whose certificates they are; asked again in the next panel.
    whose: bool,
    /// The window's picture is being taken: whose they are stays out of it. The dialog says it, each frame.
    pub(crate) pictured: bool,
}

impl std::fmt::Debug for Papers {
    /// A problem report prints the open panel: nothing here of the user's own library, nor of the people in it.
    /// (A picture is thrown away when this text changes before it comes, so `pictured` must not be in it.)
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Papers").field("wanted", &self.wanted).finish_non_exhaustive()
    }
}

/// A procedure the weld was given: in force while the weld names it.
#[derive(Clone)]
struct Taken {
    number: String,
    /// The weld before, and as the procedure gave it.
    before: WeldSettings,
    given: WeldSettings,
    /// The copy the design has yet to take with the weld.
    copy: Option<KeptProcedure>,
}

impl Taken {
    /// What the procedure gave `weld`, and it still has, goes back to what it was before.
    fn take_back(&self, weld: &mut WeldSettings) {
        let (before, given) = (&self.before, &self.given);
        let mut own = weld.treatment.take().unwrap_or_default();
        let part = |of: &WeldSettings| of.treatment.clone().unwrap_or_default();
        let (was, gave) = (part(before), part(given));
        for (own, before, given) in [(&mut own.preheat, was.preheat, gave.preheat), (&mut own.pwht, was.pwht, gave.pwht)] {
            if *own == given {
                *own = before;
            }
        }
        // (one that says nothing is none)
        weld.treatment = Some(own).filter(|own| *own != WeldTreatment::default());
        for (own, before, given) in [
            (&mut weld.process, &before.process, &given.process),
            (&mut weld.position, &before.position, &given.position),
            (&mut weld.quality, &before.quality, &given.quality),
            (&mut weld.filler, &before.filler, &given.filler),
        ] {
            if *own == *given {
                own.clone_from(before);
            }
        }
        if weld.density == given.density {
            weld.density = before.density;
        }
    }
}

impl Papers {
    fn in_force(&self, wps: &str) -> Option<&Taken> {
        self.taken.as_deref().filter(|taken| taken.number == wps.trim())
    }
}

/// What a point of a cover, or a setting of a weld, is called.
fn called(name: &str) -> &'static str {
    match name {
        "process" | "processes" => tr!("ui.weld.papers.on.process"),
        "weld_kinds" => tr!("ui.weld.papers.on.weld_type"),
        "position" | "positions" => tr!("ui.weld.papers.on.position"),
        "materials" => tr!("ui.weld.papers.on.material"),
        "thickness_mm" => tr!("ui.weld.papers.on.thickness"),
        "outside_diameter_mm" => tr!("ui.weld.papers.on.diameter"),
        "progression" => tr!("ui.weld.papers.on.progression"),
        "backing" => tr!("ui.weld.papers.on.backing"),
        "filler_group" => tr!("ui.weld.papers.on.filler_group"),
        "filler_types" => tr!("ui.weld.library.test.type"),
        "layers" => tr!("ui.weld.library.test.layer"),
        "multiple_electrodes" => tr!("ui.weld.papers.on.electrodes"),
        "quality" => tr!("ui.weld.papers.on.quality"),
        "filler" => tr!("ui.weld.papers.on.filler"),
        "density" => tr!("ui.weld.papers.on.density"),
        _ => tr!("ui.weld.papers.on.treatment"),
    }
}

/// The points that are `fit`, each with what the weld has there; none where there is none.
fn points_said(points: &[Point], fit: Fit) -> Option<String> {
    let said = points.iter().filter(|point| point.fit == fit).map(|point| {
        let mut found: Vec<&str> = point.found.iter().take(MOST).map(String::as_str).collect();
        if found.is_empty() {
            return called(point.on).to_owned();
        }
        if point.found.len() > MOST {
            found.push("…");
        }
        format!("{} ({})", called(point.on), found.join("; "))
    });
    Some(said.collect::<Vec<_>>().join(", ")).filter(|said| !said.is_empty())
}

/// A procedure in the list: its number, that it is preliminary, and that not all of it can be compared.
fn listed(offer: &ProcedureOffer) -> String {
    let mut name = offer.number().to_owned();
    if offer.own.procedure.preliminary {
        name = tr!("ui.weld.papers.preliminary", number = &name);
    }
    match worst(&offer.points) {
        Fit::Fits => name,
        Fit::NotChecked => tr!("ui.weld.papers.partly", number = &name),
        Fit::Outside => tr!("ui.weld.papers.outside", number = &name),
    }
}

/// `names` under the row "None of these", the one at `current` chosen: what was chosen instead, if
/// anything was, `Some(None)` for none of them.
fn chosen(sink: &mut FieldsSink<'_>, id: &str, label: &str, names: Vec<String>, current: Option<usize>) -> Option<Option<usize>> {
    let options: Vec<&str> = std::iter::once(tr!("ui.weld.papers.none")).chain(names.iter().map(String::as_str)).collect();
    let before = current.map_or(0, |at| at + 1);
    let mut selected = before;
    render(sink, [Field::choice(id, label, &mut selected, &options)]);
    (selected != before).then(|| selected.checked_sub(1))
}

fn procedures(sink: &mut FieldsSink<'_>, state: &mut WeldPanelState, papers: &WeldPapers) {
    if !papers.procedures.is_empty() {
        let current = papers.procedures.iter().position(|offer| offer.number() == state.wps.trim());
        let names = papers.procedures.iter().map(listed).collect();
        match chosen(sink, "papers_procedure", tr!("ui.weld.papers.procedure"), names, current) {
            Some(Some(at)) => state.papers.wanted = papers.procedures.get(at).map(|offer| offer.number().to_owned()),
            Some(None) => state.wps.clear(),
            None => {}
        }
    }
    if papers.left_out > 0 {
        let line = tr!("ui.weld.papers.left_out", count = &papers.left_out.to_string());
        render(sink, [Field::hint("papers_left_out", &line)]);
    }
    let Some(offer) = papers.procedure(state.wps.trim()) else { return };
    if offer.another {
        render(sink, [Field::hint("papers_another", &tr!("ui.weld.papers.another", number = offer.number()))]);
    }
    state.differs_row(sink, "papers_apply");
    let (outside, unsure) = (points_said(&offer.points, Fit::Outside), points_said(&offer.points, Fit::NotChecked));
    if let Some(what) = &outside {
        render(sink, [Field::warning("papers_outside", &tr!("ui.weld.papers.not_covered", what = what))]);
    }
    if let Some(what) = &unsure {
        render(sink, [Field::hint("papers_unsure", &tr!("ui.weld.papers.not_checked", what = what))]);
    }
    if outside.is_none() && unsure.is_none() {
        render(sink, [Field::hint("papers_covers", tr!("ui.weld.papers.covers"))]);
    }
    // (their boxes are folded in the tail)
    let treatment = papers.settings.treatment.as_ref();
    for (id, name, text) in [
        ("papers_preheat", tr!("ui.weld.papers.preheat"), treatment.and_then(|t| t.preheat.as_deref())),
        ("papers_pwht", tr!("ui.weld.papers.pwht"), treatment.and_then(|t| t.pwht.as_deref())),
    ] {
        if let Some(text) = text {
            render(sink, [Field::value(id, name, text)]);
        }
    }
}

fn fillers(sink: &mut FieldsSink<'_>, state: &mut WeldPanelState, fillers: &[Filler]) {
    if fillers.is_empty() {
        return;
    }
    let current = fillers.iter().position(|own| own.designation == state.filler.trim());
    let name = |own: &Filler| own.product.as_ref().map_or_else(|| own.designation.clone(), |product| format!("{} · {product}", own.designation));
    match chosen(sink, "papers_filler", tr!("ui.weld.papers.filler"), fillers.iter().map(name).collect(), current) {
        Some(Some(at)) => {
            if let Some(own) = fillers.get(at) {
                state.filler.clone_from(&own.designation);
                if let Some(density) = own.density {
                    state.density = density.to_string();
                }
            }
        }
        Some(None) => state.filler.clear(),
        None => {}
    }
}

/// How many certificates cover the weld. Whose they are is data about people: listed once the user asks, and
/// never in a picture of the window, which the Assistant takes unasked and a problem report sends.
fn certificates(sink: &mut FieldsSink<'_>, asked: &mut bool, pictured: bool, held: &[CertificateOffer]) {
    if held.is_empty() {
        return;
    }
    let held: Vec<&CertificateOffer> = held.iter().filter(|own| worst(&own.points) != Fit::Outside).collect();
    if held.is_empty() {
        render(sink, [Field::hint("papers_no_certificate", tr!("ui.weld.papers.certificate_none"))]);
        return;
    }
    let expired = held.iter().filter(|own| own.expired.is_some()).count();
    let covers = held.iter().filter(|own| own.expired.is_none() && worst(&own.points) == Fit::Fits).count();
    let partly = held.len() - expired - covers;
    let count = tr!("ui.weld.papers.certificates", covers = &covers.to_string(), partly = &partly.to_string(), expired = &expired.to_string());
    render(sink, [Field::hint("papers_certificates", &count)]);
    let label = if *asked { tr!("ui.weld.papers.certificate_hide") } else { tr!("ui.weld.papers.certificate_show") };
    let mut clicked = false;
    render(sink, [Field::action("papers_whose", label, true, &mut clicked)]);
    *asked ^= clicked;
    if !*asked || pictured {
        return;
    }
    let line = |own: &&CertificateOffer| {
        let who = tr!("ui.weld.papers.certificate", welder = &own.welder_id, number = &own.certificate_no);
        match (&own.expired, points_said(&own.points, Fit::NotChecked)) {
            (Some(day), _) => tr!("ui.weld.papers.certificate_expired", who = &who, day = day),
            (None, Some(what)) => tr!("ui.weld.papers.certificate_partly", who = &who, what = &what),
            (None, None) => tr!("ui.weld.papers.certificate_covers", who = &who),
        }
    };
    for (n, line) in held.iter().take(MOST).map(line).enumerate() {
        render(sink, [Field::hint(&format!("papers_certificate_{n}"), &line)]);
    }
    if let Some(more) = held.len().checked_sub(MOST).filter(|more| *more > 0) {
        render(sink, [Field::hint("papers_more_certificates", &tr!("ui.weld.papers.certificate_more", count = &more.to_string()))]);
    }
}

impl WeldPanelState {
    /// The papers under the symbol's tail; nothing where nothing is kept.
    pub(crate) fn papers_group(&mut self, host: &mut impl ToolBody) {
        let Some(papers) = self.papers.offered.clone() else { return };
        group_titled(host, "papers", tr!("ui.weld.papers"), |sink| {
            if let Some(why) = &papers.unread {
                render(sink, [Field::warning("papers_unread", why)]);
            }
            procedures(sink, self, &papers);
            fillers(sink, self, &papers.fillers);
            let pictured = self.papers.pictured;
            certificates(sink, &mut self.papers.whose, pictured, &papers.certificates);
        });
    }

    /// That the weld is not as the procedure it names says, and in what, with one Apply; nothing where
    /// it is. Where the design only holds no copy of the user's own procedure, or an older one, that is said:
    /// Apply takes it.
    pub(crate) fn differs_row(&mut self, sink: &mut FieldsSink<'_>, id: &str) {
        let Some(papers) = self.papers.offered.clone() else { return };
        let number = self.wps.trim().to_owned();
        let Some(offer) = papers.procedure(&number).filter(|_| papers.settings.wps.as_ref() == Some(&number)) else { return };
        let taken = self.papers.in_force(&number).is_some_and(|taken| taken.copy.as_ref().is_some_and(|copy| copy.procedure == offer.own.procedure));
        if papers.differs.is_empty() && (!offer.uncopied || taken) {
            return;
        }
        let (line, what) = if papers.differs.is_empty() {
            (tr!("ui.weld.papers.not_in_design", number = &number), tr!("ui.weld.papers.differs_copy").to_owned())
        } else {
            let what = papers.differs.iter().map(|name| called(name)).collect::<Vec<_>>().join(", ");
            (tr!("ui.weld.papers.differs", number = &number), what)
        };
        let mut apply = false;
        render(sink, [Field::labeled_action(id, &line, tr!("ui.weld.papers.apply"), self.papers.wanted.is_none(), &mut apply)]);
        render(sink, [Field::hint(&format!("{id}_what"), &what)]);
        if apply {
            self.papers.wanted = Some(number);
        }
    }

    /// Give the weld the procedure picked ([`Papers::wanted`]), from papers read for the weld as it is now;
    /// whether there was one. As weld.procedure.apply gives it: what it does not say stays the weld's own.
    pub(crate) fn take_procedure(&mut self) -> bool {
        let (Some(number), Some(papers)) = (self.papers.wanted.take(), self.papers.offered.clone()) else { return false };
        let Some(offer) = papers.procedure(&number) else { return false };
        // (what another procedure gave here goes with that one)
        let mut before = papers.settings.clone();
        if let Some(taken) = self.papers.in_force(&self.wps) {
            taken.take_back(&mut before);
        }
        let given = offer.own.applied(&before);
        if let Some(process) = &given.process {
            self.process.clone_from(process);
        }
        self.wps = number.clone();
        self.position = given.position.clone().unwrap_or_default();
        self.quality = given.quality.clone().unwrap_or_default();
        self.filler = given.filler.clone().unwrap_or_default();
        // (typed as an expression it stays one)
        if given.density != papers.settings.density {
            self.density = given.density.map(|density| density.to_string()).unwrap_or_default();
        }
        // (not what the weld was saved with)
        let saved = self.treatment_saved.take();
        self.set_treatment(given.treatment.as_ref());
        self.treatment_saved = saved;
        let copy = offer.uncopied.then(|| offer.own.clone());
        self.papers.taken = Some(Box::new(Taken { number, before, given, copy }));
        true
    }

    /// The procedure the design takes its copy of once the weld is saved.
    pub(crate) fn procedure_to_copy(&self) -> Option<&KeptProcedure> {
        self.papers.in_force(&self.wps)?.copy.as_ref()
    }
}
