#![cfg(feature = "solidcore")]

use solidcraft_manipulation::ResolveError::{InvalidOperation, InvalidSnap, NonFinite, Unavailable};
use solidcraft_manipulation::{Resolver, Sample, Snap, Triple};
use solidcraft_ui_intent::NodeId;
use solidcraft_ui_intent::manipulation::{Authority, Binding, Candidate, Datum, Frame, ManipulationSet, Motion, Operation, TurnDomain};
use std::f64::consts::{FRAC_PI_2, PI, TAU};

fn id(name: &str) -> NodeId {
    NodeId::new(name).unwrap()
}

const X: Triple = [1.0, 0.0, 0.0];
const Y: Triple = [0.0, 1.0, 0.0];
const Z: Triple = [0.0, 0.0, 1.0];

fn description(motion: Motion) -> ManipulationSet {
    let datum = Datum { reference: id("base"), frame: Frame::World, origin_mm: [0.0; 3] };
    let operation = Operation { id: id("edit"), datum, motion };
    ManipulationSet::new(vec![Binding::length(id("a")), Binding::length(id("b")), Binding::angle(id("angle"))], vec![operation])
}

fn ray(x: f64, y: f64) -> Sample {
    Sample::Ray { origin: [x, y, 10.0], direction: [0.0, 0.0, -2.0] }
}

fn close(actual: f64, expected: f64) {
    assert!((actual - expected).abs() < 1e-12, "{actual} != {expected}");
}

#[test]
fn span_keeps_its_grab_offset_and_direction_across_zero() {
    let mut set = description(Motion::Span { length: id("a"), direction: [-3.0, 0.0, 0.0] });
    set.operations[0].datum.origin_mm = [10.0, 0.0, 0.0];
    set.bindings[0].min = Some(-4.0);
    // Initial tip x=8, press at x=7. Moving right by 3 changes +2 to -1.
    let mut resolver = Resolver::begin(&set, &id("edit"), Candidate::Span(2.0), ray(7.0, 1.0)).unwrap();
    assert_eq!(resolver.resolve(ray(10.0, 1.0), Snap::Free), Ok(Candidate::Span(-1.0)));
    assert_eq!(resolver.resolve(Sample::Point([10.0, 9.0, 2.0]), Snap::Free), Ok(Candidate::Span(-1.0)));
    assert_eq!(resolver.resolve(ray(20.0, 1.0), Snap::Free), Ok(Candidate::Span(-4.0)));
    assert_eq!(resolver.resolve(ray(7.0, 1.0), Snap::Free), Ok(Candidate::Span(2.0)));
}

#[test]
fn snap_rounds_travel_or_chooses_one_absolute_target_without_feeding_back() {
    let set = description(Motion::Span { length: id("a"), direction: X });
    let mut resolver = Resolver::begin(&set, &id("edit"), Candidate::Span(0.25), ray(0.0, 0.0)).unwrap();
    let sample = ray(-1.75, 0.0);
    assert_eq!(resolver.resolve(sample, Snap::Step(1.0)), Ok(Candidate::Span(-1.75)));
    let targets = Snap::Targets { values: &[-1.0, -2.0], tolerance: 0.5 };
    assert_eq!(resolver.resolve(sample, targets), Ok(Candidate::Span(-1.0)));
    assert_eq!(resolver.resolve(sample, Snap::Free), Ok(Candidate::Span(-1.5)));
    for step in [0.0, f64::NAN, f64::INFINITY, -1.0, 1e-30] {
        assert_eq!(resolver.resolve(sample, Snap::Step(step)), Err(InvalidSnap));
    }
}

#[test]
fn oblique_offsets_are_independent_and_use_the_captured_view_plane() {
    let mut set = description(Motion::Translate { offsets: [id("a"), id("b")], directions: [X, [3.0, 4.0, 0.0]] });
    set.operations[0].datum.frame = Frame::View;
    set.operations[0].datum.origin_mm = [0.0, 0.0, 3.0];
    let mut resolver = Resolver::begin(&set, &id("edit"), Candidate::Translate([1.0, -1.0]), ray(0.0, 0.0)).unwrap();
    set.operations[0].datum.origin_mm = [0.0; 3];
    assert_eq!(resolver.datum().origin_mm[2], 3.0);
    // At z=3 the ray reaches (5,4,3). Travel is 2*X + 5*(3/5,4/5,0).
    let projected = Sample::Ray { origin: [8.0, 4.0, 6.0], direction: [-1.0, 0.0, -1.0] };
    for sample in [projected, Sample::Point([5.0, 4.0, 21.0])] {
        let Candidate::Translate([a, b]) = resolver.resolve(sample, Snap::Free).unwrap() else { panic!() };
        close(a, 3.0);
        close(b, 4.0);
        assert_eq!(resolver.resolve(sample, Snap::Step(1.0)), Ok(Candidate::Translate([3.0, 4.0])));
    }
}

#[test]
fn singular_or_invalid_input_never_switches_constraint() {
    let mut set = description(Motion::Translate { offsets: [id("a"), id("b")], directions: [X, X] });
    let initial = Candidate::Translate([0.0; 2]);
    assert!(matches!(Resolver::begin(&set, &id("edit"), initial.clone(), ray(0.0, 0.0)), Err(Unavailable)));
    set.operations[0].motion = Motion::Translate { offsets: [id("a"), id("b")], directions: [X, Y] };
    let mut resolver = Resolver::begin(&set, &id("edit"), initial, ray(0.0, 0.0)).unwrap();
    for direction in [X, Z, [0.0; 3]] {
        let sample = Sample::Ray { origin: Z, direction };
        assert_eq!(resolver.resolve(sample, Snap::Free), Err(Unavailable));
    }
    assert_eq!(resolver.resolve(Sample::Point([f64::NAN; 3]), Snap::Free), Err(NonFinite));
    set.operations[0].motion = Motion::Span { length: id("a"), direction: Z };
    assert!(matches!(Resolver::begin(&set, &id("edit"), Candidate::Span(0.0), ray(1.0, 1.0)), Err(Unavailable)));
    set.bindings[0].authority = Authority::Result;
    assert!(matches!(Resolver::begin(&set, &id("edit"), Candidate::Span(0.0), Sample::Point(X)), Err(InvalidOperation)));
}

fn turn(domain: TurnDomain, initial: f64, grab: Sample) -> Resolver {
    let set = description(Motion::Turn { angle: id("angle"), axis: Z, domain });
    Resolver::begin(&set, &id("edit"), Candidate::Turn(initial), grab).unwrap()
}

#[test]
fn turns_distinguish_sweep_orientation_and_accumulated_travel() {
    for (domain, expected) in [(TurnDomain::Orientation, 0.0), (TurnDomain::Sweep, TAU), (TurnDomain::Accumulated, TAU)] {
        let mut resolver = turn(domain, 3.0 * FRAC_PI_2, Sample::Point(X));
        assert_eq!(resolver.resolve(Sample::Point(Z), Snap::Free), Err(Unavailable));
        assert_eq!(resolver.resolve(ray(0.0, -1.0), Snap::Step(0.0)), Err(InvalidSnap));
        let Candidate::Turn(value) = resolver.resolve(ray(0.0, 1.0), Snap::Free).unwrap() else { panic!() };
        close(value, expected);
    }
    let mut resolver = turn(TurnDomain::Accumulated, 0.0, Sample::Point([1.0, -1.0, 1.0]));
    let Candidate::Turn(value) = resolver.resolve(Sample::Point([1.0, 1.0, -1.0]), Snap::Free).unwrap() else { panic!() };
    close(value, FRAC_PI_2);
}

#[test]
fn two_turns_survive_different_sample_rates_in_either_direction() {
    for sign in [1.0, -1.0] {
        for count in [8, 24, 97] {
            let mut resolver = turn(TurnDomain::Accumulated, 0.0, Sample::Point(X));
            for i in 1..=count {
                let angle = sign * 4.0 * PI * f64::from(i) / f64::from(count);
                let (sin, cos) = cad_geom::det::sin_cos(angle);
                let sample = Sample::Point([cos, sin, 0.0]);
                let Candidate::Turn(value) = resolver.resolve(sample, Snap::Free).unwrap() else { panic!() };
                close(value, angle);
            }
        }
    }
}

#[test]
fn orientation_respects_upper_only_and_symmetric_bounds_at_rest() {
    for (min, max, initial) in [(None, PI, -FRAC_PI_2), (Some(-PI), PI, -FRAC_PI_2), (None, 0., 0.), (Some(-PI), PI, PI)] {
        let mut set = description(Motion::Turn { angle: id("angle"), axis: Z, domain: TurnDomain::Orientation });
        set.bindings[2].min = min;
        set.bindings[2].max = Some(max);
        let start = Candidate::Turn(initial);
        let mut resolver = Resolver::begin(&set, &id("edit"), start.clone(), Sample::Point(X)).unwrap();
        assert_eq!(resolver.resolve(Sample::Point(X), Snap::Free), Ok(start.clone()));
        assert_eq!(resolver.resolve(Sample::Point(X), Snap::Step(0.1)), Ok(start.clone()));
        assert_eq!(resolver.resolve(Sample::Point(X), Snap::Step(0.)), Err(InvalidSnap));
        assert_eq!(resolver.resolve(ray(1., 0.01), Snap::Step(0.1)), Ok(start));
    }
}

#[test]
fn orientation_wraps_a_completed_revolution_but_keeps_an_explicit_target_at_rest() {
    let mut set = description(Motion::Turn { angle: id("angle"), axis: Z, domain: TurnDomain::Orientation });
    set.bindings[2].max = Some(0.);
    let mut resolver = Resolver::begin(&set, &id("edit"), Candidate::Turn(0.), Sample::Point(X)).unwrap();
    let target = Snap::Targets { values: &[-0.1], tolerance: 0.2 };
    assert_eq!(resolver.resolve(Sample::Point(X), target), Ok(Candidate::Turn(-0.1)));
    for point in [Y, [-1., 0., 0.], [0., -1., 0.]] {
        resolver.resolve(Sample::Point(point), Snap::Free).unwrap();
    }
    assert_eq!(resolver.resolve(Sample::Point(X), Snap::Free), Ok(Candidate::Turn(-TAU)));
}

#[test]
fn orientation_projects_the_excluded_arc_to_the_nearest_endpoint() {
    let mut set = description(Motion::Turn { angle: id("angle"), axis: Z, domain: TurnDomain::Orientation });
    set.bindings[2].min = Some(-FRAC_PI_2);
    set.bindings[2].max = Some(FRAC_PI_2);
    for sign in [-1.0, 1.0] {
        let start = sign * FRAC_PI_2;
        let mut resolver = Resolver::begin(&set, &id("edit"), Candidate::Turn(start), Sample::Point(X)).unwrap();
        let (sin, cos) = cad_geom::det::sin_cos(sign * 0.1);
        // Outward travel is 0.1 from this endpoint and PI - 0.1 from the other.
        for snap in [Snap::Free, Snap::Step(0.1), Snap::Targets { values: &[0.0], tolerance: 0.01 }] {
            assert_eq!(resolver.resolve(ray(cos, sin), snap), Ok(Candidate::Turn(start)));
        }
        // Crossing the excluded arc's midpoint makes the other end closer.
        let (far_sin, far_cos) = cad_geom::det::sin_cos(sign * 2.0);
        assert_eq!(resolver.resolve(ray(far_cos, far_sin), Snap::Free), Ok(Candidate::Turn(-start)));
        // Back inside the legal arc the unmodified value is available again.
        let Candidate::Turn(value) = resolver.resolve(ray(cos, -sin), Snap::Free).unwrap() else { panic!() };
        close(value, start - sign * 0.1);
    }
}

mod conformance {
    use super::{X, Y, Z, id, ray};
    use solidcraft_manipulation::coverage::{ExactRoutes, Reason, Route, report};
    use solidcraft_manipulation::{Resolver, Sample, Snap};
    use solidcraft_ui_intent::manipulation::{
        Binding, Candidate, Capture, Datum, Edit, EditSession, ManipulationSet, Motion, Operation, PairEdit, TurnDomain, VERSION,
    };
    use solidcraft_ui_intent::*;
    use std::collections::BTreeSet;
    use std::f64::consts::FRAC_PI_2;

    #[derive(Clone, Copy, Debug, PartialEq)]
    struct Arguments {
        depth: f64,
        angle: f64,
        offsets: [f64; 2],
    }

    const START: Arguments = Arguments { depth: 12.0, angle: 0.0, offsets: [2.0, -1.0] };
    const END: Arguments = Arguments { depth: 18.0, angle: FRAC_PI_2, offsets: [-3.0, 4.0] };

    fn node(key: &str, kind: NodeKind) -> Node {
        Node { id: id(key), kind, hints: Hints::default() }
    }

    fn action(key: &str) -> Node {
        node(
            key,
            NodeKind::Action(Action {
                label: Text::User(key.into()),
                icon: None,
                action: ActionRef::Command { id: key.into(), params: None },
                availability: Availability::Enabled,
                checked: None,
                pressed: false,
                busy: false,
                help: None,
                shortcut: None,
            }),
        )
    }

    fn pair(args: Arguments) -> PairEdit {
        PairEdit { operation: id("fixture/plane"), accept: id("fixture/accept_pair"), cancel: id("fixture/cancel_pair"), current: args.offsets }
    }

    fn canvas(args: Arguments, revision: u64, attempt: u64) -> Node {
        let [accept, cancel] = pair(args).actions(attempt).unwrap();
        let field = |key: &str, ty, value| {
            node(
                key,
                NodeKind::Value(ValueNode {
                    label: Some(Text::User(key.into())),
                    ty,
                    value,
                    revision,
                    availability: Availability::Enabled,
                    commit: CommitPolicy::OnRelease,
                    help: None,
                }),
            )
        };
        let children = vec![
            field("fixture/depth", ValueType::Length, ValueData::Length(args.depth)),
            field("fixture/angle", ValueType::Angle, ValueData::Angle(args.angle)),
            field("fixture/x", ValueType::Length, ValueData::Length(args.offsets[0])),
            field("fixture/y", ValueType::Length, ValueData::Length(args.offsets[1])),
            Node { id: accept, ..action("fixture/accept_pair") },
            Node { id: cancel, ..action("fixture/cancel_pair") },
        ];
        let group = node("fixture/fields", NodeKind::Group { purpose: GroupPurpose::Section, label: None, children });
        let operation = |key, motion| Operation {
            id: id(key),
            datum: Datum { reference: id("fixture/base"), frame: manipulation::Frame::World, origin_mm: [0.0; 3] },
            motion,
        };
        let set = ManipulationSet::new(
            vec![
                Binding::length(id("fixture/depth")),
                Binding::angle(id("fixture/angle")),
                Binding::length(id("fixture/x")),
                Binding::length(id("fixture/y")),
            ],
            vec![
                operation("fixture/span", Motion::Span { length: id("fixture/depth"), direction: X }),
                operation("fixture/turn", Motion::Turn { angle: id("fixture/angle"), axis: Z, domain: TurnDomain::Sweep }),
                operation("fixture/plane", Motion::Translate { offsets: [id("fixture/x"), id("fixture/y")], directions: [X, Y] }),
            ],
        );
        node("fixture/view", set.canvas(group).unwrap())
    }

    fn decode(view: &Node) -> ManipulationSet {
        let NodeKind::Canvas { data, fallback, .. } = &view.kind else { panic!("expected direct input") };
        ManipulationSet::decode(data, fallback).unwrap()
    }

    fn epoch() -> InstanceEpoch {
        InstanceEpoch { module: "fixture".into(), instance: 1 }
    }

    fn intent(key: &str, act: Act, phase: Phase) -> Intent {
        Intent { node: id(key), instance: epoch(), act, phase }
    }

    fn edit(event: Edit) -> Intent {
        event.intent(epoch(), id("fixture/view")).unwrap()
    }

    fn reduce(args: &mut Arguments, values: &[(NodeId, ValueData)]) -> Result<(), String> {
        match values {
            [(field, ValueData::Length(n))] if field == &id("fixture/depth") => args.depth = *n,
            [(field, ValueData::Angle(n))] if field == &id("fixture/angle") => args.angle = *n,
            [(field, ValueData::Length(n))] if field == &id("fixture/x") => args.offsets[0] = *n,
            [(field, ValueData::Length(n))] if field == &id("fixture/y") => args.offsets[1] = *n,
            [(x, ValueData::Length(u)), (y, ValueData::Length(v))] if x == &id("fixture/x") && y == &id("fixture/y") => args.offsets = [*u, *v],
            _ => return Err("unrecognised edit".into()),
        }
        Ok(())
    }

    // Only the document boundary is synthetic. The host cannot mutate the
    // draft, apply a command, or manufacture a preview without dispatch.
    struct Tool {
        session: EditSession<Arguments>,
        commands: Vec<Arguments>,
        history: Vec<Arguments>,
        model: Arguments,
    }

    struct Panel(ModuleId);

    impl Module<Tool> for Panel {
        fn id(&self) -> &ModuleId {
            &self.0
        }

        fn role(&self) -> Role {
            Role::ToolPanel
        }

        fn instance(&self) -> InstanceEpoch {
            epoch()
        }

        fn describe(&self, cx: &Tool) -> Node {
            let view = canvas(*cx.session.draft(), cx.session.revision(), cx.session.attempt_revision());
            node("fixture", NodeKind::FocusScope { children: vec![view, action("fixture/apply")] })
        }

        fn handle(&mut self, _: &mut Tool, _: Intent) -> Outcome {
            panic!("expected a host-stamped event")
        }

        fn handle_from(&mut self, cx: &mut Tool, host: HostInstance, input: Intent) -> Result<Outcome, Rejection> {
            match (input.node.as_str(), input.phase, &input.act) {
                ("fixture/apply", Phase::Commit, Act::Activate) if cx.session.can_apply() => {
                    cx.history.push(cx.model);
                    cx.model = *cx.session.draft();
                    cx.commands.push(cx.model);
                    Ok(Outcome { undo: UndoClass::Document, effects: vec![Effect::Close] })
                }
                ("fixture/x" | "fixture/y", _, _) | (_, _, Act::Activate) => {
                    let pair = pair(*cx.session.draft());
                    cx.session.handle_pair(host, input, pair, reduce)
                }
                _ => cx.session.handle(host, input, reduce),
            }
        }
    }

    fn caps(source: InputSource) -> HostCaps {
        use InputSource::*;
        let (screen, dimensions, pointer_precision, hover, text_entry) = match source {
            Mouse | Pen => (Screen::Desktop, Dimensions::Flat, PointerPrecision::Fine, true, TextEntry::Cheap),
            Finger => (Screen::Tablet, Dimensions::Flat, PointerPrecision::Coarse, false, TextEntry::Costly),
            Ray | Hands => (Screen::Room, Dimensions::Spatial, PointerPrecision::Coarse, false, TextEntry::None),
            Keyboard | Agent => (Screen::Desktop, Dimensions::Flat, PointerPrecision::Fine, false, TextEntry::Cheap),
        };
        let mut producible = BTreeSet::from([ActKind::Activate, ActKind::Set]);
        if !matches!(source, Keyboard | Agent) {
            producible.insert(ActKind::Canvas);
        }
        HostCaps { inputs: BTreeSet::from([source]), hover, pointer_precision, text_entry, producible, dimensions, screen }
    }

    struct Profile {
        source: InputSource,
        version: Option<u16>,
        view: Option<Node>,
        pending: Vec<Intent>,
        effects: Vec<Effect>,
    }

    impl Host for Profile {
        fn caps(&self) -> HostCaps {
            caps(self.source)
        }

        fn present(&mut self, frame: &Frame, sink: &IntentSink) {
            let projected = frame.modules[0].root.for_manipulation_version(self.version);
            let NodeKind::FocusScope { children } = &projected.kind else { panic!("expected panel") };
            if self.version.is_none() {
                assert!(matches!(children[0].kind, NodeKind::Group { .. }));
            }
            self.view = Some(children[0].clone());
            let caps = self.caps();
            for input in self.pending.drain(..) {
                assert!(caps.producible.contains(&input.act.kind()));
                if self.version.is_none() {
                    assert!(!matches!(input.act, Act::Canvas(_)));
                }
                sink.post(input).unwrap();
            }
        }

        fn apply_effects(&mut self, effects: &[(ModuleId, Effect)]) {
            self.effects.extend(effects.iter().map(|(_, effect)| effect.clone()));
        }
    }

    fn fallback_children(view: &Node) -> &[Node] {
        let fields = match &view.kind {
            NodeKind::Canvas { fallback, .. } => fallback.as_ref(),
            NodeKind::Group { children, .. } => {
                let [fields] = children.as_slice() else { panic!("expected one projected group") };
                assert_eq!(fields.id, id("fixture/fields"));
                fields
            }
            _ => panic!("missing manipulation or projected group"),
        };
        let NodeKind::Group { children, .. } = &fields.kind else { panic!("missing semantic route") };
        children
    }

    fn field<'a>(view: &'a Node, key: &str) -> &'a ValueNode {
        let field = fallback_children(view).iter().find(|f| f.id == id(key)).unwrap();
        let NodeKind::Value(value) = &field.kind else { panic!("missing field") };
        assert_eq!(value.availability, Availability::Enabled);
        value
    }

    #[derive(Clone, Copy, Debug)]
    enum Study {
        Depth,
        Angle,
        Pair,
    }

    impl Study {
        fn direct(self, view: &Node, source: InputSource, dense: bool) -> (Vec<Intent>, Edit) {
            let set = decode(view);
            let quantity = |key| match field(view, key).value {
                ValueData::Length(n) | ValueData::Angle(n) => n,
                _ => panic!("missing quantity"),
            };
            let (operation, initial, grab, mid, end, snap) = match self {
                Self::Depth => ("fixture/span", Candidate::Span(quantity("fixture/depth")), [13.0, 1.0], [16.0, 1.0], [19.0, 1.0], Snap::Free),
                Self::Angle => {
                    ("fixture/turn", Candidate::Turn(quantity("fixture/angle")), [1.0, 0.0], [1.0, 1.0], [0.0, 1.0], Snap::Step(FRAC_PI_2 / 2.0))
                }
                Self::Pair => (
                    "fixture/plane",
                    Candidate::Translate([quantity("fixture/x"), quantity("fixture/y")]),
                    [3.0, 1.0],
                    [1.0, 3.0],
                    [-2.0, 6.0],
                    Snap::Free,
                ),
            };
            let sample = |[x, y]: [f64; 2]| match source {
                InputSource::Hands => Sample::Point([x, y, 0.0]),
                InputSource::Mouse | InputSource::Pen | InputSource::Finger | InputSource::Ray => ray(x, y),
                InputSource::Keyboard | InputSource::Agent => panic!("no spatial sample"),
            };
            let capture = Capture { id: 2, revision: field(view, "fixture/depth").revision };
            let mut resolver = Resolver::begin(&set, &id(operation), initial, sample(grab)).unwrap();
            let mut inputs = vec![edit(Edit::Begin { operation: id(operation), capture })];
            if dense {
                let value = resolver.resolve(sample(mid), snap).unwrap();
                inputs.push(edit(Edit::Update { capture, sequence: 1, value }));
            }
            let value = resolver.resolve(sample(end), snap).unwrap();
            inputs.push(edit(Edit::Update { capture, sequence: 2, value: value.clone() }));
            (inputs, Edit::Commit { capture, sequence: 3, value })
        }

        fn script(self, host: &Profile, route: Route, dense: bool, cancel: bool) -> (Vec<Intent>, Intent) {
            let view = host.view.as_ref().unwrap();
            match route {
                Route::Direct => {
                    let (inputs, commit) = self.direct(view, host.source, dense);
                    let Edit::Commit { capture, .. } = commit else { panic!("missing final candidate") };
                    (inputs, edit(if cancel { Edit::Cancel { capture } } else { commit }))
                }
                Route::ExactOnly(_) => {
                    let live = |key, value| {
                        let revision = field(view, key).revision;
                        intent(key, Act::SetAt { revision, value }, Phase::Live)
                    };
                    let phase = if cancel { Phase::Cancel } else { Phase::Commit };
                    match self {
                        Self::Depth | Self::Angle => {
                            let mut entry = match self {
                                Self::Depth => live("fixture/depth", ValueData::Length(END.depth)),
                                Self::Angle => live("fixture/angle", ValueData::Angle(END.angle)),
                                Self::Pair => unreachable!(),
                            };
                            let inputs = vec![entry.clone()];
                            entry.phase = phase;
                            (inputs, entry)
                        }
                        Self::Pair => {
                            let inputs =
                                vec![live("fixture/x", ValueData::Length(END.offsets[0])), live("fixture/y", ValueData::Length(END.offsets[1]))];
                            let action = if cancel { "fixture/cancel_pair" } else { "fixture/accept_pair" };
                            let button = fallback_children(view).iter().find(|child| {
                                matches!(&child.kind, NodeKind::Action(Action { action: ActionRef::Command { id, .. }, .. }) if id == action)
                            }).unwrap();
                            (inputs, intent(button.id.as_str(), Act::Activate, Phase::Commit))
                        }
                    }
                }
                Route::Unsupported(reason) => panic!("unsupported fixture route: {reason:?}"),
            }
        }
    }

    fn dispatch(rt: &mut Runtime<Tool>, cx: &mut Tool, host: &mut Profile, inputs: Vec<Intent>, apply: bool) {
        let count = inputs.len();
        host.pending = inputs;
        let result = rt.frame(cx, host);
        assert!(result.invalid.is_empty(), "{:?}", result.invalid);
        assert_eq!(result.handled, count, "{:?}", result.outcomes);
        assert_eq!(result.undo.len(), count);
        let class = if apply { UndoClass::Document } else { UndoClass::None };
        assert!(result.undo.iter().all(|(_, reported)| *reported == class));
    }

    fn exercise(source: InputSource, version: Option<u16>, dense: bool) {
        let view = canvas(START, 1, 1);
        let mut cx = Tool { session: EditSession::new(epoch(), &view, START).unwrap(), commands: vec![], history: vec![], model: START };
        let mut runtime = Runtime::new();
        let module = ModuleId::new("fixture").unwrap();
        runtime.visible.insert(module.clone());
        runtime.register(Box::new(Panel(module)));
        let mut host = Profile { source, version, view: None, pending: vec![], effects: vec![] };
        dispatch(&mut runtime, &mut cx, &mut host, vec![], false);
        let set = decode(&view);
        let exact = ExactRoutes { set_at: true, canvas: &view, pairs: &[pair(START)], attempt_revision: 1 };
        let coverage = report(&set, &host.caps(), version, exact, |motion| match motion {
            Motion::Span { .. } | Motion::Turn { .. } | Motion::Translate { .. } => true,
            Motion::Surface(_) => false,
        });
        let spatial = version == Some(VERSION) && !matches!(source, InputSource::Keyboard | InputSource::Agent);
        assert_eq!(coverage.all_direct(), spatial);
        assert_eq!(coverage.operations.len(), 3);
        if !dense {
            println!("simulated {source:?}, version {version:?}: {:?}", coverage.operations);
        }
        let mut expected = START;
        for (study, (_, route)) in [Study::Depth, Study::Angle, Study::Pair].into_iter().zip(coverage.operations) {
            let before = expected;
            match study {
                Study::Depth => expected.depth = END.depth,
                Study::Angle => expected.angle = END.angle,
                Study::Pair => expected.offsets = END.offsets,
            }
            for cancel in [true, false] {
                let (events, finish) = study.script(&host, route, dense, cancel);
                if dense {
                    for event in events {
                        dispatch(&mut runtime, &mut cx, &mut host, vec![event], false);
                    }
                } else {
                    dispatch(&mut runtime, &mut cx, &mut host, events, false);
                }
                let preview = cx.session.preview().unwrap().clone();
                assert_eq!(*cx.session.draft(), expected);
                assert!(!cx.session.can_apply());
                dispatch(&mut runtime, &mut cx, &mut host, vec![finish], false);
                assert_eq!(*cx.session.draft(), if cancel { before } else { expected });
                assert!(!cx.session.accepts_preview(&preview));
                assert!(cx.session.can_apply());
                assert_eq!(cx.model, START);
                assert!(cx.history.is_empty() && cx.commands.is_empty());
            }
        }
        assert!(host.effects.contains(&Effect::WakeAfter { ms: 0 }));
        dispatch(&mut runtime, &mut cx, &mut host, vec![intent("fixture/apply", Act::Activate, Phase::Commit)], true);
        assert_eq!(host.effects.last(), Some(&Effect::Close));
        assert_eq!(cx.commands, [END]);
        assert_eq!(cx.model, END);
        cx.model = cx.history.pop().unwrap();
        assert_eq!(cx.model, START);
        assert!(cx.history.is_empty());
    }

    #[test]
    fn seven_profiles_and_a_legacy_host_replay_the_same_tool() {
        use InputSource::*;
        for dense in [false, true] {
            for source in [Mouse, Finger, Pen, Ray, Hands, Keyboard, Agent] {
                exercise(source, Some(VERSION), dense);
            }
            exercise(Mouse, None, dense);
        }
    }

    #[test]
    fn exact_routes_require_revision_support_and_current_pair_actions() {
        let mut view = canvas(START, 1, 1);
        let host = caps(InputSource::Mouse);
        let check = |view: &Node, attempt_revision, set_at, expected| {
            let set = decode(view);
            let exact = ExactRoutes { set_at, canvas: view, pairs: &[pair(START)], attempt_revision };
            let coverage = report(&set, &host, Some(VERSION), exact, |_| true);
            assert_eq!(coverage.operations[2].1, expected);
            assert_eq!(coverage.operations[0].1, if set_at { Route::Direct } else { Route::Unsupported(Reason::NoSetAt) });
        };
        check(&view, 1, false, Route::Unsupported(Reason::NoSetAt));
        check(&view, 2, true, Route::Unsupported(Reason::NoPairActions));
        check(&view, 1, true, Route::Direct);
        let NodeKind::Canvas { fallback, .. } = &mut view.kind else { unreachable!() };
        let NodeKind::Group { children, .. } = &mut fallback.kind else { unreachable!() };
        children.pop();
        check(&view, 1, true, Route::Unsupported(Reason::NoPairActions));
    }

    #[test]
    fn surface_support_requires_revisioned_input_and_current_actions() {
        use solidcraft_ui_intent::manipulation::{SURFACE_VERSION, surface};
        let view = canvas(START, 1, 1);
        let pair = pair(START);
        let mut set = decode(&view);
        // Reuse the fallback action pair to exercise capability reporting
        // independently of the Surface schema validation fixture.
        set.version = SURFACE_VERSION;
        set.operations[2].motion = Motion::Surface(Box::new(surface::Motion {
            binding: surface::Binding {
                support: id("fixture/support"),
                coordinates: [id("fixture/x"), id("fixture/y"), id("fixture/z")],
                accept: pair.accept.clone(),
                cancel: pair.cancel.clone(),
            },
            recipe: surface::Recipe {
                version: surface::VERSION,
                revision: surface::Revision { instance: epoch(), draft: 1, model: 1 },
                support: surface::Support { occurrence: id("body/one"), face: id("body/top") },
                attachment: None,
                turn: None,
                span: None,
            },
            transitions: vec![],
        }));
        let host = caps(InputSource::Mouse);
        let route = |version, set_at, attempt_revision| {
            let exact = ExactRoutes { set_at, canvas: &view, pairs: &[], attempt_revision };
            report(&set, &host, version, exact, |_| true).operations[2].1
        };
        assert_eq!(route(Some(1), true, 1), Route::ExactOnly(Reason::Version));
        assert_eq!(route(Some(1), false, 1), Route::Unsupported(Reason::NoSetAt));
        assert_eq!(route(Some(SURFACE_VERSION), false, 1), Route::Unsupported(Reason::NoSetAt));
        assert_eq!(route(Some(SURFACE_VERSION), true, 2), Route::Unsupported(Reason::NoSurfaceActions));
        assert_eq!(route(Some(SURFACE_VERSION), true, 1), Route::Direct);
    }

    #[test]
    fn unsupported_operations_and_fallbacks_never_count_as_full_spatial_support() {
        let view = canvas(START, 1, 1);
        let set = decode(&view);
        let exact = ExactRoutes { set_at: true, canvas: &view, pairs: &[pair(START)], attempt_revision: 1 };
        let mut host = caps(InputSource::Finger);
        assert!(!host.hover);
        assert_eq!(host.pointer_precision, PointerPrecision::Coarse);
        let partial = report(&set, &host, Some(VERSION), exact, |motion| match motion {
            Motion::Span { .. } | Motion::Turn { .. } => true,
            Motion::Surface(_) | Motion::Translate { .. } => false,
        });
        assert!(!partial.all_direct());
        assert_eq!(partial.operations[2], (&id("fixture/plane"), Route::ExactOnly(Reason::MissingPresenter)));
        for version in [None, Some(solidcraft_ui_intent::manipulation::SURFACE_VERSION + 1)] {
            let legacy = report(&set, &host, version, exact, |_| true);
            assert!(legacy.operations.iter().all(|(_, route)| *route == Route::ExactOnly(Reason::Version)));
            assert!(!legacy.all_direct());
        }
        host.producible.remove(&ActKind::Canvas);
        let fallback = report(&set, &host, Some(VERSION), exact, |_| true);
        assert!(fallback.operations.iter().all(|(_, route)| *route == Route::ExactOnly(Reason::NoCanvas)));
        host.producible.remove(&ActKind::Set);
        let missing = report(&set, &host, Some(VERSION), exact, |_| true);
        assert!(missing.operations.iter().all(|(_, route)| *route == Route::Unsupported(Reason::NoSet)));
        assert!(!missing.all_direct());
        host.producible.insert(ActKind::Set);
        host.producible.remove(&ActKind::Activate);
        let no_actions = report(&set, &host, Some(VERSION), exact, |_| true);
        assert!(no_actions.operations.iter().all(|(_, route)| *route == Route::Unsupported(Reason::NoActivation)));
        host.inputs.clear();
        let no_input = report(&set, &host, Some(VERSION), exact, |_| true);
        assert!(no_input.operations.iter().all(|(_, route)| *route == Route::Unsupported(Reason::NoInput)));
    }
}

#[test]
fn endpoint_mapping_snaps_absolute_spans_and_rechecks_face_limits() {
    use solidcraft_manipulation::SpanMap;
    let mut set = description(Motion::Span { length: id("a"), direction: X });
    set.bindings[0].max = Some(20.);
    let r = Resolver::begin(&set, &id("edit"), Candidate::Span(12.), ray(6., 0.)).unwrap();
    let map = SpanMap::new(0.5, 10.25).unwrap();
    let sample = ray(8.9, 0.);
    let resolve = |snap, target| r.resolve_endpoint(sample, map, snap, |_| target);
    assert_eq!(resolve(Snap::Step(1.), None), Ok(Candidate::Span(17.5)));
    assert_eq!(resolve(Snap::Step(1.), Some(19.25)), Ok(Candidate::Span(18.)));
    assert_eq!(resolve(Snap::Step(1.), Some(22.)), Err(InvalidSnap));
    assert_eq!(resolve(Snap::Step(1.), Some(f64::NAN)), Err(InvalidSnap));
    let Candidate::Span(n) = resolve(Snap::Free, Some(22.)).unwrap() else { panic!() };
    close(n, 17.8);
    assert_eq!(resolve(Snap::Targets { values: &[18.], tolerance: 0.25 }, None), Ok(Candidate::Span(18.)));
    for step in [0., -1., 1e-30, f64::INFINITY, f64::NAN] {
        assert_eq!(resolve(Snap::Step(step), Some(19.25)), Err(InvalidSnap));
    }
}

#[test]
fn endpoint_mapping_rounds_sweeps_inwards_without_advancing_on_invalid_steps() {
    let mut set = description(Motion::Turn { angle: id("angle"), axis: Z, domain: TurnDomain::Sweep });
    set.bindings[2].max = Some(1.7);
    let mut r = Resolver::begin(&set, &id("edit"), Candidate::Turn(0.25), Sample::Point(X)).unwrap();
    for step in [0., -1., 1e-30, f64::INFINITY, f64::NAN] {
        assert_eq!(r.resolve_sweep(Sample::Point(Y), Snap::Step(step)), Err(InvalidSnap));
    }
    assert_eq!(r.resolve_sweep(Sample::Point([0., -1., 0.]), Snap::Step(1.)), Ok(Candidate::Turn(-1.)));
    let mut r = Resolver::begin(&set, &id("edit"), Candidate::Turn(0.25), Sample::Point(X)).unwrap();
    assert_eq!(r.resolve_sweep(Sample::Point(Y), Snap::Step(1.)), Ok(Candidate::Turn(1.)));
}

#[test]
fn dial_steps_snap_absolute_values_through_a_revolution_and_reverse() {
    let mut dial = turn(TurnDomain::Accumulated, TAU + 0.2, Sample::Point(X));
    let step = Snap::Step(FRAC_PI_2);
    for (point, quarter) in [(Y, 1.), (X, 0.), ([0., -1., 0.], -1.)] {
        let Candidate::Turn(value) = dial.resolve_sweep(Sample::Point(point), step).unwrap() else { panic!() };
        close(value, TAU + quarter * FRAC_PI_2);
    }
    let mut wrapped = turn(TurnDomain::Orientation, 0., Sample::Point(X));
    assert_eq!(wrapped.resolve_sweep(Sample::Point(Y), step), Err(InvalidOperation));
}

#[test]
fn dial_restores_an_off_grid_start_but_commits_a_full_revolution() {
    let initial = 12f64.to_radians();
    let mut dial = turn(TurnDomain::Accumulated, initial, Sample::Point(X));
    let step = Snap::Step(5f64.to_radians());
    for point in [Y, [-1., 0., 0.], Y] {
        dial.resolve_dial(Sample::Point(point), step).unwrap();
    }
    assert_eq!(dial.resolve_dial(Sample::Point(X), step), Ok(Candidate::Turn(initial)));
    for point in [Y, [-1., 0., 0.], [0., -1., 0.]] {
        dial.resolve_dial(Sample::Point(point), step).unwrap();
    }
    let Candidate::Turn(value) = dial.resolve_dial(Sample::Point(X), step).unwrap() else { panic!() };
    close(value, 370f64.to_radians());
}

#[test]
fn orientation_targets_preserve_both_authored_seam_values() {
    let mut set = description(Motion::Turn { angle: id("angle"), axis: Z, domain: TurnDomain::Orientation });
    set.bindings[2].min = Some(-PI);
    set.bindings[2].max = Some(PI);
    let at = Sample::Point(X);
    let mut resolver = Resolver::begin(&set, &id("edit"), Candidate::Turn(PI), at).unwrap();
    for (target, wanted) in [(0., PI), (PI, PI), (-PI, -PI)] {
        let snap = Snap::Targets { values: &[target], tolerance: 0.01 };
        assert_eq!(resolver.resolve(at, snap), Ok(Candidate::Turn(wanted)));
    }
}

#[test]
fn dial_restores_a_grab_without_a_legal_grid_tick() {
    let mut set = description(Motion::Turn { angle: id("angle"), axis: Z, domain: TurnDomain::Accumulated });
    set.bindings[2].min = Some(0.21);
    set.bindings[2].max = Some(0.22);
    let at = Sample::Point(X);
    let initial = Candidate::Turn(0.215);
    let mut resolver = Resolver::begin(&set, &id("edit"), initial.clone(), at).unwrap();
    assert_eq!(resolver.resolve_dial(at, Snap::Step(0.)), Err(InvalidSnap));
    assert_eq!(resolver.resolve_dial(Sample::Point(Y), Snap::Step(0.1)), Err(InvalidSnap));
    assert_eq!(resolver.resolve_dial(at, Snap::Step(0.1)), Ok(initial));
}

mod surface_conformance {
    use super::*;
    use solidcraft_kernel::query::Query;
    use solidcraft_manipulation::surface::{EvaluatedFace, resolve};
    use solidcraft_ui_intent::InstanceEpoch;
    use solidcraft_ui_intent::manipulation::surface::{Heading, Recipe, Revision, Span, Support, Turn, VERSION};

    fn recipe() -> Recipe {
        Recipe {
            version: VERSION,
            revision: Revision { instance: InstanceEpoch { module: "tool".into(), instance: 1 }, draft: 2, model: 3 },
            support: Support { occurrence: id("assembly/occurrence"), face: id("box/top") },
            attachment: None,
            turn: Some(Turn::Indexed { radians: vec![0.0, FRAC_PI_2, PI, 3.0 * FRAC_PI_2] }),
            span: Some(Span { min_mm: 0.1, max_mm: 50.0 }),
        }
    }

    fn box_body() -> solidcraft_kernel::Body {
        solidcraft_kernel::box_solid([0., 0., 0.].into(), [4., 4., 4.].into()).unwrap()
    }

    fn on_face(body: &solidcraft_kernel::Body, point: Triple) -> usize {
        let query = Query::of(body);
        let faces = query.faces_at(point.into(), query.tolerance());
        assert_eq!(faces.len(), 1);
        faces[0].1
    }

    #[test]
    fn ray_point_and_exact_hosts_resolve_the_same_absolute_placement() {
        let recipe = recipe();
        let body = box_body();
        let at = [2.0, 3.0, 4.0];
        let face = on_face(&body, at);
        let evaluated = EvaluatedFace { revision: &recipe.revision, support: &recipe.support, body: &body, face, attachment: None };
        let heading = Some(Heading::Index(3));
        let expected = resolve(&recipe, &evaluated, Sample::Point(at), heading, Some(12.0)).unwrap();
        for (host, sample) in [
            ("mouse", ray(2., 3.)),
            ("touch", Sample::Ray { origin: [2., 3., 20.], direction: [0., 0., -1.] }),
            ("pen", Sample::Ray { origin: [1., 3., 5.], direction: [1., 0., -1.] }),
            ("controller", ray(2., 3.)),
            ("near hand", Sample::Point(at)),
            ("keyboard fallback", Sample::Point(at)),
            ("agent exact entry", Sample::Point(at)),
        ] {
            // An intervening valid preview cannot change the final absolute placement.
            resolve(&recipe, &evaluated, Sample::Point([1., 1., 4.]), heading, Some(10.0)).unwrap();
            let actual = resolve(&recipe, &evaluated, sample, heading, Some(12.0)).unwrap_or_else(|err| panic!("{host}: {err}"));
            for (a, b) in actual.point_mm.into_iter().zip(expected.point_mm) {
                close(a, b);
            }
            for (a, b) in actual.uv.into_iter().zip(expected.uv) {
                close(a, b);
            }
            assert_eq!(actual.normal, Z);
            assert_eq!(actual.heading, heading);
            assert_eq!(actual.span_mm, Some(12.0));
            assert_eq!(actual.support, recipe.support);
        }
    }

    #[test]
    fn face_reselection_preserves_the_named_attachment_at_a_shared_edge() {
        let mut recipe = recipe();
        recipe.attachment = Some(id("sketch/corner"));
        let body = box_body();
        let edge = [4.0, 2.0, 4.0];
        let top = on_face(&body, [2., 2., 4.]);
        let side = on_face(&body, [4., 2., 2.]);
        let mut revision = recipe.revision.clone();
        revision.draft += 1;
        let support = Support { face: id("box/right"), ..recipe.support.clone() };
        let next = recipe.reselect(revision, support).unwrap();
        let mut evaluated = EvaluatedFace {
            revision: &recipe.revision,
            support: &recipe.support,
            body: &body,
            face: top,
            attachment: recipe.attachment.as_ref().map(|id| (id, edge)),
        };
        let heading = Some(Heading::Index(1));
        let old = resolve(&recipe, &evaluated, ray(5., 2.), heading, Some(7.)).unwrap();
        evaluated.revision = &next.revision;
        evaluated.support = &next.support;
        evaluated.face = side;
        let new = resolve(&next, &evaluated, ray(5., 2.), heading, Some(7.)).unwrap();
        assert_eq!(new.point_mm, old.point_mm);
        assert_eq!(new.attachment, old.attachment);
        assert_eq!(new.normal, X);
        assert_eq!(new.heading, old.heading);
        assert_eq!(resolve(&recipe, &evaluated, ray(5., 2.), heading, Some(7.)), Err(InvalidOperation));
        evaluated.attachment = next.attachment.as_ref().map(|id| (id, [2., 2., 4.]));
        assert_eq!(resolve(&next, &evaluated, ray(5., 2.), heading, Some(7.)), Err(Unavailable));
    }

    #[test]
    fn support_transfer_keeps_one_candidate_across_ray_and_exact_hosts() {
        use solidcraft_manipulation::surface::{Face, Scene};
        use solidcraft_ui_intent::manipulation::surface::{Binding, Motion};

        let mut recipe = recipe();
        let attachment = id("sketch/corner");
        let edge = [4., 2., 4.];
        recipe.attachment = Some(attachment.clone());
        let next = Support { face: id("box/right"), ..recipe.support.clone() };
        let motion = Motion {
            binding: Binding {
                support: id("tool/support"),
                coordinates: [id("tool/x"), id("tool/y"), id("tool/z")],
                accept: id("tool/accept"),
                cancel: id("tool/cancel"),
            },
            transitions: vec![next],
            recipe,
        };
        let body = box_body();
        let top = on_face(&body, [2., 2., 4.]);
        let side = on_face(&body, [4., 2., 2.]);
        let mut scene = Scene {
            revision: motion.recipe.revision.clone(),
            faces: vec![
                Some(Face { support: motion.recipe.support.clone(), body: body.clone(), index: top }),
                Some(Face { support: motion.transitions[0].clone(), body, index: side }),
            ],
            attachment: Some((attachment, edge)),
            heading: Some(Heading::Index(1)),
            span_mm: Some(7.),
        };
        let on_side = Sample::Ray { origin: [8., 2., 2.], direction: [-1., 0., 0.] };
        let before = scene.location(&motion, ray(2., 2.), None).unwrap();
        let after = scene.location(&motion, on_side, None).unwrap();
        assert_eq!((before.support, after.support), (0, 1));
        for (a, b) in before.point_mm.into_iter().zip(after.point_mm) {
            close(a, b);
        }
        let exact = scene.location(&motion, Sample::Point(edge), Some(1)).unwrap();
        assert_eq!(after, exact);
        assert!(scene.location(&motion, Sample::Point(edge), Some(2)).is_err());
        let (placement, tangent) = scene.placement(&motion, &after, Some((edge, X)), |_| Some(edge)).unwrap();
        assert_eq!(placement.normal, X);
        for (a, b) in tangent.unwrap().into_iter().zip([0., 0., -1.]) {
            close(a, b);
        }
        let unsnapped = scene.drag_location(&motion, ray(2., 2.), None).unwrap();
        assert_eq!(unsnapped.attachment, None);
        let attachment = solidcraft_ui_intent::manipulation::surface::sketch_point_attachment(42, "corner").unwrap();
        let acquired = scene.drag_location(&motion, ray(2., 2.), Some((&attachment, edge))).unwrap();
        assert_eq!(acquired.attachment.as_ref(), Some(&attachment));
        let crossed = scene.drag_location(&motion, on_side, Some((&attachment, edge))).unwrap();
        assert_eq!(crossed.support, 1);
        assert_eq!(crossed.attachment, acquired.attachment);
        assert_eq!(crossed.point_mm, acquired.point_mm);
        assert!(scene.placement(&motion, &crossed, None, |_| None).is_err());
        assert!(scene.placement(&motion, &crossed, None, |_| Some([4., 3., 4.])).is_err());
        assert_eq!(scene.drag_location(&motion, on_side, Some((&attachment, [2., 2., 4.]))), Err(Unavailable));
        assert_eq!(scene.drag_location(&motion, on_side, None).unwrap().attachment, None);
        scene.revision.model += 1;
        assert_eq!(scene.location(&motion, on_side, None), Err(InvalidOperation));
    }

    #[test]
    fn refuses_illegal_turns_trim_misses_and_inactive_spans() {
        let mut recipe = recipe();
        let body = box_body();
        let at = Sample::Point([2., 2., 4.]);
        let revision = recipe.revision.clone();
        let support = recipe.support.clone();
        let face = on_face(&body, [2., 2., 4.]);
        let evaluated = EvaluatedFace { revision: &revision, support: &support, body: &body, face, attachment: None };
        for bad in [None, Some(Heading::Radians(0.0)), Some(Heading::Index(4))] {
            assert_eq!(resolve(&recipe, &evaluated, at, bad, Some(1.)), Err(InvalidOperation));
        }
        let heading = Some(Heading::Index(0));
        assert_eq!(resolve(&recipe, &evaluated, ray(5., 2.), heading, Some(1.)), Err(Unavailable));
        assert_eq!(resolve(&recipe, &evaluated, Sample::Point([5., 2., 4.]), heading, Some(1.)), Err(Unavailable));
        assert_eq!(resolve(&recipe, &evaluated, Sample::Point([f64::NAN, 2., 4.]), heading, Some(1.)), Err(NonFinite));
        recipe.span = None;
        recipe.turn = None;
        assert_eq!(resolve(&recipe, &evaluated, at, None, Some(1.)), Err(InvalidOperation));
        assert_eq!(resolve(&recipe, &evaluated, at, heading, None), Err(InvalidOperation));
        assert!(resolve(&recipe, &evaluated, at, None, None).is_ok());
        recipe.version += 1;
        assert_eq!(resolve(&recipe, &evaluated, at, None, None), Err(InvalidOperation));
    }

    #[test]
    fn curved_support_uses_the_local_normal_and_current_occurrence() {
        let mut recipe = recipe();
        recipe.turn = None;
        recipe.span = None;
        let body = solidcraft_kernel::cylinder([0., 0., 0.].into(), Z.into(), 2., 4.).unwrap();
        let point = [0., 2., 2.];
        let face = on_face(&body, point);
        let mut evaluated = EvaluatedFace { revision: &recipe.revision, support: &recipe.support, body: &body, face, attachment: None };
        let exact = resolve(&recipe, &evaluated, Sample::Point(point), None, None).unwrap();
        let ray = Sample::Ray { origin: [0., 8., 2.], direction: [0., -1., 0.] };
        let spatial = resolve(&recipe, &evaluated, ray, None, None).unwrap();
        for ((reported, wanted), picked) in exact.normal.into_iter().zip(Y).zip(spatial.normal) {
            close(reported, wanted);
            close(picked, wanted);
        }
        let other = Support { occurrence: id("assembly/another-occurrence"), ..recipe.support.clone() };
        evaluated.support = &other;
        assert_eq!(resolve(&recipe, &evaluated, ray, None, None), Err(InvalidOperation));
    }
}
