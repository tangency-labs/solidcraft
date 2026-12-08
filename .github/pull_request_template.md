<!-- Title: which part of the app changes and what a user now sees or can do, clear to someone who hasn't seen your chat, the issue or the code. -->

## Change

Start with what this is, in plain words someone new to the project would understand: what it does and who it's for. Don't assume anyone knows the name of your tool, project or feature. Then describe the problem and resulting behavior. Link the issue when applicable.

Changes a default: no

<!-- Required line. Fixing janky or unintended behaviour is a bug fix, so it stays "no" (example: a drag that cancelled now floats). Don't add a setting to keep old behaviour nobody would choose. Use "yes" only for a deliberate change to established, intentional behaviour users rely on: a default value, key binding, setting or tool behaviour (example: sketch endpoints now merge instead of getting a coincident constraint). UX only; a kernel result change is 'no', and so is a new button, command or tool unless it replaces, moves or rearranges UI people already use.
Changes a default: yes — <what>, old behaviour kept behind preference <name>
A change the owner approved with no preference to keep the old behaviour (the PR has the owner-approved label):
Changes a default: yes — <what>, approved by the owner
Docs-only and bot PRs are exempt. -->

<!-- A kernel change (solidcore/, crates/smlib/) that changes or deletes lines of an existing test or golden expectation needs a line saying why the old test was wrong (adding tests needs nothing):
Test change: <reason> -->

## Validation

What did you run, and what were the results? Include expected and measured values for geometry changes.

## Screenshots of the behavior (when observable)

Put the picture or video here in the description. A file in the diff doesn't count: a maintainer has to be able to see what this is without opening the changed files.

For observable CAD, UI or model behavior, include actual descriptive screenshots or a short recording from a small reproduction. This includes kernel, geometry, assembly and backend effects that can be shown in the app. Coding agents should run the app and capture the evidence themselves, rather than asking a human for evidence they can produce. Show the actual failure/result, preferably before and after, with brief steps, expected/actual behavior and annotations where helpful.

A UI addition (a row, option, icon, button or entry in an existing dialog, toolbar, ribbon or menu) needs full-flow screenshots at 1280×720 and a small-window check.

Flowcharts and Mermaid diagrams cannot substitute for evidence of visible behavior. Use diagrams for architectural reasoning when actual screenshots cannot illustrate the point. Changes with no useful observable behavior may omit screenshot/video evidence. Exclude private designs and sensitive details; attach media or link to an accessible recording rather than committing generated review artifacts.

## Integration status

Record the upstream commit and PR status checked before handoff, any conflicts resolved, and validation after integration. Keep up with upstream merges and monitor this PR while the task is active; when you push, bring your branch up to date with the latest `main` by merging `main` in (cheaper: CI carries a passing run when the merge leaves your change as it was) or by rebasing (push your own branch with `--force-with-lease`; the full suite runs again). Never force-push `main` or a branch someone else works on.
