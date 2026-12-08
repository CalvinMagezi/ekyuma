# Snapshots decide visibility from attributes, not from layout

Until `ekyuma-layout` exists, `ekyuma-snapshot` hides what the `hidden` attribute, `aria-hidden`,
`type=hidden`, a closed `<dialog>` or an inline `display:none` or `visibility:hidden` hides. A rule in a
stylesheet or a class that hides an element is not applied, so the snapshot can show something a person
cannot see, and a page can place invisible controls the agent may click. The snapshot states this in its
`visibility` line. The fix is style resolution and layout (Stylo, Taffy), which `ROADMAP.md` schedules
after `v0.1.0`. Until then a target that depends on stylesheet-driven hiding is out of scope.
