//! Saved connector ports and routing clips of the root assembly: where a cable plugs into a part
//! and what holds it along the way, kept in the part's own frame as a route's anchors are, so they
//! follow the part. A route anchor can sit on one ([`AnchorOn`]) and then follows it.
//!
//! This holds only what a design saves and how an anchor reads it; the engine places them.

use cad_values::Vec3;
use serde::{Deserialize, Serialize};

use crate::Document;
use crate::routes::{RouteAnchor, RouteSource};

/// What a port is, for what it mates with.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PortKind {
    /// Takes a plug or a pin: a receptacle, a header's shroud, a screw terminal.
    Socket,
    /// Goes into a socket.
    Plug,
    /// A bare contact: a pin, a ferrule, a wire end.
    Pin,
    /// A flat place a lug or a wire is fastened to.
    Pad,
    /// A ring, fork or tab terminal that lies on a pad.
    Lug,
}

impl PortKind {
    /// Every kind, in the order the commands list them.
    pub const ALL: [PortKind; 5] = [PortKind::Socket, PortKind::Plug, PortKind::Pin, PortKind::Pad, PortKind::Lug];

    /// Its name in commands and files.
    pub fn word(self) -> &'static str {
        match self {
            PortKind::Socket => "socket",
            PortKind::Plug => "plug",
            PortKind::Pin => "pin",
            PortKind::Pad => "pad",
            PortKind::Lug => "lug",
        }
    }

    /// Whether a connector of this kind goes together with one of `other`: a plug or a pin into a
    /// socket, a lug or a pin onto a pad.
    pub fn mates_with(self, other: PortKind) -> bool {
        use PortKind::{Lug, Pad, Pin, Plug, Socket};
        matches!((self, other), (Socket, Plug | Pin) | (Plug | Pin, Socket) | (Pad, Lug | Pin) | (Lug | Pin, Pad))
    }
}

/// A saved connector port: a place on a part a cable leaves from or arrives at.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Port {
    pub id: u64,
    /// Its reference designator (`J1`), one of a kind among the design's ports.
    pub name: String,
    /// The occurrence path of the part it is on, root to leaf. Empty: the root itself.
    pub occurrence: Vec<u64>,
    /// The component that path's leaf is expected to place, as [`RouteAnchor::component`].
    pub component: u64,
    /// The linked sources it was made against, as [`RouteAnchor::sources`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<RouteSource>,
    /// Where the cable meets it, in the component's own frame, in mm.
    pub point: Vec3,
    /// The way the cable leaves it, in the component's own frame. Unit length.
    pub exit_dir: Vec3,
    pub kind: PortKind,
    /// How far behind its point, against `exit_dir`, the plane lies that meets the connector it
    /// is mated with, in mm. `None`: at the point.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depth_mm: Option<f64>,
    /// How far a cable runs straight out of it before it can bend, in mm. `None`: 8 mm
    /// ([`Port::stub_mm`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stub_length_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pin_count: Option<u32>,
    /// From one pin to the next along the row, in mm.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pin_pitch_mm: Option<f64>,
    /// The way its pin row runs from pin 1, in the component's own frame, square to `exit_dir`.
    /// Unit length. Mating turns two connectors until their rows agree.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pin_row_dir: Option<Vec3>,
    /// The face a pad or a lug lies on, looking away from it, in the component's own frame,
    /// square to `exit_dir`. Unit length.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pad_normal: Option<Vec3>,
    /// The library connector it was made from ([`crate::port_library`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catalog_id: Option<String>,
    /// The contacts' plating (`tin`, `gold`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plating: Option<String>,
    /// The connector family it mates in: two ports that both name one mate only in the same.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mate_group: Option<String>,
    /// The current a contact carries, in amperes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_rating_a: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voltage_rating_v: Option<f64>,
    /// The thickest wire a contact takes, over its insulation, in mm.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_wire_od_mm: Option<f64>,
}

impl Port {
    /// How far a cable runs straight out of a port that does not say, in mm.
    const DEFAULT_STUB_MM: f64 = 8.0;

    /// How far a cable runs straight out of it before it can bend, in mm.
    pub fn stub_mm(&self) -> f64 {
        self.stub_length_mm.unwrap_or(Self::DEFAULT_STUB_MM).max(0.0)
    }
}

/// What a clip is, for the body it has.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClipKind {
    /// A cushioned band with an ear and a screw hole.
    PClamp,
    /// A printed block with an open cradle and a tunnel for a cable tie.
    PrintedSaddle,
    /// A loop on a barbed stem pushed into a panel's hole.
    FirTree,
    /// A flanged ring in a panel's hole.
    Grommet,
    /// A strap with its locking head.
    CableTie,
}

impl ClipKind {
    /// Every kind, in the order the commands list them.
    pub const ALL: [ClipKind; 5] = [ClipKind::PClamp, ClipKind::PrintedSaddle, ClipKind::FirTree, ClipKind::Grommet, ClipKind::CableTie];

    /// Its name in commands and files.
    pub fn word(self) -> &'static str {
        match self {
            ClipKind::PClamp => "p_clamp",
            ClipKind::PrintedSaddle => "printed_saddle",
            ClipKind::FirTree => "fir_tree",
            ClipKind::Grommet => "grommet",
            ClipKind::CableTie => "cable_tie",
        }
    }

    /// The solid it is built as.
    pub fn shape(self) -> cad_geom::clip_shape::Clip {
        use cad_geom::clip_shape::Clip;
        match self {
            ClipKind::PClamp => Clip::PClamp,
            ClipKind::PrintedSaddle => Clip::PrintedSaddle,
            ClipKind::FirTree => Clip::FirTree,
            ClipKind::Grommet => Clip::Grommet,
            ClipKind::CableTie => Clip::CableTie,
        }
    }
}

/// A saved routing clip: a bore on a part that a cable passes through.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RouteClip {
    pub id: u64,
    /// Its tag (`CL_1`), one of a kind among the design's clips.
    pub name: String,
    /// The occurrence path of the part it is on, root to leaf. Empty: the root itself.
    pub occurrence: Vec<u64>,
    /// The component that path's leaf is expected to place, as [`RouteAnchor::component`].
    pub component: u64,
    /// The linked sources it was made against, as [`RouteAnchor::sources`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<RouteSource>,
    /// The middle of its bore, in the component's own frame, in mm.
    pub point: Vec3,
    /// The way a cable passes through it, in the component's own frame. Unit length.
    pub axis: Vec3,
    /// The way the panel it stands on faces, towards the bore, in the component's own frame.
    /// Unit length. `None`: whichever of Z, Y and X is not along the axis.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mount_normal: Option<Vec3>,
    pub kind: ClipKind,
    /// The bore's diameter, in mm.
    pub bore_id_mm: f64,
    /// How far the bore runs along the axis, in mm.
    pub width_mm: f64,
    /// From the middle of the bore to the panel, in mm (a P-clamp's C dimension). `None`: the
    /// kind's own, on which a P-clamp's band lies flush.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catalog_c_mm: Option<f64>,
    /// Whether it takes the cable's pull, so the connector after it does not.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_strain_relief: bool,
    /// Whether the cable slides through it, so length can move between the spans on either side.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub slides: bool,
}

impl RouteClip {
    /// The clip's sizes as its body is built to them.
    pub fn spec(&self) -> cad_geom::clip_shape::ClipSpec {
        let clip = self.kind.shape();
        cad_geom::clip_shape::ClipSpec {
            clip,
            bore: self.bore_id_mm,
            width: self.width_mm,
            standoff: self.catalog_c_mm.unwrap_or_else(|| clip.usual_standoff(self.bore_id_mm)),
            on_panel: self.mount_normal.is_some(),
        }
    }
}

/// The port or clip a route's anchor sits on (`format/pending/ports-and-clips.rs`). The anchor
/// then takes its part, point and direction from there, wherever that moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnchorOn {
    /// A port's id.
    Port(u64),
    /// A clip's id, and whether the route runs through it against its axis.
    Clip {
        id: u64,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        reversed: bool,
    },
}

impl Document {
    /// The saved port with id `id`, if present.
    pub fn port(&self, id: u64) -> Option<&Port> {
        self.ports.iter().find(|p| p.id == id)
    }

    /// The saved clip with id `id`, if present.
    pub fn route_clip(&self, id: u64) -> Option<&RouteClip> {
        self.route_clips.iter().find(|c| c.id == id)
    }

    /// Whether the port or clip `anchor` sits on is in the design. True for an anchor on none.
    pub fn anchor_holds(&self, anchor: &RouteAnchor) -> bool {
        match anchor.on {
            None => true,
            Some(AnchorOn::Port(id)) => self.port(id).is_some(),
            Some(AnchorOn::Clip { id, .. }) => self.route_clip(id).is_some(),
        }
    }

    /// `anchor` as its route reads it now: one on a port or clip takes its part, point and linked
    /// sources from there, and what it does not say itself: the direction a cable leaves a port
    /// at the route's `first` anchor or arrives in at its `last`, the clip's axis, and whether the
    /// cable slides through the clip. An anchor on none, or on one that is gone
    /// ([`Self::anchor_holds`]), is as it was saved.
    pub fn anchor_now(&self, anchor: &RouteAnchor, first: bool, last: bool) -> RouteAnchor {
        let mut now = anchor.clone();
        match anchor.on {
            None => {}
            Some(AnchorOn::Port(id)) => {
                let Some(port) = self.port(id) else { return now };
                (now.occurrence, now.component, now.point, now.sources) = (port.occurrence.clone(), port.component, port.point, port.sources.clone());
                now.direction = anchor.direction.or(match (first, last) {
                    (true, _) => Some(port.exit_dir),
                    (_, true) => Some(port.exit_dir * -1.0),
                    _ => None,
                });
            }
            Some(AnchorOn::Clip { id, reversed }) => {
                let Some(clip) = self.route_clip(id) else { return now };
                (now.occurrence, now.component, now.point, now.sources) = (clip.occurrence.clone(), clip.component, clip.point, clip.sources.clone());
                now.direction = anchor.direction.or(Some(if reversed { clip.axis * -1.0 } else { clip.axis }));
                now.slides = clip.slides && !first && !last;
            }
        }
        now
    }

    /// The ids of the routes with an anchor of their own on `on` (whichever way it runs through
    /// a clip), in the design's order.
    pub fn routes_on(&self, on: AnchorOn) -> Vec<u64> {
        let same = |a: &RouteAnchor| match (a.on, on) {
            (Some(AnchorOn::Port(a)), AnchorOn::Port(b)) => a == b,
            (Some(AnchorOn::Clip { id: a, .. }), AnchorOn::Clip { id: b, .. }) => a == b,
            _ => false,
        };
        self.cable_routes.iter().filter(|r| r.anchors.iter().any(same)).map(|r| r.id).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::routes::{CableRoute, RouteBranch};

    fn port(id: u64, name: &str, point: Vec3, exit_dir: Vec3) -> Port {
        Port {
            id,
            name: name.into(),
            occurrence: vec![],
            component: 0,
            sources: vec![],
            point,
            exit_dir,
            kind: PortKind::Socket,
            depth_mm: None,
            stub_length_mm: None,
            pin_count: None,
            pin_pitch_mm: None,
            pin_row_dir: None,
            pad_normal: None,
            catalog_id: None,
            plating: None,
            mate_group: None,
            current_rating_a: None,
            voltage_rating_v: None,
            max_wire_od_mm: None,
        }
    }

    fn clip(id: u64, point: Vec3, axis: Vec3) -> RouteClip {
        RouteClip {
            id,
            name: format!("CL_{id}"),
            occurrence: vec![],
            component: 0,
            sources: vec![],
            point,
            axis,
            mount_normal: None,
            kind: ClipKind::PClamp,
            bore_id_mm: 6.0,
            width_mm: 11.5,
            catalog_c_mm: None,
            is_strain_relief: false,
            slides: true,
        }
    }

    fn on(on: Option<AnchorOn>) -> RouteAnchor {
        RouteAnchor {
            occurrence: vec![],
            component: 0,
            point: Vec3::ZERO,
            on,
            radius: None,
            round: false,
            direction: None,
            slides: false,
            normal: None,
            sources: vec![],
        }
    }

    fn harness() -> Document {
        let mut doc = Document::new("Harness");
        doc.ports = vec![port(1, "J1", Vec3::ZERO, Vec3::X), port(2, "J2", Vec3::new(90.0, 0.0, 0.0), Vec3::X * -1.0)];
        doc.route_clips = vec![clip(3, Vec3::new(40.0, 5.0, 0.0), Vec3::X * -1.0)];
        let through = on(Some(AnchorOn::Clip { id: 3, reversed: true }));
        let route = |id, anchors, from| CableRoute {
            id,
            name: format!("R{id}"),
            anchors,
            from,
            od: Some(4.0),
            lengths: None,
            section: None,
            accepted: None,
            wires: Vec::new(),
            lay: None,
            sheath: None,
            is_dynamic: false,
            min_bend_factor: None,
            curve: None,
        };
        doc.cable_routes.push(route(4, vec![on(Some(AnchorOn::Port(1))), through, on(Some(AnchorOn::Port(2)))], None));
        doc.cable_routes.push(route(5, vec![on(None)], Some(RouteBranch { route: 4, anchor: 1 })));
        doc
    }

    #[test]
    fn anchors_follow_the_port_or_clip_they_sit_on() {
        let mut doc = harness();
        let read = |doc: &Document, id| doc.route_effective_anchors(doc.cable_route(id).unwrap()).unwrap();
        let trunk = read(&doc, 4);
        assert_eq!(trunk.iter().map(|a| a.point.x).collect::<Vec<_>>(), [0.0, 40.0, 90.0]);
        // Out of the first port, through the clip against its axis, and into the last port.
        assert!(trunk.iter().all(|a| a.direction == Some(Vec3::X)));
        assert_eq!(trunk.iter().map(|a| a.slides).collect::<Vec<_>>(), [false, true, false]);
        // A branch from the clip starts in its bore, held by nothing else of it.
        let start = &read(&doc, 5)[0];
        assert_eq!((start.point.y, start.direction, start.slides), (5.0, None, false));
        assert_eq!(start.on, Some(AnchorOn::Clip { id: 3, reversed: true }));

        doc.route_clips[0].point.y = 7.0;
        doc.ports[0].exit_dir = Vec3::Y;
        assert_eq!(read(&doc, 5)[0].point.y, 7.0);
        assert_eq!(read(&doc, 4)[0].direction, Some(Vec3::Y));
        // The anchor's own direction wins, and a port held between two spans asks for none.
        doc.cable_routes[0].anchors[0].direction = Some(Vec3::Z);
        assert_eq!(read(&doc, 4)[0].direction, Some(Vec3::Z));
        assert_eq!(doc.anchor_now(&on(Some(AnchorOn::Port(1))), false, false).direction, None);

        assert_eq!(doc.routes_on(AnchorOn::Port(1)), [4]);
        assert_eq!(doc.routes_on(AnchorOn::Clip { id: 3, reversed: false }), [4]);
        // One that is gone leaves the anchor as saved, and says so.
        doc.route_clips.clear();
        assert!(!doc.anchor_holds(&read(&doc, 4)[1]) && !doc.anchor_holds(&read(&doc, 5)[0]) && doc.anchor_holds(&read(&doc, 4)[0]));
    }

    #[test]
    fn a_cable_body_reads_the_ports_and_clips_of_its_route() {
        let mut doc = harness();
        doc.add_feature(crate::FeatureKind::CableBody { route: 5, corner_radius: None }, None).unwrap();
        let mut edited = doc.clone();
        edited.ports[1].plating = Some("gold".into());
        assert!(!doc.cable_body_reads_changed_route(&edited) && doc.differs_only_in_routes(&edited));
        edited.route_clips[0].point.y = 9.0;
        assert!(doc.cable_body_reads_changed_route(&edited) && !doc.differs_only_in_routes(&edited));
        // A clip's own body reads all of the clip.
        let mut edited = doc.clone();
        edited.route_clips[0].bore_id_mm = 7.0;
        assert!(!doc.cable_body_reads_changed_route(&edited));
        doc.add_feature(crate::FeatureKind::RouteClip { clip: 3 }, None).unwrap();
        assert!(doc.cable_body_reads_changed_route(&edited));
    }

    #[test]
    fn plugs_go_into_sockets_and_lugs_onto_pads() {
        for a in PortKind::ALL {
            for b in PortKind::ALL {
                assert_eq!(a.mates_with(b), b.mates_with(a));
            }
            assert!(!a.mates_with(a));
        }
        assert!(PortKind::Plug.mates_with(PortKind::Socket) && PortKind::Lug.mates_with(PortKind::Pad));
        assert!(!PortKind::Plug.mates_with(PortKind::Pad));
    }
}
