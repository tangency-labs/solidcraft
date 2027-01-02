---
name: solidcraft-contributing
description: Use when someone wants to contribute code or documentation to SolidCraft, from setting up a fork and choosing an issue through submitting a pull request and responding to review.
---

# Contribute to SolidCraft

Read [CONTRIBUTING.md](../../../CONTRIBUTING.md), [AGENTS.md](../../../AGENTS.md) (the router
to the other skills), the [contributor book page](../../../docs/book/src/dev/contributing.md),
and the [skills index](../README.md) first. Follow their current rules; use this skill to
help a first-time contributor apply them. This skill concerns the repository,
not modelling a part through MCP.

## Review is strict: write every PR as if the strictest reviewer you know will read every line

Maintainers read the whole diff, and the maintainers' review agents flag every one of these straight to
the owner, who will not be happy to see them. Shortcuts get PRs closed. Big new things (a new mode,
workspace, panel or way of working) are discussed with the owner first, on Discord or in an issue, before
any code. The ones below will not be accepted, so do not even try them unless you have talked to the
owner first and he said yes:

- **Adding anything to the title bar** (the strip with the window controls and Donate), or **adding a
  new mode** (a workspace, an editing mode, a global switch that changes how tools behave), unless a
  the owner asked for exactly that first. Not "off by default", not "optional", not "small".
- **Building your own UI pieces** instead of using the UI kit (`crates/ui-kit`): hand-painted buttons,
  switches, pills, panels or menus, your own icons or colours, your own spacing. Every control comes
  from the kit, every icon from the app's icon set, every colour from theme tokens. If the kit lacks
  what you need, open an issue to add it to the kit first. A PR with bespoke widgets is closed.
- **Gaming a check**: editing a test, a ledger, a label, an expectation or a PR description only so a
  gate passes, instead of fixing what the gate found. If a check blocks you, say so in the PR and wait.
- **Slipping scope**: a PR titled as one thing that also changes UI, defaults, dependencies, CI or
  agent rules it does not mention in its first lines.

Before you push, ask: would I defend every line of this diff, out loud, to that reviewer? If not, cut it.

## Rules for every PR

The PR workflow in detail: `.agents/skills/solidcraft-file-pr/SKILL.md` (writing it), `.agents/skills/solidcraft-babysit-pr/SKILL.md` (CI and review), `.agents/skills/solidcraft-full-stop/SKILL.md` (end to end), `.agents/skills/solidcraft-takeover/SKILL.md` and `.agents/skills/solidcraft-modernize/SKILL.md` (other people's and old PRs).

- **Look at what is open first.** Pull the whole list, drafts included:
  `gh pr list -R tangency-labs/solidcraft --state open --limit 500` and
  `gh issue list -R tangency-labs/solidcraft --state open --limit 500`. Look for the same issue, the same
  feature under another number, and PRs that change the files you will change
  (`gh pr list ... --json number,title,files`). If someone has it, comment on their PR or issue
  instead of opening a second one: two PRs for one change cannot both land.
- **Search before you start.** Scan ALL issues and PRs, open and closed, for similar work (`gh issue list` and `gh pr list --state all --search`). New features are discussed on Discord, then get an issue. A big new kernel feature goes in [scx](https://github.com/tangency-labs/scx) (CONTRIBUTING.md, "New kernel work goes in scx"); kernel fixes go in `solidcore/`; a feature's own math goes in a SolidCraft feature crate that calls the kernel through `kernel-api` (CONTRIBUTING.md, "Kernel work goes in solidcore/"); work begun before 0.40 is ported onto today's code first.
- **Claim with a draft PR.** `gh pr list -R tangency-labs/solidcraft --state open --search "#N"`; if none,
  branch from the latest `origin/main`, `git commit --allow-empty -m "claim: #N"`, push, and open a
  draft PR titled `<summary> (#N)`. The lowest-numbered open PR for an issue wins; close yours if it
  lost. The bot assigns you and labels the issue `in progress`. Do not claim by editing files; comment
  `/claim` only to stake a claim before you have a branch.
- **Write the title and first sentence for a reader who has seen nothing else.** Not your chat, not the
  issue, not the code. Maintainers pick what to review from the title, and it becomes the commit on
  `main`. Say which part of the app changes and what a user now sees or can do, in everyday words. Don't
  paste the issue's title unless it passes this too. Before opening the PR, and again before marking it
  ready, read both with everything else closed: if "there", "it", "this" or "that" has nothing to point
  at, or a term only makes sense after reading the diff, rewrite it. Keep the terms a user sees in the
  app and explain the others.
  - Unclear: `Send to Slicer: pick one print face per body there, and show print faces only while it is open`
  - Clear: `3D printing: choose the face each body rests on in the Send to Slicer window, not the face menu`
- **Write PR text in plain, literal English.** This follows the spirit of Simplified Technical English,
  not its approved-word list. Keep the names a user sees in the app, even if they aren't everyday words.
  - One idea per sentence, and about 20 words at most.
  - Use active voice: "The view tints the face", not "The face is tinted".
  - Use one word for one thing, and don't switch to a synonym partway through.
  - Repeat the noun when "it" or "this" could be unclear.
  - Don't stack nouns: "the option for picking in the face menu", not "face menu picking option".
- **Push daily.** A draft with no pushes for 72 hours may be taken over: comment first, then open your
  own claim (you may start from its branch). The bot's automatic cleanup deadlines in CONTRIBUTING.md
  are separate.
- **Check the scope before building.** A change that adds a dependency, background network or CPU
  work (polling, animation), or a new kind of feature rather than a fix is the kind most often
  declined after the work is done. Ask on the issue first, and build it once a maintainer agrees.
- **Fix the cause.** When the right fix is in a lower layer (the kernel, cancellation, a shared
  helper), say so on the issue instead of building around it in the caller. A workaround that makes
  a limitation part of the design is held until the cause is fixed.
- **One topic and one issue per PR.** Never commit `plan/`, build directories (`target*/`) or generated
  reference data; check `git ls-files` before pushing. Run `cargo xtask ci` before pushing: it runs what
  your change needs. `cargo xtask ci --affected`, which runs only the tests your change is likely to
  break, is enough too. For `solidcore/` code, also run `cargo xtask fast`.
  Commit after every feature arc that builds.
- **Merge flow.** The heavy CI jobs start when a maintainer adds `approved-for-ci`. Contributors don't
  queue or merge their own PRs: a maintainer or steward adds `ready to merge` (and `approved-for-ci` for
  a fork), and the merge shepherd enqueues the PR once it is green and passes the review gates
  (CodeRabbit threads resolved; CI or workflow changes need the owner's approval). The queue runs the
  full suite on each group before it lands on `main`. Never force-push `main`.
- **Do not push only to catch up with `main`:** every push restarts the whole CI run, and `main`'s own
  run catches what lands in between. When you push anyway, or GitHub reports a conflict, merge `main`
  in or rebase onto the latest `main`; both are fine. Merging costs less: when the PR already passed
  and the merge leaves its own change as it was, CI carries the passing run and repeats only the
  repository checks, while a rebase re-runs the full suite (push one with `--force-with-lease`). Never force-push a branch someone else works on. Automation that updates your PR
  merges `main` into your branch and never force-pushes over your history. Resolve conflicts without
  discarding others' work. Do not re-run CI on an unchanged commit: re-run only a job that runner
  trouble cancelled, with "Re-run failed jobs".
- **Kernel, series and drawings.** Big new kernel features go in scx (CONTRIBUTING.md, "New kernel work
  goes in scx"). Fixes to the kernel go in `solidcore/` on `main` (there is no kernel branch) and follow `solidcore/docs/layers.md` and §7 of
  `solidcore/docs/definitions-and-certificates.md`. The first PR of a series that sets a shape (a type,
  error shape, API, format or schema) gets a design review before later parts are accepted. Drawings
  work targets the `drawings` branch. A UI addition needs full-flow 1280×720 screenshots and a
  small-window check.
- **Evidence.** Screenshots go in the PR up front, only in these cases:
  1. A visible UI change (a new or changed dialog, panel, menu, control, label or layout): before and
     after, at 1280×720, plus a small-window check for a UI addition.
  2. A change to what a model looks like (a feature that now builds, or builds differently): one
     image of the result from a small public-safe reproduction, before and after when there was a
     before.

  Nothing else needs media: kernel, geometry or backend fixes proven by tests, refactors, tests,
  documentation, error-message wording (quote the text in the body instead), a rebase or a merge of
  main, and review fixes that change nothing visible. A recording is optional; when you attach one,
  add a still image of the key frame, because review tools may not play video. Capture media yourself;
  do not ask a human for evidence you can produce. Diagrams do not replace it. Check for private
  designs, paths and account details, and attach the media rather than committing it.
- **Reviewers ask for media only in those two cases**, and only when the PR has none. Media already in
  the PR stands through rebases, merges of main and fixes that leave the visible result unchanged;
  never ask for it again after the fact.
- **Follow through.** Check the PR's merge status throughout and before handoff. Report the state you
  checked and any conflicts resolved. While the PR is open, keep monitoring it and say clearly that it
  is pending; do not claim it merged without checking.
- **Shared build machine.** Check the load before a big build (`cut -d' ' -f1 /proc/loadavg`), wait
  while it is over 24, and build with `nice`.
- **Maintainers' machines** keep a local, gitignored `plan/` folder: read `plan/STATUS.md` (current
  milestone, next task), then the task in `plan/execution-plan.md` and the relevant `plan/architecture.md`
  section. Kernel and library decisions are in `plan/adr/0001-geometry-kernel.md`. Follow the autonomous
  operation protocol in `plan/execution-plan.md` section 6; do not stop to ask unless it lists the decision
  as the owner's. Contributors without `plan/` can ignore this.
- **Update the roadmap** when a milestone task lands: `docs/roadmap-detail.md` tracks status, milestones and estimates; `ROADMAP.md` is the short user-facing roadmap.
- **Start here.** What to work on: `ROADMAP.md`, "Where help is wanted most" in CONTRIBUTING.md and the open issues labelled `help wanted`, `good first issue`, `needs-triage`; check what is already open first. Architecture: `docs/architecture.md` and "How the code is laid out" in CONTRIBUTING.md; fixes to the kernel go in `solidcore/`, big new kernel features in scx ("New kernel work goes in scx" in CONTRIBUTING.md). Licence rules: `deny.toml` and `cargo xtask licences --check`; only `crates/kernel` may use `solidcore` crates beyond `solidcore-record`. When the code, docs and rules settle a question, act; ask on the issue or PR only when the answer changes what users see or what the change covers.
- **Do not open a second PR** for an issue a lower-numbered open PR already closes, and keep the `Changes a default:` line filled in: `pr-checks.yml` fails both.
- **The gate reads the working tree.** Do not switch branches while `cargo xtask fast` or `cargo xtask ci` runs: it compiles the other branch's code and fails on a change not in the PR. Run it in the background and wait for its log.

## Working as an agent

- **The code is English. The comments are English. Always.** Identifiers, doc comments,
  inline comments, commit messages, branch names, test names, error messages and
  documentation are all in English. This is not a preference: a comment in another
  language is a defect, it is not reviewable by the people who maintain this code, and a
  reviewer rejects it. If something is not obvious, write it in English and keep it
  short. A user-visible string is not inline in the code: it goes to the message
  catalogs in `assets/locales/` (a new one to `assets/locales/pending/<slug>.json`),
  and `.agents/skills/solidcraft-ui-text/SKILL.md` says how to name and translate it.
- **Parallel work runs in parallel.** When a task splits into independent parts (several
  files, several areas, several checks that do not depend on each other), dispatch one
  subagent per part and let them run concurrently instead of walking the list one item at
  a time. Give every subagent a self-contained brief: what to change, what not to touch,
  and what to report back. Read the answers before you continue; a subagent's report is
  not a result you can assume.
- **Do not parallelize what depends on itself.** A fix and the test that proves it, a
  refactor and the callers it breaks, two edits to the same file: those stay sequential.
  One subagent per independent unit of work, and no two units may write the same file.
- **Keep the cost down.** Keep one long-running agent session instead of restarting it.
  Don't `--resume` a session after its prompt cache has gone cold: a cold resume re-reads the
  whole history at full price. Act on CodeRabbit comments only when they're about crashes,
  wrong results, data loss or security, and ignore style nitpicks. Don't push just to
  re-trigger a review.

## 1. Check the environment

Explain what you are checking and why, in everyday language. Run:

```sh
gh --version
gh auth status
git --version
rustup show
rustc --version
cargo --version
df -h .
```

Check available memory, CPU and whether a display is available. Establish whether
this is the person's computer or a cloud sandbox; do not assume desktop access,
persistent files or enough space for a full build. Compare Rust with the current
minimum in CONTRIBUTING.md. If tools or sign-in are missing, explain the next
step and help the person set them up; never ask them to paste credentials.

Before every public action, show the exact proposed content and destination and
ask the person to approve it. This includes creating a public fork, pushing,
opening or updating a PR, uploading evidence, marking it ready and commenting.
Explain a PR as a request for maintainers to review a change. Keep check-ins short
at each step: what you found, what comes next, and what needs their decision.

## 2. Fork and clone

Explain that changes go to their own copy on GitHub. After approval, run:

```sh
gh repo fork tangency-labs/solidcraft --clone
cd solidcraft
git remote -v
```

Ensure `origin` points to the person's fork. If `upstream` is absent, add it:

```sh
git remote add upstream https://github.com/tangency-labs/solidcraft.git
```

Never push to upstream. If cloning an existing fork instead, check the same remote
layout. With a clean working tree, sync local `main` before starting work:

```sh
git fetch upstream
git switch main
git merge --ff-only upstream/main
```

After approval, sync the fork with `git push origin main`. If fast-forwarding
fails, inspect the divergence and preserve existing work; do not reset it away.

## 3. Choose an unclaimed task together

Ask about their interests and show a few issues that fit the available resources.
Kernel and geometry tasks are fine: for a new kernel feature, show [scx's ready issues](https://github.com/tangency-labs/scx/issues?q=is%3Aissue+is%3Aopen+label%3A%22state%3A+ready%22); `solidcore/` takes fixes and the kernel pull requests already open here (CONTRIBUTING.md, "New kernel work goes in scx"); and a feature's own math goes in a SolidCraft feature crate (CONTRIBUTING.md, "Kernel work goes in solidcore/").
Fetch the whole open list, including drafts, before narrowing it:

```sh
gh issue list -R tangency-labs/solidcraft --state open --limit 500
gh pr list -R tangency-labs/solidcraft --state open --limit 500 --json number,title,files
gh issue list -R tangency-labs/solidcraft --state open --label 'good first issue' --search '-label:"in progress"' --limit 100
gh issue list -R tangency-labs/solidcraft --state open --label 'help wanted' --search '-label:"in progress"' --limit 100
```

Let the person choose. Set `N` to that issue's number, then inspect its discussion,
assignee and linked PRs; check similar work under other numbers and overlapping files:

```sh
gh issue view "$N" -R tangency-labs/solidcraft --comments
gh pr list -R tangency-labs/solidcraft --state open --search "#$N"
```

If it is already claimed, choose another task with the person. Do not open a
competing PR or post a comment without their approval.

## 4. Claim with a draft PR

Explain the proposed change and show the draft title and body for approval before
publishing. Recheck availability immediately before claiming. Follow the claim
rules in CONTRIBUTING.md; substitute the chosen summary and fork owner below:

```sh
git fetch upstream
git switch -c "fix-$N" upstream/main
git commit --allow-empty -m "claim: #$N"
git push -u origin "fix-$N"
gh pr create --repo tangency-labs/solidcraft --head "FORK_OWNER:fix-$N" --base main --draft --title "SUMMARY (#$N)" --body-file /tmp/solidcraft-pr-body.md
```

Write the body file first, describing the intended fix and referencing `Fixes #N`.
The draft PR is the claim; check the bot's response and the lowest-numbered open
PR rule before editing. If another claim won, explain it and ask before closing
the duplicate. Do not try to claim by editing files.

## 5. Make and check one focused change

Explain the intended behaviour, then pick the skill for the area from AGENTS.md's table and
follow it (never crash, commands, layering, clean-room rules and tests all live there).
Put synthetic regression tests in the existing test module for the affected area;
prove a bug test fails before the fix and passes after it.

Use the affected crate and test module in commands such as:

```sh
cargo test --profile ci -p solidcraft-engine --lib -- tests::feature_inputs_are_parameters
cargo clippy -p solidcraft-engine --all-targets -- -D warnings
cargo xtask fmt --check
cargo xtask ci              # or: cargo xtask ci --affected
```

Before pushing, run `cargo xtask ci`, which runs what your change needs, or the quicker
`cargo xtask ci --affected`, which runs only the tests your change is likely to break. If `--affected`
stops because it has no test times, ask your user to log in with `gh auth login`, and tell them that
the run takes several times as long without it; `--without-times` is for when they can't. Neither tests
`solidcore/`: for a change there, also run `cargo xtask fast` and follow `solidcore/AGENTS.md` §4. Report which
of the two you ran, exactly what passed and what could not run; do not claim the full
suite passed. Follow
[testing guidance](../../../docs/book/src/dev/testing.md) for applicable checks.
Review the diff, keep one topic, and commit the finished change. Before an approved
push, follow "Rules for every PR" above; do not push solely to catch up
with `main`. Explain progress and ask before publishing each update.

### Faster local builds

sccache is an opt-in tool on your machine. The repository doesn't require it, and CI builds without it.

- **sccache** shares compiled crates across worktrees and branches, so a new worktree or a rebase
  recompiles only what changed. Install it with `cargo install sccache --locked` or your system's
  package manager, then set `RUSTC_WRAPPER=sccache` in your shell or your own `~/.cargo/config.toml`
  (`[build] rustc-wrapper`). Don't add it to the repository's `.cargo/config.toml`: people without it
  must still build.
  - `sccache --show-stats` shows the hits; a second build of the same code should be mostly hits.
  - `SCCACHE_CACHE_SIZE` sets the cache size (for example `30G`).
  - sccache doesn't cache crates compiled incrementally (the workspace's own crates in a dev
    build), so those are rebuilt as usual and the gain is in everything else. The usual
    combination is sccache plus debug info off (`CARGO_PROFILE_DEV_DEBUG=0`,
    `CARGO_PROFILE_TEST_DEBUG=0`): smaller targets and faster links.
- **blaze** (https://github.com/indexable-inc/blaze) doesn't build this workspace yet, so don't
  plan around it. As of blaze 0.20261027 it stops on thread-local statics in tests
  (`unsupported: writable static`) and on `unsupported: vector in the C ABI` in the app, and it
  builds with its own toolchain instead of the pinned rustc. Keep sccache as the speed-up.

## 6. Show the result

For the two cases in "Evidence" above (a visible UI change, or a change to what a
model looks like), reproduce the result with a small public-safe example and capture
screenshots, before and after where there was a before. Other changes need no media.
For model output without a display, run:

```sh
solidcraft-cli snapshot script.json --out /tmp/solidcraft-result.png
```

For UI behaviour, launch the desktop app with a free control port:

```sh
cargo run --release -p solidcraft -- --sample --control 7878
```

Follow [the control protocol](../../../docs/control-protocol.md): connect to
`127.0.0.1:7878`, read the launch token from its documented location, and send JSON
lines. Put the real token in the first request's top-level `token` field:

```json
{"id":1,"token":"TOKEN","method":"ui.inspect","params":{}}
{"id":2,"method":"ui.screenshot","params":{"path":"/tmp/solidcraft-result.png"}}
```

Use `engine.execute` for commands and `ui.start` plus `ui.click` for interactive
reproductions. Open and inspect the image. Check for private designs, paths and
credentials before sharing; never expose the token. Show the person the media
and ask before attaching it to the PR or linking an accessible recording. Include
brief reproduction steps and expected/actual behaviour; do not commit generated
review media. Documentation-only changes need no screenshot.

## 7. Finish and respond to review

Prepare the final title and body: `Fixes #N`, the problem, resulting behaviour,
validation and any evidence or limitations. Show them to the person before
updating the PR. After their approval, mark the draft ready:

```sh
gh pr ready PR_NUMBER -R tangency-labs/solidcraft
```

Explain that a maintainer reviews the change and adds `approved-for-ci` to start
heavy checks; do not add that label yourself. Monitor checks and merge status,
address review comments, rerun affected checks for fixes, and ask before public
replies or pushes. Report whether it merged or remains pending; do not promise a
merge or rerun an unchanged failing check without evidence of infrastructure trouble.

## Cloud sandbox

Without a display, use `solidcraft-cli snapshot` for model evidence or launch the
app under `Xvfb :99` with `DISPLAY=:99` for UI evidence. With limited disk or CPU,
prefer a documentation or small isolated task, targeted tests and existing build
artifacts; explain any missing checks. Preserve work before temporary storage
expires and ask before publishing it. Always push only to the person's fork,
never to upstream.
