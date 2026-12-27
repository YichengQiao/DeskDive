# Checking Windows HUD announcements in NVDA Speech Viewer

This manual example for [DeskDive #255](https://github.com/lymvista/DeskDive/issues/255)
uses the native overlay from v0.5.2. It calls `NativeOverlay::present_hud` directly.
It does not start MCP, capture the desktop, move the pointer or call a model.

1. On Windows, open NVDA's Tools menu and select Speech Viewer. Keep the pointer
   outside the viewer and give the terminal focus so the viewer keeps updating.
2. From this checkout, build the example and run it in PowerShell. The example
   draws a temporary HUD in an 800 by 600 area at the top left. Each run lasts
   about 11 seconds. Each process reads its own setting at startup.

```powershell
cargo build --locked --example annotation_speech
if ($LASTEXITCODE) { throw 'Build failed' }
$previous = $env:DESKDIVE_ANNOUNCE_ANNOTATIONS
try {
    foreach ($mode in @('1', '0', 'unset', '1')) {
        if ($mode -eq 'unset') {
            Remove-Item Env:DESKDIVE_ANNOUNCE_ANNOTATIONS -ErrorAction SilentlyContinue
        } else {
            $env:DESKDIVE_ANNOUNCE_ANNOTATIONS = $mode
        }
        Write-Host "Mode $mode"
        cargo run --quiet --locked --example annotation_speech
        if ($LASTEXITCODE) { throw 'Example failed' }
    }
} finally {
    $env:DESKDIVE_ANNOUNCE_ANNOTATIONS = $previous
}
```

3. Check **new** viewer entries for each run. Terminal output contains only frame
   numbers and counts. Ignore unrelated announcements.

| Frame | HUD action | Expected new label text with the setting enabled |
| --- | --- | --- |
| 1 | Start empty | None |
| 2 | Show one label | SaffronLark |
| 3 | Redraw it | None |
| 4 | Clear | None |
| 5 | Show two labels together | QuartzHeron, then VioletBirch |
| 6 | Redraw both | None |
| 7 | Replace both | AmberKite |
| 8 | Clear | None |

With `0` or no variable, the HUD still draws but none of the four labels should
appear in Speech Viewer. This checks announcement text on presentation.
It does not test audible output, mouse hover or the `overlay_annotate` RPC.
