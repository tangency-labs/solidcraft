//! The CSV form of a load case (`motion.load_case` with an `output_path` ending in .csv, or
//! `format: "csv"`): one row per output instant and source, the instants of one source together
//! and in time order. The JSON form is the result itself, every instant included.
//!
//! Columns: `time_s,source,name,fx_n,fy_n,fz_n,mx_nm,my_nm,mz_nm`. All values are in the part's
//! own axes. `source` is
//!
//! - `moving_joint`, `rigid_cut`, `applied_load`: the force (N) and moment (N·m, about the
//!   interface's origin) the interface puts on the part; `name` is the interface's;
//! - `weight`: m·g (N), no moment; `inertial`: −m·a (N) and −(I·α + ω×(I·ω)) (N·m) about the
//!   centre of mass;
//! - `bolt`: a bolt of a bolt group (`name` is "group #index"): its shear along the interface's
//!   x and y and its axial force along z (N) in the force columns, no moment.
//!
//! A moment column that does not apply is left empty.
//! A `name` that a spreadsheet would read as a formula (it starts with `=`, `+`, `-`, `@`, a tab or a
//! carriage return) has a `'` in front.

use std::fmt::Write as _;

use crate::schema::motion_load_case::{InterfaceKind, LoadCaseResult};

/// The first line of the file.
pub(super) const HEADER: &str = "time_s,source,name,fx_n,fy_n,fz_n,mx_nm,my_nm,mz_nm";

/// A text as one CSV field. A spreadsheet reads a text that starts with `=`, `+`, `-`, `@`, a tab
/// or a carriage return as a formula, so such a text gets a `'` in front (the OWASP advice). Only
/// the text fields come through here: the numbers keep their sign (`-1.5`).
pub(in crate::cmd::motion_simulate) fn field(text: &str) -> String {
    let text = if text.starts_with(['=', '+', '-', '@', '\t', '\r']) { format!("'{text}") } else { text.to_string() };
    if text.contains([',', '"', '\n', '\r']) { format!("\"{}\"", text.replace('"', "\"\"")) } else { text }
}

fn row(out: &mut String, time: f64, source: &str, name: &str, force: [f64; 3], moment: Option<[f64; 3]>) {
    let moment = match moment {
        Some(m) => format!("{},{},{}", m[0], m[1], m[2]),
        None => ",,".to_string(),
    };
    let _ = writeln!(out, "{time},{source},{},{},{},{},{moment}", field(name), force[0], force[1], force[2]);
}

fn source(kind: InterfaceKind) -> &'static str {
    match kind {
        InterfaceKind::MovingJoint => "moving_joint",
        InterfaceKind::RigidCut => "rigid_cut",
        InterfaceKind::AppliedLoad => "applied_load",
    }
}

/// The load case as CSV text (every instant the result holds).
pub(super) fn csv(result: &LoadCaseResult) -> String {
    let mut out = String::new();
    out.push_str(HEADER);
    out.push('\n');
    for interface in &result.interfaces {
        for s in &interface.samples {
            row(&mut out, s.time, source(interface.kind), &interface.name, s.force, Some(s.moment));
        }
    }
    for s in &result.inertial.samples {
        row(&mut out, s.time, "weight", "weight", s.weight, None);
    }
    for s in &result.inertial.samples {
        row(&mut out, s.time, "inertial", "inertial", s.inertial_force, Some(s.inertial_moment));
    }
    for group in &result.bolt_groups {
        for bolt in &group.bolts {
            let name = format!("{} #{}", group.name, bolt.index);
            for s in &bolt.samples {
                row(&mut out, s.time, "bolt", &name, [s.shear[0], s.shear[1], s.axial], None);
            }
        }
    }
    out
}
