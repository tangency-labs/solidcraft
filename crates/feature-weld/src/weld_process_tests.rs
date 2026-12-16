//! Process looks: every ISO 4063 number of a family gets its look, transfer letters on MIG / MAG,
//! hybrids, processes with no look, the scale with the weld size, a weld's own texture switched
//! off and saved.

use super::*;

#[test]
fn every_number_of_a_family_gets_the_family_s_look() {
    let families: [(Family, &[&str]); 19] = [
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
        (Family::UpsetButt, &["185", "24", "241", "242", "25", "47", "741"]),
        (Family::HfSeam, &["27", "742", "743"]),
        (Family::Thermite, &["71"]),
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
    assert_eq!(Family::Ultrasonic.look().pyramid, Some(1.2));
}

#[test]
fn processes_without_a_look_are_plain() {
    // resistance welds keep their types' own looks, hot pressure is plain, plastics are out
    for p in ["21", "22", "23", "49", "491", "492", "493", "61", "999", "4", "1"] {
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
    let k = texture_scale(24.0);
    assert_eq!(k, 2.0);
    let big = Family::MigMag.look().scaled(k);
    let r = big.ripple.unwrap();
    assert_eq!((r.pitch, r.amp, r.curve, big.gloss), (4.8, 0.44, 3.2, 0.35));
    // the shoulder's arcs bow by a fraction of the bead: only pitch and relief grow
    let arc = Family::Friction.look().scaled(k).ripple.unwrap();
    assert_eq!((arc.pitch, arc.amp, arc.curve), (2.0, 0.3, 1.0));
    // the walked cup moves on and rises with the weld; where it pauses is a share of the face
    let cup = Family::Tig.look().scaled(k).cup.unwrap();
    assert_eq!((cup.rock, cup.amp, cup.sway, cup.radius), (3.2, 0.44, 0.28, 0.42));
    let grain = Family::Thermite.look().scaled(k);
    assert_eq!((grain.noise, grain.colour), (0.18, Colour::Blue));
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
