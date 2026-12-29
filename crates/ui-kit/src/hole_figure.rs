//! Schematic cross sections shared by the Hole tool and its illustrated choice menus.
use egui::{Color32, Pos2, Rect, Shape, Stroke, pos2, vec2};
use solidcraft_theme::Tokens;
use solidcraft_ui_intent::form::{HoleDimension as Dim, HoleSection as Section};

pub fn preview(ui: &mut egui::Ui, s: &Section) {
    let t = Tokens::get();
    let (r, _) = ui.allocate_exact_size(vec2(t.form_label_width, t.control_height * 3.5), egui::Sense::hover());
    // `paint` keeps the right of its picture for dimensions; with none, the material fills `r`.
    let w = r.width() / 0.64;
    let pic = Rect::from_min_size(pos2(r.left() - 0.04 * w, r.top() - 6.0), vec2(w, r.height() + 6.0));
    paint(ui.painter(), pic, s, &[]);
}

pub fn figure(ui: &mut egui::Ui, section: Section, dimensions: Vec<(Dim, &str, &mut String)>) -> bool {
    let (keys, mut fields): (Vec<_>, Vec<_>) = dimensions.into_iter().map(|(key, label, value)| (key, (label, value))).unzip();
    crate::figure_rows(ui, "hole section", &mut fields, |painter, pic, slots| {
        let slots: Vec<_> = keys.iter().zip(slots).map(|(key, slot)| (*key, slot.rect, slot.hot)).collect();
        paint(painter, pic, &section, &slots);
    })
}

/// A small filled arrowhead at `tip`, pointing away from `from`.
fn head(p: &egui::Painter, tip: Pos2, from: Pos2, col: Color32) {
    let d = (tip - from).normalized();
    let n = vec2(-d.y, d.x);
    p.add(Shape::convex_polygon(vec![tip, tip - d * 6.0 + n * 2.5, tip - d * 6.0 - n * 2.5], col, Stroke::NONE));
}

/// A dimension line from `a` to `b` with arrowheads at both ends.
fn dimension(p: &egui::Painter, a: Pos2, b: Pos2, stroke: Stroke) {
    p.line_segment([a, b], stroke);
    if a.distance(b) < 14.0 {
        // Short partial depths need outward arrows rather than overlapping heads.
        let d = (b - a).normalized();
        head(p, a, a - d * 8.0, stroke.color);
        head(p, b, b + d * 8.0, stroke.color);
    } else {
        head(p, a, b, stroke.color);
        head(p, b, a, stroke.color);
    }
}

/// An arc about `c` of radius `r` between the directions at `from` and `to` (radians, screen y
/// down), with arrowheads at both ends; returns its middle.
fn angle_arc(p: &egui::Painter, c: Pos2, r: f32, from: f32, to: f32, stroke: Stroke) -> Pos2 {
    let at = |a: f32| c + vec2(a.cos(), a.sin()) * r;
    let pts: Vec<Pos2> = (0..=16).map(|k| at(from + (to - from) * k as f32 / 16.0)).collect();
    p.add(Shape::line(pts.clone(), stroke));
    if let (Some(a), Some(a2), Some(b), Some(b2)) = (pts.first(), pts.get(2), pts.last(), pts.get(14)) {
        head(p, *a, *a2, stroke.color);
        head(p, *b, *b2, stroke.color);
    }
    at((from + to) / 2.0)
}

/// Diagonal hatching across `r` (a cut through material).
fn hatch(p: &egui::Painter, r: Rect, stroke: Stroke) {
    let step = 7.0;
    let mut x = r.left() - r.height();
    while x < r.right() {
        // The line x + s, bottom - s for s in 0..height, clipped to the rectangle.
        let (s0, s1) = ((r.left() - x).max(0.0), (r.right() - x).min(r.height()));
        if s1 > s0 {
            p.line_segment([pos2(x + s0, r.bottom() - s0), pos2(x + s1, r.bottom() - s1)], stroke);
        }
        x += step;
    }
}

/// Draw the section into `pic`, its dimensions at the heights of the fields in `slots`, each
/// with a leader to its field.
pub fn paint(p: &egui::Painter, pic: Rect, s: &Section, slots: &[(Dim, Rect, bool)]) {
    let t = Tokens::get();
    let field = |d: Dim| slots.iter().find(|x| x.0 == d).map(|x| (x.1, x.2));
    let y_of = |d: Dim| field(d).map(|(r, _)| r.center().y);
    let ink = |d: Dim| {
        let hot = field(d).is_some_and(|(_, h)| h);
        if hot { Stroke::new(1.6, t.form_primary) } else { Stroke::new(1.0, t.form_dim) }
    };
    // A leader from a dimension's point to its field's left edge.
    let leader = |d: Dim, from: Pos2| {
        if let Some((r, _)) = field(d) {
            let to = pos2(r.left() - 3.0, r.center().y);
            let st = ink(d);
            p.line_segment([from, to], Stroke::new(st.width.min(1.2), st.color));
            p.circle_filled(from, 1.8, st.color);
        }
    };
    // Across: the axis, the widest half width, the material's sides; the vertical dimensions sit
    // right of the material, before the fields.
    // Leave three separate depth lanes inside the picture even on a narrow form.
    let cx = pic.left() + pic.width() * 0.40;
    let wide = pic.width() * 0.20;
    let (left, right) = (pic.left() + pic.width() * 0.04, pic.left() + pic.width() * 0.68);
    // A far seat's diameter is dimensioned under the block, as the near seat's is over it.
    let bottom = y_of(Dim::FarDiameter).map_or(pic.bottom() - 3.0, |y| y - 14.0).min(pic.bottom() - 3.0);
    let top_r = wide;
    let bore_r = if s.kind == 0 { wide * 0.55 } else { wide * s.ratio };
    // The far seat (#17908): its rim on the bottom face, and where it meets the bore.
    let far_r = (bore_r / s.far_ratio.max(0.3)).min(wide * 1.1);
    // A counterbore whose wall leans out (#37694) keeps its diameter at its floor and is this much
    // wider at the face, as far as the drawn material has room.
    let mouth = |r: f32, height: f32, lean: f32| (r + height * lean.tan()).min(pic.width() * 0.26).max(r);
    let far_step = match s.far {
        1 => y_of(Dim::FarDepth).map_or(bottom - 16.0, |y| y - 9.0).min(bottom - 12.0),
        2 => bottom - ((far_r - bore_r) / s.far_half.tan().max(0.2)).clamp(6.0, 28.0),
        // A recess behind a blind hole (#37693), the material left between them at its field.
        3 => y_of(Dim::FarDepth).map_or(bottom - 14.0, |y| y + 5.0).min(bottom - 8.0),
        _ => bottom,
    };
    let recess = s.far == 3 && !s.through;
    // Down: the top face, the counterbore's floor or the countersink's end, the bore's bottom.
    let top = y_of(Dim::TopDiameter).map_or(pic.top() + 14.0, |y| y + 14.0);
    let tip_h = if s.angled { (bore_r / s.tip_half.tan().max(0.2)).clamp(4.0, 16.0) } else { 0.0 };
    let cone_h = ((top_r - bore_r) / s.cs_half.tan().max(0.2)).clamp(6.0, 28.0);
    let hc_h = if s.kind == 2 && s.head_clearance > 0.0 {
        let max_hc = (bottom - top - tip_h - cone_h - 16.0).max(0.0);
        (top_r * 2.0 * s.head_clearance).clamp(4.0, 18.0).min(max_hc)
    } else {
        0.0
    };
    let cs_top = top + hc_h;
    let step = match s.kind {
        1 => y_of(Dim::CbDepth).map_or(top + 16.0, |y| y + 9.0).max(top + 12.0),
        2 => cs_top + cone_h,
        _ => top,
    };
    let shoulder = if s.through {
        bottom + 1.0
    } else {
        let mut y = step + 18.0;
        for d in [Dim::Depth, Dim::ThreadDepth, Dim::Diameter] {
            if let Some(v) = y_of(d) {
                y = y.max(v + 10.0);
            }
        }
        if let Some(v) = y_of(Dim::TipAngle) {
            y = y.max(v - tip_h - 2.0);
        }
        y.min(if recess { far_step - 12.0 } else { bottom - 10.0 } - tip_h).max(step + 8.0)
    };
    // The material, cut: hatched, with the hole's room cleared out of it.
    let block = Rect::from_min_max(pos2(left, top), pos2(right, bottom));
    p.rect_filled(block, 0.0, t.form_dim.gamma_multiply(0.16));
    hatch(p, block, Stroke::new(0.8, t.form_dim.gamma_multiply(0.45)));
    // The right half of the hole's outline, top to bottom (half widths), then mirrored.
    let mut half: Vec<(f32, f32)> = match s.kind {
        1 => vec![(mouth(top_r, step - top, s.cb_lean), top), (top_r, step), (bore_r, step), (bore_r, shoulder)],
        2 if hc_h > 0.0 => vec![(top_r, top), (top_r, cs_top), (bore_r, step), (bore_r, shoulder)],
        2 => vec![(top_r, top), (bore_r, step), (bore_r, shoulder)],
        _ => vec![(bore_r, top), (bore_r, shoulder)],
    };
    if s.through
        && let Some(last) = half.last_mut()
    {
        last.1 = if matches!(s.far, 1 | 2) { far_step } else { bottom + 1.0 };
    }
    match s.far {
        1 => half.extend([(far_r, far_step), (mouth(far_r, bottom - far_step, s.far_lean), bottom + 1.0)]),
        2 => half.push((far_r, bottom + 1.0)),
        _ => {}
    }
    // Where the bore ends at the bottom: the block's face, or the far seat's floor or cone.
    let bore_end = if s.through { far_step } else { shoulder };
    let clear = t.dialog_body;
    if recess {
        p.rect_filled(Rect::from_min_max(pos2(cx - far_r, far_step), pos2(cx + far_r, bottom + 1.0)), 0.0, clear);
    }
    for w in half.windows(2) {
        let &[(a, ya), (b, yb)] = w else { continue };
        if yb > ya {
            p.add(Shape::convex_polygon(vec![pos2(cx - a, ya), pos2(cx + a, ya), pos2(cx + b, yb), pos2(cx - b, yb)], clear, Stroke::NONE));
        }
    }
    let apex = pos2(cx, shoulder + tip_h);
    if s.angled && !s.through {
        p.add(Shape::convex_polygon(vec![pos2(cx - bore_r, shoulder), pos2(cx + bore_r, shoulder), apex], clear, Stroke::NONE));
    }
    // A tapped hole's thread: thin lines at the thread's major diameter, in the material.
    let thread_start = step + 2.0;
    let thread_end = thread_start + ((if s.through { bore_end } else { shoulder - 3.0 }) - thread_start).max(0.0) * s.thread_fraction;
    if s.tapped {
        let r = bore_r * 1.22;
        for x in [cx - r, cx + r] {
            p.line_segment([pos2(x, thread_start), pos2(x, thread_end)], Stroke::new(1.0, t.form_ink));
        }
        p.line_segment([pos2(cx - r, thread_end), pos2(cx - bore_r, thread_end)], Stroke::new(1.0, t.form_ink));
        p.line_segment([pos2(cx + bore_r, thread_end), pos2(cx + r, thread_end)], Stroke::new(1.0, t.form_ink));
    }
    // A clearance hole's bolt: its shank, dashed, down through the bore.
    if s.clearance {
        let r = bore_r * 0.78;
        let end = if s.through { bottom + 1.0 } else { shoulder };
        for x in [cx - r, cx + r] {
            p.extend(Shape::dashed_line(&[pos2(x, top - 6.0), pos2(x, end)], Stroke::new(1.0, t.form_ink), 3.0, 2.0));
        }
    }
    // Outlines: the block's top and sides, the hole's walls and bottom.
    let edge = Stroke::new(1.4, t.form_ink);
    let wall = |sign: f32| -> Vec<Pos2> { half.iter().map(|(w, y)| pos2(cx + sign * w, *y)).collect() };
    let opening = half.first().map_or(bore_r, |x| x.0);
    p.add(Shape::line(vec![pos2(left, bottom), pos2(left, top), pos2(cx - opening, top)], edge));
    p.add(Shape::line(vec![pos2(cx + opening, top), pos2(right, top), pos2(right, bottom)], edge));
    p.add(Shape::line(wall(-1.0), edge));
    p.add(Shape::line(wall(1.0), edge));
    if s.through {
        let exit = half.last().map_or(bore_r, |x| x.0);
        p.line_segment([pos2(left, bottom), pos2(cx - exit, bottom)], edge);
        p.line_segment([pos2(cx + exit, bottom), pos2(right, bottom)], edge);
    } else {
        if recess {
            p.add(Shape::line(
                vec![
                    pos2(left, bottom),
                    pos2(cx - far_r, bottom),
                    pos2(cx - far_r, far_step),
                    pos2(cx + far_r, far_step),
                    pos2(cx + far_r, bottom),
                    pos2(right, bottom),
                ],
                edge,
            ));
        } else {
            p.line_segment([pos2(left, bottom), pos2(right, bottom)], edge);
        }
        if s.angled {
            p.add(Shape::line(vec![pos2(cx - bore_r, shoulder), apex, pos2(cx + bore_r, shoulder)], edge));
        } else {
            p.line_segment([pos2(cx - bore_r, shoulder), pos2(cx + bore_r, shoulder)], edge);
        }
    }
    // To an object: the face it stops at, dashed across the bottom of the hole.
    if s.to_object {
        let y = shoulder + tip_h + 3.0;
        p.add(Shape::dashed_line(&[pos2(left - 2.0, y), pos2(right + 2.0, y)], Stroke::new(1.2, t.form_primary), 4.0, 3.0));
    }
    // The hole's axis.
    let axis_end = if recess { bottom } else { shoulder + tip_h };
    p.add(Shape::dashed_line(&[pos2(cx, top - 6.0), pos2(cx, (axis_end + 6.0).min(pic.bottom()))], Stroke::new(0.8, t.form_dim), 6.0, 3.0));

    // Dimensions, each lined up with its field.
    let thin = |d: Dim| {
        let st = ink(d);
        Stroke::new(0.8, st.color)
    };
    if let Some(y) = y_of(Dim::TopDiameter) {
        let (a, b) = (pos2(cx - top_r, y), pos2(cx + top_r, y));
        // Across a wall that leans out, from its floor.
        let from = if s.kind == 1 && s.cb_lean > 0.0 { step } else { top - 2.0 };
        p.line_segment([pos2(a.x, from), pos2(a.x, y - 3.0)], thin(Dim::TopDiameter));
        p.line_segment([pos2(b.x, from), pos2(b.x, y - 3.0)], thin(Dim::TopDiameter));
        dimension(p, a, b, ink(Dim::TopDiameter));
        leader(Dim::TopDiameter, b);
    }
    // Depths stand right of the material: the counterbore's nearer, the hole's farther out.
    let mut x = right + pic.width() * 0.07;
    if let Some(y) = y_of(Dim::CbDepth) {
        p.line_segment([pos2(cx + top_r, step), pos2(x + 3.0, step)], thin(Dim::CbDepth));
        p.line_segment([pos2(right, top), pos2(x + 3.0, top)], thin(Dim::CbDepth));
        dimension(p, pos2(x, top), pos2(x, step), ink(Dim::CbDepth));
        leader(Dim::CbDepth, pos2(x, y.clamp(top + 2.0, step - 2.0)));
        x += pic.width() * 0.10;
    }
    if let Some(y) = y_of(Dim::ThreadDepth) {
        p.line_segment([pos2(cx + bore_r * 1.22, thread_start), pos2(x + 3.0, thread_start)], thin(Dim::ThreadDepth));
        p.line_segment([pos2(cx + bore_r * 1.22, thread_end), pos2(x + 3.0, thread_end)], thin(Dim::ThreadDepth));
        dimension(p, pos2(x, thread_start), pos2(x, thread_end), ink(Dim::ThreadDepth));
        leader(Dim::ThreadDepth, pos2(x, y.clamp(thread_start, thread_end.max(thread_start))));
        x += pic.width() * 0.10;
    }
    if let Some(y) = y_of(Dim::Depth) {
        p.line_segment([pos2(cx + bore_r, shoulder), pos2(x + 3.0, shoulder)], thin(Dim::Depth));
        p.line_segment([pos2(right, top), pos2(x + 3.0, top)], thin(Dim::Depth));
        dimension(p, pos2(x, top), pos2(x, shoulder), ink(Dim::Depth));
        leader(Dim::Depth, pos2(x, y.clamp(top + 2.0, shoulder - 2.0)));
    }
    if let Some(y) = y_of(Dim::CsAngle) {
        // About the point where the countersink's sides meet, between them.
        let k = s.cs_half.tan().max(0.2);
        let meet = pos2(cx, cs_top + top_r / k);
        let r = (meet.y - cs_top) * 0.7;
        let up = -std::f32::consts::FRAC_PI_2;
        let mid = angle_arc(p, meet, r, up - s.cs_half, up + s.cs_half, ink(Dim::CsAngle));
        let end = meet + vec2((up + s.cs_half).cos(), (up + s.cs_half).sin()) * r;
        leader(Dim::CsAngle, if (end.y - y).abs() < (mid.y - y).abs() { end } else { mid });
    }
    if let Some(y) = y_of(Dim::Diameter) {
        let lo = if s.kind == 0 { top + 3.0 } else { step + 3.0 };
        let hi = bore_end - 3.0;
        let y = if hi > lo { y.clamp(lo, hi) } else { (lo + hi) / 2.0 };
        let (a, b) = (pos2(cx - bore_r, y), pos2(cx + bore_r, y));
        dimension(p, a, b, ink(Dim::Diameter));
        leader(Dim::Diameter, b);
    }
    if y_of(Dim::TipAngle).is_some() && s.angled && !s.through {
        // Most of the way along the tip's sides, so the arc spans them where they are clear.
        let r = (bore_r.hypot(tip_h) * 0.8).max(6.0);
        let up = -std::f32::consts::FRAC_PI_2;
        angle_arc(p, apex, r, up - s.tip_half, up + s.tip_half, ink(Dim::TipAngle));
        leader(Dim::TipAngle, apex + vec2((up + s.tip_half).cos(), (up + s.tip_half).sin()) * r);
    }
    // The far seat's sizes (#17908), mirroring the near seat's: its depth right of the material,
    // its angle between the cone's sides, its diameter under the block.
    if let Some(y) = y_of(Dim::FarDepth)
        && recess
    {
        // The material left (#37693): from the hole's deepest point, its drill point's tip where it
        // has one, to the recess's floor.
        let deepest = shoulder + tip_h;
        p.line_segment([pos2(if s.angled { cx } else { cx + bore_r }, deepest), pos2(x + 3.0, deepest)], thin(Dim::FarDepth));
        p.line_segment([pos2(cx + far_r, far_step), pos2(x + 3.0, far_step)], thin(Dim::FarDepth));
        dimension(p, pos2(x, deepest), pos2(x, far_step), ink(Dim::FarDepth));
        leader(Dim::FarDepth, pos2(x, y.clamp(deepest, far_step.max(deepest))));
    } else if let Some(y) = y_of(Dim::FarDepth) {
        p.line_segment([pos2(cx + far_r, far_step), pos2(x + 3.0, far_step)], thin(Dim::FarDepth));
        p.line_segment([pos2(right, bottom), pos2(x + 3.0, bottom)], thin(Dim::FarDepth));
        dimension(p, pos2(x, far_step), pos2(x, bottom), ink(Dim::FarDepth));
        leader(Dim::FarDepth, pos2(x, y.clamp(far_step + 2.0, bottom - 2.0)));
    }
    if let Some(y) = y_of(Dim::FarAngle) {
        // About the point where the far countersink's sides meet, opening down.
        let k = s.far_half.tan().max(0.2);
        let meet = pos2(cx, bottom - far_r / k);
        let r = (bottom - meet.y) * 0.7;
        let down = std::f32::consts::FRAC_PI_2;
        let mid = angle_arc(p, meet, r, down - s.far_half, down + s.far_half, ink(Dim::FarAngle));
        let end = meet + vec2((down - s.far_half).cos(), (down - s.far_half).sin()) * r;
        leader(Dim::FarAngle, if (end.y - y).abs() < (mid.y - y).abs() { end } else { mid });
    }
    if let Some(y) = y_of(Dim::FarDiameter) {
        let (a, b) = (pos2(cx - far_r, y), pos2(cx + far_r, y));
        let from = if s.far == 1 && s.far_lean > 0.0 { far_step } else { bottom + 2.0 };
        p.line_segment([pos2(a.x, from), pos2(a.x, y + 3.0)], thin(Dim::FarDiameter));
        p.line_segment([pos2(b.x, from), pos2(b.x, y + 3.0)], thin(Dim::FarDiameter));
        dimension(p, a, b, ink(Dim::FarDiameter));
        leader(Dim::FarDiameter, b);
    }
}
