# Where code goes: SolidCraft or scx

[scx](https://github.com/tangency-labs/scx) is planned to become SolidCraft's default kernel ([#42580](https://github.com/tangency-labs/solidcraft/issues/42580)). This page says what belongs in SolidCraft and what in scx once it is here, when SolidCraft uses an scx crate directly and when it goes through the kernel interface, and how we get there from today's code.

**Nothing has to move at once.** The rules start in steps, and each part below says which step it belongs to:

| Step | When | What applies |
|---|---|---|
| **Today** | until the first SolidCraft release that contains scx. scx is the default from that release on | The rules we have. This page changes none of them |
| **With scx** | from that release on | Rules 1, 2 and 4, for new code. Rule 3 is tried out on gears first. Code that is already here stays where it is until somebody moves it |
| **Later** | one feature at a time, with no date | Features and parts of the timeline move into scx |

## These rules can be questioned
If you have a good reason why a rule here is wrong, or doesn't fit your case, please say so. Raise it on the issue or pull request it affects. Name the rule, show what speaks against it (a shape, a measurement, a case it didn't consider) and say what you would do instead. Carry on with the parts that don't depend on the answer. Until a maintainer answers, follow the rule or keep the pull request in draft. An exception we agree on is written down with its reason. scx's [contribution guide](https://github.com/tangency-labs/scx/blob/main/CONTRIBUTING.md) works the same way.

## Today
- Kernel work goes in `solidcore/`, as [CONTRIBUTING.md](../CONTRIBUTING.md#kernel-work-goes-in-solidcore) says. Fixes and features for solidcore are welcome.
- Before you start a big new kernel feature, ask which kernel it should be built in: it would have to be built again in scx.
- Features live in SolidCraft's `crates/feature-<name>` crates, and reach the kernel through `kernel-api`.
- `cargo xtask layers` and `cargo xtask app-geometry` check what they check now.
- SolidCraft uses no scx kernel crate yet.

## Where we want to get
Most CAD work that can live in a library lives in scx's crates, where any program can use it. SolidCraft is the application built on them. That is meant to include features, if the trial with gears bears it out: a gear or a weld is a helper crate of scx. It works with scx's kernel out of the box, and with any other kernel through a small interface of its own.

Why:
- **Used once, tested once.** Another CAD program, a script or a test can use a feature without SolidCraft's timeline or windows.
- **One place for calculations.** Today a feature's geometry is spread over the feature crate, SolidCraft's shared crates and the kernel.
- **The kernel stays replaceable.** A feature states what it needs from a kernel, so it isn't tied to one, scx included.
- **SolidCraft gets smaller,** and its reviews can be about how the application behaves.

`scx-gears` is the first example. It is not finished: it still uses two scx crates that belong to the kernel side. Most of scx's other feature crates (frames, sheet metal, welds, plastic parts and more) still call scx's kernel directly.

## Rule 1 (with scx): SolidCraft or scx?
Ask in this order. The first yes decides.

1. **Does it need SolidCraft itself?** Commands, the design file, parameters and expressions as the user typed them, selection, settings, defaults, windows, texts. Then it goes in SolidCraft.
2. **Is it only there for SolidCraft's own formats or older SolidCraft files?** SolidCraft.
3. **Could another CAD program use it?** Geometry, a feature's calculation, a standard's sizes, a solver, a file format such as STEP or DXF. Then it goes in scx.
4. **Still unsure?** Ask on the issue. If it computes something from coordinates, expect the answer to be scx.

Most features are both. For a gear:

| Part | Where |
|---|---|
| Tooth shape, standard sizes, checking the values, the steps that build the body, typed reasons for a refusal | scx (`scx-gears`) |
| Joining those steps to `kernel-api` | SolidCraft |
| The command, its dialog, default values, saving it in the design, the words of a message | SolidCraft |

Other cases that come up:

| scx | SolidCraft |
|---|---|
| Solving sketch constraints | Sketch tools, dragging |
| Hidden lines, hatch lines, section curves | Sheets, templates, title blocks |
| Triangles for display | Drawing them on the graphics card |
| What an operation did to each face and edge | Which face a saved pick means after an edit |
| A typed reason for a refusal, with the size that fits where one is known | The sentence the user reads, and its translation |

## Rule 2 (with scx): use the scx crate directly, or go through `kernel-api`?
**The test: does the call take, give or read a body, or a face or edge of one?** If it does, it goes through the kernel interface. Reading and writing files is the one exception: it has an interface of its own (see below). If it doesn't, it is a library call and stays out of `kernel-api`.

| Kind of scx crate | Examples | Who may depend on it |
|---|---|---|
| **Base:** crates without bodies: numbers, curves, surfaces, profiles, the sketch solver, tables of sizes. Most are listed under `[base]` in scx's `layers.txt`; the rest are being checked for it | `scx-num`, `scx-curve`, `scx-planar`, `scx-sketch` | Any SolidCraft crate, directly |
| **Kernel:** bodies, and operations on them | `scx-brep`, `scx-boolean`, `scx-blend` | Only scx's adapter in SolidCraft. Everything else calls `kernel-api` |
| **Files:** formats that hold bodies | `scx-step` | Only a small binding crate for that format in SolidCraft. Everything else calls the format's own interface, not `kernel-api` |
| **Feature:** a feature's calculation and steps, over its own small interface | `scx-gears` | SolidCraft's code for that feature, directly. It joins the feature's interface to `kernel-api`, so the feature runs on the kernel the design uses |
| **Ready binding:** a feature joined to scx's kernel | `scx-gears-scx` | Nothing in SolidCraft. scx tests its features with it, and programs without a kernel interface of their own can use it |

Hidden lines and display triangles are worked out in scx, but the crates that do it (`scx-hlr`, `scx-tess`, `scx-mesh`) read bodies. So they count as kernel crates and are reached through `kernel-api`.

**Files aren't the kernel's job** (proposed for STEP: [kernel-layer.md](design/kernel-layer.md) still says that solidcore reads it, and changing that is being decided). Reading STEP is not a geometry operation, and a kernel needn't know about files. So STEP gets a small interface of its own beside `kernel-api`, and SolidCraft picks the reader that fits the design's kernel. On scx that is a binding that calls `scx-step` as a library. `scx-step` builds scx's own bodies, so they go into the design as they are. Designs on solidcore keep solidcore's reader for as long as solidcore is here. IGES comes in through the neutral model and needs no reader of its own.

A body that crosses from one kernel to another goes through the neutral model, `scx-cadir-model` ([#42711](https://github.com/tangency-labs/solidcraft/pull/42711)).

`kernel-api` grows by general operations on bodies that several features need, or that any kernel could offer, never by "make a gear". That is why SolidCraft joins each feature to `kernel-api` itself: the interface doesn't grow with every feature, one join serves every kernel behind it, and the timeline can see a feature's steps. The cost is that this join needs tests of its own.

**What doesn't go into `kernel-api`.** A new method goes in only if it takes, gives or reads a body, or a face or edge of one. Tables of standard sizes, file formats without bodies such as DXF, and maths on points, lines, curves and planes are called as libraries. That doesn't put them into the app: maths that several features share has a geometry crate of its own, with its tests, so that nobody writes it a second time. Methods that work out a drawing view or a section from a body do read it and stay, even where a hatch is drawn on the result afterwards. Some of what doesn't belong is in `kernel-api` today:

| Family in `kernel-api` | What it is |
|---|---|
| `Threads` | Standard sizes, tap drills, how a size is written |
| `Dxf` | Converting, placing and checking the shapes of DXF files |
| `Hatching`, `Planar`, `Lines`, `Curves`, `Affine`, `Sections`, `Developables`, `Tessellate` | Maths on points, curves, planes and triangles |
| Most of `Datums` and `Projections` | The same. The few methods that do read a body stay |

None of this gets a counterpart in `HeldKernel`, the interface scx is joined through: another kernel shouldn't have to know tap drills. **While SolidCraft has both kernels, these families stay as they are.** Nothing is moved before scx is the default.

If the kernel can't do an operation, the feature says so by name. It doesn't fall back to another kernel.

**In the browser.** Everything below SolidCraft's apps has to build for `wasm32`. That holds for every scx crate SolidCraft uses directly too. scx guards it in its own checks, as SolidCraft does.

## Rule 3 (gears first): what a feature crate looks like
**Gears is the trial, and it starts once scx has landed.** The rule for every other feature follows from it, once gears works end to end. Until then features, new ones too, stay in SolidCraft's `feature-*` crates. This is what the trial starts from:

1. `scx-<feature>` holds the calculation, the values and the typed errors. It states what it needs from a kernel in one small interface of its own.
2. It may use scx's base crates, inside and in that interface. It uses no kernel crate and no other feature.
3. `scx-<feature>-scx` fulfils the interface with scx's kernel.
4. The feature's tests can run with any binding: scx runs them with its own, SolidCraft with the one to `kernel-api`. This isn't so yet: gears' tests call scx's bodies directly, and need a small interface of their own to make a test part and measure it.
5. Neither crate has SolidCraft types, texts or settings.
6. A feature that is only calculation, such as a thread's sizes, needs no interface.
7. The interface hands back what each step did to every face and edge. SolidCraft needs that to find the faces and edges people picked in saved designs.

**While SolidCraft has both kernels,** a feature crate first does exactly what SolidCraft's feature does today. SolidCraft fulfils the crate's interface through its own `kernel-api`, so the feature works with either kernel and nobody using it notices a difference. A feature uses either solidcore's maths crates or scx's base crates, never both. It changes over when it moves to its scx crate.

## Rule 4 (with scx): a change that needs both
- The scx part goes first, with its own test there. SolidCraft's part follows on the scx version that has it.
- **How long that takes:** scx is published every 8 hours, or sooner when the maintainers ask for a fix. SolidCraft takes it from crates.io, each crate at one exact version. If a fix can't wait, there can be a patch release: the version SolidCraft uses plus only that fix.
- **Moving to a new version:** you push a change to scx, and then the change to SolidCraft that depends on it. One SolidCraft pull request moves to the new scx version and brings the changes that waited for it. SolidCraft's full tests run there. If scx is at fault, SolidCraft stays on the version it has. This isn't set up yet.
- **Fix a bug where the code is.** Nobody has to move a crate to fix something in it.
- New features start in SolidCraft's `feature-*` crates until the trial with gears has settled rule 3.

## Later: moving what is here
- **Gears go first,** once scx has landed. That shows what `kernel-api` still lacks, and these rules are corrected by what we learn. Whether and when the other 13 feature crates move is open until then.
- **Features would then move one at a time,** small ones first, each in its own pull requests and with the same results before and after: the same shapes, the same faces and edges found again for saved picks, and saved designs that open the same. SolidCraft has 14 `feature-*` crates with about 187,000 lines including tests, so this will take a long time, and some may turn out to be fine where they are.
- **General parts of the timeline,** those that would work for any CAD application, can move to scx too. SolidCraft keeps what its features mean, the design file and how the timeline looks.

## How it will be checked
- **Today:** unchanged.
- **With scx:** `cargo xtask layers` learns rule 2, the file bindings included, with a list of agreed exceptions and their reasons. Whether a new `kernel-api` method takes, gives or reads a body is for review. scx's own check keeps its base crates free of kernel crates, and its features apart from each other.
- **Rule 1** is mostly for review.

When the rules start, CONTRIBUTING.md, AGENTS.md and the `solidcraft-layers` skill change with them. Until then, those three are right where they differ from this page.
