//! Impacts on stops and end-stop elements against closed forms: what a rigid stop takes from a
//! value that reaches it (the arrival speed, the impulse and the kinetic energy of a hard stop
//! with no bounce), a ball dropped on a floor, contacts that begin at rest; the energy a damper
//! takes out (linear with a return spring, quadratic to the end of its stroke, tabulated), a
//! compliant stop's half period, and hostile input.

use solidcraft_math::det::DetMath;
use crate::*;

const G: f64 = STANDARD_GRAVITY;

fn ok<T>(r: Result<T>) -> T {
    match r {
        Ok(v) => v,
        Err(e) => panic!("simulation failed: {e}"),
    }
}

fn near(got: f64, want: f64, tol: f64, what: &str) {
    assert!((got - want).abs() <= tol, "{what}: {got} vs {want} (tolerance {tol})");
}

/// A body of `mass` kg on a slider along `axis`, from `at` mm at `speed` mm/s along it.
fn on_slider(axis: Vec3, side: Vec3, mass: f64, at: f64, speed: f64, gravity: Vec3, forces: Vec<Force>) -> Model {
    let mut body = Body::at_rest(mass, Vec3::new(500.0, 500.0, 500.0), axis * at);
    body.velocity = axis * speed;
    Model {
        bodies: vec![body],
        joints: vec![Joint { kind: JointKind::Slider, a: Marker::ground(Vec3::ZERO, axis, side), b: Marker::new(Some(0), Vec3::ZERO, axis, side) }],
        forces,
        gravity,
        ..Model::default()
    }
}

fn on_x(mass: f64, at: f64, speed: f64, forces: Vec<Force>) -> Model {
    on_slider(Vec3::X, Vec3::Y, mass, at, speed, Vec3::ZERO, forces)
}

fn on_z(mass: f64, at: f64, forces: Vec<Force>) -> Model {
    on_slider(Vec3::Z, Vec3::X, mass, at, 0.0, Vec3::new(0.0, 0.0, -G), forces)
}

/// `model` with a rigid stop on the slider's value from `lower` to `upper`.
fn stopped(mut model: Model, lower: f64, upper: f64) -> Model {
    model.stops.push(Stop { at: Coord::new(0, 0), lower, upper });
    model
}

fn end_stop(bound: Bound, position: f64, law: StopLaw) -> Force {
    Force::EndStop { at: Coord::new(0, 0), bound, position, reference: None, law }
}

fn value(s: &Sample) -> f64 {
    s.joints.first().and_then(|j| j.values.first()).copied().unwrap_or(f64::NAN)
}

fn rate(s: &Sample) -> f64 {
    s.joints.first().and_then(|j| j.rates.first()).copied().unwrap_or(f64::NAN)
}

fn last(t: &Trajectory) -> &Sample {
    match t.samples.last() {
        Some(s) => s,
        None => panic!("no samples"),
    }
}

/// The sample nearest time `t`.
fn at(t: &Trajectory, time: f64) -> &Sample {
    match t.samples.iter().min_by(|a, b| (a.time - time).abs().total_cmp(&(b.time - time).abs())) {
        Some(s) => s,
        None => panic!("no samples"),
    }
}

fn impact(t: &Trajectory, k: usize) -> &Impact {
    match t.impacts.get(k) {
        Some(i) => i,
        None => panic!("impact {k} of {}: {:?}", t.impacts.len(), t.impacts),
    }
}

/// `total + dissipated − input`: constant along a run.
fn books(s: &Sample) -> f64 {
    s.energy.balance()
}

fn refused(force: Force) -> String {
    match simulate(&on_x(1.0, 0.0, 0.0, vec![force]), &Settings::rk4(0.01, 1e-3, 1e-3)) {
        Err(e) => e.to_string(),
        Ok(_) => panic!("the model was accepted"),
    }
}

// ---- Rigid stops ----

/// A 2 kg body at 100 mm/s reaches a stop at 42 mm at t = 0.42 s and stays there: the stop takes
/// its momentum, 200 mN·s, and its kinetic energy, ½ m v² = 10⁴ µJ, which is dissipated.
#[test]
fn a_rigid_stop_takes_the_momentum_and_the_kinetic_energy_of_the_value_it_stops() {
    let traj = ok(simulate(&stopped(on_x(2.0, 0.0, 100.0, vec![]), -100.0, 42.0), &Settings::rk4(1.0, 1e-3, 0.1)));
    assert_eq!(traj.impacts.len(), 1, "{:?}", traj.impacts);
    let hit = impact(&traj, 0);
    assert_eq!((hit.on, hit.bound), (ImpactOn::Stop(0), Bound::Max));
    near(hit.time, 0.42, 1e-6, "time");
    near(hit.arrival_speed, 100.0, 1e-5, "arrival");
    near(hit.impulse.unwrap_or(f64::NAN), 200.0, 1e-4, "impulse");
    near(hit.absorbed_energy, 1e4, 1e-3, "absorbed");
    assert!(hit.peak_force.is_none() && hit.stroke_used.is_none() && !hit.bottomed_out);
    // Before the stop the value runs at 100 mm/s; after it, it rests on the stop.
    near(value(at(&traj, 0.4)), 40.0, 1e-6, "before");
    near(rate(at(&traj, 0.4)), 100.0, 1e-6, "rate before");
    near(value(last(&traj)), 42.0, 1e-6, "rests on the stop");
    near(rate(last(&traj)), 0.0, 1e-6, "at rest");
    // What the stop took is on the books.
    let (first, end) = (&traj.samples[0], last(&traj));
    near(books(end), books(first), 1e-3, "energy books");
    near(end.energy.dissipated, 1e4, 1e-3, "dissipated");
}

#[test]
fn a_lower_stop_is_the_mirror_of_an_upper_one() {
    let traj = ok(simulate(&stopped(on_x(2.0, 0.0, -100.0, vec![]), -42.0, 100.0), &Settings::rk4(1.0, 1e-3, 0.1)));
    assert_eq!(traj.impacts.len(), 1, "{:?}", traj.impacts);
    let hit = impact(&traj, 0);
    assert_eq!(hit.bound, Bound::Min);
    near(hit.time, 0.42, 1e-6, "time");
    near(hit.arrival_speed, 100.0, 1e-5, "arrival");
    near(value(last(&traj)), -42.0, 1e-6, "after");
    near(rate(last(&traj)), 0.0, 1e-6, "rate after");
}

/// Two bodies of 1 kg and 4 kg, each on its own slider, reach their stops in the same step: each
/// stop takes its own body's momentum and energy (100 and 400 mN·s, 5·10³ and 2·10⁴ µJ), not a
/// share of what the projection took from both.
#[test]
fn two_stops_met_in_one_step_each_take_their_own_bodys_momentum() {
    let mut model = stopped(on_x(1.0, 0.0, 100.0, vec![]), -100.0, 42.0);
    let side = Vec3::new(0.0, 200.0, 0.0);
    let mut heavy = Body::at_rest(4.0, Vec3::new(500.0, 500.0, 500.0), side);
    heavy.velocity = Vec3::X * 100.0;
    model.bodies.push(heavy);
    model.joints.push(Joint {
        kind: JointKind::Slider,
        a: Marker::ground(side, Vec3::X, Vec3::Y),
        b: Marker::new(Some(1), Vec3::ZERO, Vec3::X, Vec3::Y),
    });
    model.stops.push(Stop { at: Coord::new(1, 0), lower: -100.0, upper: 42.0 });
    let traj = ok(simulate(&model, &Settings::rk4(1.0, 1e-3, 0.1)));
    assert_eq!(traj.impacts.len(), 2, "{:?}", traj.impacts);
    for (stop, mass) in [(0, 1.0), (1, 4.0)] {
        let Some(hit) = traj.impacts.iter().find(|i| i.on == ImpactOn::Stop(stop)) else { panic!("no impact on stop {stop}: {:?}", traj.impacts) };
        near(hit.time, 0.42, 1e-6, "time");
        near(hit.arrival_speed, 100.0, 1e-5, "arrival");
        near(hit.impulse.unwrap_or(f64::NAN), mass * 100.0, 1e-4 * mass, "impulse");
        near(hit.absorbed_energy, 0.5 * mass * 1e4, 1e-3 * mass, "absorbed");
    }
    let (first, end) = (&traj.samples[0], last(&traj));
    near(end.energy.dissipated, 2.5e4, 1e-2, "dissipated");
    near(books(end), books(first), 1e-2, "energy books");
}

/// A driven value that reaches the limit its drive is clamped to (100 mm/s toward a stop at
/// 42 mm) is stopped by its drive: the stop's equation repeats the drive's, so the stop meets
/// nothing. No impact and nothing dissipated, whichever of the two the solve gives the impulse.
#[test]
fn a_driven_value_at_its_clamped_limit_is_held_by_its_drive_not_hit() {
    let mut model = stopped(on_x(2.0, 0.0, 100.0, vec![]), -100.0, 42.0);
    model.drives.push(Drive { at: Coord::new(0, 0), motion: Profile::Linear { value: 0.0, rate: 100.0 } });
    let traj = ok(simulate(&model, &Settings::rk4(1.0, 1e-3, 0.1)));
    assert!(traj.impacts.is_empty(), "{:?}", traj.impacts);
    near(value(at(&traj, 0.4)), 40.0, 1e-6, "driven");
    near(value(last(&traj)), 42.0, 1e-6, "held at the limit");
    near(rate(last(&traj)), 0.0, 1e-6, "at rest");
    near(last(&traj).energy.dissipated, 0.0, 1e-9, "nothing dissipated");
}

/// Two bodies geared (the follower, 2 kg, moves twice as far as the driver, 1 kg, at 100 and
/// 50 mm/s) until the follower reaches its stop at 42.05 mm, at t = 0.4205 s (inside a step).
/// The gear gives way at its follower's stop (#9719), so the stop meets the follower alone,
/// 2 kg: it takes 200 mN·s and ½·2·100² = 10⁴ µJ, and the driver carries on at 50 mm/s, to
/// 50 mm at t = 1 s, with its ½·1·50² = 1250 µJ. Driven at 50 mm/s instead, the driver does
/// the same, and so does the stop.
#[test]
fn a_geared_follower_at_its_stop_lets_the_gear_give_way_and_meets_its_own_inertia() {
    let side = Vec3::new(0.0, 200.0, 0.0);
    let geared = |driven: bool| {
        let mut model = on_x(1.0, 0.0, 50.0, vec![]);
        let mut follower = Body::at_rest(2.0, Vec3::new(500.0, 500.0, 500.0), side);
        follower.velocity = Vec3::X * 100.0;
        model.bodies.push(follower);
        model.joints.push(Joint {
            kind: JointKind::Slider,
            a: Marker::ground(side, Vec3::X, Vec3::Y),
            b: Marker::new(Some(1), Vec3::ZERO, Vec3::X, Vec3::Y),
        });
        model.links.push(Link { driver: Coord::new(0, 0), follower: Coord::new(1, 0), ratio: 2.0, offset: None });
        model.stops.push(Stop { at: Coord::new(1, 0), lower: -100.0, upper: 42.05 });
        if driven {
            model.drives.push(Drive { at: Coord::new(0, 0), motion: Profile::Linear { value: 0.0, rate: 50.0 } });
        }
        model
    };
    for driven in [false, true] {
        let traj = ok(simulate(&geared(driven), &Settings::rk4(1.0, 1e-3, 0.1)));
        assert_eq!(traj.impacts.len(), 1, "driven {driven}: {:?}", traj.impacts);
        let hit = impact(&traj, 0);
        assert_eq!((hit.on, hit.bound), (ImpactOn::Stop(0), Bound::Max));
        near(hit.time, 0.4205, 1e-6, "time");
        near(hit.arrival_speed, 100.0, 1e-5, "arrival");
        near(hit.impulse.unwrap_or(f64::NAN), 200.0, 1e-4, "impulse");
        near(hit.absorbed_energy, 1e4, 1e-3, "absorbed");
        let end = last(&traj);
        let follower = end.joints.get(1).and_then(|j| j.values.first()).copied().unwrap_or(f64::NAN);
        near(follower, 42.05, 1e-6, "the follower on its stop");
        near(value(end), 50.0, 1e-6, "the driver carries on");
        near(end.energy.dissipated, 1e4, 1e-3, "dissipated");
        if !driven {
            near(end.energy.kinetic, 1250.0, 1e-3, "the driver's");
            near(books(end), books(&traj.samples[0]), 1e-3, "energy books");
        }
    }
}

/// The same gear train with a stop on each value at limits that match the ratio (driver 21 mm,
/// follower 42 mm): both are reached at t = 0.42 s in the same step. Whether the gear gives way
/// there (each stop then meets its own value: ½·1·50² and ½·2·100²) or holds by a hair of
/// rounding (their equations then repeat each other through the gear, and they share), the two
/// take the train's kinetic energy once, ½·1·50² + ½·2·100² = 11250 µJ, and both bodies stop.
#[test]
fn two_geared_stops_reached_together_take_the_trains_energy_once() {
    let side = Vec3::new(0.0, 200.0, 0.0);
    let mut model = stopped(on_x(1.0, 0.0, 50.0, vec![]), -100.0, 21.0);
    let mut follower = Body::at_rest(2.0, Vec3::new(500.0, 500.0, 500.0), side);
    follower.velocity = Vec3::X * 100.0;
    model.bodies.push(follower);
    model.joints.push(Joint {
        kind: JointKind::Slider,
        a: Marker::ground(side, Vec3::X, Vec3::Y),
        b: Marker::new(Some(1), Vec3::ZERO, Vec3::X, Vec3::Y),
    });
    model.links.push(Link { driver: Coord::new(0, 0), follower: Coord::new(1, 0), ratio: 2.0, offset: None });
    model.stops.push(Stop { at: Coord::new(1, 0), lower: -100.0, upper: 42.0 });
    let traj = ok(simulate(&model, &Settings::rk4(1.0, 1e-3, 0.1)));
    assert_eq!(traj.impacts.len(), 2, "{:?}", traj.impacts);
    for (stop, speed) in [(0, 50.0), (1, 100.0)] {
        let Some(hit) = traj.impacts.iter().find(|i| i.on == ImpactOn::Stop(stop)) else { panic!("no impact on stop {stop}: {:?}", traj.impacts) };
        near(hit.time, 0.42, 1e-6, "time");
        near(hit.arrival_speed, speed, 1e-5, "arrival");
        assert!(hit.absorbed_energy > 0.0, "{hit:?}");
    }
    let total: f64 = traj.impacts.iter().map(|i| i.absorbed_energy).sum();
    near(total, 11250.0, 1e-3, "the train's energy, once");
    let (first, end) = (&traj.samples[0], last(&traj));
    near(end.energy.dissipated, 11250.0, 1e-3, "dissipated");
    near(end.energy.kinetic, 0.0, 1e-6, "at rest");
    near(books(end), books(first), 1e-3, "energy books");
}

#[test]
fn an_adaptive_run_meets_the_stop_at_the_same_instant() {
    let model = stopped(on_x(2.0, 0.0, 100.0, vec![]), -100.0, 42.0);
    let traj = ok(simulate(&model, &Settings::adaptive(1.0, 0.1, 1e-9, 1e-9)));
    assert_eq!(traj.impacts.len(), 1, "{:?}", traj.impacts);
    near(impact(&traj, 0).time, 0.42, 1e-6, "time");
    near(value(last(&traj)), 42.0, 1e-6, "after");
    assert_eq!(traj.samples.len(), 11);
}

/// A 1 kg ball dropped from 100 mm onto a floor at 0: it arrives at t₁ = √(2h/g) with g·t₁ and
/// stops dead, all of its potential energy taken by the floor.
#[test]
fn a_dropped_ball_stops_dead_on_the_floor() {
    let traj = ok(simulate(&stopped(on_z(1.0, 100.0, vec![]), 0.0, 200.0), &Settings::rk4(1.0, 1e-3, 0.05)));
    let t1 = (200.0 / G).sqrt();
    let v1 = G * t1;
    assert_eq!(traj.impacts.len(), 1, "{:?}", traj.impacts);
    let hit = impact(&traj, 0);
    near(hit.time, t1, 1e-6, "time of the impact");
    near(hit.arrival_speed, v1, 1e-5 * v1, "speed of the impact");
    near(hit.absorbed_energy, G * 100.0, 1e-4 * G * 100.0, "absorbed");
    let end = last(&traj);
    near(value(end), 0.0, 1e-6, "on the floor");
    near(rate(end), 0.0, 1e-6, "at rest");
    near(end.energy.dissipated, G * 100.0, 1e-4 * G * 100.0, "energy lost");
    near(books(end), books(&traj.samples[0]), 1e-4 * G * 100.0, "energy books");
    assert!(traj.samples.iter().all(|s| value(s) > -1e-6), "it went through the floor");
}

// ---- Contacts that begin at rest ----

#[test]
fn a_body_resting_on_its_stop_stays_there_and_one_pulled_away_leaves() {
    // On the floor at the start: it stays, and there is nothing to report.
    let traj = ok(simulate(&stopped(on_z(1.0, 0.0, vec![]), 0.0, 200.0), &Settings::rk4(0.5, 1e-3, 0.1)));
    assert!(traj.impacts.is_empty(), "{:?}", traj.impacts);
    assert!(traj.samples.iter().all(|s| value(s).abs() < 1e-8 && rate(s).abs() < 1e-8));
    // At the top end of its range, gravity pulls it away: it falls freely.
    let traj = ok(simulate(&stopped(on_z(1.0, 0.0, vec![]), -500.0, 0.0), &Settings::rk4(0.2, 1e-3, 0.1)));
    near(value(at(&traj, 0.1)), -0.5 * G * 0.01, 1e-6, "falls at once");
    near(value(last(&traj)), -0.5 * G * 0.04, 1e-6, "keeps falling");
    assert!(traj.impacts.is_empty());
}

#[test]
fn a_value_starting_past_a_rigid_stop_is_put_on_it_without_an_impact() {
    let away = ok(simulate(&stopped(on_x(2.0, 50.0, 10.0, vec![]), -100.0, 42.0), &Settings::rk4(1.0, 1e-3, 0.1)));
    assert!(away.impacts.is_empty(), "{:?}", away.impacts);
    near(value(last(&away)), 42.0, 1e-6, "on the stop");
    near(rate(last(&away)), 0.0, 1e-6, "at rest");
    // A hair past it at rest: snapped onto it.
    let hair = ok(simulate(&stopped(on_x(2.0, 42.0 + 5e-7, 0.0, vec![]), -100.0, 42.0), &Settings::rk4(0.3, 1e-3, 0.1)));
    assert!(hair.impacts.is_empty(), "{:?}", hair.impacts);
    assert!(hair.samples.iter().all(|s| (value(s) - 42.0).abs() < 1e-8 && rate(s).abs() < 1e-8));
}

/// A value on the stop but moving toward it is an impact at the start, not a contact at rest.
#[test]
fn a_value_on_a_rigid_stop_and_moving_toward_it_is_an_impact() {
    let traj = ok(simulate(&stopped(on_x(2.0, 42.0, 100.0, vec![]), -100.0, 42.0), &Settings::rk4(1.0, 1e-3, 0.1)));
    assert_eq!(traj.impacts.len(), 1, "{:?}", traj.impacts);
    let hit = impact(&traj, 0);
    near(hit.time, 0.0, 1e-12, "time");
    near(hit.arrival_speed, 100.0, 1e-5, "arrival");
    near(hit.absorbed_energy, 1e4, 1e-3, "absorbed");
    near(rate(last(&traj)), 0.0, 1e-6, "rate after");
    near(value(last(&traj)), 42.0, 1e-6, "position after");
}

/// A stop beside a drive (an angular drive on a cylindrical joint, the stop on its slide): the
/// impact takes nothing from the turning, and the books stay balanced.
#[test]
fn a_stop_beside_a_drive_keeps_the_energy_books() {
    let mut model = on_x(2.0, 0.0, 100.0, vec![]);
    model.joints = vec![Joint {
        kind: JointKind::Cylindrical,
        a: Marker::ground(Vec3::ZERO, Vec3::X, Vec3::Y),
        b: Marker::new(Some(0), Vec3::ZERO, Vec3::X, Vec3::Y),
    }];
    model.drives = vec![Drive { at: Coord::new(0, 0), motion: Profile::Linear { value: 0.0, rate: 2.0 } }];
    model.stops = vec![Stop { at: Coord::new(0, 1), lower: -100.0, upper: 42.0 }];
    let traj = ok(simulate(&model, &Settings::rk4(1.0, 1e-3, 0.1)));
    let hit = impact(&traj, 0);
    near(hit.arrival_speed, 100.0, 1e-4, "arrival");
    near(hit.absorbed_energy, 1e4, 1e-2, "absorbed");
    let (first, end) = (&traj.samples[0], last(&traj));
    near(books(end), books(first), 1e-2 * books(first).abs().max(1.0), "energy books");
}

// ---- Dampers ----

/// A 2 kg body at 100 mm/s into a linear damper (c = 40 kg/s) with a return spring (k = 800 kg/s²):
/// a damped oscillator with ζ = ½ while it is compressed, peaking at x = v/ω_d·e^(−σt)·sin(ω_d t)
/// at t = atan(ω_d/σ)/ω_d, with the largest force c·v at the very start. The return is the
/// spring's alone: it leaves at ω₀·x_max, and what the damper took out is what the body lost.
#[test]
fn a_linear_damper_with_a_return_spring_is_a_damped_oscillator_and_gives_the_spring_back() {
    let (m, k, c, v0) = (2.0, 800.0, 40.0, 100.0);
    let damper = StopLaw::Damper { stroke: 20.0, force: DamperForce::Linear { c }, return_stiffness: k, return_preload: 0.0 };
    let model = stopped(on_x(m, 0.0, v0, vec![end_stop(Bound::Max, 50.0, damper)]), -100.0, 70.0);
    let traj = ok(simulate(&model, &Settings::rk4(1.0, 1e-4, 0.05)));
    let (w0, zeta) = ((k / m).sqrt(), c / (2.0 * (k * m).sqrt()));
    let (sigma, wd) = (zeta * w0, w0 * (1.0 - zeta * zeta).sqrt());
    let t_peak = (wd / sigma).det_atan() / wd;
    let x_max = v0 / wd * (-sigma * t_peak).det_exp() * (wd * t_peak).det_sin();
    assert_eq!(traj.impacts.len(), 1, "{:?}", traj.impacts);
    let hit = impact(&traj, 0);
    assert_eq!((hit.on, hit.bound), (ImpactOn::EndStop(0), Bound::Max));
    near(hit.time, 0.5, 1e-6, "time");
    near(hit.arrival_speed, v0, 1e-5, "arrival");
    near(hit.peak_force.unwrap_or(f64::NAN), c * v0, 1e-2, "peak force");
    near(hit.stroke_used.unwrap_or(f64::NAN), x_max, 1e-4, "stroke used");
    assert!(!hit.bottomed_out && hit.impulse.is_none());
    // It leaves backwards at ω₀·x_max, and the damper took the kinetic energy it did not give back.
    let end = last(&traj);
    near(rate(end), -w0 * x_max, 1e-3, "rate on leaving");
    near(hit.absorbed_energy, 0.5 * m * (v0 * v0 - rate(end).det_powi(2)), 0.5, "absorbed");
    near(books(end), books(&traj.samples[0]), 0.5, "energy books");
    near(traj.stop_energy.first().copied().unwrap_or(f64::NAN), hit.absorbed_energy, 1e-6, "the element's own energy");
}

/// c·v² with no return spring, ahead of a rigid stop at the end of the stroke: m·v·dv/dx = −c v²,
/// so v = v₀·e^(−c·x/m). With c/m = 0.05 per mm and a 10 mm stroke, v = v₀·e^(−½) at the end,
/// the damper has taken ½ m v₀² (1 − e^(−1)), and the stop takes the rest. (The step that
/// reaches the stop is not cut at the end of the stroke: the damper's energy is good to the
/// damping of a part of that step, a few µJ at this step.)
#[test]
fn a_quadratic_damper_bottoms_out_on_the_stop_behind_it() {
    let (m, c, v0, stroke) = (2.0, 0.1, 100.0, 10.0);
    let damper = StopLaw::Damper { stroke, force: DamperForce::Quadratic { c }, return_stiffness: 0.0, return_preload: 0.0 };
    let model = stopped(on_x(m, 0.0, v0, vec![end_stop(Bound::Max, 50.0, damper)]), -100.0, 50.0 + stroke);
    let traj = ok(simulate(&model, &Settings::rk4(1.0, 1e-4, 0.05)));
    assert_eq!(traj.impacts.len(), 2, "{:?}", traj.impacts);
    let (soft, hard) = (impact(&traj, 0), impact(&traj, 1));
    assert_eq!((soft.on, hard.on), (ImpactOn::EndStop(0), ImpactOn::Stop(0)));
    near(soft.time, 0.5, 1e-6, "damper time");
    near(soft.arrival_speed, v0, 1e-5, "damper arrival");
    near(soft.peak_force.unwrap_or(f64::NAN), c * v0 * v0, 1e-2, "peak force c·v²");
    assert!(soft.bottomed_out, "{soft:?}");
    near(soft.stroke_used.unwrap_or(f64::NAN), stroke, 1e-6, "stroke used");
    let v_end = v0 * (-c * stroke / m).det_exp();
    near(soft.absorbed_energy, 0.5 * m * (v0 * v0 - v_end * v_end), 1.0, "damper energy");
    // The stop meets it at 60.65 mm/s, after (e^(½) − 1)/(0.05·v₀) s of stroke.
    near(hard.time, 0.5 + ((c * stroke / m).det_exp() - 1.0) / (c / m * v0), 1e-4, "stop time");
    near(hard.arrival_speed, v_end, 1e-3, "stop arrival");
    near(hard.absorbed_energy, 0.5 * m * v_end * v_end, 0.5, "stop energy");
    let end = last(&traj);
    near(value(end), 50.0 + stroke, 1e-6, "rests on the stop");
    near(end.energy.dissipated, 0.5 * m * v0 * v0, 1.5, "all of it dissipated");
}

/// A force that is a table of the compression, 100 + 40·x mN, independent of the speed: the body
/// stops where ∫ F dx = ½ m v², 20x² + 100x = 10⁴, x = 20 mm.
#[test]
fn a_tabulated_damper_stops_the_body_where_its_work_equals_the_kinetic_energy() {
    let (m, v0) = (2.0, 100.0);
    let damper = StopLaw::Damper {
        stroke: 30.0,
        force: DamperForce::Table { points: vec![(0.0, 100.0), (30.0, 1300.0)], smoothing_speed: 1.0 },
        return_stiffness: 0.0,
        return_preload: 0.0,
    };
    let traj = ok(simulate(&on_x(m, 0.0, v0, vec![end_stop(Bound::Max, 20.0, damper)]), &Settings::rk4(1.0, 1e-4, 0.1)));
    assert_eq!(traj.impacts.len(), 1, "{:?}", traj.impacts);
    let hit = impact(&traj, 0);
    near(hit.time, 0.2, 1e-6, "time");
    near(hit.stroke_used.unwrap_or(f64::NAN), 20.0, 0.1, "stroke used");
    near(hit.peak_force.unwrap_or(f64::NAN), 900.0, 2.0, "peak force");
    near(hit.absorbed_energy, 0.5 * m * v0 * v0, 0.5, "absorbed");
    assert!(!hit.bottomed_out);
    near(value(last(&traj)), 40.0, 0.1, "where it rests");
}

#[test]
fn a_damper_below_the_lower_end_works_the_same_way() {
    let damper = StopLaw::Damper { stroke: 10.0, force: DamperForce::Linear { c: 40.0 }, return_stiffness: 0.0, return_preload: 0.0 };
    let model = on_x(2.0, 0.0, -100.0, vec![end_stop(Bound::Min, -50.0, damper)]);
    let traj = ok(simulate(&model, &Settings::rk4(1.0, 1e-3, 0.1)));
    let hit = impact(&traj, 0);
    assert_eq!(hit.bound, Bound::Min);
    near(hit.time, 0.5, 1e-6, "time");
    near(hit.arrival_speed, 100.0, 1e-5, "arrival");
    // m v̇ = −c v: it stops after m·v₀/c = 5 mm, having given up all its kinetic energy.
    near(hit.stroke_used.unwrap_or(f64::NAN), 5.0, 1e-2, "stroke used");
    near(hit.absorbed_energy, 1e4, 1.0, "absorbed");
    near(value(last(&traj)), -55.0, 1e-2, "where it rests");
    // What the damper took out is in `stop_energy` too, impacts recorded or not.
    assert_eq!(traj.stop_energy.len(), 1);
    near(traj.stop_energy[0], hit.absorbed_energy, 1e-6, "as the impact has it");
}

// ---- Compliant stops ----

/// A one-sided spring of 800 kg/s² under 2 kg at 100 mm/s: a half period π/ω = 0.157 s of a
/// 20 rad/s oscillator, 5 mm deep, 4000 mN at most, and it leaves at the speed it came with.
#[test]
fn a_compliant_stop_is_a_one_sided_spring() {
    let law = StopLaw::Compliant { stiffness: 800.0, damping: 0.0 };
    let traj = ok(simulate(&on_x(2.0, 0.0, 100.0, vec![end_stop(Bound::Max, 42.0, law)]), &Settings::rk4(1.0, 1e-4, 0.1)));
    assert_eq!(traj.impacts.len(), 1, "{:?}", traj.impacts);
    let hit = impact(&traj, 0);
    near(hit.time, 0.42, 1e-6, "time");
    near(hit.arrival_speed, 100.0, 1e-5, "arrival");
    near(hit.stroke_used.unwrap_or(f64::NAN), 5.0, 1e-4, "penetration");
    near(hit.peak_force.unwrap_or(f64::NAN), 4000.0, 0.1, "peak force");
    near(hit.absorbed_energy, 0.0, 1e-6, "nothing is dissipated");
    let exit = 0.42 + std::f64::consts::PI / 20.0;
    near(value(last(&traj)), 42.0 - 100.0 * (1.0 - exit), 5e-3, "after");
    near(rate(last(&traj)), -100.0, 5e-3, "leaves as fast");
    // Inside the contact the energy is shared between the body and the spring.
    let inside = at(&traj, 0.5);
    assert!(inside.energy.spring > 1.0 && inside.energy.kinetic < 1e4);
    near(books(inside), books(&traj.samples[0]), 1e-2, "energy books");
}

#[test]
fn a_damped_compliant_stop_dissipates_what_it_does_not_give_back() {
    let law = StopLaw::Compliant { stiffness: 800.0, damping: 40.0 };
    let traj = ok(simulate(&on_x(2.0, 0.0, 100.0, vec![end_stop(Bound::Max, 42.0, law)]), &Settings::rk4(1.0, 1e-4, 0.1)));
    let hit = impact(&traj, 0);
    let end = last(&traj);
    assert!(rate(end) < 0.0 && rate(end).abs() < 100.0, "{}", rate(end));
    near(hit.absorbed_energy, 1e4 - 0.5 * 2.0 * rate(end).det_powi(2), 0.5, "absorbed");
    near(books(end), books(&traj.samples[0]), 0.5, "energy books");
}

/// A value reaching an element at 20 m/s: the step cut back to the instant it arrives leaves it
/// a hair (`v·Δt`) before the element's position, and its contact must not end there and be met
/// again. A stiff compliant stop (1 kg on 10⁶ kg/s², ω = 1000 rad/s, 20 mm deep) and a linear
/// damper (c = 1000 kg/s, which stops it m·v₀/c = 20 mm in) are each one impact.
#[test]
fn a_fast_arrival_on_an_end_stop_element_is_one_impact() {
    let v0 = 2e4;
    let stiff = StopLaw::Compliant { stiffness: 1e6, damping: 0.0 };
    let traj = ok(simulate(&on_x(1.0, 0.0, v0, vec![end_stop(Bound::Max, 100.0, stiff)]), &Settings::rk4(0.02, 1e-5, 0.005)));
    assert_eq!(traj.impacts.len(), 1, "{:?}", traj.impacts);
    let hit = impact(&traj, 0);
    near(hit.time, 0.005, 1e-9, "time");
    near(hit.arrival_speed, v0, 1e-6 * v0, "arrival");
    near(hit.stroke_used.unwrap_or(f64::NAN), 20.0, 1e-2, "penetration");
    near(rate(last(&traj)), -v0, 1e-3 * v0, "leaves as fast");
    let damper = StopLaw::Damper { stroke: 50.0, force: DamperForce::Linear { c: 1000.0 }, return_stiffness: 0.0, return_preload: 0.0 };
    let traj = ok(simulate(&on_x(1.0, 0.0, v0, vec![end_stop(Bound::Max, 100.0, damper)]), &Settings::rk4(0.02, 1e-5, 0.005)));
    assert_eq!(traj.impacts.len(), 1, "{:?}", traj.impacts);
    let hit = impact(&traj, 0);
    near(hit.time, 0.005, 1e-9, "time");
    near(hit.arrival_speed, v0, 1e-6 * v0, "arrival");
    near(hit.stroke_used.unwrap_or(f64::NAN), 20.0, 1e-3, "stroke used");
    near(hit.absorbed_energy, 0.5 * v0 * v0, 1e-4 * v0 * v0, "absorbed");
    assert!(!hit.bottomed_out);
}

/// A damped compliant stop (2 kg, 800 kg/s², 40 kg/s) at 42.5 mm, reached at 100 mm/s: the damping
/// makes the force jump to c·v = 4000 mN where the value arrives, which the error control cannot
/// follow at a step fixed at 10 ms (`min_step` = `max_step`) and tolerances of 10⁻⁵. The step that
/// carries the value past 42.5 mm is cut back to the instant it arrives, 42.5/100 = 0.425 s,
/// instead of being rejected for good (`StepTooSmall`); the run ends in the contact at 0.5 s.
#[test]
fn a_step_the_error_control_would_reject_is_cut_back_to_the_element_it_crosses() {
    let law = StopLaw::Compliant { stiffness: 800.0, damping: 40.0 };
    let model = on_x(2.0, 0.0, 100.0, vec![end_stop(Bound::Max, 42.5, law)]);
    let mut settings = Settings::adaptive(0.5, 0.1, 1e-5, 1e-5);
    settings.integrator = Integrator::Adaptive { rel_tol: 1e-5, abs_tol: 1e-5, min_step: 0.01, max_step: 0.01 };
    let traj = ok(simulate(&model, &settings));
    assert_eq!(traj.impacts.len(), 1, "{:?}", traj.impacts);
    let hit = impact(&traj, 0);
    near(hit.time, 0.425, 1e-9, "time");
    near(hit.arrival_speed, 100.0, 1e-5, "arrival");
    near(hit.peak_force.unwrap_or(f64::NAN), 4000.0, 0.5, "peak force c·v");
    near(last(&traj).time, 0.5, 1e-9, "the run reaches its end");
}

// ---- Input ----

#[test]
fn bad_end_stops_are_refused_with_the_number_named() {
    let damper = |force: DamperForce, stroke: f64, return_stiffness: f64| StopLaw::Damper { stroke, force, return_stiffness, return_preload: 0.0 };
    for (force, what) in [
        (end_stop(Bound::Max, f64::INFINITY, StopLaw::Compliant { stiffness: 1.0, damping: 0.0 }), "position"),
        (end_stop(Bound::Max, 1.0, StopLaw::Compliant { stiffness: 0.0, damping: 0.0 }), "stiffness"),
        (end_stop(Bound::Max, 1.0, StopLaw::Compliant { stiffness: 1.0, damping: -1.0 }), "damping"),
        (end_stop(Bound::Max, 1.0, damper(DamperForce::Linear { c: 1.0 }, 0.0, 0.0)), "stroke"),
        (end_stop(Bound::Max, 1.0, damper(DamperForce::Quadratic { c: -1.0 }, 1.0, 0.0)), "coefficient"),
        (end_stop(Bound::Max, 1.0, damper(DamperForce::Linear { c: 1.0 }, 1.0, -1.0)), "return"),
        (end_stop(Bound::Max, 1.0, damper(DamperForce::Table { points: vec![(1.0, 1.0), (0.5, 2.0)], smoothing_speed: 0.0 }, 1.0, 0.0)), "table"),
        (end_stop(Bound::Max, 1.0, damper(DamperForce::Table { points: vec![], smoothing_speed: 0.0 }, 1.0, 0.0)), "table"),
        (end_stop(Bound::Max, 1.0, damper(DamperForce::Table { points: vec![(0.0, 1.0)], smoothing_speed: -1.0 }, 1.0, 0.0)), "smoothing"),
    ] {
        let why = refused(force.clone());
        assert!(why.contains("force 0") && why.contains(what), "{what}: {why}");
    }
    // An element on a value the joint does not have, or on a joint that has none.
    let law = StopLaw::Compliant { stiffness: 1.0, damping: 0.0 };
    let off = Force::EndStop { at: Coord::new(0, 3), bound: Bound::Max, position: 1.0, reference: None, law: law.clone() };
    assert!(refused(off).contains("no value 3"));
    let nowhere = Force::EndStop { at: Coord::new(4, 0), bound: Bound::Max, position: 1.0, reference: None, law };
    assert!(refused(nowhere).contains("no joint 4"));
}

#[test]
fn end_stops_read_and_write_as_json_and_a_run_without_stops_is_unchanged() {
    let force = end_stop(
        Bound::Min,
        -3.0,
        StopLaw::Damper {
            stroke: 2.0,
            force: DamperForce::Table { points: vec![(0.0, 1.0), (2.0, 5.0)], smoothing_speed: 0.5 },
            return_stiffness: 4.0,
            return_preload: 0.5,
        },
    );
    let json = match serde_json::to_value(&force) {
        Ok(v) => v,
        Err(e) => panic!("{e}"),
    };
    assert_eq!(json["type"], "end_stop");
    assert_eq!(json["bound"], "min");
    assert_eq!(json["law"]["kind"], "damper");
    let back: Force = match serde_json::from_value(json) {
        Ok(f) => f,
        Err(e) => panic!("{e}"),
    };
    assert_eq!(back, force);
    // An impact names what it was on.
    let on = match serde_json::to_value(ImpactOn::Stop(2)) {
        Ok(v) => v,
        Err(e) => panic!("{e}"),
    };
    assert_eq!(on, serde_json::json!({"kind": "stop", "index": 2}));
    // No stops: no impacts, and nothing in the serialized trajectory.
    let free = ok(simulate(&on_x(1.0, 0.0, 10.0, vec![]), &Settings::rk4(0.1, 1e-3, 0.05)));
    assert!(free.impacts.is_empty());
    let shown = match serde_json::to_value(&free) {
        Ok(v) => v,
        Err(e) => panic!("{e}"),
    };
    assert!(shown.get("impacts").is_none());
    assert!(shown.get("stop_energy").is_none());
}

/// A table damper under a push that holds the compression (1 kg, 8000 mN of damper, pushed by
/// 1000 mm/s²): the force is a ramp of the speed over 1 mm/s, so the body settles at the creep
/// speed where the damper balances the push, 1000·1/8000 = 0.125 mm/s, and does not chatter.
#[test]
fn a_tabulated_damper_under_a_steady_push_creeps_without_chattering() {
    let damper = StopLaw::Damper {
        stroke: 20.0,
        force: DamperForce::Table { points: vec![(0.0, 8000.0), (20.0, 8000.0)], smoothing_speed: 1.0 },
        return_stiffness: 0.0,
        return_preload: 0.0,
    };
    let model = on_slider(Vec3::X, Vec3::Y, 1.0, 0.0, 0.0, Vec3::new(1000.0, 0.0, 0.0), vec![end_stop(Bound::Max, 80.0, damper)]);
    let traj = ok(simulate(&model, &Settings::rk4(0.6, 1e-4, 0.1)));
    let hit = impact(&traj, 0);
    // The damper starts at its position, 80 mm: 80 mm of free fall at 1000 mm/s², √(2·1000·80)
    // = 400 mm/s. It then stops the body over 400²/(2·7000) = 11.4 mm, 8000 mN against a push of
    // 1000 mN.
    let arrival = (2.0 * 1000.0 * 80.0_f64).sqrt();
    near(hit.arrival_speed, arrival, 1e-3, "arrival");
    near(hit.stroke_used.unwrap_or(f64::NAN), arrival.det_powi(2) / (2.0 * 7000.0), 0.1, "stroke used");
    near(rate(last(&traj)), 0.125, 0.01, "creep speed");
    assert!(traj.samples.iter().filter(|s| s.time >= 0.5).all(|s| rate(s) > 0.0), "the speed changed sign");
}
