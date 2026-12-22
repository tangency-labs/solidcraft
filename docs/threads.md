# Threads

`solid.thread` puts a thread on a cylindrical face: cosmetic (an annotation, `model.threads`
lists it) or modelled (the groove between the teeth cut into the body along a helix, SMLib's exact
screw sweep). A tapped `solid.hole` carries the same thread in its wall, and `model.threads` lists
a modelled tapped hole's thread as it lists a Thread's. This page says what a thread is, where its
numbers come from, and how its extent, runout and tip are decided.

Scaling a threaded body with `solid.scale` drops the thread records of the bodies it scales and
warns whenever the scale moves or resizes the thread beyond the identity tolerance (a factor of 1,
or one within about 1e-12 of 1 about a point on the thread, changes nothing and keeps the
record), since a scaled thread is no longer a standard thread; bodies it does not scale keep
theirs. A design saved before this change keeps the records through its
Scale features, as it did when it was saved.

## One model: the thread service

Every thread in a design is read by one service: the kernel's thread catalogue (solidcore's
`threads` module, `solidcore/crates/solidcore-threads/src/threads/`, which the app reaches as
`solidcraft_kernel::threads`). A thread is its **series** and its **designation** as the service
reads it. There is no other table of sizes, drills, classes or profiles in the app, and no rule of
its own: every size, drill, tolerance class, limit of size and groove is the service's, worked out
from the rules and true inputs of the standards (the module documentation names each source), and
so is every rule the tools follow: the size of a series that fits a face, the drills a tapped hole
accepts, the spelling of a designation, a groove's width, section and reach past the face.

- `crates/doc/src/thread_forms.rs` reads a designation through the service, words its refusals,
  lists the series and their sizes, and asks the service for a face's size and a tapped hole's
  drills and class.
- `crates/doc/src/eval_thread.rs` puts the thread on its face and cuts it.

A Thread feature saves its `series`, its `designation` (none: the size of the series that fits
the face), its `class`, `hand`, `starts` and the options below. A tapped hole saves its `thread`
designation and `thread_class`; its series is its designation's. A design saved before series
existed is read into them as it opens: its `form` names the series it meant
(`crates/doc/src/format/pending/thread-series.rs`).

## Series

The series are the catalogue's 31 items, in its five groups:

| Group | Series |
|---|---|
| Metric and unified fastener threads | ISO metric coarse (M), ISO metric fine (M), MJ, UNC, UNF, UNEF, UN constant pitch, UNS special sizes, UNJ |
| Pipe and sealing threads | NPT, NPTF, NPSM, NPSL, NPSH, BSPP (G), BSPT (R, Rp, Rc), Pg |
| Power transmission and motion threads | Acme, Stub Acme, Trapezoidal (Tr), Square, Buttress, metric (DIN 513), Buttress, inch (ANSI B1.9) |
| Speciality and legacy threads | Whitworth BSW, Whitworth BSF, BA, Knuckle (Rd, DIN 405), STI, inch, STI, metric, Camera filter (ISO 1948) |
| Custom threads | Custom: a thread off the standards' lists ([Custom threads](#custom-threads)) |

A series' **sizes** are the catalogue's threads of it, by major diameter and then from the
coarsest pitch, as each side takes them: what the Size lists offer and what automatic sizing picks
from. BSPT lists each size by its external thread R for a shaft, and for a hole each size's
internal threads, Rc (taper) and then Rp (parallel), as ISO 7-1 writes them. Custom lists none.
The catalogue says which sides each series has threads on; a tapped hole offers every series with
internal threads, Custom among them.

## Designations

A designation is read by the service in the catalogue's spelling (`M8`, `1 1/8-7 UNC`, `G 1/2`,
`R 1/2`, `1/2-14 NPT`, `Tr 20x4`) or any spelling its family reads (`M8x1.25`, `1-1/8-7 UNC`,
`Tr20x4`, `1/2-10 ACME`, `S20x4`, `2.5-8 BUTT`, `Rc 1/2`, `Rp 1/2`). A size off the catalogue's
lists is worked out by its family's rule (`M7x0.9`, `1/4-21 UNS`, `1 1/4-6 ACME`). What a
designation says besides its size is the service's reading too:

- a lead, which gives the starts: `M16xPh3P1.5` (ISO 965-1: lead 3, pitch 1.5, two starts),
  `Tr40x14(P7)` (ISO 2903);
- a tolerance class after the size: `1/4-20 UNC-2A`, `M8x1-6g`, `1/2-10 ACME-2G`;
- a trailing `LH`: a left-hand thread.

**Sizes from parameters.** `solid.thread` also accepts a text parameter or text expression
in `designation`, using the same text expressions as `sketch.text`. For example, add
`size_name` with `parameters.add`, `unit: "text"`, and `expression: "M5"`, then pass
`designation: "size_name"`. The thread keeps the expression and evaluates it on every
rebuild. Changing the parameter to `M6`, including through a configuration row, changes
the thread to M6. Expressions such as `"'M' + number(size, 0)"` work too, and `number()` also takes a
number expression, such as `"'M' + number(max(m_left, 2 mm) / (1 mm), 0)"`. A literal
such as `"M8x1"` keeps its existing meaning. An unknown evaluated size is refused with
the evaluated text in the existing error message. The cylindrical face must still fit
the selected size.

A Thread of a design saved before threads saved their series, with no form and a designation
that is a text parameter or expression, is marked `series_from_designation` as it opens
(`crates/doc/src/format/pending/thread-series.rs`) and, as the last release did, takes its
series on each rebuild from the size its designation comes to then:
`'Tr' + number(Lead) + 'x4'` with `Lead` at 20 is trapezoidal, and `Size` changed from
`Tr20x4` to `M20` builds M20. It never takes a Unified series that way, so an inch callout
with no form is refused as metric, as before. Editing such a thread saves the series it is
built in and drops the mark; a thread made now never has it.

Tapped holes accept the same text expressions in their `thread` field. Their thread
designation always follows the evaluated size when parameters or configurations change.
The bore follows it only when neither `diameter` nor `clearance` was given.

A Thread's designation names a thread of its series; a tapped hole's, a thread with an internal
side. A designation the service doesn't read is refused with its reason.

## Custom threads

The last series, **Custom**, is a thread off the standards' lists (a 90° V, a trapezoidal screw
of a pitch ISO 2902 doesn't give its diameter, a buttress of any size), made by the same service
from its designation alone, written as the standards write theirs, with the diameter d and the
pitch P in millimetres: a V as `Custom <d>x<P>x<angle>`, its included angle last, and every other
profile as `Custom <symbol><d>x<P>`. The service reads it in any case and spacing, with `x` or `×`
(`custom tr 20 x 2.5`), and writes it back as `Custom 10x1.5x60`, `Custom Tr20x2.5` or
`Custom Acme25.4x5.08`. Each profile is its standard's construction, at any diameter and pitch:

| Profile | Construction |
|---|---|
| V (`<d>x<P>x<angle>`), 20° to 90° | ISO 68-1's basic profile with its fundamental triangle at that included angle: H = P / (2 tan(angle / 2)), the external crest flat P/8 at d, the root flat P/4, the basic depth 5H/8, the internal minor diameter D1 = d − 2 × 5H/8. At 60° it is the ISO metric profile. |
| `Tr` | ISO 2904's 30° profile: H1 = P/2 and the crest clearance a_c of its table (0.15 mm under 2 mm of pitch, 0.25 from 2 to 5, 0.5 over 5 to 12, 1 above), the external minor diameter d − P − 2 a_c, the internal minor d − P and major d + 2 a_c. |
| `Acme` | ASME B1.5's 29° general purpose profile: h = P/2, with its flats and allowances. |
| `S` | DIN 513's 3°/30° buttress profile: H1 = 0.75 P, the external minor diameter d − 2 × 0.86777 P. |
| `Butt` | The 7°/45° inch buttress profile: h = 0.6 P, the external thread 0.66271 P deep, its crest flat 0.16316 P. |
| `Square` | Half a pitch deep on each side, groove and tooth each half a pitch wide. |

A custom thread has no sizes, so a Thread of the series needs its designation, and no tolerance
classes. Its hand and starts are the Thread's options, as any thread's, and so is a buttress
profile's steep flank. A tapped hole takes a custom designation as its `thread` and is drilled to
the internal thread's basic minor diameter, which no drill table has. A designation the rules
reject (an angle off 20° to 90°, a pitch too coarse for the diameter, a number that is none or not
above zero) is refused, saying why.

In the Thread window, Series Custom shows **Profile** (60° V, 55° V, 30° trapezoidal, 29° Acme,
3°/30° buttress, 7°/45° buttress, Square or V at an angle), **Diameter** and **Pitch**, and
**Angle** for a V at an angle, in place of Size and Class. They start at a 60° V of the picked
face's diameter with the coarse pitch of the ISO metric size nearest it (else 1 mm); the
Designation row shows the thread they make, as the service writes it, and a custom designation
typed there fills them, from the profile, diameter and pitch the service reads in it.

The Hole window's tapped hole offers Series Custom too, with the same rows in place of Size. They
start at the diameter of the size chosen before, a 60° V at the coarse pitch of the ISO metric size
nearest it (from M5: `Custom 5x0.8x60`), and the hole is drilled to the service's drill for the
thread, its internal thread's basic minor diameter (`Custom Tr12x3`: ISO 2904's D1 = d − P =
9 mm). Editing the hole brings the rows back.

## Sizes, sides, classes and limits

Without a designation the Thread takes the size of its series that the service fits to the face,
by the standards' formulas: a shaft the size whose basic major diameter is nearest its diameter; a
hole the size whose basic major diameter it has (to 1e-6 mm, a hole drawn at the nominal: a 12 mm
hole is M12), else the size whose standard tap drill is nearest it (a thread saved before the
nominal rule keeps matching by drill alone, its `old_auto_size`). The face must lie within a
size's basic span, from its minor diameter to its major: a cylinder below the smallest size's
minor diameter or past the largest size's major takes none. Past a series' last size the face
takes the sizes its family lists beyond it, at the coarsest pitch the family lists at each
diameter: ISO metric coarse's pitch is the coarsest ISO 261 lists at every diameter up to M68, so
past it a 75 mm shaft takes M75x4 (ISO 261 lists no 75 x 6), a 100 mm one M100x6 and a 150 mm one
M150x8, up to M300; the Unified series likewise past UNC's last size. A custom thread has no sizes
to take: a Thread of the Custom series without a designation is refused.

A designation given takes a face within one pitch of the thread's own diameters, which a
modelled thread then sets to its size: a shaft within a pitch of its major diameter (M8: 6.75 to
9.25 mm), a hole from its minor diameter less a pitch to its major plus a pitch (M8: 5.397 to
9.25 mm), or a face it is the nearest size for. A face further off is refused naming the size it
takes; a shaft more than a pitch thinner than a modelled thread's major, but no more than the
thread's depth below its root, is told what to make it (a 17.2 mm shaft for M20: make the shaft
20 mm, or thread it M18).

A **modelled** thread with a designation is never refused for its face's size: the face is set to
the thread's size however far off it is, as [Grooves](#grooves) says, a 10 mm shaft threaded M8
turned down to 8 mm and a 14 mm shaft threaded 1/2-14 NPT grown to its 21.336 mm pipe. The Thread
window says so ("The shaft is resized from 10 mm to 8 mm to fit the thread."), and `solid.thread`'s
reply gives the face's diameter before and after (`resized`). The refusals above are a cosmetic
thread's (it changes no geometry), a modelled thread's given `fit_face: false`, and a modelled
thread's of a design saved before modelled threads resized their faces, until it is edited. A shaft
that would grow past a narrower shoulder is still refused, naming the shoulder.

A thread is made on the sides its classes are for: an R thread is a shaft's (its hole is Rc), an
Rp, Rc or STI thread a hole's; a thread whose standard gives no class (Square, BA, the metric
buttress, Pg, the knuckle thread) is made both ways, as a custom thread is. The **class** is one of those the service
gives the thread on the face's side (`2A` on a shaft, `2B` in a hole; `6g`, `6H`), given as the
Thread's `class` (a tapped hole's `thread_class`) or written in its designation; a class of the
other side is refused, naming those it takes. A pipe thread's one tolerance a side (the service
names it `internal` or `external`) is no class to choose. With a class, the Thread window shows
the limits of size the service gives it (major, pitch and minor diameter, mm), and the Hole window
the drills it accepts under the drill. A modelled thread is made at the middle of its class
([Grooves](#grooves)); on a cosmetic thread the class is carried for drawings.

## Grooves

A modelled thread first sets the cylindrical face it is cut on to the thread's own size, with the
kernel's face move (Offset Face's), which takes the whole face and carries the faces next to it,
so what opens in it (a cross hole, a slot) stays open: a shaft's face to the thread's major
diameter, a hole's to its minor. With a tolerance class that is the middle of the class's limits,
and the groove the service's at the middle of the class (its pitch diameter at the middle of the
class's limits, with the basic flanks); with no class the basic size and groove. A 6.2 mm shaft
threaded M6 becomes an M6 shaft, 6 mm over its crests (5.884 mm in 6g). A taper thread's crests
are its crest cone's, cut from its small end wherever the cone lies inside the face, as the die
cuts them, so the pipe it is cut on is at least its major diameter (ASME B1.20.1's pipe diameter
D, 0.840 in for 1/2 NPT; ISO 7-1's gauge diameter, 20.955 mm for R 1/2): a thinner shaft, whose
crests the cone would never reach, is set to that first, and a thicker pipe (ISO 65's 21.3 mm for
R 1/2) stays as it is, its crests complete further along (one too thick for the thread to take
is turned down to the pipe's diameter). Past where the cone meets the pipe the
crests are the pipe's surface, both standards' incomplete threads (1/2 NPT on its 0.840 in pipe:
from 9.93 mm in). Inside, the tap's minor cone cuts the crests wherever it lies outside the hole,
so a hole the thread is not drilled for, wider than the thread's tap drill, is set to that drill
first: the minor diameter at the small end of its standard length (1/2 NPT: 17.473 mm, L2 in; Rc
1/2: 17.806 mm, 13.2 mm in), as the Hole command drills a tapped hole, so the bore follows the
cone. A narrower hole stays as it is (one too narrow for the thread to take
is opened out to the drill), and a tapped hole keeps the drill it was made
with. A face
the kernel cannot move to the size (something next to it in the way) is refused, saying why. A
modelled Thread on more than one face sets each body's faces to size before it cuts that body's
grooves, those moving the same distance in one face move: holes whose grooves lie apart, and shafts
whose grooves meet nothing. Each face is set and cut in turn for a thread with chamfered ends, a
taper thread, a hole narrowed first or threaded to its bottom, a build with validation other than
each feature, and a group whose shared face move or cut the kernel refuses.

A design saved before modelled threads set their face to the thread's size opens with the shape it
was saved with: as it opens, its modelled threads (a Thread's, a tapped hole's) are marked
`face_as_drawn` (`crates/doc/src/format/pending/thread-series.rs`) and cut into their faces as
drawn, with the basic groove (a hole as wide as the thread filled in to its minor diameter first,
saying so; a tapped hole cut from its drill). Editing such a thread drops the mark, and it is made
at the thread's size; a thread made now never has it.

A tapped hole's modelled thread is cut with continuous flanks, as a Thread's is: each flank is one
face along the thread, not one per half turn. A hole saved before opens with its half-turn faces
(`half_turn_flanks`, `crates/doc/src/format/pending/tapped-continuous-flanks.rs`), and an edit
keeps them.

A Thread's modelled groove starts round the axis on the y axis of the frame the face's cylinder was
built on (`solidcraft_kernel::cylinder_start_at`), and a taper thread's crest cone has its seam
there too. A cylinder's frame has its x axis where the circle it was made from starts: a Cylinder
starts its circle a little over a third of a right angle round from its plane's x axis
(`SEAM_ANGLE`), a sketch circle on its sketch's x axis. The frame is turned back by that angle, so
the groove starts on the plane's y axis, clear of the seam's edge. This is done on the side of a
Cylinder and of an extruded sketch circle, whose making the document reads from the face's name
(`face_seam` in `crates/doc/src/eval_thread.rs`). On any other face, such as an imported or
revolved one or a hole's wall, the groove starts on the world axes, as a Thread
saved before does.
Along the axis the groove starts at the end the frame's own axis starts from. A thread reads every
cylinder's axis pointing one way, so on a part turned end over end the frame's axis points against
it (`CylinderStart::reversed`): the groove is then built along the frame's axis, from that end, with
every end, runout and taper read from there. The frame moves and turns with the part, so a shaft
threaded and then turned is the same solid as the shaft turned and then threaded, turned about its
own axis or end over end (#16875). On a cylinder built as a primitive along Z or X, the groove
starts exactly where threads started before; along Y it starts half a turn round from there. One
along -Z, -X or -Y is the one along Z, X or Y turned end over end, and so is its thread. A sketch
circle extruded from XY starts its groove where threads started before too. Offset
Face moves a flank exactly only when its thread runs along a world axis and its groove starts in a
world plane (#14683). On a part turned about the thread's axis and then threaded, the groove starts
off those planes, so Offset Face moves the flank as a spline fitted to its offset and warns that it
did, as it does for a thread turned after it was cut. A Thread saved before has no `start_on_face`
and keeps its groove started on the world axes, where the thread's axis crossed with world X (world
Y for an axis near X) points, from the lower end of the axis as the thread reads it
(`crates/doc/src/format/pending/thread-start-on-face.rs`); an edit keeps it. A tapped hole's groove
still starts on the world axes.

A tapped hole with a modelled parallel thread is drilled at the size its thread sets the wall to,
with its drill point where the tap drill's is, so the thread has no face to move: a second tapped
hole across the first one is threaded too, where moving its wall to the first hole's radius was
refused (#28931). The thread is planned on that wall, so a thread down to the drill point ends where
the wall at size meets the point: a little deeper than the drilled wall did when the size is under
the drill (M6 drilled 5 mm, at 4.917 mm: (2.5 − 4.917 / 2) / tan 59° = 0.025 mm deeper), a little
higher when it is over it (M6 6H, at 5.035 mm). A hole saved before opens drilled and then set to
size, as it was made (`drilled_then_sized`,
`crates/doc/src/format/pending/hole-tapped-drilled-at-size.rs`), and an edit keeps it.

With no class it cuts the service's **basic groove** of its side: the standard's basic profile
of that side's member between its crest and its root, in an axial half-plane, with straight
flanks at the form's angles and flat crests and roots, each tooth half a pitch wide at the pitch
diameter. Rounds (the ISO metric root radius, the Whitworth and pipe rounds, the buttress root
radius) are not modelled, so every groove is a polygon the screw sweep carries exactly. Its
diameters are the family's basic dimensions:

- the 60° fastener threads (ISO metric, unified, STI) and the rounded V forms (Whitworth, BA, G, R,
  Rc, Rp, Pg): the one basic profile both sides share (ISO 68-1, ASME B1.1, ISO 228-1, ISO 7-1),
  the external root at the internal thread's minor diameter and the internal root at the major;
- MJ, UNJ, trapezoidal and buttress threads: each side to its own root (ISO 2904's d3 and D4 with
  the crest clearance; DIN 513's d3; the handbook's dimensions for the inch buttress);
- Acme and Stub Acme: the basic minor less, and the basic major plus, the handbook's clearance;
- NPT and NPTF: the basic form of height 0.8 P about the pitch diameter E1 at the hand-tight
  plane; NPSM and NPSL the same form, parallel;
- the square thread: square flanks, half a pitch deep.

A **knuckle** thread's round form is no polygon: it can only be cosmetic, and a modelled one is
refused saying so.

External threads are cut from the shaft's surface down to the groove's root; internal threads from
the hole wall out to the groove's root. The cutting section reaches past the face into the air by
the groove's reach, so no skin is left: 0.05 P outside a shaft and 0.1 P inside a hole, never more
than half the distance past the crest at which the groove would meet its neighbouring turn, crest
flat / (2 (tan flank 1 + tan flank 2)). Every ISO metric and Unified thread takes the whole 0.05 P
or 0.1 P; a narrower crest takes less (a 90° V's P/32). A section whose width at the face would reach a pitch is refused: its turns would meet. A
hole drilled wider or narrower than the thread's minor diameter (a tapped hole's drill too) is set
to it first, over the whole face, so the groove has a wall to cut into.

**Taper pipe threads** (R, Rc, NPT, NPTF): the diameters change 1 in 16 along the axis. The
thread starts at a free end, the pipe's end or the hole's mouth (`from`), with the diameter its
standard puts there: an external thread at its small end, its gauge length before the gauge plane
(ISO 7-1's basic gauge length; NPT's hand-tight engagement L1, so E0 + h), an internal one at the
gauge diameter at its face. The groove is SMLib's screw sweep with its section moved off the axis
by half the groove's taper (1/32 for a taper of 1 in 16) of the axial travel per unit length (the
radial law that also makes runouts); its section reaches past the crest by the groove's reach, its
edge following the cone of the groove's own taper, and the material beyond the major cone
(external) or inside the minor cone (internal) is cut with it, as the die or tap cuts the crests,
the crest cone at the standard's crest diameter forming the crest. An external taper thread runs
its standard length unless `length` or `up_to` says otherwise (ISO 7-1's useful thread, NPT's
effective thread L2); an internal one the face. A pipe thread has one start and turns one way. A
taper thread's chamfered tip is measured from the major diameter the taper has at that end. A taper
thread's lines are not drawn in drawing views (they are not parallel to its axis).

**Drills.** A tapped hole is drilled with the service's drill ([tapped holes](thread-catalogue.md)):
the federal handbook H28's drill for classes 1B and 2B nearest 75% of thread, ISO 2306's from its
tables or by its rule, the Pg rule's; else the internal minor diameter to 0.001 mm, a taper
thread's at its small end, a custom thread's its basic minor diameter. The Hole window shows the
drill in its table's unit: inches for an inch drill table (the handbook's), else millimetres. A
drill typed instead must be one the standards accept, the drilled hole being the internal thread's
minor diameter: in a tolerance class whose limits give that diameter, within them (1/4-20 UNC 2B:
4.9784 to 5.2578 mm, ASME B1.1; M8 6H: 6.647 to 6.912 mm, ISO 965-1); with no class, from the
basic minor diameter to the standard's drill (M8: 6.647 to 6.8 mm, ISO 724 and ISO 2306); a taper
thread's from its drill to its minor diameter at the gauge plane (Rc 1/2: 17.806 to 18.631 mm,
ISO 7-1). A Thread in a hole that does not fit says which size of the series the hole takes.

A design saved before the drills came from the thread service keeps the drills its tapped holes
were saved with, even one the service's range would not take (the last release drilled 1/4-28 UNF
5.45 mm, from its own table; the service drills it 5.4102 mm): as it opens, each tapped hole with a
drill is marked `saved_drill_for`, the size its thread comes to then
(`crates/doc/src/format/pending/thread-series.rs`), and is drilled with its saved drill while its
thread comes to that size. A hole whose drill was left to a thread given by a text parameter or
expression is marked where its saved drill is that size's (not one saved for a size the parameter
had before), and takes the service's drill when its thread comes to another size, as a newly
picked size does. The Hole window shows the saved drill and OK keeps it, as does an edit of the
hole's other fields; an edit that picks another size or drill drops the mark, and a hole made now
never has it.

**A tolerance class in the designation.** A designation may end in its tolerance class after a
hyphen, as its standard writes it: `M8-6g`, `M8x1-6H`, `M10x1.25-5g6g`, `1/4-20 UNC-2A`. The
classes a thread takes are the ones the thread service gives that thread on that side, from the
same sourced data as its limits (ISO metric: the free sample pages of ISO 261, 724 and 965 and
FED-STD-H28/21B; Unified: the federal handbook H28). A class the service does not give the
thread, or one for the other side, is refused. The class is kept in the callout, and a modelled
thread is made at the middle of it ([Grooves](#grooves)). A trailing `-LH` makes the thread
left-handed, as the Hand option does.

**Hand.** `hand: right | left | both`. A left-handed groove is the right-handed one's mirror image
(the screw motion about the reversed axis, rising along it); `both` cuts a right- and a
left-handed groove crossing on the face (a reversing screw). A designation ending in `LH` is
left-handed.

**Buttress direction.** `steep_flank: end | start` (the buttress series) says which way the steep
(load) flank of the screw's teeth faces along the thread's axis; a nut cut with the same setting
mates with it (its own steep flanks face the other way).

## Extent

`extent: full | length | up_to`, `length`, `up_to` (a point's place along the axis, or where a
plane crosses it), `from` (a point near the end the thread starts at).

A face end is **free** when no material lies past it in the groove's way: over the span from one
pitch to one and a half past the end, within the radii the groove cuts (the external minor
diameter to the major, a nut's minor diameter to its root, and the face itself). A cap, a chamfer
the groove runs out through, a counterbore wider than the thread are free; a shoulder, a head
whose corners reach past the root, a blind hole's bottom are not.

- At a free end the groove runs out a pitch past the end, into the air.
- At a shoulder that starts at the end of an external thread's face and stays beyond the plane of
  that end, a thread running the whole face goes on through the plane and is trimmed there: the
  root reaches the shoulder at every angle of the last turn, so a nut bottoms out on it, and
  nothing past the plane is cut. A fillet or chamfer at the base stays whole: the groove ends where
  the cylinder does. With no runout, each slice along the axis loses the same, so the groove takes
  exactly length / P turns. A modelled internal thread asked to (`to_bottom`) runs down to a blind
  hole's bottom the same way.
- At any other closed end (a shoulder rising back along the face, a blind hole's bottom, a
  taper's far end, a length stopping within half a pitch of the end) it stops with its section
  clear of the end: its centre as far inside as the section reaches that way, so it stays out of
  the shoulder at that end.
- Inside the face it stops square. For a symmetric section a square stop inside material removes
  exactly length / P turns (what the last section leaves uncut ahead of the stop, it cuts behind
  it in mirror image).

A thread of some length starts at the end nearest `from`; without it, at the face's only free end;
without one, at the end the `face` point lies within a third of the face of. A pick in the middle
of a face whose ends are alike, a modelled thread starts at the end nearer the pick, and a cosmetic
one is refused, naming `from`. A length as long as the face runs the whole face; a taper thread
that runs a whole face starts at its free end, or of two the one nearer the pick.

**Offset** (`offset`, a length, default 0) starts the thread that far in from the end it starts at,
leaving that end plain: an unthreaded lead-in on a bolt, a plain stretch below a hole's mouth, a
thread band in the middle of a rod. `length` and `up_to` are measured from the offset start; Full
runs from there to the far end, and a length past the far end stops there. The start is a square
stop inside the face; the runout (`ease_out`) stays at the inner end. Drawings draw a limit line at
both ends, and `model.threads` reports the offset span as `start`/`end`. Refused: an offset below
0, one as long as the face or longer, one with `tip: start` (the start is no longer a free end;
`tip: end` and `tip: both` chamfer only a free far end), and one on a taper pipe thread, whose standard sets its
gauge diameter at the pipe's end or the hole's mouth.

## Runout and tip

**Runout** (`ease_out`: a length, `standard` = 2.5 P or `short` = 1.25 P, ISO 3508's normal and
short thread runouts x): the thread's inner end, away from where it starts, fades out over that
length, shorter than a turn too: its section moves out of the material as it turns (an external
thread's away from the axis, past the surface; a nut's towards it, into the hole), linearly, by
SMLib's radial screw sweep, and no end face is left. Without it the groove stops square there,
ending in its own profile, a flat face in the axial plane. The runout lies past the full-form
length: beyond a square stop, and before a shoulder up to its clearance (the full form then ends a
runout short of it); at a free end it lies inside the face, the groove reaching nothing at the
end. The start never fades: it runs off its free end, cut by the end face, plain or chamfered
(`tip`); `ease_in` is refused. Where the section moves, the sweep's walls are within its tolerance
(1e-4 P) of the true surfaces; full-depth turns are exact radially.

**Tip** (the Thread window's Chamfer row) defaults to None. Start (`tip: start`) chamfers
only the end the thread starts from. End (`tip: end`) chamfers only the opposite end, leaving
the start side, offset and length unchanged. The chosen end must be free. For example, End is
refused if the thread stops inside the face. Both (`tip: both`) chamfers each free end it reaches.

On a cosmetic or modelled thread the cone makes an angle `chamfer_angle` to the axis (45°). On a shaft it is ISO 4753's chamfered
end: the material outside the cone reaching d_f = d − 2 `chamfer_depth` at the end is cut, the
last teeth tapering into it. In a hole each is a countersink (at the start, the hole's entry):
the material inside the cone that opens to the minor diameter plus 2 `chamfer_depth` at the face
is cut, the first teeth tapering out of it. ISO 4753 bounds a shaft's d_f by the minor diameter; for
the series whose catalogue entry names ISO 4753 for its tip (ISO metric coarse, ISO metric fine and Camera filter) a shaft's
default is that bound, the external thread's root diameter d3 = d − 17H/12 of ISO 724's design
profile (H = √3/2 P, 8.160 for M10), built from the exact profile as the groove is (ISO 724 prints
it rounded, d − 1.226869 P), which lies below the modelled basic root d1 = d − 5H/4.
The cone therefore crosses the root and leaves the end a whole disk of d3 inside a whole conical
ring; a cone ending on the root itself would pinch to nothing wherever the groove reaches the end.
No standard gives the chamfer's depth for any other thread, nor for a hole, so there the default
goes as far past the root in proportion to the thread's depth from crest to root as that one
does: (d − d3) / (d − d1) = 1.226869 / 1.082532 of the depth, below a shaft's root (a Tr20x4, 2.25
deep, is chamfered 2.55 deep) and past a hole's major diameter. A cosmetic thread is only listed,
but its chamfered ends are cut into the part all the same, their default depth taken from the
thread's basic groove: they are the ends a threaded part has. A knuckle thread, whose round form
has no groove to measure the depth on, is refused a tip.

## Sources

- The thread service: solidcore's `threads` module and its family modules, from the federal
  handbooks H28 (1944, 1957, 1969) and FED-STD-H28, the military specifications, the free sample
  pages of the ISO standards (ISO 68-1, 261, 724, 965, 1948 / JIS B 7111, 2306, 2902 to 2904, 7-1, 228-1) and DIN 513;
  each module names its sources and rules, and its tests regenerate the reference database's
  files.
- ISO 3508 (thread runouts) and ISO 4753 (ends of parts with external threads) for the runout and
  the chamfered tip. ISO 4753:2011, figure 1 b) (chamfered end CH; the public preview at
  <https://cdn.standards.iteh.ai/samples/55928/38ddde12863b4c2db35dc929fd502a4d/ISO-4753-2011.pdf>):
  the end's diameter "Maximum diameter at the minor thread diameter", the angle ≤ 50°, the
  incomplete thread u ≤ 2 P.
