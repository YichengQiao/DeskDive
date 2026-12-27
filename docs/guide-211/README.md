# Guide annotation visibility

[Outline change](https://github.com/YichengQiao/DeskDive/commit/c90ea2d95824f26f22b3cf9dba34b276b298485e) · [Combined with hover clearing](https://github.com/YichengQiao/DeskDive/commit/50aa29f2eb14b87ffdde6b88630035176788c041) · [DeskDive issue 211](https://github.com/lymvista/DeskDive/issues/211)

![The same three toolbar targets with the default thin white outlines above and thicker amber outlines below](contrast211.png)

This synthetic toolbar uses the Windows build of DeskDive's offscreen renderer. Both rows use the same physical coordinates. Only the box, circle and arrow strokes change. The annotation text in each row identifies its style.

Both settings are optional and default to false. In the combined build, enable either or both in the existing UI section, then restart the session.

```toml
[ui]
guide_high_contrast = true
guide_clear_on_hover = true
```

The outline patch alone implements only the first setting. It uses a 3.5 px amber stroke over a 6.5 px dark stroke. The normal style uses a 1.5 px light stroke over a 3.5 px dark stroke. The hit region and shape coordinates are unchanged.

## Reproducing the checks

The files here are test fixtures for the preview branch. Copy the corresponding Rust file into the repository's tests directory before running each command. The sample writes to the path supplied in GUIDE211_SAMPLE.

```sh
GUIDE211_SAMPLE=contrast211.png cargo test --locked --test contrast211_sample
cargo test --locked --test contrast211_native -- guide211_contrast_mcp --exact --nocapture
cargo test --locked --test contrast211_combo -- guide211_native_mcp --exact --nocapture
```

The last two commands require Linux with xvfb-run and xauth. They sample a box edge and check repaint, append and clear on an isolated display. The combined check also moves a virtual pointer into the box to exercise hover clearing. No mouse or keyboard input is sent to the user's desktop.
