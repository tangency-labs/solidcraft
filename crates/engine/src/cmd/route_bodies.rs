//! The commands that model a pipe route's pieces: a fitting in its own frame, a pipe where it
//! is. The sizes and the plan are `solidcraft_feature_pipe_route`'s.

use serde_json::{Value, json};
use solidcraft_feature_pipe_route::{
    Elbow, Kind, Piece, Schedule, bore, bore_b3610, cap_e, direction, elbow_a, od, od_b3610, reducer_h, tee_c, tee_m,
};

/// The commands that model a fitting in its own frame, its bodies named `body`.
pub fn fitting_commands(p: &Piece, sched: Schedule, elbow: Elbow, body: &str) -> Result<Vec<(&'static str, Value)>, String> {
    let n = p.nps;
    let miss = || format!("{}: no NPS {n} in the library", p.name);
    let circle = |name: &str, dia: f64| {
        vec![
            ("sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": name})),
            ("sketch.circle.center", json!({"center": [0, 0], "diameter": dia})),
            ("sketch.finish", json!({})),
        ]
    };
    let mut c = Vec::new();
    match p.kind {
        Kind::Elbow => {
            // A bend of the route's own angle on the fitting's centreline radius R: the torus
            // segment starts at the tangent point, its axis R from that point, and turns through
            // the angle the two legs make. A 90 deg elbow is the same solid at 90 deg.
            let r = elbow_a(n, elbow, sched).ok_or_else(miss)?;
            let a = p.angle.unwrap_or(90.0);
            if !a.is_finite() || !(0.0 < a && a < 180.0) {
                return Err(format!("{}: a bend angle must be between 0 and 180 deg", p.name));
            }
            let (o, i) = (od(n, sched).ok_or_else(miss)?, bore(n, sched).ok_or_else(miss)?);
            for (k, dia, cut) in [("o", o, false), ("i", i, true)] {
                let sk = format!("{body}_{k}");
                c.extend(circle(&sk, dia));
                let mut q = json!({"sketch": sk, "axis": {"origin": [0.0, r, 0.0], "dir": [0, 0, 1]}, "angle": format!("{a} deg")});
                if let Some(m) = q.as_object_mut() {
                    if cut {
                        m.insert("operation".into(), json!("cut"));
                        m.insert("targets".into(), json!([body]));
                    } else {
                        m.insert("body_name".into(), json!(body));
                    }
                }
                c.push(("solid.revolve", q));
            }
        }
        Kind::Tee => {
            let nb = p.nps_small.unwrap_or(n);
            let cr = tee_c(n, sched).ok_or_else(miss)?;
            let m = tee_m(n, nb, sched).ok_or_else(miss)?;
            let (o, ob, i, ib) = (
                od(n, sched).ok_or_else(miss)?,
                od(nb, sched).ok_or_else(miss)?,
                bore(n, sched).ok_or_else(miss)?,
                bore(nb, sched).ok_or_else(miss)?,
            );
            c.push(("solid.cylinder", json!({"diameter": o, "height": 2.0 * cr, "base": [-cr, 0, 0], "axis": [1, 0, 0], "body_name": body})));
            c.push((
                "solid.cylinder",
                json!({"diameter": ob, "height": m, "base": [0, 0, 0], "axis": [0, 1, 0], "operation": "join", "targets": [body]}),
            ));
            c.push((
                "solid.cylinder",
                json!({"diameter": i, "height": 2.0 * cr, "base": [-cr, 0, 0], "axis": [1, 0, 0], "operation": "cut", "targets": [body]}),
            ));
            c.push((
                "solid.cylinder",
                json!({"diameter": ib, "height": m, "base": [0, 0, 0], "axis": [0, 1, 0], "operation": "cut", "targets": [body]}),
            ));
        }
        Kind::Reducer => {
            let n2 = p.nps_small.ok_or_else(miss)?;
            let h = reducer_h(n, n2, sched).ok_or_else(miss)?;
            let (o1, o2) = (od_b3610(n).ok_or_else(miss)?, od_b3610(n2).ok_or_else(miss)?);
            let (i1, i2) = (bore_b3610(n, sched).ok_or_else(miss)?, bore_b3610(n2, sched).ok_or_else(miss)?);
            c.push(("solid.cone", json!({"diameter": o1, "top_diameter": o2, "height": h, "base": [0, 0, 0], "axis": [1, 0, 0], "body_name": body})));
            c.push((
                "solid.cone",
                json!({"diameter": i1, "top_diameter": i2, "height": h, "base": [0, 0, 0], "axis": [1, 0, 0], "operation": "cut", "targets": [body]}),
            ));
        }
        Kind::Cap => {
            // A 2:1 elliptical head on a straight skirt: a sphere scaled to half its depth.
            let e = cap_e(n, sched).ok_or_else(miss)?;
            // The cap takes the pipe's own outside diameter and bore: a Schedule EN or EN1057
            // route's tube size is not the B36.10 size.
            let (o, i) = (od(n, sched).ok_or_else(miss)?, bore(n, sched).ok_or_else(miss)?);
            let x0 = e - o / 4.0;
            for (dia, nm) in [(o, body.to_string()), (i, format!("{body}_bore"))] {
                let h = format!("{nm}_h");
                c.push(("solid.cylinder", json!({"diameter": dia, "height": x0, "base": [0, 0, 0], "axis": [1, 0, 0], "body_name": nm})));
                c.push(("solid.sphere", json!({"diameter": dia, "center": [x0, 0, 0], "body_name": h})));
                c.push(("solid.scale", json!({"bodies": [h], "factors": [0.5, 1, 1], "origin": [x0, 0, 0]})));
                c.push(("solid.combine", json!({"target": nm, "tools": [h], "operation": "join"})));
            }
            c.push(("solid.combine", json!({"target": body, "tools": [format!("{body}_bore")], "operation": "cut"})));
        }
        Kind::Pipe | Kind::Valve => return Err(format!("{}: not a fitting modelled from the library", p.name)),
    }
    Ok(c)
}

/// The commands that model a pipe where it is (its own frame is the route's).
pub fn pipe_commands(p: &Piece, sched: Schedule, body: &str) -> Result<Vec<(&'static str, Value)>, String> {
    let n = p.nps;
    let miss = || format!("{}: no NPS {n} in the library", p.name);
    let (a, b, ln) = (p.a.ok_or_else(miss)?, p.b.ok_or_else(miss)?, p.length.ok_or_else(miss)?);
    let d = direction(a, b).ok_or_else(miss)?;
    Ok(vec![
        ("solid.cylinder", json!({"diameter": od(n, sched).ok_or_else(miss)?, "height": ln, "base": a, "axis": d, "body_name": body})),
        (
            "solid.cylinder",
            json!({"diameter": bore(n, sched).ok_or_else(miss)?, "height": ln, "base": a, "axis": d, "operation": "cut", "targets": [body]}),
        ),
    ])
}
