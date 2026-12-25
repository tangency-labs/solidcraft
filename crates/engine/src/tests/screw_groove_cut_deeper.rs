//! A screwed groove cut deeper by a disc screwed along its roof or floor with the groove's own
//! pitch and width (#39614): the disc's wall runs along the groove's own edge. 0.71.0 cut these
//! right. After #37196 the first came back uncut with no message, and the others were refused, one
//! of them for a day. Two more came back uncut in 0.71.0 as well.

use super::*;

enum Wall {
    Roof,
    Floor,
}

struct Groove {
    /// What the ring's sector spans, in degrees.
    angle: f64,
    /// The ring's inner and outer radius and half its height.
    ring: [f64; 3],
    /// The groove's middle radius, and half its width and height.
    groove: [f64; 3],
    pitch: f64,
    turns: f64,
    /// The height the groove starts at, and the direction it starts in.
    start: f64,
    dir: [f64; 2],
    /// The wall the disc goes along.
    wall: Wall,
    /// How much wider than the groove, to a side, and how much past its wall the disc is. A hair:
    /// it changes no volume by as much as is asked of it.
    over: f64,
}

/// The ring's sector less the groove, whose every section by a plane through the axis is the same
/// rectangle, less the half disc past the wall, which rises by the pitch times the sector's share
/// of a turn: `pi / 2 * half width^2 * pitch * angle / 360`.
#[track_caller]
fn cuts_deeper(g: &Groove) {
    if let Err(e) = cut_deeper(g) {
        panic!("{e}");
    }
}

/// [`cuts_deeper`], or the refusal of the disc's cut. Run as the app runs a design, by its own
/// "Certify Geometry", which is off: a test that does not ask for this always certifies.
#[track_caller]
fn cut_deeper(g: &Groove) -> Result<()> {
    solidcraft_kernel::rigor::following_designs(|| cut_deeper_here(g))
}

/// [`cut_deeper`] with the rigor this thread has: certified where nothing asks otherwise.
#[track_caller]
fn cut_deeper_here(g: &Groove) -> Result<()> {
    let ([inner, outer, half], [mid, width, height]) = (g.ring, g.groove);
    let angle = g.angle.to_radians();
    let grooved = angle * ((outer * outer - inner * inner) * half - 4.0 * mid * width * height);
    let [_, got] = volumes(g, g.angle / 2.0, |got| assert!(rel(got, grooved) < 1e-6, "the groove: {got} against {grooved}"))?;
    let want = grooved - width * width * g.pitch * angle / 4.0;
    assert!(rel(got, want) < 1e-6, "{got} against {want}, {grooved} before the cut");
    Ok(())
}

/// The volume with the groove cut, which `grooved` is given before the disc is, and with both, of
/// a sector turned by `turned` degrees from where the revolve leaves it.
#[track_caller]
fn volumes(g: &Groove, turned: f64, grooved: impl Fn(f64)) -> Result<[f64; 2]> {
    let [inner, outer, half] = g.ring;
    let [mid, width, height] = g.groove;
    let [x, y] = g.dir;
    let mut s = Session::default();
    let coil = |s: &mut Session, sketch: &str, body: &str| -> Result<()> {
        run(s, "sketch.finish", json!({}));
        run(s, "solid.coil", json!({"sketch": sketch, "base": [0, 0, 0], "axis": "z", "pitch": g.pitch, "turns": g.turns, "body_name": body}));
        let cut = json!({"target": "A", "tools": [body], "operation": "cut"});
        s.execute("solid.combine", &cut).map(drop)
    };
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "R"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [inner, -half], "p1": [outer, half]}));
    run(&mut s, "sketch.finish", json!({}));
    let axis = json!({"origin": [0, 0, 0], "dir": [0, 0, 1]});
    run(&mut s, "solid.revolve", json!({"sketch": "R", "axis": axis, "angle": g.angle, "operation": "new", "body_name": "A"}));
    run(&mut s, "solid.move", json!({"bodies": ["A"], "axis": [0, 0, 1], "angle": format!("{turned} deg")}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, g.start], "x_dir": [x, y, 0], "y_dir": [0, 0, 1]}, "name": "Gs"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [mid - width, -height], "p1": [mid + width, height]}));
    coil(&mut s, "Gs", "G")?;
    let before = volume(&mut s);
    grooved(before);
    let along = g.start + g.over + if matches!(g.wall, Wall::Roof) { height } else { -height };
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, along], "x_dir": [x, y, 0], "y_dir": [-y, x, 0]}, "name": "Ds"}));
    run(&mut s, "sketch.circle.center", json!({"center": [mid, 0], "radius": width + g.over}));
    coil(&mut s, "Ds", "B")?;
    Ok([before, volume(&mut s)])
}

/// The one that came back uncut and is cut right now.
#[test]
fn a_disc_along_a_groove_s_roof_never_leaves_it_uncut() {
    cuts_deeper(&Groove {
        angle: 60.0,
        ring: [2.627256331036781, 7.691342293051532, 3.5616657775709664],
        groove: [4.69, 1.2652446634292605, 0.4622739178567368],
        pitch: 2.539,
        turns: 0.595,
        start: -0.8896038600744508,
        dir: [-0.5896932880676813, -0.807627281614438],
        wall: Wall::Roof,
        over: 0.0,
    });
}

/// Two whose cut misses the disc's whole wall, in 0.71.0 too: cut right, or refused with a message
/// that names the place (the tool left in, or a piece kept on the wrong side), but never handed
/// back uncut.
#[test]
fn a_disc_along_a_groove_s_roof_that_is_missed_is_refused() {
    for g in [
        Groove {
            angle: 60.0,
            ring: [3.920957105769112, 9.245574111376197, 2.5288246516562403],
            groove: [5.734, 1.0992125068226732, 0.6383148080947287],
            pitch: 4.424,
            turns: 0.807,
            start: -2.1085157454241514,
            dir: [-0.9892188238664095, -0.14644493336526737],
            wall: Wall::Roof,
            over: 0.0,
        },
        Groove {
            angle: 90.0,
            ring: [4.782142459527643, 11.756930996493852, 1.4482938650409585],
            groove: [8.404, 1.4226071123056183, 0.425907802163062],
            pitch: 1.893,
            turns: 0.707,
            start: -0.7254446878115164,
            dir: [-0.742688663414661, -0.6696368786404647],
            wall: Wall::Roof,
            over: 1e-7,
        },
    ] {
        if let Err(e) = cut_deeper(&g) {
            let e = e.to_string();
            assert!(["inside the tool", "on the wrong side of the other"].iter().any(|why| e.contains(why)), "{e}");
        }
    }
}

/// A disc that goes round more than once, and so through the sector twice: one of the two passes
/// was left in with no message, as the other took enough off. Cut right, or refused. What it takes
/// off is summed over plane sections through the axis, to a fiftieth.
#[test]
fn a_disc_that_passes_a_sector_twice_never_leaves_one_pass_uncut() {
    for (g, want) in [
        (
            Groove {
                angle: 120.0,
                ring: [6.220000000000001, 10.1, 4.197606],
                groove: [8.16, 0.94, 0.59],
                pitch: 1.548,
                turns: 1.369,
                start: -1.059606,
                dir: [-0.4000291372372651, 0.9165024219068978],
                wall: Wall::Roof,
                over: 0.0,
            },
            1.11224,
        ),
        (
            Groove {
                angle: 120.0,
                ring: [6.069999999999999, 10.629999999999999, 5.32843],
                groove: [8.35, 1.28, 0.51],
                pitch: 2.508,
                turns: 1.045,
                start: -1.31043,
                dir: [-0.9900236577165576, 0.1409012319375822],
                wall: Wall::Roof,
                over: 0.0,
            },
            2.29581,
        ),
    ] {
        if let Ok([before, after]) = solidcraft_kernel::rigor::following_designs(|| volumes(&g, -g.angle / 2.0, |_| {})) {
            assert!(rel(before - after, want) < 0.02, "{} taken off, {want} is right", before - after);
        }
    }
}

/// One such disc whose cut comes out right, though a point of its long, slightly sloping wall is
/// placed inside the result it bounds: that alone is no reason to refuse it.
#[test]
fn a_disc_that_goes_round_more_than_once_and_is_cut_right_is_not_refused() {
    let g = Groove {
        angle: 90.0,
        ring: [4.75, 9.67, 2.4420195],
        groove: [7.21, 1.46, 0.38],
        pitch: 0.681,
        turns: 1.119,
        start: -0.3810195,
        dir: [-0.9309283931169359, 0.36520176189158754],
        wall: Wall::Roof,
        over: 0.0,
    };
    let made = solidcraft_kernel::rigor::following_designs(|| volumes(&g, -g.angle / 2.0, |_| {}));
    let [before, after] = made.unwrap();
    assert!(rel(before - after, 0.57005) < 1e-3, "{} taken off", before - after);
}

/// Through a quarter turn or less.
#[test]
fn a_disc_along_a_groove_s_roof_or_floor_cuts_it_deeper() {
    for g in [
        Groove {
            angle: 90.0,
            ring: [9.146455532823145, 14.380764746743957, 1.553792999084862],
            groove: [11.551, 0.5160946625853462, 0.3593800105433351],
            pitch: 1.312,
            turns: 0.722,
            start: -0.6274555805936812,
            dir: [-0.9906711502966927, -0.13627425277662567],
            wall: Wall::Roof,
            over: 0.0,
        },
        Groove {
            angle: 90.0,
            ring: [10.591240954334083, 16.5790789464683, 2.2830604274961965],
            groove: [12.844, 1.2626466301637067, 0.4485045115524844],
            pitch: 3.006,
            turns: 0.769,
            start: -1.3602455984309154,
            dir: [-0.9558118188656035, -0.2939791947006229],
            wall: Wall::Roof,
            over: 0.0,
        },
        Groove {
            angle: 90.0,
            ring: [9.599023377809683, 15.04598246512888, 2.868233085510063],
            groove: [12.455, 0.6747512865504369, 0.3748286113984148],
            pitch: 2.09,
            turns: 0.581,
            start: -0.4900349850968207,
            dir: [0.09744498077311348, -0.995240913408471],
            wall: Wall::Roof,
            over: 0.0,
        },
        Groove {
            angle: 71.19952963492958,
            ring: [6.186603549047009, 13.286923421238932, 3.8367707431023916],
            groove: [9.782, 1.351759502260244, 0.3288110734336325],
            pitch: 0.789,
            turns: 0.704,
            start: -0.30805553789495893,
            dir: [-0.7722643128441107, -0.6353013703018541],
            wall: Wall::Floor,
            over: 0.0,
        },
    ] {
        cuts_deeper(&g);
    }
}

const ALONG_A_FLOOR: Groove = Groove {
    angle: 120.0,
    ring: [1.167145923287292, 6.178032224456716, 2.7583956519807833],
    groove: [4.154, 0.7688663432731241, 0.23594391191160768],
    pitch: 0.838,
    turns: 0.929,
    start: -0.478875046400764,
    dir: [-0.9009106161833479, 0.43400467929290854],
    wall: Wall::Floor,
    over: 0.0,
};

/// Through a third of a turn, each on its own: these take the longest.
#[test]
fn a_disc_along_a_steep_groove_s_roof_through_a_third_of_a_turn_cuts_it_deeper() {
    cuts_deeper(&Groove {
        angle: 120.0,
        ring: [10.595257025060842, 14.099813906416856, 3.6595267622564025],
        groove: [12.622, 0.8093327238417739, 0.6139919659159616],
        pitch: 3.617,
        turns: 0.577,
        start: -1.2510690857525075,
        dir: [-0.5666780963777297, -0.8239392787613129],
        wall: Wall::Roof,
        over: 0.0,
    });
}

#[test]
fn a_disc_along_a_wide_groove_s_roof_through_a_third_of_a_turn_cuts_it_deeper() {
    cuts_deeper(&Groove {
        angle: 120.0,
        ring: [8.983745761360284, 14.491403316632631, 4.394552997930393],
        groove: [11.312, 1.0713324175814831, 0.6007783425312945],
        pitch: 1.666,
        turns: 0.646,
        start: -0.578969769255524,
        dir: [-0.5751125306276165, -0.818074310264721],
        wall: Wall::Roof,
        over: 0.0,
    });
}

#[test]
fn a_disc_along_a_groove_s_floor_through_a_third_of_a_turn_cuts_it_deeper() {
    cuts_deeper(&ALONG_A_FLOOR);
}

/// The same with "Certify Geometry" on, where the curves the two bodies meet in do not close: cut
/// right, or refused with a message, as before #39614 (0.72.0), but never a wrong body.
#[test]
fn a_disc_along_a_groove_s_floor_is_cut_right_or_refused_where_the_design_certifies() {
    if let Err(e) = cut_deeper_here(&ALONG_A_FLOOR) {
        assert!(e.to_string().contains("the intersection loop is left open"), "{e}");
    }
}

#[test]
fn a_disc_along_a_groove_s_roof_through_a_third_of_a_turn_cuts_it_deeper() {
    cuts_deeper(&Groove {
        angle: 120.0,
        ring: [6.635621578072255, 11.055660694627282, 3.8640887835042097],
        groove: [9.609, 0.7383778267884797, 0.3667574391164675],
        pitch: 1.406,
        turns: 0.857,
        start: -0.6051527913916271,
        dir: [-0.9059139591836906, -0.42346180294818864],
        wall: Wall::Roof,
        over: 0.0,
    });
}
