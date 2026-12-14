//! A host outside SolidCraft places one floating card: drag it by moving its floating rect,
//! dock it on the right, then restore the saved layout value into a fresh service.
use std::collections::BTreeSet;

use solidcraft_panel_layout::*;

type TestResult = PanelResult<()>;

const CARD: &str = "host.card";
const CAPACITY: LogicalRect = LogicalRect { origin: Point { x: 0.0, y: 0.0 }, size: Size { width: 1000.0, height: 800.0 } };
const CHROME: f32 = 24.0;

fn registry() -> PanelResult<PanelRegistry> {
    let mut registry = PanelRegistry::default();
    let allowed_zones: BTreeSet<Zone> = [Zone::Left, Zone::Right, Zone::Floating].into_iter().collect();
    registry.register(PanelSpec {
        kind: PanelKind::new(CARD)?,
        title_key: "host.card.title".into(),
        icon: "card".into(),
        allowed_zones,
        default_zone: Zone::Floating,
        min_size: Size { width: 160.0, height: 120.0 },
        default_size: Size { width: 280.0, height: 240.0 },
        max_size: Size { width: 1200.0, height: 1200.0 },
        edge_rule: EdgeRule::None,
        surface: PanelSurface::FollowZone,
        features: PanelFeatures::default(),
        side_height_policy: SideHeightPolicy::Content,
        fixed_bottom_height: None,
        bottom_always_open: false,
        header_actions: Vec::new(),
        text_heavy: false,
    })?;
    Ok(registry)
}

fn new_service(layout: Layout) -> PanelResult<LayoutService> {
    LayoutService::new(registry()?, layout, HostCapabilities { native_windows: false, persistence: true, max_native_hosts: 0 })
}

fn apply(service: &mut LayoutService, mutations: Vec<Mutation>) -> PanelResult<LayoutReply> {
    service.dispatch(LayoutAction::Apply { expected_revision: None, mutations })
}

/// The card's outer rect and zone in the resolved geometry of the current layout.
fn card_placement(service: &LayoutService) -> PanelResult<(Zone, LogicalRect)> {
    let resolved = resolve_geometry(service, CAPACITY, Direction::Ltr, CHROME)?;
    let card = resolved.panels.iter().find(|panel| panel.instance.0 == "card.one").ok_or_else(|| error(Rule::MissingTarget, "card not presented"))?;
    Ok((card.zone, card.outer))
}

#[test]
fn plugin_workspace_ids_are_scoped_bounded_and_round_trip() -> TestResult {
    let longest = format!("plugin:{}/{}", "a".repeat(MAX_ID_BYTES), "b".repeat(MAX_ID_BYTES));
    assert_eq!(longest.len(), MAX_WORKSPACE_ID_BYTES);
    for value in ["host.workspace", "plugin:manufacture/cam", longest.as_str()] {
        let workspace = WorkspaceId::new(value)?;
        let layout = Layout::empty(workspace.clone());
        let registry = registry()?;
        let encoded = encode(&LayoutEnvelope::new(layout.clone()), &registry)?;
        let decoded = decode_retained(&encoded, &registry, &workspace)?;
        assert_eq!(decoded.layout, layout);
    }
    for value in [
        "plugin:",
        "plugin:manufacture",
        "plugin:/cam",
        "plugin:manufacture/",
        "plugin:manufacture/cam/extra",
        "plugin:Manufacture/cam",
        "plugin:manufacture/cam space",
    ] {
        assert!(WorkspaceId::new(value).is_err(), "{value}");
    }
    assert!(WorkspaceId::new(format!("plugin:{}/cam", "a".repeat(MAX_ID_BYTES + 1))).is_err());
    assert!(WorkspaceId::new(format!("plugin:manufacture/{}", "b".repeat(MAX_ID_BYTES + 1))).is_err());
    assert!(PanelKind::new("plugin:manufacture/cam").is_err(), "only workspace identities permit a scope");
    Ok(())
}

#[test]
fn floating_card_drags_docks_right_and_restores() -> TestResult {
    let mut service = new_service(Layout::empty(WorkspaceId::new("host.workspace")?))?;
    let open = Mutation::Open {
        kind: PanelKind::new(CARD)?,
        instance: InstanceId::new("card.one")?,
        destination: Some(Destination::NewSection {
            section: SectionId::new("card.floating")?,
            index: 0,
            location: SectionLocation::Floating { origin: Point { x: 40.0, y: 40.0 } },
            size: Size { width: 280.0, height: 240.0 },
        }),
    };
    apply(&mut service, vec![open])?;
    let (zone, outer) = card_placement(&service)?;
    assert_eq!((zone, outer.origin), (Zone::Floating, Point { x: 40.0, y: 40.0 }));

    // Drag by the grip: the host reports the card's new floating origin.
    let dragged = Point { x: 100.0, y: 120.0 };
    apply(
        &mut service,
        vec![Mutation::SetFloatingRect { section: SectionId::new("card.floating")?, origin: dragged, size: Size { width: 280.0, height: 240.0 } }],
    )?;
    let (zone, outer) = card_placement(&service)?;
    assert_eq!((zone, outer.origin), (Zone::Floating, dragged));

    // Dock on the right edge.
    let dock = Mutation::Move {
        instance: InstanceId::new("card.one")?,
        destination: Destination::NewSection {
            section: SectionId::new("card.right")?,
            index: 0,
            location: SectionLocation::Dock { zone: Zone::Right },
            size: Size { width: 280.0, height: 240.0 },
        },
    };
    apply(&mut service, vec![dock])?;
    let (zone, outer) = card_placement(&service)?;
    assert_eq!(zone, Zone::Right);
    assert_eq!(outer.origin.x + outer.size.width, CAPACITY.origin.x + CAPACITY.size.width);

    // Save the layout as a value, then restore it into a fresh service.
    let saved = encode(&LayoutEnvelope::new(service.inspect().layout), &registry()?)?;
    let outcome = decode(&saved, &registry()?, &Layout::empty(WorkspaceId::new("host.workspace")?))?;
    assert!(outcome.notice.is_none());
    let restored = new_service(outcome.envelope.layout)?;
    assert_eq!(card_placement(&restored)?, (Zone::Right, outer));
    Ok(())
}

#[test]
fn tool_form_ids_are_scoped_to_their_parent_even_when_the_parent_is_closed() {
    use solidcraft_panel_layout::form::{Field, validate};

    let valid = [
        Field::section("first", "Side", true, vec![Field::hint("distance", "Depth")]),
        Field::section("second", "Side", false, vec![Field::hint("distance", "Depth")]),
    ];
    assert!(validate(&valid).is_ok());
    let duplicate = [Field::section("second", "Side", false, vec![Field::hint("depth", "A"), Field::hint("depth", "B")])];
    let reason = validate(&duplicate).expect_err("duplicate binding roles must be rejected");
    assert!(reason.contains("second") && reason.contains("depth"));
    assert!(validate(&[Field::hint("  ", "label")]).is_err());
}

#[test]
fn a_host_can_edit_a_field_by_semantic_identity_without_a_widget_or_its_label() {
    use solidcraft_panel_layout::form::{Element, Field, Numeric, validate};

    let mut start = 2.0;
    let mut end = 7.0;
    let group = Field::section(
        "extent",
        "Ausdehnung",
        true,
        vec![
            Field::numeric("start", Numeric::BoundedLength("Abstand", &mut start, "cm", 2, 0.0..=50.0, 0.1)),
            Field::numeric("end", Numeric::BoundedLength("Abstand", &mut end, "cm", 2, 0.0..=50.0, 0.1)),
        ],
    );
    let mut fields = [group];
    assert!(validate(&fields).is_ok());
    let Element::Section { children, .. } = &mut fields[0].element else { panic!("expected section") };
    let selected = children.iter_mut().find(|field| field.id == "end").expect("end field");
    let Element::Numeric(Numeric::BoundedLength(_, value, units, decimals, _, _)) = &mut selected.element else { panic!("expected length") };
    assert_eq!((*units, *decimals), ("cm", 2));
    **value = 9.0;
    assert_eq!((start, end), (2.0, 9.0));
}

#[test]
fn action_groups_reject_ambiguous_intent_targets() {
    use solidcraft_panel_layout::form::{Control, Field, validate};
    let (mut apply, mut remove) = (false, false);
    let buttons = vec![("apply", "Apply", true, &mut apply), ("apply", "Remove", true, &mut remove)];
    assert!(validate(&[Field::control("actions", Control::Actions { buttons })]).is_err());
}

#[test]
fn tool_accept_requires_a_named_action_and_an_idle_valid_draft() {
    use solidcraft_panel_layout::tool::ToolActions;
    let ready = ToolActions::confirm(true);
    assert!(ready.can_accept());
    assert!(!ToolActions { valid: false, ..ready }.can_accept());
    assert!(!ToolActions { applying: true, ..ready }.can_accept());
    assert!(!ToolActions { accept: None, ..ready }.can_accept());
    assert!(!ToolActions { accept: Some(" "), ..ready }.can_accept());
}

#[test]
fn choice_labels_remain_bound_to_their_own_targets_and_icons() {
    use solidcraft_panel_layout::form::{Control, Field, validate};
    let names = ["first", "second"];
    let mut selected = 0;
    for (targets, valid) in [(&[][..], true), (&["one", "two"][..], true), (&["one"][..], false), (&["one", "one"][..], false)] {
        assert_eq!(validate(&[Field::segments("direction", "Direction", &mut selected, &names, targets)]).is_ok(), valid);
    }
    let field = Field::control(
        "direction",
        Control::Icons { leading: None, label: "Direction", selected: &mut selected, labels: &names, icons: &["forward"], off: None },
    );
    assert!(validate(&[field]).is_err());
    let mut chosen = None;
    let field = Field::control(
        "blends",
        Control::MixedIcons { label: "Blend", options: vec![("a", "icon", String::new())], states: &[], caption: "", chosen: &mut chosen },
    );
    assert!(validate(&[field]).is_err());
}

#[test]
fn reference_cards_scope_fields_and_leading_actions_to_the_selected_object() {
    use solidcraft_panel_layout::form::{Control, Element, Field, IconAction, validate};

    let (mut hovered, mut swap) = (false, false);
    let mut corner = 1;
    let card = Field::reference_card(
        "rim:A",
        "Corner",
        "corner",
        true,
        vec![Field::control(
            "kind",
            Control::Icons {
                label: "Corner type",
                selected: &mut corner,
                labels: &["Butt", "Overlap"],
                icons: &["butt", "overlap"],
                off: None,
                leading: Some(IconAction { icon: "swap", label: "Swap sides", target: "swap", visible: true, clicked: &mut swap }),
            },
        )],
    )
    .with_card_hover(&mut hovered);
    let mut cards = [card, Field::reference_card("rim:B", "Corner", "corner", false, vec![Field::value("kind", "Corner type", "Butt")])];
    assert!(validate(&cards).is_ok());
    cards.swap(0, 1);
    let Element::ReferenceCard { children, hovered: Some(on_hover), .. } = &mut cards[1].element else { panic!("missing card") };
    let Element::Control(Control::Icons { leading: Some(action), .. }) = &mut children[0].element else { panic!("missing action") };
    *action.clicked = true;
    **on_hover = true;
    cards[0].id = cards[1].id;
    assert!(validate(&cards).is_err(), "repeated reference keys would share focus and disclosure state");
    assert!(hovered && swap);
    assert_eq!(corner, 1, "swapping sides must preserve the corner type");
}
