// Copyright 2026 The AccessKit Authors. All rights reserved.
// Licensed under the Apache License, Version 2.0 (found in
// the LICENSE-APACHE file) or the MIT license (found in
// the LICENSE-MIT file), at your option.

use std::{
    cell::Cell,
    ffi::c_void,
    panic::{self, AssertUnwindSafe},
    rc::Rc,
};

use accesskit_ios::SubclassingAdapter;
use objc2::declare::ClassBuilder;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool, Sel};
use objc2::{class, msg_send, msg_send_id, sel};
use objc2_foundation::{CGPoint, CGRect, CGSize, NSArray, NSObject, NSString};
use objc2_ui_kit::{UICoordinateSpace, UIView, UIWindow};

use crate::harness::{Test, tests};
use crate::util::*;

pub const TESTS: &[Test] = tests![
    actionable_windows_expose_their_controls_without_splitting_leaf_buttons,
    public_hit_testing_reaches_the_exposed_button_in_an_offset_view,
    exposed_children_report_their_filtered_uikit_container,
    the_view_is_subclassed,
    querying_the_view_requests_the_tree,
    dropping_restores_the_view_class,
    dropping_releases_the_handlers,
    a_view_can_get_a_new_adapter,
    observers_can_be_removed_after_dropping,
    a_view_left_subclassed_behaves_like_its_original_class,
    an_observed_view_can_get_a_new_adapter,
    a_view_observed_before_the_adapter_is_rejected,
];

// SolidCraft: an egui window accepts Click/Focus to move to the front. That
// interaction must not hide independent form controls from UIKit/VoiceOver.
fn actionable_windows_expose_their_controls_without_splitting_leaf_buttons() {
    use accesskit::{
        Action, ActionHandler, ActionRequest, ActivationHandler, Node, NodeId, Role, TreeId,
        TreeInfo, TreeUpdate,
    };
    use std::cell::RefCell;

    struct InitialTree(Option<TreeUpdate>);
    impl ActivationHandler for InitialTree {
        fn request_initial_tree(&mut self) -> Option<TreeUpdate> {
            self.0.take()
        }
    }
    struct Actions(Rc<RefCell<Vec<ActionRequest>>>);
    impl ActionHandler for Actions {
        fn do_action(&mut self, request: ActionRequest) {
            self.0.borrow_mut().push(request);
        }
    }

    for role in [Role::Window, Role::Dialog, Role::Pane, Role::Group] {
        let view = new_view();
        let mut root = Node::new(Role::Window);
        root.set_children([NodeId(1)]);
        let mut panel = Node::new(role);
        panel.set_label("EXTRUDE");
        panel.add_action(Action::Click);
        panel.add_action(Action::Focus);
        panel.set_children([NodeId(2)]);
        let mut content = Node::new(Role::GenericContainer);
        content.set_children([NodeId(3), NodeId(4)]);
        let mut done = Node::new(Role::Button);
        done.set_label("Done");
        done.add_action(Action::Click);
        done.set_children([NodeId(5)]);
        let mut distance = Node::new(Role::TextInput);
        distance.set_label("Distance");
        distance.set_value("10");
        distance.add_action(Action::Focus);
        distance.add_action(Action::SetValue);
        let mut decoration = Node::new(Role::Label);
        decoration.set_value("Done");
        let requests = Rc::new(RefCell::new(Vec::new()));
        let _adapter = unsafe {
            SubclassingAdapter::new(
                &*view as *const UIView as *mut c_void,
                InitialTree(Some(TreeUpdate {
                    nodes: vec![
                        (NodeId(0), root),
                        (NodeId(1), panel),
                        (NodeId(2), content),
                        (NodeId(3), done),
                        (NodeId(4), distance),
                        (NodeId(5), decoration),
                    ],
                    tree: Some(TreeInfo::new(NodeId(0))),
                    tree_id: TreeId::ROOT,
                    focus: NodeId(0),
                })),
                Actions(Rc::clone(&requests)),
                NoDeactivation,
            )
        };
        let roots: Retained<NSArray<NSObject>> =
            unsafe { msg_send_id![&*view, accessibilityElements] };
        let root = unsafe { roots.objectAtIndex(0) };
        let panels: Retained<NSArray<NSObject>> =
            unsafe { msg_send_id![&*root, accessibilityElements] };
        let panel = unsafe { panels.objectAtIndex(0) };
        let leaf: Bool = unsafe { msg_send![&*panel, isAccessibilityElement] };
        assert!(
            !leaf.as_bool(),
            "{role:?}: bringing a window forward must not hide its form"
        );
        let controls: Retained<NSArray<NSObject>> =
            unsafe { msg_send_id![&*panel, accessibilityElements] };
        assert_eq!(controls.count(), 2);
        let done = unsafe { controls.objectAtIndex(0) };
        let distance = unsafe { controls.objectAtIndex(1) };
        let label: Retained<NSString> = unsafe { msg_send_id![&*distance, accessibilityLabel] };
        assert_eq!(label.to_string(), "Distance");
        let leaf: Bool = unsafe { msg_send![&*done, isAccessibilityElement] };
        assert!(
            leaf.as_bool(),
            "a button's label remains part of its accessible control"
        );
        let decoration: Retained<NSArray<NSObject>> =
            unsafe { msg_send_id![&*done, accessibilityElements] };
        assert_eq!(decoration.count(), 0);
        let activated: Bool = unsafe { msg_send![&*done, accessibilityActivate] };
        assert!(activated.as_bool());
        let requests = requests.borrow();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].action, Action::Click);
        assert_eq!(requests[0].target_node, NodeId(3));
    }
}

// SolidCraft: exercise UIKit's public iOS 18 selector with real window/view
// coordinates. A populated accessibility tree alone does not make its buttons
// hittable by UIKit or XCTest.
fn public_hit_testing_reaches_the_exposed_button_in_an_offset_view() {
    use accesskit::{
        Action, ActivationHandler, Node, NodeId, Rect, Role, TreeId, TreeInfo, TreeUpdate,
    };

    struct InitialTree(Option<TreeUpdate>);
    impl ActivationHandler for InitialTree {
        fn request_initial_tree(&mut self) -> Option<TreeUpdate> {
            self.0.take()
        }
    }

    let view = new_view();
    let window: Retained<UIWindow> = unsafe { msg_send_id![class!(UIWindow), new] };
    unsafe {
        let _: () = msg_send![&*window, setFrame: CGRect::new(CGPoint::new(0., 0.), CGSize::new(600., 400.))];
        let _: () = msg_send![&*view, setFrame: CGRect::new(CGPoint::new(50., 40.), CGSize::new(400., 300.))];
        let _: () = msg_send![&*view, setContentScaleFactor: 2.0f64];
        let _: () = msg_send![&*window, addSubview: &*view];
    }

    let root_id = NodeId(0);
    let mut root = Node::new(Role::Window);
    root.set_bounds(Rect::new(0., 0., 800., 600.));
    root.set_children([NodeId(1)]);
    let mut button = Node::new(Role::Button);
    button.set_label("Model");
    button.set_bounds(Rect::new(20., 30., 120., 90.));
    button.add_action(Action::Click);
    let update = TreeUpdate {
        nodes: vec![(root_id, root), (NodeId(1), button)],
        tree: Some(TreeInfo::new(root_id)),
        tree_id: TreeId::ROOT,
        focus: root_id,
    };
    let adapter = unsafe {
        SubclassingAdapter::new(
            &*view as *const UIView as *mut c_void,
            InitialTree(Some(update)),
            NoActions,
            NoDeactivation,
        )
    };
    let roots: Retained<NSArray<NSObject>> = unsafe { msg_send_id![&*view, accessibilityElements] };
    let root = unsafe { roots.objectAtIndex(0) };
    let children: Retained<NSArray<NSObject>> =
        unsafe { msg_send_id![&*root, accessibilityElements] };
    let button = unsafe { children.objectAtIndex(0) };
    // The tree uses physical pixels. Convert its button center through the
    // actual offset UIView to the screen coordinates supplied by UIKit.
    let point = view
        .convertPoint_toCoordinateSpace(CGPoint::new(35., 30.), &window.screen().coordinateSpace());
    assert_eq!(point, CGPoint::new(85., 70.));
    let no_event: *mut AnyObject = std::ptr::null_mut();
    let legacy: *mut NSObject = unsafe { msg_send![&*view, accessibilityHitTest: point] };
    assert!(
        std::ptr::eq(legacy, &*button),
        "the existing hit test reaches the button"
    );
    let public: *mut NSObject =
        unsafe { msg_send![&*view, accessibilityHitTest: point withEvent: no_event] };
    assert!(
        std::ptr::eq(public, &*button),
        "UIKit's public hit test must reach the exposed button"
    );
    drop(adapter);
    query_accessibility_without_adapter(&view);
}

// SolidCraft: exercise the native getter, not only the consumer-tree filter. UIKit
// must be able to walk from an exposed button back to the container that lists it.
fn exposed_children_report_their_filtered_uikit_container() {
    use accesskit::{Action, ActivationHandler, Node, NodeId, Role, TreeId, TreeInfo, TreeUpdate};

    struct InitialTree(Option<TreeUpdate>);
    impl ActivationHandler for InitialTree {
        fn request_initial_tree(&mut self) -> Option<TreeUpdate> {
            self.0.take()
        }
    }

    let view = new_view();
    let root_id = NodeId(0);
    let mut root = Node::new(Role::Window);
    root.set_children([NodeId(1)]);
    let mut outer = Node::new(Role::GenericContainer);
    outer.set_children([NodeId(2)]);
    let mut inner = Node::new(Role::GenericContainer);
    inner.set_children([NodeId(3)]);
    let mut button = Node::new(Role::Button);
    button.set_label("Create Sketch");
    button.add_action(Action::Click);
    let update = TreeUpdate {
        nodes: vec![
            (root_id, root),
            (NodeId(1), outer),
            (NodeId(2), inner),
            (NodeId(3), button),
        ],
        tree: Some(TreeInfo::new(root_id)),
        tree_id: TreeId::ROOT,
        focus: root_id,
    };
    let _adapter = unsafe {
        SubclassingAdapter::new(
            &*view as *const UIView as *mut c_void,
            InitialTree(Some(update)),
            NoActions,
            NoDeactivation,
        )
    };
    let roots: Retained<NSArray<NSObject>> = unsafe { msg_send_id![&*view, accessibilityElements] };
    assert_eq!(roots.count(), 1);
    let root = unsafe { roots.objectAtIndex(0) };
    let children: Retained<NSArray<NSObject>> =
        unsafe { msg_send_id![&*root, accessibilityElements] };
    assert_eq!(children.count(), 1);
    let button = unsafe { children.objectAtIndex(0) };
    let container: Retained<NSObject> = unsafe { msg_send_id![&*button, accessibilityContainer] };
    assert!(
        std::ptr::eq(&*container, &*root),
        "the listed button must report its actual exposed container"
    );
    let parent: Retained<UIView> = unsafe { msg_send_id![&*root, accessibilityContainer] };
    assert!(std::ptr::eq(&*parent, &*view));
}

fn adapter_for(view: &UIView) -> (SubclassingAdapter, Rc<HandlerEvents>) {
    let events = Rc::new(HandlerEvents::default());
    let adapter = unsafe {
        SubclassingAdapter::new(
            view as *const UIView as *mut c_void,
            NoTree(Rc::clone(&events)),
            NoActions,
            NoDeactivation,
        )
    };
    (adapter, events)
}

fn query_accessibility(view: &UIView) {
    let _: Bool = unsafe { msg_send![view, isAccessibilityElement] };
    let _: *mut NSArray<NSObject> = unsafe { msg_send![view, accessibilityElements] };
    // UIKit doesn't implement this method on plain views.
    let responds: Bool =
        unsafe { msg_send![view, respondsToSelector: sel!(accessibilityHitTest:)] };
    if responds.as_bool() {
        let _: *mut AnyObject =
            unsafe { msg_send![view, accessibilityHitTest: CGPoint::new(0., 0.)] };
    }
    let responds: Bool =
        unsafe { msg_send![view, respondsToSelector: sel!(accessibilityHitTest:withEvent:)] };
    if responds.as_bool() {
        let no_event: *mut AnyObject = std::ptr::null_mut();
        let _: *mut AnyObject = unsafe {
            msg_send![view, accessibilityHitTest: CGPoint::new(0., 0.) withEvent: no_event]
        };
    }
    let superclass: &AnyClass = unsafe { msg_send![view, superclass] };
    assert_eq!(superclass.name(), "UIResponder");
}

fn query_accessibility_without_adapter(view: &UIView) {
    query_accessibility(view);
    let _: () = unsafe { msg_send![view, didMoveToWindow] };
}

struct Observation {
    observer: Retained<NSObject>,
    key_path: Retained<NSString>,
}

// Apps observe their views' geometry this way.
fn observe(view: &UIView) -> Observation {
    let observer = NSObject::new();
    let key_path = NSString::from_str("frame");
    let no_context: *mut c_void = std::ptr::null_mut();
    let _: () = unsafe {
        msg_send![view, addObserver: &*observer, forKeyPath: &*key_path, options: 0usize, context: no_context]
    };
    Observation { observer, key_path }
}

fn stop_observing(view: &UIView, observation: Observation) {
    let _: () = unsafe {
        msg_send![view, removeObserver: &*observation.observer, forKeyPath: &*observation.key_path]
    };
}

thread_local! {
    static MOVED_TO_WINDOW: Cell<bool> = const { Cell::new(false) };
}

extern "C" fn record_did_move_to_window(_this: &UIView, _cmd: Sel) {
    MOVED_TO_WINDOW.set(true);
}

fn new_recording_view() -> Retained<UIView> {
    let class = AnyClass::get("AccessKitTestRecordingView").unwrap_or_else(|| {
        let mut builder = ClassBuilder::new("AccessKitTestRecordingView", class!(UIView)).unwrap();
        unsafe {
            builder.add_method(
                sel!(didMoveToWindow),
                record_did_move_to_window as extern "C" fn(_, _),
            )
        };
        builder.register()
    });
    unsafe { msg_send_id![class, new] }
}

fn the_view_is_subclassed() {
    let view = new_view();
    let (_adapter, _) = adapter_for(&view);
    assert_eq!(class_name(&view), "AccessKitSubclassOfUIView");
}

fn querying_the_view_requests_the_tree() {
    let view = new_view();
    let (_adapter, events) = adapter_for(&view);
    assert!(!events.tree_requested.get());
    query_accessibility(&view);
    assert!(events.tree_requested.get());
}

fn dropping_restores_the_view_class() {
    let view = new_view();
    let (adapter, _) = adapter_for(&view);
    drop(adapter);
    assert_eq!(class_name(&view), "UIView");
    query_accessibility_without_adapter(&view);
}

fn dropping_releases_the_handlers() {
    let view = new_view();
    let (adapter, events) = adapter_for(&view);
    drop(adapter);
    assert!(events.dropped.get());
}

fn a_view_can_get_a_new_adapter() {
    let view = new_view();
    drop(adapter_for(&view));
    let (adapter, events) = adapter_for(&view);
    assert_eq!(class_name(&view), "AccessKitSubclassOfUIView");
    query_accessibility(&view);
    assert!(events.tree_requested.get());
    drop(adapter);
    assert_eq!(class_name(&view), "UIView");
}

fn observers_can_be_removed_after_dropping() {
    let view = new_view();
    let (adapter, events) = adapter_for(&view);
    let observation = observe(&view);
    assert_eq!(
        class_name(&view),
        "NSKVONotifying_AccessKitSubclassOfUIView"
    );

    drop(adapter);
    assert!(events.dropped.get());
    assert_eq!(
        class_name(&view),
        "NSKVONotifying_AccessKitSubclassOfUIView"
    );
    query_accessibility_without_adapter(&view);

    stop_observing(&view, observation);
    assert_eq!(class_name(&view), "AccessKitSubclassOfUIView");
    query_accessibility_without_adapter(&view);
}

fn a_view_left_subclassed_behaves_like_its_original_class() {
    let view = new_recording_view();
    let (adapter, _) = adapter_for(&view);
    let observation = observe(&view);
    drop(adapter);
    assert_eq!(
        class_name(&view),
        "NSKVONotifying_AccessKitSubclassOfAccessKitTestRecordingView"
    );

    let is_element: Bool = unsafe { msg_send![&view, isAccessibilityElement] };
    assert!(!is_element.as_bool());
    let elements: *mut NSArray<NSObject> = unsafe { msg_send![&view, accessibilityElements] };
    assert!(elements.is_null());
    MOVED_TO_WINDOW.set(false);
    let _: () = unsafe { msg_send![&view, didMoveToWindow] };
    assert!(MOVED_TO_WINDOW.get());

    stop_observing(&view, observation);
}

fn an_observed_view_can_get_a_new_adapter() {
    let view = new_view();
    let (adapter, _) = adapter_for(&view);
    let observation = observe(&view);
    drop(adapter);

    let (adapter, events) = adapter_for(&view);
    assert_eq!(
        class_name(&view),
        "NSKVONotifying_AccessKitSubclassOfUIView"
    );
    query_accessibility(&view);
    assert!(events.tree_requested.get());
    drop(adapter);
    assert!(events.dropped.get());

    stop_observing(&view, observation);
    let (adapter, events) = adapter_for(&view);
    assert_eq!(class_name(&view), "AccessKitSubclassOfUIView");
    query_accessibility(&view);
    assert!(events.tree_requested.get());
    drop(adapter);
    assert_eq!(class_name(&view), "UIView");
}

fn a_view_observed_before_the_adapter_is_rejected() {
    let view = new_view();
    let observation = observe(&view);
    let result = panic::catch_unwind(AssertUnwindSafe(|| adapter_for(&view)));
    assert!(result.is_err());
    assert_eq!(class_name(&view), "NSKVONotifying_UIView");

    stop_observing(&view, observation);
    assert_eq!(class_name(&view), "UIView");
    query_accessibility_without_adapter(&view);
}
