Put a hole in a solid body: a simple hole, a counterbore, a countersink or a tapped hole. You set the location, size, depth and drill point, the same things a print calls out.

#### Before you start

- You need a solid body with a face to drill into. The hole goes straight into the face. A single hole can go on a flat or curved face; locating it from edges needs a flat face.
- Locate the hole from edges of that face, the same way a print dimensions a hole from two edges. Pick an edge as Reference 1 and type its distance, then do the same for Reference 2. Both edges must be straight and must not be parallel to each other: pick one side edge and one front or back edge, not two opposite sides.
- With Single placement on a flat face, a click near a sketch point or a circle's centre puts the hole on that point, and the hole follows the point when the sketch changes. To use points of a sketch on another plane too, such as one above the part or on its far side, turn on **Snap to sketch points off the face** under Options: the hole goes where the point lands on the face, straight along the face's normal. The choice is kept for the next time. To place the hole exactly where you clicked instead, use Select Other and pick the face.
- To drill several holes at once, sketch a point for each hole on the face first. Then open Hole, set Placement to Multiple and select the points you want. Only the points you select get a hole. Or select the sketch in the Browser before you open Hole: the sketch stays in the list so points added to it later also get holes, and you can still take single points out.

#### Options

| Choice in the dialog | Meaning | Example or reason to choose it |
| --- | --- | --- |
| Personal Presets | Saves the dialog settings under a name you choose (Save new), so you can reuse them. Presets are saved in your profile, so they carry over to every design. Rename and Delete manage saved presets. | Save a "1/4-20 blind" preset once and pick it for every tapped hole of that size. |
| Placement | Single drills one hole on the face you pick. Multiple drills a hole at each sketch point you select. | Single for one hole located from edges. Multiple for a bolt pattern laid out in a sketch. |
| Face | The face the hole is drilled into. | Click the top face of the part. |
| Reference 1 and Distance 1 | An edge of the face, and how far the hole center is from it. | The left edge, 0.75 in. |
| Reference 2 and Distance 2 | A second edge, and how far the hole center is from it. | The front edge, 0.75 in. |
| Extents | How the depth is set. Distance drills to the Depth you type, measured from the face the hole enters (a counterbore's depth is measured from the same face). | Use Distance for a blind hole. |
| Hole Type | Simple is a straight hole. Counterbore and Countersink add a bore or a cone at the top. Type its sizes, or pull them in the model: the diameter at its edge, a counterbore's depth at its floor, a countersink's angle on the arc between its sides. | Counterbore for a socket head cap screw. Countersink for a flat head screw: 82° for inch screws, 90° for metric. |
| Hole Tap Type | Simple is a plain drilled hole with a Diameter you type. Clearance sizes the hole for a metric bolt to pass through. Tapped drills the tap drill size and shows the thread settings, which come from the app's thread catalogue. | Clearance for a bolt hole. Tapped for any tapped hole. |
| Size (Clearance) | The bolt size, M1.6 to M64, from the ISO 273 clearance hole table. There are no inch sizes yet: for an inch bolt, use Simple and type the drill. A hole whose bolt was given as a text parameter (`clearance: "screw"` in a script) shows the size the parameter comes to and follows it while you keep that size; picking a Screw head or another size writes the size out. | M6 for an M6 cap screw. |
| Least wall | The least material the hole has to leave: beside it, under a blind hole, and between two holes of the same feature. When it leaves less, the hole says how much there is, and is cut all the same. It is measured from the drilled wall, not from the outside of the thread. A face that runs along the hole, or less than 45° off its axis, counts as a wall beside it. The faces it goes in and out through do not. Empty checks nothing. | 3 mm for a hole near the edge of a plate, or `2 * wall` with a parameter named wall. |
| Fit (Clearance) | Close, Normal or Loose: how much room the bolt gets in the hole. | Normal for most bolt holes. Close when the bolts also locate the part. Loose when the hole positions may not line up exactly. |
| Clearance diameter (Clearance) | The hole size the table gives for that Size and Fit. Type another diameter to use your own drill. | M6 Normal fills in 6.6 mm. |
| Screw head (Clearance with Counterbore) | Sizes the counterbore for a socket head (ISO 4762) or button head (ISO 7380-1) cap screw: the head's size plus 0.5 mm each side and below. The counterbore's diameter and depth fill in, and you can still change them. | Socket head for an M6 cap screw fills in an 11 mm counterbore 6.5 mm deep. |
| Series (Tapped) | The thread's series, from the app's thread catalogue, grouped as it groups them: every series with internal threads, such as ISO metric coarse and fine, UNC, UNF, UNEF, UN and UNS, Whitworth BSW and BSF, the pipe threads G, Rp and Rc (the series BSPT, whose external R thread goes on a shaft) and NPT, Pg, Trapezoidal and Acme. | UNC for coarse inch threads, UNF for fine ones, UNEF for extra-fine threads in thin walls. |
| Size (Tapped) | The thread size, from the series' sizes in the app's thread catalogue, the same library the Thread command's sizes come from: UNC from #1 to 4 in, UNF from #0 to 1 1/2 in, UNEF from #12 to 1 11/16 in. You can type a size off the list too (M7x0.9), or a custom thread off the standards' lists in the Designation box, `Custom` with its diameter and pitch in mm and its profile (Custom 10x1.5x60 for a 60° V, Custom Tr20x2.5), the same thread the Thread command's Custom series makes. The Designation box shows the callout. | 1/4-20 UNC. 1/4-32 UNEF for a fine thread in a thin wall. Custom 10x1x90 for a coarse 90° V that prints well. |
| Class (Tapped) | The thread's tolerance class, for drawings: None, or one of the internal classes the thread catalogue gives the size (6H for ISO metric; 2B or 3B, and 1B for UNC and UNF from 1/4 in). It doesn't change the standard drill the hole fills in, but a drill you type must lie within the class's minor diameter limits. A modeled thread is made at the middle of the class, its wall set to the middle of the class's minor diameter limits. With a class, the hole's minor diameter limits for it show under the tap drill. | 2B for most inch tapped holes; 6H for metric ones. |
| Tap drill diameter (Tapped) | The drill for the tapped hole. It fills in the standard tap drill for the size from the app's thread catalogue, and you can type a different one. The drilled hole is the internal thread's minor diameter, so the app accepts the drills the standards allow for it, and says the allowed range if you go outside it: with a Class, the class's minor diameter limits (M8 in 6H: 6.647 to 6.912 mm); with Class None, from the thread's basic minor diameter up to the standard tap drill (M8: 6.647 to 6.8 mm); for a taper pipe thread, from its drill up to its minor diameter at the gauge plane. For an inch size the drill is the federal handbook H28's for classes 1B and 2B that leaves nearest 75% of thread; for a metric size ISO 2306's drill, or for a size off its tables its rule (major diameter minus pitch, to 0.1 mm); for a size no table reaches, and for a custom thread, the thread's basic minor diameter. | 1/4-20 UNC fills in 0.201 in (a #7 drill); hover the box to see 5.105 mm. With Class 2B, typing 0.203 in (13/64) is accepted, inside 2B's minor diameter limits of 0.196 to 0.207 in; 0.220 in is refused because too little thread would engage. 1/4-28 UNF fills in 0.213 in (a #3 drill). M8 fills in 6.8 mm. Custom 10x1x90 fills in 9.375 mm. |
| Thread data (Tapped) | Read-only, under the thread's last row (End, when Modeled is ticked), once a size or a designation names the thread: what the app's thread catalogue gives for it, the pitch, threads per inch, lead (where the designation gives one), the internal thread's major, pitch and minor diameters, the thread's Profile depth from crest to root (not the Thread depth box, which sets how deep the thread runs), its flank angle, a taper thread's taper and effective length (L2), and the standard tap drill. A value the thread's standard doesn't give is left out. | Check a drill you type against the thread's minor diameter, or read off a taper thread's effective length. |
| Full thread depth (Tapped) | On: the thread runs the full depth of the hole. Off: a Thread depth box appears. | Turn it off for a blind tapped hole. |
| Thread depth (Tapped) | How deep the full thread goes, separate from the drill Depth. | Drill 0.625 in deep with 0.50 in of thread, so a standard tap doesn't bottom out. |
| Hand (Tapped) | Right or Left. | Right unless the print calls for LH. |
| Modeled (Tapped) | On: the hole is drilled at the thread's minor diameter (with a class the middle of the class's limits, else the basic minor diameter), its drill point where the tap drill's is (a taper pipe thread's hole stays at its drill), then the thread groove is cut into it. Off: the thread is carried as a callout only. A knuckle thread can only be a callout. | Leave it off unless you need to see the thread or 3D print it. A modeled thread makes the part slower to rebuild. |
| End (Modeled on) | Square stops the thread sharp at the bottom. Fade runs it out over a length, the way a tap's chamfered end leaves it. | Fade for a realistic blind tapped hole. |
| Drill Point | The bottom of the hole. Angle leaves a drill point. | Use Angle for a hole made with a twist drill. |
| Depth | How deep the hole goes. | Measured to the end of the full diameter, not the tip of the drill point. |
| Tip Angle | The angle of the drill point. Default is 118°. | 118° for a standard jobber drill. 135° for most carbide and split-point drills. |
| Diameter (Simple) | The drill size for a plain hole. Type it, or pull the arrow on the hole's wall in the model: 1 mm outwards is 2 mm more. | Type the drill size, such as 0.201 in. |
| Allowance | Added to the hole's diameter, however it is sized: the Diameter you type, the Clearance table's size or the tap drill. A counterbore or countersink filled in from the Screw head grows by the same amount; one you typed keeps its size, and so does one whose hole stops being a clearance hole (Simple or Tapped chosen, or the Screw head taken off): it is cut at the size in its field. A negative allowance makes the hole smaller. Leave it empty for none. Not offered for a Modeled thread, which sets its own wall. | For printed parts, type a parameter such as print_allowance (0.2 mm) in every hole. Change the parameter once and every hole follows, still an M3 clearance or tapped hole. |

#### Try it: a 1/4-20 tapped hole 0.75 in from two edges

1. Click New Sketch and choose the XY plane. Draw a 2-point rectangle from the origin, 3 in × 2 in. Click Finish Sketch.
2. Click Extrude and set the distance to 0.75 in. Click OK.
3. Click Hole, then click the top face.
4. Click Reference 1, pick the left edge of the top face and set Distance 1 to 0.75 in. Click Reference 2, pick the front edge and set Distance 2 to 0.75 in.
5. Set Hole Tap Type to Tapped, Series to UNC and Size to 1/4-20 UNC. Check that Tap drill diameter shows 0.201 in.
6. Turn off Full thread depth. Set Depth to 0.625 in and Thread depth to 0.50 in. Click OK.

#### Try it: a counterbore for an M6 socket head cap screw

1. On the block from the first example, click Hole, then click the top face.
2. Click Reference 1, pick the right edge of the top face and set Distance 1 to 0.75 in. Click Reference 2, pick the front edge and set Distance 2 to 0.75 in.
3. Set Hole Type to Counterbore and Hole Tap Type to Clearance.
4. Set Size to M6 and Fit to Normal. Check that Clearance diameter shows 6.6 mm.
5. Set Screw head to Socket head cap screw (ISO 4762). The counterbore fills in at 11 mm across and 6.5 mm deep.
6. Set Extents to All and click OK. The hole goes through the block with the counterbore at the top.

#### Tips and common mistakes

- **Do** locate holes from edges the way the print dimensions them. When the part changes size, the holes keep their distances from those edges.
- **Do** use Tapped and pick the size from the list instead of typing a drill diameter. The hole then carries the thread callout, and the tap drill comes from the standard's tap drill table.
- **Do** check the Tap drill diameter before clicking OK. Inch sizes show it in inches; metric and pipe sizes show millimetres. If your shop runs a different drill, such as 0.203 in for 1/4-20 in steel, set the Class (2B) and type it in: the drill must lie within the class's minor diameter limits. Hovering over the box shows the standard tap drill in millimetres and the accepted range, not the drill you typed.
- **Don't** turn on Modeled just to show the hole is tapped. The callout already says it.
- **Do** use Clearance instead of looking up a bolt hole size. Pick the bolt and the fit, and the table gives the drill.
- **Do** use Edit Feature to give a clearance hole another bolt. It reopens as Clearance with its Size, Fit and Screw head, and a new Size sizes the hole and its counterbore again. A Clearance diameter you typed stays yours while the Size stays; a new Size shows that size's table diameter instead.
- **Do** turn off Full thread depth on blind tapped holes and set a Thread depth shorter than the drill Depth, so a standard tap doesn't bottom out.
- **Do** type the unit with the number when the print is in another unit. In a millimetre design, typing 0.75 in enters 19.05 mm.
- **Don't** expect every hole to work on sheet metal. Sheet metal holes must go straight into a flat panel (plain, counterbored, countersunk or tapped); drill points and countersinks across bends are refused there.

#### See also

{{#command solid.thread}} cuts a thread on any round face, including the outside of a shaft. {{#command solid.pattern.circular}} repeats a hole around a center for a bolt circle. {{#command solid.chamfer}} breaks the edge of a hole.
