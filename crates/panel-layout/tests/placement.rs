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

fn side_spec(kind: &str, zones: &[Zone], min_width: f32, max_width: f32) -> PanelResult<PanelSpec> {
    Ok(PanelSpec {
        kind: PanelKind::new(kind)?,
        title_key: format!("{kind}.title"),
        icon: "card".into(),
        allowed_zones: zones.iter().copied().chain([Zone::Floating]).collect(),
        default_zone: Zone::Left,
        min_size: Size { width: min_width, height: 100.0 },
        default_size: Size { width: min_width, height: 200.0 },
        max_size: Size { width: max_width, height: 1200.0 },
        edge_rule: EdgeRule::None,
        surface: PanelSurface::FollowZone,
        features: PanelFeatures::default(),
        side_height_policy: SideHeightPolicy::Content,
        fixed_bottom_height: None,
        bottom_always_open: false,
        header_actions: Vec::new(),
        text_heavy: false,
    })
}

/// #31020: a closed panel remembers its tab group, and that group moved to the bottom strip,
/// which the panel may not use (a sole tab keeps its group's id when it moves). Reopening opens
/// the panel at its own remembered side and column, not in the other panel's column left on that
/// side, whose width bounds it cannot share.
#[test]
fn closed_panel_reopens_in_its_own_column_after_its_group_moved_where_it_may_not_dock() -> TestResult {
    let mut registry = PanelRegistry::default();
    registry.register(side_spec("host.narrow", &[Zone::Left, Zone::Right], 300.0, 400.0)?)?;
    registry.register(side_spec("host.wide", &[Zone::Left, Zone::Right], 500.0, 600.0)?)?;
    registry.register(side_spec("host.strip", &[Zone::Left, Zone::Right, Zone::Bottom], 100.0, 1200.0)?)?;
    let caps = HostCapabilities { native_windows: false, persistence: true, max_native_hosts: 0 };
    let mut service = LayoutService::new(registry, Layout::empty(WorkspaceId::new("host.workspace")?), caps)?;
    let (narrow, wide, strip) = (InstanceId::new("narrow")?, InstanceId::new("wide")?, InstanceId::new("strip")?);
    let group = SectionId::new("group")?;
    let column = ColumnId::new("narrow-column")?;
    let open = |kind: &str, instance: &InstanceId, destination: Destination| -> PanelResult<Mutation> {
        Ok(Mutation::Open { kind: PanelKind::new(kind)?, instance: instance.clone(), destination: Some(destination) })
    };
    let dock =
        |section: SectionId, zone: Zone, size: Size| Destination::NewSection { section, index: 0, location: SectionLocation::Dock { zone }, size };
    apply(&mut service, vec![open("host.wide", &wide, dock(SectionId::new("wide")?, Zone::Left, Size { width: 550.0, height: 300.0 }))?])?;
    apply(
        &mut service,
        vec![open(
            "host.strip",
            &strip,
            Destination::Relative {
                section: SectionId::new("wide")?,
                placement: RelativePlacement::BeforeColumn,
                new_section: group.clone(),
                new_column: Some(column.clone()),
                size: Size { width: 350.0, height: 300.0 },
            },
        )?],
    )?;
    apply(&mut service, vec![open("host.narrow", &narrow, Destination::JoinTab { section: group.clone(), index: 1 })?])?;
    apply(&mut service, vec![Mutation::Close { instance: narrow.clone() }])?;
    apply(
        &mut service,
        vec![Mutation::Move { instance: strip.clone(), destination: dock(group.clone(), Zone::Bottom, Size { width: 350.0, height: 200.0 }) }],
    )?;
    assert_eq!(service.layout().section(&group)?.location.zone(), Zone::Bottom);

    apply(&mut service, vec![Mutation::Open { kind: PanelKind::new("host.narrow")?, instance: narrow.clone(), destination: None }])?;
    let reopened = service.layout().containing(&narrow)?;
    assert_eq!((reopened.location.zone(), reopened.column.as_ref()), (Zone::Left, Some(&column)));
    assert_ne!(reopened.id, group);
    Ok(())
}
