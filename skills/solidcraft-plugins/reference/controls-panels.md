# Panels made of the app's own controls

A layout node may be a `controls` widget: a tree of the app's UI kit controls, with `ui_version` 2 or 3
(3 takes calls to the kit's functions). Its component targets `panel-plugin-v3`, or
`panel-dialog-plugin-v3` with a dialog hook. Return the manifest's panels from
`ui-provider-v3.describe`, with the tree's `root` node as JSON text in the `controls(json)` case; read it
from the plugin's own `plugin.json` at build time so the two stay the same. Spacing and key order don't
matter; any other difference is refused, including `1` against `1.0`. `set-data`, `clear-data` and
`show-panel` are imported from `ui-v2`. Set `min_host_version` to the first release with `ui-v3`; older
hosts refuse the plugin. With an earlier world the panel draws, but none of the plugin's entries run; `plugin check` warns.
Plugins without a `controls` panel need no change.
