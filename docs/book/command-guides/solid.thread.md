Put a thread on a round face: an external thread on a shaft or stud, or an internal thread in a bore. You pick the thread's series and size, how far the thread runs, and how its ends are finished.

#### Before you start

- You need a body with a cylindrical face: the outside of a shaft for an external thread, or the wall of a bore for an internal one.
- Size the cylinder first. For an external thread, make the shaft the thread's major diameter (12 mm for M12). For an internal thread, make the bore the tap drill size.
- Click the face near the end you want threaded. On a shaft with two free ends, that tells a limited-length thread where to start.
- For an ordinary tapped hole use {{#command solid.hole}} with Hole Tap Type set to Tapped instead. It drills the tap drill and keeps the thread callout on the hole.

#### Options

| Choice in the dialog | Meaning | Example or reason to choose it |
| --- | --- | --- |
| Cylindrical face | The round faces the thread goes on. Each click adds one, a click on one already picked takes it out, and a box takes all in it. In a Thread saved with a single face by an older version, a click replaces the face: hold Ctrl or Shift for the second one, and from then on each click adds. All get the same options in one Thread feature; with Automatic size on, each face gets the size that fits it. | Click the outside of the shaft near the end to thread, or the walls of all four holes of a plate one after the other. |
| Series | The thread's series, from the app's thread catalogue, grouped as it groups them: the metric and unified fastener threads (ISO metric coarse and fine, MJ, UNC, UNF, UNEF, UN, UNS, UNJ), the pipe and sealing threads (NPT, NPTF, NPSM, NPSL, NPSH, G, R/Rp/Rc, Pg), the power and motion threads (Acme, Stub Acme, Trapezoidal, Square, the metric and inch buttress), the speciality threads (Whitworth BSW and BSF, BA, the knuckle thread, STI), and last Custom, a thread off the standards' lists that you describe yourself. | ISO metric coarse for metric fasteners; UNC or UNF for inch fasteners. Acme or Trapezoidal for lead screws. A buttress series for a screw that takes load one way, like a vise screw. NPT for US tapered pipe threads. Custom for a thread no standard lists, such as a 90° V or a trapezoidal screw of 2.5 mm pitch. |
| Modeled | On: the face is first set to the thread's size (a shaft to its major diameter, a hole to its minor; with a class the middle of the class, else the basic size), then the thread groove is cut into it. A 6.2 mm shaft threaded M6 becomes an M6 shaft. A taper pipe thread's crests follow its taper from the small end: a shaft thinner than its pipe (0.840 in for 1/2 NPT) is set to the pipe first, a hole wider than its tap drill to the drill; a thicker pipe or a narrower hole stays as drawn. Off: the thread is carried as a callout only and the face is left as it is. A knuckle thread can only be a callout: its round form has no groove to cut. | Leave it off unless you need to see the thread or 3D print it. A modeled thread makes the part slower to rebuild. |
| Automatic size | On by default: picks the size of the series that fits the face you selected, from the series' sizes in the catalogue: on a shaft the size whose major diameter is nearest, in a hole the size whose major diameter it is, else the one whose tap drill is nearest. Past the series' largest size it carries on into the sizes its family lists beyond it, at their coarsest pitch: past ISO metric coarse's M68, ISO 261's sizes up to M300. | Leave it on when the shaft is a standard diameter. A 100 mm shaft takes M100x6, a 150 mm one M150x8. |
| Size | The thread size, from the series' sizes in the catalogue. | M12, M12x1.25, 9/16-12 UNC, Tr 20x4. |
| Profile, Diameter, Pitch (Custom) | With Series set to Custom, in place of Size and Class: the thread's profile (60° V, 55° V, 30° trapezoidal, 29° Acme, 3°/30° buttress, 7°/45° buttress, Square, or V at an angle), its major diameter and its pitch, in mm. They start at a 60° V of the picked face's diameter, with the coarse pitch of the ISO metric size nearest it. Each profile is built by its standard's construction at any diameter and pitch. A custom thread has no tolerance class and no automatic size. | A 20 mm lead screw with a 2.5 mm pitch: 30° trapezoidal, 20 mm, 2.5 mm. |
| Angle (Custom, V at an angle) | The included angle of the V, from 20° to 90°. It starts at 60°. | 90° for a coarse V that prints without supports. |
| Class | The thread's tolerance class: None, or one the thread catalogue gives the size for the face you picked (A classes on a shaft and B classes in a hole for the inch threads, g and h on a shaft and G and H in a hole for ISO metric). With a class, the limits of size it allows (major, pitch and minor diameter) show under it. A modeled thread is made at the middle of the class's limits; a callout only carries it. | 2A for an ordinary inch screw; 6g for a metric one. |
| Designation | The thread callout, as the thread catalogue reads it. You can type it directly, with a lead or a class after the size. With Series set to Custom it shows the thread the Profile, Diameter and Pitch make, and typing a custom designation fills them in. | M12, M12x1.25, M16xPh3P1.5 (two interleaved grooves), 1/4-20 UNC-2A, #10-32 UNF, 1/4 BSW, G 1/2, 1/2-14 NPT, Custom 10x1.5x60 (a 60° V), Custom Tr20x2.5. |
| Hand | Right, Left, or Both. Pipe threads offer Right or Left only. A designation ending in LH is left-handed. | Right unless the print calls for LH. |
| Interleaved Grooves | How many separate grooves wind side by side, 1 to 8 (a multi-start thread; the command's `starts`). A designation that gives a lead gives the number. | 1 for fasteners. 2 or more for a fast-moving lead screw: each turn advances the pitch times the number of grooves. |
| Steep Flank (buttress series, custom buttress) | Which end the steep, load-carrying flank faces. | Point it toward the load. |
| Extent | Full runs the whole face. Length runs a set distance. Up to stops at a face or plane you pick. | Length for a threaded end on a longer shaft. Up to for a thread that stops at a shoulder. |
| Offset (optional) | How far in from the start side the thread starts, leaving that much of the face plain. Length and Up to are measured from there. Empty starts at the end. | A plain lead-in on a bolt, or a plain stretch below a hole's mouth. |
| Start side (optional) | Which end of the face the thread is measured from. Shown once Extent is Length or Up to, or an Offset is typed. | Pick it when the thread starts at the wrong end. |
| Chamfer (Ends) | None leaves the free ends plain. Start chamfers the end the thread starts from, Both every free end it reaches. Chamfer Angle and Chamfer Depth then show; left blank on an ISO metric shaft they make the ISO 4753 standard chamfer, on any other thread or in a hole a depth in proportion to the thread's. In a hole the chamfer is the countersunk entry. With an Offset the thread starts inside the face, so only the far end can be chamfered. | Start on any thread that has to take a nut or go into a tapped hole by hand, or on a hole a screw has to start in by hand. Both for a stud threaded end to end, so a nut starts from either end. |
| End (Ends) | Square stops the thread sharp. Fade runs it out over a length (ISO 3508 runout, 2.5 pitches standard). | Fade for a thread cut with a die or single-point tool that stops short of a shoulder. |
| Thread data | Read-only, once a size or a designation names the thread: what the thread catalogue gives for it, the pitch, threads per inch, lead (where the designation gives one), the major, pitch and minor diameters on the face's side (a shaft's minor diameter is its root), the thread's Profile depth (from crest to root), its flank angle, and a taper thread's taper and effective length (L2); in a hole also the standard tap drill. A value the thread's standard doesn't give is left out. | Check the shaft's diameter or the hole's drill against it. |

#### Try it: a threaded shaft end

1. Sketch a 12 mm circle on the XY plane and extrude it 50 mm.
2. Click Thread, then click the round face of the shaft near its top end.
3. Check that Series is ISO metric coarse and Automatic size picked M12 with a 1.75 mm pitch.
4. Set Extent to Length and the length to 20 mm.
5. Turn on Modeled to see the thread cut into the shaft.
6. Under Ends, set Chamfer to Start. Leave Chamfer Angle and Chamfer Depth blank for the standard ISO 4753 chamfer.
7. Click OK. The top 20 mm of the shaft carries an M12 thread with a lead-in chamfer.

#### Tips and common mistakes

- **Do** size the cylinder before threading it: major diameter for an external thread, tap drill size for an internal one.
- **Do** click the face near the end you want threaded, or pick Start side. Otherwise a Length thread can start at the wrong end.
- **Do** chamfer the start of an external thread. The shop will put one there anyway, and a nut starts on it in the model the same way it does on the part.
- **Do** leave room for runout before a shoulder. A thread can't run full depth right up to a shoulder without a relief groove.
- **Don't** turn on Modeled just to show the part is threaded. The callout already says it.
- **Do** pick the inch series for inch fastener threads. A 1/4-20 UNC external thread needs a 6.35 mm shaft; a #10-32 UNF thread needs a 4.826 mm shaft. Fractional or decimal inch sizes and #0 through #12 are accepted; pitch is 25.4/TPI mm.
- **Don't** mix up NPT and the ISO taper (R, Rc, often called BSPT). Both are tapered pipe threads, but the thread angle and pitch differ, and they don't seal together. An R thread goes on a shaft; its hole is Rc.

#### See also

{{#command solid.hole}} makes tapped holes with the right tap drill, of any series with internal threads. {{#command solid.chamfer}} breaks an edge by hand. {{#command solid.revolve}} makes a turned part to thread.
