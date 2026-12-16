//! Feature `undock` with two real processes: the guest moves into a window of its own and back.
//!
//! A window's event loop must be made on the main thread (winit), which libtest's tests never run
//! on, so this binary has its own harness: started by the host as its guest
//! (`craft_dock::is_docked`), it runs the guest on its main thread; started normally, it runs the
//! host's side of each test the command line selects, as libtest would.

mod common;

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::Duration;

use craft_dock::envelope::Failure;
use craft_dock::{Host, HostEvent};

use common::*;

/// A test: its name, its body, and whether it runs only when asked for (`--ignored`).
type Test = (&'static str, fn(), bool);

const TESTS: &[Test] = &[
    // Opens a window: run with --ignored under a desktop or Xvfb.
    ("undock_and_dock_keep_the_guests_state", undock_and_dock_keep_the_guests_state, true),
    ("an_undocked_guest_closes_with_its_host", an_undocked_guest_closes_with_its_host, true),
    ("a_minimised_window_still_answers_the_host", a_minimised_window_still_answers_the_host, true),
    // Where a display is a variable of the environment.
    ("undock_is_refused_without_a_display", undock_is_refused_without_a_display, !cfg!(all(unix, not(target_vendor = "apple")))),
];

/// The part of libtest's command line that cargo and nextest use: `--list` (with `--format terse`),
/// a name filter (`--exact` for the whole name), `--ignored` and `--include-ignored`.
fn main() {
    if craft_dock::is_docked() {
        // The host names the test it starts the guest for (`guest_command`).
        if std::env::args().any(|arg| arg == "a_minimised_window_still_answers_the_host") {
            return run_answering_guest();
        }
        return run_app_guest();
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    let flag = |name: &str| args.iter().any(|arg| arg == name);
    // The values of `--format`, `--test-threads` and the like are not filters.
    let valued = ["--format", "--test-threads", "--skip", "--color", "-Z"];
    let filter =
        args.iter().enumerate().find(|(at, arg)| !arg.starts_with('-') && !(*at > 0 && valued.contains(&args[at - 1].as_str()))).map(|(_, arg)| arg);
    let wanted = |test: &&Test| {
        let (name, _, ignored) = **test;
        let named = filter.is_none_or(|filter| if flag("--exact") { name == filter.as_str() } else { name.contains(filter.as_str()) });
        named && (flag("--include-ignored") || ignored == flag("--ignored"))
    };
    if flag("--list") {
        for (name, _, _) in TESTS.iter().filter(wanted) {
            println!("{name}: test");
        }
        return;
    }
    let mut failed = 0;
    for (name, test, _) in TESTS.iter().filter(wanted) {
        let passed = catch_unwind(AssertUnwindSafe(test)).is_ok();
        println!("test {name} ... {}", if passed { "ok" } else { "FAILED" });
        failed += usize::from(!passed);
    }
    if failed > 0 {
        std::process::exit(101);
    }
}

/// A click into the panel, pressed and released in two passes as egui needs.
fn click(host: &mut Host) {
    let at = egui::pos2(30.0, 30.0);
    let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    host.send_input(vec![egui::Event::PointerMoved(at), button(true)], true);
    std::thread::sleep(std::time::Duration::from_millis(50));
    host.send_input(vec![button(false)], true);
}

/// The guest's answer to the host's `undock.out` (`docked: false`) or `undock.in` request `req`.
fn until_moved(host: &mut Host, req: u64, docked: bool) -> Result<(), Failure> {
    until("the guest's answer to its move", || {
        pump(host).into_iter().find_map(|event| match event {
            HostEvent::Undocked { req: answered, result } if !docked && answered == req => Some(result),
            HostEvent::Docked { req: answered, result } if docked && answered == req => Some(result),
            HostEvent::Exited(reason) => panic!("guest exited: {reason}"),
            _ => None,
        })
    })
}

/// The guest moves into a window of its own and back, the same process with the same state: a
/// click taken before is still drawn after, and a tool set chosen while it was out shows in its
/// first frame back.
fn undock_and_dock_keep_the_guests_state() {
    let Some(gpu) = host_gpu() else { return };
    let mut host = spawn(&gpu, "undock_and_dock_keep_the_guests_state", config(SIZE.0, SIZE.1, Vec::new()));
    until_frame(&gpu, &mut host, SIZE, bgra(BASE), "the first frame");
    click(&mut host);
    until_frame(&gpu, &mut host, SIZE, bgra(CLICKED), "the frame after the click");

    let out = host.session().undock(None).expect("undock.out");
    assert!(host.session().is_undocked());
    until_moved(&mut host, out, false).expect("the guest's window shows");
    host.session().set_tool_sets(vec!["base".into(), "blue".into()]);
    let back = host.session().dock().expect("undock.in");
    assert!(!host.session().is_undocked());
    until_moved(&mut host, back, true).expect("the guest is back in the panel");
    until_frame(&gpu, &mut host, SIZE, bgra(BLUE_SET), "the tool set chosen while the guest was out");
    host.session().set_tool_sets(vec!["base".into()]);
    until_frame(&gpu, &mut host, SIZE, bgra(CLICKED), "the click taken before the round trip");
    close(&mut host);
}

/// A guest that cannot open a window (no display to open it on) refuses `undock.out` with
/// `undock.refused` and stays in the host's panel, drawing.
fn undock_is_refused_without_a_display() {
    let Some(gpu) = host_gpu() else { return };
    let mut command = guest_command("undock_is_refused_without_a_display");
    command.env_remove("DISPLAY").env_remove("WAYLAND_DISPLAY");
    let mut host = Host::spawn(command, &gpu.device, &gpu.queue, &gpu.adapter, config(SIZE.0, SIZE.1, Vec::new()), || {}).expect("spawn guest");
    until_frame(&gpu, &mut host, SIZE, bgra(BASE), "the first frame");
    let out = host.session().undock(None).expect("undock.out");
    let failure = until_moved(&mut host, out, false).expect_err("no window without a display");
    assert_eq!(failure.code, craft_dock::protocol::codes::UNDOCK_REFUSED);
    assert!(!host.session().is_undocked());
    host.session().set_tool_sets(vec!["blue".into()]);
    until_frame(&gpu, &mut host, SIZE, bgra(BLUE_SET), "a frame in the panel after the refusal");
    close(&mut host);
}

/// A guest in its own window ends with its session: the host's `session.close` closes it, window
/// and all.
fn an_undocked_guest_closes_with_its_host() {
    let Some(gpu) = host_gpu() else { return };
    let mut host = spawn(&gpu, "an_undocked_guest_closes_with_its_host", config(SIZE.0, SIZE.1, Vec::new()));
    until_frame(&gpu, &mut host, SIZE, bgra(BASE), "the first frame");
    let out = host.session().undock(None).expect("undock.out");
    until_moved(&mut host, out, false).expect("the guest's window shows");
    close(&mut host);
    assert!(!host.session().is_undocked(), "a guest that has gone is nowhere");
}

/// How long the host waits for each answer from a guest whose window gets no frames: the guest
/// runs the app at least every `eframe_guest::IDLE` (250 ms) then, so a few seconds is a stall.
const ANSWER_LIMIT: Duration = Duration::from_secs(5);

/// Answers whatever the host asks (feature `commands`, `look`, `design`) in its next pass: `echo`
/// with its params, `minimise` by minimising its own window first.
struct AnsweringApp;

impl eframe::App for AnsweringApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        craft_dock::commands::publish(&ctx, ["echo", "minimise"].iter().map(|name| command(name)).collect());
        for run in craft_dock::commands::take_runs(&ctx) {
            if run.command == "minimise" {
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
            }
            craft_dock::commands::answer(&ctx, run.req, Ok(run.params));
        }
        if let Some((req, _)) = craft_dock::look::take(&ctx) {
            craft_dock::look::answer(&ctx, req, Ok(()));
        }
        for design in craft_dock::design::take_requests(&ctx) {
            if let Some(req) = design.req() {
                craft_dock::design::answer(&ctx, req, Ok(()));
            }
        }
    }
}

fn command(name: &str) -> craft_dock::commands::CommandSpec {
    use craft_dock::commands::{CommandSpec, Effect, Enabled};
    CommandSpec {
        name: name.into(),
        title: name.into(),
        description: format!("the test's {name}"),
        params: serde_json::json!({"type": "object"}),
        result: serde_json::json!({}),
        effect: Effect::Read,
        long: false,
        enabled: Enabled::YES,
    }
}

fn run_answering_guest() {
    let options = craft_dock::eframe_guest::Options { commands: true, look: true, design: true, undock: true, ..Default::default() };
    craft_dock::eframe_guest::run(&app("AnsweringApp"), Vec::new(), options, Box::new(|_| Ok(Box::new(AnsweringApp)))).expect("eframe guest");
}

/// The answer to request `req` among the host's events, once it comes.
fn answered(seen: &[HostEvent], req: u64) -> Option<Result<(), Failure>> {
    seen.iter().find_map(|event| match event {
        HostEvent::Ran { req: answered, result } if *answered == req => Some(result.clone().map(|_| ())),
        HostEvent::LookTaken { req: answered, result } | HostEvent::Design { req: answered, result } if *answered == req => Some(result.clone()),
        _ => None,
    })
}

/// Wait at most [`ANSWER_LIMIT`] for the answer to request `req`, which must be a success.
fn until_answered(host: &mut Host, seen: &mut Vec<HostEvent>, req: u64, what: &str) {
    let result = until_within(ANSWER_LIMIT, what, || {
        poll(host, seen);
        answered(seen, req)
    });
    assert_eq!(result, Ok(()), "{what}");
}

/// A guest whose own window gets no frames (minimised: the compositor sends it no frame callbacks)
/// still answers the host's look, commands and design within a few seconds, and docks back.
fn a_minimised_window_still_answers_the_host() {
    let Some(gpu) = host_gpu() else { return };
    let name = "a_minimised_window_still_answers_the_host";
    let mut host = spawn(&gpu, name, config(SIZE.0, SIZE.1, Vec::new()));
    let mut seen = Vec::new();
    until("the guest's hello", || {
        poll(&mut host, &mut seen);
        host.session().is_connected().then_some(())
    });
    let out = host.session().undock(None).expect("undock.out");
    until_moved(&mut host, out, false).expect("the guest's window shows");

    let minimise =
        host.session().run(craft_dock::commands::Run { name: "minimise".into(), params: serde_json::json!({}), origin: None, roots: None }, None);
    until_answered(&mut host, &mut seen, minimise.expect("run"), "the minimise command");
    // Long enough for the compositor to hide the window and for any frame it had granted to pass.
    let settle = std::time::Instant::now() + Duration::from_secs(2);
    until_within(Duration::from_secs(3), "the window to settle", || {
        poll(&mut host, &mut seen);
        (std::time::Instant::now() >= settle).then_some(())
    });

    let look = craft_dock::protocol::Look {
        dark: false,
        colors: [("accent".to_owned(), vec!["#2050e0ff".to_owned()])].into_iter().collect(),
        ..Default::default()
    };
    let looked = host.session().set_look(&look).expect("a look sent");
    until_answered(&mut host, &mut seen, looked, "the look, minimised");
    let echo =
        host.session().run(craft_dock::commands::Run { name: "echo".into(), params: serde_json::json!({"n": 1}), origin: None, roots: None }, None);
    until_answered(&mut host, &mut seen, echo.expect("run"), "a command, minimised");
    let opened = host.session().set_design(craft_dock::DesignId(1), "part", b"part", None, Vec::new()).expect("design.open");
    until_answered(&mut host, &mut seen, opened, "design.open, minimised");
    let changed = host.session().set_design(craft_dock::DesignId(1), "part", b"part", None, Vec::new()).expect("design.change");
    until_answered(&mut host, &mut seen, changed, "design.change, minimised");

    let back = host.session().dock().expect("undock.in");
    until_within(ANSWER_LIMIT, "the guest back in the panel", || {
        let events = pump(&mut host);
        events.into_iter().find_map(|event| match event {
            HostEvent::Docked { req, result } if req == back => Some(result),
            HostEvent::Exited(reason) => panic!("guest exited: {reason}"),
            _ => None,
        })
    })
    .expect("docked back");
    close(&mut host);
}
