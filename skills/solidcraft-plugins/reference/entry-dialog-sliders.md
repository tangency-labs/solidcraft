# Entry-dialog number sliders

Opt in on a `number` property with `"x-solidcraft-widget": "slider"` and finite
`minimum` and `maximum` in ascending order:

```json
{"type":"number","minimum":0,"maximum":100,"default":20,"x-solidcraft-widget":"slider"}
```

The field uses the app's own slider. The value beside it can still be typed, and live
preview updates while the slider is dragged. Missing or invalid bounds keep the number
box and produce a manifest-check warning naming the field. Fields without the annotation
are unchanged.
