//! Every path of craft-dock, with two real processes and no window.
//!
//! Each test runs twice: as the host when the test binary is started normally, and as the guest
//! when the host starts the same binary again, filtered to the same test, with the channel in
//! its environment (`craft_dock::is_docked`). The host checks what arrives by reading frames
//! back from its own GPU device, so every assertion is about pixels the host could show.
//!
//! Paths covered:
//! - raw transport: handshake, texture export and import, frame handoff ([`raw_frames_cycle_the_pool`]);
//! - the texture pool over many frames, with releases ([`raw_frames_cycle_the_pool`]);
//! - egui drawn offscreen by the app shell's docked loop ([`app_frame_reaches_host`]);
//! - resize to a new size and scale ([`app_resizes`]);
//! - input forwarded by `Host::send_input` ([`app_takes_input`]);
//! - tool sets both ways ([`tool_sets_travel_both_ways`]);
//! - the host's save reaching a guest that speaks `document`, and its answer coming back, and a
//!   save refused to a guest that does not ([`save_reaches_the_guest_and_its_answer_the_host`],
//!   [`save_is_refused_to_a_guest_that_cannot`]), and an eframe app answering it through
//!   `craft_dock::document` while its panel is hidden ([`eframe_app_saves_while_hidden`]);
//! - a part of an eframe app's interface placed by the host on its own: drawn into its own textures
//!   and left out of the panel, clicked there, and taken back into the panel
//!   ([`a_placed_part_is_drawn_on_its_own`]);
//! - the host running an eframe app's command while its panel is hidden, and the reply coming back
//!   ([`eframe_app_runs_the_hosts_command`]);
//! - the host's agents listing and calling an eframe app's tools: a result, refused arguments,
//!   progress and a cancel ([`the_hosts_agents_call_the_guests_tools`]), and calls the app does not
//!   stop settled by their grace or their deadline ([`a_tool_call_the_guest_does_not_stop_is_settled`]);
//! - the host's view reaching an eframe app's viewport and the app's change coming back
//!   ([`the_view_travels_both_ways`]);
//! - the host's `GuestPanel` drawing the guest in a host egui pass and forwarding the host's own
//!   pointer and keyboard ([`guest_panel_shows_and_forwards`]);
//! - a guest that dies, a host that closes, and a guest of another protocol version
//!   ([`guest_crash_is_reported`], [`host_close_ends_guest_cleanly`], [`protocol_mismatch_is_refused`]);
//! - the envelope on a real host: a ping answered, an unknown method refused, and an unknown note
//!   ending the session ([`the_host_answers_and_refuses_by_the_envelope`]);
//! - a frame on its way when its textures are replaced ([`a_frame_in_flight_across_a_new_pool_keeps_the_session`]),
//!   a request left open when the guest goes ([`a_request_open_when_the_guest_goes_fails`]), and an
//!   answer after its request timed out ([`a_late_answer_after_a_timeout_keeps_the_session`]);
//! - feature `commands`: the catalogues and runs both ways, refusals
//!   ([`the_host_lists_and_runs_the_apps_commands`], [`a_guest_lists_and_runs_the_hosts_commands`]),
//!   and a long command's progress and cancel, the host's frames going on
//!   ([`a_long_command_reports_progress_and_stops_on_cancel`]);
//! - the host following only its latest move of the guest ([`the_host_follows_its_latest_move`]).

// The helpers outside the test functions print why a test was skipped (no GPU of the platform's
// backend) and which GPU ran it; the allowance for tests covers only the test functions.
#![allow(clippy::print_stderr)]

mod common;

use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

use craft_dock::app::{AppEnv, DockableApp};
use craft_dock::envelope::{Class, Envelope, Failure, Request, Response};
use craft_dock::panel::GuestPanel;
use craft_dock::protocol::{
    COMMANDS, DESIGN, DOCUMENT, Grid, GridPlane, LOOK, Part, Role, SURFACES, SaveOutcome, Surface, UpAxis, VIEW, ViewState, VisualStyle,
};
use craft_dock::transport::{MessageReceiver, MessageSender, Received};
use craft_dock::{Guest, GuestEvent, Host, HostEvent, ToolSet};

use common::*;

/// Where `host_close_ends_guest_cleanly`'s guest writes that it left through `session.close`.
const ENV_MARKER: &str = "CRAFT_DOCK_TEST_MARKER";

// ---------------------------------------------------------------------------------------------
// Raw transport and the texture pool
// ---------------------------------------------------------------------------------------------

const RAW_FRAMES: u32 = 240;

/// The guest draws `RAW_FRAMES` frames with plain clears, each colour encoding the frame's number.
/// It can only run ahead of the host by the pool's three textures, so finishing at all proves the
/// host releases them; every frame the host sees must be whole, one colour, and newer than the last.
#[test]
fn raw_frames_cycle_the_pool() {
    if craft_dock::is_docked() {
        let mut guest = Guest::connect(&app("raw"), Vec::new()).expect("guest handshake");
        for n in 0..RAW_FRAMES {
            let index = loop {
                if let Some(index) = guest.acquire() {
                    break index;
                }
                if guest.wait(Duration::from_millis(5), &egui::Context::default()).iter().any(|event| matches!(event, GuestEvent::Close)) {
                    return;
                }
            };
            let colour = wgpu::Color { r: f64::from(n % 256) / 255.0, g: f64::from(n / 256) / 255.0, b: 77.0 / 255.0, a: 1.0 };
            let mut encoder = guest.device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("raw clear"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: guest.view(index),
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(colour), store: wgpu::StoreOp::Store },
                })],
                ..Default::default()
            });
            let submission = guest.queue.submit([encoder.finish()]);
            guest.present(index, submission).expect("present");
        }
        while !guest.wait(Duration::from_secs(1), &egui::Context::default()).iter().any(|event| matches!(event, GuestEvent::Close)) {}
        guest.closed();
        return;
    }

    let Some(gpu) = host_gpu() else { return };
    let mut host = spawn(&gpu, "raw_frames_cycle_the_pool", config(SIZE.0, SIZE.1, Vec::new()));
    let mut seen = Vec::new();
    let mut last: Option<u32> = None;
    let mut shown = 0;
    until("the last raw frame", || {
        poll(&mut host, &mut seen);
        let frame = host.frame()?;
        assert_eq!((frame.width, frame.height), SIZE);
        let pixels = read_back(&gpu, frame.view.texture(), frame.width, frame.height);
        let first = pixel(&pixels, SIZE.0, 0, 0);
        assert!(pixels.as_chunks::<4>().0.iter().all(|p| *p == first), "a frame of more than one colour (torn?)");
        assert_eq!(first[0], 77, "blue channel of frame {first:?}");
        let n = u32::from(first[2]) + 256 * u32::from(first[1]);
        if last != Some(n) {
            assert!(last.is_none_or(|last| n > last), "frame {n} after frame {last:?}");
            last = Some(n);
            shown += 1;
        }
        (n == RAW_FRAMES - 1).then_some(())
    });
    assert!(seen.iter().any(|event| matches!(event, HostEvent::Connected { app, .. } if app.name == "raw")));
    eprintln!("raw: the host saw {shown} of {RAW_FRAMES} frames");
    close(&mut host);
}

// ---------------------------------------------------------------------------------------------
// Feature `document`: the host's save
// ---------------------------------------------------------------------------------------------

/// The path the saving guest says it wrote, for request `req`.
fn saved_path(req: u64) -> String {
    format!("simulation-{req}.fcm")
}

/// A guest that lists `document` in `session.hello` gets the host's `document.save`, and its answer
/// comes back to the host for the same request.
#[test]
fn save_reaches_the_guest_and_its_answer_the_host() {
    if craft_dock::is_docked() {
        let device = |_: &wgpu::Adapter| wgpu::DeviceDescriptor::default();
        let mut guest = Guest::connect_with(&app("saver"), Vec::new(), &[DOCUMENT], Vec::new(), &device).expect("guest handshake");
        // The app's side of the save, through its context as an app's.
        let ctx = egui::Context::default();
        loop {
            let events = guest.wait(Duration::from_secs(1), &ctx);
            if let Some(save) = craft_dock::document::take_save_request(&ctx) {
                craft_dock::document::answer_save(&ctx, save.req, Ok(SaveOutcome::Saved { path: saved_path(save.req) }));
                guest.hand_out(&ctx).expect("answer");
            }
            if events.iter().any(|event| matches!(event, GuestEvent::Close)) {
                guest.closed();
                return;
            }
        }
    }

    let Some(gpu) = host_gpu() else { return };
    let mut host = spawn(&gpu, "save_reaches_the_guest_and_its_answer_the_host", config(SIZE.0, SIZE.1, Vec::new()));
    let mut seen = Vec::new();
    until("the guest's hello", || {
        poll(&mut host, &mut seen);
        host.session().is_connected().then_some(())
    });
    assert!(host.session().speaks(DOCUMENT));
    for _ in 0..2 {
        let req = host.session().save().expect("save");
        let outcome = until("the guest's answer", || {
            poll(&mut host, &mut seen);
            seen.iter().find_map(|event| match event {
                HostEvent::Saved { req: answered, outcome } if *answered == req => Some(outcome.clone()),
                _ => None,
            })
        });
        assert_eq!(outcome, Ok(SaveOutcome::Saved { path: saved_path(req) }));
    }
    close(&mut host);
}

/// An eframe app that answers saves, as FieldCraft does inside SolidCraft.
struct SavingApp;

impl eframe::App for SavingApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        while let Some(request) = craft_dock::document::take_save_request(ui.ctx()) {
            craft_dock::document::answer_save(ui.ctx(), request.req, Ok(SaveOutcome::Saved { path: saved_path(request.req) }));
        }
    }
}

/// An app run by `eframe_guest::run` with `document` takes the host's save in a pass and its answer
/// reaches the host, though the host never shows the panel (no `frame.next`): the runner gives the
/// save a pass that draws nothing.
#[test]
fn eframe_app_saves_while_hidden() {
    if craft_dock::is_docked() {
        let options = craft_dock::eframe_guest::Options { document: true, ..Default::default() };
        craft_dock::eframe_guest::run(&app("SavingApp"), Vec::new(), options, Box::new(|_| Ok(Box::new(SavingApp)))).expect("eframe guest");
        return;
    }

    let Some(gpu) = host_gpu() else { return };
    let mut host = spawn(&gpu, "eframe_app_saves_while_hidden", config(SIZE.0, SIZE.1, Vec::new()));
    let mut seen = Vec::new();
    // `Host::poll` alone, never `begin_frame`: the panel stays hidden.
    let hidden = |host: &mut Host, seen: &mut Vec<HostEvent>| {
        for event in host.poll() {
            if let HostEvent::Exited(reason) = &event {
                panic!("guest exited: {reason}");
            }
            seen.push(event);
        }
    };
    until("the guest's hello", || {
        hidden(&mut host, &mut seen);
        host.session().is_connected().then_some(())
    });
    assert!(host.session().speaks(DOCUMENT));
    let req = host.session().save().expect("save");
    let outcome = until("the app's answer", || {
        hidden(&mut host, &mut seen);
        seen.iter().find_map(|event| match event {
            HostEvent::Saved { req: answered, outcome } if *answered == req => Some(outcome.clone()),
            _ => None,
        })
    });
    assert_eq!(outcome, Ok(SaveOutcome::Saved { path: saved_path(req) }));
    close(&mut host);
}

// ---------------------------------------------------------------------------------------------
// Feature `surfaces`: a part the host places on its own
// ---------------------------------------------------------------------------------------------

/// The height in points of the strip the part takes inside the panel when the host does not place it.
const STRIP: f32 = 16.0;
/// The part's size when placed.
const PART: (u32, u32) = (48, 16);

/// An eframe app whose ribbon is a part: `BLUE_SET` (`CLICKED` once clicked), drawn on its own when
/// the host places it, else as a strip across the top of its panel, which is otherwise `BASE`. The
/// click is the app's state, so the strip shows it too once the part is back in the panel.
#[derive(Default)]
struct PartApp {
    clicked: bool,
}

impl eframe::App for PartApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let clicked = &mut self.clicked;
        let on_its_own = craft_dock::surfaces::show(&ctx, Role::Ribbon, |ui| {
            let rect = ui.max_rect();
            if ui.allocate_rect(rect, egui::Sense::click()).clicked() {
                *clicked = true;
            }
            ui.painter().rect_filled(rect, 0.0, if *clicked { CLICKED } else { BLUE_SET });
        });
        let rect = ui.max_rect();
        ui.painter().rect_filled(rect, 0.0, BASE);
        if !on_its_own {
            let colour = if self.clicked { CLICKED } else { BLUE_SET };
            ui.painter().rect_filled(egui::Rect::from_min_size(rect.min, egui::vec2(rect.width(), STRIP)), 0.0, colour);
        }
    }
}

/// Wait until `surface`'s frame on show satisfies `ok` (its pixels and size).
fn until_surface(gpu: &Gpu, host: &mut Host, surface: Surface, what: &str, ok: impl Fn(&[u8], u32, u32) -> bool) {
    let mut seen = Vec::new();
    until(what, || {
        poll(host, &mut seen);
        let frame = host.frame_of(surface)?;
        let pixels = read_back(gpu, frame.view.texture(), frame.width, frame.height);
        ok(&pixels, frame.width, frame.height).then_some(())
    });
}

/// The host places the app's ribbon part on its own: it arrives on its own textures and leaves the
/// panel; a click sent to it reaches it; taken back, it is drawn inside the panel again.
#[test]
fn a_placed_part_is_drawn_on_its_own() {
    if craft_dock::is_docked() {
        let parts = vec![Part { role: Role::Ribbon, name: "The app's tools".into() }];
        let options = craft_dock::eframe_guest::Options { parts, ..Default::default() };
        craft_dock::eframe_guest::run(&app("PartApp"), Vec::new(), options, Box::new(|_| Ok(Box::new(PartApp::default())))).expect("eframe guest");
        return;
    }

    let Some(gpu) = host_gpu() else { return };
    let mut host = spawn(&gpu, "a_placed_part_is_drawn_on_its_own", config(SIZE.0, SIZE.1, Vec::new()));
    let strip_in_panel = |pixels: &[u8], width: u32, height: u32| {
        close_to(pixel(pixels, width, width / 2, 4), bgra(BLUE_SET)) && close_to(pixel(pixels, width, width / 2, height - 4), bgra(BASE))
    };
    until_surface(&gpu, &mut host, Surface::Panel, "the strip inside the panel", strip_in_panel);
    assert_eq!(host.session().offered_parts().iter().map(|part| part.role).collect::<Vec<_>>(), vec![Role::Ribbon]);

    host.place_part(Role::Ribbon, PART.0, PART.1, 1.0, None);
    until_surface(&gpu, &mut host, Surface::Part(Role::Ribbon), "the part on its own", |pixels, width, height| {
        (width, height) == PART && inner_pixels(pixels, width, height).all(|p| close_to(p, bgra(BLUE_SET)))
    });
    until_surface(&gpu, &mut host, Surface::Panel, "the panel without the strip", |pixels, width, height| {
        inner_pixels(pixels, width, height).all(|p| close_to(p, bgra(BASE)))
    });

    let at = egui::pos2(10.0, 8.0);
    let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    host.send_input_to(Surface::Part(Role::Ribbon), vec![egui::Event::PointerMoved(at), button(true)], true);
    // egui reports a click on the release, in a later pass than the press.
    let mut seen = Vec::new();
    let pressed_at = Instant::now();
    while pressed_at.elapsed() < Duration::from_millis(100) {
        poll(&mut host, &mut seen);
        std::thread::sleep(Duration::from_millis(5));
    }
    host.send_input_to(Surface::Part(Role::Ribbon), vec![button(false)], true);
    until_surface(&gpu, &mut host, Surface::Part(Role::Ribbon), "the part after the click", |pixels, width, height| {
        inner_pixels(pixels, width, height).all(|p| close_to(p, bgra(CLICKED)))
    });

    host.remove_part(Role::Ribbon);
    until_surface(&gpu, &mut host, Surface::Panel, "the strip back inside the panel", |pixels, width, height| {
        close_to(pixel(pixels, width, width / 2, 4), bgra(CLICKED)) && close_to(pixel(pixels, width, width / 2, height - 4), bgra(BASE))
    });
    close(&mut host);
}

/// Where [`PopupApp`]'s menu opens, in the part's points: below the part, outside it.
const MENU: egui::Rect = egui::Rect { min: egui::pos2(4.0, 24.0), max: egui::pos2(28.0, 36.0) };

/// An eframe app whose ribbon part keeps a menu open below itself: the part `BLUE_SET`, the menu
/// `CLICKED`, on the Foreground layer as egui's menus are.
struct PopupApp;

impl eframe::App for PopupApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        craft_dock::surfaces::show(&ctx, Role::Ribbon, |ui| {
            ui.painter().rect_filled(ui.max_rect(), 0.0, BLUE_SET);
            egui::Area::new(egui::Id::unique("menu")).order(egui::Order::Foreground).fixed_pos(MENU.min).show(ui.ctx(), |ui| {
                ui.painter().rect_filled(MENU, 0.0, CLICKED);
                ui.allocate_rect(MENU, egui::Sense::click());
            });
        });
        ui.painter().rect_filled(ui.max_rect(), 0.0, BASE);
    }
}

/// A placed part's menu reaches past the part into the room the host gave it: the guest draws it
/// on its own and says where, and the host shows it there.
#[test]
fn a_parts_menu_reaches_past_it() {
    if craft_dock::is_docked() {
        let parts = vec![Part { role: Role::Ribbon, name: "The app's tools".into() }];
        let options = craft_dock::eframe_guest::Options { parts, ..Default::default() };
        craft_dock::eframe_guest::run(&app("PopupApp"), Vec::new(), options, Box::new(|_| Ok(Box::new(PopupApp)))).expect("eframe guest");
        return;
    }

    let Some(gpu) = host_gpu() else { return };
    let mut host = spawn(&gpu, "a_parts_menu_reaches_past_it", config(SIZE.0, SIZE.1, Vec::new()));
    // The part at the top of a 64 × 64 window, which is its room.
    host.place_part(Role::Ribbon, PART.0, PART.1, 1.0, Some([0.0, 0.0, 64.0, 64.0]));
    until_surface(&gpu, &mut host, Surface::Part(Role::Ribbon), "the part on its own", |pixels, width, height| {
        (width, height) == PART && inner_pixels(pixels, width, height).all(|p| close_to(p, bgra(BLUE_SET)))
    });
    // egui fades a new menu in: its first frames are fainter.
    let mut seen = Vec::new();
    let rect = until("the menu on its own, faded in", || {
        poll(&mut host, &mut seen);
        let (rect, frame) = host.popups_of(Role::Ribbon)?;
        assert_eq!((frame.width, frame.height), (MENU.width() as u32, MENU.height() as u32), "the menu's size");
        let pixels = read_back(&gpu, frame.view.texture(), frame.width, frame.height);
        inner_pixels(&pixels, frame.width, frame.height).all(|p| close_to(p, bgra(CLICKED))).then_some(rect)
    });
    assert_eq!(rect, [MENU.min.x, MENU.min.y, MENU.width(), MENU.height()], "where the menu is, outside the part");
    close(&mut host);
}

// ---------------------------------------------------------------------------------------------
// Feature `commands`: the host runs the guest's commands
// ---------------------------------------------------------------------------------------------

/// An eframe app with two commands: `echo` answers with its parameters, `slow` answers with them
/// [`SLOW`] after it is asked.
#[derive(Default)]
struct CommandApp {
    slow: Vec<(u64, Instant, serde_json::Value)>,
}

/// How long [`CommandApp`]'s `slow` takes.
const SLOW: Duration = Duration::from_millis(400);

/// A catalogue of commands named `names`, none long.
fn commands_named(names: &[&str]) -> Vec<craft_dock::commands::CommandSpec> {
    use craft_dock::commands::{CommandSpec, Effect, Enabled};
    let spec = |name: &&str| CommandSpec {
        name: (*name).into(),
        title: (*name).into(),
        description: format!("the test's {name}"),
        params: serde_json::json!({"type": "object"}),
        result: serde_json::json!({}),
        effect: Effect::Read,
        long: false,
        enabled: Enabled::YES,
    };
    names.iter().map(spec).collect()
}

impl eframe::App for CommandApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        craft_dock::commands::publish(ui.ctx(), commands_named(&["echo", "slow"]));
        // The runner gives only commands of the catalogue.
        for run in craft_dock::commands::take_runs(ui.ctx()) {
            match run.command.as_str() {
                "slow" => self.slow.push((run.req, Instant::now(), run.params)),
                _ => craft_dock::commands::answer(ui.ctx(), run.req, Ok(run.params)),
            }
        }
        let (done, waiting): (Vec<_>, Vec<_>) = std::mem::take(&mut self.slow).into_iter().partition(|(_, at, _)| at.elapsed() >= SLOW);
        for (req, _, params) in done {
            craft_dock::commands::answer(ui.ctx(), req, Ok(params));
        }
        self.slow = waiting;
        if !self.slow.is_empty() {
            ui.ctx().request_repaint_after(Duration::from_millis(20));
        }
    }
}

/// The host runs an eframe app's commands while the panel is hidden: the reply, and an unknown
/// command's error, come back for their requests.
#[test]
fn eframe_app_runs_the_hosts_command() {
    if craft_dock::is_docked() {
        let options = craft_dock::eframe_guest::Options { commands: true, ..Default::default() };
        craft_dock::eframe_guest::run(&app("CommandApp"), Vec::new(), options, Box::new(|_| Ok(Box::new(CommandApp::default()))))
            .expect("eframe guest");
        return;
    }

    let Some(gpu) = host_gpu() else { return };
    let mut host = spawn(&gpu, "eframe_app_runs_the_hosts_command", config(SIZE.0, SIZE.1, Vec::new()));
    let mut seen = Vec::new();
    let hidden = |host: &mut Host, seen: &mut Vec<HostEvent>| {
        for event in host.poll() {
            if let HostEvent::Exited(reason) = &event {
                panic!("guest exited: {reason}");
            }
            seen.push(event);
        }
    };
    until("the guest's hello", || {
        hidden(&mut host, &mut seen);
        host.session().is_connected().then_some(())
    });
    let echo = host.session().run(run_of("echo", serde_json::json!({"mesh": 3})), None).expect("run");
    let unknown = host.session().run(run_of("nothing", serde_json::json!({})), None).expect("run");
    let answer = |seen: &[HostEvent], req: u64| {
        seen.iter().find_map(|event| match event {
            HostEvent::Ran { req: answered, result } if *answered == req => Some(result.clone()),
            _ => None,
        })
    };
    let (echoed, refused) = until("both answers", || {
        hidden(&mut host, &mut seen);
        Some((answer(&seen, echo)?, answer(&seen, unknown)?))
    });
    assert_eq!(echoed, Ok(serde_json::json!({"mesh": 3})));
    let refused = refused.expect_err("the unknown command's failure");
    assert_eq!((refused.class, refused.code.as_str()), (Class::Unavailable, "commands.unknown"));
    close(&mut host);
}

/// A run of command `name` with `params`, from no particular caller.
fn run_of(name: &str, params: serde_json::Value) -> craft_dock::commands::Run {
    craft_dock::commands::Run { name: name.into(), params, origin: None, roots: None }
}

/// The app's catalogue for [`CatalogueApp`]: `echo`, and `count`, a long command.
/// `open`, and `opened_only`, enabled once `open` ran (`opened`).
fn catalogue_app_commands(opened: bool) -> Vec<craft_dock::commands::CommandSpec> {
    let mut commands = commands_named(&["echo", "count", "open", "opened_only"]);
    commands[1].long = true;
    if !opened {
        commands[3].enabled = craft_dock::commands::Enabled::no("nothing is open");
    }
    commands
}

/// How far [`CatalogueApp`]'s `count` goes before it ends by itself.
const COUNT_TO: f64 = 10_000.0;

/// Publishes its catalogue; `count` counts up one each pass, saying how far it is, until the host
/// cancels it.
#[derive(Default)]
struct CatalogueApp {
    counting: Option<(u64, f64)>,
    opened: bool,
}

impl eframe::App for CatalogueApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        use craft_dock::commands;
        let ctx = ui.ctx().clone();
        commands::publish(&ctx, catalogue_app_commands(self.opened));
        for run in commands::take_runs(&ctx) {
            let now = catalogue_app_commands(self.opened);
            // The guest's side handed on only runs of commands in the catalogue.
            let command = now.iter().find(|command| command.name == run.command).expect("in the catalogue");
            if !commands::admit_run(&ctx, &run, &command.enabled) {
                continue;
            }
            match run.command.as_str() {
                "count" => self.counting = Some((run.req, 0.0)),
                "open" => {
                    self.opened = true;
                    commands::answer(&ctx, run.req, Ok(serde_json::json!({})));
                }
                _ => commands::answer(&ctx, run.req, Ok(run.params)),
            }
        }
        for req in commands::take_cancels(&ctx) {
            if self.counting.is_some_and(|(counting, _)| counting == req) {
                self.counting = None;
                commands::answer(&ctx, req, Err(craft_dock::envelope::Failure::cancelled()));
            }
        }
        if let Some((req, done)) = &mut self.counting {
            *done += 1.0;
            commands::progress(&ctx, *req, *done, Some(COUNT_TO), Some(format!("counted {done}")));
            if *done >= COUNT_TO {
                commands::answer(&ctx, *req, Ok(serde_json::json!({"counted": *done})));
                self.counting = None;
            }
            ctx.request_repaint();
        }
    }
}

/// The run of the guest's catalogue app.
fn run_catalogue_app() {
    let options = craft_dock::eframe_guest::Options { commands: true, ..Default::default() };
    craft_dock::eframe_guest::run(&app("CatalogueApp"), Vec::new(), options, Box::new(|_| Ok(Box::new(CatalogueApp::default()))))
        .expect("eframe guest");
}

/// The host lists the app's catalogue and runs one of its commands; a command the catalogue lacks
/// is refused by the guest's side `Unavailable` (`commands.unknown`) before the app sees it.
#[test]
fn the_host_lists_and_runs_the_apps_commands() {
    if craft_dock::is_docked() {
        return run_catalogue_app();
    }
    let Some(gpu) = host_gpu() else { return };
    let mut host = spawn(&gpu, "the_host_lists_and_runs_the_apps_commands", config(SIZE.0, SIZE.1, Vec::new()));
    let mut seen = Vec::new();
    until("the app's catalogue", || {
        poll(&mut host, &mut seen);
        seen.iter().any(|event| matches!(event, HostEvent::CommandsChanged { .. })).then_some(())
    });
    let listed = host.session().list_commands(None).expect("list");
    let echo = host.session().run(run_of("echo", serde_json::json!({"y": 2})), None).expect("run");
    let unknown = host.session().run(run_of("host.nothing", serde_json::json!({})), None).expect("run");
    let answers = until("the answers", || {
        poll(&mut host, &mut seen);
        let catalogue = seen.iter().find_map(|event| match event {
            HostEvent::Catalogue { req, result } if *req == listed => Some(result.clone()),
            _ => None,
        })?;
        let ran = |asked: u64| {
            seen.iter().find_map(|event| match event {
                HostEvent::Ran { req, result } if *req == asked => Some(result.clone()),
                _ => None,
            })
        };
        Some((catalogue, ran(echo)?, ran(unknown)?))
    });
    let (catalogue, echoed, refused) = answers;
    assert_eq!(catalogue.expect("a catalogue").commands, catalogue_app_commands(false));
    assert_eq!(echoed, Ok(serde_json::json!({"y": 2})));
    let refused = refused.expect_err("refused");
    assert_eq!((refused.class, refused.code.as_str()), (Class::Unavailable, "commands.unknown"));
    close(&mut host);
}

/// A command an earlier run enabled runs straight after it: the guest's side holds the run, and the
/// app admits it as it is when it runs it, not as its catalogue was last published.
#[test]
fn a_command_an_earlier_run_enabled_runs_straight_after() {
    if craft_dock::is_docked() {
        return run_catalogue_app();
    }
    let Some(gpu) = host_gpu() else { return };
    let mut host = spawn(&gpu, "a_command_an_earlier_run_enabled_runs_straight_after", config(SIZE.0, SIZE.1, Vec::new()));
    let mut seen = Vec::new();
    until("the app's catalogue", || {
        poll(&mut host, &mut seen);
        seen.iter().any(|event| matches!(event, HostEvent::CommandsChanged { .. })).then_some(())
    });
    let open = host.session().run(run_of("open", serde_json::json!({})), None).expect("run");
    let after = host.session().run(run_of("opened_only", serde_json::json!({"x": 1})), None).expect("run");
    let (opened, ran) = until("the two answers", || {
        poll(&mut host, &mut seen);
        let ran = |asked: u64| {
            seen.iter().find_map(|event| match event {
                HostEvent::Ran { req, result } if *req == asked => Some(result.clone()),
                _ => None,
            })
        };
        Some((ran(open)?, ran(after)?))
    });
    assert_eq!(opened, Ok(serde_json::json!({})));
    assert_eq!(ran, Ok(serde_json::json!({"x": 1})));
    close(&mut host);
}

/// A guest lists the host's catalogue and runs its commands: the host hands an offered command to
/// its app (`RunRequested`, with its origin) and refuses one it does not offer `Unavailable`
/// without its app seeing it. The guest here speaks the protocol by hand and reports what it got by
/// running `host.done`.
#[test]
fn a_guest_lists_and_runs_the_hosts_commands() {
    if craft_dock::is_docked() {
        let (mut tx, rx) = raw_guest();
        let hello =
            serde_json::json!({"protocol": 2, "app": app("raw"), "features": {"core": craft_dock::session::CORE.1, "frames": 1, "commands": 2}});
        tx.send(&request(1, "session.hello", hello), Vec::new()).expect("send session.hello");
        assert!(response(&rx).outcome.is_ok(), "the host welcomes the guest");
        // The host offers its commands once it has; list until they are there.
        let catalogue = loop {
            tx.send(&request(2, "commands.list", serde_json::json!({})), Vec::new()).expect("list");
            let listed = response(&rx).outcome.expect("a catalogue");
            if listed["commands"].as_array().is_some_and(|commands| !commands.is_empty()) {
                break listed;
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        let run = |name: &str, params: serde_json::Value| serde_json::json!({"name": name, "params": params, "origin": "Agent"});
        tx.send(&request(3, "commands.run", run("host.echo", serde_json::json!({"x": 1}))), Vec::new()).expect("run");
        let echoed = response(&rx).outcome.expect("an answer");
        tx.send(&request(4, "commands.run", run("host.nothing", serde_json::json!({}))), Vec::new()).expect("run");
        let refused = response(&rx).outcome.expect_err("a refusal");
        let report = serde_json::json!({"listed": catalogue["commands"].as_array().map_or(0, Vec::len), "echoed": echoed, "refused": refused.code});
        tx.send(&request(5, "commands.run", run("host.done", report)), Vec::new()).expect("report");
        let _ = response(&rx);
        return;
    }
    let Some(gpu) = host_gpu() else { return };
    let mut host = spawn(&gpu, "a_guest_lists_and_runs_the_hosts_commands", config(SIZE.0, SIZE.1, Vec::new()));
    let mut seen = Vec::new();
    until("the guest's hello", || {
        poll(&mut host, &mut seen);
        host.session().is_connected().then_some(())
    });
    host.session().set_catalogue(commands_named(&["host.echo", "host.done"]));
    let report = until("the guest's report", || {
        poll(&mut host, &mut seen);
        let mut report = None;
        for event in std::mem::take(&mut seen) {
            match event {
                HostEvent::RunRequested { req, name, params, origin } if name == "host.echo" => {
                    assert_eq!(origin, Some(craft_dock::commands::Origin::Agent));
                    host.session().answer_run(req, Ok(params)).expect("answer");
                }
                HostEvent::RunRequested { req, name, params, .. } if name == "host.done" => {
                    host.session().answer_run(req, Ok(serde_json::json!({}))).expect("answer");
                    report = Some(params);
                }
                other => seen.push(other),
            }
        }
        report
    });
    assert_eq!(report, serde_json::json!({"listed": 2, "echoed": {"x": 1}, "refused": "commands.unknown"}));
    close(&mut host);
}

/// A long command says how far it is (`core.progress`, its count rising) while it runs, the host
/// goes on drawing frames meanwhile, and the host's cancel stops it: its answer is `Cancelled`.
#[test]
fn a_long_command_reports_progress_and_stops_on_cancel() {
    if craft_dock::is_docked() {
        return run_catalogue_app();
    }
    let Some(gpu) = host_gpu() else { return };
    let mut host = spawn(&gpu, "a_long_command_reports_progress_and_stops_on_cancel", config(SIZE.0, SIZE.1, Vec::new()));
    let mut seen = Vec::new();
    until("the guest's hello", || {
        pump(&mut host);
        host.session().is_connected().then_some(())
    });
    let count = host
        .session()
        .run(craft_dock::commands::Run { origin: Some(craft_dock::commands::Origin::Agent), ..run_of("count", serde_json::json!({})) }, None)
        .expect("run");
    let progress = |seen: &[HostEvent]| {
        seen.iter()
            .filter_map(|event| match event {
                HostEvent::Progress(progress) if progress.req == count => Some(progress.done),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    until("progress on the count", || {
        seen.extend(pump(&mut host));
        (progress(&seen).len() >= 3).then_some(())
    });
    // The host's loop never waits on the run: its frames go on while the run is open.
    let frames = seen.iter().filter(|event| matches!(event, HostEvent::Frame)).count();
    assert!(frames >= 3, "{frames} frames while the run was open");
    let done = progress(&seen);
    assert!(done.windows(2).all(|pair| pair[0] < pair[1]), "the count rises: {done:?}");
    assert!(host.session().cancel_within(count, craft_dock::session::CANCEL_GRACE).expect("cancel"));
    let answer = until("the count's answer", || {
        seen.extend(pump(&mut host));
        seen.iter().find_map(|event| match event {
            HostEvent::Ran { req, result } if *req == count => Some(result.clone()),
            _ => None,
        })
    });
    assert_eq!(answer.map_err(|failure| failure.class), Err(Class::Cancelled));
    close(&mut host);
}

/// A command that answers after its request timed out: the host fails the request with `Timeout`
/// and cancels it, the app's late answer is taken for nobody, and the session goes on.
#[test]
fn a_late_answer_after_a_timeout_keeps_the_session() {
    if craft_dock::is_docked() {
        let options = craft_dock::eframe_guest::Options { commands: true, ..Default::default() };
        craft_dock::eframe_guest::run(&app("CommandApp"), Vec::new(), options, Box::new(|_| Ok(Box::new(CommandApp::default()))))
            .expect("eframe guest");
        return;
    }
    let Some(gpu) = host_gpu() else { return };
    let mut host = spawn(&gpu, "a_late_answer_after_a_timeout_keeps_the_session", config(SIZE.0, SIZE.1, Vec::new()));
    let mut seen = Vec::new();
    until("the guest's hello", || {
        poll(&mut host, &mut seen);
        host.session().is_connected().then_some(())
    });
    let slow = host.session().run(run_of("slow", serde_json::json!({"n": 1})), Some(SLOW / 8)).expect("run");
    let answers = |seen: &[HostEvent], req: u64| {
        seen.iter()
            .filter_map(|event| match event {
                HostEvent::Ran { req: answered, result } if *answered == req => Some(result.clone()),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    until("the timeout", || {
        poll(&mut host, &mut seen);
        (!answers(&seen, slow).is_empty()).then_some(())
    });
    // Past the app's own answer: it arrives, and is taken for nobody.
    let after = Instant::now();
    while after.elapsed() < SLOW * 2 {
        poll(&mut host, &mut seen);
        std::thread::sleep(Duration::from_millis(5));
    }
    let timed_out = answers(&seen, slow);
    assert_eq!(timed_out.len(), 1, "the timed-out request is answered once: {timed_out:?}");
    assert_eq!(timed_out[0].as_ref().map_err(|failure| failure.class), Err(Class::Timeout));
    let echo = host.session().run(run_of("echo", serde_json::json!({"after": true})), None).expect("run");
    let echoed = until("the next answer", || {
        poll(&mut host, &mut seen);
        answers(&seen, echo).pop()
    });
    assert_eq!(echoed, Ok(serde_json::json!({"after": true})));
    close(&mut host);
}

/// The tools a test guest serves: `echo` answers with its arguments and roots, `strict` refuses
/// its arguments, `slow` reports progress and waits until the host cancels it, `stubborn` takes
/// [`STUBBORN`] whatever the host says.
struct TestTools;

impl craft_dock::mcp::Tools for TestTools {
    fn tools(&self) -> Vec<serde_json::Value> {
        ["echo", "strict", "slow", "stubborn"].into_iter().map(|name| serde_json::json!({"name": name, "inputSchema": {"type": "object"}})).collect()
    }

    fn call(&self, call: craft_dock::mcp::Call, running: &craft_dock::mcp::Running) -> Result<serde_json::Value, craft_dock::envelope::Failure> {
        match call.name.as_str() {
            "echo" => Ok(
                serde_json::json!({"content": [{"type": "text", "text": serde_json::json!({"arguments": call.arguments, "roots": call.roots}).to_string()}]}),
            ),
            "strict" => Err(craft_dock::envelope::Failure::bad_params("strict", "unknown argument `x`")),
            "stubborn" => {
                std::thread::sleep(STUBBORN);
                Ok(serde_json::json!({"content": [{"type": "text", "text": "done anyway"}]}))
            }
            _ => {
                let (stop, stopped) = std::sync::mpsc::channel();
                running.on_cancel(move || {
                    let _ = stop.send(());
                });
                running.progress(1.0, Some(4.0), Some("step 1".into()));
                stopped.recv_timeout(TIMEOUT).map_err(|_| craft_dock::envelope::Failure::refused("test.never", "never cancelled"))?;
                Err(craft_dock::envelope::Failure::cancelled())
            }
        }
    }
}

/// How long the `stubborn` tool takes.
const STUBBORN: Duration = Duration::from_secs(2);

/// An eframe app that serves [`TestTools`] and says once that they changed.
#[derive(Default)]
struct McpApp {
    told: bool,
}

impl eframe::App for McpApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        if !self.told {
            craft_dock::mcp::tools_changed(ui.ctx());
            self.told = true;
        }
    }
}

/// The host lists an eframe app's tools and calls them while its panel is hidden: a call answers
/// with its result and the roots it was given, refused arguments come back as `core.bad_params`,
/// and a long call reports progress and stops when the host cancels it, its answer saying so.
#[test]
fn the_hosts_agents_call_the_guests_tools() {
    if craft_dock::is_docked() {
        let options = craft_dock::eframe_guest::Options { mcp: true, ..Default::default() };
        let creator: craft_dock::eframe_guest::Creator<'_> = Box::new(|cc| {
            craft_dock::mcp::serve(&cc.egui_ctx, Arc::new(TestTools));
            Ok(Box::new(McpApp::default()))
        });
        craft_dock::eframe_guest::run(&app("McpApp"), Vec::new(), options, creator).expect("eframe guest");
        return;
    }

    let Some(gpu) = host_gpu() else { return };
    let mut host = spawn(&gpu, "the_hosts_agents_call_the_guests_tools", config(SIZE.0, SIZE.1, Vec::new()));
    host.set_shown(false);
    let mut seen = Vec::new();
    let hidden = |host: &mut Host, seen: &mut Vec<HostEvent>| {
        for event in host.poll() {
            if let HostEvent::Exited(reason) = &event {
                panic!("guest exited: {reason}");
            }
            seen.push(event);
        }
    };
    until("the guest's hello", || {
        hidden(&mut host, &mut seen);
        host.session().is_connected().then_some(())
    });
    let listed = host.session().mcp_tools().expect("mcp.tools");
    let tools = until("the tools", || {
        hidden(&mut host, &mut seen);
        seen.iter().find_map(|event| match event {
            HostEvent::McpTools { req, result } if *req == listed => Some(result.clone()),
            _ => None,
        })
    });
    let names: Vec<&str> = tools.as_ref().expect("the tools").iter().filter_map(|tool| tool["name"].as_str()).collect();
    assert_eq!(names, ["echo", "strict", "slow", "stubborn"]);

    let called = |seen: &[HostEvent], wanted: u64| {
        seen.iter().find_map(|event| match event {
            HostEvent::McpCalled { req, result } if *req == wanted => Some(result.clone()),
            _ => None,
        })
    };
    let echo = host.session().mcp_call("echo", serde_json::json!({"x": 1}), Some(vec!["/work".into()]), TIMEOUT).expect("mcp.call");
    let strict = host.session().mcp_call("strict", serde_json::json!({"x": 1}), None, TIMEOUT).expect("mcp.call");
    let slow = host.session().mcp_call("slow", serde_json::json!({}), None, TIMEOUT).expect("mcp.call");
    let (echoed, refused) = until("the two answers", || {
        hidden(&mut host, &mut seen);
        Some((called(&seen, echo)?, called(&seen, strict)?))
    });
    let echoed = echoed.expect("echo's result");
    assert_eq!(echoed["content"][0]["text"], serde_json::json!({"arguments": {"x": 1}, "roots": ["/work"]}).to_string());
    assert_eq!(refused.expect_err("strict's refusal").code, craft_dock::envelope::BAD_PARAMS);

    until("the slow call's progress", || {
        hidden(&mut host, &mut seen);
        seen.iter().any(|event| matches!(event, HostEvent::Progress(progress) if progress.req == slow)).then_some(())
    });
    assert!(host.session().cancel_within(slow, craft_dock::session::CANCEL_GRACE).expect("core.cancel"));
    let stopped = until("the slow call's answer", || {
        hidden(&mut host, &mut seen);
        called(&seen, slow)
    });
    assert_eq!(stopped.expect_err("cancelled").class, Class::Cancelled);
    until("the guest's mcp.tools_changed", || {
        hidden(&mut host, &mut seen);
        seen.iter().any(|event| matches!(event, HostEvent::McpToolsChanged)).then_some(())
    });
    close(&mut host);
}

/// A tool call the guest does not stop is settled as cancelled once its grace passes, and one past
/// its deadline as timed out; the guest's late answers go to nobody, and the session goes on.
#[test]
fn a_tool_call_the_guest_does_not_stop_is_settled() {
    if craft_dock::is_docked() {
        let options = craft_dock::eframe_guest::Options { mcp: true, ..Default::default() };
        let creator: craft_dock::eframe_guest::Creator<'_> = Box::new(|cc| {
            craft_dock::mcp::serve(&cc.egui_ctx, Arc::new(TestTools));
            Ok(Box::new(McpApp::default()))
        });
        craft_dock::eframe_guest::run(&app("McpApp"), Vec::new(), options, creator).expect("eframe guest");
        return;
    }

    let Some(gpu) = host_gpu() else { return };
    let mut host = spawn(&gpu, "a_tool_call_the_guest_does_not_stop_is_settled", config(SIZE.0, SIZE.1, Vec::new()));
    host.set_shown(false);
    let mut seen = Vec::new();
    let hidden = |host: &mut Host, seen: &mut Vec<HostEvent>| {
        for event in host.poll() {
            if let HostEvent::Exited(reason) = &event {
                panic!("guest exited: {reason}");
            }
            seen.push(event);
        }
    };
    until("the guest's hello", || {
        hidden(&mut host, &mut seen);
        host.session().is_connected().then_some(())
    });
    let answers = |seen: &[HostEvent], wanted: u64| {
        seen.iter()
            .filter_map(|event| match event {
                HostEvent::McpCalled { req, result } if *req == wanted => Some(result.clone()),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let cancelled = host.session().mcp_call("stubborn", serde_json::json!({}), None, TIMEOUT).expect("mcp.call");
    let timed_out = host.session().mcp_call("stubborn", serde_json::json!({}), None, STUBBORN / 4).expect("mcp.call");
    assert!(host.session().cancel_within(cancelled, STUBBORN / 4).expect("core.cancel"));
    until("both settled", || {
        hidden(&mut host, &mut seen);
        (!answers(&seen, cancelled).is_empty() && !answers(&seen, timed_out).is_empty()).then_some(())
    });
    // Past the guest's own answers: each arrives, and goes to nobody.
    let after = Instant::now();
    while after.elapsed() < STUBBORN * 2 {
        hidden(&mut host, &mut seen);
        std::thread::sleep(Duration::from_millis(5));
    }
    let cancelled = answers(&seen, cancelled);
    assert_eq!(cancelled.len(), 1, "answered once: {cancelled:?}");
    assert_eq!(cancelled[0].as_ref().map_err(|failure| failure.class), Err(Class::Cancelled));
    let timed_out = answers(&seen, timed_out);
    assert_eq!(timed_out.len(), 1, "answered once: {timed_out:?}");
    assert_eq!(timed_out[0].as_ref().map_err(|failure| failure.class), Err(Class::Timeout));
    let echo = host.session().mcp_call("echo", serde_json::json!({"after": true}), None, TIMEOUT).expect("mcp.call");
    let echoed = until("the next answer", || {
        hidden(&mut host, &mut seen);
        answers(&seen, echo).pop()
    });
    assert!(echoed.is_ok(), "{echoed:?}");
    close(&mut host);
}

/// Turns each view the host gives it a quarter turn about the up axis, as a user orbiting in its
/// viewport would, and reports that.
struct ViewApp;

impl eframe::App for ViewApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        if let Some(view) = craft_dock::view::take(ui.ctx()) {
            craft_dock::view::report(ui.ctx(), ViewState { yaw: view.yaw + std::f64::consts::FRAC_PI_2, ..view });
        }
    }
}

/// The host's view reaches an eframe app's viewport, and the app's own change comes back as the
/// host's view; the same view is not sent again.
#[test]
fn the_view_travels_both_ways() {
    if craft_dock::is_docked() {
        let options = craft_dock::eframe_guest::Options { view: true, ..Default::default() };
        craft_dock::eframe_guest::run(&app("ViewApp"), Vec::new(), options, Box::new(|_| Ok(Box::new(ViewApp)))).expect("eframe guest");
        return;
    }

    let Some(gpu) = host_gpu() else { return };
    let mut host = spawn(&gpu, "the_view_travels_both_ways", config(SIZE.0, SIZE.1, Vec::new()));
    until("the guest's hello", || {
        pump(&mut host);
        host.session().is_connected().then_some(())
    });
    let view = ViewState {
        target: [60.0, 15.0, 0.0],
        yaw: 0.5,
        pitch: 0.45,
        roll: 0.0,
        distance: 260.0,
        fov: 0.0,
        up: UpAxis::Z,
        style: VisualStyle::Wireframe,
        grid: Grid { shown: true, plane: GridPlane::Ground, follows_view: true, bounds: Some([[0.0, 0.0, 0.0], [120.0, 30.0, 10.0]]) },
        unit: 0.001,
    };
    assert!(host.session().set_view(view).is_some());
    let turned = until("the guest's view", || {
        pump(&mut host).into_iter().find_map(|event| match event {
            HostEvent::View(view) => Some(view),
            _ => None,
        })
    });
    assert_eq!(turned, ViewState { yaw: 0.5 + std::f64::consts::FRAC_PI_2, ..view });
    assert_eq!(host.session().set_view(turned), None, "the guest's own view is not sent back to it");
    close(&mut host);
}

/// The part of its panel the host leaves uncovered, which [`ClearApp`] paints its panel to report.
const CLEAR: [f32; 4] = [0.0, 16.0, 64.0, 48.0];

/// Paints its panel BASE while the host covers none of it, BLUE_SET while the host leaves `CLEAR`
/// uncovered, and CLICKED for any other part.
struct ClearApp;

impl eframe::App for ClearApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let [x, y, w, h] = CLEAR;
        let colour = match craft_dock::surfaces::clear(ui.ctx()) {
            None => BASE,
            Some(clear) if clear == egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(w, h)) => BLUE_SET,
            Some(_) => CLICKED,
        };
        ui.painter().rect_filled(ui.max_rect(), 0.0, colour);
    }
}

/// The host says which part of the panel its own controls leave uncovered before the guest has
/// said hello (as a host does that shows the panel at once), then takes it back and says it again
/// with no change of size.
#[test]
fn the_uncovered_part_reaches_the_guest() {
    if craft_dock::is_docked() {
        craft_dock::eframe_guest::run(
            &app("ClearApp"),
            Vec::new(),
            craft_dock::eframe_guest::Options::default(),
            Box::new(|_| Ok(Box::new(ClearApp))),
        )
        .expect("eframe guest");
        return;
    }

    let Some(gpu) = host_gpu() else { return };
    let mut host = spawn(&gpu, "the_uncovered_part_reaches_the_guest", config(SIZE.0, SIZE.1, Vec::new()));
    host.session().set_clear(Some(CLEAR));
    until_frame(&gpu, &mut host, SIZE, bgra(BLUE_SET), "the uncovered part, said before the guest's hello");
    host.session().set_clear(None);
    until_frame(&gpu, &mut host, SIZE, bgra(BASE), "the whole panel uncovered");
    host.session().set_clear(Some(CLEAR));
    until_frame(&gpu, &mut host, SIZE, bgra(BLUE_SET), "the uncovered part again");
    close(&mut host);
}

/// Paints its panel in the accent of the host's look once it has taken one (`BASE` before), and
/// answers each look: refused when it has no accent.
#[derive(Default)]
struct LookApp {
    accent: Option<egui::Color32>,
}

impl eframe::App for LookApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        if let Some((req, look)) = craft_dock::look::take(ui.ctx()) {
            let accent = look.colors.get("accent").and_then(|c| c.first()).and_then(|hex| {
                let v = u32::from_str_radix(hex.trim_start_matches('#'), 16).ok()?;
                let [r, g, b, a] = v.to_be_bytes();
                Some(egui::Color32::from_rgba_unmultiplied(r, g, b, a))
            });
            craft_dock::look::answer(ui.ctx(), req, accent.map(|_| ()).ok_or_else(|| craft_dock::look::refused("no accent")));
            self.accent = accent.or(self.accent);
        }
        ui.painter().rect_filled(ui.max_rect(), 0.0, self.accent.unwrap_or(BASE));
    }
}

/// The host's look reaches the app, which draws with it and says so; the same look is not sent
/// twice, and a look the app cannot take is answered with its reason.
#[test]
fn the_hosts_look_becomes_the_apps() {
    if craft_dock::is_docked() {
        let options = craft_dock::eframe_guest::Options { look: true, ..Default::default() };
        craft_dock::eframe_guest::run(&app("LookApp"), Vec::new(), options, Box::new(|_| Ok(Box::new(LookApp::default())))).expect("eframe guest");
        return;
    }

    let Some(gpu) = host_gpu() else { return };
    let mut host = spawn(&gpu, "the_hosts_look_becomes_the_apps", config(SIZE.0, SIZE.1, Vec::new()));
    until("the guest's hello", || {
        pump(&mut host);
        host.session().is_connected().then_some(())
    });
    let [r, g, b, _] = BLUE_SET.to_array();
    let look = craft_dock::protocol::Look {
        dark: true,
        colors: [("accent".to_owned(), vec![format!("#{r:02x}{g:02x}{b:02x}ff")])].into_iter().collect(),
        ..Default::default()
    };
    let req = host.session().set_look(&look).expect("a look sent");
    assert_eq!(host.session().set_look(&look), None, "the same look is not sent again");
    let mut seen = Vec::new();
    let taken = until("the look taken", || {
        poll(&mut host, &mut seen);
        seen.iter().find_map(|event| match event {
            HostEvent::LookTaken { req: s, result } if *s == req => Some(result.clone()),
            _ => None,
        })
    });
    assert_eq!(taken, Ok(()));
    until_frame(&gpu, &mut host, SIZE, bgra(BLUE_SET), "the panel in the host's accent");
    let refused = host.session().set_look(&craft_dock::protocol::Look::default()).expect("another look sent");
    let reason = until("the look refused", || {
        poll(&mut host, &mut seen);
        seen.iter().find_map(|event| match event {
            HostEvent::LookTaken { req: s, result } if *s == refused => Some(result.clone()),
            _ => None,
        })
    });
    assert_eq!(reason.map_err(|failure| (failure.class, failure.message)), Err((Class::Refused, "no accent".to_owned())));
    close(&mut host);
}

/// A guest that does not list `document` is never sent `document.save`: the host refuses the save
/// itself.
#[test]
fn save_is_refused_to_a_guest_that_cannot() {
    if craft_dock::is_docked() {
        let mut guest = Guest::connect(&app("plain"), Vec::new()).expect("guest handshake");
        while !guest.wait(Duration::from_secs(1), &egui::Context::default()).iter().any(|event| matches!(event, GuestEvent::Close)) {}
        guest.closed();
        return;
    }

    let Some(gpu) = host_gpu() else { return };
    let mut host = spawn(&gpu, "save_is_refused_to_a_guest_that_cannot", config(SIZE.0, SIZE.1, Vec::new()));
    let mut seen = Vec::new();
    until("the guest's hello", || {
        poll(&mut host, &mut seen);
        host.session().is_connected().then_some(())
    });
    assert!(!host.session().speaks(DOCUMENT));
    let refused = host.session().save().expect_err("a save the guest cannot answer");
    assert!(refused.to_string().contains("cannot save"), "{refused}");
    close(&mut host);
}

// ---------------------------------------------------------------------------------------------
// The app shell (egui offscreen), resize, input, tool sets
// ---------------------------------------------------------------------------------------------

/// egui runs in the guest with no window, through `app::run`; its first frame reaches the host,
/// whole, in the colour the app painted. The guest offered its tool sets in `session.hello`.
#[test]
fn app_frame_reaches_host() {
    if craft_dock::is_docked() {
        return run_app_guest();
    }
    let Some(gpu) = host_gpu() else { return };
    let mut host = spawn(&gpu, "app_frame_reaches_host", config(SIZE.0, SIZE.1, Vec::new()));
    let mut seen = Vec::new();
    until("Connected", || {
        poll(&mut host, &mut seen);
        seen.iter()
            .find_map(|event| match event {
                HostEvent::Connected { app, tool_sets } => Some((app.name.clone(), tool_sets.len())),
                _ => None,
            })
            .map(|(app, sets)| {
                assert_eq!(app, "TestApp");
                assert_eq!(sets, 3);
            })
    });
    until_frame(&gpu, &mut host, SIZE, bgra(BASE), "the app's first frame");
    close(&mut host);
}

fn texture_size(host: &Host) -> (u32, u32) {
    let frame = host.frame().expect("a frame on show");
    (frame.texture_width, frame.texture_height)
}

/// A resize reaches the guest, which draws its next frame at the new size and scale. Inside its
/// textures it keeps them and fills more or less of each; past them it makes larger ones.
#[test]
fn app_resizes() {
    if craft_dock::is_docked() {
        return run_app_guest();
    }
    let Some(gpu) = host_gpu() else { return };
    let mut host = spawn(&gpu, "app_resizes", config(SIZE.0, SIZE.1, Vec::new()));
    until_frame(&gpu, &mut host, SIZE, bgra(BASE), "the first frame");
    let first = texture_size(&host);
    assert!(first.0 >= SIZE.0 && first.1 >= SIZE.1, "textures {first:?} smaller than the panel {SIZE:?}");

    // Inside the textures: the same ones, filled to the new size.
    for size in [(160, 96), (40, 200), (101, 77)] {
        host.session().resize(size.0, size.1, 2.0);
        until_frame(&gpu, &mut host, size, bgra(BASE), &format!("a frame at {size:?}"));
        assert_eq!(texture_size(&host), first, "a resize to {size:?} inside the textures replaced them");
    }

    // Past them: larger textures, and the frame still fills exactly the panel.
    let large = (first.0 + 300, first.1 + 50);
    host.session().resize(large.0, large.1, 1.0);
    until_frame(&gpu, &mut host, large, bgra(BASE), "a frame past the first textures");
    let grown = texture_size(&host);
    assert!(grown.0 >= large.0 && grown.1 >= large.1, "textures {grown:?} smaller than the panel {large:?}");
    close(&mut host);
}

/// The guest draws on the host's frames: at most one frame per `begin_frame`, and none at all
/// while the host stops calling it (a hidden panel), although the test app animates.
#[test]
fn guest_draws_on_host_frames_only() {
    if craft_dock::is_docked() {
        return run_animated_guest();
    }
    let Some(gpu) = host_gpu() else { return };
    let mut host = spawn(&gpu, "guest_draws_on_host_frames_only", config(SIZE.0, SIZE.1, Vec::new()));
    until_frame(&gpu, &mut host, SIZE, bgra(BASE), "the first frame");

    let count = |events: Vec<HostEvent>| events.into_iter().filter(|event| matches!(event, HostEvent::Frame)).count();
    let host_frames = 30;
    let mut guest_frames = 0;
    for _ in 0..host_frames {
        guest_frames += count(pump(&mut host));
        std::thread::sleep(Duration::from_millis(16));
    }
    guest_frames += count(host.poll());
    assert!(guest_frames <= host_frames + 1, "{guest_frames} guest frames for {host_frames} host frames");
    assert!(guest_frames >= host_frames / 2, "only {guest_frames} guest frames for {host_frames} host frames of an animating guest");

    // Hidden: no host frames. At most the frame already asked for arrives.
    let mut hidden_frames = 0;
    for _ in 0..20 {
        hidden_frames += count(host.poll());
        std::thread::sleep(Duration::from_millis(16));
    }
    assert!(hidden_frames <= 1, "{hidden_frames} frames drawn while the panel was hidden");
    eprintln!("paced: {guest_frames} guest frames for {host_frames} host frames, {hidden_frames} while hidden");
    close(&mut host);
}

/// The test app, animating: it asks egui for a new pass every frame.
fn run_animated_guest() {
    struct Animated(TestApp);
    impl DockableApp for Animated {
        fn name(&self) -> &'static str {
            self.0.name()
        }
        fn tool_sets(&self) -> Vec<ToolSet> {
            self.0.tool_sets()
        }
        fn docked_default(&self) -> Vec<String> {
            self.0.docked_default()
        }
        fn ui(&mut self, ui: &mut egui::Ui, env: &mut AppEnv) {
            self.0.ui(ui, env);
            ui.ctx().request_repaint();
        }
    }
    craft_dock::app::run(Animated(TestApp::default()), None).expect("docked app");
}

/// Once the panel has held its size, the guest swaps its larger textures for ones of exactly that
/// size and draws into them; a later resize gets larger ones again, then exact ones once it settles.
#[test]
fn textures_trim_to_the_panel_once_it_settles() {
    if craft_dock::is_docked() {
        return run_app_guest();
    }
    let Some(gpu) = host_gpu() else { return };
    let mut host = spawn(&gpu, "textures_trim_to_the_panel_once_it_settles", config(SIZE.0, SIZE.1, Vec::new()));
    until_frame(&gpu, &mut host, SIZE, bgra(BASE), "the first frame");
    let exact = |host: &mut Host, size: (u32, u32), what: &str| {
        until(what, || {
            let mut seen = Vec::new();
            poll(host, &mut seen);
            (host.frame().is_some_and(|frame| (frame.width, frame.height) == size) && texture_size(host) == size).then_some(())
        });
    };
    exact(&mut host, SIZE, "textures of exactly the first panel size");
    until_frame(&gpu, &mut host, SIZE, bgra(BASE), "a whole frame in the exact textures");

    let larger = (SIZE.0 + 50, SIZE.1 + 30);
    host.session().resize(larger.0, larger.1, 1.0);
    until_frame(&gpu, &mut host, larger, bgra(BASE), "a frame after growing past the exact textures");
    exact(&mut host, larger, "textures of exactly the new size once it settled");
    until_frame(&gpu, &mut host, larger, bgra(BASE), "a whole frame in the new exact textures");
    close(&mut host);
}

/// A click and typed text sent with `Host::send_input` reach the guest's egui, which redraws.
#[test]
fn app_takes_input() {
    if craft_dock::is_docked() {
        return run_app_guest();
    }
    let Some(gpu) = host_gpu() else { return };
    let mut host = spawn(&gpu, "app_takes_input", config(SIZE.0, SIZE.1, Vec::new()));
    until_frame(&gpu, &mut host, SIZE, bgra(BASE), "the first frame");

    let at = egui::pos2(30.0, 30.0);
    let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    host.send_input(vec![egui::Event::PointerMoved(at), button(true)], true);
    // egui reports a click on the release, in a later pass than the press.
    std::thread::sleep(Duration::from_millis(50));
    host.send_input(vec![button(false)], true);
    until_frame(&gpu, &mut host, SIZE, bgra(CLICKED), "the frame after the click");

    host.send_input(vec![egui::Event::Text("x".into())], true);
    until_frame(&gpu, &mut host, SIZE, bgra(CLICKED_TYPED), "the frame after typing");
    close(&mut host);
}

/// The host's choice of tool sets reaches the guest (right after the handshake and later), and the
/// guest's own change reaches the host.
#[test]
fn tool_sets_travel_both_ways() {
    if craft_dock::is_docked() {
        return run_app_guest();
    }
    let Some(gpu) = host_gpu() else { return };
    // Chosen before the handshake: the guest starts with "blue" on.
    let mut host = spawn(&gpu, "tool_sets_travel_both_ways", config(SIZE.0, SIZE.1, vec!["blue".into()]));
    until_frame(&gpu, &mut host, SIZE, bgra(BLUE_SET), "a frame with the blue set chosen before the handshake");

    // Changed later by the host.
    host.session().set_tool_sets(vec!["base".into()]);
    until_frame(&gpu, &mut host, SIZE, bgra(BASE), "the frame after the host turned blue off");

    // Changed by the guest: a click switches on "clicked" from inside, which the host hears.
    let at = egui::pos2(30.0, 30.0);
    let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    host.send_input(vec![egui::Event::PointerMoved(at), button(true)], true);
    std::thread::sleep(Duration::from_millis(50));
    host.send_input(vec![button(false)], true);
    let enabled = until("ToolSetsChanged from the guest", || {
        pump(&mut host).into_iter().find_map(|event| match event {
            HostEvent::ToolSetsChanged(enabled) => Some(enabled),
            HostEvent::Exited(reason) => panic!("guest exited: {reason}"),
            _ => None,
        })
    });
    assert_eq!(enabled, vec!["base".to_string(), "clicked".to_string()]);
    close(&mut host);
}

// ---------------------------------------------------------------------------------------------
// A real eframe::App as the guest, with its window's MSAA and depth buffer
// ---------------------------------------------------------------------------------------------

const MSAA: u32 = 4;
const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
/// The near triangle's colour; the far one is blue and drawn after it.
const NEAR: egui::Color32 = egui::Color32::from_rgb(240, 30, 30);

/// Two triangles covering the whole viewport: a red one at depth 0.2, then a blue one at 0.8. With
/// a working depth test the red one stays in front.
const DEPTH_SHADER: &str = r"
struct Out { @builtin(position) pos: vec4<f32>, @location(0) color: vec4<f32> };
@vertex fn vs(@builtin(vertex_index) i: u32) -> Out {
    var corners = array<vec2<f32>, 3>(vec2(-1.0, -1.0), vec2(3.0, -1.0), vec2(-1.0, 3.0));
    let corner = corners[i % 3u];
    var out: Out;
    if i < 3u {
        out.pos = vec4(corner, 0.2, 1.0);
        out.color = vec4(240.0 / 255.0, 30.0 / 255.0, 30.0 / 255.0, 1.0);
    } else {
        out.pos = vec4(corner, 0.8, 1.0);
        out.color = vec4(30.0 / 255.0, 30.0 / 255.0, 240.0 / 255.0, 1.0);
    }
    return out;
}
@fragment fn fs(in: Out) -> @location(0) vec4<f32> { return in.color; }
";

/// The pipeline the app registers in the renderer's callback resources, as a 3D view does.
struct DepthPipeline(wgpu::RenderPipeline);

struct DepthCallback;

impl egui_wgpu::CallbackTrait for DepthCallback {
    fn paint(&self, _info: egui::PaintCallbackInfo, pass: &mut wgpu::RenderPass<'static>, resources: &egui_wgpu::CallbackResources) {
        if let Some(DepthPipeline(pipeline)) = resources.get() {
            pass.set_pipeline(pipeline);
            pass.draw(0..6, 0..1);
        }
    }
}

struct DepthApp;

impl eframe::App for DepthApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let rect = ui.max_rect();
        ui.painter().add(egui_wgpu::Callback::new_paint_callback(rect, DepthCallback));
    }
}

/// The app's creator, as its window would call it: the pipeline is built for the render pass the
/// window was promised (MSAA and depth format) and registered with the renderer.
fn make_depth_app(creation: &eframe::CreationContext<'_>) -> Result<Box<dyn eframe::App>, Box<dyn std::error::Error + Send + Sync>> {
    let state = creation.wgpu_render_state.as_ref().ok_or("no wgpu render state")?;
    let module = state
        .device
        .create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("depth test"), source: wgpu::ShaderSource::Wgsl(DEPTH_SHADER.into()) });
    let pipeline = state.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("depth test"),
        layout: None,
        vertex: wgpu::VertexState { module: &module, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("fs"),
            compilation_options: Default::default(),
            targets: &[Some(state.target_format.into())],
        }),
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::Less),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState { count: MSAA, ..Default::default() },
        multiview_mask: None,
        cache: None,
    });
    state.renderer.write().callback_resources.insert(DepthPipeline(pipeline));
    Ok(Box::new(DepthApp))
}

/// A real `eframe::App`, made by its creator from an `eframe::CreationContext`, runs as the guest:
/// its paint callback's pipeline, built for 4x MSAA and a 32-bit depth buffer, draws in the guest's
/// pass, the depth test keeps the near triangle in front, and the resolved frame reaches the host.
#[test]
fn eframe_app_draws_with_msaa_and_depth() {
    if craft_dock::is_docked() {
        let options = craft_dock::eframe_guest::Options {
            renderer: egui_wgpu::RendererOptions { msaa_samples: MSAA, depth_stencil_format: Some(DEPTH), ..Default::default() },
            device: None,
            document: false,
            parts: Vec::new(),
            commands: false,
            design: false,
            view: false,
            look: false,
            undock: false,
            mcp: false,
            keys: false,
            window: egui::ViewportBuilder::default(),
        };
        craft_dock::eframe_guest::run(&app("DepthApp"), Vec::new(), options, Box::new(make_depth_app)).expect("eframe guest");
        return;
    }
    let Some(gpu) = host_gpu() else { return };
    let mut host = spawn(&gpu, "eframe_app_draws_with_msaa_and_depth", config(SIZE.0, SIZE.1, Vec::new()));
    until_frame(&gpu, &mut host, SIZE, bgra(NEAR), "the near triangle in front");
    close(&mut host);
}

// ---------------------------------------------------------------------------------------------
// The host's GuestPanel inside a host egui pass
// ---------------------------------------------------------------------------------------------

/// The host's own window, drawn offscreen: `WINDOW` points at one pixel per point.
const WINDOW: (u32, u32) = (200, 100);
/// The guest panel's place in the host window: everything right of x = 40.
const PANEL_LEFT: f32 = 40.0;
const HOST_BACKGROUND: egui::Color32 = egui::Color32::from_rgb(10, 10, 10);

struct HostWindow {
    gpu: Gpu,
    render_state: egui_wgpu::RenderState,
    target: wgpu::Texture,
    ctx: egui::Context,
    started: Instant,
}

impl HostWindow {
    fn new(gpu: Gpu) -> Self {
        let renderer = egui_wgpu::Renderer::new(&gpu.device, craft_dock::surface::FORMAT, egui_wgpu::RendererOptions::default());
        let render_state = egui_wgpu::RenderState {
            adapter: gpu.adapter.clone(),
            available_adapters: vec![gpu.adapter.clone()],
            instance: gpu.instance.clone(),
            device: gpu.device.clone(),
            queue: gpu.queue.clone(),
            target_format: craft_dock::surface::FORMAT,
            renderer: Arc::new(egui::mutex::RwLock::new(renderer)),
        };
        let target = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("host window"),
            size: wgpu::Extent3d { width: WINDOW.0, height: WINDOW.1, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: craft_dock::surface::FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        Self { gpu, render_state, target, ctx: egui::Context::default(), started: Instant::now() }
    }

    /// One host frame with `events` as its input: a dark strip on the left, the guest panel on the
    /// right. Returns the window's pixels.
    fn frame(&mut self, host: &mut Host, panel: &mut GuestPanel, events: Vec<egui::Event>) -> Vec<u8> {
        self.frame_shown(host, panel, events, true)
    }

    /// One host frame, with the window `visible` or covered by another window.
    fn frame_shown(&mut self, host: &mut Host, panel: &mut GuestPanel, events: Vec<egui::Event>, visible: bool) -> Vec<u8> {
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(WINDOW.0 as f32, WINDOW.1 as f32))),
            time: Some(self.started.elapsed().as_secs_f64()),
            events,
            focused: true,
            ..Default::default()
        };
        let root = input.viewports.entry(egui::ViewportId::ROOT).or_default();
        root.minimized = Some(false);
        root.occluded = Some(!visible);
        let render_state = self.render_state.clone();
        let output = self.ctx.run_ui(input, |ui| {
            let window = ui.max_rect();
            ui.painter().rect_filled(window, 0.0, HOST_BACKGROUND);
            let panel_rect = egui::Rect::from_min_max(egui::pos2(PANEL_LEFT, window.top()), window.max);
            ui.scope_builder(egui::UiBuilder::new().max_rect(panel_rect), |ui| {
                panel.show(ui, host, &render_state, &[]);
            });
        });
        let mut renderer = self.render_state.renderer.write();
        let mut output = output;
        for (id, deltas) in output.textures_delta.set.drain() {
            for delta in deltas {
                renderer.update_texture(&self.gpu.device, &self.gpu.queue, id, &delta);
            }
        }
        let primitives = self.ctx.tessellate(output.shapes, output.pixels_per_point);
        let screen = egui_wgpu::ScreenDescriptor { size_in_pixels: [WINDOW.0, WINDOW.1], pixels_per_point: output.pixels_per_point };
        let view = self.target.create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = self.gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let callbacks = renderer.update_buffers(&self.gpu.device, &self.gpu.queue, &mut encoder, &primitives, &screen);
        {
            let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("host window"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                })],
                ..Default::default()
            });
            renderer.render(&mut pass.forget_lifetime(), &primitives, &screen);
        }
        self.gpu.queue.submit(callbacks.into_iter().chain(std::iter::once(encoder.finish())));
        for id in output.textures_delta.free.drain() {
            renderer.free_texture(&id);
        }
        drop(renderer);
        read_back(&self.gpu, &self.target, WINDOW.0, WINDOW.1)
    }
}

/// The whole host path: `GuestPanel` sizes the guest to its rectangle, shows the guest's frame in
/// the host's own egui pass in the guest's true colours, turns the host's pointer and keyboard
/// into the guest's input, and asks an animating guest for no frames while the window is covered.
#[test]
fn guest_panel_shows_and_forwards() {
    if craft_dock::is_docked() {
        return run_animated_guest();
    }
    let Some(gpu) = host_gpu() else { return };
    let mut window = HostWindow::new(gpu);
    let mut host = Host::spawn(
        guest_command("guest_panel_shows_and_forwards"),
        &window.render_state.device,
        &window.render_state.queue,
        &window.render_state.adapter,
        config(SIZE.0, SIZE.1, Vec::new()),
        || {},
    )
    .expect("spawn guest");
    let mut panel = GuestPanel::default();
    let panel_size = ((WINDOW.0 as f32 - PANEL_LEFT) as u32, WINDOW.1);
    let inside = (PANEL_LEFT as u32 + panel_size.0 / 2, WINDOW.1 / 2);
    let outside = (PANEL_LEFT as u32 / 2, WINDOW.1 / 2);
    let mut seen = Vec::new();

    let mut show_until =
        |window: &mut HostWindow, host: &mut Host, panel: &mut GuestPanel, mut events: Vec<egui::Event>, want: egui::Color32, what: &str| {
            let deadline = Instant::now() + TIMEOUT;
            loop {
                poll(host, &mut seen);
                let pixels = window.frame(host, panel, std::mem::take(&mut events));
                let sized = host.frame().is_some_and(|frame| (frame.width, frame.height) == panel_size);
                let got = pixel(&pixels, WINDOW.0, inside.0, inside.1);
                if sized && close_to(got, bgra(want)) {
                    assert!(close_to(pixel(&pixels, WINDOW.0, outside.0, outside.1), bgra(HOST_BACKGROUND)), "the host's own strip was drawn over");
                    return;
                }
                assert!(
                    Instant::now() < deadline,
                    "timed out waiting for {what}: panel centre {got:?}, want {:?}, guest frame {:?}",
                    bgra(want),
                    host.frame().map(|f| (f.width, f.height))
                );
                std::thread::sleep(Duration::from_millis(10));
            }
        };

    show_until(&mut window, &mut host, &mut panel, Vec::new(), BASE, "the guest at the panel's size");

    let at = egui::pos2(inside.0 as f32, inside.1 as f32);
    let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    window.frame(&mut host, &mut panel, vec![egui::Event::PointerMoved(at)]);
    window.frame(&mut host, &mut panel, vec![button(true)]);
    show_until(&mut window, &mut host, &mut panel, vec![button(false)], CLICKED, "the guest after a click in the panel");
    // The click focused the panel, so typed text goes to the guest.
    show_until(&mut window, &mut host, &mut panel, vec![egui::Event::Text("x".into())], CLICKED_TYPED, "the guest after typing in the panel");

    // Covered: the host keeps running passes, the animating guest is asked for nothing.
    let mut frames_while_covered = 0;
    for _ in 0..15 {
        frames_while_covered += host.poll().into_iter().filter(|event| matches!(event, HostEvent::Frame)).count();
        window.frame_shown(&mut host, &mut panel, Vec::new(), false);
        std::thread::sleep(Duration::from_millis(16));
    }
    assert!(frames_while_covered <= 1, "{frames_while_covered} guest frames while the host window was covered");

    panel.reset(&window.render_state);
    close(&mut host);
}

/// How many full clears the guest's slow frame does: enough GPU work that the frame is still on its
/// way when the guest replaces its textures.
const SLOW_FRAME_CLEARS: usize = 1000;

/// A frame still being drawn when its textures are replaced: the guest draws a slow frame, then
/// takes the host's resize, which replaces its pool, before that frame is done. The textures'
/// removal follows the frame drawn into them, so the session goes on and the new size is drawn.
#[test]
fn a_frame_in_flight_across_a_new_pool_keeps_the_session() {
    if craft_dock::is_docked() {
        let mut guest = Guest::connect(&app("crossing"), Vec::new()).expect("guest handshake");
        let clear = |guest: &mut Guest, index: usize, clears: usize| {
            let mut encoder = guest.device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            for _ in 0..clears {
                encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("clear"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: guest.view(index),
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLUE), store: wgpu::StoreOp::Store },
                    })],
                    ..Default::default()
                });
            }
            let submission = guest.queue.submit([encoder.finish()]);
            guest.present(index, submission).expect("present");
        };
        let free = |guest: &mut Guest| loop {
            if let Some(index) = guest.acquire() {
                return Some(index);
            }
            if guest.wait(Duration::from_millis(5), &egui::Context::default()).iter().any(|event| matches!(event, GuestEvent::Close)) {
                return None;
            }
        };
        let Some(index) = free(&mut guest) else { return };
        clear(&mut guest, index, 1);
        // The host resizes once it sees that frame; the resize waits, unread, in the channel.
        std::thread::sleep(Duration::from_millis(1000));
        let Some(index) = free(&mut guest) else { return };
        clear(&mut guest, index, SLOW_FRAME_CLEARS);
        // Read at once: the resize replaces the pool while the slow frame is still drawn.
        let _ = guest.wait(Duration::ZERO, &egui::Context::default());
        let Some(index) = free(&mut guest) else { return };
        clear(&mut guest, index, 1);
        while !guest.wait(Duration::from_secs(1), &egui::Context::default()).iter().any(|event| matches!(event, GuestEvent::Close)) {}
        guest.closed();
        return;
    }
    let Some(gpu) = host_gpu() else { return };
    let first = (1024, 1024);
    let mut host = spawn(&gpu, "a_frame_in_flight_across_a_new_pool_keeps_the_session", config(first.0, first.1, Vec::new()));
    let mut seen = Vec::new();
    until("the first frame", || {
        poll(&mut host, &mut seen);
        host.frame().map(|_| ())
    });
    // Past the first textures (1024 is drawn in 1280): a new pool.
    let resized = (1600, 1300);
    host.session().resize(resized.0, resized.1, 1.0);
    until("a frame at the new size", || {
        poll(&mut host, &mut seen);
        host.frame().filter(|frame| (frame.width, frame.height) == resized).map(|_| ())
    });
    close(&mut host);
}

/// A save the guest never answers fails with `session.ended` when the guest goes: the host's user
/// hears that the save was lost.
#[test]
fn a_request_open_when_the_guest_goes_fails() {
    if craft_dock::is_docked() {
        let device = |_: &wgpu::Adapter| wgpu::DeviceDescriptor::default();
        let mut guest = Guest::connect_with(&app("leaver"), Vec::new(), &[DOCUMENT], Vec::new(), &device).expect("guest handshake");
        let ctx = egui::Context::default();
        loop {
            guest.wait(Duration::from_secs(1), &ctx);
            if craft_dock::document::take_save_request(&ctx).is_some() {
                std::process::exit(0);
            }
        }
    }
    let Some(gpu) = host_gpu() else { return };
    let mut host = spawn(&gpu, "a_request_open_when_the_guest_goes_fails", config(SIZE.0, SIZE.1, Vec::new()));
    until("the guest's hello", || {
        pump(&mut host);
        host.session().is_connected().then_some(())
    });
    let req = host.session().save().expect("save");
    let mut events = Vec::new();
    until("Exited", || {
        events.extend(pump(&mut host));
        events.iter().any(|event| matches!(event, HostEvent::Exited(_))).then_some(())
    });
    let failure = events.iter().find_map(|event| match event {
        HostEvent::Saved { req: answered, outcome: Err(failure) } if *answered == req => Some(failure.clone()),
        _ => None,
    });
    let failure = failure.expect("the open save fails when the guest goes");
    assert_eq!(failure.code, craft_dock::session::ENDED);
}

// ---------------------------------------------------------------------------------------------
// A real app as the guest
// ---------------------------------------------------------------------------------------------

/// How long a real app may take to start, open its GPU device and draw its first frame.
const APP_START: Duration = Duration::from_secs(180);

/// The real FieldCraft, named by `CRAFT_DOCK_FIELDCRAFT`, docks: it says hello as `fieldcraft` with
/// its tool sets and features, lists its catalogue (commands and jobs), draws its panel and its
/// ribbon placed on its own, answers a command it does not have with a failure, refuses a save
/// outside its caller's roots, keeps its model and its file while the host's design moves between
/// its own file and its unsaved copy, serves its MCP tools to a call, and leaves on `session.close`.
/// Skipped without the variable.
#[test]
fn fieldcraft_docks() {
    if craft_dock::is_docked() {
        return;
    }
    let Some(program) = std::env::var_os(craft_dock::locate::FIELDCRAFT.env) else {
        eprintln!("skipped: {} names no FieldCraft program", craft_dock::locate::FIELDCRAFT.env);
        return;
    };
    let Some(gpu) = host_gpu() else { return };
    let mut host =
        Host::spawn(Command::new(program), &gpu.device, &gpu.queue, &gpu.adapter, config(800, 600, Vec::new()), || {}).expect("spawn FieldCraft");
    let mut seen = Vec::new();
    let (app, tool_sets) = until_within(APP_START, "FieldCraft's hello", || {
        poll(&mut host, &mut seen);
        seen.iter().find_map(|event| match event {
            HostEvent::Connected { app, tool_sets } => Some((app.clone(), tool_sets.len())),
            _ => None,
        })
    });
    assert_eq!(app.id, "fieldcraft");
    assert!(tool_sets > 0, "FieldCraft offers its tool sets");
    for feature in [DOCUMENT, COMMANDS, DESIGN, VIEW, LOOK, SURFACES] {
        assert!(host.session().speaks(feature), "the session agreed {feature:?}");
    }
    until_within(APP_START, "FieldCraft's first frame", || {
        poll(&mut host, &mut seen);
        host.frame().map(|_| ())
    });
    let listed = host.session().list_commands(None).expect("list");
    let catalogue = until("FieldCraft's catalogue", || {
        poll(&mut host, &mut seen);
        seen.iter().find_map(|event| match event {
            HostEvent::Catalogue { req, result } if *req == listed => Some(result.clone()),
            _ => None,
        })
    })
    .expect("a catalogue");
    let long: Vec<&str> = catalogue.commands.iter().filter(|command| command.long).map(|command| command.name.as_str()).collect();
    assert!(catalogue.commands.len() > long.len() && !long.is_empty(), "FieldCraft's catalogue has commands and jobs: {long:?}");
    host.place_part(Role::Ribbon, 1200, 80, 1.0, None);
    until("FieldCraft's ribbon on its own", || {
        poll(&mut host, &mut seen);
        host.frame_of(Surface::Part(Role::Ribbon)).map(|_| ())
    });
    let asked = host.session().run(run_of("no.such.method", serde_json::json!({})), None).expect("run");
    let answer = until("FieldCraft's answer", || {
        poll(&mut host, &mut seen);
        seen.iter().find_map(|event| match event {
            HostEvent::Ran { req, result } if *req == asked => Some(result.clone()),
            _ => None,
        })
    });
    let failure = answer.expect_err("a command FieldCraft does not have fails");
    assert_eq!(failure.class, Class::Unavailable, "{failure:?}");
    // A run kept to its caller's roots writes nowhere else.
    let base = std::env::temp_dir().join(format!("craft-dock-roots-{}", std::process::id()));
    let (inside, outside) = (base.join("inside"), base.join("outside"));
    for folder in [&inside, &outside] {
        std::fs::create_dir_all(folder).expect("a folder");
    }
    let target = outside.join("model.fieldcraft");
    let save = craft_dock::commands::Run {
        roots: Some(vec![inside.to_string_lossy().into_owned()]),
        ..run_of("file.save_as", serde_json::json!({"path": target.to_string_lossy()}))
    };
    let saved = host.session().run(save, None).expect("run");
    let answer = until("FieldCraft's save", || {
        poll(&mut host, &mut seen);
        seen.iter().find_map(|event| match event {
            HostEvent::Ran { req, result } if *req == saved => Some(result.clone()),
            _ => None,
        })
    });
    let refused = answer.expect_err("a save outside the roots is refused");
    assert_eq!((refused.class, refused.code.as_str()), (Class::Refused, "commands.failed"), "{refused:?}");
    assert!(!target.exists(), "nothing was written outside the roots");
    keeps_its_model_across_the_designs_files(&mut host, &mut seen, &base, &inside);
    let _ = std::fs::remove_dir_all(&base);
    // Its MCP tools, for the host's agents: listed, and one called.
    assert!(host.session().speaks(craft_dock::mcp::MCP), "the session agreed mcp");
    let listed = host.session().mcp_tools().expect("mcp.tools");
    let tools = until("FieldCraft's tools", || {
        poll(&mut host, &mut seen);
        seen.iter().find_map(|event| match event {
            HostEvent::McpTools { req, result } if *req == listed => Some(result.clone()),
            _ => None,
        })
    })
    .expect("its tools");
    assert!(tools.iter().any(|tool| tool["name"] == "execute"), "FieldCraft serves execute: {tools:?}");
    let call = host.session().mcp_call("execute", serde_json::json!({"command": "model.info"}), None, APP_START).expect("mcp.call");
    let called = until("FieldCraft's tool call", || {
        poll(&mut host, &mut seen);
        seen.iter().find_map(|event| match event {
            HostEvent::McpCalled { req, result } if *req == call => Some(result.clone()),
            _ => None,
        })
    })
    .expect("execute model.info answers");
    assert_ne!(called["isError"], true, "{called}");
    eprintln!("FieldCraft {} docked; its answer to an unknown command: {failure}; to a save outside its roots: {refused}", app.version);
    close(&mut host);
}

/// A saved design in the host, its model saved by the host into `inside` (the caller's roots):
/// an edit moves the design to the host's copy of its unsaved changes, and a save moves it back.
/// Both are the same design, so FieldCraft keeps its model, and the host's save writes the model's
/// file each time, with no file chooser.
fn keeps_its_model_across_the_designs_files(host: &mut Host, seen: &mut Vec<HostEvent>, base: &std::path::Path, inside: &std::path::Path) {
    let corpus = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../apps/solidcraft-cli/tests/corpus/m0-box-fillet-hole.solidcraft");
    let saved = base.join("design.solidcraft");
    let copy = base.join("cache").join("design-1.solidcraft");
    std::fs::create_dir_all(base.join("cache")).expect("the host's cache folder");
    for file in [&saved, &copy] {
        std::fs::copy(&corpus, file).expect("the design");
    }
    let design = craft_dock::DesignId(1);
    let name = |path: &std::path::Path| path.to_string_lossy().into_owned();
    // The host gives the design's bytes, and where it keeps them when it saved it.
    let give = |host: &mut Host, seen: &mut Vec<HostEvent>, file: &std::path::Path, what: &str| {
        let bytes = std::fs::read(file).expect("the design's bytes");
        let kept = (file == saved.as_path()).then(|| name(file));
        let req = host.session().set_design(design, "design", &bytes, kept, Vec::new()).expect("set_design");
        let taken = until_within(APP_START, what, || {
            poll(host, seen);
            seen.iter().find_map(|event| match event {
                HostEvent::Design { req: answered, result } if *answered == req => Some(result.clone()),
                _ => None,
            })
        });
        taken.unwrap_or_else(|failure| panic!("{what}: {failure}"));
    };
    let ran = |host: &mut Host, seen: &mut Vec<HostEvent>, run: craft_dock::commands::Run| {
        let req = host.session().run(run, None).expect("run");
        until_within(APP_START, "FieldCraft's answer", || {
            poll(host, seen);
            seen.iter().find_map(|event| match event {
                HostEvent::Ran { req: answered, result } if *answered == req => Some(result.clone()),
                _ => None,
            })
        })
    };
    let host_save = |host: &mut Host, seen: &mut Vec<HostEvent>| {
        let req = host.session().save().expect("save");
        until_within(APP_START, "FieldCraft's answer to the host's save", || {
            poll(host, seen);
            seen.iter().find_map(|event| match event {
                HostEvent::Saved { req: answered, outcome } if *answered == req => Some(outcome.clone()),
                _ => None,
            })
        })
    };
    give(host, seen, &saved, "the saved design");
    let study = name(&inside.join("study.fieldcraft"));
    let save_as = craft_dock::commands::Run { roots: Some(vec![name(inside)]), ..run_of("file.save_as", serde_json::json!({"path": study})) };
    ran(host, seen, save_as).expect("the host's save_as into the roots");
    ran(host, seen, run_of("model.reference_point.create", serde_json::json!({"name": "RP", "xyz": [1, 2, 3]}))).expect("a reference point");
    let info = |host: &mut Host, seen: &mut Vec<HostEvent>| {
        ran(host, seen, run_of("model.info", serde_json::json!({}))).expect("model.info")["definitions"].clone()
    };
    let model = info(host, seen);
    assert_ne!(model, serde_json::json!({}), "the model has its definitions");

    give(host, seen, &copy, "the design's unsaved copy, after an edit");
    std::fs::remove_file(&study).expect("the study's file");
    let outcome = host_save(host, seen);
    assert_eq!(outcome, Ok(SaveOutcome::Saved { path: study.clone() }), "the host's save writes the model's file");
    assert!(std::path::Path::new(&study).is_file(), "the model's file is written again");
    assert_eq!(info(host, seen), model, "the edit kept FieldCraft's model");

    give(host, seen, &saved, "the saved design, after the host saved it");
    assert_eq!(host_save(host, seen), Ok(SaveOutcome::Saved { path: study.clone() }), "the host's save after the design's own");
    assert_eq!(info(host, seen), model, "the host's save kept FieldCraft's model");
}

// ---------------------------------------------------------------------------------------------
// Ending: crash, close, protocol mismatch
// ---------------------------------------------------------------------------------------------

/// A guest that dies without a word is reported as exited.
#[test]
fn guest_crash_is_reported() {
    if craft_dock::is_docked() {
        let mut guest = Guest::connect(&app("crasher"), Vec::new()).expect("guest handshake");
        let index = guest.acquire().expect("free texture");
        let encoder = guest.device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let submission = guest.queue.submit([encoder.finish()]);
        guest.present(index, submission).expect("present");
        std::process::exit(3);
    }
    let Some(gpu) = host_gpu() else { return };
    let mut host = spawn(&gpu, "guest_crash_is_reported", config(SIZE.0, SIZE.1, Vec::new()));
    let reason = until("Exited after the crash", || {
        pump(&mut host).into_iter().find_map(|event| match event {
            HostEvent::Exited(reason) => Some(reason),
            HostEvent::Warning(message) => panic!("host warning: {message}"),
            _ => None,
        })
    });
    assert!(host.session().has_exited());
    eprintln!("crash reported as: {reason}");
}

/// Dropping the host asks the guest to close; the guest leaves through `session.close` by itself (it
/// writes a marker on the way out) within the time the host gives it before killing it, and the
/// host's drop does not wait for it.
#[test]
fn host_close_ends_guest_cleanly() {
    if craft_dock::is_docked() {
        run_app_guest();
        let marker = std::env::var_os(ENV_MARKER).expect("marker path");
        std::fs::write(marker, b"left through session.close").expect("write marker");
        return;
    }
    let Some(gpu) = host_gpu() else { return };
    let marker: PathBuf = std::env::temp_dir().join(format!("craft-dock-marker-{}", std::process::id()));
    let _ = std::fs::remove_file(&marker);
    let mut command = guest_command("host_close_ends_guest_cleanly");
    command.env(ENV_MARKER, &marker);
    let mut host = Host::spawn(command, &gpu.device, &gpu.queue, &gpu.adapter, config(SIZE.0, SIZE.1, Vec::new()), || {}).expect("spawn guest");
    until_frame(&gpu, &mut host, SIZE, bgra(BASE), "the first frame");
    let started = Instant::now();
    drop(host);
    let dropped = started.elapsed();
    assert!(dropped < craft_dock::host::CLOSE_GRACE, "the host's drop waited {dropped:?} for the guest");
    let written = until_within(craft_dock::host::CLOSE_GRACE, "the guest's marker", || std::fs::read(&marker).ok());
    let took = started.elapsed();
    let _ = std::fs::remove_file(&marker);
    assert_eq!(written, b"left through session.close");
    eprintln!("the host's drop took {dropped:?}; the guest left {took:?} after it");
}

/// The guest's end of the channel, read on a thread of its own: for tests that speak the protocol
/// by hand.
fn raw_guest() -> (craft_dock::transport::desktop::Sender, std::sync::mpsc::Receiver<Received<Envelope, craft_dock::transport::desktop::Fd>>) {
    let (tx, receiver) = craft_dock::transport::desktop::connect_to_host().expect("channel");
    let (forward, rx) = std::sync::mpsc::channel();
    receiver.listen(move |received| drop(forward.send(received))).expect("reader");
    (tx, rx)
}

/// A request of the guest's, numbered `req`.
fn request(req: u64, method: &str, params: serde_json::Value) -> Envelope {
    Envelope::Request(Request { req, method: method.into(), params, timeout_ms: None })
}

/// The next response, skipping notes (the host's tool sets after the handshake).
fn response(rx: &std::sync::mpsc::Receiver<Received<Envelope, craft_dock::transport::desktop::Fd>>) -> Response {
    loop {
        match rx.recv_timeout(TIMEOUT).expect("a message from the host") {
            Received::Message(Envelope::Response(response), _) => return response,
            Received::Message(..) => {}
            other => panic!("the channel ended: {other:?}"),
        }
    }
}

/// A guest of another protocol version is refused at `session.hello`, with `session.protocol`.
#[test]
fn protocol_mismatch_is_refused() {
    if craft_dock::is_docked() {
        let (mut tx, rx) = raw_guest();
        let hello = serde_json::json!({"protocol": 999, "app": app("future"), "features": {"core": craft_dock::session::CORE.1, "frames": 1}});
        tx.send(&request(1, "session.hello", hello), Vec::new()).expect("send session.hello");
        let refused = response(&rx);
        let failure = refused.outcome.expect_err("the host refuses a guest of another protocol");
        assert_eq!((refused.res, failure.class, failure.code.as_str()), (1, Class::Refused, "session.protocol"));
        return;
    }
    let Some(gpu) = host_gpu() else { return };
    let mut host = spawn(&gpu, "protocol_mismatch_is_refused", config(SIZE.0, SIZE.1, Vec::new()));
    let reason = until("Exited for the version", || {
        pump(&mut host).into_iter().find_map(|event| match event {
            HostEvent::Exited(reason) => Some(reason),
            HostEvent::Connected { .. } => panic!("a guest of protocol 999 was welcomed"),
            _ => None,
        })
    });
    assert!(reason.contains("999"), "the reason names the version: {reason}");
}

/// A host answers a guest's `session.ping`, refuses a method it does not have with
/// `core.unknown_method`, and ends the session on a note it does not know, saying why.
#[test]
fn the_host_answers_and_refuses_by_the_envelope() {
    if craft_dock::is_docked() {
        let (mut tx, rx) = raw_guest();
        let hello = serde_json::json!({"protocol": 2, "app": app("raw"), "features": {"core": craft_dock::session::CORE.1, "frames": 1}});
        tx.send(&request(1, "session.hello", hello), Vec::new()).expect("send session.hello");
        assert!(response(&rx).outcome.is_ok(), "the host welcomes the guest");
        tx.send(&request(2, "session.ping", serde_json::json!({})), Vec::new()).expect("send session.ping");
        assert_eq!(response(&rx), Response { res: 2, outcome: Ok(serde_json::json!({})) });
        tx.send(&request(3, "nothing.here", serde_json::json!({})), Vec::new()).expect("send an unknown method");
        let refused = response(&rx);
        assert_eq!((refused.res, refused.outcome.map_err(|failure| failure.code)), (3, Err("core.unknown_method".to_owned())));
        tx.send(&Envelope::note("nothing.happened", serde_json::json!({})), Vec::new()).expect("send an unknown note");
        // The host says what was wrong, then ends the session.
        loop {
            match rx.recv_timeout(TIMEOUT).expect("the host's session.error") {
                Received::Message(Envelope::Note(note), _) if note.note == "session.error" => break,
                Received::Message(..) => {}
                other => panic!("the channel ended before session.error: {other:?}"),
            }
        }
        return;
    }
    let Some(gpu) = host_gpu() else { return };
    let mut host = spawn(&gpu, "the_host_answers_and_refuses_by_the_envelope", config(SIZE.0, SIZE.1, Vec::new()));
    let reason = until("Exited for the unknown note", || {
        pump(&mut host).into_iter().find_map(|event| match event {
            HostEvent::Exited(reason) => Some(reason),
            _ => None,
        })
    });
    assert!(reason.contains("nothing.happened"), "the reason names the note: {reason}");
}

/// The host follows its latest move only (feature `undock`): an `undock.out` refused after the host
/// had moved the guest in and out again leaves the guest where the newest move put it.
#[test]
fn the_host_follows_its_latest_move() {
    if craft_dock::is_docked() {
        let (mut tx, rx) = raw_guest();
        let hello =
            serde_json::json!({"protocol": 2, "app": app("raw"), "features": {"core": craft_dock::session::CORE.1, "frames": 1, "undock": 1}});
        tx.send(&request(1, "session.hello", hello), Vec::new()).expect("send session.hello");
        assert!(response(&rx).outcome.is_ok(), "the host welcomes the guest");
        let mut moves = Vec::new();
        while moves.len() < 3 {
            match rx.recv_timeout(TIMEOUT).expect("the host's moves") {
                Received::Message(Envelope::Request(Request { req, method, .. }), _) => moves.push((req, method)),
                Received::Message(..) => {}
                other => panic!("the channel ended before the moves: {other:?}"),
            }
        }
        let methods: Vec<&str> = moves.iter().map(|(_, method)| method.as_str()).collect();
        assert_eq!(methods, ["undock.out", "undock.in", "undock.out"]);
        // The newer two answered first; the oldest refused last.
        for (req, _) in &moves[1..] {
            tx.send(&Envelope::response(*req, Ok(serde_json::json!({}))), Vec::new()).expect("answer a move");
        }
        let refused = Failure::refused(craft_dock::protocol::codes::UNDOCK_REFUSED, "refused late");
        tx.send(&Envelope::response(moves[0].0, Err(refused)), Vec::new()).expect("refuse the first move");
        loop {
            match rx.recv_timeout(TIMEOUT).expect("the host's session.close") {
                Received::Message(Envelope::Request(Request { req, method, .. }), _) if method == "session.close" => {
                    tx.send(&Envelope::response(req, Ok(serde_json::json!({}))), Vec::new()).expect("answer session.close");
                    return;
                }
                Received::Message(..) => {}
                other => panic!("the channel ended before session.close: {other:?}"),
            }
        }
    }
    let Some(gpu) = host_gpu() else { return };
    let mut host = spawn(&gpu, "the_host_follows_its_latest_move", config(SIZE.0, SIZE.1, Vec::new()));
    until("Connected", || pump(&mut host).into_iter().any(|event| matches!(event, HostEvent::Connected { .. })).then_some(()));
    let first = host.session().undock(None).expect("undock.out");
    let back = host.session().dock().expect("undock.in");
    let last = host.session().undock(None).expect("undock.out again");
    let mut answers = Vec::new();
    until("the three answers", || {
        for event in pump(&mut host) {
            match event {
                HostEvent::Undocked { req, result } | HostEvent::Docked { req, result } => answers.push((req, result.is_ok())),
                HostEvent::Exited(reason) => panic!("guest exited: {reason}"),
                _ => {}
            }
        }
        (answers.len() == 3).then_some(())
    });
    assert_eq!(answers, [(back, true), (last, true), (first, false)]);
    assert!(host.session().is_undocked(), "the newest move put the guest out");
    close(&mut host);
}
