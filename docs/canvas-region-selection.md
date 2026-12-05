# Canvas region selection

This step extends raykholo's Canvas to Sketch implementation with the selection
behaviour developed by CoolAlien999, with ChatGPT and ChatGPT Work assistance.
It builds on independent tolerances, coloured previews and resolution choices.

## Current draft behaviour

A plain click replaces the selection. Modifier-click appends a pick immediately,
including a repeat pick. The shared tolerance applies to every row, and new picks
inherit it. Row activation highlights a region without changing the tolerance.

## Interaction proposal pending maintainer approval

A plain click keeps existing regions: it activates a matching region or adds a
new source region. The shared selection toggle modifier adds an unselected region
or removes a matching region. Modifier interpretation comes from
`tool_modifiers::selection_click`, including the platform's primary modifier and
the existing Shift add-only selection preference. Trace Region does not create
its own replacement modifier policy or a new app preference.

Rows and numbered markers identify regions when masks overlap. Matching prefers
an explicitly picked marker, then the active region, then other regions in visual
priority order. New regions start at 20%; accepted regions retain their own
tolerances. Adjusting two accepted regions until their masks overlap does not
silently merge their identities.

This deliberately changes the old plain-click replacement behaviour and requires
a maintainer decision before readiness. The complete candidate's behaviour is
preserved for review; a legacy interaction option must not be claimed unless it
actually exists. Existing command inputs and saved sketch geometry are unchanged.

## Proposed source-region identity and queued work

In the proposed interaction, each pointer intent records its source, serial, optional marker target and focus
revision. Work resolves queued intents in click order against the selected image
grid, beside the native window thread. Regions match when each source seed lies
in the other's connected mask; nearby screen markers alone do not establish
identity. This allows a small, differently coloured region near an existing marker
to remain selectable.

A source change invalidates queued intents. A newer click or tolerance request
cannot accept an obsolete worker result as current. A newer explicit row focus
survives completion of an older add-only pick. The existing 64-region command
bound remains; removal is still allowed when that bound has been reached.

Transient selection and work state are not saved as a design-format extension.
The final result remains a normal sketch. Cancelling the card drops its result
receiver; completed background selection cannot reopen the tool or alter a design.

## Validation scope

The current draft is validated against historical replacement and addition, shared
tolerance, row activation, removal and command parameters. Tests for the separate
selection proposal exercise queued picks and matching helpers without enabling
that interaction in the live click route. Executed tests, native captures and
untested platforms are recorded in the PR description.
