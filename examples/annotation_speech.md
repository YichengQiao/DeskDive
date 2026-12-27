# Checking Windows HUD announcements in NVDA Speech Viewer

## Direct HUD check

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

## Check overlay_annotate over MCP

The [Rust example](annotation_mcp.rs) serves the standalone MCP protocol in
Guide mode. It uses a synthetic 1366 × 768 display at 100% scale, the native
Windows HUD in Russian and a top-right pill. It draws a temporary overlay.
The [Python client](annotation_mcp.py) needs only the standard library.
It does not capture the screen, move the pointer or send anything to a model.

Open NVDA Speech Viewer, then return focus to PowerShell. Run from the
repository root. Each pass starts a new server and takes about 11 seconds.
Keep the pointer outside the viewer.

```powershell
cargo build --locked --example annotation_mcp
if ($LASTEXITCODE) { throw 'Build failed' }
$target = (cargo metadata --format-version 1 --no-deps | ConvertFrom-Json).target_directory
$server = Join-Path $target 'debug/examples/annotation_mcp.exe'
$previous = $env:DESKDIVE_ANNOUNCE_ANNOTATIONS
try {
    foreach ($mode in @('1', '0', 'unset', '1')) {
        if ($mode -eq 'unset') {
            Remove-Item Env:DESKDIVE_ANNOUNCE_ANNOTATIONS -ErrorAction SilentlyContinue
        } else {
            $env:DESKDIVE_ANNOUNCE_ANNOTATIONS = $mode
        }
        Write-Host "Mode $mode"
        python -X utf8 examples/annotation_mcp.py $server
        if ($LASTEXITCODE) { throw 'MCP check failed' }
    }
} finally {
    $env:DESKDIVE_ANNOUNCE_ANNOTATIONS = $previous
}
```

Check the terminal for six `overlay_annotate` replies with status `executed`.
The first request uses the text and position from [#255](https://github.com/lymvista/DeskDive/issues/255).
Each draw is followed by a clear. With announcements enabled on v0.5.2,
check the new Speech Viewer entries against this sequence.

| RPC ID | Expected new label text |
| --- | --- |
| 3 | Overlay hint: test annotation |
| 5 | Лазурная птица, then Медный клён |
| 7 | Янтарный маяк |
| 4, 6, 8 | None on clear |

With the variable set to `0` or unset, all six requests should still succeed
without adding these labels to the viewer. The client checks RPC errors.
Use the viewer to check the text and order independently.

This exercises the MCP transport, controller and real HUD. It leaves packaged
CLI startup, live capture, audible output and mouse hover untested.
