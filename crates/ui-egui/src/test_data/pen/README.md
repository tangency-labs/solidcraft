# Pen recordings

Each pen backend is a thin listener and a pure mapping function into the pen model
(`crates/ui-egui/src/pen.rs`). We can't put every pen on every platform in CI, so the mapping is
tested from recordings: the raw events a platform reported, one JSON object a line, and next to
each the samples they must map to.

| File | Backend | Where it comes from |
|---|---|---|
| `spec-hover-tap-barrel-eraser.jsonl` | web (`apps/solidcraft-web/src/pen.rs`) | Written by hand from the button and pressure values the W3C Pointer Events specification gives for a pen. It is not a recording of a device. |
| `chrome155-linux-elan2513.jsonl` | web | HP Envy x360 15-fe1xxx, its ELAN2513 pen (two barrel buttons, no eraser end), Plasma 6.8 on Wayland, Chrome 155. Recorded 2026-11-29: hover, taps, drags, both buttons. |
| `firefox158-linux-elan2513.jsonl` | web | The same laptop and pen in Firefox 158, the same day. |
| `chrome155-linux-elan2513-pen-then-finger.jsonl` | the web backend, then the app (`a_finger_after_the_pen_moves_the_view` in `apps/solidcraft-web/src/pen.rs`) | The HP Envy x360's pen and touchscreen in Chrome 155 on Linux, from a beta session, 2026-11-30, with the Sample Plate open: one page's pointer events of the pen, the finger and the touchpad, and the finger's touch events, from the app's first frame. Pen taps, finger drags, a pen tap on Extrude, then finger drags with Extrude open. The 16 seconds between those (pen taps that closed Extrude, touchpad clicks) are left out, so Extrude stays open. Each line says its source (`pen`, `touch`, `mouse`, or `touchevent`). No expected file: the test checks which finger drags moved the view. |
| `chrome155-linux-elan2513-two-fingers.jsonl` | the web backend, then the app (`two_fingers_after_the_pen_pan_the_view` in `apps/solidcraft-web/src/pen.rs`) | The HP Envy x360's touchscreen in Chrome 155 on Plasma Wayland, from a plain test page on that laptop, 2026-11-30: one two-finger drag, the fingers' pointer and touch events in the same line format as the file above. Moved 400 points right so it lands on the app's view instead of the panel beside it. The first finger's `touchstart` came with no `pointerdown`. |
| `chrome155-linux-elan2513-taps.jsonl` | the app's click rule (`crates/ui-egui/src/pen.rs`) | The HP Envy x360's pen in Chrome 155 on Linux, from a beta session, 2026-11-30: its 29 taps of under 150 ms, each as its moves and lift relative to the press (points, milliseconds). Not a pointer event recording, so it has no expected file. |
| `chrome55-android7-directstylus.jsonl` | web | NVIDIA Shield Tablet, its passive DirectStylus, Android 7.0, Chrome 55. Recorded 2026-11-29. The first three of nine strokes. |

The three device recordings were made with a test page that logged every pointer event, before
`?pen-record` existed, and converted to its format: the pen's `pointerdown`, `pointermove`,
`pointerup`, `pointercancel`, `lostpointercapture` and `pointerleave`, with `on_canvas` true. The
Shield's page did not log `pointerleave`, and Chrome 55 has no `twist`, which is 0 there.

Browsers on Linux number a pen's two buttons the other way round from the rest (see
`PenButtons` in `crates/ui-egui/src/pen.rs`), so each recording in the test says whether its
browser ran on Linux.

`<name>.expected.jsonl` holds what `<name>.jsonl` maps to: every sample that changes what the pen
is doing, and each run of hovers or moves between them as its phase and how many there were.

## Recording a session in the web app

1. Open the web app with `?pen-record` added to its address and open the browser's console.
2. With the pen: hover in, tap, drag with the barrel button held, flip to the eraser and rub,
   hover out. Leave out what your pen doesn't have.
3. Copy the console's lines that are JSON objects into `<browser>-<system>-<pen>.jsonl` in this
   folder, and add a row to the table above with the device, the system and the browser version.
4. Write its expected file and read it before committing: every phase should be what you did.

   ```sh
   SOLIDCRAFT_PEN_EXPECTED="$PWD/crates/ui-egui/src/test_data/pen" cargo test -p solidcraft-web recordings_map
   ```

5. Add the pair to `RECORDINGS` in `apps/solidcraft-web/src/pen.rs`.

A recording holds positions on the canvas and nothing of the design, the page or the machine.
