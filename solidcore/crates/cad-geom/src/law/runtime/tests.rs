//! Analytic checks for the bounded runtime language.
use super::*;
use std::f64::consts::{FRAC_PI_2, PI, TAU};

fn near(a: f64, b: f64) {
    assert!((a - b).abs() <= 2e-12 * b.abs().max(1.), "{a} != {b}");
}

fn check_jet(j: Jet, want: [f64; 6]) {
    for (actual, b) in [j.value, j.u, j.v, j.uu, j.uv, j.vv].into_iter().zip(want) {
        near(actual, b);
    }
}

#[test]
fn fitting_preserves_nonperiodic_end_at_tau_and_allows_reversed_charts() {
    let law = Law::parse(["v", "u", "u*v"], [[0., TAU], [-1., 1.]], &[]).unwrap();
    let s = law.surface().unwrap();
    let f = s.fit(1e-7).unwrap();
    assert_eq!(f.spans, 1);
    assert_eq!(f.face.points[3][3], [1., TAU, TAU]);
    assert!(f.position_bound < 1e-7);
    for tolerance in [0., -1., f64::NAN, f64::INFINITY] {
        assert!(matches!(s.fit(tolerance), Err(FitError::Tolerance)));
    }
}

#[test]
fn fitting_refuses_folds_and_unresolved_high_frequencies() {
    let folded = Law::parse(["u*u", "v", "0"], [[-1., 1.]; 2], &[]).unwrap();
    assert!(matches!(
        folded.surface().unwrap().fit(0.005),
        Err(FitError::Projection)
    ));
    let ripple = Law::parse(["u", "v", "sin(128*u)"], [[0., TAU], [0., 1.]], &[]).unwrap();
    assert!(matches!(
        ripple.surface().unwrap().fit(0.005),
        Err(FitError::Accuracy(_))
    ));
}

#[test]
fn full_jets_and_mixed_derivatives() {
    let law = Law::parse(
        ["ln(1+u+2*v)", "exp(u+2*v)", "10+A*cos(7*u+2*v+phase)"],
        UV,
        &PARAMS,
    )
    .unwrap();
    let [l, e, t] = law.derivatives([0., 0.]).unwrap();
    check_jet(l, [0., 1., 2., -1., -2., -4.]);
    check_jet(e, [1., 1., 2., 1., 2., 4.]);
    check_jet(t, [13., 0., 0., -147., -42., -12.]);
    check_jet(
        law.derivatives([0., PI / 4.]).unwrap()[2],
        [10., -21., -6., 0., 0., 0.],
    );
    let nested = Law::parse(["exp(ln(1+t))"], T, &[]).unwrap();
    check_jet(
        nested.derivatives([0.6]).unwrap()[0],
        [1.6, 1., 0., 0., 0., 0.],
    );
    let s = Law::parse(["u*u-v*v"], UV, &[]).unwrap();
    check_jet(
        s.derivatives([2., 3.]).unwrap()[0],
        [-5., 4., -6., 2., 0., -2.],
    );
}

#[test]
fn helix_and_lid() {
    let helix = Law::parse(["3*cos(t)", "3*sin(t)", "4*t"], [UV[0]], &[]).unwrap();
    for t in [0., 0.4, 1., PI, TAU] {
        let [x, y, z] = helix.derivatives([t]).unwrap();
        near(x.u * x.u + y.u * y.u + z.u * z.u, 25.);
        near(x.uu * x.uu + y.uu * y.uu + z.uu * z.uu, 9.);
        near(x.u * x.uu + y.u * y.uu + z.u * z.uu, 0.);
        near(z.value, 4. * t);
    }
    let mut lid = Law::parse(
        ["40*u", "30*v", "10+16*A*u*(1-u)*v*(1-v)"],
        [[0., 1.]; 2],
        &PARAMS[..1],
    )
    .unwrap();
    let j = lid.derivatives([0.5; 2]).unwrap();
    check_jet(j[2], [13., 0., 0., -24., 0., -24.]);
    for t in [0., 0.2, 0.5, 0.8, 1.] {
        for uv in [[0., t], [1., t], [t, 0.], [t, 1.]] {
            assert_eq!(lid.point(uv).unwrap()[2], 10.);
        }
    }
    lid.set("A", 0.).unwrap();
    assert_eq!(lid.point([0.5; 2]).unwrap(), [20., 15., 10.]);
}

const T: [[f64; 2]; 1] = [[0., 1.]];
const UV: [[f64; 2]; 2] = [[0., TAU]; 2];
const PARAMS: [Parameter<'static>; 2] = [
    Parameter {
        name: "A",
        value: 3.,
        bounds: [0., 3.],
    },
    Parameter {
        name: "phase",
        value: 0.,
        bounds: [-PI, PI],
    },
];

fn reject(s: &str, why: Reason) {
    let err = Law::parse([s], T, &[]).unwrap_err();
    assert!(
        matches!(err,Error::Expression{reason,..} if reason==why),
        "{s} -> {err:?}"
    );
}

#[test]
fn parse_once_and_rebind() {
    let mut law = Law::parse(["10 + A*cos(7*u + 2*v + phase)"], UV, &PARAMS).unwrap();
    assert_eq!(law.point([0., 0.]), Ok([13.]));
    law.set("A", 1.).unwrap();
    assert_eq!(law.point([0., 0.]), Ok([11.]));
    assert_eq!(law.point([0., FRAC_PI_2]), Ok([9.]));
    for bad in [-0.1, 3.01, f64::NAN, f64::INFINITY] {
        assert_eq!(law.set("A", bad), Err(Error::Parameter(0)));
    }
    assert_eq!(law.set("B", 1.), Err(Error::UnknownParameter));
    assert_eq!(law.point([0., 0.]), Ok([11.]));
    let err = Law::parse(["u", "10 + A*cos(7*u + )"], UV, &PARAMS).unwrap_err();
    assert_eq!(
        err,
        Error::Expression {
            component: 1,
            offset: 17,
            reason: Reason::Operand
        }
    );
}

#[test]
fn arithmetic_and_grammar() {
    let law = Law::parse(
        [
            "-2 + 3*4-2-1",
            "-(-t) + t*t + .25",
            "sin(0)+cos(0)+ln(1)+exp(0)",
        ],
        T,
        &[],
    )
    .unwrap();
    assert_eq!(law.point([0.5]), Ok([7., 1., 2.]));
    for s in ["", "sin()", "1+ ", "1/2 +", "*t", "π", "t * ( )"] {
        assert!(Law::parse([s], T, &[]).is_err(), "{s}");
    }
    for s in ["sin(2,3)", "cos(t", "(1+2"] {
        reject(s, Reason::Close);
    }
    for s in ["2t", "3 4", "t(t)", "1)", "1;", "t^2"] {
        reject(s, Reason::Trailing);
    }
    for s in ["unknown", "NaN", "Inf", "v", "cbrt(t)", "Sqrt(t)"] {
        reject(s, Reason::Name);
    }
    for s in [".", "0..2", &"9".repeat(400)] {
        reject(s, Reason::Literal);
    }
    reject("exp 1", Reason::Open);
    reject("sqrt t", Reason::Open);
    reject("sqrt(t,2)", Reason::Close);
    reject("sqrt()", Reason::Operand);
}

#[test]
fn sqrt_curve_endpoint_and_derivatives() {
    let law = Law::parse(["t", "sqrt(t)"], T, &[]).unwrap();
    law.validate_ranges().unwrap();
    assert_eq!(law.point([0.]), Ok([0., 0.]));
    let range = law.bounds(T).unwrap()[1];
    assert_eq!(range.lo, 0.);
    assert!(range.hi >= 1.);
    assert!(matches!(
        law.derivatives([0.]),
        Err(Error::Expression {
            component: 1,
            offset: 0,
            reason: Reason::SqrtDomain
        })
    ));
    assert!(law.frame(0.).is_err());
    check_jet(
        law.derivatives([0.25]).unwrap()[1],
        [0.5, 1., 0., -2., 0., 0.],
    );
}

#[test]
fn sqrt_mixed_derivatives_and_spherical_cap() {
    let law = Law::parse(["u", "v", "sqrt(29-u*u-v*v)"], [[-2., 2.]; 2], &[]).unwrap();
    assert!(!law.is_bicubic());
    let jet = law.derivatives([1., 2.]).unwrap()[2];
    let r = det::sqrt(24.);
    let cube = r * r * r;
    check_jet(
        jet,
        [r, -1. / r, -2. / r, -25. / cube, -2. / cube, -28. / cube],
    );
    let fit = law.surface().unwrap().fit(0.005).unwrap();
    assert!(fit.position_bound <= 0.005 && fit.spans > 1);
    let nested = Law::parse(["ln(sqrt(exp(2*t)))"], T, &[]).unwrap();
    check_jet(
        nested.derivatives([0.7]).unwrap()[0],
        [0.7, 1., 0., 0., 0., 0.],
    );
}

#[test]
fn sqrt_sign_is_checked_over_the_entire_domain_and_all_edits() {
    let law = Law::parse(["0*sqrt(t-0.5)"], T, &[]).unwrap();
    assert!(matches!(
        law.point([0.]),
        Err(Error::Expression {
            component: 0,
            offset: 2,
            reason: Reason::SqrtDomain
        })
    ));
    assert!(law.bounds(T).is_err());
    assert!(law.validate_ranges().is_err());
    let edit = Law::parse(["u", "v", "sqrt(A+u+v)"], UV, &PARAMS[..1]).unwrap();
    assert!(edit.derivatives([0., 0.]).is_ok());
    assert!(matches!(
        edit.surface(),
        Err(ValidationError::Invalid(
            Error::Expression {
                component: 2,
                reason: Reason::SqrtDomain,
                ..
            },
            _
        ))
    ));
    let cusp = Law::parse(["u", "v", "sqrt(u*u+v*v)"], [[-1., 1.]; 2], &[]).unwrap();
    assert!(cusp.surface().is_err());
}

#[test]
fn enforce_inclusive_bounds_and_names() {
    for d in [[0., 0.], [1., 0.], [f64::NAN, 1.], [0., f64::INFINITY]] {
        assert_eq!(Law::parse(["t"], [d], &[]).unwrap_err(), Error::Domain(0));
    }
    for name in [
        "", "sin", "cos", "ln", "exp", "sqrt", "u", "3A", "α", "x y", "A!",
    ] {
        let p = Parameter { name, ..PARAMS[0] };
        assert_eq!(
            Law::parse(["v"], UV, &[p]).unwrap_err(),
            Error::Parameter(0)
        );
    }
    assert!(Law::parse(["t"], T, &[PARAMS[0]; 2]).is_err());
    assert!(Law::parse(["u"], T, &[]).is_err());
    assert!(Law::parse(["1"], [], &[]).is_err());
    assert!(Law::parse(["t"; 4], T, &[]).is_err());
    let law = Law::parse(["u", "v"], UV, &[]).unwrap();
    assert_eq!(law.point([0., TAU]), Ok([0., TAU]));
    assert_eq!(law.point([0., TAU.next_up()]), Err(Error::Domain(1)));
    assert_eq!(law.point([0.0_f64.next_down(), 0.]), Err(Error::Domain(0)));
    assert_eq!(law.point([f64::NAN, 0.]), Err(Error::Domain(0)));
}

#[test]
fn limits_hold_at_and_beyond_each_boundary() {
    for (prefix, suffix) in [("(", ")"), ("sin(", ")"), ("-", "")] {
        let source = |n| format!("{}t{}", prefix.repeat(n), suffix.repeat(n));
        Law::parse([source(24).as_str()], T, &[]).unwrap();
        reject(&source(25), Reason::Limit);
    }
    let longest = format!("t{}", " ".repeat(1023));
    Law::parse([longest.as_str()], T, &[]).unwrap();
    reject(&(longest + " "), Reason::Limit);
    let nodes = format!("-t{}", "+t".repeat(63));
    Law::parse([nodes.as_str()], T, &[]).unwrap();
    reject(&format!("-{nodes}"), Reason::Limit);
    // 6 + 41*6 + 4 tokens with shallow nesting.
    let full = format!("-((t)){}+(t)", "+((t))".repeat(41));
    Law::parse([full.as_str()], T, &[]).unwrap();
    reject(&format!("-{full}"), Reason::Limit);
    let names: Vec<_> = (0..17).map(|i| format!("P{i}")).collect();
    let p: Vec<_> = names
        .iter()
        .map(|name| Parameter { name, ..PARAMS[0] })
        .collect();
    Law::parse(["P15"], T, &p[..16]).unwrap();
    assert_eq!(
        Law::parse(["P15"], T, &p).unwrap_err(),
        Error::TooManyParameters
    );
}

#[test]
fn no_masking_undefined_intermediates() {
    for expr in [
        "ln(0)",
        "0*ln(-1)",
        "exp(ln(t))",
        "exp(1000)",
        "exp(-1000)",
        "0*exp(999)",
    ] {
        let law = Law::parse([expr], T, &[]).unwrap();
        assert!(law.point([0.]).is_err(), "{expr}");
    }
}

#[test]
fn whole_domain_including_edits_and_endpoints() {
    let safe = Law::parse(["ln(t)"], [[0.01, 1.]], &[]).unwrap();
    safe.validate_ranges().unwrap();
    assert!(safe.bounds([[0., 0.2]]).is_err());
    assert!(safe.bounds([[0.5, 0.4]]).is_err());
    for s in [
        "ln(t)",
        "ln((t-0.5)*(t-0.5))",
        "ln(1-t)",
        "exp(1000*t)",
        "exp(-1000*t)",
    ] {
        let law = Law::parse([s], T, &[]).unwrap();
        assert!(
            matches!(law.validate_ranges(), Err(ValidationError::Invalid(..))),
            "{s}"
        );
    }
    let surface = |max| Law::parse(["ln(1-u-v)"], [[0., max]; 2], &[]).unwrap();
    surface(0.4).validate_ranges().unwrap();
    assert!(
        matches!(surface(0.5).validate_ranges(),Err(ValidationError::Invalid(_,v)) if v==vec![0.5,0.5])
    );
    let profile = |min| {
        Law::parse(
            ["100*t", "5*ln(t+a)"],
            T,
            &[Parameter {
                name: "a",
                value: 0.1,
                bounds: [min, 0.25],
            }],
        )
        .unwrap()
    };
    profile(0.01).validate_ranges().unwrap();
    let unsafe_edit = profile(0.);
    assert!(unsafe_edit.point([0.]).is_ok());
    assert!(
        matches!(unsafe_edit.validate_ranges(),Err(ValidationError::Invalid(_,v)) if v==vec![0.,0.])
    );
    // Dependency overestimation on [0,1] vanishes after bisection.
    Law::parse(["ln(t-t+0.6)"], T, &[])
        .unwrap()
        .validate_ranges()
        .unwrap();
    let very_tight = Law::parse(["ln(t-t+0.00000000000001)"], T, &[]).unwrap();
    assert!(matches!(
        very_tight.validate_ranges(),
        Err(ValidationError::Unresolved(..))
    ));
}

#[test]
fn monotone_endpoints_and_interiors() {
    let log = Law::parse(["ln(t)"], [[f64::from_bits(1), f64::MAX]], &[]).unwrap();
    let exp = Law::parse(["exp(t)"], [[-700., 700.]], &[]).unwrap();
    for (s, x, y) in [
        (&log, 2., std::f64::consts::LN_2),
        (&log, 0.5, -std::f64::consts::LN_2),
        (&exp, 1., std::f64::consts::E),
        (&exp, -1., 0.36787944117144233),
    ] {
        let [i] = s.bounds([[x, x]]).unwrap();
        assert!(i.lo <= y && i.hi >= y && i.hi - i.lo < 1e-12, "{i:?}");
    }
    for x in [
        f64::from_bits(1),
        f64::MIN_POSITIVE,
        1e-200,
        0.6,
        1.,
        1.1,
        1e300,
        f64::MAX,
    ] {
        let [i] = log.bounds([[x, x]]).unwrap();
        assert!(i.lo <= det::ln(x) && det::ln(x) <= i.hi, "{x} {i:?}");
    }
    for n in -60..60 {
        let a = f64::from(n) * 10.;
        let [i] = exp.bounds([[a, a + 10.]]).unwrap();
        for x in [a, a + 0.001, a + 5., a + 10.] {
            assert!(i.lo <= det::exp(x) && det::exp(x) <= i.hi, "{x} {i:?}");
        }
    }
}

#[test]
fn single_span_admission_is_conservative() {
    for (height, ok) in [
        ("u*u*u*v*v*v", true),
        ("u*u*u*u", false),
        ("-u*(v+v)*A", true),
        ("sin(u)", false),
        ("v*(v*v*v)", false),
    ] {
        let law = Law::parse(["u", "v", height], UV, &PARAMS).unwrap();
        assert_eq!(law.is_bicubic(), ok, "{height}");
    }
    let invalid = Law::parse(["u", "v", "ln(u)"], UV, &[]).unwrap();
    assert!(invalid.surface().is_err());
}

#[test]
fn curve_frames_include_orientation_and_detect_stationary_points() {
    let reverse = Law::parse(["1-t", "0"], T, &[]).unwrap();
    let line = reverse.frame(0.5).unwrap();
    assert_eq!(line.tangent, [-1., 0., 0.]);
    assert_eq!(line.curvature, 0.);
    let circle = Law::parse(["4*cos(t)", "4*sin(t)"], [UV[0]], &[]).unwrap();
    let helix = Law::parse(["3*cos(t)", "3*sin(t)", "4*t"], [UV[0]], &[]).unwrap();
    for t in [0., 0.1, 1., PI, TAU] {
        near(circle.frame(t).unwrap().curvature, 0.25);
        near(helix.frame(t).unwrap().curvature, 3. / 25.);
        near(helix.frame(t).unwrap().speed, 5.);
    }
    let cusp = Law::parse(["t*t", "t*t*t"], T, &[]).unwrap();
    assert_eq!(cusp.point([0.]), Ok([0.; 2]));
    assert!(matches!(cusp.frame(0.), Err(crate::law::Error::Singular)));
}

#[test]
fn airfoil_nose_gap_and_area() {
    let mut law = Law::parse(
        [
            "c*t*t",
            "c*h*5*t*(0.2969+t*(-0.126+t*t*(-0.3516+t*t*(0.2843-k*t*t))))",
        ],
        T,
        &[
            Parameter {
                name: "c",
                value: 100.,
                bounds: [10., 200.],
            },
            Parameter {
                name: "h",
                value: 0.12,
                bounds: [0.01, 0.24],
            },
            Parameter {
                name: "k",
                value: 0.1015,
                bounds: [0.1015, 0.1036],
            },
        ],
    )
    .unwrap();
    law.validate_ranges().unwrap();
    near(law.frame(0.).unwrap().curvature.recip(), 1.58669298);
    assert_eq!(law.frame(0.).unwrap().tangent, [0., 1., 0.]);
    assert!(law.set("c", 0.).is_err());
    assert!(law.set("h", -0.1).is_err());
    for (k, gap, area) in [(0.1015, 0.252, 822.10), (0.1036, 0., 817.06)] {
        law.set("k", k).unwrap();
        for scale in [1., 2.] {
            law.set("c", 100. * scale).unwrap();
            near(2. * law.point([1.]).unwrap()[1], scale * gap);
            // Integrate 2*y(t)*x'(t) independently of the polynomial antiderivative.
            let n = 4096;
            let sum: f64 = (0..=n)
                .map(|i| {
                    let [x, y] = law.derivatives([f64::from(i) / f64::from(n)]).unwrap();
                    let w = if i == 0 || i == n {
                        1.
                    } else if i % 2 == 0 {
                        2.
                    } else {
                        4.
                    };
                    2. * w * y.value * x.u
                })
                .sum();
            near(sum / (3. * f64::from(n)), scale * scale * area);
        }
    }
}

#[test]
fn seeded_runtime_torus_and_curve_match_independent_answers() {
    use crate::law::{Patch, Recipe};
    let source = [
        "(30+(10+A*cos(7*u+2*v+phase))*cos(v))*cos(u)",
        "(30+(10+A*cos(7*u+2*v+phase))*cos(v))*sin(u)",
        "(10+A*cos(7*u+2*v+phase))*sin(v)",
    ];
    let mut ring = Law::parse(source, UV, &PARAMS).unwrap();
    let mut spiral = Law::parse(
        ["A*exp(phase*t)*cos(t)", "A*exp(phase*t)*sin(t)"],
        T,
        &PARAMS,
    )
    .unwrap();
    ring.validate_ranges().unwrap();
    spiral.validate_ranges().unwrap();
    let mut seed = 0x5eed_2026_u32;
    let mut draw = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        f64::from(seed) / f64::from(u32::MAX)
    };
    for _ in 0..128 {
        let amplitude = 0.1 + 2.9 * draw();
        let phase = 2. * draw() - 1.;
        for (name, val) in [("A", amplitude), ("phase", phase)] {
            ring.set(name, val).unwrap();
            spiral.set(name, val).unwrap();
        }
        let t = draw();
        near(
            spiral.frame(t).unwrap().speed,
            amplitude * det::exp(phase * t) * det::sqrt(1. + phase * phase),
        );
        let [u, v] = [TAU * draw(), TAU * draw()];
        let compiled = Recipe::Torus {
            major: 30.,
            minor: 10.,
            amplitude,
            n: 7,
            m: 2,
            phase,
        }
        .chart(0)
        .unwrap();
        for (j, k) in ring
            .derivatives([u, v])
            .unwrap()
            .into_iter()
            .zip(compiled.derivatives(u, v).unwrap())
        {
            check_jet(j, [k.value, k.u, k.v, k.uu, k.uv, k.vv]);
        }
        let cell = [u, v].map(|x| [(x - 0.01).max(0.), (x + 0.01).min(TAU)]);
        for (range, x) in ring
            .bounds(cell)
            .unwrap()
            .into_iter()
            .zip(compiled.point(u, v).unwrap())
        {
            assert!(range.lo <= x && x <= range.hi);
        }
    }
}

#[test]
fn curve_bound_checks_the_stored_cubic_and_the_unsampled_interior() {
    let line = Law::parse(["3*t", "0", "0"], [[0., 1.]], &[]).unwrap();
    let mut net = [[[0., 0., 0.], [1., 0., 0.], [2., 0., 0.], [3., 0., 0.]]];
    assert!(line.curve_bound(&net).unwrap() < 1e-12);
    assert_eq!(line.curve_points(3).unwrap()[1], [1.5, 0., 0.]);
    assert!(line.curve_points(501).is_err());
    assert!(line.curve_bound(&[]).is_err());
    let bump = Law::parse(["3*t", "exp(-1000*(t-0.5)*(t-0.5))", "0"], [[0., 1.]], &[]).unwrap();
    // The endpoints and both quarter points essentially lie on the line.
    // A real proof must still see the 1 mm departure at the centre.
    assert!(!matches!(bump.curve_bound(&net), Ok(error) if error < 1.));
    net[0][1][2] = 9.;
    assert!(line.curve_bound(&net).unwrap() >= 4.);
    net[0][1][2] = f64::NAN;
    assert!(line.curve_bound(&net).is_err());
}

#[test]
fn curve_fit_checks_edit_ranges_and_requires_smooth_endpoints() {
    let p = [Parameter {
        name: "a",
        value: 2.,
        bounds: [0., 3.],
    }];
    let bad = Law::parse(["t", "0", "ln(a+t)"], [[0., 1.]], &p).unwrap();
    assert!(bad.validate_curve().is_err());
    let singular = Law::parse(["t", "sqrt(t)", "0"], [[0., 1.]], &[]).unwrap();
    assert!(singular.validate_curve().is_err());
    assert_eq!(singular.point([0.]).unwrap(), [0.; 3]);
}
