//! What a face is, read from the model beside its net: the record's own definition of a round, a
//! chamfer, an offset, a piece of a ball or a screw wall, made from the model's and proved on the
//! face's net before the face is given it.
//!
//! It begins at the record the model holds: a face the model has as a net alone is a net, and what
//! it was made from before it came there is not looked for.
//!
//! The model's word is input here and nothing more. The recipe is made in the space and the unit
//! it is written in and moved to where the net is ([`Recipes::read`]). The kernel then certifies
//! the net against it ([`give`]), as it does before every use of such a face. A recipe that does
//! not say all solidcore needs, says it in a way that contradicts itself, or does not fit its net
//! costs the face its definition and never its net, and the reason comes back in words. What is
//! made from a recipe that is lost is lost with it, by name: it never becomes a round on, or an
//! offset of, the net that is left.
//!
//! How near a net is to be to its definition is this reader's own ([`RECEIVED`],
//! [`wall_tolerance`]). A bound the model states can ask for more than that of what the kernel
//! proves within it, a round or an offset, never for less, and that is so again after the two are
//! moved. A wall's bound on the body read, and that of an offset moved, are ones newly established
//! here ([`give`]): the sender's claim stays in the model and is not what they repeat. Each round
//! another is made from is proved on its own net ([`nested_proved`]). A wall, which the kernel only
//! labels, is bounded over the whole of its net ([`super::prove::off_wall`]), and a ball's net and
//! edges are asked for the certificate without which the kernel would quietly keep the net alone.
//!
//! A screw wall's half angles are not in the model, which has each as half its span's width. One
//! that comes out above the kernel's limit by the stations' rounding is set to the limit, and how
//! far that can move the wall is added to its bound.

use std::cell::Cell;
use std::collections::HashMap;

use cad_geom::det::DetMath;
use solidcore_ops::face_surface::FaceSurface;
use solidcore_record::brep::blend::{
    BlendDefinition, BlendDefinitionRecord, BlendOffsetRecord, ChamferKindRecord, ChamferRecord, ChamferSizeRecord, ClassInputsRecord,
    ExactClassRecord, ExactNetKindRecord, ExactRoundDefinition, LeaderMapRecord, NurbsCurveRecord, NurbsSurfaceRecord, OffsetDefinitionRecord,
    ParameterMapRecord, PlaneSupportRecord, ProceduralBlendRecord, RECORD_MAX_DEPTH, RadiusRecord, RevolutionRecord, SupportKindRecord,
    SupportRecord,
};
use solidcore_record::brep::sweep::{MAX_HALF_ANGLE, RadialLaw, SweepDefinition, SweepMap, SweepMotion};
use solidcore_record::brep::{Brep, Budget, Curve, Face, Frame, MAX_ITEMS, Surface};
use solidcore_step::topology::MIN_TOLERANCE;
use solidcraft_kernel_api::DefinitionKind;
use solidcraft_kernel_api::neutral as model;
use solidcraft_kernel_api::neutral::definition::{
    Against, AskedSize, Blend, Defined, ExactClass, Fault, Fullness, ScrewWall, Section, Size, SmoothOrder, StandsFor, Stations, Support,
    SurfaceDefinition, UvMap, faults,
};
use solidcraft_kernel_services::brep::eval::{CurveEval, SurfaceEval};
use solidcraft_kernel_services::brep::form;

use super::cover::{Short, exact_round, inner, round, solved};
use super::define::{EQUAL_AREA, SAME_END, Stated, class_name, kind_name, net_kind_name, run};
use super::prove::{edges_on_ball, off_ball, off_wall, turned_by};
use super::read::{frame, rigid};
use super::starts::{Rails, no_foot};
use super::{P3, along, unit};
use crate::Result;
use crate::placement::{Rigid, take_in_rounding};

/// The least weight the record holds.
const LEAST_WEIGHT: f64 = 1e-12;
/// The bound a net is proved within where the giver states none, mm: the design's own tolerance.
const UNSTATED: f64 = 1e-6;
/// The widest a net may be off its definition and be taken for it, mm, whatever its giver says:
/// what solidcore takes two of a file's surfaces to be apart by where the file does not say.
pub(super) const RECEIVED: f64 = 1e-3;
/// How much of a chamfer's larger offset the rounding of its offsets may be. A policy, not a
/// proof of the signs: chamfers so ill conditioned are refused, and those let through are still
/// checked by the kernel, their sides and their distances each on its own.
const SMALL: f64 = 1e-3;
/// Most points a foot on an analytic support is carried over by.
const MAX_FOOT: usize = 4096;
/// How many times such a foot is brought nearer the points it goes through.
const REFITS: usize = 40;

/// A face's definition as read, and what it is.
pub(super) struct Held {
    pub(super) kind: DefinitionKind,
    /// The record's label for the face, or why there is none.
    pub(super) label: Stated<Surface>,
    /// Whether the net was moved with it after the bound was proved.
    pub(super) moved: bool,
}

impl Held {
    /// This moved with its face's net.
    pub(super) fn moved_by(&mut self, motion: &Rigid) {
        self.moved = true;
        if let Ok(label) = &self.label {
            self.label = motion.surface(label).ok_or_else(not_moved);
        }
    }
}

/// The surfaces and curves one document's definitions are made from, by id.
struct Scope<'m> {
    surfaces: HashMap<&'m str, &'m model::SurfaceCarrier>,
    curves: HashMap<&'m str, &'m model::CurveCarrier>,
    /// One of its units in millimetres.
    mm: f64,
}

impl<'m> Scope<'m> {
    fn new(surfaces: &'m [model::Surface], curves: &'m [model::Curve], mm: f64) -> Self {
        Scope {
            surfaces: surfaces.iter().map(|s| (s.id.as_str(), &s.carrier)).collect(),
            curves: curves.iter().map(|c| (c.id.as_str(), &c.carrier)).collect(),
            mm,
        }
    }

    fn surface(&self, id: &str) -> Stated<&'m model::SurfaceCarrier> {
        self.surfaces.get(id).copied().ok_or_else(|| format!("there is no surface {id}"))
    }

    fn curve(&self, id: &str) -> Stated<&'m model::CurveCarrier> {
        self.curves.get(id).copied().ok_or_else(|| format!("there is no curve {id}"))
    }
}

/// The model's definitions, each made only from what is there.
pub(super) struct Recipes<'m> {
    own: Scope<'m>,
    sources: HashMap<&'m str, Scope<'m>>,
    /// Why a surface or a curve of the model cannot be used as it states itself, by its place.
    surface_faults: HashMap<usize, String>,
    curve_faults: HashMap<usize, String>,
    /// How many more numbers the definitions may hold: many faces may name one large net, and
    /// the record keeps it by value in each.
    left: Cell<usize>,
}

/// A support as the record has it, and its analytic surface where its parameters are that one's.
type OnSupport = (SupportRecord, Option<Surface>);

impl<'m> Recipes<'m> {
    pub(super) fn new(m: &'m model::Model, mm: f64) -> Self {
        let mut found = [HashMap::new(), HashMap::new()];
        for f in faults(m) {
            found[usize::from(f.kind == model::Kind::Curve)].insert(f.index, said(&f.fault));
        }
        let [surface_faults, curve_faults] = found;
        Recipes {
            own: Scope::new(&m.surfaces, &m.curves, mm),
            sources: m.sources.iter().map(|s| (s.id.as_str(), Scope::new(&s.surfaces, &s.curves, s.units.millimetres()))).collect(),
            surface_faults,
            curve_faults,
            left: Cell::new(MAX_ITEMS),
        }
    }

    /// Why the form of the model's curve `index` cannot be used.
    pub(super) fn curve_fault(&self, index: usize) -> Option<&str> {
        self.curve_faults.get(&index).map(String::as_str)
    }

    /// What the model's surface `index`, `d`, is, in millimetres and where its net is.
    pub(super) fn read(&self, index: usize, d: &'m Defined) -> Held {
        let label = match self.surface_faults.get(&index) {
            Some(why) => Err(why.clone()),
            None => self.definition(&self.own, d, 1),
        };
        Held { kind: self.kind(d), label, moved: false }
    }

    fn kind(&self, d: &Defined) -> DefinitionKind {
        match &d.definition {
            SurfaceDefinition::Offset(o) => {
                let base = self.within(&self.own, d).ok().and_then(|s| s.surface(&o.base).ok());
                if matches!(base, Some(model::SurfaceCarrier::Defined(_))) { DefinitionKind::BlendOffset } else { DefinitionKind::Offset }
            }
            SurfaceDefinition::ScrewWall(_) => DefinitionKind::ScrewWall,
            SurfaceDefinition::BallPatch(_) => DefinitionKind::BallPatch,
            SurfaceDefinition::Form(_) => DefinitionKind::Form,
            _ => DefinitionKind::Blend,
        }
    }

    /// Where the names in `d`, which stands in `scope`, are looked up.
    fn within<'s>(&'s self, scope: &'s Scope<'m>, d: &Defined) -> Stated<&'s Scope<'m>> {
        let inner = match &d.source {
            None => scope,
            Some(id) => self.sources.get(id.as_str()).ok_or_else(|| format!("there is no source {id}"))?,
        };
        if inner.mm.is_finite() && inner.mm > 0.0 { Ok(inner) } else { Err(format!("its unit is {} mm", inner.mm)) }
    }

    fn take(&self, numbers: usize) -> Stated<()> {
        let left = self.left.get().checked_sub(numbers).ok_or_else(|| "the model's definitions hold more numbers than a record may".to_owned())?;
        self.left.set(left);
        Ok(())
    }

    /// The record's label for `d`, which stands in `scope`, `depth` definitions deep.
    fn definition(&self, scope: &Scope<'m>, d: &'m Defined, depth: u32) -> Stated<Surface> {
        if depth > RECORD_MAX_DEPTH {
            return Err(format!("it is made from rounds more than {RECORD_MAX_DEPTH} deep"));
        }
        let inner = self.within(scope, d)?;
        let bound = d.claim.bound.filter(|_| d.claim.against == Against::Definition).map(|b| b * scope.mm);
        let bound = bound.filter(|b| b.is_finite() && *b > 0.0).unwrap_or(UNSTATED);
        let blend = |b| Surface::Blend { definition: Box::new(b) };
        let label = match &d.definition {
            SurfaceDefinition::Blend(b) => blend(match &b.exact {
                Some(class) if class.inputs.is_some() => self.exact(inner, b, class, depth)?,
                _ => BlendDefinition::Procedural(Box::new(self.blend((scope, inner), b, d, bound, depth)?)),
            }),
            SurfaceDefinition::Offset(o) => blend(match inner.surface(&o.base)? {
                model::SurfaceCarrier::Defined(base) => {
                    let net_bound = d.claim.bound.map_or(bound, |b| b * scope.mm);
                    BlendDefinition::BlendOffset(Box::new(BlendOffsetRecord {
                        blend: self.nested(inner, base, depth)?,
                        distance: o.distance * inner.mm,
                        net_bound,
                    }))
                }
                base => {
                    let (base, placed) = unplaced(inner, base)?;
                    let base = placed.iter().try_fold(self.bare(base, inner.mm)?, |net, p| {
                        rigid(p, inner.mm).and_then(|m| m.nurbs_surface(&net)).ok_or_else(not_moved)
                    })?;
                    let map = map_of(d.map)?;
                    BlendDefinition::Offset(Box::new(OffsetDefinitionRecord { base, distance: o.distance * inner.mm, bound, map }))
                }
            }),
            SurfaceDefinition::ScrewWall(w) => {
                let law = w.radial.as_ref().map_or(0, |l| l.angles.len().saturating_add(l.offsets.len()));
                self.take(w.stations.len().saturating_add(law))?;
                if let Some(m) = d.map {
                    let (knots, degree) = if m.swapped { (&d.net.u_knots, d.net.u_degree) } else { (&d.net.v_knots, d.net.v_degree) };
                    let used = run(knots, degree, m.offset[1], m.scale[1])?;
                    let near = SAME_END * (w.range[1] - w.range[0]);
                    if !(used[0] >= w.range[0] - near && used[1] <= w.range[1] + near) {
                        return Err(format!("its net runs over {used:?} of its profile, past the {:?} it states", w.range));
                    }
                }
                let profile = self.profile(inner, w)?;
                Surface::Sweep { definition: Box::new(wall(w, profile, d.map, inner.mm, bound)?) }
            }
            SurfaceDefinition::BallPatch(b) => Surface::BallPatch { center: b.centre.map(|x| x * inner.mm), radius: b.radius * inner.mm },
            SurfaceDefinition::Form(f) => return Err(format!("solidcore reads a net that is a form of {} as the net", f.surface)),
            _ => return Err("it is of a kind solidcore does not read".into()),
        };
        match &d.placement {
            None => Ok(label),
            Some(p) => rigid(p, scope.mm).and_then(|m| m.surface(&label)).ok_or_else(not_moved),
        }
    }

    /// A round another is made from, with its own net.
    fn nested(&self, scope: &Scope<'m>, d: &'m Defined, depth: u32) -> Stated<ProceduralBlendRecord> {
        let label = self.definition(scope, d, depth + 1).map_err(|why| format!("the round it is made from is lost: {why}"))?;
        let Surface::Blend { definition } = label else { return Err("it is made from a surface that is no round".into()) };
        let BlendDefinition::Procedural(definition) = *definition else {
            return Err("it is made from an exact round or an offset, which solidcore's record holds in no other".into());
        };
        Ok(ProceduralBlendRecord { definition: *definition, net: self.net(&d.net, d.weighted, scope.mm)? })
    }

    /// A net that is a definition's own surface.
    fn bare(&self, carrier: &model::SurfaceCarrier, mm: f64) -> Stated<NurbsSurfaceRecord> {
        match carrier {
            model::SurfaceCarrier::Nurbs(n) => self.net(n, false, mm),
            model::SurfaceCarrier::NurbsWeighted(n) => self.net(n, true, mm),
            _ => Err("solidcore offsets a net or a round, and its base is another surface".into()),
        }
    }

    fn net(&self, n: &model::NurbsSurface, weighted: bool, mm: f64) -> Stated<NurbsSurfaceRecord> {
        let bad = || "a net it is made from has points, knots and weights that do not go together".to_owned();
        let count = |n: usize| u32::try_from(n).map_err(|_| bad());
        let across = n.points.first().map_or(0, Vec::len);
        if n.u_periodic || n.v_periodic {
            return Err("a net it is made from is periodic".into());
        }
        // Counted before anything of it is walked or copied.
        let knots = n.u_knots.len().saturating_add(n.v_knots.len());
        self.take(knots.saturating_add(n.points.len().saturating_mul(across.max(1))))?;
        if n.points.iter().any(|row| row.len() != across) {
            return Err(bad());
        }
        let points: Vec<P3> = n.points.iter().flatten().copied().collect();
        let weights = match &n.weights {
            None => None,
            Some(w) if w.len() == n.points.len() && w.iter().all(|row| row.len() == across) => Some(w.iter().flatten().copied().collect::<Vec<_>>()),
            Some(_) => return Err(bad()),
        };
        let made = NurbsSurfaceRecord {
            u_degree: n.u_degree,
            v_degree: n.v_degree,
            u_count: count(n.points.len())?,
            v_count: count(across)?,
            u_knots: n.u_knots.clone(),
            v_knots: n.v_knots.clone(),
            points: stored(points, weights.as_deref(), weighted, mm)?,
            weights,
        };
        made.validate("a net").map_err(|e| e.to_string())?;
        Ok(made)
    }

    fn space_curve(&self, scope: &Scope<'m>, id: &str) -> Stated<NurbsCurveRecord> {
        let carrier = scope.curve(id)?;
        let (n, weighted) = match carrier {
            model::CurveCarrier::Nurbs(n) => (n, false),
            model::CurveCarrier::NurbsWeighted(n) => (n, true),
            model::CurveCarrier::Form(f) => (&f.net, f.weighted),
            _ => return Err(format!("the curve {id} is held as no spline, and solidcore takes no other here")),
        };
        if n.periodic {
            return Err(format!("the curve {id} is periodic"));
        }
        self.take(n.knots.len().saturating_add(n.points.len()))?;
        let made = NurbsCurveRecord {
            dim: 3,
            points_3d: true,
            degree: n.degree,
            knots: n.knots.clone(),
            points: stored(n.points.clone(), n.weights.as_deref(), weighted, scope.mm)?,
            weights: n.weights.clone(),
        };
        made.validate("a curve").map_err(|e| e.to_string())?;
        Ok(made)
    }

    /// A wall's profile over the parameters it is carried by.
    fn profile(&self, scope: &Scope<'m>, w: &ScrewWall) -> Stated<Curve> {
        if let model::CurveCarrier::Line { origin, direction } = scope.curve(&w.profile)? {
            unit(*direction).ok_or_else(|| "its profile has no direction".to_owned())?;
            let [a, b] = w.range;
            let points = [a, b].map(|t| along(*origin, *direction, t).map(|x| x * scope.mm)).to_vec();
            return Ok(Curve::Spline { knots: vec![a, a, b, b], points });
        }
        let c = self.space_curve(scope, &w.profile)?;
        let p = c.degree as usize;
        let inside = c.knots.get(p).is_some_and(|k| *k <= w.range[0])
            && c.knots.len().checked_sub(p + 1).and_then(|i| c.knots.get(i)).is_some_and(|k| *k >= w.range[1]);
        if !inside {
            return Err("it uses its profile past its ends".into());
        }
        Ok(match c.weights {
            None => Curve::Spline { knots: c.knots, points: c.points },
            Some(w) => Curve::RationalSpline { knots: c.knots, homogeneous: c.points.iter().zip(&w).map(|(p, w)| [p[0], p[1], p[2], *w]).collect() },
        })
    }

    /// A support: a net, a round by its definition, or an analytic surface on the form solidcore
    /// gives it about the foot.
    fn support(&self, scope: &Scope<'m>, s: &'m Support, foot: Option<&model::Pcurve>, depth: u32) -> Stated<OnSupport> {
        let (carrier, placed) = unplaced(scope, scope.surface(&s.surface)?)?;
        let named = s.stated_kind.as_deref();
        let (record, analytic) = match carrier {
            model::SurfaceCarrier::Nurbs(n) => (self.on_net(scope, self.net(n, false, scope.mm)?, named, s.stands_for.as_ref())?, None),
            model::SurfaceCarrier::NurbsWeighted(n) => (self.on_net(scope, self.net(n, true, scope.mm)?, named, s.stands_for.as_ref())?, None),
            model::SurfaceCarrier::Defined(d) => (self.on_defined(scope, d, depth)?, None),
            _ => {
                let (kind, surface) = analytic(carrier, scope.mm)?;
                (on_analytic(kind, &surface, foot.ok_or_else(no_foot)?)?, Some(surface))
            }
        };
        let moved = placed.iter().try_fold((record, analytic), |(record, analytic), p| {
            let m = rigid(p, scope.mm)?;
            Some((
                m.support(&record)?,
                match analytic {
                    Some(a) => Some(m.surface(&a)?),
                    None => None,
                },
            ))
        });
        moved.ok_or_else(not_moved)
    }

    /// A net, with the kind its writer says it is and the analytic surface it says that is. The
    /// kernel proves both on the net, or refuses the definition.
    fn on_net(&self, scope: &Scope<'m>, form: NurbsSurfaceRecord, named: Option<&str>, stands_for: Option<&StandsFor>) -> Stated<SupportRecord> {
        use SupportKindRecord::{Cone, Cylinder, Free, Plane, Sphere, Torus};
        let mut kind = [Plane, Cylinder, Cone, Sphere, Torus].into_iter().find(|k| named.is_some() && kind_name(*k) == named).unwrap_or(Free);
        let (mut revolution, mut plane) = (None, None);
        if let Some(s) = stands_for {
            let (is, placed) = unplaced(scope, scope.surface(&s.surface)?)?;
            let (is, mut surface) = analytic(is, scope.mm)?;
            for p in placed {
                surface = rigid(p, scope.mm).and_then(|m| m.surface(&surface)).ok_or_else(not_moved)?;
            }
            kind = is;
            match &surface {
                Surface::Cylinder { frame, radius } => revolution = Some(turned(frame, *radius, 0.0)),
                Surface::Cone { frame, radius_at_origin, half_angle } => revolution = Some(turned(frame, *radius_at_origin, *half_angle)),
                Surface::Plane { origin, u_axis, v_axis } => {
                    plane = s.map.filter(|m| m.offset == [0.0; 2] && !m.swapped).map(|m| PlaneSupportRecord {
                        origin: *origin,
                        x_axis: *u_axis,
                        y_axis: *v_axis,
                        uv_scale: m.scale.map(|x| x * scope.mm),
                    });
                }
                _ => {}
            }
        }
        Ok(SupportRecord::Nurbs { kind, form, revolution, plane })
    }

    fn on_defined(&self, scope: &Scope<'m>, d: &'m Defined, depth: u32) -> Stated<SupportRecord> {
        let kind = match &d.definition {
            SurfaceDefinition::Blend(_) => return Ok(SupportRecord::Blend(Box::new(self.nested(scope, d, depth)?))),
            // A piece of an analytic surface on parameters of its own: its net, by that kind.
            SurfaceDefinition::Form(f) => {
                let inner = self.within(scope, d)?;
                analytic(unplaced(inner, inner.surface(&f.surface)?)?.0, inner.mm)?.0
            }
            SurfaceDefinition::BallPatch(_) => SupportKindRecord::Sphere,
            SurfaceDefinition::Offset(_) => return Err("it stands on an offset, which solidcore's record holds as no support".into()),
            _ => return Err("it stands on a surface solidcore's record holds as no support".into()),
        };
        Ok(SupportRecord::Nurbs { kind, form: self.net(&d.net, d.weighted, scope.mm)?, revolution: None, plane: None })
    }

    /// `d`, which stands in `outer`, as the round `b` in `scope`.
    fn blend(&self, (outer, scope): (&Scope<'m>, &Scope<'m>), b: &'m Blend, d: &'m Defined, bound: f64, depth: u32) -> Stated<BlendDefinitionRecord> {
        let mm = scope.mm;
        let spine = b.spine.as_ref().ok_or_else(|| "it has no spine".to_owned())?;
        let leader = self.space_curve(scope, spine)?;
        let (order, thumbweight) = match b.section {
            Section::Chord => (0, 0.0),
            Section::Circle => (1, 0.0),
            Section::Smooth { order, fullness } => {
                let order = match order {
                    SmoothOrder::G2 => 2,
                    SmoothOrder::G3 => 3,
                    SmoothOrder::G4 => 4,
                    _ => return Err("its section meets its supports in a way solidcore does not have".into()),
                };
                match fullness {
                    Fullness::EqualArea => (order, EQUAL_AREA),
                    Fullness::Weight(w) if w.is_finite() && w < 1.0 => (order, w),
                    Fullness::Weight(w) => return Err(format!("its section's weight is {w}")),
                    _ => return Err("solidcore has no rule for how full its section is".into()),
                }
            }
            _ => return Err("its section is of a kind solidcore does not have".into()),
        };
        let chamfer = chamfer(b, mm)?;
        let radius = match &b.size {
            Size::Constant(r) => RadiusRecord::Constant { offsets: [r * mm; 2] },
            Size::Offsets(d) => RadiusRecord::Constant { offsets: by_its_sizes(d.map(|d| d * mm), chamfer.as_ref())? },
            Size::Setbacks(_) => RadiusRecord::EqualSetback,
            Size::Law(law) => {
                if law.stations != Stations::RollingBall {
                    return Err("its sections are its balls' great circles, and solidcore's varying round is the envelope of its balls".into());
                }
                self.take(law.knots.len().saturating_add(law.values.len()))?;
                let values = law.values.iter().map(|v| [*v, 0.0, 0.0]).collect();
                let made = NurbsCurveRecord {
                    dim: 2,
                    points_3d: false,
                    degree: law.degree,
                    knots: law.knots.clone(),
                    points: stored(values, law.weights.as_deref(), law.weighted, mm)?,
                    weights: law.weights.clone(),
                };
                made.validate("its radius").map_err(|e| e.to_string())?;
                RadiusRecord::Law(made)
            }
            _ => return Err("its size is of a kind solidcore does not have".into()),
        };
        if order == 0 && chamfer.is_none() {
            return Err("it is a chamfer without the sizes it was asked by, which solidcore keeps with one".into());
        }
        for s in &b.supports {
            if let Some(model::Pcurve::Nurbs(n) | model::Pcurve::NurbsWeighted(n)) = &s.foot {
                self.take(n.knots.len().saturating_add(n.points.len()))?;
            }
        }
        let map = d.map.ok_or_else(no_map)?;
        let [(s0, seed0), (s1, seed1)] = self.met((outer, scope), b, (d, map), (&leader, &radius), depth)?;
        let seeds = [seed0, seed1];
        let side = |s: &Support| match s.side {
            Some(model::Sense::Forward) => Ok(1.0),
            Some(model::Sense::Reversed) => Ok(-1.0),
            None => Err("it does not say which side of a support it is on".to_owned()),
        };
        Ok(BlendDefinitionRecord {
            sides: [side(&b.supports[0])?, side(&b.supports[1])?],
            supports: [s0, s1],
            radius,
            order,
            thumbweight,
            leader,
            seeds,
            bound,
            map: map_of(Some(map))?,
            chamfer,
        })
    }

    /// The supports of the round `b` and where the kernel starts to solve on each: the stated feet
    /// where they are on the net's own stations, else as [`Rails::foot`] has them.
    fn met(
        &self,
        (outer, scope): (&Scope<'m>, &Scope<'m>),
        b: &'m Blend,
        (d, map): (&'m Defined, UvMap),
        (leader, radius): (&NurbsCurveRecord, &RadiusRecord),
        depth: u32,
    ) -> Stated<[(SupportRecord, NurbsCurveRecord); 2]> {
        let net = self.net(&d.net, d.weighted, outer.mm)?;
        let placed = d.placement.as_ref().map(|p| rigid(p, outer.mm).ok_or_else(not_moved)).transpose()?;
        let rails = Rails { net: &net, map, placed };
        let own = match [&b.supports[0].foot, &b.supports[1].foot] {
            [Some(a), Some(b)] => rails.hold([a, b]),
            _ => false,
        };
        let law = if let RadiusRecord::Law(law) = radius { Some(law) } else { None };
        let stations = if own { Vec::new() } else { rails.stations(&[Some(leader), law].into_iter().flatten().collect::<Vec<_>>())? };
        let mm = scope.mm;
        let size = match &b.size {
            Size::Constant(r) => r * mm,
            Size::Offsets(d) | Size::Setbacks(d) => d[0].abs().max(d[1].abs()) * mm,
            _ => law.map_or(0.0, |l| {
                l.points
                    .iter()
                    .enumerate()
                    .map(|(i, p)| p[0] / l.weights.as_ref().and_then(|w| w.get(i)).unwrap_or(&1.0))
                    .fold(f64::INFINITY, f64::min)
            }),
        };
        let on = |i: usize| -> Stated<(SupportRecord, NurbsCurveRecord)> {
            let s = &b.supports[i];
            let foot = if own { s.foot.clone() } else { None };
            if let Some(foot) = foot {
                let (record, analytic) = self.support(scope, s, Some(&foot), depth)?;
                let seed = seed(&foot, &record, analytic.as_ref())?;
                return Ok((record, seed));
            }
            let (carrier, placed) = unplaced(scope, scope.surface(&s.surface)?)?;
            let net =
                matches!(carrier, model::SurfaceCarrier::Nurbs(_) | model::SurfaceCarrier::NurbsWeighted(_) | model::SurfaceCarrier::Defined(_));
            if net {
                let (record, _) = self.support(scope, s, None, depth)?;
                let form = match &record {
                    SupportRecord::Nurbs { form, .. } => spline(form),
                    SupportRecord::Blend(b) => spline(&b.net),
                };
                let foot = rails.foot(i, &form, s.foot.as_ref(), &stations, size)?;
                let seed = seed(&foot, &record, None)?;
                return Ok((record, seed));
            }
            let mut surface = analytic(carrier, mm)?.1;
            for p in placed {
                surface = rigid(p, mm).and_then(|m| m.surface(&surface)).ok_or_else(not_moved)?;
            }
            let foot = rails.foot(i, &surface, s.foot.as_ref(), &stations, size)?;
            let (record, analytic) = self.support(scope, s, Some(&foot), depth)?;
            let seed = seed(&foot, &record, analytic.as_ref())?;
            Ok((record, seed))
        };
        Ok([on(0)?, on(1)?])
    }

    /// A round of a class whose net is its definition. The kernel reads the class again from the
    /// supports and proves the net on its surface.
    fn exact(&self, scope: &Scope<'m>, b: &'m Blend, class: &ExactClass, depth: u32) -> Stated<BlendDefinition> {
        use ExactClassRecord::{Chord, Circle, Conic, ConicPair, Line, NodalQuartic, Point};
        use ExactNetKindRecord as Net;
        let mm = scope.mm;
        let kind = [Line, Circle, Point, Chord, Conic, ConicPair, NodalQuartic].into_iter().find(|c| class_name(*c) == class.class);
        let kind = kind.ok_or_else(|| format!("solidcore has no class of round called {}", class.class))?;
        let i = class.inputs.ok_or_else(|| "its class does not say what it is read with".to_owned())?;
        let kinds = [Net::Plane, Net::Cylinder, Net::Cone, Net::Sphere, Net::Torus, Net::Revolution, Net::BallPatch, Net::BSpline];
        let net_kind = kinds.into_iter().find(|k| class.net_kind.as_deref() == Some(net_kind_name(*k))).unwrap_or(Net::BSpline);
        let support = |s: &'m Support| match self.support(scope, s, s.foot.as_ref(), depth)? {
            (SupportRecord::Blend(_), _) => Err("a round of an exact class on another round, which solidcore does not have".to_owned()),
            (_, Some(_)) => Err("a round of an exact class whose support is no net".to_owned()),
            (record, None) => Ok(record),
        };
        let leader = b.spine.as_ref().map(|id| self.space_curve(scope, id)).transpose()?;
        let leader_map = match (class.along, &leader) {
            (Some(m), _) => LeaderMapRecord { a: m.offset, b: m.scale, along_v: m.along_v },
            (None, None) => LeaderMapRecord { a: 0.0, b: 1.0, along_v: false },
            (None, Some(_)) => return Err("it does not say how its net runs along its spine".into()),
        };
        Ok(BlendDefinition::ExactRound(Box::new(ExactRoundDefinition {
            class: kind,
            supports: [support(&b.supports[0])?, support(&b.supports[1])?],
            radius: if let Size::Constant(r) = b.size { r * mm } else { 0.0 },
            order: u32::from(kind != Chord),
            leader,
            inputs: ClassInputsRecord {
                uv: i.uv,
                offsets: i.offsets.map(|x| x * mm),
                centre: i.centre.map(|x| x * mm),
                tol: i.within * mm,
                ball_on_collapsed: i.ball_on_collapsed,
                radii_can_change: i.radii_can_change,
            },
            chamfer: chamfer(b, mm)?,
            leader_map,
            net_kind,
        })))
    }
}

fn not_moved() -> String {
    "it is placed by a motion that scales, mirrors or is not exactly rigid, which solidcore does not carry its definition through".into()
}

fn no_map() -> String {
    "it does not say how its net's parameters run on it".into()
}

/// A carrier out from under its placements, those nearest it first.
fn unplaced<'m>(scope: &Scope<'m>, mut carrier: &'m model::SurfaceCarrier) -> Stated<(&'m model::SurfaceCarrier, Vec<&'m model::Placement>)> {
    let mut placed = Vec::new();
    while let model::SurfaceCarrier::Placed { basis, placement } = carrier {
        if placed.len() >= super::read::MAX_PLACEMENTS {
            return Err("a surface it is made from is under too many placements".into());
        }
        placed.push(placement);
        carrier = scope.surface(basis)?;
    }
    placed.reverse();
    Ok((carrier, placed))
}

/// Control points as the record stores them, multiplied by their weights, in millimetres.
fn stored(points: Vec<P3>, weights: Option<&[f64]>, weighted: bool, mm: f64) -> Stated<Vec<P3>> {
    let Some(weights) = weights else { return Ok(points.into_iter().map(|p| p.map(|x| x * mm)).collect()) };
    if weights.len() != points.len() || !weights.iter().all(|w| w.is_finite() && *w >= LEAST_WEIGHT) {
        return Err(format!("a spline it is made from has a weight that is missing or under {LEAST_WEIGHT}"));
    }
    Ok(points.into_iter().zip(weights).map(|(p, w)| p.map(|x| if weighted { x * mm } else { x * w * mm })).collect())
}

fn map_of(map: Option<UvMap>) -> Stated<ParameterMapRecord> {
    let m = map.ok_or_else(no_map)?;
    Ok(ParameterMapRecord { a: m.offset, b: m.scale, swapped: m.swapped })
}

fn chamfer(b: &Blend, mm: f64) -> Stated<Option<ChamferRecord>> {
    let Some(asked) = b.asked else { return Ok(None) };
    let size = match asked.size {
        AskedSize::Setbacks(d) => ChamferSizeRecord::Distances(d.map(|d| d * mm)),
        AskedSize::DistanceAngle { distance, angle } => ChamferSizeRecord::DistanceAngle { distance: distance * mm, angle },
        AskedSize::Chord(c) => ChamferSizeRecord::Chord(c * mm),
        _ => return Err("it was asked by a size solidcore does not have".into()),
    };
    Ok(Some(ChamferRecord { size, wedge: asked.wedge, kind: ChamferKindRecord::Offsets }))
}

/// A chamfer's `offsets`, one that is 0 but for rounding given the sign the kernel's own sum from
/// the sizes comes out with: it refuses an offset on the other side of the support from that,
/// however near. Sizes of 1 and 2 at 60 degrees ask for an offset of 0, which that sum makes
/// 2.6e-16 below or above. An offset off by more than that rounding is left for the kernel's own
/// check to refuse. In a wedge so narrow that the rounding is not small beside the offsets
/// themselves, no sign can be told, and the chamfer is refused.
pub(super) fn by_its_sizes(offsets: [f64; 2], chamfer: Option<&ChamferRecord>) -> Stated<[f64; 2]> {
    let Some(c) = chamfer else { return Ok(offsets) };
    let [p, q] = match c.size {
        ChamferSizeRecord::Distances(d) => d,
        ChamferSizeRecord::DistanceAngle { distance, angle } => [distance, distance * angle.det_sin() / (c.wedge + angle).det_sin()],
        ChamferSizeRecord::Chord(chord) => [chord / (2.0 * (0.5 * c.wedge).det_sin()); 2],
    };
    let (sin, cos) = c.wedge.det_sin_cos();
    let sums = [(q - p * cos) / sin, (p - q * cos) / sin];
    let rounding = 64.0 * f64::EPSILON * ((p + q) / sin).abs();
    let largest = sums[0].abs().max(sums[1].abs());
    let finite = [p, q, sums[0], sums[1], rounding].into_iter().chain(offsets).all(f64::is_finite);
    if !finite || rounding > SMALL * largest {
        return Err(format!("its faces meet at {} rad, too narrow for the sides its offsets are on to be told", c.wedge));
    }
    let mut out = offsets;
    for (offset, sum) in out.iter_mut().zip(sums) {
        if offset.signum() != sum.signum() && (*offset - sum).abs() <= rounding {
            *offset = sum;
        }
    }
    Ok(out)
}

fn turned(f: &Frame, radius: f64, half_angle: f64) -> RevolutionRecord {
    RevolutionRecord { origin: f.origin, x_axis: f.x_axis, y_axis: f.y_axis, radius, semi_angle_deg: half_angle.to_degrees() }
}

/// An analytic carrier as the record's surface, on the same parameters, and its kind.
fn analytic(carrier: &model::SurfaceCarrier, mm: f64) -> Stated<(SupportKindRecord, Surface)> {
    use model::SurfaceCarrier as From;
    let at = |f: &model::Frame| frame(f, mm).map_err(|e| e.to_string());
    let size = |x: f64| if x.is_finite() && x > 0.0 { Ok(x * mm) } else { Err(format!("a surface it is made from has a size of {x}")) };
    Ok(match carrier {
        From::Plane { frame } => {
            let f = at(frame)?;
            (SupportKindRecord::Plane, Surface::Plane { origin: f.origin, u_axis: f.x_axis, v_axis: f.y_axis })
        }
        From::Cylinder { frame, radius } => (SupportKindRecord::Cylinder, Surface::Cylinder { frame: at(frame)?, radius: size(*radius)? }),
        From::Cone { frame, radius, half_angle } if radius.is_finite() && *radius >= 0.0 && *half_angle != 0.0 => {
            (SupportKindRecord::Cone, Surface::Cone { frame: at(frame)?, radius_at_origin: radius * mm, half_angle: *half_angle })
        }
        From::Sphere { frame, radius } => (SupportKindRecord::Sphere, Surface::Sphere { frame: at(frame)?, radius: size(*radius)? }),
        From::Torus { frame, major, minor } => {
            let (major_radius, minor_radius) = (size(*major)?, size(*minor)?);
            (SupportKindRecord::Torus, Surface::Torus { frame: at(frame)?, major_radius, minor_radius, tube_start: 0.0 })
        }
        _ => return Err("it is made from a surface that is neither a net nor analytic".into()),
    })
}

/// The control points of a foot, plain, with its knots.
pub(super) fn foot_points(foot: &model::Pcurve) -> Stated<(&model::NurbsPcurve, bool)> {
    let (n, weighted) = match foot {
        model::Pcurve::Nurbs(n) => (n, false),
        model::Pcurve::NurbsWeighted(n) => (n, true),
        _ => return Err("where its section meets a support is stated by no spline".into()),
    };
    let sound = n.points.len().checked_add(n.degree as usize + 1) == Some(n.knots.len())
        && n.degree >= 1
        && n.points.len() > n.degree as usize
        && n.points.iter().flatten().chain(&n.knots).all(|x| x.is_finite());
    if sound { Ok((n, weighted)) } else { Err("where its section meets a support is stated by a spline that is not whole".into()) }
}

/// An analytic support on solidcore's own form of it, over the foot and some way about it.
fn on_analytic(kind: SupportKindRecord, surface: &Surface, foot: &model::Pcurve) -> Stated<SupportRecord> {
    let (n, weighted) = foot_points(foot)?;
    let mut range = [[f64::INFINITY, f64::NEG_INFINITY]; 2];
    for (i, p) in n.points.iter().enumerate() {
        let w = if weighted { n.weights.as_ref().and_then(|w| w.get(i)).copied().unwrap_or(1.0) } else { 1.0 };
        for (r, x) in range.iter_mut().zip(p) {
            *r = [r[0].min(x / w), r[1].max(x / w)];
        }
    }
    if !range.iter().flatten().all(|x| x.is_finite()) {
        return Err("where its section meets a support is not finite".into());
    }
    let form = match surface {
        Surface::Plane { origin, u_axis, v_axis } => {
            let room = range.iter().fold(UNSTATED, |m, r| m.max(r[1] - r[0]));
            let [[a, b], [c, d]] = range.map(|[lo, hi]| [lo - room, hi + room]);
            let at = |u: f64, v: f64| along(along(*origin, *u_axis, u), *v_axis, v);
            Surface::Spline { u_knots: vec![a, a, b, b], v_knots: vec![c, c, d, d], points: vec![vec![at(a, c), at(a, d)], vec![at(b, c), at(b, d)]] }
        }
        _ => {
            use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, TAU};
            let angle = |[lo, hi]: [f64; 2]| if hi - lo + 2.0 * FRAC_PI_4 >= TAU { [lo, lo + TAU] } else { [lo - FRAC_PI_4, hi + FRAC_PI_4] };
            let u = angle(range[0]);
            let v = range[1];
            let v = match surface {
                Surface::Sphere { .. } => [(v[0] - FRAC_PI_4).max(-FRAC_PI_2), (v[1] + FRAC_PI_4).min(FRAC_PI_2)],
                Surface::Torus { .. } => angle(v),
                Surface::Cone { radius_at_origin, half_angle, .. } => {
                    let slope = half_angle.det_tan();
                    let apex = -radius_at_origin / slope;
                    let room = (v[1] - v[0]).max(0.5 * (v[0] - apex).abs().min((v[1] - apex).abs()));
                    if slope > 0.0 { [(v[0] - room).max(apex), v[1] + room] } else { [v[0] - room, (v[1] + room).min(apex)] }
                }
                Surface::Cylinder { radius, .. } => {
                    let room = (v[1] - v[0]).max(*radius);
                    [v[0] - room, v[1] + room]
                }
                _ => v,
            };
            form::surface_within(surface, [u, v], UNSTATED).ok_or_else(|| "an analytic support has no form about its foot".to_owned())?.0
        }
    };
    let (revolution, plane) = match surface {
        Surface::Cylinder { frame, radius } => (Some(turned(frame, *radius, 0.0)), None),
        Surface::Cone { frame, radius_at_origin, half_angle } => (Some(turned(frame, *radius_at_origin, *half_angle)), None),
        Surface::Plane { origin, u_axis, v_axis } => {
            (None, Some(PlaneSupportRecord { origin: *origin, x_axis: *u_axis, y_axis: *v_axis, uv_scale: [1.0; 2] }))
        }
        _ => (None, None),
    };
    Ok(SupportRecord::Nurbs { kind, form: net_record(&form)?, revolution, plane })
}

/// A spline of the record as a definition keeps one.
fn net_record(s: &Surface) -> Stated<NurbsSurfaceRecord> {
    let of = |u_knots: &[f64], v_knots: &[f64], nu: usize, points: Vec<P3>, weights| -> Option<NurbsSurfaceRecord> {
        let nv = points.len().checked_div(nu)?;
        let degree = |knots: &[f64], n: usize| knots.len().checked_sub(n + 1).and_then(|d| u32::try_from(d).ok());
        Some(NurbsSurfaceRecord {
            u_degree: degree(u_knots, nu)?,
            v_degree: degree(v_knots, nv)?,
            u_count: u32::try_from(nu).ok()?,
            v_count: u32::try_from(nv).ok()?,
            u_knots: u_knots.to_vec(),
            v_knots: v_knots.to_vec(),
            points,
            weights,
        })
    };
    let made = match s {
        Surface::Spline { u_knots, v_knots, points } => of(u_knots, v_knots, points.len(), points.iter().flatten().copied().collect(), None),
        Surface::RationalSpline { u_knots, v_knots, homogeneous } => {
            let points = homogeneous.iter().flatten().map(|h| [h[0], h[1], h[2]]).collect();
            of(u_knots, v_knots, homogeneous.len(), points, Some(homogeneous.iter().flatten().map(|h| h[3]).collect()))
        }
        _ => None,
    };
    made.ok_or_else(|| "a support's form is no spline".into())
}

/// A definition's net as the record's surface.
pub(super) fn spline(n: &NurbsSurfaceRecord) -> Surface {
    let row = (n.v_count as usize).max(1);
    let (u_knots, v_knots) = (n.u_knots.clone(), n.v_knots.clone());
    match &n.weights {
        None => Surface::Spline { u_knots, v_knots, points: n.points.chunks(row).map(<[_]>::to_vec).collect() },
        Some(w) => {
            let homogeneous: Vec<[f64; 4]> = n.points.iter().zip(w).map(|(p, w)| [p[0], p[1], p[2], *w]).collect();
            Surface::RationalSpline { u_knots, v_knots, homogeneous: homogeneous.chunks(row).map(<[_]>::to_vec).collect() }
        }
    }
}

/// A foot of points `n` as a curve to be evaluated.
pub(super) fn flat(n: &model::NurbsPcurve, weighted: bool) -> Stated<Curve> {
    let points = stored(n.points.iter().map(|p| [p[0], p[1], 0.0]).collect(), n.weights.as_deref(), weighted, 1.0)?;
    Ok(match &n.weights {
        None => Curve::Spline { knots: n.knots.clone(), points },
        Some(w) => Curve::RationalSpline { knots: n.knots.clone(), homogeneous: points.iter().zip(w).map(|(p, w)| [p[0], p[1], 0.0, *w]).collect() },
    })
}

/// Where the kernel's stations start on a support: the foot as stated where it is on the
/// support's own parameters, else, for an analytic support `on`, the foot's points carried over
/// to its form's.
fn seed(foot: &model::Pcurve, support: &SupportRecord, on: Option<&Surface>) -> Stated<NurbsCurveRecord> {
    let of = |degree, knots, points: Vec<P3>, weights| NurbsCurveRecord { dim: 2, points_3d: false, degree, knots, points, weights };
    let (n, weighted) = foot_points(foot)?;
    let flat = stored(n.points.iter().map(|p| [p[0], p[1], 0.0]).collect(), n.weights.as_deref(), weighted, 1.0)?;
    let own = of(n.degree, n.knots.clone(), flat, n.weights.clone());
    let (Some(on), SupportRecord::Nurbs { form: net, .. }) = (on, support) else { return Ok(own) };
    if matches!(on, Surface::Plane { .. }) {
        // A plane's form has the plane's own parameters ([`on_analytic`]).
        return Ok(own);
    }
    let lost = || "where its section meets an analytic support could not be carried over".to_owned();
    if own.points.len() > MAX_FOOT {
        return Err(lost());
    }
    let eval = |c: &NurbsCurveRecord| {
        CurveEval::new(&match &c.weights {
            None => Curve::Spline { knots: c.knots.clone(), points: c.points.clone() },
            Some(w) => {
                Curve::RationalSpline { knots: c.knots.clone(), homogeneous: c.points.iter().zip(w).map(|(p, w)| [p[0], p[1], 0.0, *w]).collect() }
            }
        })
        .map_err(|_| lost())
    };
    let curve = eval(&own)?;
    let (on, form) = (SurfaceEval::new(on).map_err(|_| lost())?, SurfaceEval::new(&spline(net)).map_err(|_| lost())?);
    // One parameter for each control point: the mean of the knots it lies over.
    let p = own.degree as usize;
    let at: Vec<f64> = (0..own.points.len()).map(|i| own.knots.iter().skip(i + 1).take(p).sum::<f64>() / f64::from(own.degree)).collect();
    let (mut want, mut near) = (Vec::with_capacity(at.len()), None);
    for t in &at {
        let uv = curve.point(*t).ok_or_else(lost)?;
        let p = on.point([uv.x, uv.y]).ok_or_else(lost)?;
        let size = 1.0 + p.x.abs().max(p.y.abs()).max(p.z.abs());
        let q = form.project(p, near, 1e-9 * size).ok_or_else(lost)?;
        near = Some(q);
        want.push(q);
    }
    // A foot that starts on the seam of a support closed on itself may have been followed from the
    // seam's other side, a whole turn off the form: it is brought back over it.
    for (i, knots) in [&net.u_knots, &net.v_knots].into_iter().enumerate() {
        let (Some(first), Some(last)) = (knots.first(), knots.last()) else { return Err(lost()) };
        let (lo, hi) = want.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), q| (q[i].min(lo), q[i].max(hi)));
        let turn = last - first;
        let off = turn * ((0.5 * (first + last) - 0.5 * (lo + hi)) / turn).round();
        want.iter_mut().for_each(|q| q[i] += off);
    }
    // The spline over the foot's own knots, which are the kernel's stations, through those
    // points: each control point moved by what its own is short of, again and again. The kernel
    // solves each foot itself from here, so what is left over only has to be small.
    let mut seed = of(own.degree, own.knots, want.iter().map(|q| [q[0], q[1], 0.0]).collect(), None);
    for _ in 0..REFITS {
        let now = eval(&seed)?;
        for ((c, t), q) in seed.points.iter_mut().zip(&at).zip(&want) {
            let is = now.point(*t).ok_or_else(lost)?;
            *c = [c[0] + q[0] - is.x, c[1] + q[1] - is.y, 0.0];
        }
    }
    Ok(seed)
}

/// A screw wall on `profile`, its half angles half its spans' widths. The record's parameters are
/// the profile's, then the turn's, and the model's the other way about.
pub(super) fn wall(w: &ScrewWall, profile: Curve, map: Option<UvMap>, mm: f64, bound: f64) -> Stated<SweepDefinition> {
    let axis = unit(w.axis).ok_or_else(|| "its axis has no direction".to_owned())?;
    let origin = w.origin.map(|x| x * mm);
    let pitch = w.pitch * mm;
    let law = match &w.radial {
        None => None,
        Some(l) => Some(RadialLaw {
            direction: unit(l.direction).ok_or_else(|| "its taper has no direction".to_owned())?,
            angles: l.angles.clone(),
            offsets: l.offsets.iter().map(|x| x * mm).collect(),
        }),
    };
    let halves: Vec<f64> = w.stations.windows(2).map(|s| 0.5 * (s[1] - s[0])).collect();
    // The most any half angle comes down by to the kernel's limit; the model lets one stand above
    // it by no more than the stations' rounding.
    let over = halves.iter().fold(0.0_f64, |m, h| m.max(h - MAX_HALF_ANGLE));
    let m = map_of(map)?;
    let mut made = SweepDefinition {
        profile,
        motion: SweepMotion::Screw { origin, axis, pitch, law },
        stations: w.stations.clone(),
        half_angles: halves.into_iter().map(|h| h.min(MAX_HALF_ANGLE)).collect(),
        map: SweepMap { a: [m.a[1], m.a[0]], b: [m.b[1], m.b[0]], swapped: !m.swapped },
        bound,
        normal_offset: None,
    };
    let moved = turned_by(&made, over).ok_or_else(|| "how far its half angles move it is not finite".to_owned())?;
    if moved > 0.0 {
        made.bound = (made.bound + moved).next_up();
    }
    made.validate(&mut Budget::input()).map_err(|e| e.0.to_owned())?;
    Ok(made)
}

/// How near a wall's net is to be to it, mm: solidcore builds one within a ten-thousandth of the
/// pitch, up to 0.01 mm ([`crate::sweep_helix`]).
pub(super) fn wall_tolerance(d: &SweepDefinition) -> f64 {
    let SweepMotion::Screw { pitch, .. } = &d.motion;
    (1e-4 * pitch.abs()).clamp(RECEIVED, 1e-2)
}

/// Whether the kernel proves the net of the round `b`, which another is made from, against its
/// own definition, and those of the rounds it is made from in turn. The proof of the outer face
/// takes them as they are stated. An error is a stop.
fn nested_proved(b: &ProceduralBlendRecord) -> Result<Stated<()>> {
    // No deeper than the record holds them ([`BlendDefinition::validate`]).
    for s in &b.definition.supports {
        if let SupportRecord::Blend(inner) = s
            && let Err(why) = nested_proved(inner)?
        {
            return Ok(Err(why));
        }
    }
    let label = BlendDefinition::Procedural(Box::new(b.definition.clone()));
    let done = proved_alone(label, spline(&b.net), "proving a round another is made from")?;
    Ok(done.map_err(|why| format!("the round it is made from is lost: {why}")))
}

/// Whether the kernel proves `net` to be the round `d`, within its bound, with no face trimmed on
/// it. An error is a stop.
fn proved_alone(d: BlendDefinition, net: Surface, doing: &'static str) -> Result<Stated<()>> {
    let domain = net_record(&net).and_then(|n| Ok([run(&n.u_knots, n.u_degree, 0.0, 1.0)?, run(&n.v_knots, n.v_degree, 0.0, 1.0)?]));
    let domain = match domain {
        Ok(domain) => domain,
        Err(why) => return Ok(Err(why)),
    };
    let mut alone = super::loose::nothing(MIN_TOLERANCE).brep;
    alone.faces.push(Face { surface: Surface::Blend { definition: Box::new(d) }, nurbs: Some(net.into()), domain, loops: Vec::new() });
    match FaceSurface::of(&alone, 0) {
        Ok(_) => Ok(Ok(())),
        Err(e) => match crate::body::ops_failure(doing, e) {
            stopped @ crate::KernelError::Stopped(_) => Err(stopped),
            refused => Ok(Err(format!("its net was not proved to be it ({refused})"))),
        },
    }
}

/// Sees that `d` is stated over the whole of `net` ([`super::cover`]). Whether it was changed.
fn covers(d: &mut BlendDefinition, net: &Surface, short: Short) -> Stated<bool> {
    match d {
        BlendDefinition::Procedural(d) => round(d, &net_record(net)?, short),
        BlendDefinition::ExactRound(d) => exact_round(d, &net_record(net)?, short),
        BlendDefinition::BlendOffset(o) => inner(&mut o.blend, short),
        // Its base is the net itself.
        BlendDefinition::Offset(_) => Ok(false),
    }
}

/// Whether the sections the kernel solves for `d`, stated over the whole of `net` ([`covers`]), stay
/// on its supports ([`solved`]). An exact round's class says nothing of where they meet them, so of
/// one only the rounds it is made from are asked. An error is a stop.
fn stays(d: &BlendDefinition, net: &Surface) -> Result<Stated<()>> {
    let supports = match d {
        BlendDefinition::Procedural(d) => {
            return match net_record(net) {
                Ok(net) => solved(d, &net),
                Err(why) => Ok(Err(why)),
            };
        }
        BlendDefinition::BlendOffset(o) => return solved(&o.blend.definition, &o.blend.net),
        BlendDefinition::ExactRound(d) => &d.supports,
        BlendDefinition::Offset(_) => return Ok(Ok(())),
    };
    for s in supports {
        if let SupportRecord::Blend(b) = s
            && let Err(why) = solved(&b.definition, &b.net)?
        {
            return Ok(Err(format!("the round it is made from is lost: {why}")));
        }
    }
    Ok(Ok(()))
}

/// The definition `surface`, a face's on `net`, as it is to be written: `None` where it is stated
/// over the whole of the net as it stands; else with its last pieces longer, or its
/// radius's knots on the stations they are a rounding from. Where it is changed,
/// or runs over the start of a closed spine, the kernel has to prove the net to be what the reader
/// makes of it, within the bound it states: the new points are rounded, and that solidcore goes on
/// past an end the way the pieces do is only what they are said to be. An error is a stop.
pub(super) fn as_written(surface: &Surface, net: &Surface) -> Result<Stated<Option<Surface>>> {
    let Surface::Blend { definition } = surface else { return Ok(Ok(None)) };
    let mut long = definition.as_ref().clone();
    let longer = match covers(&mut long, net, Short::Lengthened) {
        Ok(longer) => longer,
        Err(why) => return Ok(Err(why)),
    };
    let mut read = long.clone();
    let round = match covers(&mut read, net, Short::Refused) {
        Ok(round) => round,
        Err(why) => return Ok(Err(why)),
    };
    if let Err(why) = stays(&read, net)? {
        return Ok(Err(why));
    }
    if !(longer || round) {
        return Ok(Ok(None));
    }
    let proved = crate::rigor::with_rigor(crate::rigor::Rigor::Certified, || kernel_proves(&read, net))?;
    Ok(match proved {
        Ok(()) => Ok(longer.then(|| Surface::Blend { definition: Box::new(long) })),
        Err(why) if longer => Err(format!("carried on over the whole of its net, its radius's knots on its stations, {why}")),
        Err(why) => Err(format!("it runs over the start of its closed spine, and there {why}")),
    })
}

/// Whether the kernel proves `net` to be `d`, and so of each round it is made from. An offset of a
/// round it takes from no record, so there the round alone is proved.
fn kernel_proves(d: &BlendDefinition, net: &Surface) -> Result<Stated<()>> {
    let supports: &[SupportRecord] = match d {
        BlendDefinition::Procedural(d) => &d.supports,
        BlendDefinition::ExactRound(d) => &d.supports,
        BlendDefinition::BlendOffset(o) => return nested_proved(&o.blend),
        BlendDefinition::Offset(_) => &[],
    };
    for s in supports {
        if let SupportRecord::Blend(b) = s
            && let Err(why) = nested_proved(b)?
        {
            return Ok(Err(why));
        }
    }
    proved_alone(d.clone(), net.clone(), "proving a definition written")
}

/// Holds the bounds stated in `label`, those of the rounds it is made from too, to what this
/// reader takes ([`RECEIVED`]): the kernel proves a net within the bound it is handed, and one
/// stated wider would have it prove less.
fn held_to(label: &mut Surface) {
    fn round(d: &mut BlendDefinitionRecord) {
        d.bound = d.bound.min(RECEIVED);
        for s in &mut d.supports {
            if let SupportRecord::Blend(b) = s {
                round(&mut b.definition);
            }
        }
    }
    if let Surface::Blend { definition } = label {
        match definition.as_mut() {
            BlendDefinition::Procedural(d) => round(d),
            BlendDefinition::Offset(o) => o.bound = o.bound.min(RECEIVED),
            BlendDefinition::BlendOffset(o) => {
                o.net_bound = o.net_bound.min(RECEIVED);
                round(&mut o.blend.definition);
            }
            BlendDefinition::ExactRound(d) => {
                for s in &mut d.supports {
                    if let SupportRecord::Blend(b) = s {
                        round(&mut b.definition);
                    }
                }
            }
        }
    }
}

/// Gives face `face` of `record`, on its net, the definition `label`, once the net is proved to be
/// it; else leaves the face as it was and says why. An error is a stop, not a refusal.
pub(super) fn give(record: &mut Brep, face: usize, mut label: Surface, moved: bool) -> Result<Stated<()>> {
    held_to(&mut label);
    let sound = match &label {
        Surface::Blend { definition } => definition.validate().map_err(|e| e.to_string()),
        Surface::Sweep { definition } => definition.validate(&mut Budget::input()).map_err(|e| e.0.to_owned()),
        Surface::BallPatch { radius, .. } if !(*radius > 0.0 && radius.is_finite()) => Err(format!("its ball's radius is {radius}")),
        _ => Ok(()),
    };
    if let Err(why) = sound {
        return Ok(Err(why));
    }
    let Some(f) = record.faces.get_mut(face) else { return Ok(Err("its face is not in the body".into())) };
    if f.nurbs.is_some() || !matches!(f.surface, Surface::Spline { .. } | Surface::RationalSpline { .. }) {
        return Ok(Err("its face is no longer on its net".into()));
    }
    if moved {
        // The bound takes in the rounding of the motion, as [`crate::placement::moved`] has it.
        if take_in_rounding(&mut label, Some(&f.surface)).is_none() {
            return Ok(Err(not_moved()));
        }
        if let Surface::Blend { definition } = &mut label
            && let BlendDefinition::Offset(o) = definition.as_mut()
        {
            // A new bound, worked out here of the net where it now is: not the sender's.
            match solidcore_ops::blend_definition::offset_bound(o, &f.surface) {
                Ok(bound) if bound <= RECEIVED => o.bound = bound,
                Ok(bound) => return Ok(Err(format!("its net is {bound} mm off it, and {RECEIVED} is the most taken"))),
                Err(e) => match crate::body::ops_failure("proving an offset moved", e) {
                    stopped @ crate::KernelError::Stopped(_) => return Err(stopped),
                    refused => return Ok(Err(format!("its net was not proved to be it ({refused})"))),
                },
            }
        }
    }
    // What the motion's rounding widened is held to the same again.
    held_to(&mut label);
    if let Surface::Sweep { definition } = &mut label {
        // The kernel holds a wall's definition as a label and evaluates the net alone, so its
        // proof is this one. The bound kept is the one proved here, where that is the wider: a
        // new one, and not what the sender claimed, which stays in the model as it came.
        let tolerance = wall_tolerance(definition);
        match off_wall(definition, &f.surface) {
            Ok(off) if off <= tolerance => definition.bound = definition.bound.min(tolerance).max(off),
            Ok(off) => return Ok(Err(format!("its net is up to {off} mm off the wall it states, and {tolerance} is the most taken"))),
            Err(why) => return Ok(Err(why)),
        }
        f.nurbs = Some(std::mem::replace(&mut f.surface, label).into());
        return Ok(Ok(()));
    }
    if let Surface::Blend { definition } = &mut label
        && let Err(why) = covers(definition, &f.surface, Short::Refused)
    {
        return Ok(Err(why));
    }
    if let Surface::Blend { definition } = &label
        && let Err(why) = stays(definition, &f.surface)?
    {
        return Ok(Err(why));
    }
    if let Surface::Blend { definition } = &label {
        let supports: Vec<&SupportRecord> = match definition.as_ref() {
            BlendDefinition::Procedural(d) => d.supports.iter().collect(),
            BlendDefinition::ExactRound(d) => d.supports.iter().collect(),
            // The kernel takes no offset of a round by its definition: refused below.
            BlendDefinition::Offset(_) | BlendDefinition::BlendOffset(_) => Vec::new(),
        };
        for s in supports {
            if let SupportRecord::Blend(b) = s
                && let Err(why) = nested_proved(b)?
            {
                return Ok(Err(why));
            }
        }
    }
    let ball = if let Surface::BallPatch { center, radius } = &label { Some((*center, *radius)) } else { None };
    f.nurbs = Some(std::mem::replace(&mut f.surface, label).into());
    // The kernel's certificate is of the radius squared and of the largest weight, so what it says
    // in mm is held to what is taken of every kind.
    let off = ball.map(|(centre, radius)| f.nurbs.as_ref().and_then(|net| off_ball(net, centre, radius)));
    let proved = match FaceSurface::of(record, face) {
        // Where the ball is not proved the kernel answers with the net and no error, so what it
        // asks before it keeps the ball is asked here.
        Ok(_) if off == Some(None) => Err("its net is not on the ball it states".to_owned()),
        Ok(_) if off.flatten().is_some_and(|off| off > RECEIVED) => Err(format!(
            "its net is only proved to be within {} mm of the ball it states, and {RECEIVED} is the most taken",
            off.flatten().unwrap_or(0.0)
        )),
        Ok(_) if ball.is_some_and(|(centre, radius)| !edges_on_ball(record, face, centre, radius)) => {
            Err("its edges are not on the ball it states".to_owned())
        }
        Ok(_) => Ok(()),
        Err(e) => match crate::body::ops_failure("proving a definition read", e) {
            stopped @ crate::KernelError::Stopped(_) => return Err(stopped),
            refused => Err(format!("its net was not proved to be it ({refused})")),
        },
    };
    if proved.is_err() {
        undone(record, face);
    }
    Ok(proved)
}

/// Face `face` back on its net alone.
pub(super) fn undone(record: &mut Brep, face: usize) {
    if let Some(f) = record.faces.get_mut(face)
        && let Some(net) = f.nurbs.take()
    {
        f.surface = net.into_inner();
    }
}

/// A fault of the model's own in words.
fn said(f: &Fault) -> String {
    match f {
        Fault::Missing { kind, id } => format!("it is made from {kind:?} {id}, which is not there"),
        Fault::Ambiguous { kind, id } => format!("it is made from {kind:?} {id}, a name two have"),
        Fault::NoSource(id) => format!("it names the source {id}, which is not there"),
        Fault::AmbiguousSource(id) => format!("it names the source {id}, a name two have"),
        Fault::Cycle { id, .. } => format!("it is made from itself, through {id}"),
        Fault::TooDeep => "it is made from surfaces too many deep".into(),
        Fault::TooMuch => "the model's definitions are made from too much to follow".into(),
        Fault::Placement => "its placement does not keep shapes".into(),
        Fault::Map => "its map of parameters is singular".into(),
        Fault::NoKind => "its section and its size are no pair the model has".into(),
        Fault::NoWall => "its numbers are no screw wall's".into(),
        Fault::Weight(w) => format!("its section's weight is {w}"),
        Fault::Contradicted(c) => format!("its sizes disagree: {c:?}"),
        Fault::NotExact(id) => format!("{id} is neither a line, a circle nor an ellipse"),
        _ => "it cannot be used as it states itself".into(),
    }
}

/// Every fault of the model's definitions in words.
#[cfg(test)]
pub(super) fn model_faults(m: &model::Model) -> Vec<String> {
    faults(m).iter().map(|f| said(&f.fault)).collect()
}
