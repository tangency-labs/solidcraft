# Pen recordings

These are raw browser events, one JSON object per line, recorded while testing pen and touch
input. The table keeps the device and session provenance. Tests in
`apps/solidcraft-web/src/pen_replay.rs` replay selected sessions through `pointer_stream`,
`mouse_buttons` and the app's input hook. This tests current behavior without changing it.

| File | Backend | Where it comes from |
|---|---|---|
| `spec-hover-tap-barrel-eraser.jsonl` | web (`apps/solidcraft-web/src/pen_replay.rs`) | Written by hand from the button and pressure values the W3C Pointer Events specification gives for a pen. It is not a recording of a device. |
| `chrome155-linux-elan2513.jsonl` | web | HP Envy x360 15-fe1xxx, its ELAN2513 pen (two barrel buttons, no eraser end), Plasma 6.8 on Wayland, Chrome 155. Recorded 2026-11-29: hover, taps, drags, both buttons. |
| `firefox158-linux-elan2513.jsonl` | web | The same laptop and pen in Firefox 158, the same day. |
| `chrome155-linux-elan2513-pen-then-finger.jsonl` | the web backend, then the app | The HP Envy x360's pen and touchscreen in Chrome 155 on Linux, from a beta session, 2026-11-30, with the Sample Plate open: one page's pointer events of the pen, the finger and the touchpad, and the finger's touch events, from the app's first frame. Pen taps, finger drags, a pen tap on Extrude, then finger drags with Extrude open. The 16 seconds between those (pen taps that closed Extrude, touchpad clicks) are left out, so Extrude stays open. Each line says its source (`pen`, `touch`, `mouse`, or `touchevent`). |
| `chrome155-linux-elan2513-two-fingers.jsonl` | the web backend, then the app | The HP Envy x360's touchscreen in Chrome 155 on Plasma Wayland, from a plain test page on that laptop, 2026-11-30: one two-finger drag, the fingers' pointer and touch events in the same line format as the file above. Moved 400 points right so it lands on the app's view instead of the panel beside it. The first finger's `touchstart` came with no `pointerdown`. |
| `chrome-linux-elan2513-beta14-session.jsonl` | the web backend, then the app | The HP Envy x360 in Chrome on Plasma (Pen Preview 1.4, 2026-12-01, fresh browser storage): one page's pen, finger and touchpad pointer events and the finger's touch events, from the first pen event on, in the same line format as `chrome155-linux-elan2513-pen-then-finger.jsonl`. The click that opened the Sample Plate from Home came before it and is left out. |
| `safari26-ipados-applepencil-beta14-session.jsonl` | the web backend, then the app | An iPad (834 by 1078, two pixels a point) with an Apple Pencil in Safari 26, a new design, from a beta session of Pen Preview 1.4, 2026-12-01: one page's Pencil and finger pointer events and the touch events (the Pencil's marked `stylus`), from the first frame on, in the same line format as `chrome155-linux-elan2513-pen-then-finger.jsonl`. The Pencil's hover moves are left out to keep it small. |
| `chrome152-linux-elan2513-beta13-session.jsonl` | the web backend, then the app | The HP Envy x360 in Chrome on Plasma (1495 by 718, 1.25 pixels a CSS pixel), Pen Preview 1.3, 2026-11-30: the Sample Plate opened from Home, the pen, then fingers. In the same line format as `chrome155-linux-elan2513-pen-then-finger.jsonl`, from the first frame on, the pen's hover moves left out. |
| `safari27-ipados-applepencil-beta11-low-memory-session.jsonl` | the web backend, then the app | An iPad (820 by 1094, two pixels a point) with an Apple Pencil in Safari 27, the low-memory Pen Preview 1.1, 2026-11-30, a new design: Pencil strokes only. The recording starts mid-stroke and ends after a contact lifts. The replay starts at the first complete contact. In the same line format as `chrome155-linux-elan2513-pen-then-finger.jsonl`, from the first frame on, the pen's hover moves left out. |
| `chrome158-android10-pen-beta12-session.jsonl` | the web backend, then the app | An Android 10 phone with a pen in Chrome 158 (a 980 by 1788 page, 3.5 pixels a CSS pixel), Pen Preview 1.2, 2026-11-30, a new design. Its pen also sends touch events, with no `touchType`. The first 3,042 lines, cut where no touch or pen was down. In the same line format as `chrome155-linux-elan2513-pen-then-finger.jsonl`, from the first frame on, the pen's hover moves left out. |
| `chrome119-android-shield-beta13-session.jsonl` | the web backend, then the app | The NVIDIA Shield Tablet in Chrome 119 (960 by 432, two pixels a CSS pixel), the low-memory Pen Preview 1.3, 2026-11-30: the Sample Plate opened from Home, its passive stylus and fingers. In the same line format as `chrome155-linux-elan2513-pen-then-finger.jsonl`, from the first frame on, the pen's hover moves left out. |
| `chrome155-linux-elan2513-beta15-session.jsonl` | the web backend, then the app | The HP Envy x360 in Chrome 155 on Plasma (1504 by 702, 1.25 pixels a CSS pixel), Pen Preview 1.5, 2026-12-01: fingers, the pen, fingers. In the same line format as `chrome155-linux-elan2513-pen-then-finger.jsonl`, from when the Sample Plate opened from Home on, the pen's hover moves left out. |
| `vivaldi-chrome152-linux-elan2513-beta15-session.jsonl` | the web backend, then the app | The same laptop in Vivaldi (Chrome 152; 1495 by 746, 1.25 pixels a CSS pixel), Pen Preview 1.5, 2026-12-01. In the same line format as `chrome155-linux-elan2513-pen-then-finger.jsonl`, from when the Sample Plate opened from Home on, the pen's hover moves left out. |
| `chrome155-linux-elan2513-beta16-guided-session.jsonl` | the web backend, then the app | The HP Envy x360 in Chrome 155 on Plasma (1504 by 702, 1.25 pixels a CSS pixel), Pen Preview 1.6's guided test, 2026-12-01: orbit, pinch and pan, pen select and Extrude, orbit with a tool open and closed. In the same line format as `chrome155-linux-elan2513-pen-then-finger.jsonl`, from when the Sample Plate opened, the pen's hover moves left out. This touchscreen measures no force, and Chrome reports NaN for it. |
| `chrome155-linux-elan2513-taps.jsonl` | relative tap motion | The HP Envy x360's pen in Chrome 155 on Linux, from a beta session, 2026-11-30: its 29 taps of under 150 ms, each as its moves and lift relative to the press (points, milliseconds). Not a pointer event recording. |
| `chrome55-android7-directstylus.jsonl` | web | NVIDIA Shield Tablet, its passive DirectStylus, Android 7.0, Chrome 55. Recorded 2026-11-29. The first three of nine strokes. |

## Formats

Pen-only files omit `src`; session files name `pen`, `mouse`, `touch` (PointerEvents), or
`touchevent` (TouchEvents). `kind` is the browser event name, `id` its pointer or touch id,
`x` and `y` its canvas position in CSS pixels, and `time` its timestamp in milliseconds.
Sessions also record `buttons`, pressure and tilt when available, and whether the target
was the canvas. A touch's `stylus: true` means Safari reported `touchType: "stylus"`.
An absent force is supplied explicitly by each replay test, since these files did not log it.
Older files omit `button`; their down/up events use the primary button. They cannot prove
which button changed within a chord. Device pixel ratio affects drawing, not these coordinates.

The three pen-only device recordings were made with a test page on 2026-11-29 and converted
to this format. The Shield page did not log `pointerleave`; Chrome 55 has no twist reading.
The `spec-hover-tap-barrel-eraser` file is synthetic, from the W3C Pointer Events specification.
The taps file records relative motion within taps, rather than browser events.

The earlier pen model's `.expected.jsonl` outputs are not part of these fixtures.
These tests assert the app's current behavior directly.
No Linux button swap or learned hardware capabilities are part of these tests.

## Adding a recording

Record the browser's pointer and touch events in order, without design contents or account
information. Keep the device, browser, window size, pixel ratio and any trimming in the table.
Add a replay test with explicit initial preferences and assert the behavior it demonstrates.
The replay runs a frame on pointer down/up and batches other events at 16 ms intervals;
it does not reproduce the browser's rendering schedule or prove hardware listener delivery.
