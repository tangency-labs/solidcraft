//! Process looks: every ISO 4063 number of a family gets its look, transfer letters on MIG / MAG,
//! hybrids, processes with no look, the scale with the weld size, a weld's own texture switched
//! off and saved.

use super::*;

#[test]
fn every_number_of_a_family_gets_the_family_s_look() {
    let families: [(Family, &[&str]); 24] = [
        (Family::MigMag, &["13", "131", "133", "135", "138"]),
        (Family::FluxCored, &["114", "132", "136"]),
        (Family::Stick, &["11", "111", "112"]),
        (Family::Tig, &["14", "141", "142", "143", "145", "146", "147"]),
        (Family::Plasma, &["15", "151", "152", "153", "154", "155"]),
        (Family::SubmergedArc, &["12", "121", "122", "124", "125", "126"]),
        (Family::Electroslag, &["72", "721", "722", "73"]),
        (Family::Gas, &["3", "31", "311", "312", "313"]),
        (Family::Laser, &["52", "521", "522", "523"]),
        (Family::ElectronBeam, &["51", "511", "512", "513"]),
        (Family::Friction, &["42", "421", "422", "423", "424", "425", "426", "43", "431", "432", "433", "434", "435"]),
        (Family::Ultrasonic, &["41", "411", "412", "413", "414"]),
        (Family::Explosion, &["441"]),
        (Family::Diffusion, &["45", "451"]),
        (Family::MagneticPulse, &["442"]),
        (Family::ColdPressure, &["48", "481"]),
        (Family::UpsetButt, &["24", "241", "242", "741"]),
        (Family::ResistanceButt, &["25"]),
        (Family::GasPressure, &["47"]),
        (Family::MagneticArcButt, &["185"]),
        (Family::HfSeam, &["27", "742", "743"]),
        (Family::Thermite, &["71"]),
        (Family::ResistanceSeam, &["22", "221", "222", "223", "224", "225", "226"]),
        (Family::Stud, &["78", "783", "784", "785", "786", "787"]),
    ];
    for (family, numbers) in families {
        for n in numbers {
            assert_eq!(Family::of(n), Some(family), "{n}");
            assert_eq!(process_look(n), Some(family.look()), "{n}");
        }
    }
    // the decided numbers, as render-process-looks.py draws them
    let mig = Family::MigMag.look().ripple.unwrap();
    assert_eq!((mig.pitch, mig.amp, mig.curve, mig.weave), (2.4, 0.22, 1.6, Weave::Crescent));
    assert_eq!(Family::FluxCored.look().colour, Colour::Slag(0.55));
    assert_eq!(Family::Tig.look().cup.map(|c| (c.rock, c.sway, c.radius)), Some((1.6, 0.28, 0.42)));
    assert_eq!(Family::Friction.look().ripple.map(|r| r.weave), Some(Weave::Arc));
    assert_eq!(Family::Ultrasonic.look().pyramid, Some(2.0));
}

#[test]
fn processes_without_a_look_are_plain() {
    // resistance spots and projections keep their types' own looks, hot pressure is plain, plastics are out
    for p in ["21", "23", "49", "491", "492", "493", "61", "999", "4", "1"] {
        assert_eq!(process_look(p), None, "{p}");
    }
}

#[test]
fn a_transfer_letter_on_mig_mag_sets_its_mode_s_look() {
    for (letter, mode) in [("B", Transfer::B), ("D", Transfer::D), ("G", Transfer::G), ("S", Transfer::S), ("P", Transfer::P)] {
        assert_eq!(process_look(&format!("135-{letter}")), Some(mode.look()), "{letter}");
    }
    assert_eq!(process_look("131-P").unwrap().ripple.unwrap().pitch, 0.7);
    // other letters keep the number's look; other families keep theirs
    assert_eq!(process_look("135-X"), Some(Family::MigMag.look()));
    assert_eq!(process_look("136-P"), Some(Family::FluxCored.look()));
    assert_eq!(process_look("141-D"), Some(Family::Tig.look()));
}

#[test]
fn a_hybrid_takes_its_first_process_s_look() {
    assert_eq!(process_look("522+15"), Some(Family::Laser.look()));
    assert_eq!(process_look("15+522"), Some(Family::Plasma.look()));
    assert_eq!(process_look("21+135"), None);
}

#[test]
fn a_look_grows_with_the_weld() {
    assert_eq!(texture_scale(REFERENCE_FACE_MM), 1.0);
    assert_eq!(texture_scale(6.0), 0.5);
    // past the largest single pass the ripples grow on, slower than the face
    let (single, twice) = (texture_scale(SINGLE_PASS_FACE_MM), texture_scale(2.0 * SINGLE_PASS_FACE_MM));
    assert!(single < twice && twice < 2.0 * single, "{single} {twice}");
    let k = 2.0;
    let big = Family::MigMag.look().scaled(k);
    let r = big.ripple.unwrap();
    assert_eq!((r.pitch, r.amp, r.curve, big.gloss), (4.8, 0.44, 3.2, 0.35));
    // the shoulder's arcs bow by a fraction of the bead: only pitch and relief grow
    let arc = Family::Friction.look().scaled(k).ripple.unwrap();
    assert_eq!((arc.pitch, arc.amp, arc.curve), (2.0, 0.3, 1.0));
    // the walked cup moves on and rises with the weld; where it pauses is a share of the face
    let cup = Family::Tig.look().scaled(k).cup.unwrap();
    assert_eq!((cup.rock, cup.amp, cup.sway, cup.radius), (3.2, 0.44, 0.28, 0.42));
    let grain = Family::Thermite.look().scaled(k).grain.unwrap();
    assert_eq!((grain.cell, grain.relief, grain.pits), (2.4, 2.4, 1.7));
}

#[test]
fn a_weld_s_texture_can_be_switched_off_and_is_saved_only_when_off() {
    let mut weld = WeldSettings { process: Some("135".into()), ..Default::default() };
    assert_eq!(look_of(&weld), Some(Family::MigMag.look()));
    assert!(serde_json::to_value(&weld).unwrap().get("plain_texture").is_none(), "on is not saved");
    weld.plain_texture = true;
    assert_eq!(look_of(&weld), None);
    weld.validate().unwrap();
    let back: WeldSettings = serde_json::from_value(serde_json::to_value(&weld).unwrap()).unwrap();
    assert_eq!(back, weld);
    assert_eq!(look_of(&WeldSettings::default()), None, "no process, no look");
}

#[test]
fn every_look_gives_the_shader_its_numbers_scaled_to_the_bead() {
    let numbers = |process: &str, face: f64, own: Option<[u8; 3]>| process_look(process).unwrap().shader_numbers(face, None, own);
    // MIG / MAG: coarse ripples, 2.4 mm apart on a 12 mm face and half that on 6
    let (small, large) = (numbers("135", 6.0, None), numbers("135", 12.0, None));
    assert_eq!((small[0], small[1], small[11]), (1.0, 1.2, 3.0));
    assert_eq!((large[0], large[1], large[11]), (1.0, 2.4, 6.0));
    // each pattern has a kind of its own
    let kinds = ["135", "42", "141", "41", "743", "441", "52", "45", "78", "22"].map(|p| numbers(p, 12.0, None)[0]);
    assert_eq!(kinds, [1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 2.0]);
    // an electron beam's bands, from the middle to the toe
    let beam = numbers("51", 12.0, None);
    assert_eq!((beam[1], beam[7]), (0x68_98_d0 as f32, 0x6c_8c_b4 as f32));
    assert_eq!(beam[6], 0xcb_a9_6d as f32, "the straw lies inside the toe");
    // on a colour of the user's own the bands tint that colour, dark or light
    for own in [[200, 30, 30], [32, 34, 38], [240, 242, 245], [245, 203, 45]] {
        let tinted = numbers("51", 12.0, Some(own));
        let [r, g, b] = own.map(u32::from);
        assert_eq!((tinted[0], tinted[1]), (7.0, (r << 16 | g << 8 | b) as f32), "the middle is the colour chosen");
        assert!(tinted[1..8] != beam[1..8] && tinted[1] != tinted[6], "{own:?}: {tinted:?}");
    }
    // a bead wider than one pass lays shows passes side by side, each with the look of a bead as
    // wide as it: 50 mm is five of 10
    let (wide, pass) = (numbers("135", 50.0, None), numbers("135", 10.0, None));
    assert_eq!((wide[7], wide[11], pass[7]), (5.0, 25.0, 1.0));
    assert_eq!(wide[..7], pass[..7]);
    assert_eq!([12.0, 16.0, 17.0, 20.0, 33.0].map(runs_across), [1.0, 1.0, 2.0, 2.0, 3.0]);
    // a process that lays none has one texture across the whole face
    assert_eq!((numbers("42", 50.0, None)[7], numbers("41", 50.0, None)[7]), (0.0, 0.0));
    // no two butt processes look alike
    let butts = ["185", "24", "25", "47", "45", "71", "42", "135"].map(|p| numbers(p, 12.0, None));
    assert!((0..butts.len()).all(|i| !butts[..i].contains(&butts[i])));
}

#[test]
fn a_bead_takes_its_own_colour_before_the_process_s_tint_and_saves_it() {
    let mut weld = WeldSettings { process: Some("135".into()), ..Default::default() };
    assert_eq!(bead_colour(&weld, None), BLUE);
    assert_eq!(bead_colour(&weld, Some([245, 203, 45])), [245, 203, 45], "the standard colour of the settings");
    assert!(serde_json::to_value(&weld).unwrap().get("bead_colour").is_none(), "weld blue is not saved");
    weld.process = Some("136".into());
    assert!(bead_colour(&weld, None) != BLUE, "slag tints a flux-cored bead");
    weld.bead_colour = Some([200, 30, 30]);
    assert_eq!(bead_colour(&weld, Some([245, 203, 45])), [200, 30, 30], "its own before the standard one");
    let back: WeldSettings = serde_json::from_value(serde_json::to_value(&weld).unwrap()).unwrap();
    assert_eq!(back, weld);
}

/// A tack has puddles of its own: one with a crater where it is short, then two, then more the
/// longer it is; each process its own rings, and the process's slag tint kept.
#[test]
fn a_tack_shows_more_puddles_the_longer_it_is() {
    let puddles = |length: f64| tack_look("135").unwrap().shader_numbers(6.0, Some(length), None);
    assert_eq!([5.0, 7.0, 10.0, 15.0, 20.0, 30.0].map(|l| puddles(l)[7]), [1.0, 1.0, 2.0, 3.0, 4.0, 7.0]);
    assert_eq!((puddles(15.0)[0], puddles(15.0)[4], puddles(15.0)[11]), (10.0, 15.0, 3.0));
    // the same tack twice as large has as many
    assert_eq!(tack_puddles(30.0, 12.0, 0.7), tack_puddles(15.0, 6.0, 0.7));
    assert_eq!((tack_puddles(1e9, 1.0, 0.7), tack_puddles(f64::NAN, 1.0, 0.7), tack_puddles(5.0, 0.0, 0.7)), (24.0, 1.0, 1.0));
    // TIG's lie closer together than MIG's, and a short one is a single puddle all the same
    let count = |process: &str, length: f64| tack_look(process).unwrap().shader_numbers(6.0, Some(length), None)[7];
    assert_eq!((count("141", 6.0), count("141", 15.0), count("131", 15.0)), (1.0, 4.0, 3.0));
    // MAG's are round, TIG's teardrops, MIG's ripples lean to the front
    let form = |process: &str| tack_look(process).unwrap().shader_numbers(6.0, Some(10.0), None)[0];
    assert_eq!(["135", "141", "131"].map(form), [10.0, 11.0, 12.0]);
    let looks = ["111", "131", "135", "136", "141", "15", "121", "311"].map(|p| tack_look(p).unwrap());
    assert!((0..looks.len()).all(|i| looks[i].puddles.is_some() && !looks[..i].contains(&looks[i])));
    assert_eq!(tack_look("136").unwrap().colour, Colour::Slag(0.55));
    assert_eq!((tack_look("52"), tack_look("999")), (process_look("52"), None));
    let tack = WeldSettings { weld_type: "tack".into(), process: Some("141".into()), ..Default::default() };
    assert_eq!(look_of(&tack), tack_look("141"));
}
