# Windows annotation delivery probe

Run this opt-in check from the repository root in an x64 Visual Studio Developer PowerShell with an interactive desktop. The reader attaches to a transparent, non-activating test canvas by process and window ID. It caches an MSAA client before the first label, then compares the cached name with fresh reads and counts live-region notifications. Leave foreground focus unchanged while the probe runs.

```powershell
$dir = New-Item -ItemType Directory -Path (Join-Path $env:TEMP ([guid]::NewGuid().ToString()))
$oldReader = $env:DESKDIVE_MSAA_READER
$oldMode = $env:DESKDIVE_ANNOUNCE_ANNOTATIONS
try {
    $env:DESKDIVE_MSAA_READER = Join-Path $dir.FullName 'reader.exe'
    $obj = Join-Path $dir.FullName 'reader.obj'
    cl.exe /nologo /std:c++17 /EHsc /utf-8 /W4 /WX /DUNICODE /D_UNICODE tests/fixtures/msaa_reader.cpp "/Fe:$env:DESKDIVE_MSAA_READER" "/Fo:$obj"
    if ($LASTEXITCODE) { throw 'Reader build failed' }
    foreach ($mode in $null, '0', '1') {
        $env:DESKDIVE_ANNOUNCE_ANNOTATIONS = $mode
        cargo test --locked --lib -- cached_client_tracks_native_annotations --ignored --nocapture --test-threads=1
        if ($LASTEXITCODE) { throw 'MSAA check failed' }
    }
} finally {
    $env:DESKDIVE_MSAA_READER = $oldReader
    $env:DESKDIVE_ANNOUNCE_ANNOTATIONS = $oldMode
}
```

Each row records the event count, object ID (−4 for the client, 999 for no event), window and client names via both event and handle lookups, foreground hits, cached client name, and names read after event delivery. Names are synthetic indices only. Index 0 is empty, 2 is the replacement, and 4 is the three-label batch.

The test uses the Windows overlay's own annotation staging, draw and visibility methods with transparent pixels. It does not test MCP transport, glyph rendering or NVDA speech.
