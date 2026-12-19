# RFC 0027: Bill of materials window

| | |
|---|---|
| Status | Draft. A proposal for discussion. Not an accepted decision, and not a promise of a date. |
| Started | 2026-12-08 |
| Read against | `0808fcf59` (`v0.57.0-nightly.20261207.194.1-664-g0808fcf595`, 2026-12-07). A “today” statement cites that commit. |
| Discussion | [#29032](https://github.com/tangency-labs/solidcraft/issues/29032) |
| Related | [#1888](https://github.com/tangency-labs/solidcraft/issues/1888), [#3874](https://github.com/tangency-labs/solidcraft/issues/3874), [#19430](https://github.com/tangency-labs/solidcraft/issues/19430), [#11315](https://github.com/tangency-labs/solidcraft/issues/11315), [#19719](https://github.com/tangency-labs/solidcraft/pull/19719), glossary `docs/book/src/reference/glossary.md` |

The INSPECT window for `assembly.bom` becomes a table of the assembly structure. Every level can be expanded, values are entered in cells, saving goes through a button, and the column layout is part of that assembly’s file. The same window opens for an assembly drawing. The parts list on the sheet stays a different object. Row counting stays in `assembly.bom`. The window does not invent the rows a second time.

Later implementation stages stay consistent with the rules in this draft. A later stage does not drift away from what an earlier stage already shows.

Labels follow the glossary. The window says “bill of materials”. “Parts list” is only the table on the sheet. “BOM” stays the name of the command `assembly.bom`, not a label. Buttons and switches are sentence case: “Save”, “Cancel”, “Settings”, “Export”, “Show suppressed parts”.

General practice, on a small project as well as a large one, is a structured view and a flat view, a bill of materials type, a purchased component as one item, an external assembly shown read-only in the parent, edits made in the source file, and an explicit link update. This draft follows that practice.

## Where this differs from the glossary

Three points below would change `docs/book/src/reference/glossary.md` as it stands at the commit above. They are listed here so the discussion can accept or refuse each one. The other sections use the glossary’s words.

1. **Purchased and inseparable contents.** The glossary says a purchased component is one row and that nothing inside it is counted or listed, and that an inseparable component lists only the purchased components it holds, and only in a list of every part. This draft keeps both as one item in the quantity and in the flat view. In the structured view and at the top level it also shows the children they hold, as a preview. The preview does not add to the parent’s quantity and does not add rows to the flat view.
2. **One occurrence’s type.** The glossary says one occurrence can have a type of its own, which replaces the component’s type for that occurrence only. This draft does not give the window a way to write that type. The window writes the definition’s type, on every identifier in `components`. Setting one occurrence’s type stays a command of the model and of the tree (`occurrence.bom_type`). A row whose occurrences already have their own type shows a mark. The only action on that cell is “Same as definition”.
3. **Quantity.** The glossary names `count` as the quantity on a row. This draft shows `each`, the quantity relative to the parent, in the structured view, at the top level, and in the all-occurrences view. The flat view shows `count`. For pieces, the parts list on a sheet already takes `each`, so the sheet and the structured window then mean the same thing.

## Views

At the top of the window, on its bar, four view icons. One is on. The first three show the designer’s intent: the bill of materials type decides what is an item. The fourth shows everything that is present in the model.

| Icon | View | What is visible | Engine word at `0808fcf59` |
|---|---|---|---|
| the parts themselves, no assemblies | Parts only | intent, quantities summed through the whole structure | `flat` |
| a tree | Structured | the designer’s intent, the whole tree according to type | `all` |
| the first level | Top level | intent, direct children; an ordinary subassembly is one row | `top` |
| every occurrence | All occurrences | everything, including suppressed parts, phantoms, and references | none |

The word `all` in backticks is always the engine word (`levels: "all"`), the structured view. It is never the all-occurrences view. The all-occurrences icon must not call that word. The column layout is separate for each of the four views.

The structured view is what the designer wants in the bill of materials. A phantom does not get a row of its own: what it holds is counted in the parent. A reference does not enter, and nothing inside it enters either. A part suppressed by configuration stays hidden until “Show suppressed parts” in **Settings** shows it. A purchased item and an inseparable item are one item each, with a triangle for a contents preview.

The all-occurrences view exists so that each of these types can be seen and set back. It shows every occurrence in the tree, including phantoms, a reference, and a part suppressed by configuration. Suppressed parts are always here, with no switch. Children stay under their occurrence, including under a phantom, a reference, a purchased item, and an inseparable item. The row’s quantity is the quantity in that place, not a sum through the whole assembly. Once the type is set back to normal, the row returns to the structured view, the flat view, and the top-level view according to the intent rules.

In the footer there are **Save**, **Cancel**, and **Settings**. The form under the table goes away. “Apply” goes away. Beside Save and Cancel is **Export**, collapsed. The user expands it. Once expanded, four commands are visible: CSV, JSON, export of window settings, and import of window settings.

## Table

- A row with children has a triangle. Children are indented. Every level that `assembly.bom` returns as children can be expanded, including a linked subassembly with retained components.
- On open, the first level is visible. Deeper levels are collapsed. The expansion state lives until the window is closed and does not go into the file.
- A click on a row (outside the triangle and outside cell editing) highlights the whole row and at the same time selects its occurrences in the model and in the feature tree. The model highlight and the tree selection are the same selection the tree uses (occurrence paths).
- A double-click on a cell that accepts a write starts editing. A single click does not start editing.
- A read-only cell is in italics.
- A cell that has been changed and not yet saved has bold text.
- If even one cell in a row has been changed, the whole row gets an extra border.
- **Save** sends the changes through the existing commands, and only then do the bold text and the border go away.
- **Cancel** restores the cells to the values from the last bill of materials. It does not undo what has already been saved.
- An engine refusal stays on the cell for as long as the project, the row, and the field contents are the same as they were at the refusal.

An assembly made in this file and a linked subassembly with retained components are the same kind of row in the table: they expand, their children are counted the same way, and the bill of materials type works the same way. They differ by their icon.

A flat link (without retained components) is one row, because the document has no children. It does not get a triangle. The icon says that it is a link.

At the top level an ordinary subassembly stays one row, with no triangle down into the whole structure. What is visible is the assembly’s direct children, not the whole tree.

A purchased item and an inseparable item have a triangle when they hold something, in the structured view and at the top level. Once expanded, what goes into them is visible, including when the type was set by mistake: purchased (a bought assembly) and inseparable (for example a welded one). When the window opens, these rows are collapsed, like the deeper levels. Expanding adds nothing to the parent’s quantity and nothing to the flat view. A purchased item stays one item. An inseparable item stays one item. The children under them are a contents preview, with a quantity relative to that row. In the all-occurrences view those same children are ordinary contents of the tree, not a preview.

The window asks the bill of materials for those children in the structured view and at the top level, with no separate “show contents” switch. What `0808fcf59` returns instead is in “Gaps at `0808fcf59`”.

## Quantities

This rule stands. The open points about units are question 8.

In the structured view, at the top level, and in the all-occurrences view, the quantity in a row is the quantity relative to its parent. It must not be summed across the whole assembly. A preview of the inside of a purchased item or an inseparable item does not change that quantity. The all-occurrences view does not sum it either: phantoms, a reference, and suppressed parts are visible in their own place, and are not written in as extra pieces of the intent.

Example: three assemblies, with four of the same details in each.

- In the structured view, under each assembly the detail has 4. The cell does not show 12.
- In the flat view that detail is one row and it has 12.

The quantity column in the structured view, at the top level, and in the all-occurrences view shows the quantity relative to the parent (`each`; at the first level the parent is the assembly being listed, so `each` equals `count`). The quantity column in `flat` shows `count`. The sum under the table, if it stays, speaks of rows and of the insertions counted by the engine (`total_occurrences`). It is not presented as “pieces of details” when the view is structured, top level, or all occurrences.

`count` may be a separate column, off by default. When it is on outside the flat view, its header shows that this is the sum over the whole assembly, not the quantity in this row. In the all-occurrences view this column does not add references or suppressed parts into the designer’s intent.

The piece-quantity column is the column of piece counts of parts or of assemblies. A computed quantity (a profile length and other units) is a separate column.

## Columns

The set of columns and their order is chosen in **Settings**, separately for the flat view, the structured view, the top level, and all occurrences. “Show suppressed parts” is there too. It works in the three intent views. The all-occurrences view always shows suppressed parts, so the switch does not apply to it. A column’s width is computed from its contents. When the user drags a header with the mouse, that width is saved together with the layout and remains at the next opening. A column the user did not drag continues to be computed from the contents and does not keep a number. The column layout, the saved widths, and the state of this switch are stored in this assembly’s file, so that opening the file on someone else’s machine shows and exports the same thing. A file with no layout shows the default layout, and in the intent views parts suppressed by configuration stay hidden.

On by default: item number, part number, description, revision, piece quantity (by the rule above), definition, bill of materials type. Computed quantity is a separate column and waits on question 8.

A column has a type. The editor and the appearance depend on the type.

| Column type | Examples | Write |
|---|---|---|
| text | part number, description, revision, component material, finish, project, author, organization, license, a custom property | `component.metadata.set`; in the project row, `document.metadata.set` |
| read-only number | piece quantity, mass, computed quantity | none |
| list (a special column) | bill of materials type: normal, phantom, reference, purchased, inseparable | `component.metadata.set {bom_type}` on the definition. See “The type and the virtual flag”. The window does not write `occurrence.bom_type`. |
| flag | virtual | `component.metadata.set {virtual}` |
| expression | `bom_quantity` | `component.metadata.set {bom_quantity}` |
| parameter | `parameter.<name>` | `parameters.change`; a rebuild from the first feature that uses the parameter |

Component material is the material assigned to the component in its properties. In the bill of materials it takes the place of the physical materials of that component’s bodies. Mass is still computed from the materials of the bodies.

The type words in the window, in `BomType::ALL` order, are the engine words: `normal`, `phantom`, `reference`, `purchased`, `inseparable`.

The remaining columns, which the engine can already show or compute, wait to be turned on: component material, finish, project, author, organization, license, mass, computed quantity, the quantity expression, custom properties, user parameters, and model parameters `dN`. Computed quantity does not go into the piece column. Mass is requested (`mass: true`) only when the mass column is on.

A custom property appears on the column list when any definition in the bill of materials has it. A new name added in **Settings** creates a column. The value comes into being on Save. The limits of a name are the engine’s limits (1–128 bytes, not spaces alone, no control characters, at most as many properties as the engine keeps on a component).

Read-only cells, in italics:

- piece quantity, definition, mass, computed quantity,
- in the project row: the type, the virtual flag, the quantity expression, and custom properties. These fields belong to a component, and the project row is the document. Part number, description, revision, component material, finish, project, author, organization, and license are written here by `document.metadata.set`,
- a model parameter in a row of several definitions, a user parameter in a row of an inserted part, a parameter of a linked part (this document does not carry the source’s parameters),
- every cell of a link’s definition: of the root and of a component retained inside (the section “Linked assembly and the lock”).

A row gathered from several definitions shows the value of the first. When the definitions differ, the cell shows that value with a “varies” mark. A write sets the same value on every definition of the row.

## The type and the virtual flag

The type column is a list, not free text. In all four views, writing the cell changes the definition’s type: it calls `component.metadata.set {bom_type}` on every identifier from `components`. The change applies to every insertion of that component. In the all-occurrences view a row is a single occurrence, but the cell works the same way. Writing `normal` returns the component to the intent views.

The window does not set the type of one occurrence. The occurrence type (`occurrence.bom_type`) is a model command, and it is set in the tree or in the model.

The engine splits rows by type (`GroupKey`: part number and type). One occurrence with a type of its own therefore yields a separate row of the same part, for example “normal, 7” and “purchased, 1”. An occurrence’s own phantom or reference type takes that occurrence out of the intent views. The window does not hide such a state:

- the type cell of a row whose occurrences have a type of their own has a mark, and the tooltip says that this insertion has a type other than the definition’s,
- the only action on it is “Same as definition”: it calls `occurrence.bom_type` with `same_as_component` for the row’s occurrences, and the rows of the same part merge back together,
- writing the definition’s type does not touch the occurrences’ own types.

An occurrence inside a subassembly belongs to the subassembly’s definition. When the subassembly is inserted several times, “Same as definition” clears the own type in every insertion of it. The tooltip on the cell says so.

The virtual flag does not change the type, and the type does not change the flag. `virtual` is not a sixth type. It marks a component without geometry (grease, paint, a label). A refusal (the active component, or a component that already holds a body, a sketch, or a component) stays on the cell.

## Row icons

The icon stands in the first column, before the item number. It is only a sign. It does not change the counting.

| Row | Icon |
|---|---|
| an ordinary part | part |
| a purchased part | purchased part |
| an inseparable part | inseparable part |
| a phantom, when it has a row (it has bodies of its own) | phantom |
| a reference (only in the all-occurrences view) | reference part |
| a virtual part | a separate sign beside the type icon, because the flag and the type are independent |
| an assembly from this file | assembly |
| a linked assembly (the link root, with children and without) | linked assembly, a different icon from the assembly in this file |
| a component retained inside a link | the icon of its type plus a lock, as in the tree at `0808fcf59` |

A part suppressed by configuration (no bodies, and its own feature suppressed) does not enter the flat view, the structured view, or the top level by default. The window calls `show_suppressed_parts: true` only when “Show suppressed parts” is on in **Settings**. In the all-occurrences view it always enters. A row that is shown is dimmed. A cell the engine has nothing to write, because the part has no geometry, is read-only and set in italics. The type stays editable, so that a suppressed part can be found in the same way as a phantom and a reference.

## Saving

An edit sits in the window until Save or Cancel. Leaving the cell, Enter, and changing the view do not save. Changing the view while cells are dirty asks: save, discard, or stay.

One definition that Save touches is one undo step, the same as one `component.metadata.set` at `0808fcf59`. A row of three definitions is three steps. A parameter is `parameters.change` and a rebuild. Part properties do not cause a rebuild. Whether one Save should be a single undo step is question 4, and it is not settled here.

CSV and JSON from Export call `assembly.bom` with `path` and with the columns of the current layout, in their order. The engine computes the values. They are not the text clipped in the cell. Quoting, and the apostrophe before a formula, remain the rule of `solidcraft_doc::csv`. JSON carries the same values without the apostrophe.

Export of the window settings saves this bill of materials’ layout to a file the user chooses: the set and the order of columns of each of the four views, the widths of headers dragged with the mouse, the last view, and the state of “Show suppressed parts”. It does not save rows, quantities, or cell values. Import reads such a file and puts that layout into the current assembly. That is one undo step, the same as changing columns in **Settings**. The settings file is not a second bill of materials. The drawing and the balloon continue to read `assembly.bom`.

## Selection

A click on a row selects every occurrence that row counts (the paths from `Row::members`). The model highlights them. The tree selects the same paths and scrolls to the first one. At `0808fcf59` the JSON does not return those paths. The field is in “Fields the response has to carry”.

A row gathered from many occurrences selects all of them. A second click on a row that is already selected leaves the selection in place. Clearing the selection is a gesture of the model and of the tree. How a very long selection is reported is question 2.

A double-click on a read-only cell of a row does not start editing and does not clear the selection. The tooltip says why the cell is read-only. For a component retained by a link, it leads to the existing command “Open Linked Design”.

## Linked assembly and the lock

### In this window

A linked subassembly with retained components expands the same way as a subassembly from this file. The children are counted the same way. The root’s icon is the linked-assembly icon.

The definition cells of a retained component are read-only, in italics, before the user tries to save them. The window does not call `component.metadata.set` on such a component. This covers the part number, the description, the revision, the definition type, the virtual flag, the component material, the finish, the project, the author, the organization, the license, the quantity expression, and custom properties.

The window also treats the occurrence type of a retained occurrence as read-only. At `0808fcf59` the engine accepts that write, and a link update overwrites it. The window does not use that gap.

The link-root row is not a place for a local copy of the definition. The part number, the description, the revision, the type, the virtual flag, the component material, the finish, the project, the author, the organization, the license, the quantity expression, and custom properties are read-only here, in italics, the same as for a retained component. A change to these fields goes through the source file and a link update. The root’s placement, rigid or flexible mode, and the joints made in this assembly stay the property of this assembly. The bill of materials does not edit them.

A flat link is one row with the linked-assembly icon and no triangle. The cells of its definition are read-only on the same principle.

The two kinds of link already in `0808fcf59` (`docs/book/src/guide/assemblies.md`, `component.insert_design`) stay:

- without `structure` (the default): all bodies of the linked project enter one component. The bill of materials has one row and no children.
- with `structure` (“Keep components”): the source’s components become components inside the link. `assembly.bom` counts them at any depth, the same way as a subassembly made in this file. Two occurrences of the link count each component twice.

### Single owner of a linked definition

The definition of an external component has one owner: the source file. The parent assembly shows that definition and builds on it. It does not keep a second copy for writing. This window, and the later lock, hold to this division:

1. The **definition** (geometry, part number, description, revision, bill of materials type, material, expressed quantity, properties) belongs to the source file. In the parent assembly it is read-only. A change goes through opening the source, saving the source, and updating the link.
2. **For the time the source is being edited**, the parent assembly is not a second writer of that definition. The rows of that link are marked as being edited elsewhere, or as out of date. An update is the only path by which new content enters the assembly. Two windows do not save the same file at the same time.
3. An **occurrence** that belongs to the parent assembly stays the parent’s: the placement of the link root, rigid or flexible mode, and the joints made in this assembly onto the link. The bill of materials does not edit these fields.
4. An **update** is an explicit step (“Update links”), with one undo for that step, as at `0808fcf59`. Undoing the update returns to the previous content, not to a mixture of the two.
5. **Breaking the link** is the only path after which retained components become ordinary components of this file and their cells begin to accept a write.

At `0808fcf59` a retained component already follows this division in large part: a metadata write is refused, and update overwrites that component’s metadata from the source (`component_link_tree.rs`, `x.metadata.clone_from`).

Two behaviours at that commit contradict the single owner. They are not the target rule, and the window must not copy them.

- `occurrence.bom_type` stores the type on the occurrence in the parent assembly. A link update discards that value and writes the type from the source (`x.bom_type = o.bom_type`). A write the next update removes is not a change the assembly keeps.
- The link root keeps local overrides of properties. Update leaves a local value when it differs from the last value taken from the source, and the command appends a warning (`inherit_metadata`). That is a second copy of the definition beside the source file. Update takes the properties from the source.

There is also no file lock for the time the source is open in a second tab or in a second program. Two tabs can save the source and apply an update in either order. The preference “Update changed linked designs when the tab comes back to the front” does this on its own, without asking at the bill of materials.

### Outside the first version of the window

The first version of the window **shows** the state from point 1 and does not call commands that the engine will refuse, or that an update will overwrite. It does not build a new lock.

Later work, before a link cell is edited by a shortcut around the read-only rule, brings the engine up to this division:

- `occurrence.bom_type` for an occurrence retained by a link refuses in the same way as `component.metadata.set`. The engine does not offer a local write that an update clears, and it does not offer local overrides of the root’s properties that an update leaves in place.
- When the source file is open for writing in another tab or in another process, the link’s rows in the parent bill of materials are marked, and they show that the saved state may have moved. The source file holds a write lock for as long as it is open, as a single workstation does, before PDM. PDM (checking a file out to one user) is a later step, and it is not part of this window.
- In-context editing, if it arrives, opens the source or a session of the source. It does not turn the italics in a cell of the parent into a field that accepts a write.

## The assembly drawing

The same bill-of-materials window opens when an assembly drawing is active. It reads the assembly the drawing shows, with the same views, the same columns, the same icons, and the same Save. The column layout is the layout of the assembly file, not the layout of the sheet.

The parts list on the sheet (`drawing.table`, kind `parts_list`) remains a separate object. It has its own columns, its own place on the sheet, its own numbers, which the balloons keep, and its own rows, computed when drawing. The bill-of-materials window does not replace it and is not its editor. A balloon continues to read the item number from `assembly.bom`.

A change of columns in the window does not rewrite the parts list’s columns. A change of the parts list does not rewrite the window’s layout. Both read the same engine, so the quantity on the print and the quantity in the structured window mean the same thing (`each` for pieces).

At `0808fcf59` the parts list is `Kind::PartsList` in `crates/doc/src/drawing/table.rs`. It reads the same `assembly.bom` (the view, the grouping, `group_children`, `show_purchased_contents`). Rows are not stored in the drawing. The default columns of a new list are ITEM, QTY, NAME, DESCRIPTION, MATERIAL, MASS, and a hidden BALLOONED. For ordinary pieces, QTY takes `each`.

## Fields the response has to carry

The window needs the fields below. Counting for the three existing views stays: `flat`, structured `all`, and `top` are the designer’s intent. The fourth view, all occurrences, is added: every occurrence, phantoms included, a reference, and parts suppressed by configuration, with their children under them. In the intent views, a purchased row and an inseparable row carry the children they hold, in structured `all` and in `top`, even without `show_purchased_contents`. The parent’s quantity and the flat view stay without those children as items.

Every row, at every level, a row under another in `all` included, and a child under `group_children`:

- `depth`, or equivalent information about who the parent is (at `0808fcf59`, under `all`, the parent follows from the order and from `item`, and there are no identifiers),
- `components` — the identifiers of the definitions, below the first level as well,
- `each` at the first level too, so that the quantity column has a single field,
- `occurrences` — occurrence paths from the assembly being listed, for selection in the model and in the tree,
- `virtual`,
- `own_type` — whether the type is the occurrence’s type or the definition’s,
- `linked` — for the link root and for a component retained inside, distinguishing the two. The definition of both is read-only, under “Linked assembly and the lock”,
- `differs` — the columns in which the definitions of one row differ,
- `properties` below the first level as well.

The response also says which columns can be turned on (`columns_available`: custom properties and parameters). The `columns` parameter limits the computation of the heavy columns (mass) and determines the export order.

The column layout and the window’s last view need a place in the assembly file, and a command that saves the layout as one undo step. Item numbers in `assembly.item_numbers` are a different field.

The five types stay the single rule `classify` in `crates/doc/src/bom.rs`:

| Type | In the bill of materials |
|---|---|
| `normal` | its own row; in `flat` a subassembly with no bodies of its own has no row, and its parts are counted |
| `phantom` | no row of its own; what it holds is counted as if inserted in the parent; its own bodies, if there are any, get a row |
| `reference` | it is not counted, and nothing inside it is counted either |
| `purchased` | one row for the quantity and for the flat view; the contents preview is the glossary difference in point 1 |
| `inseparable` | one row for the quantity; in `flat` its purchased parts are added beside it; the contents preview is the same glossary difference |

A row has two quantity fields (`Row`): `count`, how many occurrences the row gathered in the whole assembly being listed, and `each`, how many fall to one parent row (`count / number of parents`). In `all` the JSON response is a flat list, because a nesting of 64 levels exceeds the JSON reader. Expressed quantity (`bom_quantity`) is pieces or a length at this commit. Mass, volume, and area in that expression are question 8.

## Gaps at `0808fcf59`

The rules above are the proposal. This list is only what that commit does not yet give them. A later commit can close a gap without changing a rule.

Already present, and used as-is: the three views `flat`, `all`, and `top`; `classify` and the five types; `count` and `each`; item numbers per view (`assembly.item_numbers`, `assembly.bom.renumber`, `assembly.bom.item.set`); both link kinds; a retained component’s refusal of `component.metadata.set` and the overwrite of its metadata on update; the parts list reading `assembly.bom`, with QTY taking `each` for pieces. Mass (`mass: true`) is computed from bodies, once per definition. `total_mass_g` is weighed from the model. A reference adds nothing. How a structured row shows that mass is question 10.

Missing for this proposal:

- An all-occurrences view. `levels: "all"` counts intent and skips a reference, a phantom with no bodies of its own, and suppressed parts.
- Children on a purchased row without `show_purchased_contents`, and children on an inseparable row in the structured view and at the top level. Purchased children appear only with that flag, and only in `all`. An inseparable row has no children in `all` or at the top level.
- On a nested row, `components` and `properties`. Also missing on every row: `each` at the first level, occurrence paths, `virtual`, `own_type`, `linked`, `differs`, and `depth` or another parent link. Also `columns_available`, and a `columns` argument for heavy columns and export order. Without definition identifiers a cell below the first level cannot be written (`row_json` in `crates/engine/src/cmd/bom.rs`, the contract from #1888).
- A place in the assembly file for the column layout, the saved widths, the last view, and “Show suppressed parts”, saved as one undo step.
- The window itself. `BomPanel` is a fixed eight-column table plus a form. Apply calls `component.metadata.set`, or `document.metadata.set` for the project row (`component` 0), and sends only fields changed since the row was opened. A click selects a row in the table and does not select the part in the model or the tree. The panel does not call `levels: "all"`, `show_purchased_contents`, `show_suppressed_parts`, `mass`, `assembly.bom.renumber`, or `assembly.bom.item.set`, and it does not store a column layout.
- A read-only link root, and a refusal of `occurrence.bom_type` on a retained occurrence. Both are the two behaviours under “Single owner of a linked definition”.
- A write lock while the source file is open in another tab or process.

## Open questions

Nothing in this section is a rule. The views, the purchased and inseparable preview, suppressed parts, the phantom, export, column widths, the link lock, writing a definition type, and the word “phantom” are rules in the sections above. Each item here is a question, with one suggested answer for the discussion to accept or replace.

1. **Grouping and “sub-parts in the row”.** The panel at `0808fcf59` switches `group_by` and `group_children`. The rules above do not mention them, and **Settings** is the choice of columns and of their order. Suggestion: `group_by: part_number` and `group_children: false` by default, both kept in **Settings** as a second, collapsed group, because without them a bill of materials of a screw with a washer changes its meaning. Question: does that group belong in **Settings**?

2. **A click on a row with many occurrences.** Selecting every path matches what the row counts, and a hundred screws means selecting a hundred things. Suggestion: select all of them, and when there are more than a threshold (still to be set; 50 is a sensible figure), select all of them and say in the status line how many there are, with no separate window.

3. **Dirty cells when the model changes from outside.** An undo, inserting a part, or a link update changes the bill of materials under the open window. Suggestion: a cell whose engine value is still what it was when the edit began stays bold. A cell whose engine value has changed gets a conflict state, and Save does not send it until the user chooses “Keep mine” or “Take the model’s”. The choice is explicit. The cell is not overwritten in silence, and the entry is not dropped in silence.

4. **One Save, and several undo steps.** At `0808fcf59` every `component.metadata.set` is its own undo. Suggestion for the first version: stay with that, because that is how the engine already works. One undo for a whole Save needs a new batch command, and it is a separate decision.

5. **Item numbers.** The engine can move numbers and can put a lock on one. It stores them in the file per view, and the parts list and the balloons use them. The window does not edit them. Suggestion: the number column in the intent views (flat, structured, top level) is editable (`assembly.bom.item.set`), with a lock in the cell, and “Renumber” is in **Settings**. An occupied number is allowed, and both rows show `duplicate`. The all-occurrences view does not store the numbers of the print: that view is there so a type can be seen and set back. Without numbers in the intent views, the print and the window drift apart at the first number entered by hand.

6. **The last view.** Suggestion: the window’s last view (flat, structured, top level, or all occurrences) is in the assembly file together with the column layout, so that a drawing and a model open the same one. The expansion state does not go into the file.

7. **The default layout for a new file.** Suggestion: Preferences hold the default layout of each view. “Set as default” in **Settings** copies the current layout there. A file that already has a layout does not follow the preferences.

8. **Computed quantity.** The piece column stays, and the computed quantity sits beside it, not only as a length. Still open: which units besides length are included, whether the structured view multiplies the result by the quantity relative to the parent, and what to show when the definitions in one row have different units. At `0808fcf59` the engine computes only pieces or millimetres in `bom_quantity`.

9. **The project row.** A project with no components inserted has one row, and its properties are the document’s properties. Suggestion: keep that row, write the part number through `document.metadata.set`, and leave the type and the virtual flag in italics. The panel at `0808fcf59` already calls `document.metadata.set` when `component` is 0. That write stays on `document.metadata.set`.

10. **The mass of a structured row.** In `all`, the engine weighs an assembly’s row together with everything it contains (`Holds::All`). The mass of such a row is not added to the masses of the children shown under it. Only the rows of one level add up. In the flat view and at the top level the rows add up to the assembly, because a row that stands for an assembly weighs what it holds apart from what the list shows beside it as rows of their own. Suggestion: the mass column, when it is on, shows the engine’s mass with no recomputation in the window, and with the tooltip “including contents” on an assembly’s row. The window does not total the mass from the rows.

11. **Press-in hardware.** The parts list can add rows for press-in nuts and pins (`press_in_hardware`). The window does not show them. Suggestion: outside the first version of the window. The parts list remains the only place that adds them.

12. **The bill of materials of a single subassembly.** `assembly.bom` accepts `component` and computes the bill of materials of that definition, not of the whole project. Suggestion: the first version of the window computes the project (source 0). An entry “Bill of materials of this component” in the tree’s menu is a separate step, and it uses the same window.

13. **Agreement with the parts list.** Both are to read `each` in the structured view. At `0808fcf59` the parts list does that, and the panel shows `count`. After the window changes, one drawing is worth checking: three assemblies of four details each, QTY 4 on the sheet, quantity 4 in the structured window, quantity 12 in the flat window.

14. **The word “BOM” on an icon.** Labels already follow the glossary: “bill of materials” in the window, “parts list” only on the sheet. Question: may an icon use “BOM” as the name of the command `assembly.bom`, and nowhere else?
