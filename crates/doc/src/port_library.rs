//! Common connectors and terminals a port can start from (`port.create {catalog}`): what kind
//! each is, its pins and pitch, and nominal sizes and ratings to route and mate by. The numbers
//! are starting values that every port can override, not a datasheet: a family's rating depends
//! on its wire, plating and number of loaded pins.

use crate::ports::PortKind;

/// A connector or terminal of the library.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Connector {
    /// What [`crate::ports::Port::catalog_id`] keeps.
    pub id: &'static str,
    /// Its trade name, the same in every language.
    pub name: &'static str,
    pub kind: PortKind,
    /// How far into it its mate seats, in mm, from its mouth ([`crate::ports::Port::depth_mm`]).
    /// The half that goes in has none: its nose is where a port on it sits.
    pub depth_mm: Option<f64>,
    /// How far a cable runs straight out of it before it can bend, in mm.
    pub stub_length_mm: f64,
    /// `None`: the family comes in several.
    pub pin_count: Option<u32>,
    pub pin_pitch_mm: Option<f64>,
    pub plating: &'static str,
    /// What it mates in.
    pub mate_group: &'static str,
    /// Per contact.
    pub current_rating_a: Option<f64>,
    pub voltage_rating_v: Option<f64>,
    /// The thickest wire a contact takes (a round cable, for a molded plug), in mm.
    pub max_wire_od_mm: f64,
}

impl Connector {
    const fn new(id: &'static str, name: &'static str, kind: PortKind, mate_group: &'static str, plating: &'static str) -> Connector {
        Connector {
            id,
            name,
            kind,
            depth_mm: None,
            stub_length_mm: 0.0,
            pin_count: None,
            pin_pitch_mm: None,
            plating,
            mate_group,
            current_rating_a: None,
            voltage_rating_v: None,
            max_wire_od_mm: 0.0,
        }
    }

    /// The cable's straight run and its thickest wire, in mm.
    const fn cable(self, stub_length_mm: f64, max_wire_od_mm: f64) -> Connector {
        Connector { stub_length_mm, max_wire_od_mm, ..self }
    }

    const fn seats(self, depth_mm: f64) -> Connector {
        Connector { depth_mm: Some(depth_mm), ..self }
    }

    const fn pins(self, count: u32) -> Connector {
        Connector { pin_count: Some(count), ..self }
    }

    const fn pitch(self, mm: f64) -> Connector {
        Connector { pin_pitch_mm: Some(mm), ..self }
    }

    const fn rated(self, amps: f64, volts: f64) -> Connector {
        Connector { current_rating_a: Some(amps), voltage_rating_v: Some(volts), ..self }
    }
}

/// The connector with id `id`, if the library has it.
pub fn connector(id: &str) -> Option<&'static Connector> {
    CONNECTORS.iter().find(|c| c.id == id)
}

use PortKind::{Lug, Pad, Pin, Plug, Socket};

/// Every connector of the library, sorted by id.
pub const CONNECTORS: &[Connector] = &[
    Connector::new("amass_xt30", "Amass XT30", Plug, "xt30", "gold").cable(10.0, 3.5).pins(2).pitch(5.0).rated(15.0, 500.0),
    Connector::new("amass_xt30_rcpt", "Amass XT30, socket half", Socket, "xt30", "gold")
        .cable(10.0, 3.5)
        .seats(6.5)
        .pins(2)
        .pitch(5.0)
        .rated(15.0, 500.0),
    Connector::new("amass_xt60", "Amass XT60", Plug, "xt60", "gold").cable(12.0, 6.0).pins(2).pitch(7.2).rated(30.0, 500.0),
    Connector::new("amass_xt60_rcpt", "Amass XT60, socket half", Socket, "xt60", "gold")
        .cable(12.0, 6.0)
        .seats(8.0)
        .pins(2)
        .pitch(7.2)
        .rated(30.0, 500.0),
    Connector::new("amass_xt90", "Amass XT90", Plug, "xt90", "gold").cable(14.0, 7.4).pins(2).pitch(10.9).rated(45.0, 500.0),
    Connector::new("amass_xt90_rcpt", "Amass XT90, socket half", Socket, "xt90", "gold")
        .cable(14.0, 7.4)
        .seats(10.0)
        .pins(2)
        .pitch(10.9)
        .rated(45.0, 500.0),
    // The two halves of a genderless connector are one part: one is saved as the socket.
    Connector::new("anderson_powerpole", "Anderson Powerpole 45", Plug, "powerpole", "silver").cable(12.0, 4.5).pins(2).pitch(7.9).rated(45.0, 600.0),
    Connector::new("anderson_powerpole_rcpt", "Anderson Powerpole 45, other half", Socket, "powerpole", "silver")
        .cable(12.0, 4.5)
        .seats(8.0)
        .pins(2)
        .pitch(7.9)
        .rated(45.0, 600.0),
    Connector::new("anderson_sb50", "Anderson SB50", Plug, "sb50", "silver").cable(16.0, 8.6).pins(2).rated(50.0, 600.0),
    Connector::new("anderson_sb50_rcpt", "Anderson SB50, other half", Socket, "sb50", "silver")
        .cable(16.0, 8.6)
        .seats(12.0)
        .pins(2)
        .rated(50.0, 600.0),
    Connector::new("barrel_5525", "DC barrel plug 5.5 x 2.5 mm", Plug, "barrel_5525", "nickel").cable(10.0, 4.2).pins(2).rated(5.0, 24.0),
    Connector::new("barrel_5525_rcpt", "DC barrel jack 5.5 x 2.5 mm", Socket, "barrel_5525", "nickel")
        .cable(10.0, 4.2)
        .seats(9.5)
        .pins(2)
        .rated(5.0, 24.0),
    Connector::new("bullet_4mm", "4 mm bullet", Plug, "bullet_4mm", "gold").cable(12.0, 5.8).pins(1).rated(60.0, 500.0),
    Connector::new("bullet_4mm_rcpt", "4 mm bullet, socket half", Socket, "bullet_4mm", "gold")
        .cable(12.0, 5.8)
        .seats(12.0)
        .pins(1)
        .rated(60.0, 500.0),
    Connector::new("deutsch_dt_plug", "Deutsch DT plug", Plug, "deutsch_dt", "nickel").cable(20.0, 3.68).rated(13.0, 250.0),
    Connector::new("deutsch_dt_rcpt", "Deutsch DT receptacle", Socket, "deutsch_dt", "nickel").cable(20.0, 3.68).seats(18.0).rated(13.0, 250.0),
    Connector::new("din46228_ferrule", "DIN 46228 ferrule", Pin, "screw_terminal", "tin").cable(8.0, 5.0).pins(1),
    Connector::new("displayport", "DisplayPort", Plug, "displayport", "gold").cable(18.0, 7.5).pins(20),
    Connector::new("displayport_rcpt", "DisplayPort receptacle", Socket, "displayport", "gold").cable(18.0, 7.5).seats(11.0).pins(20),
    Connector::new("fakra_z", "FAKRA code Z", Plug, "fakra", "gold").cable(14.0, 4.5).pins(1),
    Connector::new("fakra_z_rcpt", "FAKRA code Z receptacle", Socket, "fakra", "gold").cable(14.0, 4.5).seats(10.0).pins(1),
    Connector::new("flying_lead_grommet", "Flying lead through a grommet", Pin, "flying_lead", "tin").cable(10.0, 9.0),
    Connector::new("hdmi", "HDMI type A", Plug, "hdmi", "gold").cable(18.0, 7.5).pins(19),
    Connector::new("hdmi_rcpt", "HDMI type A receptacle", Socket, "hdmi", "gold").cable(18.0, 7.5).seats(11.0).pins(19),
    Connector::new("jst_eh", "JST EH", Plug, "jst_eh", "tin").cable(7.0, 1.9).pitch(2.5).rated(3.0, 250.0),
    Connector::new("jst_eh_hdr", "JST EH header", Socket, "jst_eh", "tin").cable(7.0, 1.9).seats(6.0).pitch(2.5).rated(3.0, 250.0),
    Connector::new("jst_gh", "JST GH", Plug, "jst_gh", "tin").cable(6.0, 1.05).pitch(1.25).rated(1.0, 50.0),
    Connector::new("jst_gh_hdr", "JST GH header", Socket, "jst_gh", "tin").cable(6.0, 1.05).seats(3.5).pitch(1.25).rated(1.0, 50.0),
    Connector::new("jst_ph", "JST PH", Plug, "jst_ph", "tin").cable(6.0, 1.5).pitch(2.0).rated(2.0, 100.0),
    Connector::new("jst_ph_hdr", "JST PH header", Socket, "jst_ph", "tin").cable(6.0, 1.5).seats(5.0).pitch(2.0).rated(2.0, 100.0),
    Connector::new("jst_xh", "JST XH", Plug, "jst_xh", "tin").cable(7.0, 1.9).pitch(2.5).rated(3.0, 250.0),
    Connector::new("jst_xh_hdr", "JST XH header", Socket, "jst_xh", "tin").cable(7.0, 1.9).seats(6.0).pitch(2.5).rated(3.0, 250.0),
    Connector::new("kf301_5mm", "KF301 screw terminal, 5 mm", Socket, "screw_terminal", "tin")
        .cable(8.0, 3.6)
        .seats(6.0)
        .pitch(5.0)
        .rated(10.0, 250.0),
    Connector::new("molex_microfit_3_0_hdr", "Molex Micro-Fit 3.0 header", Socket, "microfit_3_0", "tin")
        .cable(8.0, 1.85)
        .seats(8.0)
        .pitch(3.0)
        .rated(5.0, 250.0),
    Connector::new("molex_microfit_3_0_plug", "Molex Micro-Fit 3.0 plug", Plug, "microfit_3_0", "tin").cable(8.0, 1.85).pitch(3.0).rated(5.0, 250.0),
    Connector::new("molex_microfit_3_0_rcpt", "Molex Micro-Fit 3.0 receptacle", Socket, "microfit_3_0", "tin")
        .cable(8.0, 1.85)
        .seats(8.0)
        .pitch(3.0)
        .rated(5.0, 250.0),
    Connector::new("molex_minifit_bmi_plug", "Molex Mini-Fit BMI plug", Plug, "minifit_bmi", "tin").cable(12.0, 3.1).pitch(4.2).rated(9.0, 600.0),
    Connector::new("molex_minifit_bmi_rcpt", "Molex Mini-Fit BMI receptacle", Socket, "minifit_bmi", "tin")
        .cable(12.0, 3.1)
        .seats(10.0)
        .pitch(4.2)
        .rated(9.0, 600.0),
    Connector::new("molex_minifit_jr_hdr", "Molex Mini-Fit Jr. header", Socket, "minifit_jr", "tin")
        .cable(12.0, 3.1)
        .seats(10.0)
        .pitch(4.2)
        .rated(9.0, 600.0),
    Connector::new("molex_minifit_jr_plug", "Molex Mini-Fit Jr. plug", Plug, "minifit_jr", "tin").cable(12.0, 3.1).pitch(4.2).rated(9.0, 600.0),
    Connector::new("molex_minifit_jr_rcpt", "Molex Mini-Fit Jr. receptacle", Socket, "minifit_jr", "tin")
        .cable(12.0, 3.1)
        .seats(10.0)
        .pitch(4.2)
        .rated(9.0, 600.0),
    Connector::new("molex_picoblade", "Molex PicoBlade", Plug, "picoblade", "tin").cable(6.0, 1.05).pitch(1.25).rated(1.0, 125.0),
    Connector::new("molex_picoblade_hdr", "Molex PicoBlade header", Socket, "picoblade", "tin")
        .cable(6.0, 1.05)
        .seats(3.5)
        .pitch(1.25)
        .rated(1.0, 125.0),
    Connector::new("pin_header_254", "2.54 mm pin header", Pin, "pin_header_254", "tin").cable(8.0, 1.75).pitch(2.54).rated(3.0, 250.0),
    Connector::new("pin_header_254_rcpt", "2.54 mm pin header socket", Socket, "pin_header_254", "tin")
        .cable(8.0, 1.75)
        .seats(6.0)
        .pitch(2.54)
        .rated(3.0, 250.0),
    Connector::new("ring_lug_3_8", "Ring lug, 3/8 in stud", Lug, "stud_3_8", "tin").cable(14.0, 9.8).pins(1),
    Connector::new("ring_lug_m4", "Ring lug, M4 stud", Lug, "stud_m4", "tin").cable(10.0, 6.8).pins(1),
    Connector::new("ring_lug_m5", "Ring lug, M5 stud", Lug, "stud_m5", "tin").cable(12.0, 7.0).pins(1),
    Connector::new("ring_lug_m6", "Ring lug, M6 stud", Lug, "stud_m6", "tin").cable(12.0, 8.5).pins(1),
    Connector::new("ring_lug_m8", "Ring lug, M8 stud", Lug, "stud_m8", "tin").cable(14.0, 9.8).pins(1),
    Connector::new("rj45", "RJ45 (8P8C)", Plug, "rj45", "gold").cable(18.0, 6.5).pins(8).pitch(1.02).rated(1.5, 57.0),
    Connector::new("rj45_rcpt", "RJ45 (8P8C) jack", Socket, "rj45", "gold").cable(18.0, 6.5).seats(12.0).pins(8).pitch(1.02).rated(1.5, 57.0),
    Connector::new("rp_sma", "RP-SMA", Plug, "rp_sma", "gold").cable(14.0, 5.0).pins(1),
    Connector::new("rp_sma_rcpt", "RP-SMA jack", Socket, "rp_sma", "gold").cable(14.0, 5.0).seats(6.0).pins(1),
    Connector::new("sma", "SMA", Plug, "sma", "gold").cable(14.0, 5.0).pins(1),
    Connector::new("sma_rcpt", "SMA jack", Socket, "sma", "gold").cable(14.0, 5.0).seats(6.0).pins(1),
    Connector::new("spade_187", "4.8 mm (0.187 in) spade", Plug, "spade_187", "tin").cable(10.0, 3.9).pins(1).rated(10.0, 300.0),
    Connector::new("spade_187_rcpt", "4.8 mm (0.187 in) spade receptacle", Socket, "spade_187", "tin")
        .cable(10.0, 3.9)
        .seats(6.5)
        .pins(1)
        .rated(10.0, 300.0),
    Connector::new("stud_pad_m4", "Pad with an M4 stud or screw", Pad, "stud_m4", "tin").cable(10.0, 6.8).pins(1),
    Connector::new("stud_pad_m5", "Pad with an M5 stud or screw", Pad, "stud_m5", "tin").cable(12.0, 7.0).pins(1),
    Connector::new("stud_pad_m6", "Pad with an M6 stud or screw", Pad, "stud_m6", "tin").cable(12.0, 8.5).pins(1),
    Connector::new("stud_pad_m8", "Pad with an M8 stud or screw", Pad, "stud_m8", "tin").cable(14.0, 9.8).pins(1),
    Connector::new("usb_a", "USB type A", Plug, "usb_a", "gold").cable(16.0, 5.8).pins(4).rated(1.5, 5.0),
    Connector::new("usb_a_rcpt", "USB type A receptacle", Socket, "usb_a", "gold").cable(16.0, 5.8).seats(11.75).pins(4).rated(1.5, 5.0),
    Connector::new("usb_c", "USB type C", Plug, "usb_c", "gold").cable(14.0, 5.5).pins(24).pitch(0.5).rated(5.0, 48.0),
    Connector::new("usb_c_rcpt", "USB type C receptacle", Socket, "usb_c", "gold").cable(14.0, 5.5).seats(6.2).pins(24).pitch(0.5).rated(5.0, 48.0),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_connector_is_sorted_sized_and_has_what_it_mates_with() {
        assert!(CONNECTORS.windows(2).all(|w| w[0].id < w[1].id), "sorted by id, each once");
        for c in CONNECTORS {
            assert_eq!(connector(c.id), Some(c));
            assert!(c.stub_length_mm > 0.0 && c.max_wire_od_mm > 0.0, "{}", c.id);
            assert_eq!(c.depth_mm.is_some(), c.kind == Socket, "only a socket's mate seats into it: {}", c.id);
            // The 3/8 in lug's stud and the flying lead's far end are nothing the library has.
            let alone = ["ring_lug_3_8", "flying_lead_grommet"].contains(&c.id);
            let mates = CONNECTORS.iter().any(|o| o.mate_group == c.mate_group && o.kind.mates_with(c.kind));
            assert_eq!(mates, !alone, "{}", c.id);
        }
        assert!(connector("nothing").is_none());
    }
}
