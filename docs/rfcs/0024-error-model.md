# RFC 0024: solidcore's error model: typed causes, stable kinds, a remedy, one public ops error

| | |
|---|---|
| Status | Draft, adopted in principle (§14) |
| Started | 2026-11-26 |
| Apps | solidcore (kernel, ops, goldens), SolidCraft (`kernel-api`, `crates/kernel`, `crates/doc`, `crates/smlib`), and any kernel that tracks solidcore |
| Discussion | [#22563](https://github.com/tangency-labs/solidcraft/issues/22563), where this was first written |
| Related | #13790 (descriptive errors), #21871 and #21890 (typed-error follow-ups), #21883, #21874 and #21566 (open, the kernel and goldens steps), #21825 (merged) |

Read against `tangency-labs/solidcraft` `origin/main` at `6f9ac7444f` (2026-11-26), the gist
"solidcore typed errors: where the work stands" (2026-11-25, cited below as "Brett §n"), pull requests
#21883 (head `d3d9f2b1`), #21874 (`e316f288`), #21566 (`f58d19ae`), #21825 (merged), and issues
#13790, #21871, #21890, #21908, #21987.

All evidence is from upstream solidcore at that commit: paths are relative to the repository root
(`solidcore/crates/...` for the kernel, ops and goldens; `crates/...` for the consumer). Counts of
"library" lines take each `.rs` file up to its `mod tests`, and leave out test files.

Evidence marks: **RAN** (a command was run and its output read), **READ** (the code or text was read),
**INFERRED** (follows from what was read, not checked by running). Section 13 lists what could not be
verified.

Two parts of the design have no counterpart upstream and are sketched as new: the remedy (§5.4) and
the single ops error struct (§6.1). They come from a downstream consumer's needs and are described on
their merits, against upstream's types.

## 1. Summary

Every failure is a typed cause. The kind is a function of the cause. The response class is a function
of the kind. The remedy is a function of the kind, the cause and the size the check computed. Nothing
is stored twice, so nothing can disagree.

The inherited status numbers go: from the kernel's decisions, from the goldens, from the public ops
error and from the failure record, in that order (Brett §7).

The public ops error becomes one struct: the stable failure code, and the typed cause that holds
today's variants. `Error::Status(i32)` is deleted. The remedy, the site and the response class are read
from that one value. A consumer that reads only this type builds against any kernel that implements it.

Three points differ from the gist's suggested path:

1. No new `Defect` kind at 96. Kind 127 already is the cross-area defect kind (§8.1).
2. The failure code moves inside the ops error. Today it travels in a thread-local and is matched back
   to its error by variant name and by message text (§6.3).
3. The "typed no-answer predicate" of Brett §7 step 5 changes behaviour if it is defined on kinds. It
   is defined on the representation first, then changed in its own step (§7.3).

## 2. Goals

1. **No status numbers** (the programme's goal, Brett §1). No `SolidError::Upstream`, no
   `Failure.status`, no `sm_status()`, no `Error::Status(i32)`, no "(status N)" in a message, no status
   in a golden row.
2. **Kind from cause** (#21883). `ErrorKind` is a judgement on the cause, written per cause.
3. **Goldens record kinds** (#21874), re-recorded once, with a mechanical proof.
4. **A failure a caller can act on.** Each error gives its class (the kind), its cause, its site and a
   remedy from a closed list with the value filled where the kernel computed one. #13790 asked for
   this in its first paragraph: "what failed, where, on which entity, and what to do about it".
5. **One public ops error shape**, adopted by every kernel that tracks solidcore, so a consumer
   builds unchanged against either. The remedy is data in that shape.
6. **Stable kind codes that cannot collide** between upstream and a downstream kernel.

## 3. Non-goals

- Splitting the general kinds (Brett §5.1 is taken, §9.1).
- Classing every uncertain cause before the re-record (§8.3).
- Rewording messages beyond removing the status number.
- Fixing inherited behaviour that looks wrong. Each such fix is its own change (Brett §5.6, taken).
- Rebuilding the curve-classification target-bound proof inside this programme (§8.6).
- Moving the consumer's remaining operation families onto ops. That work is a dependency of goal 5 and
  has its own track (§7.4).

## 4. What the code has today

| Fact | Where | Mark |
|---|---|---|
| The kernel's `Failure` record carries `operation`, `reason` (the cause), `site`, `fit`, `cause` (the chain), and privately `entity`, `status`, `origin`. | `solidcore/crates/solidcore/src/error.rs:925` | READ |
| `Failure::kind()` is `reason.kind_given(self.status)`. For `Reason::Failed` and nine blend phrase causes the kind is `ErrorKind::of_status(...)`. | `error.rs:1005`, `1205`; `error/blend.rs` `class()` | READ; 9 arms RAN |
| `ErrorKind` has 54 kinds: 1–9, 90–95, 100–133, 200–204. | `error.rs:1388` | RAN |
| `is_defect`, `is_refusal` are `matches!` lists. A kind in neither list answers false to both. | `error.rs:1556`, `1571` | READ |
| Five kinds answer `is_defect`: 90, 115, 125, 126, 127. | `error.rs:1556` | READ |
| `Fit.size` is "`> 0`, or `0` when no size builds". The doc of `Fit` says it is the largest, "or, for a setback, the least". | `error.rs:850–856` | READ |
| The public ops `Error` is an enum of 63 variants. It has no `#[non_exhaustive]`. | `solidcore/crates/solidcore-ops/src/error.rs:14` | RAN |
| Three ops variants each carry a copy of (kernel class, defect flag, text): `Invariant`, `BlendFailed`, `OffsetRefusal::Phrase`. | same file | READ |
| The failure code reaches the application through thread-locals `NOTED` and `CODE`. "The last note wins"; a call that tries and gives up puts its note back with `note_back`. | `solidcore-ops/src/session.rs:250–312` | READ |
| The application matches the code to its error by text: `code_in(error: &str)`. A failure on a pool thread "has none". | `crates/kernel/src/failure.rs` | READ |
| Seven non-test consumer files name `SolidError`. | `crates/smlib/src`, `crates/kernel/src` | RAN |
| 15 kernel-rig case files name a status in their expected error text. | `solidcore/crates/solidcore/tests/kernel_cases` | RAN |

The gist says the ops `Error` has "about 45 variants" (Brett §2). `Error::name()` has 63 arms. **RAN**

**How much of the number is left (RAN, library code only).**

| Reader | Lines | Files |
|---|---|---|
| kernel: `upstream_status(` | 94 (61 outside the error module) | 39 |
| kernel: `sm_status()` | 24 (16 outside the error module) | 10 |
| kernel: `.with_status(` (a site records its status) | 287 | 145 |
| kernel: builds `SolidError::Upstream {` | 12 (11 in the error module's own helpers) | 5 |
| kernel: `SolidError::sm_err(` | 7 (4 outside the error module) | 4 |
| kernel: compares a kind (`.kind() ==`, `matches!(.. .kind() ..)`) | 130 | 86 |
| kernel: `.is_defect()` outside the error module | 15 | 5 |
| ops: `Error::Status(` | 19 (13 outside `error.rs`) | 5 |
| goldens runners: `upstream_status(` | 342 | 182 |
| goldens runners: `sm_status()` | 18 | 17 |

The gist counts about 32 kernel sites that branch on `upstream_status()` and about 355 places that
compare it (Brett §4.1). The 355 matches the runners' 342 library lines (354 with tests). The 61
kernel lines outside the error module are lines, and several belong to one branch.

**What the design adds.** Upstream's `Failure` already holds the class (`kind()`), the cause
(`reason`), the site and the size (`fit`). It has no remedy: no type named `Remedy` exists in
`solidcore/crates`. **RAN** This RFC adds the remedy as a value derived from those four (§5.4), and
gives the ops error the same four readings for every area (§6).

## 5. The model

```
Cause  ──kind()──▶  Kind  ──response()──▶  Response
  │                  │
  └──────┬───────────┘
         ▼
   remedy(kind, cause, fit)  ──▶  Option<Remedy>
```

### 5.1 Cause

The cause is the per-area enum variant a site builds (`BlendFailure::RailEndMissesSideEdge { .. }`).
About 1,770 exist in 74 enums (Brett §2; not recounted). Nothing changes here except what #21566
deletes: the phrase causes, `StageFailed`, `Reason::Failed`.

The path `solidcore::error::blend::BlendFailure` keeps upstream's meaning: the enum of blend causes
(158 variants: the arms of `class()`, **RAN**). A refusal record with class, cause, site and remedy is `Failure` plus
`Failure::remedy()`; it needs no type of its own.

### 5.2 Kind

`ErrorKind` as today: `#[repr(u16)]`, `#[non_exhaustive]`, a code and a `snake_case` name, both stable
once released. `kind()` takes no status argument once #21883 lands:

```rust
impl Failure {
    /// The failure's stable kind: a function of the cause alone.
    pub fn kind(&self) -> ErrorKind { self.reason.kind() }
}
```

**When a new kind is justified.** A cause gets a kind of its own only when its response class or its
remedy rule differs from every existing kind's. This is the test Brett §5.1 asks for ("a consumer
that ... must separate conditions the operation name cannot separate"), stated so a reviewer can
apply it.

### 5.3 Response

One total function replaces the three boolean lists.

```rust
/// How a caller reacts to a failure of this kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Response {
    /// The kernel is at fault. Report it with the input.
    Defect,
    /// The geometry cannot be built as asked. A different input is the way out.
    Refusal,
    /// A refusal whose way out is a different size.
    Sized,
    /// The caller stopped the work: cancelled, or out of the fuel it gave.
    Stopped,
    /// Not classed. The caller shows the message and offers nothing.
    Unclassed,
}

impl ErrorKind {
    /// One arm per kind. No wildcard arm: a new kind does not compile until it is classed.
    pub const fn response(self) -> Response { /* ... */ }

    pub const fn is_defect(self) -> bool { matches!(self.response(), Response::Defect) }
    pub const fn is_refusal(self) -> bool {
        matches!(self.response(), Response::Refusal | Response::Sized)
    }
    pub const fn sized(self) -> bool { matches!(self.response(), Response::Sized) }
}
```

New: upstream has the three predicates and no enum. Why the enum is better than the lists: today a
kind added to `ErrorKind` is "neither" by omission (**READ**, `matches!` lists). Brett §5.2 names
that gap. With an exhaustive match, `Unclassed` is a decision someone wrote. The three predicates
stay and keep their answers; a table test asserts, for every kind, that the new function agrees with
today's lists.

`is_port_failure()` stays as it is. It answers a different question (may a caller skip the entity),
and `PortInvariant` is both a port failure and a defect today. **READ**

`SolidError::is_defect()` keeps its rule: the deepest classed error in the cause chain decides
(`deciding_class`, `error.rs:1983`). **READ**

### 5.4 Remedy

```rust
/// Which way a size must move.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Bound { AtMost, AtLeast }

/// The size that builds, where the check computed one. (Today's `Fit`, with two fields added
/// and the zero sentinel removed.)
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct Fit {
    pub size: f64,              // finite and positive; "no size builds" is `fit: None`
    pub measure: FitMeasure,    // Radius, Scale, Chord, Setback, Wall, Distance, Leg, Sagitta
    pub bound: Bound,           // new
    pub inclusive: bool,        // new: true when a request at `size` itself builds
    pub edge: Option<TargetEdge>,
}

/// What to do about a failure: a closed list, with the value filled where the kernel has it.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub enum Remedy {
    /// Ask a different size. `fit` is `None` when the cause has no size or none is proved.
    Resize { measure: FitMeasure, bound: Bound, fit: Option<Fit> },
    /// Change this part of the input.
    ChangeInput { what: InputChange },
    /// This kernel does not build it. The cause says what.
    Unsupported,
    /// Run again with a larger work budget.
    MoreFuel,
    /// A defect. Report it with the input and the failure code.
    Report,
}

/// The part of the input to change. Closed and typed; grows by variants.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum InputChange {
    /// Blend this edge too: the blend's edge runs on into it tangentially.
    AlsoBlend { edge: TargetEdge },
    /// End the blend on a planar face.
    PlanarEndFace,
    /// Split the face at its crease, or keep the blend on its own face.
    SplitFaceAtCrease,
    /// Give the split end a planar support.
    PlanarSplitEndSupport,
    /// Give the side edge a curve that is regular at the blend's end.
    RegularSideEdge,
    /// An argument or a supplied body is invalid; the cause says which.
    Argument,
}

impl Failure {
    /// Derived, never stored: from the kind, the cause and the fit.
    pub fn remedy(&self) -> Option<Remedy> { /* one arm per kind, no wildcard */ }
}
```

**New.** `Bound`, `Fit.bound`, `Fit.inclusive`, `Remedy`, `InputChange` and `Failure::remedy()` have
no counterpart upstream. `Fit`, `FitMeasure`, `TargetEdge` and `Failure` are upstream's
(`error.rs:803–873`, `925`).

**The remedy is derived.** A remedy could be a field stored beside the kind. Every value it would
hold is a function of data `Failure` already has: the kind's fixed remedy, replaced by the fit where
`ErrorKind::sized()` is true and `Failure.fit` is set. So this RFC computes it, for the reason #21883
computes the kind: a stored field can disagree with what it was computed from.

**What the variants carry.** A remedy carries only what the caller needs to act and cannot read
elsewhere. The stage of a defect is the failure code's operation. The unsupported feature is the
cause: 35 blend causes already class as `Unsupported` (**RAN**), and a parallel `Feature` enum would
repeat them.

**Three things the remedy needs that `Fit` does not say yet.**

| Today | Evidence | In the shared type |
|---|---|---|
| The direction of a fit is in a doc comment: "the largest ... or, for a setback, the least". A round too small also has a least radius. | `error.rs:850`; ops `RoundTooSmall { smallest }` (READ) | `Fit.bound` |
| Some bounds are sizes that build ("the largest size that builds it"); some are open ("one below `largest` fits"); `SetbackTooShort` needs a `builds: bool` to say which. | ops `TooLarge`, `SetbackTooLong`, `SetbackTooShort` docs (READ) | `Fit.inclusive` |
| "No size builds" is `size == 0`. | `error.rs:855` (READ) | `fit: None` |

The second row matters most to an agent: it must know whether it may ask exactly the size named.

`Remedy` is `None` for `Stopped` by cancellation and for `Unclassed` kinds. A caller with no remedy
shows the message. No remedy is invented.

### 5.5 Kind codes: allotment

Rules:

1. **One registry.** A table in the kernel repository lists every code: code, name, response, the
   allotter, the release it first shipped in, and `retired` where it applies. The existing test
   `every_kind_keeps_its_code_and_name` (`error.rs:2597`, **RAN**) is generated from it or checked
   against it.
2. **Never reused, never renumbered, never changed in meaning.** A retired code keeps its row.
3. **Blocks by area**, as today: 0–99 general and the kernel's own, 100–199 blend, 200–299 offset. A
   new area takes the next block of 100.
4. **Two allotters, disjoint ranges.** In each block from 100 up, upstream allots upward from the
   bottom (x00–x89). A downstream kernel allots in x90–x99. Block 0 is upstream's alone. Neither side
   waits for the other, and no code can be allotted twice.
5. **Every shipped code is in the registry.** A downstream allotment is registered upstream by a
   one-line pull request, keeping its number. The shared `ErrorKind` enum then holds every kind either
   kernel emits, so a consumer matches the same enum on both.

Upstream's codes today end at 95, 133 and 204, so x90–x99 is free in every block from 100 up.
**RAN** Rule 4 costs upstream nothing it has allotted. A downstream kernel that needs four blend
kinds of its own takes 196–199 under it.

| Code | Name | Status after this RFC |
|---|---|---|
| 1–9, 90–95, 100–133, 200–204 | as on main | unchanged |
| 127 | `stage_failed` | the defect kind (§8.1) |
| 134 | `setback_too_short` | new, Brett §7 step 2 |
| 196–199 | four blend kinds a downstream kernel emits (a join that leaves its definition, a kept boss that leans, a rail that jumps, a fold search with no answer) | proposed: registered as downstream allotments |
| 96 | — | not allotted (§8.1) |

Nothing reads a kind's range as a number: no comparison of a code against a bound exists in ops or in
the consumer. **RAN** The blocks are for people.

## 6. The public ops error

### 6.1 The shape

```rust
// solidcore-ops/src/error.rs

/// Why an operation failed.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Error {
    /// call · kind · operation. Stable data, nothing from the model.
    pub code: FailureCode,
    /// What failed, typed. Today's variants.
    pub cause: Cause,
}

impl Error {
    /// The kernel's kind; `None` when ops decided the failure itself (code.kind == 0).
    pub fn kind(&self) -> Option<ErrorKind>;
    /// The response class: the kind's, or the cause's when ops decided the failure.
    pub fn response(&self) -> Response;
    /// Where the failure is, by record index.
    pub fn site(&self) -> Site;
    /// What to do about it, with entities by record index.
    pub fn remedy(&self) -> Option<Remedy>;
}

#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum Cause {
    // every variant of today's `Error` except `Status`, `BlendFailed` and `Invariant`, unchanged
    // ...
    /// A kernel failure ops gives no finer type. The kind and the operation are in the code.
    Kernel(Box<KernelFailure>),
}

/// A kernel failure carried whole: where, the size, and the kernel's statement of it.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct KernelFailure {
    pub site: Site,
    pub fit: Option<Fit>,
    pub message: String,
}

/// Where a failure is on the caller's body, by record index.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
#[non_exhaustive]
pub struct Site {
    pub edge: Option<usize>,
    pub face: Option<usize>,
    pub vertex: Option<usize>,
    pub at: Option<[f64; 3]>,
}
```

This is the shape of `std::io::Error`: a struct with a stable kind and a typed payload.

`site()`, `remedy()` and `response()` are computed by exhaustive matches over `Cause`. The fields stay
where they are in each variant, so no variant changes and nothing is held twice. A new variant does
not compile until it states its site, its remedy and, for an ops-decided failure, its response.

Why a caller needs the accessors: the size that works is named `size`, `largest`, `least`, `smallest`,
`fit`, `bound`, `worst` or `reached` depending on the variant, and the site is `edge`, `vertex`,
`face`, `corner`, `at` or `point`. **READ** A caller that wants to act today must know all 63 variants.

### 6.2 Every variant, kept or mapped

Kept unchanged as `Cause::<Name>` (60 of upstream's 63):

`Refused`, `Argument`, `Mesh`, `Empty`, `EmptyRefuted`, `NotSolid`, `NotSolidBecause`, `NoRoom`,
`WallsTouch`, `TooLarge`, `BlendNotCertified`, `WallFolds`, `Unsupported`, `CornerUnsupported`,
`TurnRefused`, `CornerRefused`, `RoundsCross`, `TaperEndUnsupported`, `FacesCloseAtBothEnds`,
`RoomRunsOut`, `NoEffect`, `CurveDoesNotCut`, `NotExact`, `ToolStopsShort`, `BlendsNotFollowed`,
`DraftCutsThrough`, `Profile`, `FrameMember`, `Degenerate`, `UnsureRegion`, `DraftCornerRefused`,
`PathUndecided`, `PathGap`, `BoundaryGap`, `NoCrossing`, `NetworkGap`, `PastTolerance`, `TooFar`,
`OffsetPastTolerance`, `RailPastTolerance`, `Exception`, `ContactUndecided`, `Cancelled`, `OutOfFuel`,
`DefinitionNotCertified`, `Reentered`, `NotOneFoot`, `Record`, `Internal`, `Unported`,
`EdgeNotBlendable`, `ContinuesInto`, `RoundTooSmall`, `SeamMismatch`, `EdgeLeftBehind`,
`SetbackTooShort`, `SetbackTooLong`, `ChamferAngleTooLarge`, `OffsetRefused`, `Dome`.

`OffsetRefused` keeps its variant and loses one arm of its payload, below.

Mapped:

| Today | Becomes | Why |
|---|---|---|
| `Status(i32)` from the kernel (`typed()`'s wildcard, `NotConverged`, `NotFound`) | `Cause::Kernel`, the kind in `code.kind` | The number said less than the kind does. |
| `Status(INVALID_INPUT)` built by ops (8 sites in `measure.rs`) | `Cause::Argument` | An argument ops refused. **RAN** for the sites; the mapping is INFERRED from their context. |
| `Status(SM_ERR)` built by ops (`measure.rs` 2 sites, `split.rs` 1) | a named cause each | Decided in the expand step, site by site. |
| `BlendFailed { class, status, phrase }` | `Cause::Kernel` | `class` is `code.kind`; `phrase` is `message`; `status` goes. |
| `Invariant { class, defect, operation, reason }` | `Cause::Kernel` | `class` and `operation` are the code; `defect` is `response()`. |
| `OffsetRefusal::Phrase { class, defect, phrase }` | `Cause::Kernel` | The third copy of the same record. |
| `TooLarge { why: Option<RoomReason> }` | field kept; `RoomReason::of_kind(ErrorKind)` added | Eleven of `RoomReason`'s thirteen variants repeat kinds 101–111 (READ). The words stay; the class is the kind. |

Two cases upstream has no counterpart for:

- **A variant that carries a whole refusal record** (class, cause, site, remedy in one payload). The
  struct makes it unnecessary: the class is `code.kind`, the site `site()`, the remedy `remedy()`,
  the cause the typed variant. No such variant is added.
- **Refusals of operations only one kernel has** (a distance on a record, an outline). Each is a new
  `Cause` variant with a plain payload, added through the same review as any variant. A kernel that
  never builds a variant still declares it, so the enum is one list on both sides.

**Payload types.** Five variants name a type by its kernel module path (`ProfileRefusal`,
`DomeRefusal`, `sweep::member::Refusal`, `LoopCrossing`, `SolidTest`). **RAN** The ops crate re-exports
each at `solidcore_ops::error::*`, and a consumer names only that path. A kernel that lacks the
operation still defines the plain enum.

### 6.3 Where `FailureCode` fits: inside

`FailureCode { call, kind, operation }` keeps its definition and its `Display`. It becomes the first
field of `Error`.

The design page says it is "beside `Error`, not inside it", because "every variant would have to carry
it" (`solidcore/docs/failure-codes-and-reproduction.md` §3.1, **READ**). That reason holds for an enum
and falls away for a struct. What "beside" costs today, all **READ**:

- two thread-locals (`NOTED`, `CODE`) hold the code;
- the code is matched to the error by the variant name it "became";
- "the last note wins", so a call that tries something and gives it up must save and restore the note
  (`note`, `note_back`);
- the application matches the code to its error by text (`code_in(error: &str)`: "an error whose text
  carries that call's error word for word");
- a failure on a pool thread loses its code.

With the code in the error, `status()` writes the field where it writes the thread-local today,
`noted`, `noted_as`, `note`, `note_back`, `take_failure_code` and `code_in` are deleted, and a code
cannot be lost or attached to the wrong error. The session fills `code.call` when the error leaves
`run_with`. An error ops decides itself is built by `From<Cause>` with kind 0 and the variant's name as
the operation, as `FailureCode::of_ops` does now.

The failure hook's `Failure { call, why, code, inputs }` keeps its fields; `code` is read from the
error.

### 6.4 Serialisation

`Error` implements `serde::Serialize` (ops and the kernel already depend on `serde`, **RAN**). One
object, generated from the same fields as the message, so text and data cannot disagree:

```json
{
  "code": { "call": "fillet", "kind": 108, "kind_name": "breaks_through",
            "operation": "blend::fillet_executive::..." },
  "cause": "TooLarge",
  "response": "sized",
  "site": { "edge": 12, "at": [10.0, 0.0, 2.5] },
  "remedy": { "remedy": "resize", "measure": "radius", "bound": "at_most",
              "size": 1.05, "inclusive": true },
  "message": "..."
}
```

Field names are part of the contract and are pinned with it.

### 6.5 Keeping two kernels on one shape

The contract is the public API of `solidcore_ops::error` plus the kinds registry. Each side checks it
two ways: a snapshot of that API compared in CI, and a compile gate that builds the consumer's
kernel-facing crate against the kernel. Adopted since: a shared crate holds these types, which makes the equality structural (§14.2).

## 7. The consumer migration

### 7.1 What reads status internals today

| Site | Reads | Mark |
|---|---|---|
| `crates/doc/src/eval.rs:16320` | `why.contains("(status 1001)")` on a `KernelError::Failed` text, to start a search for the chamfer scale that fits | READ |
| `crates/kernel/src/smlib_sweeps.rs:1056` | `Error::Status(1025)` (the profile reaches across the revolution axis) | READ |
| `crates/kernel/src/offset_backend.rs:175` | `SmError::Status(_)` as "a thinner wall may cure this" | READ |
| `crates/smlib/src/core/blend.rs:46–102` | `SolidError::Upstream { code }`, `sm_status()`, `is_status_answer()`, `replaces_upstream_status()`, eleven per-area failure accessors | READ |
| `crates/smlib/src/core.rs:288` | `is_status_answer()` and `is_not_certified()` as "no answer" | READ |
| `crates/smlib/src/core/ssi.rs:114` | `sm_status()` passed on as `Error::Status` | READ |
| `crates/smlib/src/core/{blend,offset,split,sweep,measure}.rs` | the consumer building `Error::Status` for refusals of its own (a pick that chose nothing is `-1101`, though `Error::NoMatch { point }` exists) | READ |
| `solidcore-ops/src/offset.rs:777`, `blend.rs:1827` | ops itself matching `Error::Status(_)` as "a generic kernel failure" | RAN |

The first three are the "three product sites" of Brett §4.1. The last row is inside ops and is not in
the gist's count.

### 7.2 Expand (additive; nothing breaks)

1. The kernel gains `Response`, `ErrorKind::response()`, `Fit.bound`, `Fit.inclusive`,
   `Failure::remedy()` (§5). Messages and goldens do not move.
2. Ops gains typed causes for what the three product sites read:
   - a cause for a profile across its axis, from the kernel's `PrimitiveFailure::AxisInsideFace`;
   - `Error::is_generic_kernel_failure()`, true exactly where the variant is `Status(_)` today;
   - `Error::is_no_answer()` (§7.3).
3. Ops takes over the kernel-to-error mapping that `crates/smlib/src/core/blend.rs::status` does with
   `SolidError` in hand. Ops already owns that job (`solidcore-ops/src/error.rs::status`, `typed`).
4. `Error::Status` stays and is marked deprecated.

### 7.3 Migrate (consumer sites, one small change each)

Order from Brett §7 step 5, taken: the string-matching site first.

1. `eval.rs:16320` matches the typed error. The typed path is plumbed through `KernelError` before
   any wording changes, as Brett §5.4 requires.
2. `smlib_sweeps.rs:1056` matches the axis cause.
3. `offset_backend.rs:175` uses `is_generic_kernel_failure()`.
4. `smlib::core::blend::status`, `stands_for_status` and `boolean_status` call ops. The consumer
   stops naming `SolidError::Upstream`, `sm_status` and `is_status_answer`.
5. The consumer's own refusals use its own variants (`NoMatch`, `Ambiguous`, `Rejected`).

**The no-answer predicate is defined on the representation first.** Brett §7 step 5 lists "one typed
'no answer' predicate" among behaviour-preserving steps. `is_status_answer()` is
`sm_status().is_some()` minus port failures and cancellations, and `sm_status()` is `Some` by
*variant*: `Failed`, `Upstream`, `FilletRefused`, `BlendRefused`, `RoundRefused` (`error.rs:1796`,
**READ**). An invalid input built as `SolidError::InvalidInput` has no status and so is never a status
answer. The same condition built as a `Failure` whose cause classes `InvalidInput` has one and is. A
predicate written on kinds cannot reproduce that. So:

- step A (representation): `is_no_answer()` is written on the variants, with a test that it equals
  `is_status_answer() && !is_not_certified()` on one constructed error per variant and per area;
- step B (behaviour, its own change, after the status is gone): redefine it on `Response` if the
  maintainers want one rule, with the cases that change listed.

### 7.4 Contract (the one public API break)

One release of `solidcore-ops`, after no reader of the number is left:

- `Error` becomes the struct of §6.1; today's enum is renamed `Cause`; both are `#[non_exhaustive]`;
- `Error::Status`, `BlendFailed`, `Invariant`, `OffsetRefusal::Phrase`, `INVALID_INPUT` are deleted;
- the "(status N)" wording goes, from ops and from the consumer's `Display`;
- the thread-local code and `code_in` are deleted (§6.3);
- the consumer's `Error::Status` variant is deleted.

The rename is mechanical: about 1,930 references to `Error::<Variant>` inside ops and 103 in non-test
consumer code. **RAN** It is one scripted commit, reviewed by its script, merged quickly. Section 6
of the gist explains what a long-lived mechanical branch costs.

Then Brett §7 step 6: `Failure.status`, `sm_status()`, `is_status_answer()` and the `SM_*` constants
leave the kernel.

**After the contract.** The consumer's own error enum repeats about fifteen ops variants field for
field (`TooLarge`, `SetbackTooShort`, `WallFolds`, `TurnRefused`, ...) and wraps the rest in
`Refused(solidcore_ops::Error)`. **READ** That enum and the seven files that name `SolidError` are the
adapter layer. They go as the consumer's remaining operation families move onto ops, the direction
`crates/smlib/src/core/blend.rs`'s header already states. Goal 1 does not wait for this. Goal 5 does.

## 8. The six decisions of Brett §8

### 8.1 One `Defect` kind or several, its code and name

**Decision: no new kind. Kind 127 is the defect kind.** Its code and its name string `stage_failed`
stay. Renaming the Rust identifier to `Defect` is optional and source-only.

Brett §7 step 2 proposes "one `Defect` kind (code 96), kept apart from `StageFailed`". The reasoning
for one kind is taken: nothing branches on a defect's sub-kind (Brett §5.2), and the response class
is what callers read. The code says the kind already exists:

- the module doc: every failure ends as a named cause, a refusal, "or the area's `Defect { why }`: a
  failure reviewed at its site as the kernel's fault, of class `ErrorKind::StageFailed` (127)"
  (`error.rs:72–75`, READ);
- seven blend causes class to 127 on main, among them `Defect { .. }` and five named causes
  (`CrossingNotFinite`, `RibStationNotSolved`, ...) (RAN);
- #21566 deletes every area's unreviewed `StageFailed` cause (READ, its description), so after it
  127 holds reviewed defects only, and there is nothing left to keep 96 apart from;
- the kind is the bucket of a ticket signature (`docs/rfcs/0016-failure-signatures.md`, READ). Moving
  reviewed defects from 127 to 96 splits every open defect signature in two.

Four more kinds already answer `is_defect` (90, 115, 125, 126). They keep their codes for the same
reason. `response()` makes them one class.

Alternative: allot 96 and move the reviewed defects to it. It gives a tidier number in the general
block. Cost if this decision is wrong: a general-purpose kind keeps a number inside the blend block
and the name `stage_failed`. No reader depends on the block (§5.5, RAN), so the cost is a line in the
registry. Cost if the alternative is wrong: re-bucketed tickets, and a second defect kind whose
difference from the first nobody reads.

`SetbackTooShort` at 134 (Brett §7 step 2) is taken, as `Sized` with `Bound::AtLeast`.

### 8.2 Is an argument check inside the kernel "input" or a defect; the re-raise rule

**Decision: Brett's lean is taken.** The check reports `InvalidInput`. A kernel caller that built the
bad argument re-raises it as a defect at its own site, keeping the check's error as the cause.

Reasoning. Fault belongs to whoever built the argument, and only that frame knows. The chain rule
already gives the right answer: `deciding_class` takes the deepest *classed* error, `InvalidInput` is
unclassed, so the outer defect decides (`error.rs:1983`, READ). The curve-classification branch Brett
§5.2 cites already passes `InvalidInput`, `PortInvariant` and defects up together
(`intersect/curve_class/p6.rs:285–292`, READ), so the kernel already treats a callee's invalid input
as "no statement about the geometry".

Improvement: one helper, beside `failed_after`, so the rule is written once and can be counted.

```rust
impl SolidError {
    /// A callee refused an argument this routine built: the kernel's fault here.
    /// Any other error passes through unchanged.
    pub(crate) fn own_argument(self, operation: &'static str, why: &'static str) -> Self;
}
```

A site is converted only after its callers are read. Until then it stays `InvalidInput`.

Alternative: split each routine into a public function that validates and an inner one that takes
validated arguments (Brett §5.6). It removes the question by construction and is the better end state
for a routine with many kernel callers. It is a restructuring per routine and is done where a routine
is touched anyway.

Cost if wrong: a re-raise at a site an application can reach turns a user's bad input into "report a
bug". The reverse error tells a user to fix an input they did not write. The second is worse, and
reading the callers before converting guards against the first.

### 8.3 Class the 35 uncertain causes now, or leave them

**Decision: leave them in their general kinds. The re-record does not wait for them.** Move only
causes whose fault is clear from their callers (Brett §7 step 2, taken).

Reasoning. A kind is behaviour. In the kernel's library code 15 lines in 5 files read `.is_defect()`
outside the error module, and 130 lines in 86 files compare a kind. **RAN** (Brett §5.2 counts eight
defect branches; several lines belong to one branch.) A class moved later is a behaviour change. It
moves its golden rows once, for its own reason, with its own justification. The rule "goldens move once"
governs the representation change. Classing 35 causes by sampling to save a later bless would put
guessed behaviour into the one step that must carry none.

Fit caps and certificate budgets stay unclassed (Brett §7 step 2, taken). Their remedy is `MoreFuel`
or a `Resize` of the tolerance asked, so an application has an action without the word "defect"
(§5.4). That answers the test Brett §5.2 cites, where valid input reaches a fit cap at 1e-9.

Alternative: class all 35 before the re-record. Cost if this decision is wrong: each cause classed
later re-blesses the rows that record it. The number of such rows is not established (§13). Cost if
the alternative is wrong: a cause mis-classed as a defect turns a split into a failure in curve
classification (Brett §5.2), found after the bless.

### 8.4 The unused drop record, the unset sentinel, and the kind of a "drop failed" built from one

**Decision: a status used as data becomes a named enum of its own, recorded by name. It takes no kind
code.**

```rust
/// What a curve drop left on its edge use.
#[non_exhaustive]
pub enum DropOutcome {
    /// The drop succeeded.
    Dropped,
    /// No drop has written this record (the original's uninitialised member).
    Unset,
    /// The drop gave up, and why.
    Stopped(DropStop),
}

#[non_exhaustive]
pub enum DropStop {
    DegenerateSurface, OutsideDomain, NoDegenerateParameter, NotWithinTolerance,
    /// A step of the drop failed with this kind.
    Step(ErrorKind),
}
```

New: upstream has the record `DropCurveFail` with `fail_status: i32`, `SM_SUCCESS` on success
(`intersect/surface_drop_lib/p1.rs:1263`, `p3.rs:1375`), and `TopologyFailure::DropFailed { status }`
built from it when it is not `SM_SUCCESS` (`topology/edgeuse/p3.rs:3331–3338`). **READ**

- `TopologyFailure::DropFailed { status }` becomes `DropFailed { stop: DropStop }`, and its kind is a
  function of the stop. #21883's description lists it as the one cause left status-derived, for want
  of this type. **READ**
- An error built from `Unset` keeps the kind it has today, `Failed` (6): `of_status` sends every
  unlisted number there (`error.rs:1697`, READ; that the sentinel takes this path is INFERRED). The
  re-record therefore carries no behaviour change.
- A later change, on its own, classes "an error built from a record no drop wrote" as a defect.
  Reading an unset record is the kernel's fault. Brett §5.6 gives the order.
- The two callers Brett §5.3 says test for exactly "failed" match `DropOutcome::Unset` by name. The
  branch that exists today stays visible.
- A golden row records these as text names (`"dropped"`, `"unset"`, `"stopped:outside_domain"`).

Alternative: fold the sentinel into "failed". Brett §5.3 shows that changes behaviour. Cost if this
decision is wrong: one enum more than needed.

### 8.5 The shape of the ops public error, and when to take the break

**Decision: the struct of §6.1, taken as one break, in the contract step (§7.4): after the consumer
has migrated and before the number leaves the kernel.**

Alternative A: keep the flat enum, delete `Status`, add `#[non_exhaustive]` and the accessors. It is
the smaller diff. It leaves the failure code in thread-locals and matched by name and text (§6.3),
and it leaves the class of a typed refusal outside the value. Alternative B: the break first, then
the migration. It breaks the consumer while it still reads the number.

Cost if the struct is wrong: one mechanical rename of about 2,000 references that conflicts with a
fast main. Cost if alternative A is wrong: a second public break later to move the code inside.

### 8.6 The curve-classification target-bound certificate

**Decision: do not rebuild it as it was. Record it as an open issue beside #21987. It is outside this
programme.**

The removed test had two halves (READ, #21825's description). One compared 15 rows with old main: a
proof of the past, rightly retired under the rule of Brett §4.3. The other proved that each answer the
target bound dropped was farther than the target: a proof of function, by the same rule. The solver's
own certificates of that property remain (`target_bounded_solves_are_certified_empty` in
`surface_surface_p4.rs` and `surface_surface_point_solve_p3.rs`, RAN). What is lost is the proof
through curve classification's 15 rows. Their golden lines still pin them against change.

The reason given for not replacing it holds: a recorded snapshot of internal solve inputs goes stale
silently, and a test-only seam is what #21825 removed. A sound replacement makes the property part of
the solve's result: the bounded solve returns, with its answers, the certified lower bound of what it
dropped, and its caller checks it. That is a kernel change with its own derivation.

Cost if wrong: a caller in curve classification passes a wrong target and drops a true answer. The 15
golden rows would move, so the change is seen; its correctness is unproved either way.

## 9. The questions of Brett §5

**5.1 How fine should `ErrorKind` be?** Brett's answer is taken: do not split the general kinds; fix
causes in the wrong kind. The rule of §5.2 makes it checkable. The remedy removes the pressure to
split: a caller acts on `response()` and `remedy()`. The operation name is a weak second level for
acting, since it "follows the kernel's module paths, so a refactor can move it" (READ, `FailureCode`).

**5.2 How does the kind say "the kernel's fault"?** `response() == Defect`, a total function (§5.3).
One defect class, the five existing defect kinds, no new one (§8.1). The argument-check rule in §8.2.
The uncertain causes in §8.3.

**5.3 What do the goldens record?** The kind (Brett's answer, taken). Details in §10.

**5.4 What does the ops error look like without numbers?** §6. The typed path is plumbed before any
wording changes (Brett's order, taken). The rig's expected texts move in the same step (§10.4).

**5.5 Which checks are proofs of the past?** Brett's rule is taken: a proof against old code is
needed when the change is first committed; a proof of function is kept. One test helps apply it: a
check is a proof of the past when its assertion cannot be stated without an input the current tree
does not produce (recorded main data, a replay seam, a feature flag). Where part of the assertion can
be stated on the current tree, that part is a proof of function and is kept. §8.6 is one such case.

**5.6 Inherited behaviour that looks wrong.** Taken as written: recorded as it behaves today under a
visible name, fixed in its own change. §8.4 applies it. One more for the list: `eval.rs:16320`
searches for the chamfer scale that fits by building again, where
`solidcore/docs/generic-blend.md` §3.5 says "the application shows the refusal and offers that size;
it does not search by retrying builds" (READ). The fix is a kernel refusal with its fit (#18545), in
its own change.

## 10. The goldens

### 10.1 What a row records

Brett §5.3's settled points are all taken:

| Slot | Records |
|---|---|
| `error` text, kernel failure | `kind_<code>` |
| `error` text, harness outcome | the harness's own text; the type keeps the two apart |
| success | no `error`; no "kind 0" |
| numeric status slot | the kind code; `0` for no error |
| runner-only state | one shared enum with named values |
| a refusal's size | a value with a tolerance |
| a status used as data | its named enum value (§8.4) |

What the committed rows hold today, measured on `solidcore/crates/goldens/expected` (**RAN**):

| Measure | Count |
|---|---|
| files, rows | 284 files, 591,833 rows |
| rows with a non-null `error` | 3,356 in 43 files, in 39 text shapes |
| of those, `nlib_<n>` | 1,312 |
| of those, `status_<n>` or `status=<n>` | 1,169 |
| of those, a kernel message that names a status | 34 |
| files with a key in `ints` or `values` that names "status" | 142 (312,606 rows, 404,938 values) |
| of those values: 0, 1 or 2 | 288,075 |
| of those values: 1000 (success) | 63,470 |
| of those values: a failing status 1001–1100 | 28,505 in 28,165 rows, 95 files |
| of those values: negative (runner states) | 4,516 in 10 files |
| of those values: anything else (counts, mixed tuples) | 17,093 |

The failing statuses are 1001 (18,476), 1007 (5,975), 1021 (2,818), 1006 (908), 1020 (308), 1027 (11),
1022 (8) and 1025 (1).

Three consequences:

- **No converter can work from the key or the value.** Under keys that name "status", 71% of the
  values are 0, 1 or 2, and 7% are failing statuses. Only the recorder knows which slot holds a kernel
  failure. The proof of §10.2 therefore traces slots at the recorder.
- **The gist's estimate of 58,000 numeric slots (Brett §4.1) is not reproduced.** Failing statuses are
  28,505 values; with the successes they are 91,975. The trace of §10.2 gives the number that counts.
- **`nlib_<n>` is a second inherited number.** 1,312 rows record the NLib error number
  (`Output::err(format!("nlib_{}", nlib_number(e)...))` in the `nlib_*` units, **READ**). The gist does
  not mention them. They are in scope by goal 1: the row records `kind_<code>`. Finding 20 of #21890
  gives the NLib causes kinds by their routine's contract in step 2c, before the re-record. Causes
  that then share a kind are no longer told apart in a row, which is the level Brett §5.3 chose.

Two additions to what a row records:

- **The size is recorded as the fit.** `size`, `measure`, `bound`, `inclusive`. The measure and the
  direction are settled before the re-record, because they are in the row.
- **The remedy is not recorded.** It is a function of the kind and the fit, which are. A table test
  pins the function. Recording it would add a field that moves whenever a remedy rule is refined.

### 10.2 The re-record is proved by comparing two runs

Committed goldens are compared with a relative tolerance of 1e-9 (`solidcore/AGENTS.md:141`,
`solidcore/crates/goldens/README.md:67`, **RAN**). A file blessed on one platform can differ from a
fresh run on another within that tolerance (**INFERRED**). A byte comparison with committed files can
then report platform drift as a move, and a tolerant one can hide a real move. The proof therefore
never reads `expected/`. It compares what main produces with what the branch produces, on one machine.

1. Build the goldens runner at the merge base **M** and at the branch **B**: same machine, same
   toolchain, same profile.
2. Run both over all units. Write raw rows to two directories, `out-M` and `out-B`.
3. Run B with a trace. For every slot it writes in the new form, the trace has one line:
   `(unit, case, key, index, old, new, rule)`. `old` is what M's recorder writes for that slot; B can
   still compute it, because `sm_status()` exists until Brett §7 step 6.
4. **Check 1, same rows.** `out-M` and `out-B` hold the same units, cases and keys in the same order.
5. **Check 2, inverse substitution.** Put every traced `old` back into `out-B`. The result is `out-M`,
   byte for byte. This proves three things at once: nothing changed outside the traced slots, the
   kernel behaves the same on every golden case, and the trace's `old` values are M's real values.
6. **Check 3, each change follows its rule.**

   | Rule | old → new | Checked |
   |---|---|---|
   | R1 | a status number → a kind code | `new` is `kind().code()` of the error the slot was recorded from |
   | R2 | `status_<n>`, `status=<n>` or a kernel message in `error` → `kind_<code>` | as R1; every other `error` text is a harness outcome and is not traced |
   | R3 | a negative runner state → a named value | the pair is in the fixed table of runner states |
   | R4 | a size in text → a fit | `size` prints to the digits the text held |
   | R5 | a status used as data → a named value | the pair is in the fixed table of §8.4 |
   | R6 | `nlib_<n>` → `kind_<code>` | as R1 |
   | R7 | 1000 in a status slot → `0` | the slot was recorded from an `Ok` |

7. **Check 4, the count.** The number of lines per rule, per unit, goes in the pull request, beside
   the table of §10.1. A slot under a status-named key that no rule touched is listed with its reason
   (a boolean, a count).
8. Bless from `out-B`. The trace option is removed with `sm_status()`; it cannot outlive it.

This is the proof Brett §7 step 3 describes ("every changed entry ties to a logged helper call"),
with two requirements added: both sides are fresh runs on one platform, and the check is an inverse
substitution, so the recorder needs no legacy mode that writes the old form.

### 10.3 What must be final before the re-record

Anything a row records: the kind of every cause that is going to be moved now (§8.3), code 134, the
decision on 96 (§8.1), the named values of §8.4, and the fit's fields (§5.4).

### 10.4 The kernel rig

Rig cases record the error as text, and 15 case files hold a status in it. **RAN** The wording
change of the contract step moves them. In that step each case's expectation becomes the failure code
and the cause name, with the same two-run proof. They move once.

## 11. Sequencing

Brett's principle is taken: each step changes behaviour or representation, never both, and a recorded
row moves once. Three of his steps mix the two and are split.

| # | Brett §7 | Step | Kind of change | Recorded rows | Proof |
|---|---|---|---|---|---|
| 1 | 1 | #21825 | — | — | done |
| 2a | 2 | Kind from cause; no kind moves (#21883 part 1) | representation | none | per-area test: every cause keeps its kind |
| 2b | — | Kinds registry, allotment rule, 196–199 registered, 134 allotted; `Response`; `Fit.bound`, `Fit.inclusive`, `fit: None` for the zero sentinel; `Failure::remedy()` | representation, additive | none | table tests: `response()` equals today's three lists; one remedy per kind |
| 2c | 2 | Class corrections with clear fault; `own_argument` re-raises; `SetbackTooShort` to 134 (#21883 part 2) | behaviour | none: rows still record the status, and the statuses do not move | one commit per cause, each checked against every `is_defect` branch |
| 2d | 2 | The status-branch sites become matches on the cause | representation | none | goldens unchanged |
| 3a | 3 | `DropOutcome`, the runner-state enum, the kernel/harness split in the type | representation | none | goldens unchanged |
| 3b | 3 | Goldens record kinds and fits (#21874); one bless | representation | all failure rows, once | §10.2 |
| 4 | 4 | Delete the old forms (#21566) | representation | none | goldens unchanged |
| 5a | 5 | Ops and consumer: expand (§7.2) | additive | none | — |
| 5b | 5 | Consumer sites migrate, string match first; `is_no_answer()` on the representation (§7.3) | representation | none | equality test of the predicate |
| 5c | 5 | Contract: `Error` struct, `Cause`, `#[non_exhaustive]`, `Status` gone, wording, code in-band (§7.4) | representation; one public break | rig error texts, once | §10.4 |
| 6 | 6 | `Failure.status`, `sm_status()`, the trace option leave the kernel | representation | none | goldens unchanged |
| 7 | 7 | #21890: split mixed causes; class the uncertain ones; `Unset` as a defect; `is_no_answer()` on `Response` | behaviour, one cause per change | the rows each one moves, justified | per change |

Why this order holds the two rules:

- 2c before 3b: a class corrected while rows still record the status moves no row. #21883 states its
  corrections leave statuses unchanged. **READ** Brett §5.2 measures the opposite order at 813 entries
  moved twice.
- 2b before 3b: the fit's fields are in the row.
- 5c after 5b: no reader of the number is left when the variant is deleted.
- 5c is the only step that breaks the public ops API, and the only one after 3b that moves a recorded
  expectation.

#21883 is 1,115 added lines in 29 files and holds 2a and 2c together. **RAN** Splitting it lets 2a
merge on its proof alone, while 2c waits for the classing decisions.

Brett's fallback (keep `sm_status()` as a goldens-only concept) is not planned for. The trace of §10.2
needs `sm_status()` only until step 6.

**A kernel that tracks solidcore** follows the same steps on its own tree. It can adopt the ops
shape of 5c at any point of its own conversion: a failure it has not typed yet is `Cause::Kernel` with
kind `Failed` (6). Upstream waits for nothing downstream. The registry (2b) is the one item both
sides need early.

## 12. Open questions for the maintainers

1. **The registry's home and format.** A table in `failure-codes-and-reproduction.md`, or a data file
   the kind test reads.
2. **The downstream range.** x90–x99 of each block is ten codes per area. Enough, or a wider band.
3. ~~A shared types crate~~ Adopted (§14.2).
4. **`Remedy` for tolerances.** `PastTolerance`, `OffsetPastTolerance` and `RailPastTolerance` each
   name a bound. `Resize` with a `Tolerance` measure fits them; whether an application should be told
   to ask a looser tolerance is a product decision.
5. **`Unsupported`, `Unported`, `CornerUnsupported`** carry free text today. Whether the remedy needs
   a typed feature, or the cause is enough (this RFC says the cause is enough).
6. **The identifier of kind 127.** Keep `StageFailed`, or rename the Rust variant to `Defect` with the
   name string unchanged (#17925).
7. **`Response::Unclassed` for an application.** Show the message only, or treat as a defect after N
   reports. This RFC says show the message only.
8. **The rig's expectation format** once it stops recording text (§10.4).
9. **Who owns step 5c.** It needs one author on both sides of the ops boundary and a fast merge.
   Step 5b.1 is taken on the SolidCraft side (§14.3).

## 13. What was not verified

- The fork branches of #21883, #21874 and #21566 were read through their descriptions and one grep of
  #21883's diff. `failed_routine_status` and the draft's defect kinds were not read in code.
- The unset sentinel (99999999) and the two callers that test for exactly "failed" (Brett §4.5, §5.3)
  were not found by a search of main. #21907 may already have typed them.
- Re-measured and matched: 592,000 rows (591,833), 3,400 text rows (3,356), 355 comparisons (342
  library lines in the runners). Re-measured and not matched: 58,000 numeric slots (§10.1). Not
  re-measured: 4,366 sites, 1,770 causes in 74 enums, 813 entries, 76 and 35 causes, 32 status-branch
  sites.
- The counts of §4 and §10.1 are line and value counts by pattern (`measure.py`, `measure_goldens.py`,
  kept with #22563). A line is not a site, and a key that names "status" is not always an `SmStatus`.
- How #21874 computes "legacy rows byte-identical to main": from a fresh run of main or from the
  committed files.
- The number of golden rows the 35 uncertain causes record.
- The per-variant remedy of §6.1 is specified as a rule (an exhaustive match). The value for each of
  the 63 variants was read from its doc comment and is to be confirmed by each variant's owner in the
  expand step.
- #17925, #19857 and #19799 were not read.
- No design from outside upstream is cited as evidence. The remedy and the ops struct are proposals;
  nothing upstream implements them.
- Nothing in this RFC was built or run beyond `git show`, `git grep` and `gh` reads.

## 14. Adopted since the first draft

Recorded from the discussion on #22563 (2026-11-27).

### 14.1 The model

The model is adopted as written: one public ops error with the stable failure code and the typed cause,
`Status(i32)` deleted, and the remedy computed from kind, cause and size. The work goes in the order of
§11. Shipped refusal wording stays unchanged unless the cause really changes.

### 14.2 A shared plain-data crate

The plain-data types live in one small crate that both `solidcore-ops` and SolidCraft's `kernel-api`
depend on: `FailureCode`, `ErrorKind` (generated from the registry of §5.5), `Response`, `Site`,
`Fit`, `FitMeasure`, `Bound`, `Remedy` and `InputChange`. `kernel-api` stays kernel-neutral (it does
not depend on `solidcore-ops`), as it already depends on `solidcore-record` for the shared body format.
One registry and one definition of each type; §6.5's equality between two kernels becomes structural.
It is created in step 2b, since 2b is where the types come from. (The fallback, an opaque failure in
`BackendError` built only by the adapter, is not taken: other kernels would restate the types.)

### 14.3 The SolidCraft side

- **Nothing in `kernel-api` lands before 2b.**
- **5b.1 is taken on the SolidCraft side.** `KernelError` carries the wrapper's error whole, next to the
  call it failed in, with a byte-identical `Display`; `eval.rs`'s `"(status 1001)"` match becomes a
  typed match. Representation only: no messages move and `kernel-api` is not touched. It does not wait
  for any change of the ops variants.
- **After 5c, `BackendError` carries the ops error's readings:** `code`, `response()`, `site()`, the fit
  and `remedy()`, plus the message as ops words it, filled by the solidcore adapter straight from
  `ops::Error`. `Cause` stays in ops; `kernel-api` gets no kinds, causes or remedies of its own. Its kind
  variants (`Invalid`, `TooLarge`, `NoRoom`, ...) are sorted by `Response`, not by a table on the
  SolidCraft side, and its `String` payloads go except the panic text.
- **User wording moves into the UI text catalogs after 5c**, keyed on `code` and `cause`. The CLI and the
  engine install the English catalog first, so the text stays the same.
