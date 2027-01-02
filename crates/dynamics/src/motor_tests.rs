//! Motors and supplies ([`crate::motor`]) against the numbers their equations give by hand
//! (#44185): `V = R·I + Ke·ω`, `T = Kt·I`.

use crate::motor::{Converter, Demand, Gearing, Motor, derivative, exceeds, integral, intervals, rms, state, supply_state};

fn near(a: f64, b: f64) {
    assert!((a - b).abs() <= 1e-9 * b.abs().max(1.0), "{a} is not {b}");
}

/// Kt = 0.1 N·m/A, Ke = 0.1 V·s/rad, R = 2 Ω, no limits.
const MOTOR: Motor =
    Motor { torque_constant: 0.1, back_emf_constant: 0.1, resistance: 2.0, rotor_inertia: 0.0, peak_current: None, continuous_current: None };
const DIRECT: Gearing = Gearing { ratio: 1.0, efficiency: 1.0 };

fn ideal(supply_voltage: f64) -> Converter {
    Converter { supply_voltage, max_duty: 1.0, efficiency: 1.0, standing_loss: 0.0 }
}

fn demand(effort: f64, rate: f64) -> Demand {
    Demand { effort, rate, acceleration: 0.0 }
}

/// 0.4 N·m at 100 rad/s: 4 A and 2·4 + 0.1·100 = 18 V. From 12 V only (12 − 10)/2 = 1 A is there:
/// 0.1 N·m, 10 W of shaft power and 2 W in the winding.
#[test]
fn twelve_volts_give_a_quarter_of_the_torque_eighteen_give() {
    let s = state(&MOTOR, &DIRECT, &ideal(12.0), &demand(0.4, 100.0));
    near(s.current, 4.0);
    near(s.voltage, 18.0);
    near(s.available_current.unwrap(), 1.0);
    near(s.available_torque.unwrap(), 0.1);
    near(s.voltage_excess(&ideal(12.0)), 0.5);
    let there = state(&MOTOR, &DIRECT, &ideal(12.0), &demand(s.available_torque.unwrap(), 100.0));
    near(there.shaft_power, 10.0);
    near(there.copper_loss, 2.0);
    near(there.voltage, 12.0);
    assert!(!exceeds(there.voltage_excess(&ideal(12.0))));
    // At exactly 18 V it is just enough, turning either way.
    for way in [1.0, -1.0] {
        let s = state(&MOTOR, &DIRECT, &ideal(18.0), &demand(0.4 * way, 100.0 * way));
        assert!(!exceeds(s.voltage_excess(&ideal(18.0))));
        near(s.available_torque.unwrap(), 0.4 * way);
        near(s.supply_power, 72.0);
    }
}

/// At a stall the shaft does no work and the winding still heats: 3 A in 2 Ω are 18 W.
#[test]
fn a_stalled_motor_heats_without_shaft_power() {
    let s = state(&MOTOR, &DIRECT, &ideal(12.0), &demand(0.3, 0.0));
    near(s.shaft_power, 0.0);
    near(s.copper_loss, 18.0);
    near(s.terminal_power, 18.0);
    near(s.voltage, 6.0);
    // 12 V over 2 Ω, or the peak current when that is less.
    near(s.available_current.unwrap(), 6.0);
    let limited = Motor { peak_current: Some(5.0), ..MOTOR };
    near(state(&limited, &DIRECT, &ideal(12.0), &demand(-0.3, 0.0)).available_current.unwrap(), -5.0);
    near(s.current_excess(2.0), 0.5);
}

/// Braking 0.4 N·m at 100 rad/s: −4 A against 10 V of back-EMF leaves 2 V, so the shaft gives
/// 40 W, 32 W of them heat the winding and 8 W come back; a converter of 80 % passes 6.4 W on.
#[test]
fn braking_gives_back_what_the_winding_does_not_take() {
    let converter = Converter { efficiency: 0.8, ..ideal(24.0) };
    let s = state(&MOTOR, &DIRECT, &converter, &demand(-0.4, 100.0));
    near(s.voltage, 2.0);
    near(s.shaft_power, -40.0);
    near(s.copper_loss, 32.0);
    near(s.terminal_power, -8.0);
    near(s.supply_power, -6.4);
    // The back-EMF helps a brake: (24 + 10)/2 A.
    near(s.available_current.unwrap(), -17.0);
    // Driving, the same converter takes 72/0.8 W, and its standing loss on top.
    let converter = Converter { standing_loss: 1.5, ..converter };
    near(state(&MOTOR, &DIRECT, &converter, &demand(0.4, 100.0)).supply_power, 91.5);
}

/// Too fast for the supply, a motor can't even idle: 0.1 V·s/rad at 150 rad/s are 15 V.
#[test]
fn a_motor_faster_than_its_supply_is_past_the_voltage_at_no_torque() {
    for way in [1.0, -1.0] {
        let s = state(&MOTOR, &DIRECT, &ideal(12.0), &demand(0.0, 150.0 * way));
        near(s.voltage_excess(&ideal(12.0)), 0.25);
        assert_eq!((s.available_current, s.available_torque), (None, None), "0 A takes 15 V");
    }
}

/// Held back with 0.1 N·m at 200 rad/s from 12 V: against 20 V of back-EMF the voltage holds from
/// (20 − 12)/2 = 4 A to (20 + 12)/2 = 16 A of braking. A peak current of 1 A allows none of them,
/// one of 5 A allows 5 A, and 1 A alone would take 18 V.
#[test]
fn a_motor_too_fast_to_brake_gently_has_no_current_within_a_low_peak() {
    for way in [1.0, -1.0] {
        let at = |peak| state(&Motor { peak_current: peak, ..MOTOR }, &DIRECT, &ideal(12.0), &demand(-0.1 * way, 200.0 * way));
        let s = at(Some(1.0));
        near(s.current, -way);
        near(s.voltage, 18.0 * way);
        assert_eq!((s.available_current, s.available_torque), (None, None));
        near(at(None).available_current.unwrap(), -16.0 * way);
        near(at(Some(5.0)).available_current.unwrap(), -5.0 * way);
        near(at(Some(4.0)).available_torque.unwrap(), -0.4 * way);
    }
    // Driving it on at that speed asks for a current the other way.
    let s = state(&MOTOR, &DIRECT, &ideal(12.0), &demand(0.1, 200.0));
    assert_eq!(s.available_current, None);
    // At the speed its voltage just holds, it idles.
    near(state(&MOTOR, &DIRECT, &ideal(12.0), &demand(0.1, 120.0)).available_current.unwrap(), 0.0);
}

/// A 5:1 reduction of 80 %, turned round, lifting and lowering 2 N·m at 10 rad/s: 50 rad/s at the
/// motor, 2/5/0.8 = 0.5 N·m to lift and 2/5·0.8 = 0.32 N·m to hold it back.
#[test]
fn a_reduction_loses_against_the_motor_and_helps_it_brake() {
    let gearing = Gearing { ratio: -5.0, efficiency: 0.8 };
    let up = state(&MOTOR, &gearing, &ideal(24.0), &demand(2.0, 10.0));
    near(up.speed, -50.0);
    near(up.torque, -0.5);
    near(up.shaft_power, 25.0);
    let down = state(&MOTOR, &gearing, &ideal(24.0), &demand(2.0, -10.0));
    near(down.speed, 50.0);
    near(down.torque, -0.32);
    near(down.shaft_power, -16.0);
    // A rotor of 1e-3 kg·m² speeding up with the joint's 4 rad/s² takes 1e-3 · 20 N·m more.
    let motor = Motor { rotor_inertia: 1e-3, ..MOTOR };
    let s = state(&motor, &gearing, &ideal(24.0), &Demand { effort: 2.0, rate: 10.0, acceleration: 4.0 });
    near(s.torque, -0.52);
}

/// Two axes on one supply of 12 V: what one feeds back the other uses first, and the rest goes
/// into the supply only if it takes it.
#[test]
fn axes_share_a_supply_and_their_feedback() {
    let both = supply_state(12.0, false, [48.0, 48.0].into_iter());
    near(both.current, 8.0);
    let shared = supply_state(12.0, false, [48.0, -12.0].into_iter());
    near(shared.current, 3.0);
    near(shared.rejected, 0.0);
    let refused = supply_state(12.0, false, [6.0, -18.0].into_iter());
    near(refused.power, -12.0);
    near(refused.current, 0.0);
    near(refused.rejected, 12.0);
    let taken = supply_state(12.0, true, [6.0, -18.0].into_iter());
    near(taken.current, -1.0);
    near(taken.rejected, 0.0);
}

#[test]
fn intervals_start_and_end_where_the_line_passes_the_limit() {
    let times = [0.0, 1.0, 2.0, 3.0, 4.0, 5.0];
    let got = intervals(&times, &[-1.0, 1.0, 3.0, -1.0, -1.0, 2.0]);
    assert_eq!(got.len(), 2);
    let (a, b) = (got[0], got[1]);
    near(a.start, 0.5);
    near(a.end, 2.75);
    assert_eq!((a.first, a.last, a.worst), (1, 2, 2));
    // The last one is still open when the run ends.
    near(b.start, 4.0 + 1.0 / 3.0);
    near(b.end, 5.0);
    assert_eq!((b.first, b.last, b.worst), (5, 5, 5));
    assert!(intervals(&times, &[0.0; 6]).is_empty());
    let all = intervals(&times, &[1.0; 6]);
    assert_eq!((all[0].start, all[0].end, all[0].worst), (0.0, 5.0, 0));
    assert!(intervals(&[], &[]).is_empty());
}

/// From 2 to −1 over 3 s a line has 2 above zero and 0.5 below it. The mean of 3² over 1 s of a 4 s period is 9/4.
#[test]
fn sums_split_at_zero_and_rests_count_in_the_rms() {
    let (plus, minus) = integral(&[0.0, 3.0], [2.0, -1.0].into_iter());
    near(plus, 2.0);
    near(minus, 0.5);
    near(rms(&[0.0, 1.0], [3.0, -3.0].into_iter(), 4.0), 1.5);
    near(integral(&[1.0], [5.0].into_iter()).0, 0.0);
}

/// Exact on a parabola, at uneven instants too: d/dt (t² − t) = 2t − 1.
#[test]
fn a_parabolas_derivative_is_exact() {
    let times = [0.0, 0.5, 2.0, 2.25, 4.0];
    let values: Vec<f64> = times.iter().map(|t| t * t - t).collect();
    for (t, d) in times.iter().zip(derivative(&times, &values)) {
        near(d, 2.0 * t - 1.0);
    }
    assert_eq!(derivative(&[0.0, 2.0], &[1.0, 5.0]), [2.0, 2.0]);
    assert_eq!(derivative(&[1.0], &[7.0]), [0.0]);
}
