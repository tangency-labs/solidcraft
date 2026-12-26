//! Standards rules checked over a sheet's `drawing.scene` bundle and optional sheet exports.
//!
//! Each rule emits a structured [`Finding`] with a stable rule id, checklist number(s), standard
//! clause citation (ASME Y14.1/Y14.2/Y14.3/Y14.5/Y14.35/Y14.36, ISO 128/129/286/1101/1302/2768/
//! 3098/5455/5456/5457/7200, ASME B1.1/B1.13M/B4.1, AWS A2.4), sheet object, and a fix hint.

use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::TAU;
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::scene::{Box2, SegIndex, SheetBundle, Standard, TextEntry, lookup_dim_kind, seg_points, text_height_mm};

/// One standards finding on a sheet.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Finding {
    pub rule_id: String,
    pub checklist: String,
    pub clause: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub object: Option<String>,
    pub message: String,
    pub fix_hint: String,
}

/// Optional paths to exported sheet files checked alongside the scene.
#[derive(Clone, Debug, Default)]
pub struct ExportFiles<'a> {
    pub pdf: Option<&'a Path>,
    pub svg: Option<&'a Path>,
    pub dxf: Option<&'a Path>,
}

/// Standard sheet dimensions in millimetres (short side, long side): ISO 5457 A4-A0 and ASME Y14.1 A-F.
const STANDARD_SHEETS_MM: &[(&str, f64, f64)] = &[
    ("A4", 210.0, 297.0),
    ("A3", 297.0, 420.0),
    ("A2", 420.0, 594.0),
    ("A1", 594.0, 841.0),
    ("A0", 841.0, 1189.0),
    ("ANSI A", 215.9, 279.4),
    ("ANSI B", 279.4, 431.8),
    ("ANSI C", 431.8, 558.8),
    ("ANSI D", 558.8, 863.6),
    ("ANSI E", 863.6, 1117.6),
    ("ANSI F", 711.2, 1016.0),
];

/// ISO 128-20 preferred line widths in millimetres.
const ISO_LINE_WIDTHS_MM: &[f64] = &[0.13, 0.18, 0.25, 0.35, 0.5, 0.7, 1.0, 1.4, 2.0];

/// ISO 5455 preferred drawing scales (1:1, 1:2, 1:5, 1:10 ... and 2:1, 5:1, 10:1 ...).
const PREFERRED_SCALES: &[&str] = &[
    "50:1", "20:1", "10:1", "5:1", "2:1", "1:1", "1:2", "1:5", "1:10", "1:20", "1:50", "1:100", "1:200", "1:500", "1:1000", "1:2000", "1:5000",
    "1:10000",
];

const GDT_ALL: &[char] = &['⏤', '⏥', '○', '⌭', '⌒', '⌓', '∠', '⟂', '∥', '⌖', '◎', '⌯', '↗', '⌰'];
const GDT_FORM: &[char] = &['⏤', '⏥', '○', '⌭'];
const GDT_ORIENTATION: &[char] = &['∠', '⟂', '∥'];
const GDT_NON_CYL: &[char] = &['⏥', '⌭', '○', '⌒', '⌓'];
const GDT_NON_FOS: &[char] = &['⏥', '⌒', '⌓', '○', '⌭'];
const SURFACE_LAY_SYMBOLS: &[char] = &['=', '⊥', 'X', 'M', 'C', 'R', 'P'];

/// Run all standards rules over `bundle` for `standard`, plus any supplied export files.
pub fn evaluate(bundle: &SheetBundle, standard: Standard, exports: &ExportFiles<'_>) -> Vec<Finding> {
    let mut findings = Vec::new();
    let texts = collect_texts(bundle);

    check_sheet_and_text_heights(bundle, standard, &texts, &mut findings);
    check_title_block_and_notes(bundle, standard, &texts, &mut findings);
    check_views_and_scales(bundle, standard, &texts, &mut findings);
    check_lines_and_sections(bundle, standard, &mut findings);
    check_geometry_rules(bundle, standard, &mut findings);
    check_dimension_and_annotation_text(bundle, standard, &texts, &mut findings);
    check_exports(exports, &mut findings);

    // One finding per distinct (rule_id, checklist, clause, object, message).
    findings.sort();
    findings.dedup();
    findings
}

fn collect_texts(bundle: &SheetBundle) -> Vec<TextEntry<'_>> {
    let mut out = Vec::new();
    for (gi, g) in bundle.scene.groups.iter().enumerate() {
        let obj = g.object_key();
        for item in &g.items {
            if item.kind == "text" {
                out.push(TextEntry { group_kind: g.kind.as_str(), object: obj.clone(), group_index: gi, item });
            }
        }
    }
    out
}

fn push_finding(out: &mut Vec<Finding>, rule_id: &str, checklist: &str, clause: &str, object: Option<String>, message: String, fix_hint: &str) {
    out.push(Finding {
        rule_id: rule_id.to_string(),
        checklist: checklist.to_string(),
        clause: clause.to_string(),
        object,
        message,
        fix_hint: fix_hint.to_string(),
    });
}

fn check_sheet_and_text_heights(bundle: &SheetBundle, standard: Standard, texts: &[TextEntry<'_>], out: &mut Vec<Finding>) {
    let sc = &bundle.scene;
    let sheet_obj = bundle.sheet.clone().or_else(|| Some("sheet".to_string()));

    // Checklist 1: standard sheet size.
    if sc.size_mm.len() == 2 && sc.size_mm[0].is_finite() && sc.size_mm[1].is_finite() {
        let a = sc.size_mm[0].min(sc.size_mm[1]);
        let b = sc.size_mm[0].max(sc.size_mm[1]);
        let ok = STANDARD_SHEETS_MM.iter().any(|&(_, sa, sb)| (a - sa).abs() < 0.5 && (b - sb).abs() < 0.5);
        if !ok {
            push_finding(
                out,
                "sheet_size",
                "1",
                "ASME Y14.1 / ISO 5457",
                sheet_obj.clone(),
                format!("{:.1} x {:.1} mm is not a standard ISO A0-A4 or ANSI A-F sheet size", sc.size_mm[0], sc.size_mm[1]),
                "Pick a standard ISO 5457 (A4-A0) or ASME Y14.1 (ANSI A-F) paper size for the sheet.",
            );
        }
    }

    // Checklist 2: title, number, revision and size text height in the title block.
    let big_sheet = sc.size_mm.iter().copied().fold(0.0_f64, f64::max) >= 800.0;
    let title_min = if big_sheet { 6.0 } else { 3.0 };
    for entry in texts {
        if entry.group_kind == "title_block"
            && let Some(role) = entry.item.role.as_deref()
            && matches!(role, "title" | "number" | "revision" | "size")
            && let Some(h) = text_height_mm(entry.item, &sc.fonts)
            && h < title_min - 0.05
        {
            push_finding(
                out,
                "title_block_title_height",
                "2",
                "ASME Y14.2 §2.1 / ISO 3098-2",
                Some(entry.object_label()),
                format!("title-block {role} text is {h:.2} mm tall, under the {title_min:.1} mm minimum"),
                "Increase the title-block title, drawing number, size and revision lettering height to at least 3 mm (6 mm on A0/A1/D/E/F).",
            );
        }
    }

    // Checklist 3: view and section label lettering height.
    let label_min = if standard.is_asme() { 6.0 } else { 3.5 };
    for entry in texts {
        if entry.group_kind == "view_label"
            && entry.text().chars().any(char::is_alphanumeric)
            && let Some(h) = text_height_mm(entry.item, &sc.fonts)
            && h < label_min - 0.05
        {
            push_finding(
                out,
                "view_label_height",
                "3",
                if standard.is_asme() { "ASME Y14.2 §2.1" } else { "ISO 3098-2" },
                Some(entry.object_label()),
                format!("view label '{}' is {h:.2} mm tall, under the {label_min:.1} mm minimum", entry.text()),
                "Set view and section label text height to at least 6 mm for ASME or 3.5 mm for ISO.",
            );
        }
    }

    // Checklist 4-6: zone labels (4), title-block headings (5), general/dimension/note text (6).
    let mut worst: BTreeMap<&str, (f64, String)> = BTreeMap::new();
    for entry in texts {
        if !entry.text().chars().any(char::is_alphanumeric) {
            continue;
        }
        let min_h = match entry.group_kind {
            "drawing_border" if standard.is_asme() && is_zone_label_text(entry.text()) => 6.0,
            "title_block" => 2.5,
            "dimension" | "note" => 3.0,
            _ => continue,
        };
        if let Some(h) = text_height_mm(entry.item, &sc.fonts)
            && h < min_h - 0.05
        {
            match worst.get(entry.group_kind) {
                Some(&(prev, _)) if prev <= h => {}
                _ => {
                    worst.insert(entry.group_kind, (h, entry.object_label()));
                }
            }
        }
    }
    for (kind, (h, obj)) in worst {
        let (rule_id, checklist, min_h, clause, hint) = match kind {
            "drawing_border" => {
                ("zone_label_height", "4", 6.0, "ASME Y14.2 §2.1", "Set border zone letters and numbers to at least 6 mm tall on ASME sheets.")
            }
            "title_block" => (
                "title_block_text_height",
                "5",
                2.5,
                "ASME Y14.2 §2.1 / ISO 3098-2",
                "Keep title-block text at least 2.5 mm tall (adjust cell font size or text wrap).",
            ),
            _ => ("text_height", "6", 3.0, "ASME Y14.2 §2.1 / ISO 3098-2", "Set dimension and note text height to at least 3.0 mm on paper."),
        };
        push_finding(out, rule_id, checklist, clause, Some(obj), format!("{kind} text is {h:.2} mm tall, under the {min_h:.1} mm minimum"), hint);
    }

    // Checklist 7: consistent dimension text height across the sheet.
    let mut dim_heights: BTreeSet<i64> = BTreeSet::new();
    for entry in texts {
        if entry.group_kind == "dimension"
            && let Some(h) = text_height_mm(entry.item, &sc.fonts)
        {
            dim_heights.insert((h * 100.0).round() as i64);
        }
    }
    if dim_heights.len() > 1 {
        let listed: Vec<String> = dim_heights.iter().take(4).map(|v| format!("{:.2}", (*v as f64) / 100.0)).collect();
        push_finding(
            out,
            "text_height_consistency",
            "7",
            "ASME Y14.2 §2.1 / ISO 3098-2",
            sheet_obj,
            format!("dimension text uses {} distinct heights ({} mm) instead of one", dim_heights.len(), listed.join(", ")),
            "Use one uniform lettering height for all dimension values regardless of view scale.",
        );
    }
}

fn check_title_block_and_notes(bundle: &SheetBundle, standard: Standard, texts: &[TextEntry<'_>], out: &mut Vec<Finding>) {
    let sc = &bundle.scene;
    let sheet_obj = bundle.sheet.clone().or_else(|| Some("sheet".to_string()));
    let all_upper: String = texts.iter().map(|t| t.text()).collect::<Vec<_>>().join(" ").to_ascii_uppercase();

    // Checklist 8: units note present (ASME Y14.5-2018 §1.6 / ISO 129-1).
    let has_units_note = all_upper.contains("DIMENSIONS ARE IN")
        || all_upper.contains("DIMENSION ARE IN")
        || all_upper.contains("DIMENSIONS IN")
        || all_upper.contains("MILLIMET")
        || all_upper.contains("IN INCHES")
        || all_upper.contains("UNLESS OTHERWISE")
        || has_units_cell_declaration(&all_upper);
    if !has_units_note {
        push_finding(
            out,
            "units_note",
            "8",
            "ASME Y14.5-2018 §1.6 / ISO 129-1",
            sheet_obj.clone(),
            "no note states the sheet's primary dimension units".to_string(),
            "Add a units note such as 'UNLESS OTHERWISE SPECIFIED, DIMENSIONS ARE IN MILLIMETRES' (or INCHES).",
        );
    }

    // Checklist 59, 66: general tolerance stated on the sheet.
    let has_gen_tol = all_upper.contains('±') || all_upper.contains("ISO 2768") || all_upper.contains("TOLERANC");
    if !has_gen_tol {
        push_finding(
            out,
            "general_tolerance",
            "59, 66",
            "ASME Y14.5-2018 §1.4 / ISO 2768-1",
            sheet_obj.clone(),
            "no general tolerance is stated on the sheet".to_string(),
            "Include a general-tolerance block or cite ISO 2768-mK / decimal-place tolerances in the title block.",
        );
    }

    // Title-block presence and required fields (checklist 9, 11, 66).
    let tb_texts: Vec<&TextEntry<'_>> = texts.iter().filter(|t| t.group_kind == "title_block").collect();
    if !tb_texts.is_empty() {
        let tb_upper = tb_texts.iter().map(|t| t.text()).collect::<Vec<_>>().join(" | ").to_ascii_uppercase();
        let tb_obj = tb_texts.first().map(|t| t.object_label());

        // Checklist 9: material, finish, number, sheet, author, document/drawing type.
        let mut missing = Vec::new();
        if !tb_upper.contains("MATERIAL") {
            missing.push("material");
        }
        if !tb_upper.contains("FINISH") {
            missing.push("finish");
        }
        if !(tb_upper.contains("NUMBER") || tb_upper.contains("DWG NO") || tb_upper.contains("DWG. NO") || tb_upper.contains("IDENTIFICATION")) {
            missing.push("number");
        }
        if !tb_upper.contains("SHEET") {
            missing.push("sheet");
        }
        if !(tb_upper.contains("DRAWN") || tb_upper.contains("CREATED BY") || tb_upper.contains("AUTHOR")) {
            missing.push("author");
        }
        if !(tb_upper.contains("DOCUMENT TYPE")
            || tb_upper.contains("DRAWING TYPE")
            || tb_upper.contains("PART DRAWING")
            || tb_upper.contains("ASSEMBLY DRAWING"))
        {
            missing.push("type");
        }
        if !missing.is_empty() {
            push_finding(
                out,
                "title_block_fields",
                "9",
                "ASME Y14.1 / ISO 7200",
                tb_obj.clone(),
                format!("title block has no field for {}", missing.join(", ")),
                "Add the missing title-block fields (material, finish, drawing number, sheet, author, drawing type).",
            );
        }

        // Checklist 11: projection symbol (at least two concentric circles/arcs in title block).
        let arcs: usize = sc
            .groups
            .iter()
            .filter(|g| g.kind == "title_block")
            .flat_map(|g| &g.items)
            .filter(|it| it.kind == "stroke")
            .flat_map(|it| &it.path)
            .filter(|seg| matches!(seg.seg_type.as_str(), "arc" | "conic" | "circle"))
            .count();
        if arcs < 2 {
            push_finding(
                out,
                "projection_symbol",
                "11",
                "ASME Y14.3 §1.3 / ISO 5456-2",
                tb_obj.clone(),
                "title block shows no projection symbol (two concentric circles and cone)".to_string(),
                "Draw the third-angle (ASME) or first-angle (ISO) projection symbol in the title block.",
            );
        }

        // Checklist 66: ASME inch decimal-keyed tolerance block and angular tolerance.
        // ASME Y14.5-2018 §1.6.2 keys inch tolerances to decimal places (trailing zeros match
        // tolerance precision), whereas metric ASME §1.6.1 omits trailing zeros on whole numbers
        // and permits a uniform general tolerance (e.g. ±0.2 mm) or ISO 2768.
        if standard == Standard::AsmeInch && !has_asme_decimal_tolerance_key(&tb_upper) {
            push_finding(
                out,
                "asme_general_tolerance_keyed",
                "66",
                "ASME Y14.5-2018 §1.4, §1.6.2",
                tb_obj.clone(),
                "ASME inch general tolerance block is not keyed to decimal places (e.g. .XX ±.01, .XXX ±.005)".to_string(),
                "Add a decimal-place tolerance table (.X / .XX / .XXX or X.XX / X.XXX) to the ASME inch title block.",
            );
        }
        if !tb_upper.contains("ANGL") {
            push_finding(
                out,
                "general_angular_tolerance",
                "66",
                "ASME Y14.5-2018 §1.4 / ISO 2768-1",
                tb_obj,
                "title block states no general angular tolerance".to_string(),
                "State a default angular tolerance (for example 'ANGLES ±0.5°') in the title block.",
            );
        }
    }

    // Drawing-info checks (checklist 10, 12, 101).
    if let Some(di) = &bundle.drawing_info {
        let total = di.sheets.len();
        for (idx, sh) in di.sheets.iter().enumerate() {
            let num = idx + 1;
            let sh_obj = Some(format!("sheet:{num}"));
            let mut sheet_text: Option<&str> = None;
            let mut title_val: Option<&str> = None;
            let mut number_val: Option<&str> = None;
            for cell in &sh.title_block_cells {
                let name = cell.name.as_deref().unwrap_or("").to_ascii_lowercase();
                let val = cell.text.as_deref().unwrap_or("");
                if name.contains("sheet") && sheet_text.is_none() {
                    sheet_text = Some(val);
                }
                if name.contains("title") && title_val.is_none() {
                    title_val = Some(val);
                }
                if name.contains("number") && number_val.is_none() {
                    number_val = Some(val);
                }
            }
            if let Some(st) = sheet_text
                && !matches_sheet_n_of_total(st, num, total)
            {
                push_finding(
                    out,
                    "sheet_number",
                    "10",
                    "ASME Y14.1 / ISO 7200",
                    sh_obj.clone(),
                    format!("sheet {num} shows '{st}' instead of '{num} of {total}' or '{num}/{total}'"),
                    "Format the sheet field as 'n of N' or 'n/N' on every sheet.",
                );
            }
            if let Some(tv) = title_val
                && tv.trim().is_empty()
            {
                push_finding(
                    out,
                    "title_block_filled",
                    "12",
                    "ASME Y14.1 / ISO 7200",
                    sh_obj.clone(),
                    "title-block title field is empty".to_string(),
                    "Fill in the drawing title in the title block.",
                );
            }
            if let Some(nv) = number_val
                && nv.trim().is_empty()
            {
                push_finding(
                    out,
                    "title_block_filled",
                    "12",
                    "ASME Y14.1 / ISO 7200",
                    sh_obj,
                    "title-block drawing number field is empty".to_string(),
                    "Fill in the part/drawing identification number in the title block.",
                );
            }
        }

        // Checklist 101: revision rows.
        if let Some(revs) = &di.revisions {
            for row in &revs.rows {
                let rev = row.revision.as_deref().unwrap_or("");
                let desc = row.description.as_deref().unwrap_or("");
                let date = row.date.as_deref().unwrap_or("");
                let designer = row.designer.as_deref().unwrap_or("");
                let row_obj = Some(format!("revision:{rev}"));
                if date.trim().is_empty() || designer.trim().is_empty() || desc.trim().is_empty() {
                    push_finding(
                        out,
                        "revision_row_fields",
                        "101",
                        "ASME Y14.35",
                        row_obj.clone(),
                        format!("revision row '{rev}' lacks a date, description, or author"),
                        "Populate revision letter, date, description, and author for every revision row.",
                    );
                }
                if desc.trim().eq_ignore_ascii_case("SEE ECO") {
                    push_finding(
                        out,
                        "revision_description",
                        "101",
                        "ASME Y14.35",
                        row_obj.clone(),
                        format!("revision row '{rev}' says only 'See ECO'"),
                        "Write a concrete summary of the drawing change instead of 'See ECO'.",
                    );
                }
                let rev_upper = rev.trim().to_ascii_uppercase();
                if matches!(rev_upper.as_str(), "I" | "O" | "Q" | "S" | "Z") {
                    push_finding(
                        out,
                        "revision_letter",
                        "101",
                        "ASME Y14.35",
                        row_obj,
                        format!("revision letter '{rev}' is one normally skipped (I, O, Q, S, Z)"),
                        "Skip letters I, O, Q, S, and Z in revision sequences.",
                    );
                }
            }
        }
    }
}

fn check_views_and_scales(bundle: &SheetBundle, standard: Standard, texts: &[TextEntry<'_>], out: &mut Vec<Finding>) {
    let sheet_obj = bundle.sheet.clone().or_else(|| Some("sheet".to_string()));

    // Checklist 21: preferred scale series (ISO 5455).
    if let Some(scale) = bundle.scale.as_deref()
        && !is_preferred_scale(scale)
    {
        push_finding(
            out,
            "preferred_scale",
            "21",
            "ISO 5455 / ASME Y14.1",
            sheet_obj,
            format!("sheet scale '{scale}' is not in the preferred scale series (1:1, 1:2, 1:5, 1:10... or 2:1, 5:1, 10:1...)"),
            "Choose a standard scale from the 1-2-5 decade series (ISO 5455).",
        );
    }
    for (vid, vi) in &bundle.view_info {
        if let Some(scale) = vi.scale.as_deref()
            && !is_preferred_scale(scale)
        {
            push_finding(
                out,
                "preferred_scale",
                "21",
                "ISO 5455 / ASME Y14.1",
                Some(format!("view:{vid}")),
                format!("view scale '{scale}' is not in the preferred scale series"),
                "Choose a standard scale from the 1-2-5 decade series (ISO 5455).",
            );
        }
    }

    // View boxes and labels.
    let mut boxes: BTreeMap<&str, Box2> = BTreeMap::new();
    for o in &bundle.objects {
        if o.kind == "view"
            && let Some(b) = o.boundary_mm.or(o.bounds_mm)
        {
            boxes.insert(o.object.as_str(), b);
        }
    }
    let mut labelled: BTreeMap<&str, bool> = BTreeMap::new();
    for vr in &bundle.views {
        labelled.insert(vr.view.as_str(), vr.label.as_ref().is_some_and(|l| l.drawn));
    }

    // Checklist 14 & 15: projected view position (first vs third angle) and alignment with front view.
    if let Some(Some(front_id)) = bundle.roles.get("view")
        && let (Some(&fb), Some(fi)) = (boxes.get(front_id.as_str()), bundle.view_info.get(front_id))
        && let Some(fdir) = &fi.direction
        && let (Some(fx), Some(fy)) = (fdir.x, fdir.y)
    {
        let fc = [(fb.min[0] + fb.max[0]) * 0.5, (fb.min[1] + fb.max[1]) * 0.5];
        let third_angle = standard.is_asme();
        for (vid, vi) in &bundle.view_info {
            if vid == front_id || vi.kind.as_deref() != Some("projected") || vi.parent.as_deref() != Some(front_id.as_str()) {
                continue;
            }
            let (Some(&b), Some(vdir)) = (boxes.get(vid.as_str()), &vi.direction) else {
                continue;
            };
            let Some(d) = vdir.direction else {
                continue;
            };
            let c = [(b.min[0] + b.max[0]) * 0.5, (b.min[1] + b.max[1]) * 0.5];
            for (axis, f_ax, name) in [(1usize, fy, "above/below"), (0usize, fx, "right/left")] {
                let k = dot3(d, f_ax);
                if (k.abs() - 1.0).abs() > 1e-6 {
                    continue;
                }
                let seen_from_plus = k < 0.0;
                let want_plus = if third_angle { seen_from_plus } else { !seen_from_plus };
                if (c[axis] > fc[axis]) != want_plus {
                    let method = if third_angle { "third" } else { "first" };
                    push_finding(
                        out,
                        "view_position",
                        "14",
                        if third_angle { "ASME Y14.3 §1.3" } else { "ISO 128-30" },
                        Some(format!("view:{vid}")),
                        format!("projected view sits on the wrong side ({name}) of the front view for {method}-angle projection"),
                        "Move the projected view to the side matching the sheet's projection angle.",
                    );
                }
                let other = 1 - axis;
                let off_min = (b.min[other] - fb.min[other]).abs();
                let off_max = (b.max[other] - fb.max[other]).abs();
                let off = off_min.max(off_max);
                if off > 0.05 {
                    push_finding(
                        out,
                        "view_alignment",
                        "15",
                        "ASME Y14.3 §1.3 / ISO 128-30",
                        Some(format!("view:{vid}")),
                        format!("projected view is not lined up with the front view (off by {off:.3} mm)"),
                        "Align projected views horizontally or vertically with their parent view.",
                    );
                }
            }
        }
    }

    // Checklist 18: auxiliary, section, and detail views must be labelled.
    for (vid, vi) in &bundle.view_info {
        if let Some(kind) = vi.kind.as_deref()
            && matches!(kind, "auxiliary" | "section" | "detail")
            && !labelled.get(vid.as_str()).copied().unwrap_or(false)
        {
            let article = if kind.starts_with('a') { "an" } else { "a" };
            push_finding(
                out,
                "view_label",
                "18",
                "ASME Y14.3 §3 / ISO 128-30",
                Some(format!("view:{vid}")),
                format!("{article} {kind} view has no label"),
                "Display a view label (e.g. 'SECTION A-A', 'VIEW B', 'DETAIL C') on every section, auxiliary, and detail view.",
            );
        }
    }

    // Checklist 19: projected view moved out of alignment with its parent must be labelled.
    for (vid, vi) in &bundle.view_info {
        if vi.kind.as_deref() != Some("projected") {
            continue;
        }
        let Some(par) = vi.parent.as_deref() else {
            continue;
        };
        let (Some(&b), Some(&pb)) = (boxes.get(vid.as_str()), boxes.get(par)) else {
            continue;
        };
        let aligned = (0..2).any(|i| (b.min[i] - pb.min[i]).abs() <= 0.05 && (b.max[i] - pb.max[i]).abs() <= 0.05);
        if !aligned && !labelled.get(vid.as_str()).copied().unwrap_or(false) {
            push_finding(
                out,
                "view_moved_label",
                "19",
                "ASME Y14.3 §1.3 / ISO 128-30",
                Some(format!("view:{vid}")),
                "projected view moved out of line with its parent has no label".to_string(),
                "Either realign the projected view with its parent or display an identifying view label.",
            );
        }
    }

    // Checklist 20: detail view label must state its scale.
    for entry in texts {
        if entry.group_kind == "view_label" {
            let trimmed = entry.text().trim_start();
            if trimmed.len() >= 6 && trimmed[..6].eq_ignore_ascii_case("DETAIL") && !contains_scale_token(trimmed) {
                push_finding(
                    out,
                    "detail_scale",
                    "20",
                    "ASME Y14.3 §4.5 / ISO 128-34",
                    Some(entry.object_label()),
                    format!("detail view label '{}' gives no scale", entry.text()),
                    "Include the detail scale (such as '2:1' or '3X') in the detail view label.",
                );
            }
        }
    }
}

fn check_lines_and_sections(bundle: &SheetBundle, standard: Standard, out: &mut Vec<Finding>) {
    let groups = &bundle.scene.groups;
    let sheet_obj = bundle.sheet.clone().or_else(|| Some("sheet".to_string()));

    // Collect rounded stroke widths by group kind.
    let mut widths: BTreeMap<&str, BTreeSet<i64>> = BTreeMap::new();
    for g in groups {
        for it in &g.items {
            if it.kind == "stroke"
                && let Some(w) = it.width_mm
                && w.is_finite()
                && w > 0.0
            {
                widths.entry(g.kind.as_str()).or_default().insert((w * 1000.0).round() as i64);
            }
        }
    }

    let wide = widths.get("view").and_then(|s| s.iter().next_back().copied()).map(|v| (v as f64) / 1000.0).unwrap_or(0.0);
    let mut thin_set: BTreeSet<i64> = BTreeSet::new();
    for kind in ["dimension", "centre_mark", "centre_line", "note", "hatch", "balloon"] {
        if let Some(s) = widths.get(kind) {
            thin_set.extend(s.iter().copied());
        }
    }
    let thin: Vec<f64> = thin_set.iter().map(|&v| (v as f64) / 1000.0).collect();

    // Checklist 23-24: one thin line width, half the wide width; ASME ~0.6/0.3 mm.
    if wide > 0.0 && !thin.is_empty() {
        if thin.len() > 1 {
            push_finding(
                out,
                "line_pair_thin_consistency",
                "23-24",
                "ASME Y14.2 §3 / ISO 128-20",
                sheet_obj.clone(),
                format!("thin lines use {} widths ({:?} mm) instead of one", thin.len(), thin),
                "Use one consistent thin line width across dimensions, centre marks, centre lines, notes, hatches, and balloons.",
            );
        }
        if thin.iter().any(|&t| t > 0.0 && wide / t < 1.9) {
            push_finding(
                out,
                "line_pair_ratio",
                "24",
                "ASME Y14.2 §3 / ISO 128-20",
                sheet_obj.clone(),
                format!("wide line {wide} mm is not about twice the thin line width {thin:?} mm"),
                "Select a line group where visible lines are at least 2x the thin line width.",
            );
        }
        // ASME Y14.2-2014 §3.1: approximate thick ~0.6 mm (0.032 in = 0.813 mm) and thin ~0.3 mm (0.016 in = 0.406 mm).
        if standard.is_asme() && !((0.55 - 1e-9..=0.85).contains(&wide) && thin.iter().all(|&t| (0.27 - 1e-9..=0.45).contains(&t))) {
            push_finding(
                out,
                "line_pair_asme_weights",
                "24",
                "ASME Y14.2 §3.1",
                sheet_obj,
                format!("ASME wants about 0.6 mm (0.032 in) wide and 0.3 mm (0.016 in) thin lines, got {wide} mm and {thin:?} mm"),
                "Set the drawing line group to 0.7 (0.7 mm wide / 0.35 mm thin) and use one consistent thin width for ASME sheets.",
            );
        }
    }

    // Heaviest stroke among views, borders, and title blocks for cutting-plane weight check (32).
    let heaviest = groups
        .iter()
        .filter(|g| matches!(g.kind.as_str(), "view" | "drawing_border" | "title_block"))
        .flat_map(|g| &g.items)
        .filter(|it| it.kind == "stroke")
        .filter_map(|it| it.width_mm.filter(|w| w.is_finite()))
        .fold(0.0_f64, f64::max);

    for g in groups {
        let obj = g.object_key().map(|id| format!("{}:{id}", g.kind)).or_else(|| Some(g.kind.clone()));
        let mut group_max_w = 0.0_f64;
        for it in &g.items {
            let pat = it.pattern.as_ref().map(|p| p.lengths_mm.as_slice()).unwrap_or(&[]);
            // Checklist 28: phantom lines (6-element long-short-short) on the part itself.
            if pat.len() == 6 && g.kind == "view" && !g.adjacent.unwrap_or(false) {
                push_finding(
                    out,
                    "phantom_line",
                    "28",
                    "ASME Y14.2 §3.6 / ISO 128-24",
                    obj.clone(),
                    "phantom line (long-short-short) appears on the part itself".to_string(),
                    "Reserve phantom lines for alternate positions or adjacent/neighbouring parts.",
                );
            }
            if it.kind != "stroke" {
                continue;
            }
            if let Some(w) = it.width_mm
                && w.is_finite()
                && w > 0.0
            {
                group_max_w = group_max_w.max(w);
                // Checklist 25: ISO 128-20 §3.2 width series (nominal 0.13-2.0 mm, ±5% relative
                // tolerance; ISO 128-20 allows ±10% and ISO 5456-2 uses h/20 = 0.175 mm for h=3.5).
                if standard == Standard::Iso && ISO_LINE_WIDTHS_MM.iter().all(|&s| (w - s).abs() > 0.05 * s) {
                    push_finding(
                        out,
                        "iso_line_width",
                        "25",
                        "ISO 128-20 §3.2",
                        obj.clone(),
                        format!("line width {w} mm is not in the ISO 128 series (0.13-2.0 mm)"),
                        "Use a standard ISO 128 line width (0.13, 0.18, 0.25, 0.35, 0.5, 0.7, 1.0, 1.4, or 2.0 mm).",
                    );
                }
            }
            // Checklist 26: hidden lines evenly dashed (dash >= gap).
            if g.kind == "view" && pat.len() == 2 && (pat[0] - pat[1]).abs() > 1e-9 && pat[0] < pat[1] {
                push_finding(
                    out,
                    "hidden_line_pattern",
                    "26",
                    "ASME Y14.2 §3.2 / ISO 128-24",
                    obj.clone(),
                    format!("hidden-line dashes {pat:?} mm are shorter than their gaps"),
                    "Use evenly spaced hidden-line dashes at least as long as the gaps between them.",
                );
            }
            // Checklist 27: centre lines alternate long and short dashes.
            if matches!(g.kind.as_str(), "centre_mark" | "centre_line")
                && !pat.is_empty()
                && (pat.len() != 4 || !pat[0].is_finite() || !pat[2].is_finite() || pat[0] <= 2.0 * pat[2])
            {
                push_finding(
                    out,
                    "centre_line_pattern",
                    "27",
                    "ASME Y14.2 §3.4 / ISO 128-24",
                    obj.clone(),
                    format!("centre-line pattern {pat:?} mm is not a long-short alternating pattern"),
                    "Configure centre lines with a 4-element long-gap-short-gap pattern where the long dash exceeds twice the short dash.",
                );
            }
        }

        // Checklist 32: cutting-plane line is heaviest on the sheet.
        if matches!(g.kind.as_str(), "cutting_line" | "section_line" | "cutting_plane") && group_max_w > 0.0 && group_max_w < heaviest - 1e-9 {
            push_finding(
                out,
                "cutting_plane_weight",
                "32",
                "ASME Y14.2 §3.5 / ISO 128-24",
                obj.clone(),
                format!("cutting-plane line ({group_max_w} mm) is lighter than other sheet strokes ({heaviest} mm)"),
                "Draw cutting-plane lines at least as heavy as the thickest visible lines on the sheet.",
            );
        }

        // Checklist 33: section lining / hatch is thin.
        if matches!(g.kind.as_str(), "hatch" | "section_lining") && wide > 0.0 && group_max_w > wide / 1.9 {
            push_finding(
                out,
                "section_lining_weight",
                "33",
                "ASME Y14.2 §3.3 / ISO 128-50",
                obj,
                format!("section hatch lines ({group_max_w} mm) are not thin relative to visible lines ({wide} mm)"),
                "Use the thin line width (half the visible width) for section hatching.",
            );
        }
    }
}

fn check_geometry_rules(bundle: &SheetBundle, standard: Standard, out: &mut Vec<Finding>) {
    let groups = &bundle.scene.groups;
    let mut solid: Vec<Vec<[f64; 2]>> = Vec::new();
    let mut hidden: Vec<Vec<[f64; 2]>> = Vec::new();
    for g in groups {
        if g.kind != "view" {
            continue;
        }
        for it in &g.items {
            if it.kind != "stroke" {
                continue;
            }
            let is_hidden = it.pattern.as_ref().is_some_and(|p| !p.lengths_mm.is_empty());
            for seg in &it.path {
                let pts = seg_points(seg, 5.0);
                if pts.len() >= 2 {
                    if is_hidden {
                        hidden.push(pts);
                    } else {
                        solid.push(pts);
                    }
                }
            }
        }
    }

    let solid_idx = SegIndex::build(&solid, 1.0);
    let hidden_idx = SegIndex::build(&hidden, 1.0);

    let mut touching = 0usize;
    let mut touching_obj: Option<String> = None;
    let mut to_hidden = 0usize;
    let mut to_hidden_obj: Option<String> = None;
    let mut to_object = 0usize;
    let mut to_object_obj: Option<String> = None;

    for g in groups {
        if g.kind != "dimension" {
            continue;
        }
        let kind = lookup_dim_kind(&bundle.dim_kinds, g);
        if !matches!(kind, Some("overall" | "ordinate")) {
            continue;
        }
        let dim_obj = g.object_key().map(|id| format!("dimension:{id}")).unwrap_or_else(|| "dimension".to_string());
        for it in &g.items {
            if it.kind == "stroke" {
                for seg in &it.path {
                    let pts = seg_points(seg, 5.0);
                    let ends = [pts.first().copied(), pts.last().copied()];
                    for pt in ends.into_iter().flatten() {
                        if solid_idx.near(pt, 0.05) {
                            touching += 1;
                            if touching_obj.is_none() {
                                touching_obj = Some(dim_obj.clone());
                            }
                        } else if hidden_idx.near(pt, 0.3) && !solid_idx.near(pt, 0.6) {
                            to_hidden += 1;
                            if to_hidden_obj.is_none() {
                                to_hidden_obj = Some(dim_obj.clone());
                            }
                        }
                    }
                }
            }
            if it.kind == "fill" {
                let mut fill_pts: Vec<[f64; 2]> = Vec::new();
                for seg in &it.path {
                    fill_pts.extend(seg_points(seg, 5.0));
                }
                if let Some(reg) = &it.region {
                    if let Some(outer) = &reg.outer {
                        for seg in &outer.segs {
                            fill_pts.extend(seg_points(seg, 5.0));
                        }
                    }
                    for hole in &reg.holes {
                        for seg in &hole.segs {
                            fill_pts.extend(seg_points(seg, 5.0));
                        }
                    }
                }
                if !fill_pts.is_empty() && fill_pts.iter().any(|&p| solid_idx.near(p, 0.02)) {
                    to_object += 1;
                    if to_object_obj.is_none() {
                        to_object_obj = Some(dim_obj.clone());
                    }
                }
            }
        }
    }

    // Checklist 29: extension lines start with a visible gap from the outline.
    if standard.is_asme() && touching > 0 {
        push_finding(
            out,
            "extension_gap",
            "29",
            "ASME Y14.2 §3 / ASME Y14.5-2018 §1.7",
            touching_obj,
            format!("{touching} extension-line ends touch the part outline with no visible gap"),
            "Leave a visible gap (about 1.5 mm) between the part outline and the start of each extension line.",
        );
    }

    // Checklist 43: dimension arrowheads end on extension lines, not directly on the outline.
    if to_object > 0 {
        push_finding(
            out,
            "dimension_to_object",
            "43",
            "ASME Y14.5-2018 §1.7 / ISO 129-1",
            to_object_obj,
            format!("{to_object} arrowheads terminate directly on the part outline instead of an extension line"),
            "Offset the dimension line outside the part so arrowheads land on extension lines.",
        );
    }

    // Checklist 31: avoid dimensioning to hidden lines.
    if to_hidden > 0 {
        push_finding(
            out,
            "hidden_dimension",
            "31",
            "ASME Y14.5-2018 §1.4 / ISO 129-1",
            to_hidden_obj,
            format!("{to_hidden} dimension extension ends attach to hidden lines"),
            "Dimension the feature in a view or section where its edges are visible.",
        );
    }

    // Checklist 30: leaders are angled, never horizontal or vertical (within 5 degrees).
    for g in groups {
        if matches!(g.kind.as_str(), "note" | "balloon" | "hole_callout" | "thread_callout" | "surface_texture" | "datum")
            && let Some(stroke) = g.items.iter().find(|it| it.kind == "stroke")
            && let Some(first_seg) = stroke.path.first()
        {
            let pts = seg_points(first_seg, 5.0);
            if let (Some(&p0), Some(&p1)) = (pts.first(), pts.last())
                && pts.len() >= 2
            {
                let ang = (p1[1] - p0[1]).atan2(p1[0] - p0[0]).to_degrees().rem_euclid(90.0);
                if ang.min(90.0 - ang) < 5.0 {
                    let obj = g.object_key().map(|id| format!("{}:{id}", g.kind)).or_else(|| Some(g.kind.clone()));
                    push_finding(
                        out,
                        "leader_angle",
                        "30",
                        "ASME Y14.5-2018 §1.7.3 / ISO 129-1",
                        obj,
                        format!("{} leader runs horizontal or vertical", g.kind),
                        "Angle leader lines cleanly (typically 30°-60°) instead of horizontal or vertical.",
                    );
                }
            }
        }
    }
}

fn check_dimension_and_annotation_text(bundle: &SheetBundle, standard: Standard, texts: &[TextEntry<'_>], out: &mut Vec<Finding>) {
    let groups = &bundle.scene.groups;
    let all_upper: String = texts.iter().map(|t| t.text()).collect::<Vec<_>>().join(" ").to_ascii_uppercase();

    // Identify single-text dimension groups (ordinate sets carry multiple text runs and may align).
    let mut single_text_dim_groups: BTreeSet<usize> = BTreeSet::new();
    for (gi, g) in groups.iter().enumerate() {
        if g.kind == "dimension" {
            let count = g.items.iter().filter(|it| it.kind == "text").count();
            if count == 1 {
                single_text_dim_groups.insert(gi);
            }
            // Checklist 44: chain of more than two dimensions.
            if lookup_dim_kind(&bundle.dim_kinds, g) == Some("chain") && count > 2 {
                let obj = g.object_key().map(|id| format!("dimension:{id}")).or_else(|| Some("dimension".to_string()));
                push_finding(
                    out,
                    "chain_length",
                    "44",
                    "ASME Y14.5-2018 §2.6 / ISO 129-1",
                    obj,
                    format!("chain of {count} dimensions where baseline or ordinate dimensioning avoids tolerance stack-up"),
                    "Replace long chains (>2 steps) with baseline or ordinate dimensions from a common datum.",
                );
            }
        }
    }

    let has_any_basic_dim = texts.iter().any(|t| t.group_kind == "dimension" && (t.item.basic.unwrap_or(false) || t.item.boxed.unwrap_or(false)));

    for entry in texts {
        let kind = entry.group_kind;
        let t = entry.text();
        let upper = t.to_ascii_uppercase();
        let obj = Some(entry.object_label());

        if kind == "dimension" {
            // Checklist 47: metric leading zero & whole number without trailing zeros.
            if standard.is_metric() {
                if has_bare_leading_dot_decimal(t) {
                    push_finding(
                        out,
                        "metric_leading_zero",
                        "47",
                        "ASME Y14.5-2018 §1.6.1 / ISO 129-1",
                        obj.clone(),
                        format!("metric dimension '{t}' omits its leading zero before the decimal"),
                        "Write metric values below 1 with a leading zero (for example '0.5', not '.5').",
                    );
                }
                if has_whole_number_trailing_zeros(t) {
                    push_finding(
                        out,
                        "metric_trailing_zeros",
                        "47",
                        "ASME Y14.5-2018 §1.6.1 / ISO 129-1",
                        obj.clone(),
                        format!("metric whole number '{t}' carries trailing decimal zeros"),
                        "Omit the decimal point and trailing zeros on whole metric values (e.g. '100', not '100.00').",
                    );
                }
            }

            // Checklist 51: no space between symbol (Ø, ⌀, R) and number.
            if has_space_after_dim_symbol(t) {
                push_finding(
                    out,
                    "symbol_spacing",
                    "51",
                    "ASME Y14.5-2018 §1.8 / ISO 129-1",
                    obj.clone(),
                    format!("space between diameter/radius symbol and value in '{t}'"),
                    "Place Ø, ⌀, or R directly before the value with no space (for example 'Ø6').",
                );
            }

            // Checklist 46: ASME single-value dimension text is horizontal (unidirectional).
            if standard.is_asme() && single_text_dim_groups.contains(&entry.group_index) {
                let ang = entry.item.angle.unwrap_or(0.0);
                let rem = angle_rem_tau(ang);
                if rem.abs() > 1e-6 {
                    push_finding(
                        out,
                        "text_direction",
                        "46",
                        "ASME Y14.5-2018 §1.7.1",
                        obj.clone(),
                        format!("ASME dimension text '{t}' is rotated ({:.1}°) instead of horizontal (unidirectional)", rem.to_degrees()),
                        "Set ASME dimension text to horizontal (unidirectional) reading from the bottom of the sheet.",
                    );
                }
            }

            // Checklist 50: ISO decimal comma.
            if standard == Standard::Iso && has_digit_dot_digit(t) {
                push_finding(
                    out,
                    "iso_decimal_comma",
                    "50",
                    "ISO 129-1 §4.3",
                    obj.clone(),
                    format!("ISO dimension '{t}' uses a decimal point instead of a decimal comma"),
                    "Format ISO drawing decimal values with a comma (for example '5,25').",
                );
            }

            // Checklist 52: nX followed by a space.
            if has_unspaced_nx_repeat(t) {
                push_finding(
                    out,
                    "repeat_format",
                    "52",
                    "ASME Y14.5-2018 §1.9 / ISO 129-1",
                    obj.clone(),
                    format!("repeat prefix in '{t}' has no space after nX"),
                    "Put a single space after the repeat count (for example '4X Ø6', not '4XØ6').",
                );
            }

            // Checklist 55: zero distance with decimals or 90° angle should be implied.
            // ASME Y14.5-2018 §1.4(j) implies 90° only where orthographic centerlines/features meet
            // at right angles; a conical feature's included angle (e.g. 90° chamfer/countersink)
            // lies at ±45° to the axis and must be dimensioned explicitly.
            let dim_kind = lookup_dim_kind(&bundle.dim_kinds, &groups[entry.group_index]);
            if dim_kind != Some("cone") && is_implied_zero_or_90(t) {
                push_finding(
                    out,
                    "implied_zero_or_90",
                    "55",
                    "ASME Y14.5-2018 §1.4(j)",
                    obj.clone(),
                    format!("'{t}' is a zero distance or 90° angle that should be implied"),
                    "Remove explicit 90° or 0.00 dimensions where orthogonality or coincidence is implied.",
                );
            }
        }

        // Annotation-wide text rules.
        if matches!(kind, "dimension" | "note" | "hole_callout" | "thread_callout" | "gdt" | "datum" | "surface_texture" | "view_label") {
            // Checklist 37: reference dimension in parentheses carries no tolerance.
            let trimmed = t.trim();
            if trimmed.starts_with('(') && trimmed.ends_with(')') && (trimmed.contains('±') || has_signed_number(trimmed)) {
                push_finding(
                    out,
                    "reference_tolerance",
                    "37",
                    "ASME Y14.5-2018 §1.4",
                    obj.clone(),
                    format!("reference dimension '{t}' carries a tolerance"),
                    "Remove tolerances from reference dimensions enclosed in parentheses.",
                );
            }

            // Checklist 48 & 49: inch leading zero & matching decimal places with tolerance.
            if standard == Standard::AsmeInch {
                if has_zero_dot_decimal(t) {
                    push_finding(
                        out,
                        "inch_leading_zero",
                        "48",
                        "ASME Y14.5-2018 §1.6.2",
                        obj.clone(),
                        format!("inch value '{t}' has a leading zero before the decimal point"),
                        "Omit the leading zero on inch values below 1 (for example '.50', not '0.50').",
                    );
                }
                if has_mismatched_plus_minus_decimals(t) {
                    push_finding(
                        out,
                        "inch_tolerance_decimals",
                        "49",
                        "ASME Y14.5-2018 §1.6.2",
                        obj.clone(),
                        format!("inch dimension '{t}' has different decimal places than its tolerance"),
                        "Match the number of decimal places on the nominal inch dimension and its tolerance (e.g. '.500 ±.010').",
                    );
                }
            }

            // Checklist 51: symbol after value (e.g. "6 Ø").
            if has_symbol_after_value(t) {
                push_finding(
                    out,
                    "symbol_order",
                    "51",
                    "ASME Y14.5-2018 §1.8 / ISO 129-1",
                    obj.clone(),
                    format!("'{t}' puts a diameter or radius symbol after its value"),
                    "Place the Ø, ⌀, or R symbol before the numeric value.",
                );
            }

            // Checklist 53: not-to-scale dimension underlined.
            if entry.item.not_to_scale.unwrap_or(false) && !entry.item.underline.unwrap_or(false) {
                push_finding(
                    out,
                    "not_to_scale",
                    "53",
                    "ASME Y14.5-2018 §1.7.7 / ISO 129-1",
                    obj.clone(),
                    format!("not-to-scale dimension '{t}' is not underlined"),
                    "Underline any dimension whose geometry is not drawn to scale.",
                );
            }

            // Checklist 54: angle below 1° has leading zero (0.5°, not .5°).
            if t.contains('°') && has_bare_dot_before_degree(t) {
                push_finding(
                    out,
                    "angle_format",
                    "54",
                    "ASME Y14.5-2018 §1.6.4",
                    obj.clone(),
                    format!("angle '{t}' omits its leading zero before the decimal point"),
                    "Write angles below 1° with a leading zero (for example '0.5°').",
                );
            }

            // Checklist 60: single-line limit dimension puts low limit first.
            if has_reversed_single_line_limits(t) {
                push_finding(
                    out,
                    "limits_order",
                    "60",
                    "ASME Y14.5-2018 §2.2",
                    obj.clone(),
                    format!("limit dimension '{t}' puts the high limit before the low limit on one line"),
                    "Put the lower limit first on single-line limit dimensions (for example '25.0-25.2').",
                );
            }

            // Checklist 62: bilateral limits have matching decimal places.
            if has_mismatched_slash_tolerance_decimals(t) {
                push_finding(
                    out,
                    "tolerance_decimals",
                    "62",
                    "ASME Y14.5-2018 §2.3",
                    obj.clone(),
                    format!("bilateral limits in '{t}' have mismatched decimal places"),
                    "Format upper and lower tolerance deviations with the same number of decimal places.",
                );
            }

            // Checklist 61: ISO metric unilateral zero is bare "0".
            if standard == Standard::Iso && has_signed_zero_decimals(t) {
                push_finding(
                    out,
                    "unilateral_zero",
                    "61",
                    "ISO 129-1 / ASME Y14.5-2018 §2.3",
                    obj.clone(),
                    format!("metric unilateral zero in '{t}' is written with a sign or decimals instead of '0'"),
                    "Write a zero metric unilateral deviation as a bare '0' (for example '25 +0.2/0').",
                );
            }

            // Checklist 69: metric fits are written hole-first (40H8/f7, not 40f7/H8).
            if has_shaft_before_hole_fit(t) {
                push_finding(
                    out,
                    "metric_fit_order",
                    "69",
                    "ISO 286-1 / ASME B4.2",
                    obj.clone(),
                    format!("fit '{t}' puts the shaft class before the hole class"),
                    "Write ISO/metric fits hole-first (for example '40H8/f7').",
                );
            }

            // Checklist 97: metric threads state the pitch in ASME.
            if standard == Standard::Asme && matches!(kind, "thread_callout" | "hole_callout" | "note") && has_metric_thread_without_pitch(t) {
                push_finding(
                    out,
                    "metric_thread_pitch",
                    "97",
                    "ASME B1.13M",
                    obj.clone(),
                    format!("metric thread '{t}' omits its pitch"),
                    "State the thread pitch explicitly on ASME metric threads (for example 'M6x1-6H').",
                );
            }

            // Checklist 99: hole callout symbols come before values.
            if kind == "hole_callout" && has_hole_symbol_after_digit(t) {
                push_finding(
                    out,
                    "hole_callout_symbol_order",
                    "99",
                    "ASME Y14.5-2018 §1.8",
                    obj.clone(),
                    format!("hole callout '{t}' places a counterbore, countersink, or depth symbol after its value"),
                    "Place ⌴, ⌵, and ↧ symbols before their numeric values.",
                );
            }
        }

        // Checklist 41: manufacturing process words require NONMANDATORY (MFG DATA).
        if matches!(kind, "dimension" | "note" | "hole_callout") && contains_process_word(&upper) && !upper.contains("NONMANDATORY") {
            push_finding(
                out,
                "process_method",
                "41",
                "ASME Y14.5-2018 §1.4",
                obj.clone(),
                format!("'{t}' dictates a manufacturing process without 'NONMANDATORY (MFG DATA)'"),
                "Specify geometry rather than a machining process, or mark it 'NONMANDATORY (MFG DATA)'.",
            );
        }

        // Checklist 56: gauge notation must be in parentheses after thickness.
        if has_unparenthesized_gauge(&upper) {
            push_finding(
                out,
                "gauge_format",
                "56",
                "ASME Y14.5-2018 §1.4",
                obj.clone(),
                format!("'{t}' gives a sheet/wire gauge outside parentheses instead of the thickness first"),
                "Dimension sheet or wire by actual thickness/diameter and place the gauge in parentheses (e.g. '1.52 (16 GA)').",
            );
        }

        // Checklist 68: inch fits use ANSI B4.1 classes (RC, LC, LT, LN, FN), not ISO fits.
        if standard == Standard::AsmeInch {
            if has_hole_shaft_iso_fit(t) {
                push_finding(
                    out,
                    "inch_fit_class",
                    "68",
                    "ASME B4.1",
                    obj.clone(),
                    format!("inch drawing uses an ISO fit '{t}' instead of an ANSI B4.1 class"),
                    "Use an ANSI B4.1 hole-basis class (RC, LC, LT, LN, FN) on inch drawings.",
                );
            } else if has_word(&upper, "FIT") && !has_ansi_b41_class(&upper) {
                push_finding(
                    out,
                    "inch_fit_class",
                    "68",
                    "ASME B4.1",
                    obj.clone(),
                    format!("'{t}' mentions a fit without an ANSI B4.1 class"),
                    "Specify an ANSI B4.1 class (RC, LC, LT, LN, or FN) for inch fits.",
                );
            }
        }

        // Checklist 96: inch unified thread form (size-TPI series-class).
        if has_unified_thread_series(&upper) && !upper.contains("NPT") && !is_valid_inch_thread(&upper) {
            push_finding(
                out,
                "inch_thread_format",
                "96",
                "ASME B1.1",
                obj.clone(),
                format!("inch thread '{t}' is not in 'size-TPI series-class' format"),
                "Format unified inch threads as size-TPI series-class (for example '1/4-20 UNC-2A').",
            );
        }

        // Checklist 71-72: datum feature symbols.
        if kind == "datum" {
            let trimmed = t.trim();
            if (1..=2).contains(&trimmed.len())
                && trimmed.chars().all(|c| c.is_ascii_uppercase())
                && trimmed.chars().any(|c| matches!(c, 'I' | 'O' | 'Q'))
            {
                push_finding(
                    out,
                    "datum_letter",
                    "71",
                    "ASME Y14.5-2018 §4.5",
                    obj.clone(),
                    format!("datum letter '{t}' uses forbidden letter I, O, or Q"),
                    "Choose a datum letter excluding I, O, and Q.",
                );
            }
            if matches!(entry.item.attached_to.as_deref(), Some("centre_line" | "centre_mark" | "axis")) {
                push_finding(
                    out,
                    "datum_on_axis",
                    "72",
                    "ASME Y14.5-2018 §4.8",
                    obj.clone(),
                    format!("datum '{t}' is attached directly to a centre line, centre mark, or axis"),
                    "Attach the datum feature symbol to the feature surface or in line with its size dimension.",
                );
            }
        }

        // Checklist 87: datum target symbol has letter + number below.
        if kind == "datum_target" {
            let bottom = t.rsplit('|').next().unwrap_or("").trim();
            if !is_datum_target_id(bottom) {
                push_finding(
                    out,
                    "datum_target_label",
                    "87",
                    "ASME Y14.5-2018 §4.24",
                    obj.clone(),
                    format!("datum target '{t}' does not end with a datum letter and target number (e.g. 'A1')"),
                    "Place the datum letter and target number in the lower half of the datum target symbol.",
                );
            }
        }

        // Checklist 74-86, 88: GD&T feature control frames.
        if kind == "gdt" {
            check_gdt_frame(t, &upper, entry, texts, has_any_basic_dim, out);
        }

        // Checklist 89-90, 94, 95: surface texture items.
        if kind == "surface_texture" {
            if let Some(lay) = extract_lay_symbol(&upper)
                && !SURFACE_LAY_SYMBOLS.contains(&lay)
            {
                push_finding(
                    out,
                    "surface_texture_lay",
                    "94",
                    "ASME Y14.36 / ISO 1302",
                    obj.clone(),
                    format!("surface texture lay '{lay}' is not one of =, ⊥, X, M, C, R, P"),
                    "Use a standard ASME Y14.36 / ISO 1302 lay symbol (=, ⊥, X, M, C, R, or P).",
                );
            }
            if standard.is_metric()
                && (t.contains("µin") || t.contains("μin") || upper.contains("µIN") || upper.contains("ΜIN") || upper.contains("MICROINCH"))
            {
                push_finding(
                    out,
                    "surface_texture_units",
                    "95",
                    "ASME Y14.36 / ISO 1302",
                    obj.clone(),
                    format!("surface texture '{t}' uses microinches on a metric drawing"),
                    "Match surface roughness units (µm on metric drawings, µin on inch drawings) to the drawing's primary units.",
                );
            }
            let has_roughness = has_word(&upper, "RA")
                || has_word(&upper, "RZ")
                || has_word(&upper, "RMAX")
                || has_word(&upper, "RT")
                || t.chars().any(|c| c.is_ascii_digit());
            if !has_roughness {
                push_finding(
                    out,
                    "surface_texture_value",
                    "89-90",
                    "ASME Y14.36 / ISO 1302",
                    obj.clone(),
                    format!("surface texture symbol '{t}' gives no roughness value"),
                    "Specify a roughness value (for example 'Ra 1.6') on the surface texture symbol.",
                );
            }
        }
    }

    // Checklist 91: surface texture line widths match dimension line widths.
    let dim_widths: BTreeSet<i64> = groups
        .iter()
        .filter(|g| g.kind == "dimension")
        .flat_map(|g| &g.items)
        .filter(|it| it.kind == "stroke")
        .filter_map(|it| it.width_mm.filter(|w| w.is_finite() && *w > 0.0))
        .map(|w| (w * 1000.0).round() as i64)
        .collect();
    for g in groups {
        if g.kind == "surface_texture" {
            let st_widths: BTreeSet<i64> = g
                .items
                .iter()
                .filter(|it| it.kind == "stroke")
                .filter_map(|it| it.width_mm.filter(|w| w.is_finite() && *w > 0.0))
                .map(|w| (w * 1000.0).round() as i64)
                .collect();
            if !dim_widths.is_empty() && !st_widths.is_empty() && !st_widths.is_subset(&dim_widths) {
                let obj = g.object_key().map(|id| format!("surface_texture:{id}")).or_else(|| Some("surface_texture".to_string()));
                push_finding(
                    out,
                    "surface_texture_width",
                    "91",
                    "ASME Y14.36 / ISO 1302",
                    obj,
                    "surface texture symbol lines do not match the dimension line width".to_string(),
                    "Draw surface texture symbols with the same thin line width as dimensions.",
                );
            }
        }
    }

    // Checklist 92 & 93: general roughness when texture is used; before/after plating note.
    if groups.iter().any(|g| g.kind == "surface_texture") && !has_general_roughness_note(&all_upper) {
        push_finding(
            out,
            "surface_texture_general",
            "92",
            "ASME Y14.36 / ISO 1302",
            bundle.sheet.clone().or_else(|| Some("sheet".to_string())),
            "surface texture is specified on the sheet with no general default roughness note".to_string(),
            "Add a default roughness note (e.g. 'UNLESS OTHERWISE SPECIFIED, SURFACE ROUGHNESS Ra 3.2').",
        );
    }
    if has_plating_keyword(&all_upper) && has_word(&all_upper, "RA") && !has_before_or_after_plating(&all_upper) {
        push_finding(
            out,
            "surface_texture_plating",
            "93",
            "ASME Y14.36",
            bundle.sheet.clone().or_else(|| Some("sheet".to_string())),
            "plated or coated part states roughness without saying whether it applies before or after plating".to_string(),
            "State explicitly whether the roughness requirement applies BEFORE PLATING or AFTER PLATING.",
        );
    }

    // Checklist 57: coordinate system axes labelled X, Y, Z.
    for g in groups {
        if g.kind == "coordinate_system" {
            let labels: BTreeSet<String> =
                g.items.iter().filter(|it| it.kind == "text").filter_map(|it| it.text.as_deref()).map(|s| s.trim().to_ascii_uppercase()).collect();
            if !(labels.contains("X") && labels.contains("Y") && labels.contains("Z")) {
                let obj = g.object_key().map(|id| format!("coordinate_system:{id}")).or_else(|| Some("coordinate_system".to_string()));
                push_finding(
                    out,
                    "coordinate_axes",
                    "57",
                    "ASME Y14.5-2018 §1.4",
                    obj,
                    "coordinate system does not label all three axes (X, Y, Z)".to_string(),
                    "Label all three orthogonal axes X, Y, and Z on any shown coordinate system.",
                );
            }
        }
    }

    // Checklist 100: weld symbol reference line horizontal and process specified.
    for g in groups {
        if g.kind == "weld" {
            let obj = g.object_key().map(|id| format!("weld:{id}")).or_else(|| Some("weld".to_string()));
            if let Some(stroke) = g.items.iter().find(|it| it.kind == "stroke")
                && let Some(ref_seg) = stroke.path.first()
                && ref_seg.seg_type == "line"
                && let (Some(a), Some(b)) = (ref_seg.a, ref_seg.b)
                && (a[1] - b[1]).abs() > 1e-6
            {
                push_finding(
                    out,
                    "weld_reference_line",
                    "100",
                    "AWS A2.4 / ISO 2553",
                    obj.clone(),
                    "weld symbol reference line is not horizontal".to_string(),
                    "Keep the weld symbol reference line strictly horizontal.",
                );
            }
            let tail =
                g.items.iter().filter(|it| it.kind == "text").filter_map(|it| it.text.as_deref()).collect::<Vec<_>>().join(" ").to_ascii_uppercase();
            let combined = format!("{tail} {all_upper}");
            let has_process = ["GMAW", "GTAW", "SMAW", "FCAW", "SAW", "AWS", "WPS"].iter().any(|p| combined.contains(p));
            if !has_process {
                push_finding(
                    out,
                    "weld_process",
                    "100",
                    "AWS A2.4 / ISO 2553",
                    obj,
                    "weld symbol has no welding process in its tail or in a general note".to_string(),
                    "Specify the welding process (e.g. GMAW, GTAW, WPS) in the weld tail or a general note.",
                );
            }
        }
    }
}

fn check_gdt_frame(t: &str, upper: &str, entry: &TextEntry<'_>, texts: &[TextEntry<'_>], has_any_basic_dim: bool, out: &mut Vec<Finding>) {
    let obj = Some(entry.object_label());
    let cells: Vec<&str> = t.split('|').map(str::trim).collect();
    let sym = cells.first().copied().unwrap_or("");
    let tol = cells.get(1).copied().unwrap_or("");
    let datums: Vec<&str> = cells.iter().skip(2).copied().filter(|s| !s.is_empty()).collect();

    // Checklist 75: concentricity ◎ and symmetry ⌯ removed in ASME Y14.5-2018.
    if t.chars().any(|c| matches!(c, '◎' | '⌯')) {
        push_finding(
            out,
            "gdt_2018_symbols",
            "75",
            "ASME Y14.5-2018 §1.2",
            obj.clone(),
            format!("feature control frame '{t}' uses concentricity or symmetry, removed in Y14.5-2018"),
            "Replace concentricity/symmetry with position (⌖), runout (↗/⌰), or profile (⌓).",
        );
    }

    // Checklist 74: FCF compartment order, Ø on non-cylindrical zone, duplicate datums.
    if !sym.chars().any(|c| GDT_ALL.contains(&c)) || !starts_with_gdt_tolerance(tol) {
        push_finding(
            out,
            "fcf_structure",
            "74",
            "ASME Y14.5-2018 §3.4 / ISO 1101",
            obj.clone(),
            format!("feature control frame '{t}' is not ordered as symbol | tolerance | datums"),
            "Order compartments as: geometric characteristic symbol, tolerance value with modifiers, then datum references.",
        );
    }
    if (tol.starts_with('Ø') || tol.starts_with('⌀')) && sym.chars().any(|c| GDT_NON_CYL.contains(&c)) {
        push_finding(
            out,
            "fcf_cylindrical_zone",
            "74",
            "ASME Y14.5-2018 §3.4",
            obj.clone(),
            format!("'{t}' puts a Ø diameter zone on a characteristic that cannot have a cylindrical zone"),
            "Remove Ø from flatness, cylindricity, circularity, or profile tolerances.",
        );
    }
    let unique_datums: BTreeSet<&str> = datums.iter().copied().collect();
    if unique_datums.len() != datums.len() {
        push_finding(
            out,
            "fcf_duplicate_datum",
            "74",
            "ASME Y14.5-2018 §4.11",
            obj.clone(),
            format!("'{t}' repeats a datum reference in the same frame"),
            "List each datum letter at most once in a feature control frame.",
        );
    }

    let plain_datums: Vec<&str> = datums.iter().copied().filter(|d| is_datum_ref_token(d)).collect();

    // Checklist 76: form tolerances carry no datum references.
    if sym.chars().any(|c| GDT_FORM.contains(&c)) && !plain_datums.is_empty() {
        push_finding(
            out,
            "gdt_form_no_datum",
            "76",
            "ASME Y14.5-2018 §8 / ISO 1101",
            obj.clone(),
            format!("form tolerance '{t}' references a datum"),
            "Remove datum references from straightness, flatness, circularity, and cylindricity frames.",
        );
    }

    // Checklist 77-78: orientation, position, and runout require datum references.
    if sym.chars().any(|c| GDT_ORIENTATION.contains(&c) || matches!(c, '⌖' | '↗' | '⌰')) && plain_datums.is_empty() {
        push_finding(
            out,
            "gdt_requires_datum",
            "77-78",
            "ASME Y14.5-2018 §9-§12 / ISO 1101",
            obj.clone(),
            format!("'{t}' requires at least one datum reference"),
            "Add primary (and secondary/tertiary as needed) datum references to orientation, position, and runout frames.",
        );
    }

    // Checklist 79: runout takes no material modifiers.
    if sym.chars().any(|c| matches!(c, '↗' | '⌰')) && t.chars().any(|c| matches!(c, 'Ⓜ' | 'Ⓛ')) {
        push_finding(
            out,
            "gdt_runout_modifier",
            "79",
            "ASME Y14.5-2018 §12.4",
            obj.clone(),
            format!("runout control '{t}' uses a material condition modifier (M/L)"),
            "Remove MMC (Ⓜ) or LMC (Ⓛ) modifiers from runout frames; runout always applies RFS.",
        );
    }

    // Checklist 80: M/L only on features of size.
    if tol.chars().any(|c| matches!(c, 'Ⓜ' | 'Ⓛ')) && sym.chars().any(|c| GDT_NON_FOS.contains(&c)) {
        push_finding(
            out,
            "gdt_material_modifier",
            "80",
            "ASME Y14.5-2018 §2.8",
            obj.clone(),
            format!("'{t}' applies a material modifier to a control that is not on a feature of size"),
            "Use MMC (Ⓜ) and LMC (Ⓛ) only on features of size.",
        );
    }

    // Checklist 85: P/F/T/ST follow material modifier; U only on profile.
    if has_modifier_before_material_condition(tol) {
        push_finding(
            out,
            "gdt_modifier_order",
            "85",
            "ASME Y14.5-2018 §3.4",
            obj.clone(),
            format!("'{t}' puts a modifier (P, F, T, ST) before the material condition modifier (M/L)"),
            "Place Ⓜ or Ⓛ immediately after the tolerance value, before Ⓟ, Ⓕ, Ⓣ, or ST.",
        );
    }
    if tol.contains('Ⓤ') && !sym.chars().any(|c| matches!(c, '⌒' | '⌓')) {
        push_finding(
            out,
            "gdt_unequal_profile",
            "85",
            "ASME Y14.5-2018 §11.3",
            obj.clone(),
            format!("'{t}' uses the unequal profile modifier Ⓤ outside a profile tolerance"),
            "Use Ⓤ only with profile of a line (⌒) or profile of a surface (⌓).",
        );
    }

    // Checklist 81: position and profile require basic dimensions.
    if sym.chars().any(|c| matches!(c, '⌖' | '⌒' | '⌓')) && !has_any_basic_dim {
        push_finding(
            out,
            "gdt_basic_dims",
            "81",
            "ASME Y14.5-2018 §10.2 / §11.2",
            obj.clone(),
            format!("'{t}' controls location or profile, but no dimension on the sheet is basic"),
            "Locate features controlled by position or profile with basic (boxed) dimensions.",
        );
    }

    // Checklist 82: form tolerance smaller than its size tolerance (within same group).
    if sym.chars().any(|c| GDT_FORM.contains(&c))
        && let Some(form_val) = parse_first_number(tol)
    {
        let mut min_pm: Option<f64> = None;
        for other in texts {
            if other.group_kind == "dimension" && other.item.group == entry.item.group {
                for pm in extract_plus_minus_values(other.text()) {
                    min_pm = Some(min_pm.map_or(pm, |prev| prev.min(pm)));
                }
            }
        }
        if let Some(pm) = min_pm
            && form_val >= 2.0 * pm
        {
            push_finding(
                out,
                "gdt_form_lt_size",
                "82",
                "ASME Y14.5-2018 §8.4",
                obj.clone(),
                format!("form tolerance '{t}' ({form_val}) is not smaller than its size tolerance band ({})", 2.0 * pm),
                "Refine the form tolerance so it is strictly tighter than the feature's total size tolerance.",
            );
        }
    }

    // Checklist 86: gears and splines specify pitch/major/minor diameter.
    if (upper.contains("GEAR") || upper.contains("SPLINE")) && !(upper.contains("MAJOR") || upper.contains("MINOR") || upper.contains("PITCH")) {
        push_finding(
            out,
            "gdt_gear_spline_dia",
            "86",
            "ASME Y14.5-2018 §2.9",
            obj.clone(),
            format!("'{t}' on a gear or spline does not state PITCH DIA, MAJOR DIA, or MINOR DIA"),
            "Specify PITCH DIA, MAJOR DIA, or MINOR DIA beside tolerances/datums on gears and splines.",
        );
    }

    // Checklist 88: between symbol ↔ must connect two uppercase letters.
    if t.contains('↔') && !has_between_letters(t) {
        push_finding(
            out,
            "gdt_between_letters",
            "88",
            "ASME Y14.5-2018 §3.3.11",
            obj,
            format!("between symbol ↔ in '{t}' is missing its two bounding point letters"),
            "Write the between symbol with two letters on either side (for example 'C↔D').",
        );
    }
}

/// Validate exported PDF, SVG, and DXF sheet files when supplied.
fn check_exports(exports: &ExportFiles<'_>, out: &mut Vec<Finding>) {
    if let Some(path) = exports.pdf {
        match std::fs::read(path) {
            Ok(bytes) => {
                let starts_pdf = bytes.starts_with(b"%PDF-");
                let ends_eof = bytes.windows(5).rev().take(1024).any(|w| w == b"%%EOF");
                if bytes.is_empty() || !starts_pdf || !ends_eof {
                    push_finding(
                        out,
                        "export_pdf",
                        "export",
                        "ISO 32000-1",
                        Some(format!("pdf:{}", path.display())),
                        "exported PDF is empty or missing its %PDF- header / %%EOF trailer".to_string(),
                        "Re-export the sheet to PDF and verify the file completes without truncation.",
                    );
                }
            }
            Err(e) => push_finding(
                out,
                "export_pdf",
                "export",
                "ISO 32000-1",
                Some(format!("pdf:{}", path.display())),
                format!("could not read exported PDF: {e}"),
                "Ensure the PDF export succeeded and the file path is readable.",
            ),
        }
    }

    if let Some(path) = exports.svg {
        match std::fs::read_to_string(path) {
            Ok(text) => {
                if let Err(msg) = validate_svg(&text) {
                    push_finding(
                        out,
                        "export_svg",
                        "export",
                        "W3C SVG 1.1",
                        Some(format!("svg:{}", path.display())),
                        msg,
                        "Re-export the sheet to SVG and ensure it produces a well-formed <svg> root with dimensions.",
                    );
                }
            }
            Err(e) => push_finding(
                out,
                "export_svg",
                "export",
                "W3C SVG 1.1",
                Some(format!("svg:{}", path.display())),
                format!("could not read exported SVG: {e}"),
                "Ensure the SVG export succeeded and the file path is readable.",
            ),
        }
    }

    if let Some(path) = exports.dxf {
        match std::fs::read_to_string(path) {
            Ok(text) => {
                let has_section = text.lines().any(|l| l.trim() == "SECTION");
                let has_entities = text.lines().any(|l| l.trim() == "ENTITIES");
                let has_eof = text.lines().any(|l| l.trim() == "EOF");
                if text.trim().is_empty() || !has_section || !has_entities || !has_eof {
                    push_finding(
                        out,
                        "export_dxf",
                        "export",
                        "DXF ASCII",
                        Some(format!("dxf:{}", path.display())),
                        "exported DXF is missing required SECTION, ENTITIES, or EOF markers".to_string(),
                        "Re-export the sheet to DXF and check that all sections write cleanly.",
                    );
                }
            }
            Err(e) => push_finding(
                out,
                "export_dxf",
                "export",
                "DXF ASCII",
                Some(format!("dxf:{}", path.display())),
                format!("could not read exported DXF: {e}"),
                "Ensure the DXF export succeeded and the file path is readable.",
            ),
        }
    }
}

fn validate_svg(text: &str) -> Result<(), String> {
    if text.trim().is_empty() {
        return Err("exported SVG is empty".to_string());
    }
    let mut reader = quick_xml::Reader::from_str(text);
    let mut found_svg = false;
    let mut has_size = false;
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(quick_xml::events::Event::Start(e) | quick_xml::events::Event::Empty(e)) => {
                if !found_svg {
                    let name = e.name();
                    let local = name.as_ref().rsplit(|&b| b == b':').next().unwrap_or(name.as_ref());
                    if local != b"svg" {
                        return Err(format!("exported SVG root element is not <svg> (got <{}>)", String::from_utf8_lossy(local)));
                    }
                    found_svg = true;
                    for attr in e.attributes().flatten() {
                        let k = attr.key.as_ref();
                        if k == b"viewBox" || k == b"width" || k == b"height" {
                            has_size = true;
                        }
                    }
                }
            }
            Ok(quick_xml::events::Event::Eof) => break,
            Err(e) => return Err(format!("exported SVG is not well-formed XML: {e}")),
            _ => {}
        }
        buf.clear();
    }
    if !found_svg {
        return Err("exported SVG has no <svg> element".to_string());
    }
    if !has_size {
        return Err("exported SVG <svg> root has neither width/height nor viewBox".to_string());
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Zero-dependency text & pattern helpers (all panic-free)
// ---------------------------------------------------------------------------

fn dot3(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn angle_rem_tau(angle: f64) -> f64 {
    if !angle.is_finite() {
        return 0.0;
    }
    let mut r = angle % TAU;
    if r > std::f64::consts::PI {
        r -= TAU;
    } else if r < -std::f64::consts::PI {
        r += TAU;
    }
    r
}

pub fn is_preferred_scale(raw: &str) -> bool {
    let compact: String = raw.chars().filter(|c| !c.is_whitespace()).collect();
    PREFERRED_SCALES.contains(&compact.as_str())
}

fn has_asme_decimal_tolerance_key(upper: &str) -> bool {
    upper.contains("DECIMALS")
        || upper.contains("DECIMAL")
        || upper.contains("X.X")
        || upper.contains(".X ±")
        || upper.contains(".XX ±")
        || upper.contains(".XXX ±")
        || upper.contains(".X±")
        || upper.contains(".XX±")
        || upper.contains(".XXX±")
}

fn matches_sheet_n_of_total(text: &str, n: usize, total: usize) -> bool {
    let upper = text.to_ascii_uppercase();
    let n_s = n.to_string();
    let t_s = total.to_string();
    let tokens: Vec<&str> = upper.split_whitespace().collect();
    for tok in &tokens {
        if let Some((a, b)) = tok.split_once('/')
            && a.trim_matches(|c: char| !c.is_ascii_digit()) == n_s
            && b.trim_matches(|c: char| !c.is_ascii_digit()) == t_s
        {
            return true;
        }
    }
    for win in tokens.windows(3) {
        if win[0].trim_matches(|c: char| !c.is_ascii_digit()) == n_s
            && (win[1] == "OF" || win[1] == "/")
            && win[2].trim_matches(|c: char| !c.is_ascii_digit()) == t_s
        {
            return true;
        }
    }
    false
}

fn contains_scale_token(text: &str) -> bool {
    let bytes = text.as_bytes();
    for i in 0..bytes.len() {
        if bytes[i].is_ascii_digit() {
            let mut j = i;
            while j < bytes.len() && bytes[j].is_ascii_digit() {
                j += 1;
            }
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if j < bytes.len() && (bytes[j] == b':' || bytes[j].eq_ignore_ascii_case(&b'x')) {
                return true;
            }
        }
    }
    false
}

/// True if `text` contains a decimal starting with `.` not preceded by an ASCII digit (e.g. `.50`).
fn has_bare_leading_dot_decimal(text: &str) -> bool {
    let chars: Vec<char> = text.chars().collect();
    for i in 0..chars.len() {
        if chars[i] == '.' && chars.get(i + 1).is_some_and(char::is_ascii_digit) {
            let prev_digit = i > 0 && chars[i - 1].is_ascii_digit();
            if !prev_digit {
                return true;
            }
        }
    }
    false
}

/// True if `text` contains `0.<digit>` not preceded by another digit (e.g. `0.50` in inch mode).
fn has_zero_dot_decimal(text: &str) -> bool {
    let chars: Vec<char> = text.chars().collect();
    for i in 0..chars.len() {
        if chars[i] == '0' && chars.get(i + 1) == Some(&'.') && chars.get(i + 2).is_some_and(char::is_ascii_digit) {
            let prev_digit = i > 0 && chars[i - 1].is_ascii_digit();
            if !prev_digit {
                return true;
            }
        }
    }
    false
}

/// True if a `drawing_border` text item looks like a border zone letter or numeral (e.g. `A`, `1`,
/// `12`, `AA`, `A1`), excluding sheet-size labels printed in the margin (e.g. `ANSI B`, `Letter`,
/// `210 x 297 mm`).
fn is_zone_label_text(text: &str) -> bool {
    let s = text.trim();
    !s.is_empty() && s.len() <= 3 && s.chars().all(|c| c.is_ascii_alphanumeric())
}

/// True if sheet text explicitly declares units in a title-block `UNITS` cell (e.g. `UNITS: MM` or
/// `UNITS IN`).
fn has_units_cell_declaration(upper: &str) -> bool {
    let toks: Vec<&str> = upper.split(|c: char| !c.is_ascii_alphanumeric()).filter(|s| !s.is_empty()).collect();
    toks.windows(2).any(|w| {
        matches!(w[0], "UNIT" | "UNITS")
            && matches!(w[1], "MM" | "CM" | "M" | "IN" | "INCH" | "INCHES" | "MILLIMETER" | "MILLIMETERS" | "MILLIMETRE" | "MILLIMETRES")
    })
}

/// True if `text` contains a whole number with trailing zeros like `100.00`, `25.0`, or `100,00`.
/// Exempts metric limit dimensions (`45.00-45.25`, ASME Y14.5 §2.2 / Cogorno p. 31) and toleranced
/// angles (`25.0° ±0.4°`, ASME Y14.5 §1.6.4 / Cogorno p. 33) where matching decimal places are
/// required by the standard.
fn has_whole_number_trailing_zeros(text: &str) -> bool {
    let trimmed = text.trim();
    // Single-line limit dimension like `45.00-45.25` or `45,00–45,25`: matching decimals required.
    for sep in ['-', '–'] {
        if let Some((a, b)) = trimmed.split_once(sep)
            && parse_exact_positive_number(a.trim()).is_some()
            && parse_exact_positive_number(b.trim()).is_some()
        {
            return false;
        }
    }
    // Toleranced angle like `25.0° ±0.4°`: angle and tolerance must share decimal places.
    if trimmed.contains('°') && (trimmed.contains('±') || trimmed.contains('/')) {
        return false;
    }
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_ascii_digit() {
            while i < chars.len() && chars[i].is_ascii_digit() {
                i += 1;
            }
            if i < chars.len() && matches!(chars[i], '.' | ',') {
                let dot = i;
                i += 1;
                let frac_start = i;
                while i < chars.len() && chars[i].is_ascii_digit() {
                    i += 1;
                }
                if i > frac_start && chars[frac_start..i].iter().all(|&c| c == '0') {
                    let after_word = i == chars.len() || !chars[i].is_alphanumeric();
                    if dot > 0 && after_word {
                        return true;
                    }
                }
            }
        } else {
            i += 1;
        }
    }
    false
}

fn has_space_after_dim_symbol(text: &str) -> bool {
    let chars: Vec<char> = text.chars().collect();
    for i in 0..chars.len() {
        if matches!(chars[i], 'Ø' | '⌀' | 'R') && chars.get(i + 1) == Some(&' ') && chars.get(i + 2).is_some_and(char::is_ascii_digit) {
            return true;
        }
    }
    false
}

fn has_digit_dot_digit(text: &str) -> bool {
    let chars: Vec<char> = text.chars().collect();
    for i in 1..chars.len().saturating_sub(1) {
        if chars[i] == '.' && chars[i - 1].is_ascii_digit() && chars[i + 1].is_ascii_digit() {
            return true;
        }
    }
    false
}

fn has_unspaced_nx_repeat(text: &str) -> bool {
    let chars: Vec<char> = text.chars().collect();
    for i in 1..chars.len() {
        if chars[i] == 'X'
            && chars[i - 1].is_ascii_digit()
            && let Some(&next) = chars.get(i + 1)
            && !next.is_whitespace()
        {
            return true;
        }
    }
    false
}

fn is_implied_zero_or_90(text: &str) -> bool {
    let s = text.trim();
    if let Some((whole, frac)) = s.split_once('.').or_else(|| s.split_once(','))
        && !whole.is_empty()
        && !frac.is_empty()
        && whole.chars().all(|c| c == '0')
        && frac.chars().all(|c| c == '0')
    {
        return true;
    }
    if let Some(body) = s.strip_suffix('°') {
        let body = body.trim();
        if body == "90" {
            return true;
        }
        if let Some((whole, frac)) = body.split_once('.').or_else(|| body.split_once(','))
            && whole == "90"
            && !frac.is_empty()
            && frac.chars().all(|c| c == '0')
        {
            return true;
        }
    }
    false
}

fn has_signed_number(text: &str) -> bool {
    let chars: Vec<char> = text.chars().collect();
    for i in 0..chars.len() {
        if matches!(chars[i], '+' | '-') && chars.get(i + 1).is_some_and(|c| c.is_ascii_digit() || *c == '.') {
            return true;
        }
    }
    false
}

fn has_mismatched_plus_minus_decimals(text: &str) -> bool {
    let Some((lhs, rhs)) = text.split_once('±') else {
        return false;
    };
    let Some(ld) = decimal_places_only(lhs.trim()) else {
        return false;
    };
    let Some(rd) = decimal_places_only(rhs.trim()) else {
        return false;
    };
    ld != rd
}

fn decimal_places_only(s: &str) -> Option<usize> {
    let (whole, frac) = s.split_once('.')?;
    if !whole.chars().all(|c| c.is_ascii_digit()) || frac.is_empty() || !frac.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    Some(frac.len())
}

fn has_symbol_after_value(text: &str) -> bool {
    let chars: Vec<char> = text.chars().collect();
    for i in 0..chars.len() {
        if chars[i].is_ascii_digit() {
            let mut j = i + 1;
            while j < chars.len() && chars[j].is_whitespace() {
                j += 1;
            }
            if let Some(&sym) = chars.get(j)
                && matches!(sym, 'Ø' | '⌀' | 'R')
            {
                let after_ok = chars.get(j + 1).is_none_or(|c| !c.is_alphanumeric());
                if after_ok {
                    return true;
                }
            }
        }
    }
    false
}

fn has_bare_dot_before_degree(text: &str) -> bool {
    let chars: Vec<char> = text.chars().collect();
    for i in 0..chars.len() {
        if chars[i] == '.' {
            let prev_digit = i > 0 && chars[i - 1].is_ascii_digit();
            if prev_digit {
                continue;
            }
            let mut j = i + 1;
            let start = j;
            while j < chars.len() && chars[j].is_ascii_digit() {
                j += 1;
            }
            if j > start {
                while j < chars.len() && chars[j].is_whitespace() {
                    j += 1;
                }
                if chars.get(j) == Some(&'°') {
                    return true;
                }
            }
        }
    }
    false
}

fn has_reversed_single_line_limits(text: &str) -> bool {
    let s = text.trim();
    for sep in ['-', '–'] {
        if let Some((a, b)) = s.split_once(sep)
            && !a.is_empty()
            && !b.is_empty()
            && let (Some(va), Some(vb)) = (parse_exact_positive_number(a.trim()), parse_exact_positive_number(b.trim()))
        {
            return va > vb;
        }
    }
    false
}

fn parse_exact_positive_number(s: &str) -> Option<f64> {
    if s.is_empty() || !s.chars().all(|c| c.is_ascii_digit() || c == '.' || c == ',') {
        return None;
    }
    s.replace(',', ".").parse::<f64>().ok().filter(|v| v.is_finite())
}

fn has_mismatched_slash_tolerance_decimals(text: &str) -> bool {
    let Some((left, right)) = text.split_once('/') else {
        return false;
    };
    let first = left.split_whitespace().last().unwrap_or("");
    let second = right.split_whitespace().next().unwrap_or("");
    if !(first.starts_with('+') || first.starts_with('-')) || !(second.starts_with('+') || second.starts_with('-')) {
        return false;
    }
    let second_val = parse_first_number(second).unwrap_or(0.0);
    if second_val == 0.0 {
        return false;
    }
    let d1 = fractional_digits(first);
    let d2 = fractional_digits(second);
    d1 > 0 && d2 > 0 && d1 != d2
}

fn fractional_digits(tok: &str) -> usize {
    let Some((_, frac)) = tok.split_once('.').or_else(|| tok.split_once(',')) else {
        return 0;
    };
    frac.chars().take_while(char::is_ascii_digit).count()
}

fn has_signed_zero_decimals(text: &str) -> bool {
    let chars: Vec<char> = text.chars().collect();
    for i in 0..chars.len() {
        if matches!(chars[i], '+' | '-') && chars.get(i + 1) == Some(&'0') && matches!(chars.get(i + 2), Some('.' | ',')) {
            let mut j = i + 3;
            let start = j;
            while j < chars.len() && chars[j].is_ascii_digit() {
                j += 1;
            }
            if j > start && chars[start..j].iter().all(|&c| c == '0') && chars.get(j).is_none_or(|c| !c.is_alphanumeric()) {
                return true;
            }
        }
    }
    false
}

/// Detect shaft-before-hole fit like `40f7/H8` (lowercase letter+grade before uppercase letter+grade).
fn has_shaft_before_hole_fit(text: &str) -> bool {
    let Some((left, right)) = text.split_once('/') else {
        return false;
    };
    let lhs = left.trim_end();
    let rhs = right.trim_start();
    // Extract trailing fit token after a digit on left, e.g. "40f7" -> "f7".
    let lbytes = lhs.as_bytes();
    let mut i = lbytes.len();
    while i > 0 && lbytes[i - 1].is_ascii_digit() {
        i -= 1;
    }
    let grade_len = lbytes.len() - i;
    if !(1..=2).contains(&grade_len) {
        return false;
    }
    let mut j = i;
    while j > 0 && lbytes[j - 1].is_ascii_lowercase() {
        j -= 1;
    }
    let let_len = i - j;
    if !(1..=2).contains(&let_len) {
        return false;
    }
    // Preceded by a digit (optionally with whitespace).
    let mut k = j;
    while k > 0 && lbytes[k - 1].is_ascii_whitespace() {
        k -= 1;
    }
    if k == 0 || !lbytes[k - 1].is_ascii_digit() {
        return false;
    }
    // Right starts with 1-2 uppercase letters + 1-2 digits.
    let rbytes = rhs.as_bytes();
    let mut r = 0;
    while r < rbytes.len() && rbytes[r].is_ascii_uppercase() {
        r += 1;
    }
    if !(1..=2).contains(&r) {
        return false;
    }
    let mut rd = r;
    while rd < rbytes.len() && rbytes[rd].is_ascii_digit() {
        rd += 1;
    }
    (1..=2).contains(&(rd - r))
}

/// Detect hole-first ISO fit like `1.000 H8/f7` on an inch drawing.
fn has_hole_shaft_iso_fit(text: &str) -> bool {
    let Some((left, right)) = text.split_once('/') else {
        return false;
    };
    let lhs = left.trim_end();
    let rhs = right.trim_start();
    let lbytes = lhs.as_bytes();
    let mut i = lbytes.len();
    while i > 0 && lbytes[i - 1].is_ascii_digit() {
        i -= 1;
    }
    if !(1..=2).contains(&(lbytes.len() - i)) {
        return false;
    }
    let mut j = i;
    while j > 0 && lbytes[j - 1].is_ascii_uppercase() {
        j -= 1;
    }
    if !(1..=2).contains(&(i - j)) {
        return false;
    }
    let mut k = j;
    while k > 0 && lbytes[k - 1].is_ascii_whitespace() {
        k -= 1;
    }
    if k == 0 || !lbytes[k - 1].is_ascii_digit() {
        return false;
    }
    let rbytes = rhs.as_bytes();
    let mut r = 0;
    while r < rbytes.len() && rbytes[r].is_ascii_lowercase() {
        r += 1;
    }
    if !(1..=2).contains(&r) {
        return false;
    }
    let mut rd = r;
    while rd < rbytes.len() && rbytes[rd].is_ascii_digit() {
        rd += 1;
    }
    (1..=2).contains(&(rd - r))
}

fn has_ansi_b41_class(upper: &str) -> bool {
    for tok in upper.split(|c: char| !c.is_ascii_alphanumeric()) {
        for prefix in ["RC", "LC", "LT", "LN", "FN"] {
            if let Some(rest) = tok.strip_prefix(prefix)
                && !rest.is_empty()
                && rest.chars().all(|c| c.is_ascii_digit())
            {
                return true;
            }
        }
    }
    false
}

fn has_word(upper: &str, word: &str) -> bool {
    upper.split(|c: char| !c.is_ascii_alphanumeric()).any(|tok| tok == word)
}

fn contains_process_word(upper: &str) -> bool {
    ["DRILL", "REAM", "BORE", "MILL", "GRIND", "PUNCH", "LATHE"].iter().any(|w| has_word(upper, w))
}

fn has_unparenthesized_gauge(upper: &str) -> bool {
    let mut depth = 0usize;
    let tokens = tokenize_with_parens(upper);
    for (i, (tok, in_parens)) in tokens.iter().enumerate() {
        if *in_parens {
            continue;
        }
        if matches!(tok.as_str(), "GA" | "GAUGE" | "AWG" | "SWG")
            && i > 0
            && tokens[i - 1].0.chars().all(|c| c.is_ascii_digit())
            && !tokens[i - 1].0.is_empty()
        {
            let _ = depth;
            return true;
        }
        depth += 0;
    }
    false
}

fn tokenize_with_parens(s: &str) -> Vec<(String, bool)> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut depth = 0usize;
    for c in s.chars() {
        if c == '(' {
            if !cur.is_empty() {
                out.push((std::mem::take(&mut cur), depth > 0));
            }
            depth += 1;
        } else if c == ')' {
            if !cur.is_empty() {
                out.push((std::mem::take(&mut cur), depth > 0));
            }
            depth = depth.saturating_sub(1);
        } else if c.is_ascii_alphanumeric() {
            cur.push(c);
        } else if !cur.is_empty() {
            out.push((std::mem::take(&mut cur), depth > 0));
        }
    }
    if !cur.is_empty() {
        out.push((cur, depth > 0));
    }
    out
}

fn has_unified_thread_series(upper: &str) -> bool {
    upper
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|tok| matches!(tok, "UN" | "UNC" | "UNF" | "UNEF" | "UNJ" | "UNJC" | "UNJF" | "UNS" | "NPT"))
}

/// Check standard ASME B1.1 form: `<size>-<tpi> <UN...>-<1|2|3><A|B>[-LH]`.
fn is_valid_inch_thread(upper: &str) -> bool {
    let parts: Vec<&str> = upper.split_whitespace().collect();
    for win in parts.windows(2) {
        let Some((size, tpi)) = win[0].split_once('-') else {
            continue;
        };
        let size_ok = !size.is_empty()
            && (size.contains('/') || size.contains('.') || size.starts_with('#'))
            && size.chars().all(|c| c.is_ascii_digit() || matches!(c, '/' | '.' | '#'));
        let tpi_ok = !tpi.is_empty() && tpi.chars().all(|c| c.is_ascii_digit());
        if !size_ok || !tpi_ok {
            continue;
        }
        let Some((series, rest)) = win[1].split_once('-') else {
            continue;
        };
        let series_ok = matches!(series, "UN" | "UNC" | "UNF" | "UNEF" | "UNJ" | "UNJC" | "UNJF" | "UNS" | "UNR" | "UNRC" | "UNRF");
        let class = rest.split('-').next().unwrap_or("");
        let class_ok = matches!(class, "1A" | "1B" | "2A" | "2B" | "3A" | "3B");
        if series_ok && class_ok {
            return true;
        }
    }
    false
}

/// Detect `M<diameter>` in ASME text not followed by `x<pitch>` or `×<pitch>`.
fn has_metric_thread_without_pitch(text: &str) -> bool {
    let chars: Vec<char> = text.chars().collect();
    for i in 0..chars.len() {
        if chars[i] == 'M' && (i == 0 || !chars[i - 1].is_alphanumeric()) {
            let mut j = i + 1;
            let start = j;
            while j < chars.len() && (chars[j].is_ascii_digit() || chars[j] == '.' || chars[j] == ',') {
                j += 1;
            }
            if j == start || !chars[start].is_ascii_digit() {
                continue;
            }
            // Must end the diameter number token (not e.g. M12A).
            if let Some(&c) = chars.get(j)
                && c.is_alphanumeric()
                && !matches!(c, 'x' | 'X')
            {
                continue;
            }
            while j < chars.len() && chars[j].is_whitespace() {
                j += 1;
            }
            let has_pitch = matches!(chars.get(j), Some('x' | 'X' | '×'))
                && chars.get(j + 1..).and_then(|rest| rest.iter().find(|c| !c.is_whitespace())).is_some_and(char::is_ascii_digit);
            if !has_pitch {
                return true;
            }
        }
    }
    false
}

fn has_hole_symbol_after_digit(text: &str) -> bool {
    let chars: Vec<char> = text.chars().collect();
    for i in 0..chars.len() {
        if chars[i].is_ascii_digit() {
            let mut j = i + 1;
            while j < chars.len() && chars[j].is_whitespace() {
                j += 1;
            }
            if chars.get(j).is_some_and(|c| matches!(c, '⌴' | '⌵' | '↧')) {
                return true;
            }
        }
    }
    false
}

fn starts_with_gdt_tolerance(tol: &str) -> bool {
    let mut rest = tol.trim_start();
    if let Some(r) = rest.strip_prefix("SØ").or_else(|| rest.strip_prefix("S⌀")) {
        rest = r.trim_start();
    } else if let Some(r) = rest.strip_prefix('Ø').or_else(|| rest.strip_prefix('⌀')) {
        rest = r.trim_start();
    }
    rest.chars().next().is_some_and(|c| c.is_ascii_digit() || c == '.')
}

fn is_datum_ref_token(tok: &str) -> bool {
    let stripped = tok.trim().trim_end_matches(['Ⓜ', 'Ⓛ']);
    (1..=2).contains(&stripped.len()) && stripped.chars().all(|c| c.is_ascii_uppercase())
}

fn has_modifier_before_material_condition(tol: &str) -> bool {
    let chars: Vec<char> = tol.chars().collect();
    for i in 0..chars.len() {
        let is_mod = matches!(chars[i], 'Ⓟ' | 'Ⓕ' | 'Ⓣ') || (chars[i] == 'S' && chars.get(i + 1) == Some(&'T'));
        if is_mod {
            let mut j = if chars[i] == 'S' { i + 2 } else { i + 1 };
            while j < chars.len() && chars[j].is_whitespace() {
                j += 1;
            }
            if chars.get(j).is_some_and(|c| matches!(c, 'Ⓜ' | 'Ⓛ')) {
                return true;
            }
        }
    }
    false
}

fn parse_first_number(text: &str) -> Option<f64> {
    let mut buf = String::new();
    let mut started = false;
    for c in text.chars() {
        if c.is_ascii_digit() || ((c == '.' || c == ',') && started) {
            started = true;
            buf.push(if c == ',' { '.' } else { c });
        } else if started {
            break;
        }
    }
    if buf.is_empty() { None } else { buf.parse::<f64>().ok().filter(|v| v.is_finite()) }
}

fn extract_plus_minus_values(text: &str) -> Vec<f64> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(idx) = rest.find('±') {
        rest = &rest[idx + '±'.len_utf8()..];
        if let Some(v) = parse_first_number(rest) {
            out.push(v);
        }
    }
    out
}

fn is_datum_target_id(s: &str) -> bool {
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < chars.len() && chars[i].is_ascii_uppercase() {
        i += 1;
    }
    if !(1..=2).contains(&i) {
        return false;
    }
    let digits = &chars[i..];
    !digits.is_empty() && digits.iter().all(char::is_ascii_digit)
}

fn has_between_letters(text: &str) -> bool {
    let chars: Vec<char> = text.chars().collect();
    for i in 0..chars.len() {
        if chars[i] == '↔' {
            let mut l = i;
            while l > 0 && chars[l - 1].is_whitespace() {
                l -= 1;
            }
            let left_ok = l > 0 && chars[l - 1].is_ascii_uppercase();
            let mut r = i + 1;
            while r < chars.len() && chars[r].is_whitespace() {
                r += 1;
            }
            let right_ok = chars.get(r).is_some_and(char::is_ascii_uppercase);
            if left_ok && right_ok {
                return true;
            }
        }
    }
    false
}

fn extract_lay_symbol(upper: &str) -> Option<char> {
    let mut rest = upper;
    while let Some(idx) = rest.find("LAY") {
        let before_ok = idx == 0 || !rest[..idx].chars().next_back().is_some_and(char::is_alphanumeric);
        let after = &rest[idx + 3..];
        if before_ok && after.starts_with(char::is_whitespace) {
            return after.trim_start().chars().next();
        }
        rest = after;
    }
    None
}

fn has_general_roughness_note(all_upper: &str) -> bool {
    for kw in ["UNLESS", "ALL"] {
        if let Some(idx) = all_upper.find(kw) {
            let tail = &all_upper[idx..];
            if has_word(tail, "RA") || tail.contains("ROUGHNESS") {
                return true;
            }
        }
    }
    false
}

fn has_plating_keyword(all_upper: &str) -> bool {
    all_upper
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|tok| matches!(tok, "PLATE" | "PLATED" | "PLATING" | "ANODIZE" | "ANODIZED" | "ANODISE" | "ANODISED" | "COAT" | "COATED" | "COATING"))
}

fn has_before_or_after_plating(all_upper: &str) -> bool {
    let toks: Vec<&str> = all_upper.split(|c: char| !c.is_ascii_alphanumeric()).filter(|s| !s.is_empty()).collect();
    for win in toks.windows(2) {
        if matches!(win[0], "BEFORE" | "AFTER") && (win[1].starts_with("PLAT") || win[1].starts_with("COAT") || win[1].starts_with("ANODI")) {
            return true;
        }
    }
    false
}
