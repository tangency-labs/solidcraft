//! A step-by-step guide to build a harness, check it on the bench and install it, for someone who
//! has never seen it: supplies, cut list, pin maps, sleeving, tests and clips. Written as
//! Markdown to edit or HTML to print and tick off.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use cad_values::Vec3;

use crate::harness::{ClipKind, ClipMountingHole, Harness, NodeKind};
use crate::nailboard::Nailboard;
use crate::netlist::{BomConnectorRow, BomCoveringRow, ConnectorMeta, HarnessBom};
use crate::sheet::escape_markup;
use crate::wire_table::{WireGauge, format_color_name};

/// What the guide says besides what the harness knows.
#[derive(Clone, Debug, Default)]
pub struct BuildGuideContext {
    /// The name of the nailboard's file.
    pub nailboard_file: Option<String>,
    /// The joints that move the harness, with their travel: `Elbow (0° to 90°)`.
    pub moving_joints: Vec<String>,
    /// More notes on the installation.
    pub extra_notes: Vec<String>,
    /// The holes the clips are mounted in.
    pub mounting_holes: Vec<ClipMountingHole>,
    /// What each clip is, by tag; else what its hole is for, else a P-clamp.
    pub clip_kinds: BTreeMap<String, ClipKind>,
}

impl BuildGuideContext {
    fn hole(&self, tag: &str) -> Option<&ClipMountingHole> {
        self.mounting_holes.iter().find(|h| h.clip_tag == tag)
    }

    fn kind(&self, tag: &str) -> ClipKind {
        self.clip_kinds.get(tag).copied().or_else(|| self.hole(tag).map(|h| h.clip_kind)).unwrap_or_default()
    }
}

/// A guide, ready to be written out.
#[derive(Clone, Debug)]
pub struct BuildGuide {
    title: String,
    blocks: Vec<Block>,
}

/// How a run of text is set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Style {
    Plain,
    Bold,
    Code,
}

/// A line of text in runs.
type Line = Vec<(Style, String)>;

/// A numbered step, with things to tick off under it.
#[derive(Clone, Debug)]
struct Step {
    text: Line,
    checks: Vec<Line>,
}

#[derive(Clone, Debug)]
enum Block {
    Heading(u8, Line),
    Text(Line),
    Callout(Vec<Line>),
    Bullets(Vec<Line>),
    Checks(Vec<Line>),
    Steps(Vec<Step>),
    /// Column headings and rows. With `ticked`, each row starts with a box to tick.
    Table {
        ticked: bool,
        head: &'static [&'static str],
        rows: Vec<Vec<Line>>,
    },
}

/// Text with `**bold**` and `` `code` ``, where each `{}` is the next of `values` as it is: no
/// character of a value is markup.
fn line(template: &str, values: &[&str]) -> Line {
    let mut out: Line = Vec::new();
    let mut style = Style::Plain;
    let mut push = |style: Style, text: &str| match out.last_mut() {
        Some((last, run)) if *last == style => run.push_str(text),
        _ => out.push((style, text.to_owned())),
    };
    let mut values = values.iter();
    let mut rest = template;
    while let Some(c) = rest.chars().next() {
        let toggled = |to: Style| if style == to { Style::Plain } else { to };
        if let Some(after) = rest.strip_prefix("{}") {
            push(style, values.next().copied().unwrap_or(""));
            rest = after;
        } else if let Some(after) = rest.strip_prefix('`') {
            style = toggled(Style::Code);
            rest = after;
        } else if let Some(after) = rest.strip_prefix("**").filter(|_| style != Style::Code) {
            style = toggled(Style::Bold);
            rest = after;
        } else {
            let (text, after) = rest.split_at(c.len_utf8());
            push(style, text);
            rest = after;
        }
    }
    out.retain(|(_, run)| !run.is_empty());
    out
}

fn plain(text: &str) -> Line {
    line("{}", &[text])
}

fn code(text: &str) -> Line {
    line("`{}`", &[text])
}

fn or<'a>(text: &'a str, other: &'a str) -> &'a str {
    if text.trim().is_empty() { other } else { text }
}

fn place(p: Vec3) -> String {
    format!("[{:.2}, {:.2}, {:.2}]", p.x, p.y, p.z)
}

/// How wires end at a connector.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Termination {
    Crimp,
    SolderCup,
    ScrewFerrule,
    RingLug,
    ButtSplice,
    LeverNut,
    Bullet,
    QuickDisconnect,
    FactoryPotted,
}

impl Termination {
    /// Reads it from a connector's type and part numbers, the most telling words first.
    fn infer(connector_type: &str, mpn: &str, terminal_mpn: &str) -> Termination {
        const HINTS: &[(Termination, &[&str])] = &[
            (Termination::LeverNut, &["wago", "lever"]),
            (Termination::ButtSplice, &["butt", "splice", "19164-", "inline fuse", "0fhm"]),
            (Termination::RingLug, &["ring lug", "redcube", "crimp lug", "019193", "33462", "33463"]),
            (Termination::Bullet, &["bullet"]),
            (Termination::QuickDisconnect, &["quick", "spade", "faston", "520151", "520183", "omron", "v-15g"]),
            (Termination::FactoryPotted, &["potted", "flying lead", "factory", "hub motor"]),
            (Termination::ScrewFerrule, &["xb4", "screw", "ferrule", "terminal block", "kf301"]),
            (Termination::SolderCup, &["xt60", "xt30", "xt90", "barrel", "solder"]),
        ];
        let text = format!("{connector_type} {mpn} {terminal_mpn}").to_ascii_lowercase();
        let hinted = HINTS.iter().find(|(_, hints)| hints.iter().any(|hint| text.contains(hint)));
        hinted.map_or(Termination::Crimp, |(termination, _)| *termination)
    }

    fn of(connector: &BomConnectorRow) -> Termination {
        Termination::infer(&connector.connector_type, &connector.mpn, &connector.terminal_mpn)
    }
}

/// The tools the connectors, gauges and coverings call for.
fn tools(bom: &HarnessBom) -> Vec<&'static str> {
    let mut tools = vec![
        "Wire cutters (flush diagonal cutters) and metric ruler/tape measure",
        "Wire stripper covering all gauges in this harness",
        "Digital multimeter (continuity / beep mode + ohms) — REQUIRED before plugging anything in",
        "Label maker or heat-shrink wire markers + fine permanent marker",
        "Wide-format 1:1 print (or 100% poster-tiled print) + painter's tape + cardboard/plywood board for the nailboard",
    ];
    let ends = |any: &[Termination]| bom.connectors.iter().any(|c| any.contains(&Termination::of(c)));
    let says = |words: &[&str]| {
        bom.connectors.iter().any(|c| {
            let text = format!("{} {}", c.connector_type, c.mpn).to_ascii_lowercase();
            words.iter().any(|word| text.contains(word))
        })
    };
    if ends(&[Termination::Crimp, Termination::QuickDisconnect]) {
        tools.push("Open-barrel precision crimper (e.g. Engineer PA-09 / PA-24, or the maker's own hand crimper) for the contacts");
        tools.push("Pin extraction tool / fine tweezers (in case a pin goes into the wrong cavity)");
    }
    if ends(&[Termination::SolderCup, Termination::Bullet]) {
        tools.push("Temperature-controlled soldering iron (≥60 W, chisel tip), rosin-core solder & helping-hands vise for the solder cups");
    }
    if ends(&[Termination::ScrewFerrule]) {
        tools.push("Bootlace ferrule crimper + torque screwdriver (0.8–1.2 N·m) for screw-clamp terminal blocks");
    }
    let heavy = bom.wires.iter().any(|w| WireGauge::parse(&w.gauge).is_some_and(|g| g.nearest_awg() <= 10));
    if heavy || ends(&[Termination::RingLug]) || says(&["stud", "sb50"]) {
        tools.push("Heavy-duty hex/indent lug crimper for ring lugs and high-current contacts");
    }
    if !bom.coverings.is_empty() || ends(&[Termination::ButtSplice]) || says(&["heatshrink"]) {
        tools.push("Heat gun (or hot-air station) for heat-shrink boots & hot-knife/lighter to seal PET braid ends");
    }
    tools
}

/// A clip of the harness.
struct Clip<'a> {
    tag: &'a str,
    segment: &'a str,
    /// Where it is along the harness.
    along: String,
    bundle_od_mm: f64,
    is_strain_relief: bool,
}

/// The clips along the segments and at the nodes, each once.
fn clips<'a>(harness: &'a Harness) -> Vec<Clip<'a>> {
    let mut out: Vec<Clip<'_>> = Vec::new();
    // One that holds several bundles is for the thickest of them.
    let mut add = |clip: Clip<'a>| match out.iter_mut().find(|c| c.tag == clip.tag) {
        Some(known) => {
            known.bundle_od_mm = known.bundle_od_mm.max(clip.bundle_od_mm);
            known.is_strain_relief |= clip.is_strain_relief;
        }
        None => out.push(clip),
    };
    for segment in &harness.segments {
        for clip in &segment.clips {
            add(Clip {
                tag: &clip.tag,
                segment: &segment.id,
                along: format!("{:.0} mm from {}", clip.station_mm, segment.from_node),
                bundle_od_mm: segment.sizing.bundle_od_mm,
                is_strain_relief: clip.is_strain_relief,
            });
        }
        for node in [&segment.from_node, &segment.to_node].into_iter().filter_map(|id| harness.node(id)) {
            let NodeKind::Clip { tag, is_strain_relief, .. } = &node.kind else { continue };
            let od = harness.segments_at(&node.id).map(|s| s.sizing.bundle_od_mm).fold(0.0, f64::max);
            let along = format!("at {}", node.id);
            add(Clip { tag, segment: &segment.id, along, bundle_od_mm: od, is_strain_relief: *is_strain_relief });
        }
    }
    out
}

/// Writes the guide of a harness. `board` is its nailboard, if there is one.
pub fn build_guide(harness: &Harness, bom: &HarnessBom, board: Option<&Nailboard>, context: &BuildGuideContext) -> BuildGuide {
    let meta = &harness.netlist.metadata;
    let name = or(&bom.harness_name, or(&meta.pn, "harness"));
    let title = format!("Step-by-Step Wire Harness Build & Install Guide: {}", or(&meta.title, name));
    let mut guide = BuildGuide { title: title.clone(), blocks: vec![Block::Heading(1, plain(&title))] };
    let facts = vec![
        line("**Harness:** `{}` · **Part Number:** `{}` · **Rev:** `{}`", &[name, or(&meta.pn, name), or(&meta.revision, "A")]),
        line(
            "**Totals:** {} cut wires · {} connectors · {} segments · Estimated mass **{} g** (copper {} g)",
            &[
                &bom.wires.len().to_string(),
                &bom.connectors.len().to_string(),
                &harness.segments.len().to_string(),
                &format!("{:.1}", bom.total_harness_mass_g),
                &format!("{:.1}", bom.total_copper_mass_g),
            ],
        ),
        line("**Workmanship Standard:** IPC/WHMA-A-620 Class 2", &[]),
    ];
    guide.blocks.push(Block::Bullets(facts));
    let clips = clips(harness);
    guide.supplies(bom, &clips, context);
    guide.print_nailboard(board, context);
    guide.cut_wires(bom);
    guide.sleeves_first();
    guide.pin_maps(harness, bom);
    guide.bundle(harness, bom, board);
    guide.bench_check(bom);
    guide.install(harness, bom, &clips, context);
    guide
}

impl BuildGuide {
    fn heading(&mut self, level: u8, text: &str) {
        self.blocks.push(Block::Heading(level, plain(text)));
    }

    fn table(&mut self, ticked: bool, head: &'static [&'static str], rows: Vec<Vec<Line>>) {
        self.blocks.push(Block::Table { ticked, head, rows });
    }

    fn supplies(&mut self, bom: &HarnessBom, clips: &[Clip], context: &BuildGuideContext) {
        self.heading(2, "0. Before You Start — Supplies & Tools Checklist");
        self.heading(3, "Tools Needed");
        self.blocks.push(Block::Checks(tools(bom).into_iter().map(plain).collect()));

        self.heading(3, "Wire Stock to Buy / Pull from Bench (includes 10% cutting margin)");
        if bom.wire_spools.is_empty() {
            self.blocks.push(Block::Text(plain("No wires are assigned yet: import a WireViz netlist first.")));
        } else {
            let row = |s: &crate::wire_table::WireSpoolRow| {
                vec![
                    plain(&s.gauge),
                    plain(&s.color_name),
                    plain(&s.ul_style),
                    plain(&s.wire_count.to_string()),
                    plain(&format!("{:.0}", s.total_cut_length_mm)),
                    line("**{} m**", &[&format!("{:.1}", s.purchase_length_m)]),
                ]
            };
            const HEAD: &[&str] = &["Gauge", "Color", "Recommended Wire Spec", "# Cuts", "Total Cut (mm)", "Buy At Least (m)"];
            self.table(true, HEAD, bom.wire_spools.iter().map(row).collect());
        }

        self.heading(3, "Connectors & Crimp Terminals");
        if bom.connectors.is_empty() {
            self.blocks.push(Block::Text(plain("No connectors are recorded.")));
        } else {
            let row = |c: &BomConnectorRow| {
                vec![
                    code(&c.refdes),
                    plain(or(&c.connector_type, "-")),
                    code(or(&c.mpn, "TBD")),
                    plain(or(&c.terminal_mpn, "Per housing spec")),
                    plain(&format!("{}/{}", c.populated_pins, c.pincount)),
                    plain(or(&c.plating, "-")),
                ]
            };
            const HEAD: &[&str] = &["RefDes", "Description", "MPN", "Terminal MPN", "Populated Pins", "Plating"];
            self.table(true, HEAD, bom.connectors.iter().map(row).collect());
        }

        if !bom.coverings.is_empty() {
            self.heading(3, "Protective Sleeving & Heat-Shrink Boots");
            let row = |c: &BomCoveringRow| {
                vec![
                    code(&c.segment_id),
                    plain(&c.covering_kind),
                    plain(or(&c.mpn, "-")),
                    plain(or(&c.color, "-")),
                    plain(&format!("Ø{:.0} mm", c.nominal_id_mm)),
                    plain(&format!("{:.0} mm", c.cut_length_mm)),
                ]
            };
            const HEAD: &[&str] = &["Segment", "Covering", "MPN", "Color", "Nominal ID", "Cut Length"];
            self.table(true, HEAD, bom.coverings.iter().map(row).collect());
        }

        if !clips.is_empty() {
            self.heading(3, "Wire Restraints & Strain-Relief Mounting Hardware");
            let bolted = clips.iter().filter(|c| context.kind(c.tag).is_bolted()).count();
            let counts = [clips.len(), bolted, clips.len().saturating_sub(bolted)].map(|n| n.to_string());
            let [all, bolted, others] = &counts;
            let total = line("Total restraints: **{}** ({} bolted M4 P-clamps, {} tool-free / integrated / grommet).", &[all, bolted, others]);
            self.blocks.push(Block::Text(total));
            let row = |clip: &Clip| {
                let (kind, od) = (context.kind(clip.tag), clip.bundle_od_mm);
                let hardware = match kind {
                    ClipKind::PClamp => format!("Ø{:.0} mm EPDM-cushioned stainless P-clamp + M4 bolt", (od + 0.5).ceil().max(6.0)),
                    ClipKind::PrintedSaddle => "Integral printed U-saddle + nylon 6/6 zip-tie (0 bolts)".into(),
                    ClipKind::FirTree => "Push-mount fir-tree cable tie for a Ø6.5 mm hole (0 bolts)".into(),
                    ClipKind::ZipTieBridge => "Dual sheet-metal slots + nylon 6/6 zip-tie (0 bolts)".into(),
                    ClipKind::Grommet => format!("Snap-in EPDM grommet for Ø{:.0} mm panel bore (0 bolts)", (od + 3.0).ceil().max(8.0)),
                };
                vec![
                    code(clip.tag),
                    plain(kind.display_label()),
                    code(clip.segment),
                    plain(&format!("Ø{od:.1} mm")),
                    plain(&hardware),
                    plain(if clip.is_strain_relief { "Yes (lock snugly)" } else { "Guide" }),
                ]
            };
            const HEAD: &[&str] = &["Clip Tag", "Restraint Kind", "Segment", "Bundle OD", "Recommended Hardware", "Strain Relief"];
            self.table(true, HEAD, clips.iter().map(row).collect());
        }
    }

    fn print_nailboard(&mut self, board: Option<&Nailboard>, context: &BuildGuideContext) {
        self.heading(2, "Step 1 — Print & Set Up the 1:1 Nailboard Template");
        let mut steps = vec![match &context.nailboard_file {
            Some(file) => line("Print `{}` at **100% / Actual Size** (turn OFF \"Fit to Page\" in your PDF viewer!).", &[file]),
            None => line("Export and print the 1:1 nailboard PDF at **100% / Actual Size** (turn OFF \"Fit to Page\").", &[]),
        }];
        if let Some(board) = board {
            let size = board.bounds.size();
            if size.x > 270.0 || size.y > 200.0 {
                let size = format!("{:.0} × {:.0} mm", size.x, size.y);
                steps.push(line(
                    "The harness covers **{}**, more than a Letter or A4 sheet. Print it 1:1 on a wide-format plotter, or in your PDF viewer's **poster mode at 100% tile scale**, and tape the pages together along the border lines.",
                    &[&size],
                ));
            }
            for [a, b] in &board.clashes {
                steps.push(line("Segments `{}` and `{}` are drawn over each other for want of room: pin one clear of the other.", &[a, b]));
            }
        }
        steps.push(line(
            "**Verify Scale:** measure the printed `CALIBRATION BAR` with a ruler — it MUST read **100.0 mm** (±1 mm). If not, reprint at 100% scale.",
            &[],
        ));
        steps.push(line("Tape the sheet flat onto a board, and push nails at each `BREAKOUT` circle and connector corner so branches stay aligned while you route.", &[]));
        self.steps(steps);
    }

    fn steps(&mut self, steps: Vec<Line>) {
        self.blocks.push(Block::Steps(steps.into_iter().map(|text| Step { text, checks: vec![] }).collect()));
    }

    fn cut_wires(&mut self, bom: &HarnessBom) {
        self.heading(2, "Step 2 — Cut, Strip & Label Every Wire");
        if bom.wires.is_empty() {
            self.blocks.push(Block::Text(plain("There are no wires in the bill of materials.")));
            return;
        }
        self.blocks.push(Block::Text(line(
            "Cut every wire cleanly to the exact cut length below (it already includes the 3D path length, flex slack and connector strip allowance), then slip a printed label near **both ends**:",
            &[],
        )));
        let end = |refdes: &str, pin: u32, label: &str| line("`{}` ({})", &[&format!("{refdes}:{pin}"), or(label, "-")]);
        let rows = bom.wires.iter().map(|w| {
            vec![
                code(&w.wire_id),
                plain(&w.gauge),
                plain(&format_color_name(&w.color)),
                line("**{} mm**", &[&format!("{:.0}", w.cut_length_mm)]),
                plain(&format!("{:.1} / {:.1}", w.strip_a_mm, w.strip_b_mm)),
                end(&w.from_refdes, w.from_pin, &w.from_pin_label),
                end(&w.to_refdes, w.to_pin, &w.to_pin_label),
                code(&w.label_text),
            ]
        });
        const HEAD: &[&str] = &["Wire ID", "Gauge", "Color", "Cut Length", "Strip A / B (mm)", "End A", "End B", "Label Text"];
        self.table(true, HEAD, rows.collect());
    }

    fn sleeves_first(&mut self) {
        self.heading(2, "Step 3 — STOP! Slide Sleeving & Heat-Shrink On BEFORE Crimping End #2");
        let rule = line(
            "**Golden Rule of Harness Building:** once you crimp housings onto both ends of a bundle, you can no longer slide closed PET braid or heat-shrink tubing over the connectors!",
            &[],
        );
        self.blocks.push(Block::Callout(vec![rule]));
        self.steps(vec![
            line("Crimp and populate **one** connector end first (e.g. the trunk connector).", &[]),
            line("Lay the wires along the 1:1 nailboard, bundle them into their segments, and slide all **sleeving** and **breakout heat-shrink boots** on now.", &[]),
            line("Only after all sleeving and boots are on the wires, crimp and insert the second connector ends!", &[]),
        ]);
    }

    fn pin_maps(&mut self, harness: &Harness, bom: &HarnessBom) {
        self.heading(2, "Step 4 — Crimp & Populate Each Connector (Pin by Pin)");
        self.blocks.push(Block::Text(line(
            "For every crimp terminal: strip cleanly without nicking copper strands, crimp conductor wings onto bare copper and insulation wings onto the jacket, insert into the rear of the housing until you hear or feel a sharp **click**, then give a **gentle tug test** to verify it cannot back out.",
            &[],
        )));
        let mut pins: BTreeMap<&str, Vec<(u32, Vec<Line>)>> = BTreeMap::new();
        for w in &bom.wires {
            for (refdes, pin, label) in [(&w.from_refdes, w.from_pin, &w.from_pin_label), (&w.to_refdes, w.to_pin, &w.to_pin_label)] {
                let row = vec![
                    line("**{}**", &[&pin.to_string()]),
                    code(or(label, "-")),
                    code(&w.wire_id),
                    plain(&w.gauge),
                    plain(&format_color_name(&w.color)),
                ];
                pins.entry(refdes).or_default().push((pin, row));
            }
        }
        for (refdes, mut rows) in pins {
            rows.sort_by_key(|(pin, _)| *pin);
            let meta = harness.netlist.connectors.get(refdes).map(|c| &c.meta);
            let heading = match meta {
                Some(m) => line("Connector `{}` — {} (`{}`)", &[refdes, or(&m.connector_type, "connector"), or(&m.mpn, "TBD")]),
                None => line("Connector `{}`", &[refdes]),
            };
            self.blocks.push(Block::Heading(3, heading));
            self.blocks.push(Block::Bullets(termination_notes(meta)));
            const HEAD: &[&str] = &["Pin #", "Signal", "Wire ID", "Gauge", "Color"];
            self.table(true, HEAD, rows.into_iter().map(|(_, row)| row).collect());
        }
    }

    fn bundle(&mut self, harness: &Harness, bom: &HarnessBom, board: Option<&Nailboard>) {
        self.heading(2, "Step 5 — Route, Braid & Seal Breakouts on the Nailboard");
        let coverings: BTreeMap<&str, &BomCoveringRow> = bom.coverings.iter().map(|c| (c.segment_id.as_str(), c)).collect();
        let mut checks = Vec::new();
        for s in &harness.segments {
            let sizes = [s.length_mm, s.sizing.core_od_mm, s.sizing.bundle_od_mm].map(|mm| format!("{mm:.1}"));
            let [length, core, od] = &sizes;
            let mut text =
                line("`{}` (`{}` → `{}`): length **{} mm**, core Ø{} mm, covered **Ø{} mm**. ", &[&s.id, &s.from_node, &s.to_node, length, core, od]);
            text.extend(match coverings.get(s.id.as_str()) {
                Some(c) => {
                    let sizes = [c.nominal_id_mm, c.cut_length_mm].map(|mm| format!("{mm:.0}"));
                    let [id, cut] = &sizes;
                    line("Cover with **{}** (nominal ID **Ø{} mm**, cut length **{} mm**, as listed in step 0).", &[&c.covering_kind, id, cut])
                }
                None => plain("Bundle neatly with harness tape or zip-ties every 40–50 mm."),
            });
            if s.is_dynamic {
                let radius = format!("{:.0}", s.required_bend_radius_mm.ceil());
                text.extend(line(
                    " ⚠️ **DYNAMIC FLEX ZONE**: keep smooth bends of `R >= {} mm`, and put no rigid adhesive heat-shrink inside the flexing middle!",
                    &[&radius],
                ));
            }
            checks.push(text);
        }
        for closure in board.into_iter().flat_map(|b| &b.segments).filter_map(|s| s.loop_closure.as_ref()) {
            checks.push(line("Join the loose end marked `{}` on the nailboard to `{}`.", &[&closure.marker, &closure.node]));
        }
        self.blocks.push(Block::Checks(checks));
    }

    fn bench_check(&mut self, bom: &HarnessBom) {
        self.heading(2, "Step 6 — Bench Multimeter Check (BEFORE Plugging Anything In!)");
        self.blocks.push(Block::Text(line("Set your multimeter to **Continuity (beep)** mode:", &[])));
        let pairs = bom.wires.iter().map(|w| {
            let (from, to) = (format!("{}:{}", w.from_refdes, w.from_pin), format!("{}:{}", w.to_refdes, w.to_pin));
            line("`{}` ({}) ↔ `{}` ({}) — MUST BEEP (`< 1 Ω`)", &[&from, or(&w.from_pin_label, "-"), &to, or(&w.to_pin_label, "-")])
        });
        let mut steps = vec![
            Step { text: line("**Pin-to-Pin Continuity:** probe every pair — each MUST beep (`< 1 Ω`):", &[]), checks: pairs.collect() },
            Step {
                text: line(
                    "**CRITICAL Short-Circuit Check:** probe between every supply pin (such as `5V`, `12V`, `24V`, `VBAT`) and every ground pin — the meter MUST read `OL` (**open line, NO BEEP**)!",
                    &[],
                ),
                checks: vec![line("Confirmed `OL` (no shorts) between ALL supply pins and ALL ground pins!", &[])],
            },
            Step {
                text: line(
                    "**Adjacent-Pin Isolation Check:** on every multi-pin connector, probe adjacent cavities that no wire or splice of this harness joins (see the pairs above) — confirm `OL` (no whiskers or solder bridges).",
                    &[],
                ),
                checks: vec![],
            },
        ];
        if bom.connectors.iter().any(|c| c.refdes.to_ascii_uppercase().contains("ESTOP") || c.mpn.to_ascii_uppercase().contains("XB4")) {
            steps.push(Step {
                text: line("**E-Stop NC Functional Test:** probe across the E-stop loop pins — it MUST read `< 1 Ω` (closed) when released and `OL` (open) when the button is pressed!", &[]),
                checks: vec![],
            });
        }
        self.blocks.push(Block::Steps(steps));
    }

    fn install(&mut self, harness: &Harness, bom: &HarnessBom, clips: &[Clip], context: &BuildGuideContext) {
        self.heading(2, "Step 7 — Install & Clamp onto the Machine");
        let mut steps = vec![line("**Power OFF first:** confirm the main disconnect is **OFF** and any charger is unplugged.", &[])];
        for c in &bom.connectors {
            let what = match Termination::of(c) {
                Termination::ScrewFerrule => "Land the ferruled leads on `{}` ({}), torque the screws to **0.8–1.2 N·m**, and tug-test each wire.",
                Termination::SolderCup => "Mate `{}` ({}) firmly until seated; double-check **+ / −** polarity and strain-relieve its lead.",
                Termination::RingLug => {
                    "Seat ring lug `{}` ({}) flat on its stud with its washer and locknut, torque it, and close its protective boot where fitted."
                }
                Termination::ButtSplice => {
                    "Verify that splice `{}` ({}) is sealed; where it holds a fuse, insert the right rating and close the cap."
                }
                Termination::LeverNut => "Verify all levers on `{}` ({}) are snapped flat, and fix the block in place.",
                Termination::Bullet => "Mate bullet connectors `{}` ({}) color to color, and confirm the heat-shrink covers all exposed metal.",
                Termination::QuickDisconnect => "Slide the insulated receptacles onto the tabs of `{}` ({}) until fully seated.",
                Termination::FactoryPotted => "Route the potted leads of `{}` ({}) into the nearest strain-relief clamp with no tension.",
                Termination::Crimp => "Mate connector `{}` ({}) until its latch clicks home; verify **8–12 mm** of straight wire before any bend.",
            };
            steps.push(line(what, &[&c.refdes, or(&c.connector_type, "connector")]));
        }
        for clip in clips {
            let mut text = line("Secure bundle `{}` at clip `{}` ({})", &[clip.segment, clip.tag, &clip.along]);
            match context.hole(clip.tag) {
                Some(hole) => {
                    let how = match context.kind(clip.tag) {
                        ClipKind::PClamp => ", bolted flush onto `{}` at `{}` mm ({} M4 hole)",
                        ClipKind::FirTree => ", push-mounted into `{}` at `{}` mm ({} fir-tree hole, 0 bolts)",
                        ClipKind::ZipTieBridge => ", zip-tied through `{}` at `{}` mm ({}, 0 bolts)",
                        ClipKind::Grommet => ", seated in the grommet on `{}` at `{}` mm ({} panel bore, 0 bolts)",
                        ClipKind::PrintedSaddle => ", seated in the integral printed saddle on `{}` (0 bolts)",
                    };
                    text.extend(line(how, &[&hole.frame_body, &place(hole.hole_mm), &cutout(hole)]));
                }
                None if context.kind(clip.tag) == ClipKind::PrintedSaddle => {
                    text.extend(plain(", seated in its integral printed saddle + zip-tie (0 bolts)"))
                }
                None => {}
            }
            text.extend(if clip.is_strain_relief {
                line(" (**STRAIN-RELIEF CLAMP** — tighten snugly so the cable cannot slide!).", &[])
            } else {
                plain(" (route cleanly through the guide without pinching insulation).")
            });
            steps.push(text);
        }
        for joint in &context.moving_joints {
            steps.push(line(
                "**Full-Stroke Mechanical Dry Run:** slowly move joint `{}` through its entire travel by hand — verify the harness forms a gentle arc, never pulls taut, never kinks, and clears all metal edges and gears.",
                &[joint],
            ));
        }
        if context.moving_joints.is_empty() && harness.segments.iter().any(|s| s.is_dynamic) {
            steps.push(line(
                "**Full-Stroke Mechanical Dry Run:** slowly cycle every moving joint a flexing segment crosses through its full stroke by hand — verify smooth curves, no pinching, and no tension on connectors.",
                &[],
            ));
        }
        steps.push(line(
            "**Final Tug & Visual Inspection:** verify every connector latch is locked, no stray wire strands are visible, and close the service panels before turning main power ON.",
            &[],
        ));
        self.steps(steps);

        if !context.mounting_holes.is_empty() {
            self.heading(3, "Clip Mounting Holes & Cutouts");
            let row = |h: &ClipMountingHole| {
                vec![
                    code(&h.clip_tag),
                    plain(h.clip_kind.display_label()),
                    code(&h.frame_body),
                    code(&place(h.hole_mm)),
                    code(&place(h.surface_normal)),
                    plain(&cutout(h)),
                    plain(if h.edge_margin_ok { "OK" } else { "TOO NEAR AN EDGE" }),
                ]
            };
            const HEAD: &[&str] = &["Clip Tag", "Restraint Kind", "Part", "Center (X, Y, Z mm)", "Surface Normal", "Hole / Cutout", "Edge Margin"];
            self.table(false, HEAD, context.mounting_holes.iter().map(row).collect());
        }
        for note in &context.extra_notes {
            self.blocks.push(Block::Callout(vec![line("**Note:** {}", &[note])]));
        }
    }

    /// The guide as Markdown (GitHub's, for its tables and boxes to tick).
    pub fn to_markdown(&self) -> String {
        let mut out = String::new();
        for block in &self.blocks {
            match block {
                Block::Heading(level, text) => {
                    let _ = writeln!(out, "{} {}", "#".repeat(usize::from(*level)), markdown(text, false));
                }
                Block::Text(text) => {
                    let _ = writeln!(out, "{}", markdown(text, false));
                }
                Block::Callout(lines) => {
                    for text in lines {
                        let _ = writeln!(out, "> {}", markdown(text, false));
                    }
                }
                Block::Bullets(lines) => {
                    for text in lines {
                        let _ = writeln!(out, "- {}", markdown(text, false));
                    }
                }
                Block::Checks(lines) => {
                    for text in lines {
                        let _ = writeln!(out, "- [ ] {}", markdown(text, false));
                    }
                }
                Block::Steps(steps) => {
                    for (i, step) in steps.iter().enumerate() {
                        let number = format!("{}. ", i + 1);
                        let _ = writeln!(out, "{number}{}", markdown(&step.text, false));
                        for text in &step.checks {
                            let _ = writeln!(out, "{:indent$}- [ ] {}", "", markdown(text, false), indent = number.len());
                        }
                    }
                }
                Block::Table { ticked, head, rows } => {
                    let tick = |mark: &str| if *ticked { format!("| {mark} ") } else { String::new() };
                    let _ = writeln!(out, "{}| {} |", tick("Done"), head.join(" | "));
                    let _ = writeln!(out, "{}|{}", tick("---"), " --- |".repeat(head.len()));
                    for row in rows {
                        let cells: Vec<String> = row.iter().map(|cell| markdown(cell, true)).collect();
                        let _ = writeln!(out, "{}| {} |", tick("[ ]"), cells.join(" | "));
                    }
                }
            }
            out.push('\n');
        }
        out.truncate(out.trim_end().len());
        out.push('\n');
        out
    }

    /// The guide as an HTML page that stands alone, with boxes to tick.
    pub fn to_html(&self) -> String {
        const TICK: &str = "<input type=\"checkbox\">";
        let mut out = format!(
            "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<title>{}</title>\n<style>\n{STYLE}</style>\n</head>\n<body>\n",
            escape_markup(&self.title)
        );
        let checks = |lines: &[Line]| {
            let items: String = lines.iter().map(|text| format!("<li><label>{TICK} {}</label></li>\n", html(text))).collect();
            format!("<ul class=\"checklist\">\n{items}</ul>\n")
        };
        for block in &self.blocks {
            match block {
                Block::Heading(level, text) => {
                    let _ = writeln!(out, "<h{level}>{}</h{level}>", html(text));
                }
                Block::Text(text) => {
                    let _ = writeln!(out, "<p>{}</p>", html(text));
                }
                Block::Callout(lines) => {
                    for text in lines {
                        let _ = writeln!(out, "<div class=\"callout\">{}</div>", html(text));
                    }
                }
                Block::Bullets(lines) => {
                    out.push_str("<ul>\n");
                    for text in lines {
                        let _ = writeln!(out, "<li>{}</li>", html(text));
                    }
                    out.push_str("</ul>\n");
                }
                Block::Checks(lines) => out.push_str(&checks(lines)),
                Block::Steps(steps) => {
                    out.push_str("<ol>\n");
                    for step in steps {
                        let under = if step.checks.is_empty() { String::new() } else { format!("\n{}", checks(&step.checks)) };
                        let _ = writeln!(out, "<li>{}{under}</li>", html(&step.text));
                    }
                    out.push_str("</ol>\n");
                }
                Block::Table { ticked, head, rows } => {
                    out.push_str("<table><thead><tr>");
                    for cell in ticked.then_some("Done").iter().chain(head.iter()) {
                        let _ = write!(out, "<th>{}</th>", escape_markup(cell));
                    }
                    out.push_str("</tr></thead><tbody>\n");
                    for row in rows {
                        out.push_str("<tr>");
                        if *ticked {
                            let _ = write!(out, "<td>{TICK}</td>");
                        }
                        for cell in row {
                            let _ = write!(out, "<td>{}</td>", html(cell));
                        }
                        out.push_str("</tr>\n");
                    }
                    out.push_str("</tbody></table>\n");
                }
            }
        }
        out.push_str("</body>\n</html>\n");
        out
    }
}

/// What a clip needs cut into the part it is on.
fn cutout(hole: &ClipMountingHole) -> String {
    match (hole.clip_kind, hole.slot_size_mm) {
        (ClipKind::ZipTieBridge, slot) => {
            let [long, wide] = slot.unwrap_or([4.5, 2.0]);
            format!("2× {long:.1}×{wide:.1} mm slots")
        }
        (ClipKind::PrintedSaddle, _) => "none".into(),
        _ => format!("Ø{:.1} mm", hole.hole_diameter_mm),
    }
}

fn termination_notes(meta: Option<&ConnectorMeta>) -> Vec<Line> {
    let terminal = meta.and_then(|m| m.terminal_mpn.as_deref()).unwrap_or("");
    let termination = meta.map_or(Termination::Crimp, |m| Termination::infer(&m.connector_type, &m.mpn, terminal));
    let (note, value) = match termination {
        Termination::Crimp => {
            let mut notes = vec![line("**Orientation check:** find the molded **Pin 1 mark** on the housing before inserting pins.", &[])];
            if !terminal.trim().is_empty() {
                notes.push(line("**Crimp terminal:** `{}` — insert until its latch clicks, then tug-test.", &[terminal]));
            }
            if let Some(plating) = meta.and_then(|m| m.plating) {
                notes.push(line("**Plating check:** use **{}** crimp contacts only (never mix tin and gold).", &[plating.label()]));
            }
            return notes;
        }
        Termination::SolderCup => (
            "**Termination (Solder Cup):** slide heat-shrink tubing onto each lead BEFORE soldering! Verify the **+ / −** (or center-positive) markings, tin cup and wire, solder with no stray strands, and shrink insulation over each joint.",
            "",
        ),
        Termination::ScrewFerrule => (
            "**Termination (Screw Clamp + Ferrule):** crimp insulated bootlace ferrules (`{}`) onto the stripped ends, insert them fully into the clamps, and torque to **0.8–1.2 N·m**.",
            "per wire gauge",
        ),
        Termination::RingLug => (
            "**Termination (Ring Lug):** strip cleanly, crimp the closed-barrel ring lug (`{}`) with the proper hex/indent die, tug-test, and seal the barrel with adhesive-lined heat-shrink (with a protective boot on battery lugs).",
            "per stud & wire gauge",
        ),
        Termination::ButtSplice => (
            "**Termination (Heat-Shrink Butt Splice):** strip both leads, insert them fully into the adhesive-lined splice (`{}`), crimp with an insulated-terminal die, tug-test, and shrink until sealant flows at both ends.",
            "per wire gauge",
        ),
        Termination::LeverNut => (
            "**Termination (Lever Nut):** strip to the length marked on the block (usually **11 mm**, no ferrule), lift the lever, insert the wire fully, snap the lever down flush, and check the wire in the test window.",
            "",
        ),
        Termination::Bullet => (
            "**Termination (Bullet):** slide heat-shrink tubing onto each wire, solder it into its cup, and shrink the insulation flush up to the mating lip (gold mates with gold only).",
            "",
        ),
        Termination::QuickDisconnect => (
            "**Termination (Quick-Disconnect Receptacle):** crimp the insulated receptacle (`{}`) onto the stripped wire, tug-test, and slide it fully onto its tab until it locks.",
            "per tab & wire gauge",
        ),
        Termination::FactoryPotted => (
            "**Termination (Factory Potted Lead):** already terminated at the device; verify wire colors against the pin table before routing and strain-relieving the exit.",
            "",
        ),
    };
    vec![line(note, &[or(terminal, value)])]
}

const STYLE: &str = "\
body { font-family: system-ui, sans-serif; max-width: 980px; margin: 28px auto; padding: 0 20px; color: #111827; background: #fff; line-height: 1.5; }
h1 { font-size: 1.65rem; border-bottom: 2px solid #1d4ed8; padding-bottom: 8px; }
h2 { font-size: 1.25rem; margin-top: 28px; color: #1e3a8a; border-bottom: 1px solid #e5e7eb; padding-bottom: 4px; }
h3 { font-size: 1.05rem; margin-top: 18px; color: #374151; }
table { border-collapse: collapse; width: 100%; margin: 12px 0; font-size: 0.9rem; }
th, td { border: 1px solid #d1d5db; padding: 6px 8px; text-align: left; }
th { background: #f3f4f6; font-weight: 600; }
tr:nth-child(even) { background: #f9fafb; }
code { background: #f3f4f6; padding: 1px 5px; border-radius: 4px; font-size: 0.88em; }
.callout { background: #fffbeb; border-left: 4px solid #d97706; padding: 10px 14px; margin: 10px 0; }
ul.checklist { list-style: none; padding-left: 6px; }
li { margin: 6px 0; }
@media print { body { max-width: none; margin: 0; } .callout, tr { break-inside: avoid; } }
";

fn html(text: &Line) -> String {
    let run = |(style, text): &(Style, String)| {
        let text = escape_markup(text);
        match style {
            Style::Plain => text,
            Style::Bold => format!("<strong>{text}</strong>"),
            Style::Code => format!("<code>{text}</code>"),
        }
    };
    text.iter().map(run).collect()
}

/// A line of Markdown that reads as `text` and nothing else, in a table's cell or outside one.
fn markdown(text: &Line, in_cell: bool) -> String {
    let mut out = String::new();
    for (style, run) in text {
        // A line break would end the item or the row.
        let run: String = run.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
        if *style == Style::Code {
            // The fence is longer than any row of backticks inside it.
            let longest = run.split(|c| c != '`').map(str::len).max().unwrap_or(0);
            let (fence, pad) = ("`".repeat(longest + 1), if longest > 0 { " " } else { "" });
            // A cell ends at a `|` even within code.
            let run = if in_cell { run.replace('|', "\\|") } else { run };
            let _ = write!(out, "{fence}{pad}{run}{pad}{fence}");
            continue;
        }
        let mut escaped = String::with_capacity(run.len());
        let mut chars = run.chars().peekable();
        while let Some(c) = chars.next() {
            // An `&` is markup only at the start of an entity.
            let entity = c == '&' && chars.peek().is_some_and(|next| next.is_ascii_alphanumeric() || *next == '#');
            if entity || matches!(c, '\\' | '`' | '*' | '_' | '[' | ']' | '<' | '>' | '|' | '~') {
                escaped.push('\\');
            }
            escaped.push(c);
        }
        match style {
            Style::Bold => {
                let _ = write!(out, "**{}**", escaped.trim());
            }
            _ => out.push_str(&escaped),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harness::ClipStation;
    use crate::harness::samples::*;
    use crate::nailboard::{NailboardOptions, flatten_harness};
    use crate::netlist::{BomSegmentInput, build_harness_bom};

    /// A run with one wire and a clip of each kind.
    fn harness() -> Harness {
        let (a, b) = (port("A", v(0.0, 0.0, 0.0), Vec3::X), port("B", v(300.0, 0.0, 0.0), -Vec3::X));
        let mut segments = vec![straight("S", &a, &b, 7.0)];
        for (i, tag) in ["PC", "PS", "FT", "ZT", "GR"].into_iter().enumerate() {
            let station_mm = 50.0 * (i as f64 + 1.0);
            segments[0].clips.push(ClipStation { tag: tag.into(), station_mm, max_bundle_od_mm: None, is_strain_relief: i == 0 });
        }
        Harness::new(vec![a, b], segments, netlist(&[("W1", 20, "J_A", "J_B")])).unwrap()
    }

    fn bom(harness: &Harness) -> HarnessBom {
        let segment = BomSegmentInput {
            segment_id: "S".into(),
            arc_length_mm: 300.0,
            slack_fraction: 0.0,
            extra_length_mm: 0.0,
            core_od_mm: 7.0,
            bundle_od_mm: 7.0,
            covering: None,
            covered_length_mm: None,
        };
        build_harness_bom("H_TEST", &harness.netlist, &harness.assignment.routed, &[segment], &BTreeMap::new(), 5.0)
    }

    #[test]
    fn a_guide_has_every_step_in_both_formats() {
        let harness = harness();
        let board = flatten_harness(&harness, &NailboardOptions::default()).unwrap();
        let guide = build_guide(&harness, &bom(&harness), Some(&board), &BuildGuideContext::default());
        let md = guide.to_markdown();
        for text in ["IPC/WHMA-A-620 Class 2", "BEFORE Crimping End #2", "Bench Multimeter Check", "| [ ] | `W1:1` | 20 AWG |", "**Verify Scale:**"] {
            assert!(md.contains(text), "{text} is not in\n{md}");
        }
        assert!(md.contains("   - [ ] `J_A:1`"), "{md}");
        let html = guide.to_html();
        assert!(html.starts_with("<!DOCTYPE html>") && html.contains("type=\"checkbox\""));
        for tag in ["ul", "ol", "li", "table", "tr", "td", "strong", "code"] {
            let (open, close) = (html.matches(&format!("<{tag}>")).count(), html.matches(&format!("</{tag}>")).count());
            assert_eq!(open + html.matches(&format!("<{tag} ")).count(), close, "{tag}");
        }
    }

    #[test]
    fn a_clip_two_bundles_share_is_for_the_thicker() {
        let run = |id: &str, y: f64, od: f64| {
            let (a, b) = (port(&format!("{id}1"), v(0.0, y, 0.0), Vec3::X), port(&format!("{id}2"), v(100.0, y, 0.0), -Vec3::X));
            let mut segment = straight(id, &a, &b, od);
            segment.clips.push(ClipStation { tag: "C1".into(), station_mm: 50.0, max_bundle_od_mm: None, is_strain_relief: od > 5.0 });
            ([a, b], segment)
        };
        for ods in [[3.0, 10.0], [10.0, 3.0]] {
            let runs = [run("S", 0.0, ods[0]), run("T", 8.0, ods[1])];
            let nodes = runs.iter().flat_map(|(nodes, _)| nodes.clone()).collect();
            let harness = Harness::new(nodes, runs.into_iter().map(|(_, s)| s).collect(), netlist(&[])).unwrap();
            let clips: Vec<_> = clips(&harness).into_iter().map(|c| (c.tag, c.bundle_od_mm, c.is_strain_relief)).collect();
            assert_eq!(clips, [("C1", 10.0, true)]);
        }
    }

    #[test]
    fn every_clip_kind_has_its_hardware_and_its_hole() {
        let harness = harness();
        let kinds = [
            ("PC", ClipKind::PClamp),
            ("PS", ClipKind::PrintedSaddle),
            ("FT", ClipKind::FirTree),
            ("ZT", ClipKind::ZipTieBridge),
            ("GR", ClipKind::Grommet),
        ];
        let hole = |(tag, clip_kind): (&str, ClipKind)| ClipMountingHole {
            clip_tag: tag.into(),
            frame_body: "FRAME".into(),
            surface_point_mm: v(10.0, 0.0, 0.0),
            hole_mm: v(10.0, 8.0, 0.0),
            surface_normal: Vec3::Z,
            clip_offset_mm: 10.0,
            hole_diameter_mm: 4.5,
            edge_margin_ok: tag != "GR",
            clip_kind,
            slot_size_mm: None,
        };
        let context = BuildGuideContext { mounting_holes: kinds.map(hole).into(), ..BuildGuideContext::default() };
        let md = build_guide(&harness, &bom(&harness), None, &context).to_markdown();
        assert!(md.contains("(1 bolted M4 P-clamps, 4 tool-free / integrated / grommet)"));
        for (_, kind) in kinds {
            assert!(md.contains(kind.display_label()), "{kind:?}");
        }
        assert!(md.contains("2× 4.5×2.0 mm slots") && md.contains("at `[10.00, 8.00, 0.00]` mm"));
        assert_eq!(md.matches("TOO NEAR AN EDGE").count(), 1);
    }

    #[test]
    fn names_stay_text() {
        let mut harness = harness();
        harness.netlist.metadata.title = "<script>*x*".into();
        harness.netlist.connectors.get_mut("J_A").unwrap().meta.connector_type = "2|3 `way`\n{}".into();
        let guide = build_guide(&harness, &bom(&harness), None, &BuildGuideContext::default());
        let (md, html) = (guide.to_markdown(), guide.to_html());
        assert!(md.contains("\\<script\\>\\*x\\*") && md.contains("2\\|3 \\`way\\` {}"), "{md}");
        assert!(html.contains("&lt;script&gt;*x*") && !html.contains("<script>"));
        assert_eq!(markdown(&plain("A & B &lt;"), false), "A & B \\&lt;");
        assert_eq!(markdown(&code("a`|b"), true), "`` a`\\|b ``");
        // A row has as many cells as its heading.
        let cells = |row: &str| row.replace("\\|", "").matches('|').count();
        let rows: Vec<&str> = md.lines().skip_while(|l| !l.contains("| RefDes |")).take_while(|l| !l.is_empty()).collect();
        assert!(rows.len() == 4 && rows.iter().all(|row| cells(row) == cells(rows[0])), "{rows:?}");
    }
}
