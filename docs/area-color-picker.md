# Area colour picker correction

The saturation/value field samples gamma-adjusted HSV, matching the conversion
used for mouse picking. The former four-corner, two-triangle gradient did not
represent those coordinates and showed colours different from the selection.
The hue strip is sampled using the same colour conversion.

The field has a fixed width independent of RGB text widths. Pointer down, drag
and release update the selection; dragging outside the field clamps its values.
The current-colour preview, copy and pipette actions, numeric channels and the
existing opacity control remain available.

Build manually from the repository root: `./scripts/build.ps1`.
Optional `-Verify` follows the current iteration (see `areas-reopen.md`).
`drag_matches_visible_colors_without_release_or_layout_jumps` remains a headless widget
regression covering displayed/selected colour agreement, updates before release,
stable geometry and retention after release. No automatic compile or test run
was performed for this change; Rust formatting and PowerShell parsing were checked.
