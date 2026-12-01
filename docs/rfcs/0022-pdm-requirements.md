# RFC 0022: PDM requirements, what people need from data management in and around SolidCraft

| | |
|---|---|
| Status | Draft, open for comment |
| Started | 2026-12-01 |
| Scope | **Requirements only.** What users need, not how to build it. An official PDM and integration is planned by the SolidCraft maintainers; this RFC collects the needs that will shape it. |
| Discussion | [#24799](https://github.com/tangency-labs/solidcraft/issues/24799) |
| Related | [RFC 0017](0017-workshop.md) (the Workshop), [RFC 0018](0018-send-to-app.md) (Send to App), [RFC 0002](0002-plugins.md) (plugins), File → Package ([#23178](https://github.com/tangency-labs/solidcraft/issues/23178)) |

One or two paragraphs: who manages design data today with SolidCraft (solo makers, small shops, teams, schools), and what breaks or hurts as projects grow.

## 1. Who this is for
For each group, one line on how they work and what they share:
- Solo maker:
- Small shop / freelancer with clients:
- Team of 2–20 engineers:
- School / makerspace:
- Larger company (what they'd need before they could adopt it):

## 2. Workflows to support
Describe each as steps a person takes, not features:
1. Starting a project and organising its files
2. Working on a part another person also edits (check-out / check-in, locking, or merging)
3. Releasing a revision (part numbers, revision letters, release states)
4. Changing a released part (change requests, where-used, what else is affected)
5. Building and exporting a BOM from an assembly
6. Sending a package to a supplier or customer (see File → Package)
7. Finding things: search by name, number, property, where-used
8. Going back: history, compare revisions, restore

## 3. Must-haves, should-haves, later
| Need | Must / Should / Later | Who needs it | Notes |
|---|---|---|---|
| | | | |

## 4. What it must look like inside SolidCraft
- Where status shows (Browser, title bar, file dialogs)
- What happens when you open a file someone else has checked out
- Linked designs and assemblies: how references stay valid across revisions
- Offline: what must keep working with no connection

## 5. Data and formats
- What lives in the .sc file vs. alongside it (properties, part numbers, revision)
- Which formats must round-trip (STEP, drawings, BOM as CSV, …)
- Existing tools people want to bring data from or keep using

## 6. Non-goals
What this RFC deliberately does not ask for (for example: a specific server, a specific product, a cloud requirement).

## 7. Prior art and community projects
Neutral list of what exists today and what people liked or missed in each (FoundryPDM, Atelier, TeamCraft, Dutchman's bulk import, others). Describe needs, not which one should win.

## 8. Open questions
-
