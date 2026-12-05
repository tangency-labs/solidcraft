//! Independent, f64 reference for one glass volume and one opaque solid.
//! Consumes sorted ray events from an independent closed-boundary solver;
//! does not assume triangle contacts carry a material model. At an opaque
//! interface no ray is transmitted through the solid. A reflected ray,
//! if the eventual BSDF returns one, remains in the incident medium.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Solid {
    Glass,
    Opaque,
}
#[derive(Clone, Copy, Debug)]
struct Event {
    t_mm: f64,
    member: Solid,
    entering: bool,
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum Outcome {
    GlassInterface {
        entering: bool,
        t_mm: f64,
        attenuation: [f64; 3],
    },
    OpaqueInterface {
        t_mm: f64,
        attenuation: [f64; 3],
        incident_in_glass: bool,
    },
    Miss,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Refusal {
    Invalid,
    AmbiguousSeam,
    InconsistentOccupancy,
}
fn first_surface(
    inside: bool,
    events: &[Event],
    extinction: [f64; 3],
    clearance_mm: f64,
) -> Result<Outcome, Refusal> {
    first_surface_impl(inside, events, extinction, clearance_mm, false)
}

fn first_surface_impl(
    inside: bool,
    events: &[Event],
    extinction: [f64; 3],
    clearance_mm: f64,
    certified_bond_at_first_hit: bool,
) -> Result<Outcome, Refusal> {
    if events.len() > 4096
        || !clearance_mm.is_finite()
        || clearance_mm <= 0.
        || extinction.into_iter().any(|a| !a.is_finite() || a < 0.)
        || events.iter().any(|e| !e.t_mm.is_finite() || e.t_mm <= 0.)
    {
        return Err(Refusal::Invalid);
    }
    for w in events.windows(2) {
        if w[1].t_mm < w[0].t_mm {
            return Err(Refusal::Invalid);
        }
    }
    let Some(event) = events.first() else {
        return if inside {
            Err(Refusal::InconsistentOccupancy)
        } else {
            Ok(Outcome::Miss)
        };
    };
    if events
        .get(1)
        .is_some_and(|next| next.t_mm - event.t_mm <= clearance_mm)
    {
        // A geometry solver must prove an opposed, positive-area shared
        // patch and that this ray hits its relative interior. Exact equal
        // analytic event distances alone are not a bond certificate.
        let other = &events[1];
        let bonded_pair = event.t_mm == other.t_mm
            && matches!(
                (event.member, event.entering, other.member, other.entering),
                (Solid::Glass, false, Solid::Opaque, true)
                    | (Solid::Opaque, true, Solid::Glass, false)
            );
        let isolated = events
            .get(2)
            .is_none_or(|next| next.t_mm - event.t_mm > clearance_mm);
        if certified_bond_at_first_hit && inside && bonded_pair && isolated {
            return Ok(Outcome::OpaqueInterface {
                t_mm: event.t_mm,
                attenuation: extinction.map(|sigma| (-sigma * event.t_mm).exp()),
                incident_in_glass: true,
            });
        }
        // A shared interface or sub-clearance double event needs an explicit
        // certified contact rule. Sort order is never a substitute for one.
        return Err(Refusal::AmbiguousSeam);
    }
    let attenuation = if inside {
        extinction.map(|sigma| (-sigma * event.t_mm).exp())
    } else {
        [1.; 3]
    };
    match event.member {
        Solid::Glass if event.entering != inside => Ok(Outcome::GlassInterface {
            entering: event.entering,
            t_mm: event.t_mm,
            attenuation,
        }),
        Solid::Opaque if event.entering => Ok(Outcome::OpaqueInterface {
            t_mm: event.t_mm,
            attenuation,
            incident_in_glass: inside,
        }),
        _ => Err(Refusal::InconsistentOccupancy),
    }
}
/// Synthetic control with the front of a solid 2 mm inside glass and the
/// exit beyond the solid's surface. The ray is already transmitted into
/// the glass. Exit below the opaque solid is deliberately not followed.
pub(super) fn reference_control() -> [f64; 3] {
    let events = [
        Event {
            t_mm: 2.,
            member: Solid::Opaque,
            entering: true,
        },
        Event {
            t_mm: 4.,
            member: Solid::Glass,
            entering: false,
        },
        Event {
            t_mm: 5.,
            member: Solid::Opaque,
            entering: false,
        },
    ];
    match first_surface(true, &events, [0.25, 0.5, 1.], 0.001).unwrap() {
        Outcome::OpaqueInterface {
            t_mm: 2.,
            attenuation,
            incident_in_glass: true,
        } => attenuation,
        _ => unreachable!(),
    }
}
pub(super) fn bonded_reference_control() -> [f64; 3] {
    let events = [
        Event {
            t_mm: 2.,
            member: Solid::Glass,
            entering: false,
        },
        Event {
            t_mm: 2.,
            member: Solid::Opaque,
            entering: true,
        },
    ];
    match first_surface_impl(true, &events, [0.25, 0.5, 1.], 0.001, true).unwrap() {
        Outcome::OpaqueInterface {
            t_mm: 2.,
            attenuation,
            incident_in_glass: true,
        } => attenuation,
        _ => unreachable!(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn event(t_mm: f64, member: Solid, entering: bool) -> Event {
        Event {
            t_mm,
            member,
            entering,
        }
    }
    #[test]
    fn intersecting_opaque_front_keeps_incident_medium_and_beer_distance() {
        assert_eq!(
            reference_control(),
            [(-0.5_f64).exp(), (-1.0_f64).exp(), (-2.0_f64).exp()]
        );
        let e = [
            event(1., Solid::Glass, true),
            event(3., Solid::Opaque, true),
            event(5., Solid::Glass, false),
            event(6., Solid::Opaque, false),
        ];
        assert_eq!(
            first_surface(false, &e, [1.; 3], 0.001),
            Ok(Outcome::GlassInterface {
                entering: true,
                t_mm: 1.,
                attenuation: [1.; 3]
            })
        );
        let e = [
            event(1., Solid::Opaque, true),
            event(3., Solid::Glass, true),
            event(5., Solid::Opaque, false),
            event(6., Solid::Glass, false),
        ];
        assert_eq!(
            first_surface(false, &e, [1.; 3], 0.001),
            Ok(Outcome::OpaqueInterface {
                t_mm: 1.,
                attenuation: [1.; 3],
                incident_in_glass: false
            })
        );
    }
    #[test]
    fn bonded_contact_has_no_fictitious_air_interface() {
        assert_eq!(bonded_reference_control(), reference_control());
        let a = event(2., Solid::Glass, false);
        let b = event(2., Solid::Opaque, true);
        let ok = first_surface_impl(true, &[a, b], [1.; 3], 0.001, true).unwrap();
        assert_eq!(
            first_surface_impl(true, &[b, a], [1.; 3], 0.001, true),
            Ok(ok)
        );
        assert_eq!(
            first_surface_impl(false, &[a, b], [1.; 3], 0.001, true),
            Err(Refusal::AmbiguousSeam)
        );
        assert_eq!(
            first_surface_impl(
                true,
                &[a, b, event(2.00001, Solid::Glass, true)],
                [1.; 3],
                0.001,
                true
            ),
            Err(Refusal::AmbiguousSeam)
        );
        assert_eq!(
            first_surface_impl(
                true,
                &[a, event(2.00001, Solid::Opaque, true)],
                [1.; 3],
                0.001,
                true
            ),
            Err(Refusal::AmbiguousSeam)
        );
    }
    #[test]
    fn refuses_ambiguous_priorities_and_missing_exit() {
        for t in [1., 1.0001] {
            let a = event(1., Solid::Glass, true);
            let b = event(t, Solid::Opaque, true);
            assert_eq!(
                first_surface(false, &[a, b], [1.; 3], 0.001),
                Err(Refusal::AmbiguousSeam)
            );
            if t == 1. {
                assert_eq!(
                    first_surface(false, &[b, a], [1.; 3], 0.001),
                    Err(Refusal::AmbiguousSeam)
                );
            }
        }
        assert_eq!(
            first_surface(true, &[], [1.; 3], 0.001),
            Err(Refusal::InconsistentOccupancy)
        );
        assert_eq!(first_surface(false, &[], [1.; 3], 0.001), Ok(Outcome::Miss));
        assert_eq!(
            first_surface(false, &[event(2., Solid::Glass, false)], [1.; 3], 0.001),
            Err(Refusal::InconsistentOccupancy)
        );
    }
}
