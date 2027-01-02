//! `ui.screenshot`: a picture of the window as it is presented, for a control request. The
//! window asks egui for a frame a few frames after the request (a view that just moved settles
//! first), saves it where the request says and answers; a hidden window, a request whose agent
//! chat turn ended, or no frame within 8 s is answered at once with why.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{Receiver, Sender, channel};

use egui::ColorImage;
use serde_json::{Value, json};
use solidcraft_control::{cancelled_chat_response, chat_turn_cancelled};

use crate::window::hidden;

/// A frame asked for: its token, the time (ms) from which it may be taken, and the frames drawn
/// since it was asked for.
pub type Queued = (u64, f64, u32);

/// A request waiting for its frame: its token, where to save it, where to answer, and the time
/// (ms) after which no frame is coming.
pub type Pending = (u64, Option<String>, Sender<Value>, f64);

/// A frame egui handed back, by its token.
pub type Shot = (u64, Arc<ColorImage>);

/// The window's screenshots in flight. The app may queue frames of its own (an issue report's)
/// with tokens from [`Shots::token`]; [`Shots::collect`] hands those back.
pub struct Shots {
    /// The error a request gets when the window presents no frame: the app's words, which may
    /// name its other ways to a picture.
    no_frame: String,
    /// The last token given out.
    pub token: u64,
    /// Frames asked for and not yet requested from egui.
    pub queued: Vec<Queued>,
    /// Control requests waiting for their frame.
    pub pending: Vec<Pending>,
    /// The agent chat turn of each pending request that belongs to one.
    turns: HashMap<u64, Arc<AtomicBool>>,
    /// Frames egui hands back; egui calls back, [`Shots::collect`] reads them.
    tx: Sender<Shot>,
    rx: Receiver<Shot>,
}

impl Shots {
    /// No screenshots in flight; a request the window presents no frame for is answered with the
    /// error `no_frame`.
    pub fn new(no_frame: impl Into<String>) -> Self {
        let (tx, rx) = channel();
        Shots { no_frame: no_frame.into(), token: 0, queued: Vec::new(), pending: Vec::new(), turns: HashMap::new(), tx, rx }
    }

    /// Take the window's picture for a request that answers on `reply`, saved at `path`; `turn`:
    /// the agent chat turn it belongs to. `now` is in ms. A window that is minimised or covered
    /// (another macOS Space) presents no frame: that is said at once rather than after the
    /// deadline (#1677).
    pub fn request(&mut self, ctx: &egui::Context, path: Option<String>, reply: Sender<Value>, turn: Option<Arc<AtomicBool>>, now: f64) {
        let _ = self.request_token(ctx, path, reply, turn, now);
    }

    /// Like [`Shots::request`], returning the issued token when the request was queued (or `None`
    /// if the window was hidden and answered immediately).
    pub fn request_token(
        &mut self,
        ctx: &egui::Context,
        path: Option<String>,
        reply: Sender<Value>,
        turn: Option<Arc<AtomicBool>>,
        now: f64,
    ) -> Option<u64> {
        if hidden(ctx) {
            let _ = reply.send(json!({"ok": false, "hidden": true, "error": self.no_frame}));
            return None;
        }
        self.token += 1;
        let token = self.token;
        if let Some(turn) = turn {
            self.turns.insert(token, turn);
        }
        self.queued.push((token, now + 150.0, 0));
        self.pending.push((token, path, reply, now + 8000.0));
        Some(token)
    }

    /// Refuse any in-flight screenshot for which `predicate(token)` returns a reply (for example
    /// when a confined caller's active design changed before capture or collection, #26031).
    pub fn refuse_matching(&mut self, mut predicate: impl FnMut(u64) -> Option<Value>) {
        let turns = &mut self.turns;
        let queued = &mut self.queued;
        self.pending.retain(|(token, _, reply, _)| {
            if let Some(response) = predicate(*token) {
                turns.remove(token);
                queued.retain(|(waiting, ..)| waiting != token);
                let _ = reply.send(response);
                false
            } else {
                true
            }
        });
    }

    /// Refuse any in-flight screenshot belonging to `turn` (for example when its tab moves to the
    /// background, so the screenshot never captures another tab).
    pub fn refuse_turn(&mut self, turn: &Arc<AtomicBool>, response: Value) {
        let turns = &mut self.turns;
        let queued = &mut self.queued;
        self.pending.retain(|(token, _, reply, _)| {
            if turns.get(token).is_some_and(|t| Arc::ptr_eq(t, turn)) {
                turns.remove(token);
                queued.retain(|(waiting, ..)| waiting != token);
                let _ = reply.send(response.clone());
                false
            } else {
                true
            }
        });
    }

    /// Each frame: ask egui for the frames that are due, three frames after their request at the
    /// earliest. `settled`: the view is drawn at full quality; a view that keeps moving is taken
    /// as it is half a second later (#7165).
    pub fn issue(&mut self, ctx: &egui::Context, settled: bool, now: f64) {
        let shot_tx = &self.tx;
        self.queued.retain_mut(|(token, at, frames)| {
            *frames += 1;
            if now >= *at && *frames >= 3 && (settled || now >= *at + 500.0) {
                let (token, tx, ctx2) = (*token, shot_tx.clone(), ctx.clone());
                ctx.request_screenshot(move |image| {
                    let _ = tx.send((token, image));
                    ctx2.request_repaint();
                });
                false
            } else {
                true
            }
        });
        if !self.queued.is_empty() || !self.pending.is_empty() {
            ctx.request_repaint_after(std::time::Duration::from_millis(16));
        }
    }

    /// Each frame: answer the requests whose frame came, saving it with `save` (the reply), and
    /// those whose turn ended or that wait in vain. `save` gets the request's token, the frame, the
    /// path to save it at and the chat turn that asked. `others`: the app waits for frames of its own;
    /// then every frame that came this frame is handed back, for the app to take its own from.
    pub fn collect(
        &mut self,
        ctx: &egui::Context,
        now: f64,
        others: bool,
        save: impl Fn(u64, &Arc<ColorImage>, Option<&str>, Option<&Arc<AtomicBool>>) -> Value,
    ) -> Vec<Shot> {
        // A screenshot requested in one tab must never return or save a frame of another.
        let turns = &mut self.turns;
        let queued = &mut self.queued;
        self.pending.retain(|(token, _, reply, _)| {
            if chat_turn_cancelled(turns.get(token).map(Arc::as_ref)) {
                turns.remove(token);
                queued.retain(|(waiting, ..)| waiting != token);
                let _ = reply.send(cancelled_chat_response());
                false
            } else {
                true
            }
        });
        // Drained every frame: a shot that comes after its request was cancelled or timed out
        // is dropped here instead of waiting in the channel.
        let shots: Vec<Shot> = self.rx.try_iter().collect();
        if self.pending.is_empty() && !others {
            return Vec::new();
        }
        for (token, image) in &shots {
            if let Some(i) = self.pending.iter().position(|(t, ..)| t == token) {
                let (_, path, reply, _) = self.pending.remove(i);
                let turn = self.turns.remove(token);
                let _ = reply.send(save(*token, image, path.as_deref(), turn.as_ref()));
            }
        }
        // Hidden while waiting: no frame is coming.
        let hidden = hidden(ctx);
        let (turns, no_frame) = (&mut self.turns, &self.no_frame);
        self.pending.retain(|(token, _, reply, deadline)| {
            if now < *deadline && !hidden {
                return true;
            }
            let _ = reply.send(json!({"ok": false, "error": no_frame}));
            turns.remove(token);
            false
        });
        shots
    }
}

/// `image` in the format `path`'s extension names (a PNG for `.png`).
pub fn encode(image: &ColorImage, path: &str) -> Result<Vec<u8>, String> {
    let [w, h] = image.resolution();
    let mut buf = Vec::with_capacity(w * h * 4);
    for c in image.pixels() {
        buf.extend_from_slice(&c.to_array());
    }
    let img = image::RgbaImage::from_raw(w as u32, h as u32, buf).ok_or("bad image")?;
    let format = image::ImageFormat::from_path(path).map_err(|e| e.to_string())?;
    let mut bytes = std::io::Cursor::new(Vec::new());
    img.write_to(&mut bytes, format).map_err(|e| e.to_string())?;
    Ok(bytes.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The app's reply for no frame.
    const NO_FRAME: &str = "no frame here";

    fn pixel_image() -> Arc<ColorImage> {
        Arc::new(ColorImage::new([4, 3], vec![egui::Color32::from_rgb(10, 20, 30); 12]))
    }

    /// A request is answered with its frame once egui hands it back, saved as the app saves it;
    /// a frame of the app's own is handed back to it; a request whose frame never comes is
    /// answered after its deadline.
    #[test]
    fn a_request_is_answered_with_its_frame_or_its_deadline() {
        let ctx = egui::Context::default();
        let mut shots = Shots::new(NO_FRAME);
        let (reply, answer) = channel();
        shots.request(&ctx, Some("a.png".into()), reply, None, 0.0);
        assert_eq!((shots.token, shots.queued.len(), shots.pending.len()), (1, 1, 1));
        // The frame egui hands back, and one the app asked for itself.
        shots.queued.clear();
        let _ = shots.tx.send((1, pixel_image()));
        let _ = shots.tx.send((2, pixel_image()));
        let save = |_: u64, image: &Arc<ColorImage>, path: Option<&str>, turn: Option<&Arc<AtomicBool>>| json!({"path": path, "width": image.resolution()[0], "chat": turn.is_some()});
        let back = shots.collect(&ctx, 1.0, true, save);
        assert_eq!(back.iter().map(|(t, _)| *t).collect::<Vec<_>>(), [1, 2]);
        assert_eq!(answer.try_recv().ok(), Some(json!({"path": "a.png", "width": 4, "chat": false})));
        assert!(shots.pending.is_empty());

        // The chat turn that asked goes with its frame.
        let (reply, answer) = channel();
        let turn = Arc::new(AtomicBool::new(true));
        shots.request(&ctx, None, reply, Some(Arc::clone(&turn)), 0.0);
        let _ = shots.tx.send((shots.token, pixel_image()));
        shots.collect(&ctx, 1.0, false, |_, _, _, asked| json!(asked.is_some_and(|asked| Arc::ptr_eq(asked, &turn))));
        assert_eq!(answer.try_recv().ok(), Some(json!(true)));

        let (reply, late) = channel();
        shots.request(&ctx, None, reply, None, 0.0);
        assert!(shots.collect(&ctx, 7999.0, false, save).is_empty());
        assert!(late.try_recv().is_err(), "still waiting");
        shots.collect(&ctx, 8000.0, false, save);
        assert_eq!(late.try_recv().ok(), Some(json!({"ok": false, "error": NO_FRAME})));
    }

    /// A request whose agent chat turn ended is answered so, and its frame is never taken.
    #[test]
    fn a_request_whose_turn_ended_is_refused() {
        let ctx = egui::Context::default();
        let mut shots = Shots::new(NO_FRAME);
        let (reply, answer) = channel();
        let turn = Arc::new(AtomicBool::new(true));
        shots.request(&ctx, None, reply, Some(Arc::clone(&turn)), 0.0);
        turn.store(false, std::sync::atomic::Ordering::Relaxed);
        shots.collect(&ctx, 1.0, false, |_, _, _, _| Value::Null);
        assert_eq!(answer.try_recv().ok(), Some(cancelled_chat_response()));
        assert!(shots.queued.is_empty() && shots.pending.is_empty());
    }

    /// One frame of a window that is minimised (`hidden`) or shown, running `f`.
    fn frame(ctx: &egui::Context, hidden: bool, f: impl FnMut(&egui::Context)) {
        let mut raw = egui::RawInput::default();
        let info = egui::ViewportInfo { minimized: Some(hidden), occluded: Some(false), ..Default::default() };
        raw.viewports.insert(egui::ViewportId::ROOT, info);
        // No painter takes the frame's textures here.
        ctx.run_pass(raw, f).textures_delta.clear();
    }

    /// A frame is asked of egui 150 ms after its request at the earliest and on its third frame;
    /// a view that keeps moving is taken as it is 500 ms after that.
    #[test]
    fn a_frame_is_taken_once_the_view_settles() {
        let ctx = egui::Context::default();
        let mut shots = Shots::new(NO_FRAME);
        let (reply, _answer) = channel();
        shots.request(&ctx, None, reply.clone(), None, 0.0);
        shots.issue(&ctx, true, 200.0);
        shots.issue(&ctx, true, 200.0);
        assert_eq!(shots.queued.len(), 1, "two frames drawn");
        shots.issue(&ctx, true, 200.0);
        assert!(shots.queued.is_empty(), "the third frame is taken");

        shots.request(&ctx, None, reply.clone(), None, 0.0);
        for _ in 0..3 {
            shots.issue(&ctx, true, 149.0);
        }
        assert_eq!(shots.queued.len(), 1, "too soon");
        shots.issue(&ctx, true, 150.0);
        assert!(shots.queued.is_empty());

        shots.request(&ctx, None, reply, None, 0.0);
        for _ in 0..3 {
            shots.issue(&ctx, false, 649.0);
        }
        assert_eq!(shots.queued.len(), 1, "still moving");
        shots.issue(&ctx, false, 650.0);
        assert!(shots.queued.is_empty(), "taken as it is");
        assert_eq!(shots.pending.len(), 3, "every request still waits for its frame");
    }

    /// A hidden window refuses a request at once, and answers one that waits when it hides.
    #[test]
    fn a_hidden_window_answers_at_once() {
        let ctx = egui::Context::default();
        let mut shots = Shots::new(NO_FRAME);
        let (reply, answer) = channel();
        frame(&ctx, true, |ctx| shots.request(ctx, None, reply.clone(), None, 0.0));
        assert_eq!(answer.try_recv().ok(), Some(json!({"ok": false, "hidden": true, "error": NO_FRAME})));
        assert_eq!((shots.token, shots.queued.len(), shots.pending.len()), (0, 0, 0));

        frame(&ctx, false, |ctx| shots.request(ctx, None, reply.clone(), None, 0.0));
        frame(&ctx, false, |ctx| {
            shots.collect(ctx, 1.0, false, |_, _, _, _| Value::Null);
        });
        assert!(answer.try_recv().is_err(), "shown: still waiting");
        frame(&ctx, true, |ctx| {
            shots.collect(ctx, 2.0, false, |_, _, _, _| Value::Null);
        });
        assert_eq!(answer.try_recv().ok(), Some(json!({"ok": false, "error": NO_FRAME})));
        assert!(shots.pending.is_empty());
    }

    /// With nothing waiting, the frames that came are dropped, not kept for a later request.
    #[test]
    fn frames_nobody_waits_for_are_dropped() {
        let ctx = egui::Context::default();
        let mut shots = Shots::new(NO_FRAME);
        let _ = shots.tx.send((5, pixel_image()));
        assert!(shots.collect(&ctx, 0.0, false, |_, _, _, _| Value::Null).is_empty());
        assert!(shots.collect(&ctx, 1.0, true, |_, _, _, _| Value::Null).is_empty(), "the frame was dropped");
    }

    /// The saved bytes are the format the path names.
    #[test]
    fn a_png_path_gets_a_png() {
        let bytes = encode(&pixel_image(), "shot.png").unwrap();
        assert!(bytes.starts_with(b"\x89PNG"), "{:?}", bytes.get(..8));
        assert!(encode(&pixel_image(), "shot.nope").is_err());
    }
}
