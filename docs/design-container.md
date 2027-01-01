# Design containers, version 1

New designs use `.sc`; `.solidcraft` remains a supported legacy extension. Opening detects the ZIP
local-header signature (`50 4b 03 04`) independently of the name; otherwise it uses
the existing JSON design reader and migrations. Plain JSON remains a fully supported,
self-contained input/output format. `io::write_design` keeps its JSON contract;
`io::write_design_container` is the fallible container writer.

Packages have `container.json` with `{"format":"solidcraft-container/1"}` and
`document.json` with the versioned parametric document (`solidcraft/N`, the format in `crates/doc/src/format.rs`).
The independent versions let document migrations evolve without changing blob encodings.
Existing serialized document fields are retained automatically, without a second copy
of the document schema or a deep clone of embedded payloads.

A design's `container.json` may also have an optional `generator` string or JSON object,
such as `{"format":"solidcraft-container/1","generator":{"name":"ExampleTool","version":"1.2.3"}}`.
Container saves preserve this metadata, including nested fields, without a newer-file
warning for the generator alone. Unknown header fields, extension parts or later
container versions still trigger the existing compatibility handling for marked files. The entire header remains limited
to 4096 bytes. The generator is self-declared metadata, not authenticated provenance;
it is not carried by plain JSON export.

Within `document.json`:

- Import features have empty `step` and a `step_blob` reference.
- Mesh imports retain each mesh's name and optional colour, with empty `positions`
  and `triangles` plus a `mesh_blob` reference.
- Canvases retain placement, format and pixel metadata, with empty `data` plus an
  `image_blob` reference. Raw image bytes replace base64 in the package.

References are `blobs/<lowercase SHA-256>.<step|mesh|png|jpeg>`, hashed over the exact
uncompressed payload. Identical content with the same encoding is written once.
Required parts, malformed references, ambiguous embedded payloads, incorrect hashes,
invalid mesh data and unsupported versions produce errors before session adoption.

## Mesh encoding

Mesh blobs begin with the eight ASCII bytes `SCMESH01`, followed by little-endian
`u64` coordinate count and `u64` index count. These count scalar values, not vertices
or triangles. Next come that many IEEE-754 `f64` coordinates, then `u32` indices.
Both counts must be divisible by three; the byte length must match exactly. Coordinates
must be finite and at most 1e9 mm in magnitude; indices must address an existing vertex.
Names and colours remain in JSON. Signed zero and full coordinate precision survive.

The default `fast` policy stores STEP and binary meshes without Deflate for faster
saving and reading. Small document metadata uses Deflate level one, the saved model
(`cache/bodies.bin` and `cache/model.json`) level six; PNG/JPEG are stored directly. An explicit `compact` policy compresses STEP and mesh payloads at
level one. Readers support both policies. This deliberately favors interactive file
operations over maximum compression; compressed STEP was slower in the storage benchmark.
Use `"compression":"compact"` with `file.save` or `file.save_as` to favor file size,
or `io::write_design_container_with_compression` from Rust. `"cache_level": 1` to `9`
on either command sets the Deflate level of the saved model for that save (1 is the
fastest, 9 the smallest, 6 the default; `io::with_saved_model_level` from Rust). It
changes nothing else in the file, and a save never asks or reports anything about it.

A design can carry a level of its own, `cache_level` in its `metadata`
(`document.metadata.set {"key": "cache_level", "value": 9}`; `null` removes it), and
every save of that design then uses it. One save's level is the first of: the
`cache_level` given to the save, the design's own, the "Saved model compression"
preference of the window that saves (which an organization's policy may set), and 6
(`io::saved_model_level`).

## Bounds and recovery

The file is capped at the design file limit, 256 MiB by default (on desktop it can be
raised up to 16 GiB). An embedded STEP source (`.step`), import record (`.records`) or
mesh (`.mesh`) may expand to the STEP and import file limit, 512 MiB by default, and
every other part to the design file limit. All declared expanded parts together, and all
resolved payloads with repeated references counted, are each capped at the two limits
added, 768 MiB by default. These limits guard opening a file. A save is written in full
whatever its size. There are at most 65,534 entries, one for each
different embedded mesh among them; 0.70 and earlier read at most 10,000. A
[signed](formats/cose-provenance.md) save holds at most 10,000 signed parts.
Duplicate/ambiguous entry names, path traversal, damaged lists of entries and multi-disk packages are
refused. Entries are read in memory; no archive paths are extracted to the filesystem. Exact part lengths and ZIP CRCs are
checked, along with blob hashes. Hashes detect correspondence and corruption, not trust.

Saving retains the existing temporary-file/flush/rename protocol and `.bak` backup.
Recovery reads both older JSON and new containers. Browser OPFS, downloads and recovery
use the same container reader/writer; JSON export and Save As remain available.

## Provisional saved display

Saves with `preview: true` can include `cache/preview.json` and
`cache/preview.bin` when the evaluated
world display meshes are already warm. When embedding the model, the window asks for it so a file
browser can show the model in 3D (Quick Look on macOS, #19328); other engine saves omit this
redundant display data unless they ask. `cache/preview.bin` is stored Deflate-compressed. It is
separate from the native B-rep cache below. Saving never triangulates a cold body for this
cache. Pending occurrence moves, active sketch edits, feature errors and oversized
previews omit it. The cache is bounded to 8 MiB, 1,024 bodies and 100,000 triangles;
its manifest is at most 64 KiB. Body names/colours and contiguous binary mesh slices
use the same lossless encoding as imported meshes. Extra cache size is optional;
it is omitted if it would put the container near the file-size cap.

A part placed more than once keeps one mesh. When a body's display mesh is an earlier
body's moved by the placement between their two frames, vertices and shading normals
alike (the further occurrences of a component, such as a patterned screw), its slice
is not a mesh but a placed copy:
`SCCOPY01`, the index of the earlier manifest entry (u64) and the placement's sixteen
numbers, row by row (f64, a point is a row vector on the left), 144 bytes, little-endian.
The entry it names is an earlier one stored in full, never another copy. A reader gives
back every body's whole mesh. The bounds above count each copy as the mesh it shows, for
writers and readers alike, so a copy never lets a cache hold, or a small file unfold into,
more than a cache of whole meshes may; a damaged copy is a cache miss like any other.
Bodies whose meshes differ are each stored in full, and so is a copy of a mesh smaller
than those 144 bytes, so the stored payload never passes the bytes it unfolds to.

The manifest includes SHA-256 of the exact document metadata (whose blob references
contain content hashes), the preview payload, `solidcraft-preview/2` and the application
package version. A version mismatch invalidates the display cache. The file browser extensions
also show a `solidcraft-preview/1` cache, the tag before placed copies. Development builds
with the same package version may briefly show an older picture before the authoritative
rebuild replaces it; previews never supply model state. Earlier draft containers using
`solvecraft-container/1` remain readable, with their obsolete previews treated as misses.
Missing, obsolete, oversized or malformed preview data is a cache miss, not a failed
design open. All archive-wide safety budgets still apply.

Desktop Open can render these meshes on its existing file worker and show a clearly
labelled saved picture in the opening dialog before timeline reconstruction finishes.
It uses only the normal command's file snapshot, without a second file read. The picture
is approximate shading without face paint or picking. A conservative 16-million-pixel
raster budget rejects excessive overdraw before rendering, including repeated large
triangles in a small hostile cache. The picture is never adopted as editable
geometry, used for measurements, or used to seed evaluated model state. The original
design remains intact until the complete rebuilt session is ready. Cancellation or
any change of active document/revision discards both preview and completion.

Desktop Open and the CLI can take the evaluation from the file or the local store
when the model matches the design and build. Otherwise they evaluate the timeline. The saved picture is not an
interactive viewport.

## Seekable reader (phase 2, first increment)

`io::DesignContainerReader<R: Read + Seek>` accepts a container source such as a
file or a memory cursor. It inspects a bounded ZIP directory suffix and entry
headers, then `preview()` reads the optional display entries and document metadata.
`read_document()` consumes the reader and resolves and validates the required
source blobs through the same archive. No complete archive buffer is required.
The existing byte-based readers use this implementation too; JSON keeps its existing
reader. `read_design_file` integrates it with desktop Open using one file handle,
without buffering the complete container. Browser VFS uses a memory cursor.

Metadata used to validate a provisional cache is retained in an immutable buffer
and reused for authoritative reconstruction. Concurrent in-place writes therefore
either retain that document or fail required-part CRC/hash validation. Optional
preview success never validates source blobs or makes a document editable. An invalid required blob still
fails the later document read. ZIP directory scans can touch a bounded suffix of a
stored blob; deferral means not loading or decoding the complete payload, not zero
physical reads of its byte range. Standalone previews cap `document.json` at 16 MiB.
When opening a design with a model cache, Open can check the cache against the full
`document.json` within the authoritative part-size budget. Open reuses those bytes
for document validation and loading.

## Model cache

Desktop Save, CLI saves and the MCP save tool keep the evaluated model locally by default.
To record that choice in the design, set `metadata.cache_location` to `local` with
`document.metadata.set`. Set it to `file` to embed the model, or remove the key with
`null` to use the desktop preference. A save's own `cache_location` takes precedence.
An explicit `cache` overrides both choices. True embeds the model and false skips both copies.

SolidCraft keeps local models in `imports/opened-designs` under the system's per-user
cache folder for SolidCraft (`~/Library/Caches/SolidCraft` on macOS). The
`SOLIDCRAFT_IMPORT_CACHE_DIR` override still applies. Clearing reused imports also
clears locally cached designs, including those in the earlier application data folder.
The cache key uses the same container content and format as Open.
A self-contained design can reuse this copy in another checkout. Designs with links,
sketch text or external frame profiles keep a path-specific key. Signed designs always
rebuild. The local store is disposable and subject to eviction. A missing or damaged
entry costs a rebuild. The desktop budget starts at 512 MiB and 500 entries. Raising
the budget allows more entries too. Headless saves use the default budget. Each
entry still has to fit the design file limit.

The raw `file.save` and `file.save_as` commands still embed the model when neither
the design nor the caller specifies a location. With `cache_location: "auto"` they
follow the design and otherwise use local storage. An embedded model uses two entries,
`cache/model.json` and `cache/bodies.bin`. Plain JSON and recovery files leave
the model out. Browser hosts retain their own save defaults.

Saving never forces placement, evaluation or tessellation. A save can reuse the
session's own evaluation only when it matches the document
being saved (`Model::is_current`). An active sketch, or a timeline in which every
feature fails, leaves the cache out; the design saves as before. A failing feature
is kept with its outcome: its error, the code of the kernel call it failed in, its
warning, a sketch's lost projections and the state it left (the one before it).
Opening with the same build shows that failure without running the feature again; a
changed input, or another build, evaluates it as before. A kernel panic and a failed
Repair Part (its report is not recorded) are left out, and opening evaluates only those
features again (#18815).
A component moved and not captured yet stops the save instead, naming it: capture or revert the move first (#9736). A cache
over its budgets keeps fewer states (below) and is left out only when not even
the final state fits.

A cache that keeps every state is written with zero in each feature's `ms` field, so
how long a feature happened to take does not change the file: the design saves to
the same bytes however fast it was evaluated (#33202). A design opened from such a
file has no time for the features it took from it until they are evaluated again:
the history tooltip and the `ms` of replies give none. A cache over its budgets is
the exception. The states it keeps are chosen by those times (below), so two saves
of such a design can keep different states and differ, and it is written with the
times: a design opened from it and saved again then chooses the same states, where
without them the features evaluated while opening would outrank the slow ones the
file kept. Readers accept and show the times of such a cache and of older builds.
Where a time decides what to keep (the evaluation cache in memory, the states of a
cache over its budgets), a result without one counts as 100 ms: it outlasts results
known to be quick and gives way to slow ones. That figure is never shown or saved.

The model is the whole evaluation: every feature's result (warning, boolean
diagnostics, whether it was skipped, its fingerprint) and the state after it
(bodies, solved sketches, construction geometry, sheet metal bodies, threads,
the blend records later features read, the bodies each body pattern left out,
whose copies keep their stored names, and how each Frame Member finished its members' ends), and the body check mode it was evaluated
under (`each_step`, `each_feature` or `off`): a design opened under another mode is
evaluated again. A body made by constant-radius rounds is recorded with the edges they
rounded and their radii, and the body they were made on (stored like any other body,
once, though no state holds it): a later round at a corner where those rounds meet
blends them again with it, in a design opened from the file as in one evaluated anew.
A moved or mirrored copy of such a body is recorded with the body it was moved from
and the move's matrix, and its rounds are moved again as it is read
(a thinned cache keeps those bodies with the bodies made from them). States share what they share: a body that
later features pass through unchanged, its face names and a solved sketch are each
recorded once. Face names are kept as worked out (saving works out any not asked
for yet), so a body taken from the file is named exactly as when it was saved.
The finished beads of the design's welds are kept beside the states (`weld_beads`), as
exact B-rep in the same `cache/bodies.bin`: per weld its solids, what its builder told of
them, the boxes it is watched by and the parts it touches. Opening with the same evaluation
source takes them as built; another build's are drawn until this build has built its own.
Where its own come out differently on the same parts, the saved ones stay, as a saved body
does: the open says so, and Use Rebuilt Body shows the rebuilt ones. A file saved with such
beads marks them (`as_saved`), so the next open compares them again. The
weld records in `document.json` stay what a weld is: its beads follow its parts, and an edit
builds them again. A weld without finished beads, or with one that does not read back exactly,
is built on opening, and a cache without room for everything leaves the beads out first.
A design whose stored names predate format 14 (marked `?`) saves without a model:
those names find no face or edge, and the features holding them ask for their
references to be picked again (a sketch names the projections it lost instead).

Both entries are Deflate-compressed at level six under either compression policy. They
were at level one, whose fixed Huffman codes left about twice as much on disk: the
`cache/bodies.bin` of a design of 1,280 bodies (11.8 MB encoded) took 1.77 MB and 14 ms
at level one and takes 0.93 MB and 46 ms at level six; that of a shelled housing part
(571 KB encoded) went from 74 KB and 0.8 ms to 38 KB and 3.3 ms. Reading back is no
slower (13.0 ms and 9.6 ms for the large design). As whole files, the large design went
from 1.96 MB to 1.08 MB and its save from 232 ms to 265 ms (`solidcraft-cli bench-open
--save`, a `ci` build, the median of seven); the housing part went from 146 KB to 109 KB
with no measurable change to its save (about 0.2 s, most of it not compression). Level
nine gives 1.00 MB and 303 ms for the large design. Every release reads any Deflate level,
so this is no format change (#19988).

The bodies after each feature repeat most of the bodies before it, often megabytes back,
and Deflate finds a repeat at most 32 KB back. So the repeats are taken out first
(`crates/io/src/design/repeats.rs`). `cache/bodies.bin` starts with the length of a list of
copies (u64, little-endian). The list follows, and then the bytes that no copy gives. A copy
is three numbers: how many of those bytes come before it, how many bytes it copies, and how
far back they start. Each number is in seven-bit groups, the lowest first, with the high bit
set on all but the last. `unpacked` in `cache/model.json` is the length of the bodies, and
`payload` the SHA-256 of the entry as stored. The limits on a saved model count its bodies
unpacked. This is `solidcraft-model-cache/12`, or `/13` for a design with an inclined Rib or
Web. Releases up to 0.77.0 wrote `/10` and `/11` for the same two, whose bodies are not packed
and which have no `unpacked`. Both are still read; those releases skip a `/12` or `/13` cache
and evaluate the design.

Unpacked, `cache/bodies.bin` holds every distinct body once, in
[SolidCraft's native B-rep encoding](native-brep.md), as contiguous slices. The
encoding is exact: a decoded body is the body that was saved, number for number
(procedural intersection curves, placed revolutions and planes are stored as the
kernel holds them, never refitted). Identical bodies share one slice (keyed by the
SHA-256 of their encoding), and a placed copy of a repeated part (an instance from
a STEP assembly) records the part and its matrix, so it shows that part's display
again instead of being meshed on its own.

A mesh body (an imported STL or 3MF, or a STEP part shown as a mesh of its faces) has no
B-rep to encode. Its slice starts `SCMESH01`, then the length of a JSON header (u32) and the
header (its vertex and triangle counts, colour and paint), then each vertex as three f64
and each triangle as three u32, little-endian: the triangles exactly as the body holds them.
Before #9170 one mesh body left the cache out for the whole model. As for a B-rep body, a
mesh body is kept only when its slice reads back as the same vertices, bit for bit, the
same triangles, colour and paint; the picture shown while opening draws its triangles.

`cache/model.json` records `solidcraft-model-cache/12`, the producer revision
`solidcraft-truck-adapter/4`, the application version, the build (source commit,
CPU architecture and OS), the evaluation source (below, with the CPU architecture
and OS), the geometry kernel that computed it (`solidcore`; earlier builds could write `smlib`, a cache this build evaluates again), the SHA-256 of the exact `document.json` (whose blob references pin every
STEP, mesh and image payload) and of `cache/bodies.bin`, the slices, each kernel
body's slice and display share, and the model's records. A cache is read back only
when the format, the producer, the evaluation source, the platform, the kernel and both
digests match: the same source compiled for the same platform computes the same
numbers on the same kernel; a design opened on the other kernel is evaluated on it. The application version and the commit are recorded, not compared.
The model of a design with something an older version would build otherwise names it in the format,
so a version that doesn't know it evaluates the design again: drafted or separate ribs
(`+rib-draft`, `+rib-new-body`), and distances beside a feature's one distance, such as a thickness
that varies (`+own-distances`; `own_distances` in the records lists the kinds of features).

Because the whole of `document.json` is hashed, a tool that edits it in place, even only its
`metadata` (a PDM or ERP updating a description or a part number), leaves the cache unused: the
next open evaluates the design again. Where SolidCraft can run, change the properties with it,
which keeps the cache:

```sh
solidcraft-cli exec --in part.scprt --save part.scprt document.metadata.set '{"values": {"description": "Bracket"}}'
```

A model with a custom Rib or Web growth direction uses `solidcraft-model-cache/13` and
records the direction capability even in a partial cache. Earlier builds skip that
cache, so opening and saving cannot replace the inclined wall with a fixed import.
On return, a build that understands the direction rebuilds a model saved without
that capability from the preserved timeline.

The evaluation source (`SOLIDCRAFT_EVALUATION_SOURCE`, `apps/solidcraft-cli/evaluation_source.rs`) is a
digest of the committed source a model is computed from: the `doc` crate and every
workspace crate it is built from (a test checks the list against their manifests),
the vendored kernel in `solidcore/` and the patched dependencies in `vendor/` (not the
interface's renderer), the locked versions of every other dependency, the workspace `Cargo.toml`
without the application's version, `.cargo/config.toml`, and the cache's own reader. An update
that changed none of it (the interface, the commands, other file formats, a new
version number) opens designs from the caches the build before it wrote (#7168);
one that changed any of it (a kernel fix, the codec, a dependency) evaluates them
again, once, and the next save writes a cache of its own. Without `git` (Docker,
Nix, or a source archive), `build.rs` hashes those same inputs from disk; a build
whose source cannot be read (`"unknown"`) never reads a cache.

The fixed budgets of earlier caches (4,096 bodies, 100,000 faces, 64 MiB) scale
with the design now: up to 200,000 body records, 100,000 distinct bodies, a manifest
of an eighth of the design file limit (32 MiB at the default limit, and never less)
and a payload within the container's part limit (the design file limit),
leaving room for the document. Individual bodies keep the codec's own limits. The
archive-wide budgets in [Bounds and recovery](#bounds-and-recovery) are unchanged.
Decoding runs under `kernel::guard` and is linear in the payload's bytes.

A model whose cache would push the container past them keeps fewer states
(`SavedModel::thinned`, #3220): the final state (what the design shows), then the
other states, the slowest feature's first (the evaluations opening would otherwise
repeat for longest), each while what it adds still fits: the bodies no state kept
so far holds (a body is stored once however many states hold it) and the records
of the state, those bodies, their names and sketches. Sheet bodies, like sketches, are
written once and named by place in the states (most features leave the sheets as they were); a
thinned cache keeps all of them. Sheets made from surfaces are written the same way, in a
list of their own (`surface_sheets`; format 9 wrote them out again in every state). So are the
tap markings (cosmetic threads): a state lists the
markings of every feature before it, so writing them with each state grew with the square of the
features (400 marked cylinders: 34 of a 37 MB manifest); each marking is written once and a state
names its markings as runs of places, and a thinned cache keeps all of them. So are the states' sketch keys (the evaluation key of each
sketch before the state): each distinct set is written once, as the keys it sets and drops
relative to the set written before it, and a state names its set by place; a thinned cache
keeps all of them too. Resolved face points are also stored once per feature and distinct value,
with each state naming its entries as sorted runs of table positions. These are the points
found before a feature ran: a pattern or mirror of a cut needs them when the cut split its
target face. Thinning keeps and budgets the whole table. A cache without this table is
discarded, so opening rebuilds the points from the design's history.
The bodies each feature made or changed (`feature_bodies`) are stored the same way since 0.77,
as a list of `[feature, body names]` that the states name by runs of places. Versions 0.68 to
0.76 wrote the entries into every state after the feature, which grew with the square of the
features (160 of the 182 MB of a 5,484-feature design's records). Caches written that way are
still read. Those versions discard a cache with the list and evaluate the design.
What a feature says on its timeline row beside warnings and errors is kept in the same way
(`feature_notes`, a list of `[feature, notes]`): the pieces a cut split a body into, how the
bodies touch that a join kept apart, and how far a hole's start moved to the face. The list is
left out when no feature says any. A cache without it reads as before, with none of the three.
When the rest of the
manifest (the bodies' table, the slices) then leaves too little room, the choice
is made again within that much less, and the final state alone is always tried.
A feature whose state is left out records none. The cache is left out (and the
save logs it) only when not even the final state fits; a thinned cache logs how
many features kept their state.

### Opening from the model

Open takes the model as the design's evaluation (`Model::adopt`) when the key
matches and every feature's fingerprint (its definition, the parameters and
imported files it reads, the features before it, the timeline marker) is the one
the opened document gives it now. Nothing is evaluated: the imported STEP text is
resolved and hashed, never parsed. Every feature is up to date, so an edit
evaluates from the first feature it changes, as after any evaluation: a feature
appended or edited at the end evaluates from the saved final state, an edit to
feature k from the saved state before k. Moving the timeline marker, undo and redo
reuse the saved results whose fingerprints come back. `SOLIDCRAFT_NO_MODEL_CACHE`
set evaluates anyway.

A thinned cache is taken the same way, and the features whose state it left out
are evaluated while opening, each from the state before it (kept or just
evaluated); the states it kept after them stand. Opening then costs the
evaluations of those features only, and the model is whole afterwards: nothing
else in the application sees a missing state. Should one of them fail now, the
features after it are evaluated too, as a full evaluation would.

Any failure (a key or fingerprint mismatch, a malformed record, a body that does
not decode) is a miss: the design is evaluated from its timeline as before, and
only that.

### Showing another build's model while opening

A cache whose format, producer, kernel and document digest match but whose
evaluation source or platform does not (a design saved by an earlier or later
version, or by the same version on another operating system) is *stale*
(`CacheStanding::Stale`). It is never the design's model: Open evaluates the
timeline exactly as for a miss. A person's own Open (in the desktop and web app;
not a program's `doc.open`, nor with "Wait for files to open") first shows the
design as that cache has it, in a tab of its own, read with every bound and
check a current cache has and taken without evaluating anything
(`Session::provisional_from`): every feature's saved result when this build
fingerprints the features the same way, otherwise only the model's final state
(`Model::showing`, a model that is never evaluated, never current and never
saved). The status line says it is rebuilding and shows the saved model. That
design is `provisional`: view only. Only the view's commands, what the document
says of itself and the commands that open another design run; everything else
(edits, saves, exports, picks, measurements, plugins) waits for the rebuild and
runs once it is done, in the order asked (`wait_for_rebuild`), so nothing acts
on, saves or exports a body another build computed. The status line keeps
saying that it waits; an export says "Exported" with its warnings only when
its file is written, and one whose tab closed first is reported in Messages as
not written. Past 1000 waiting commands, one is refused (`PROVISIONAL_REFUSAL`). The moment the evaluation is done the evaluated design takes the
same tab, keeping the view, also while another tab is shown; a cancelled or
failed open closes it and says why. A signed file shows nothing, as it adopts no
cache.

This replaces the earlier rule that a cache never supplies evaluated session
state. It is safe because the cache is the result of evaluating exactly this
document with exactly this evaluation source: the hashes tie it to the document (and
through it to every source blob) and to its own payload, the evaluation key to the
code that computed it, the fingerprints to every feature's inputs, and the exact encoding
gives back the bodies number for number. Hashes are not trust: a crafted file can
carry a cache whose geometry disagrees with its timeline, as a crafted STEP file
can carry any geometry. Every decoded body passes the same structural and resource
checks, under `kernel::guard`, and Compute All (`timeline.compute_all`) evaluates
the whole timeline again.

Before the session is ready the cache still supplies the picture (a bounded mesh
of the placed bodies) shown while opening. Earlier `cache/key.json` and
`cache/brep.bin` entries are ignored.

## Review increments and kernel independence

The implementation is split into the following review increments after the
phase-one container PR (#327):

1. Seekable IO and its read-volume/hostile-input tests (the API above).
2. A versioned SolidCraft-owned B-rep schema and bounded binary codec, tested without
   constructing a kernel body. Topology references, oriented edge uses and face
   loops, geometric domains, analytic/spline curve and surface definitions, units,
   tolerances and orientation must have explicit semantics. Preserve face-source
   certificates, persistent names and history using SolidCraft-owned identities.
   No kernel serialized structs, memory layouts, pointers or opaque kernel blobs
   form part of the persisted contract. No evaluated STEP round trip is a substitute.
3. Separate adapters between the neutral schema and supported kernels. Unsupported
   geometry or provenance is a cache miss. Explicitly fitted intersection splines
   carry their fitting target and remain provisional display geometry. A neutral
   file schema alone does not prove interoperability: each adapter needs round-trip,
   modelling and naming tests; compatibility with a second kernel is unverified
   until that adapter exists. Kernel/version information belongs in producer and
   capability metadata, not in the topology encoding. Conservative cache invalidation
   is allowed across kernels while authoritative document reopening still works.
4. Integrate deferred source reading and provisional B-rep display into the open
   worker with immutable-input and document/revision guards. Rebuild authoritatively
   before editing, picking or measuring. B-rep alone is not a complete evaluated
   session: sketches, construction, placements and other non-solid state still matter.
5. Measure cold first display, time until editing, save latency, size and peak memory
   on a public STEP-based design. Include cache hits/misses, plain JSON and browser
   fallback, and report baselines and limitations in `docs/perf.md`.

Default saving must remain fast: do not force cold evaluation or meshing merely to
produce a disposable cache. Do not add redundant display meshes by default; the
existing preview remains opt-in. GPU tessellation is independent work. Continue
using format/application constants rather than source-tree hashing build scripts,
retain JSON Save As/MCP/script compatibility and the documented legacy shims, and
run standalone wasm validation on each published code revision.

## Portable thumbnail

A save with the model in the file may add `cache/thumbnail.png` and its small
`cache/thumbnail.json` key. The picture is a 512 x 384 PNG, bounded to 512 KiB,
keyed by `solidcraft-thumbnail/2`, exact document SHA-256 and PNG SHA-256. The key
also records the application version, but a reader does not require it: an update
must not hide every saved picture. Pictures of the earlier
`solidcraft-thumbnail/1` are misses and are drawn again.

The picture is the model cut out over transparent pixels: the visible bodies with
their appearances and edges, or the shown sketches of a design without bodies. The
camera is always the isometric home view, orthographic, fitted to the model's
outline with a margin of 6% of the shorter side. It has no backdrop, grid or axes.
Because every picture is isometric, the app draws one ground grid in the theme's
3D view colours under all of them (`ui_kit::file_preview`).

A private, ancillary PNG chunk, `scSh`, holds the model's footprint: the model
dropped onto its lowest level, as a 160 x 128 grey PNG covering picture pixels
x -64 to 576 and y 0 to 512, at most 32 KiB. The app blurs it into the shadow on
its grid. It travels inside the picture, so the container has no extra part, and
other PNG readers skip it. A picture without it casts no shadow.

A save draws the placed model with the renderer the host installed, or with the
CPU rasterizer in a process with none, so command-line and headless saves have
pictures too. It does not evaluate features. It does mesh bodies that nothing has
drawn yet, giving up before the next body once meshing has taken five seconds,
and it omits the picture of more than 1,024 bodies or 1,000,000 triangles. A
design of more than 256 occurrences is not placed for its picture alone. An open
sketch or a feature error does not drop the picture; pending moves and a joint
drag do, as does `cache: false`. Plain JSON never contains the PNG. The same
writer is used by desktop and browser saves.

The seekable thumbnail reader checks the small key, retained document metadata,
PNG size/header and hashes without resolving source blobs. The Home/Recent Files
and parts library reader tries its local picture cache, then this portable
picture, then its existing background reconstruction. PNG decoding, of the picture
and of its footprint, has dimension and allocation limits. Missing, mismatched,
truncated or malformed pictures are misses and never prevent authoritative
document opening.

On macOS, SolidCraft.app carries two Quick Look extensions (`apps/solidcraft-quicklook`): Finder
shows this picture as the design's icon, and Space shows the design's saved display meshes
(see "Provisional saved display") in a 3D view turned by dragging, panned by Shift-dragging,
right-dragging or middle-dragging, zoomed by scrolling or pinching, and reset by
Option-double-clicking or middle double-clicking, or this picture when the design has none. They read the container with
`crates/design-preview`, which has no kernel and bounds every read as the writers do; they check
the container format, the PNG header and size and every mesh blob, but not the caches' keys or
build: a stale picture or mesh there only shows an older look. Core Graphics scales the PNG, and
Metal draws the meshes only when the view changes; nothing evaluates or tessellates the model.
A design with neither cache keeps the generic icon and card.

`solidcraft-cli thumbnail part.sc --out part.png` writes this picture to a file through the same
`crates/design-preview` reader, with the same checks. An older design may hold the 240 x 150 picture
of `solidcraft-thumbnail/1`; the command writes it as it is, and its reply gives the picture's real size.

Desktop thumbnail reads seek within the file. The browser VFS supplies a bounded
in-memory buffer instead; it avoids geometry reconstruction but does not provide
range-based OPFS reads. IO checks the PNG header and hashes, while the consuming
UI performs the full bounded PNG decode.
