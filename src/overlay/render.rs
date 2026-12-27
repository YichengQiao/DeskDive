//! Both native windows and the in-memory preview use premultiplied RGBA.

#[cfg(any(target_os = "macos", test))]
use cosmic_text::Cursor;
use cosmic_text::{
    Align, Attrs, Buffer, Color, Ellipsize, EllipsizeHeightLimit, FontSystem, Metrics, Shaping,
    SwashCache, Weight, Wrap,
};
use tiny_skia::{
    BlendMode, Color as SkColor, FillRule, GradientStop, LineCap, LineJoin, LinearGradient, Paint,
    Path, PathBuilder, Pixmap, Point, RadialGradient, SpreadMode, Stroke, Transform,
};

use super::*;
use crate::i18n::{I18nCatalog, MsgKey};

// Vibrant Electric Violet × Snow White × Obsidian Black HUD palette.
pub(super) const INK: Color = Color::rgb(17, 15, 28);
pub(super) const MUTED: Color = Color::rgb(94, 88, 118);
pub(super) const ACCENT: Color = Color::rgb(217, 78, 40);
pub(super) const OBSIDIAN: Color = Color::rgb(17, 15, 28);
pub(super) const PURE_WHITE: Color = Color::rgb(255, 255, 255);
const GLASS_GLOW: Color = Color::rgb(125, 211, 252);
const GLASS_LINE: Color = Color::rgb(248, 245, 255);
const SOFT_SHADOW: Color = Color::rgb(17, 15, 28);
const SURFACE_CHIP: Color = Color::rgba(253, 251, 255, 248);
const CHIP_RIM: Color = Color::rgb(168, 134, 248);
const COAL: Color = Color::rgb(20, 21, 24);
const CANVAS_STROKE: Color = Color::rgb(244, 241, 234);
pub(super) const AMBER: Color = Color::rgb(109, 40, 217);
const LIVE_AMBER_BG: Color = Color::rgb(245, 183, 49);
pub(super) const VIOLET_ACCENT: Color = Color::rgb(124, 58, 237);
pub(super) const VIOLET_DEEP: Color = Color::rgb(109, 40, 217);
pub(super) const PILL_TEXT_PT: f32 = 12.0;
pub(super) const PILL_FONT_SCALE: f32 = PILL_TEXT_PT / 14.0;
const VOICE_ACTIVE_BAR: Color = Color::rgb(232, 121, 249);
const EDITOR_MARK: Color = Color::rgb(147, 88, 252);
const EDITOR_CARET: Color = Color::rgb(124, 58, 237);
const CARD_BODY: Color = Color::rgb(252, 251, 255);
const CANCEL_BG: Color = Color::rgb(244, 242, 250);
const CANCEL_RIM: Color = Color::rgba(17, 15, 28, 44);
const ACTION_CHIP_BG: Color = Color::rgba(255, 255, 255, 232);
const ACTION_CHIP_RIM: Color = Color::rgba(17, 15, 28, 56);
const SCROLL_THUMB: Color = Color::rgba(104, 94, 138, 136);

// Font discovery scans the whole system. Share that immutable inventory
// between offscreen previews and the owner, keeping shaping caches local.
pub(super) fn font_system() -> FontSystem {
    static FONTS: std::sync::OnceLock<(String, cosmic_text::fontdb::Database)> =
        std::sync::OnceLock::new();
    let (locale, db) = FONTS.get_or_init(|| {
        let (locale, mut db) = FontSystem::new().into_locale_and_db();
        let families = if cfg!(target_os = "windows") {
            ["Segoe UI", "Arial"]
        } else if cfg!(target_os = "macos") {
            [".AppleSystemUIFont", "Helvetica Neue"]
        } else {
            ["Noto Sans", "DejaVu Sans"]
        };
        for name in families {
            if db
                .faces()
                .any(|f| f.families.iter().any(|(family, _)| family == name))
            {
                db.set_sans_serif_family(name);
                break;
            }
        }
        (locale, db)
    });
    FontSystem::new_with_locale_and_db(locale.clone(), db.clone())
}

fn line_path(a: (f32, f32), b: (f32, f32)) -> Option<Path> {
    let mut p = PathBuilder::new();
    p.move_to(a.0, a.1);
    p.line_to(b.0, b.1);
    p.finish()
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum OrbTone {
    Violet,
    Running,
    Paused,
    Muted,
    Stopped,
}

fn sk_color(r: u8, g: u8, b: u8, a: u8) -> SkColor {
    SkColor::from_rgba8(r, g, b, a)
}

/// Paint a rounded-squircle badge matching the DeskDive App icon:
/// deep indigo -> electric violet gradient tile with a snow-white cloud silhouette.
pub(super) fn draw_cloud_medallion(
    pixels: &mut Pixmap,
    cx: f32,
    cy: f32,
    radius: f32,
    s: f32,
    tone: OrbTone,
) {
    let tile_rect = Rect {
        x: (cx - radius).round() as i32,
        y: (cy - radius).round() as i32,
        width: (radius * 2.).round().max(1.) as u32,
        height: (radius * 2.).round().max(1.) as u32,
    };
    let Some(tile_path) = rounded(tile_rect, radius * 0.46) else {
        return;
    };
    let (tile_stops, glow_color, rim_color, cloud_top, cloud_bot) = match tone {
        OrbTone::Violet | OrbTone::Running => (
            [
                GradientStop::new(0.0, sk_color(20, 15, 38, 255)),
                GradientStop::new(0.55, sk_color(54, 24, 118, 255)),
                GradientStop::new(1.0, sk_color(109, 40, 217, 255)),
            ],
            sk_color(167, 139, 250, 92),
            Color::rgba(237, 233, 254, 118),
            sk_color(255, 255, 255, 255),
            sk_color(238, 230, 255, 255),
        ),
        OrbTone::Paused => (
            [
                GradientStop::new(0.0, sk_color(17, 15, 28, 255)),
                GradientStop::new(0.58, sk_color(38, 32, 62, 255)),
                GradientStop::new(1.0, sk_color(68, 58, 102, 255)),
            ],
            sk_color(148, 134, 198, 62),
            Color::rgba(237, 233, 254, 96),
            sk_color(255, 255, 255, 255),
            sk_color(236, 233, 246, 255),
        ),
        OrbTone::Muted | OrbTone::Stopped => (
            [
                GradientStop::new(0.0, sk_color(236, 234, 246, 255)),
                GradientStop::new(0.6, sk_color(219, 214, 236, 255)),
                GradientStop::new(1.0, sk_color(202, 196, 224, 255)),
            ],
            sk_color(255, 255, 255, 50),
            Color::rgba(94, 88, 118, 108),
            sk_color(255, 255, 255, 255),
            sk_color(246, 244, 252, 255),
        ),
    };

    // Diagonal obsidian-indigo -> electric-violet squircle background.
    if let Some(shader) = LinearGradient::new(
        Point::from_xy(cx - radius, cy - radius),
        Point::from_xy(cx + radius, cy + radius),
        tile_stops.to_vec(),
        SpreadMode::Pad,
        Transform::identity(),
    ) {
        let p = Paint {
            shader,
            anti_alias: true,
            ..Default::default()
        };
        pixels.fill_path(
            &tile_path,
            &p,
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    } else {
        fill(pixels, &tile_path, VIOLET_DEEP);
    }

    // Soft ambient radial violet aura behind the cloud.
    if let Some(shader) = RadialGradient::new(
        Point::from_xy(cx, cy - radius * 0.04),
        0.0,
        Point::from_xy(cx, cy),
        radius * 0.92,
        vec![
            GradientStop::new(0.0, glow_color),
            GradientStop::new(1.0, sk_color(109, 40, 217, 0)),
        ],
        SpreadMode::Pad,
        Transform::identity(),
    ) {
        let mut p = Paint {
            shader,
            anti_alias: true,
            ..Default::default()
        };
        p.blend_mode = BlendMode::SourceOver;
        pixels.fill_path(
            &tile_path,
            &p,
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }

    // Sculpted cloud silhouette matching DeskDive.app's AppIcon.
    let draw_cloud = |pixels: &mut Pixmap, ox: f32, oy: f32, paint: &Paint<'_>| {
        let circles = [
            (0.0_f32, -0.15_f32, 0.36_f32),
            (-0.31, 0.06, 0.27),
            (0.31, 0.06, 0.27),
            (-0.16, 0.14, 0.25),
            (0.16, 0.14, 0.25),
        ];
        for (dx, dy, cr) in circles {
            if let Some(path) =
                PathBuilder::from_circle(cx + ox + dx * radius, cy + oy + dy * radius, cr * radius)
            {
                pixels.fill_path(&path, paint, FillRule::Winding, Transform::identity(), None);
            }
        }
        let base = Rect {
            x: (cx + ox - 0.39 * radius).round() as i32,
            y: (cy + oy + 0.06 * radius).round() as i32,
            width: (0.78 * radius).round().max(1.) as u32,
            height: (0.33 * radius).round().max(1.) as u32,
        };
        if let Some(path) = rounded(base, 0.14 * radius) {
            pixels.fill_path(&path, paint, FillRule::Winding, Transform::identity(), None);
        }
    };

    // Subtle grounding shadow beneath the snow-white cloud.
    let shadow_paint = paint(Color::rgba(20, 12, 48, 72));
    draw_cloud(pixels, 0.0, 0.06 * radius, &shadow_paint);

    // Luminous snow-white -> pale-orchid cloud fill.
    if let Some(shader) = LinearGradient::new(
        Point::from_xy(cx, cy - 0.50 * radius),
        Point::from_xy(cx, cy + 0.42 * radius),
        vec![
            GradientStop::new(0.0, cloud_top),
            GradientStop::new(1.0, cloud_bot),
        ],
        SpreadMode::Pad,
        Transform::identity(),
    ) {
        let cloud_paint = Paint {
            shader,
            anti_alias: true,
            ..Default::default()
        };
        draw_cloud(pixels, 0.0, 0.0, &cloud_paint);
    } else {
        let cloud_paint = paint(PURE_WHITE);
        draw_cloud(pixels, 0.0, 0.0, &cloud_paint);
    }

    // Crisp glass rim border around the squircle tile.
    stroke(pixels, &tile_path, rim_color, (0.85 * s).max(0.85));
}

/// Paint a sleek satin obsidian-black capsule for Stop controls.
pub(super) fn fill_stop_pill(pixels: &mut Pixmap, rect: Rect, path: &Path, s: f32) {
    if let Some(shader) = LinearGradient::new(
        Point::from_xy(rect.x as f32, rect.y as f32),
        Point::from_xy(rect.x as f32, (rect.y + rect.height as i32) as f32),
        vec![
            GradientStop::new(0.0, sk_color(34, 30, 52, 255)),
            GradientStop::new(1.0, sk_color(14, 12, 22, 255)),
        ],
        SpreadMode::Pad,
        Transform::identity(),
    ) {
        let grad = Paint {
            shader,
            anti_alias: true,
            ..Default::default()
        };
        pixels.fill_path(path, &grad, FillRule::Winding, Transform::identity(), None);
    } else {
        fill(pixels, path, OBSIDIAN);
    }
    stroke(
        pixels,
        path,
        Color::rgba(255, 255, 255, 42),
        (0.9 * s).max(0.85),
    );
}

/// Paint a vibrant electric-violet gradient button for active Voice, Resume, and Confirm controls.
pub(super) fn fill_violet_cta(pixels: &mut Pixmap, rect: Rect, path: &Path, s: f32) {
    if let Some(shader) = LinearGradient::new(
        Point::from_xy(rect.x as f32, rect.y as f32),
        Point::from_xy(
            (rect.x + rect.width as i32) as f32,
            (rect.y + rect.height as i32) as f32,
        ),
        vec![
            GradientStop::new(0.0, sk_color(168, 85, 247, 255)),
            GradientStop::new(0.55, sk_color(124, 58, 237, 255)),
            GradientStop::new(1.0, sk_color(109, 40, 217, 255)),
        ],
        SpreadMode::Pad,
        Transform::identity(),
    ) {
        let grad = Paint {
            shader,
            anti_alias: true,
            ..Default::default()
        };
        pixels.fill_path(path, &grad, FillRule::Winding, Transform::identity(), None);
    } else {
        fill(pixels, path, VIOLET_ACCENT);
    }
    stroke(
        pixels,
        path,
        Color::rgba(255, 255, 255, 86),
        (1. * s).max(0.9),
    );
}

/// Draw the crisp electric-violet dive emblem inside the snow-white cloud icon.
pub(super) fn draw_ready_emblem(pixels: &mut Pixmap, cx: f32, cy: f32, r: f32, s: f32) {
    let wy = cy + r * 0.08;
    let mut pb = PathBuilder::new();
    pb.move_to(cx - r * 0.17, wy - r * 0.18);
    pb.line_to(cx + r * 0.23, wy - r * 0.01);
    pb.line_to(cx + r * 0.02, wy + r * 0.06);
    pb.line_to(cx - r * 0.06, wy + r * 0.24);
    pb.close();
    if let Some(path) = pb.finish() {
        fill(pixels, &path, VIOLET_DEEP);
        stroke(pixels, &path, VIOLET_ACCENT, (0.8 * s).max(0.7));
    }
}

fn fill_shell_interior(
    pixels: &mut Pixmap,
    inner: &Path,
    height: u32,
    s: f32,
    opacity: u8,
    uniform_body: bool,
    ambient_orb: Option<(f32, f32, f32)>,
) {
    if uniform_body {
        fill(
            pixels,
            inner,
            Color::rgba(CARD_BODY.r(), CARD_BODY.g(), CARD_BODY.b(), opacity),
        );
    } else if let Some(shader) = LinearGradient::new(
        Point::from_xy(0., 0.),
        Point::from_xy(0., height as f32),
        vec![
            GradientStop::new(0.0, sk_color(255, 255, 255, opacity)),
            GradientStop::new(0.50, sk_color(250, 248, 255, opacity)),
            GradientStop::new(1.0, sk_color(241, 235, 255, opacity)),
        ],
        SpreadMode::Pad,
        Transform::identity(),
    ) {
        let paint = Paint {
            shader,
            anti_alias: true,
            ..Default::default()
        };
        pixels.fill_path(
            inner,
            &paint,
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    } else {
        fill(
            pixels,
            inner,
            Color::rgba(CARD_BODY.r(), CARD_BODY.g(), CARD_BODY.b(), opacity),
        );
    }

    // Vibrant orchid-violet atmospheric glow composited with SourceAtop so interior alpha stays exact.
    if let Some((gx, gy, gr)) = ambient_orb
        && let Some(shader) = RadialGradient::new(
            Point::from_xy(gx, gy),
            0.0,
            Point::from_xy(gx, gy),
            gr,
            vec![
                GradientStop::new(0.0, sk_color(168, 85, 247, 52)),
                GradientStop::new(0.52, sk_color(124, 58, 237, 20)),
                GradientStop::new(1.0, sk_color(124, 58, 237, 0)),
            ],
            SpreadMode::Pad,
            Transform::identity(),
        )
    {
        let paint = Paint {
            shader,
            blend_mode: BlendMode::SourceAtop,
            anti_alias: true,
            ..Default::default()
        };
        pixels.fill_path(
            inner,
            &paint,
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }

    // Crisp specular glass inner highlight rim (SourceAtop preserves exact destination opacity).
    if let Some(shader) = LinearGradient::new(
        Point::from_xy(0., 0.),
        Point::from_xy(0., (height as f32).min(64. * s)),
        vec![
            GradientStop::new(0.0, sk_color(255, 255, 255, 235)),
            GradientStop::new(0.45, sk_color(255, 255, 255, 110)),
            GradientStop::new(1.0, sk_color(255, 255, 255, 28)),
        ],
        SpreadMode::Pad,
        Transform::identity(),
    ) {
        let paint = Paint {
            shader,
            blend_mode: BlendMode::SourceAtop,
            anti_alias: true,
            ..Default::default()
        };
        let style = Stroke {
            width: (1.5 * s).max(1.2),
            ..Default::default()
        };
        pixels.stroke_path(inner, &paint, &style, Transform::identity(), None);
    }
}

fn draw_shell_rim(pixels: &mut Pixmap, outer: &Path, inner: &Path, height: u32) {
    let mut rim = PathBuilder::new();
    rim.push_path(outer);
    rim.push_path(inner);
    let Some(rim_path) = rim.finish() else {
        return;
    };
    let rim_paint = if let Some(shader) = LinearGradient::new(
        Point::from_xy(0., 0.),
        Point::from_xy(0., height as f32),
        vec![
            GradientStop::new(0.0, sk_color(204, 178, 255, 255)),
            GradientStop::new(0.5, sk_color(162, 118, 254, 255)),
            GradientStop::new(1.0, sk_color(128, 76, 246, 255)),
        ],
        SpreadMode::Pad,
        Transform::identity(),
    ) {
        Paint {
            shader,
            anti_alias: true,
            ..Default::default()
        }
    } else {
        paint(CHIP_RIM)
    };
    pixels.fill_path(
        &rim_path,
        &rim_paint,
        FillRule::EvenOdd,
        Transform::identity(),
        None,
    );
}

pub(super) fn face(pixels: &mut Pixmap, radius_px: u32, s: f32, opacity: u8) {
    face_styled(
        pixels,
        radius_px,
        s,
        opacity,
        false,
        Some((42. * s, 32. * s, 110. * s)),
    );
}

pub(super) fn face_styled(
    pixels: &mut Pixmap,
    radius_px: u32,
    s: f32,
    opacity: u8,
    uniform_body: bool,
    ambient_orb: Option<(f32, f32, f32)>,
) {
    let b = Rect {
        x: 0,
        y: 0,
        width: pixels.width(),
        height: pixels.height(),
    };
    let edge = (0.75 * s).round().max(1.) as u32;
    let Some(outer) = rounded(b, radius_px as f32) else {
        return;
    };
    let Some(inner) = rounded(inset(b, edge, edge), radius_px.saturating_sub(edge) as f32) else {
        return;
    };
    draw_shell_rim(pixels, &outer, &inner, b.height);
    fill_shell_interior(
        pixels,
        &inner,
        b.height,
        s,
        opacity,
        uniform_body,
        ambient_orb,
    );
}

pub(super) fn label_size(
    fonts: &mut FontSystem,
    text: &str,
    s: f32,
    area: Rect,
    index: bool,
) -> (u32, u32) {
    let px = |n: f32| (n * s).round() as u32;
    let (pad, min, weight) = if index {
        (px(8.), px(28.), Weight::BOLD)
    } else {
        (px(10.), px(32.), Weight::NORMAL)
    };
    let natural = if index {
        measure_text(fonts, text, None, s, weight).0
    } else {
        crate::i18n::measure_width(fonts, text, 14. * s).ceil() as u32
    };
    let w = (natural + pad * 2).max(min).min(px(320.)).min(area.width);
    let (_, h) = measure_text(
        fonts,
        text,
        Some(w.saturating_sub(pad * 2).max(1)),
        s,
        weight,
    );
    (w, (h + px(8.)).max(min).min(area.height))
}

pub struct RenderedScene {
    pub canvas: Pixmap,
    pub pill: Pixmap,
    pub layout: PillLayout,
}

impl Scene {
    pub(super) fn apply_layer(&mut self, layer: &AnnotationLayer) {
        // NormalizedRect::resolve already produces an absolute Box. Only
        // points still need the original (possibly signed) reference frame.
        self.bounds = layer.source_bounds;
        if self.shapes != layer.shapes {
            self.shapes.clone_from(&layer.shapes);
        }
    }
}

impl HudContext {
    pub(super) fn source_topology(&self) -> Option<u64> {
        self.annotations
            .as_ref()
            .and_then(|layer| layer.topology_revision)
            .or_else(|| {
                self.pointer_hint
                    .as_ref()
                    .map(|hint| hint.topology_revision)
            })
    }
}

pub(super) struct Renderer {
    pub(super) fonts: FontSystem,
    cache: SwashCache,
    pub(super) displays: Vec<crate::desktop::MonitorInfo>,
    recording_type: Option<RecordingType>,
}

#[cfg(any(target_os = "macos", test))]
pub(super) struct EditorRanges {
    pub marked: std::ops::Range<usize>,
    pub selected: std::ops::Range<usize>,
}

// editor_draft, pill and draw_update run consecutively on the same HUD worker.
// Pass only the ranges and the resulting pixel bounds, never the draft itself.
#[cfg(any(target_os = "macos", test))]
thread_local! {
    pub(super) static EDITOR_RANGES: std::cell::Cell<Option<EditorRanges>> = const { std::cell::Cell::new(None) };
    pub(super) static CANDIDATE: std::cell::Cell<Option<Rect>> = const { std::cell::Cell::new(None) };
}

#[derive(Clone, Copy)]
struct RecordingType {
    scale: f32,
    label: &'static str,
    label_width: u32,
    digit: f32,
    colon: f32,
}

impl RecordingType {
    fn measure(fonts: &mut FontSystem, scale: f32, label: &'static str) -> Self {
        let size = scale * 12. / 14.;
        let label_width = measure_text(fonts, label, None, size, Weight::SEMIBOLD).0;
        // Reserve the 00:00 run once. Some system sans faces have proportional
        // figures, so give every digit the widest advance in that face.
        let sample = wrap_text(fonts, "00:00\n0123456789\n:", None, size, Weight::MEDIUM);
        let mut runs = sample.layout_runs();
        let width = runs.next().map_or(0., |run| run.line_w);
        let digits = runs.next().into_iter().flat_map(|run| run.glyphs);
        let colon = runs.next().map_or(0., |run| run.line_w);
        let digit = digits.fold((width - colon) / 4., |w, g| w.max(g.w));
        Self {
            scale,
            label,
            label_width,
            digit,
            colon,
        }
    }
}

fn paint(color: Color) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color_rgba8(color.r(), color.g(), color.b(), color.a());
    paint
}

pub(super) fn stroke(pixels: &mut Pixmap, path: &Path, color: Color, width: f32) {
    let stroke = Stroke {
        width,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Default::default()
    };
    pixels.stroke_path(path, &paint(color), &stroke, Transform::identity(), None);
}

fn outline(canvas: &mut Pixmap, path: &Path) {
    stroke(canvas, path, alpha(COAL, 0.9), 3.5);
    stroke(canvas, path, CANVAS_STROKE, 1.5);
}

pub(super) fn fill(pixels: &mut Pixmap, path: &Path, color: Color) {
    pixels.fill_path(
        path,
        &paint(color),
        FillRule::Winding,
        Transform::identity(),
        None,
    );
}

pub(super) fn rounded(b: Rect, radius: f32) -> Option<Path> {
    let (x, y, w, h) = (b.x as f32, b.y as f32, b.width as f32, b.height as f32);
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let r = radius.min(w.min(h) * 0.5);
    let mut p = PathBuilder::new();
    let d = r * 0.44771525;
    p.move_to(x + r, y);
    p.line_to(x + w - r, y);
    p.cubic_to(x + w - d, y, x + w, y + d, x + w, y + r);
    p.line_to(x + w, y + h - r);
    p.cubic_to(x + w, y + h - d, x + w - d, y + h, x + w - r, y + h);
    p.line_to(x + r, y + h);
    p.cubic_to(x + d, y + h, x, y + h - d, x, y + h - r);
    p.line_to(x, y + r);
    p.cubic_to(x, y + d, x + d, y, x + r, y);
    p.close();
    p.finish()
}

fn inset(b: Rect, dx: u32, dy: u32) -> Rect {
    Rect {
        x: b.x.saturating_add_unsigned(dx),
        y: b.y.saturating_add_unsigned(dy),
        width: b.width.saturating_sub(2 * dx),
        height: b.height.saturating_sub(2 * dy),
    }
}

pub(super) fn raster(bounds: Rect) -> Result<Pixmap, OverlayError> {
    Pixmap::new(bounds.width, bounds.height)
        .ok_or_else(|| OverlayError::Backend(format!("pixmap {bounds:?}")))
}

fn arrow(a: (f32, f32), b: (f32, f32), scale: f32) -> Option<Path> {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len = dx.hypot(dy);
    if len < 1.0 {
        return PathBuilder::from_circle(a.0, a.1, 2.0);
    }
    let (ux, uy) = (dx / len, dy / len);
    let head = (0.42 * len).min(14.0 * scale);
    let mut p = PathBuilder::new();
    p.move_to(a.0, a.1);
    p.line_to(b.0, b.1);
    for side in [-0.55, 0.55] {
        p.move_to(b.0, b.1);
        p.line_to(b.0 - head * (ux + side * uy), b.1 - head * (uy - side * ux));
    }
    p.finish()
}

/// Source-over compositing into the premultiplied tiny-skia byte buffer.
pub(super) fn draw_text(
    (fonts, cache): (&mut FontSystem, &mut SwashCache),
    pixels: &mut Pixmap,
    b: Rect,
    text: &str,
    color: Color,
    style: (f32, Weight, Align),
    keep_end: bool,
) -> i32 {
    if b.width == 0 || b.height == 0 || text.is_empty() {
        return 0;
    }
    let (size, weight, align) = style;
    let mut buffer = Buffer::new_empty(Metrics::new(size, b.height as f32));
    buffer.set_size(Some(b.width as f32), Some(b.height as f32));
    buffer.set_wrap(Wrap::None);
    let limit = EllipsizeHeightLimit::Lines(1);
    buffer.set_ellipsize(if keep_end {
        Ellipsize::Start(limit)
    } else {
        Ellipsize::End(limit)
    });
    buffer.set_text(
        text.lines().next().unwrap_or_default(),
        &Attrs::new().weight(weight),
        Shaping::Advanced,
        Some(align),
    );
    buffer.shape_until_scroll(fonts, false);
    let width = buffer
        .layout_runs()
        .next()
        .map_or(0, |r| r.line_w.ceil() as i32);
    draw_buffer((fonts, cache), pixels, b, color, &mut buffer);
    width
}

// Keep shaping, clipping and wheel steps on the same pixel grid at fractional DPI.
pub(super) fn line_height(scale: f32) -> u32 {
    ((20. * scale).round() as u32).max(1)
}

fn wrap_text(
    fonts: &mut FontSystem,
    text: &str,
    width: Option<u32>,
    scale: f32,
    weight: Weight,
) -> Buffer {
    let mut buffer = Buffer::new_empty(Metrics::new(14. * scale, line_height(scale) as f32));
    buffer.set_size(width.map(|value| value as f32), None);
    buffer.set_wrap(Wrap::WordOrGlyph);
    buffer.set_text(
        text,
        &Attrs::new().weight(weight),
        Shaping::Advanced,
        Some(Align::Left),
    );
    buffer.shape_until_scroll(fonts, false);
    buffer
}

pub(super) fn measure_text(
    fonts: &mut FontSystem,
    text: &str,
    width: Option<u32>,
    scale: f32,
    weight: Weight,
) -> (u32, u32) {
    wrap_text(fonts, text, width, scale, weight)
        .layout_runs()
        .fold((0, 0), |(w, _), r| {
            (
                w.max(r.line_w.ceil() as u32),
                (r.line_top + r.line_height).ceil() as u32,
            )
        })
}

pub(super) fn draw_buffer(
    (fonts, cache): (&mut FontSystem, &mut SwashCache),
    pixels: &mut Pixmap,
    b: Rect,
    color: Color,
    buffer: &mut Buffer,
) {
    let (pw, ph) = (pixels.width() as i32, pixels.height() as i32);
    let dst = pixels.data_mut();
    // cosmic-text's draw callback reports unscrolled glyph coordinates.
    let left = buffer.scroll().horizontal.round() as i32;
    buffer.draw(fonts, cache, color, |x, y, w, h, c| {
        let x = x - left;
        for py in y..y + h as i32 {
            for px in x..x + w as i32 {
                let (dx, dy) = (b.x + px, b.y + py);
                if px < 0
                    || py < 0
                    || px >= b.width as i32
                    || py >= b.height as i32
                    || !(0..pw).contains(&dx)
                    || !(0..ph).contains(&dy)
                {
                    continue;
                }
                let i = 4 * (dy as usize * pw as usize + dx as usize);
                let alpha = u32::from(c.a());
                for (d, s) in dst[i..i + 4].iter_mut().zip([c.r(), c.g(), c.b(), 255]) {
                    *d = ((u32::from(s) * alpha + u32::from(*d) * (255 - alpha) + 127) / 255) as u8;
                }
            }
        }
    });
}

impl Renderer {
    pub(super) fn new() -> Self {
        Self {
            fonts: font_system(),
            cache: SwashCache::new(),
            displays: vec![],
            recording_type: None,
        }
    }

    fn text(
        &mut self,
        pixels: &mut Pixmap,
        b: Rect,
        text: &str,
        color: Color,
        style: (f32, Weight, Align),
        keep_end: bool,
    ) -> i32 {
        draw_text(
            (&mut self.fonts, &mut self.cache),
            pixels,
            b,
            text,
            color,
            style,
            keep_end,
        )
    }

    fn editor(
        &mut self,
        pixels: &mut Pixmap,
        field: Rect,
        text: &str,
        placeholder: &str,
        scale: f32,
    ) {
        let style = (14. * scale, Weight::NORMAL, Align::Left);
        if text.is_empty() {
            self.text(pixels, field, placeholder, MUTED, style, false);
        }
        #[cfg(any(target_os = "macos", test))]
        if let Some(ranges) = EDITOR_RANGES.take() {
            CANDIDATE.set(Some(self.composition(pixels, field, text, ranges, scale)));
            return;
        }
        let width = self.text(pixels, field, text, INK, style, true);
        let caret = field.x + width.min(field.width as i32);
        let y = field.y as f32 + field.height as f32 / 2.;
        if let Some(cursor) =
            tiny_skia::Rect::from_xywh(caret as f32, y - 9. * scale, 1.5 * scale, 18. * scale)
        {
            pixels.fill_rect(cursor, &paint(EDITOR_CARET), Transform::identity(), None);
        }
    }

    #[cfg(any(target_os = "macos", test))]
    fn composition(
        &mut self,
        pixels: &mut Pixmap,
        field: Rect,
        text: &str,
        ranges: EditorRanges,
        scale: f32,
    ) -> Rect {
        let mut buffer = Buffer::new_empty(Metrics::new(14. * scale, field.height as f32));
        buffer.set_wrap(Wrap::None);
        buffer.set_text(text, &Attrs::new(), Shaping::Advanced, Some(Align::Left));
        buffer.shape_until_scroll(&mut self.fonts, false);
        let run = buffer.layout_runs().next();
        let position = |index| {
            run.as_ref()
                .and_then(|r| r.cursor_position(&Cursor::new(0, index)))
                .unwrap_or_default()
                .round() as i32
        };
        let start = position(ranges.selected.start);
        let end = position(ranges.selected.end);
        let thickness = (1.5 * scale).round().max(1.) as u32;
        let width = field.width.saturating_sub(thickness) as i32;
        // Keep the entire mark visible when it fits, then prefer the selection
        // and finally the insertion edge when either is wider than the field.
        let right = if ranges.marked.is_empty() {
            start.max(end)
        } else {
            position(ranges.marked.start).max(position(ranges.marked.end))
        };
        let scroll = (right - width).min(start.min(end)).max(end - width).max(0);
        let local = |x: i32| field.x + (x - scroll).clamp(0, width);
        let height = ((18. * scale).round() as u32).min(field.height);
        let y = field.y + ((field.height - height) / 2) as i32;
        let selection = Rect {
            x: local(start.min(end)),
            y,
            width: local(start).abs_diff(local(end)),
            height,
        };
        let mut bar = |x: i32, y: i32, w: u32, h: u32, color| {
            if let Some(b) = tiny_skia::Rect::from_xywh(x as f32, y as f32, w as f32, h as f32) {
                pixels.fill_rect(b, &paint(color), Transform::identity(), None);
            }
        };
        if let Some(run) = run {
            for (range, top, h, color) in [
                (ranges.selected, y, height, alpha(EDITOR_MARK, 0.24)),
                (
                    ranges.marked,
                    y + height as i32,
                    scale.ceil() as u32,
                    EDITOR_MARK,
                ),
            ] {
                if !range.is_empty() {
                    for (x, w) in
                        run.highlight(Cursor::new(0, range.start), Cursor::new(0, range.end))
                    {
                        let left = local(x.round() as i32);
                        let right = local((x + w).round() as i32);
                        bar(left, top, left.abs_diff(right), h, color);
                    }
                }
            }
        }
        bar(
            local(end),
            y,
            thickness.min(field.width),
            height,
            EDITOR_CARET,
        );
        let mut offset = buffer.scroll();
        offset.horizontal = scroll as f32;
        buffer.set_scroll(offset);
        draw_buffer(
            (&mut self.fonts, &mut self.cache),
            pixels,
            field,
            INK,
            &mut buffer,
        );
        selection
    }

    #[cfg(test)]
    pub(super) fn render(
        &mut self,
        scene: &Scene,
        workspace: Rect,
        dock: Rect,
        presentation: &HudPresentation,
        top_offset: u32,
    ) -> Result<RenderedScene, OverlayError> {
        let layout = PillLayout::live_with_fonts(
            scene,
            dock,
            HudOptions {
                top_offset,
                ..Default::default()
            },
            presentation,
            &mut self.fonts,
        );
        let canvas = self.annotations(scene, workspace, presentation, layout.scale)?;
        let pill = self.pill(&scene.pill, &layout, "", None)?;
        Ok(RenderedScene {
            canvas,
            pill,
            layout,
        })
    }

    fn scale_at(&self, (x, y): (i32, i32), fallback: f32) -> f32 {
        self.displays
            .iter()
            .find(|m| m.bounds.contains(x, y))
            .map_or(fallback, |m| (m.scale_factor as f32).clamp(0.5, 3.))
    }

    // Physical displays need not tile their bounding rectangle. Only clear
    // scanline spans in gaps that a new path could have crossed.
    fn clip_outputs(&self, pixels: &mut Pixmap, workspace: Rect, damage: &[Rect]) {
        if self.displays.len() < 2 {
            return;
        }
        let stride = pixels.width() as usize;
        for rect in damage {
            let end = rect.x as usize + rect.width as usize;
            for row in rect.y as usize..rect.y as usize + rect.height as usize {
                let y = workspace.y + row as i32;
                let mut x = rect.x as usize;
                for m in &self.displays {
                    if !m.bounds.contains(m.bounds.x, y) {
                        continue;
                    }
                    let left = (m.bounds.x - workspace.x).max(0) as usize;
                    if left > x {
                        pixels.pixels_mut()[row * stride + x..row * stride + left.min(end)]
                            .fill(tiny_skia::PremultipliedColorU8::TRANSPARENT);
                    }
                    x = x.max(left + m.bounds.width as usize);
                    if x >= end {
                        break;
                    }
                }
                if x < end {
                    pixels.pixels_mut()[row * stride + x..row * stride + end]
                        .fill(tiny_skia::PremultipliedColorU8::TRANSPARENT);
                }
            }
        }
    }

    fn area(&self, workspace: Rect, (x, y): (i32, i32)) -> Rect {
        let b = self
            .displays
            .iter()
            .find(|m| m.bounds.contains(x, y))
            .map_or(workspace, |m| m.bounds);
        let b = layout::intersection(b, workspace).unwrap_or(workspace);
        Rect {
            x: b.x - workspace.x,
            y: b.y - workspace.y,
            ..b
        }
    }

    fn marker(
        &mut self,
        marks: &mut Marks<'_>,
        workspace: Rect,
        point: (i32, i32),
        text: &str,
        color: Color,
        occupied: &mut Vec<Rect>,
    ) {
        let s = marks.scale;
        let area = self.area(workspace, point);
        let (width, height) = label_size(&mut self.fonts, text, s, area, true);
        let x = point.0 - workspace.x;
        let y = point.1 - workspace.y;
        let (w, h) = (width as i32, height as i32);
        let gap = (27. * s).round() as i32;
        let candidates = [
            (x - w / 2, y - h - gap),
            (x - w / 2, y + gap),
            (x + gap, y - h / 2),
            (x - w - gap, y - h / 2),
        ];
        let position = |(x, y): (i32, i32)| Rect {
            x: x.clamp(area.x, area.x + (area.width - width) as i32),
            y: y.clamp(area.y, area.y + (area.height - height) as i32),
            width,
            height,
        };
        let b = candidates
            .into_iter()
            .map(position)
            .find(|b| {
                !b.contains(x, y)
                    && !occupied
                        .iter()
                        .any(|r| layout::intersection(*b, *r).is_some())
            })
            .unwrap_or_else(|| position(candidates[0]));
        occupied.push(b);
        if let Some(path) = rounded(b, height as f32 * 0.5) {
            marks.mark(&path, 2.);
            fill(marks.pixels, &path, SURFACE_CHIP);
            stroke(marks.pixels, &path, color, 1.5 * s);
            self.wrapped(
                marks.pixels,
                inset(b, (8. * s).round() as u32, 0),
                text,
                s,
                Weight::BOLD,
                Align::Center,
            );
        }
    }

    fn previews(
        &mut self,
        canvas: &mut Pixmap,
        workspace: Rect,
        steps: &[ConfirmPreview],
        scale: f32,
        numbered: bool,
    ) {
        let local = |(x, y): (i32, i32)| {
            (
                (x - workspace.x) as f32 + 0.5,
                (y - workspace.y) as f32 + 0.5,
            )
        };
        let ends = |step: &ConfirmPreview| match step.geometry {
            PreviewGeometry::Target(t) => (t.point, t.point),
            PreviewGeometry::Drag { from, to } => (from, to),
        };
        for pair in steps.windows(2) {
            let from = local(ends(&pair[0]).1);
            let to = local(ends(&pair[1]).0);
            if let Some(path) = line_path(from, to) {
                let mut style = Stroke {
                    dash: tiny_skia::StrokeDash::new(vec![5. * scale, 4. * scale], 0.),
                    ..Default::default()
                };
                for (width, color) in [(3.5, alpha(COAL, 0.9)), (1.5, ACCENT)] {
                    style.width = width * scale;
                    canvas.stroke_path(&path, &paint(color), &style, Transform::identity(), None);
                }
            }
        }
        let mut marks = Marks {
            pixels: canvas,
            damage: vec![],
            scale,
        };
        let mut occupied = Vec::new();
        for step in steps {
            let scale = self.scale_at(ends(step).1, scale);
            marks.scale = scale;
            let mut draw = |path: Option<Path>, width: f32| {
                if let Some(path) = path {
                    stroke(marks.pixels, &path, alpha(COAL, 0.9), (width + 2.) * scale);
                    stroke(marks.pixels, &path, ACCENT, width * scale);
                }
            };
            match step.geometry {
                PreviewGeometry::Target(HudTarget {
                    bounds: Some(b), ..
                }) => {
                    draw(
                        rounded(
                            Rect {
                                x: b.x - workspace.x,
                                y: b.y - workspace.y,
                                ..b
                            },
                            4. * scale,
                        ),
                        2.,
                    );
                }
                PreviewGeometry::Drag { from, to } => {
                    let (x, y) = local(from);
                    let (u, v) = local(to);
                    let len = (u - x).hypot(v - y);
                    if len > 5. * scale {
                        let t = 5. * scale / len;
                        draw(
                            arrow((x + t * (u - x), y + t * (v - y)), (u, v), scale),
                            2.5,
                        );
                    }
                    draw(PathBuilder::from_circle(x, y, 5. * scale), 2.5);
                }
                _ => {}
            }
            let point = ends(step).1;
            let (x, y) = local(point);
            draw(PathBuilder::from_circle(x, y, 21. * scale), 2.5);
            if numbered && let Some(index) = step.step_index {
                let label = match step.label.as_deref().filter(|t| !t.trim().is_empty()) {
                    Some(t) => format!("{index}  {t}"),
                    None => index.to_string(),
                };
                self.marker(&mut marks, workspace, point, &label, ACCENT, &mut occupied);
            }
        }
    }
    pub(super) fn has_annotations(scene: &Scene, presentation: &HudPresentation) -> bool {
        match presentation {
            HudPresentation::Trusted(TrustedPresentation::DesktopReview { preview, .. }) => {
                preview.is_some()
            }
            HudPresentation::DryRun(steps) => !steps.is_empty(),
            HudPresentation::None => {
                !matches!(scene.pill, PillState::Reviewing(_)) && !scene.shapes.is_empty()
            }
        }
    }

    pub(super) fn annotations(
        &mut self,
        scene: &Scene,
        workspace: Rect,
        presentation: &HudPresentation,
        scale: f32,
    ) -> Result<Pixmap, OverlayError> {
        let mut canvas = raster(workspace)?;
        if !Self::has_annotations(scene, presentation) {
            return Ok(canvas);
        }
        if let HudPresentation::Trusted(TrustedPresentation::DesktopReview {
            preview: Some(preview),
            ..
        }) = presentation
        {
            self.previews(
                &mut canvas,
                workspace,
                std::slice::from_ref(preview),
                scale,
                false,
            );
        }
        if let HudPresentation::DryRun(steps) = presentation {
            self.previews(&mut canvas, workspace, steps, scale, true);
        }
        if !matches!(presentation, HudPresentation::None)
            || matches!(scene.pill, PillState::Reviewing(_))
        {
            self.clip_outputs(
                &mut canvas,
                workspace,
                &[Rect {
                    x: 0,
                    y: 0,
                    ..workspace
                }],
            );
            return Ok(canvas);
        }
        // Annotation sizes and coordinates are physical desktop pixels.
        let pos = |p: NormPoint| -> Result<_, OverlayError> {
            let (x, y) = p
                .to_pixel(scene.bounds)
                .map_err(|e| OverlayError::Backend(e.to_string()))?;
            Ok((
                (i64::from(x) - i64::from(workspace.x)) as f32 + 0.5,
                (i64::from(y) - i64::from(workspace.y)) as f32 + 0.5,
            ))
        };
        for shape in &scene.shapes {
            let path = match shape {
                OverlayShape::Circle { center, radius_px } => {
                    let (x, y) = pos(*center)?;
                    if !radius_px.is_finite() || *radius_px <= 0.0 {
                        return Err(OverlayError::Backend(format!("radius_px {radius_px}")));
                    }
                    PathBuilder::from_circle(x, y, *radius_px as f32)
                }
                OverlayShape::Box { bounds } => rounded(
                    Rect {
                        x: bounds.x.saturating_sub(workspace.x),
                        y: bounds.y.saturating_sub(workspace.y),
                        ..*bounds
                    },
                    6.0,
                ),
                OverlayShape::Arrow { from, to } => arrow(pos(*from)?, pos(*to)?, 1.),
                OverlayShape::Label { at, text } => {
                    let anchor = at
                        .to_pixel(scene.bounds)
                        .map_err(|e| OverlayError::Backend(e.to_string()))?;
                    // Never clamp a departed display's label onto a different one.
                    if !workspace.contains(anchor.0, anchor.1) {
                        continue;
                    }
                    let (x, y) = (anchor.0 - workspace.x, anchor.1 - workspace.y);
                    let scale = self.scale_at(anchor, scale);
                    let area = self.area(workspace, anchor);
                    let (width, height) = label_size(&mut self.fonts, text, scale, area, false);
                    let b = Rect {
                        x: x.clamp(area.x, area.x + (area.width - width) as i32),
                        y: y.clamp(area.y, area.y + (area.height - height) as i32),
                        width,
                        height,
                    };
                    if let Some(bg) = rounded(b, 9. * scale) {
                        fill(&mut canvas, &bg, SURFACE_CHIP);
                        stroke(&mut canvas, &bg, CHIP_RIM, scale);
                        self.wrapped(
                            &mut canvas,
                            inset(b, (10. * scale).round() as u32, 0),
                            text,
                            scale,
                            Weight::NORMAL,
                            Align::Center,
                        );
                    }
                    continue;
                }
            }
            .ok_or_else(|| OverlayError::Backend("annotation path".into()))?;
            outline(&mut canvas, &path);
        }
        Ok(canvas)
    }

    fn recording_mark(
        &mut self,
        p: &mut Pixmap,
        layout: &PillLayout,
        mark: &layout::RecordingMark,
    ) {
        let s = layout.scale;
        let px = |n: f32| (n * s).round() as u32;
        let label = I18nCatalog::new(layout.locale)
            .text(MsgKey::RecActive)
            .trim_end_matches("{elapsed}")
            .trim_end();
        let metrics = match self.recording_type {
            Some(m) if m.scale == s && m.label == label => m,
            _ => {
                let m = RecordingType::measure(&mut self.fonts, s, label);
                self.recording_type = Some(m);
                m
            }
        };
        let (x, y) = if let Some(card) = &layout.card {
            let summary = card.summary;
            let bottom = summary.y as f32 + summary.height as f32 - card.overflow as f32;
            (
                summary.x as f32 + summary.width as f32 + 12. * s,
                (summary.y as f32 + 10. * s).min(bottom - 8. * s),
            )
        } else {
            (21. * s, layout.face_height() as f32 - 13. * s)
        };
        if mark.paused {
            for dx in [-2., 2.] {
                let x = x + dx * s;
                stroke(
                    p,
                    &line_path((x, y - 3. * s), (x, y + 3. * s)).unwrap(),
                    AMBER,
                    2. * s,
                );
            }
        } else {
            fill(p, &PathBuilder::from_circle(x, y, 4. * s).unwrap(), ACCENT);
        }
        let mut cell = Rect {
            x: if layout.card.is_some() {
                (x + 10. * s).round() as i32
            } else {
                layout.status.x
            },
            y: (y - 8. * s).round() as i32,
            width: metrics.label_width,
            height: px(16.),
        };
        let mut left = cell.x as f32;
        if layout.card.is_none() {
            self.text(
                p,
                cell,
                label,
                INK,
                (12. * s, Weight::SEMIBOLD, Align::Left),
                false,
            );
            left += cell.width as f32 + 4. * s;
        }
        for (i, byte) in mark.elapsed.bytes().enumerate() {
            let advance = if byte == b':' {
                metrics.colon
            } else {
                metrics.digit
            };
            cell.x = left.round() as i32;
            cell.width = advance.ceil() as u32;
            self.text(
                p,
                cell,
                &mark.elapsed[i..i + 1],
                MUTED,
                (12. * s, Weight::MEDIUM, Align::Center),
                false,
            );
            left += advance;
        }
    }

    #[cfg(test)]
    pub(super) fn pill(
        &mut self,
        state: &PillState,
        layout: &PillLayout,
        command: &str,
        phase: Option<HudPhase>,
    ) -> Result<Pixmap, OverlayError> {
        self.pill_content(state, layout, command, phase, None, None)
    }

    pub(super) fn pill_content(
        &mut self,
        state: &PillState,
        layout: &PillLayout,
        editor: &str,
        phase: Option<HudPhase>,
        voice: Option<&VoiceLine>,
        foreground: Option<&Foreground>,
    ) -> Result<Pixmap, OverlayError> {
        use MsgKey::*;
        let s = layout.scale;
        let px = |n: f32| (s * n).round() as u32;
        let c = I18nCatalog::new(layout.locale);
        let mut p = raster(layout.bounds)?;
        let radius = layout.radius();
        let pill_orb_y = layout.status.height as f32 / 2.;
        if layout.card.is_some() {
            // Keep the scrollable review card body uniform so scrolled viewports stay exact.
            face_styled(&mut p, radius, s, 250, true, None);
        } else {
            // Anchor the ambient glow to face_height so REC toggles keep trailing buttons pixel-stable.
            face_styled(
                &mut p,
                radius,
                s,
                240,
                false,
                Some((21. * s, layout.face_height() as f32 / 2., 58. * s)),
            );
        }
        if let Some(card) = &layout.card {
            let b = Rect {
                x: 0,
                y: 0,
                ..layout.bounds
            };
            let pad = px(2.) + px(0.75).max(1);
            if let Some(path) = rounded(inset(b, pad, pad), radius.saturating_sub(pad) as f32) {
                stroke(&mut p, &path, VIOLET_ACCENT, 2. * s);
            }
            let bottom =
                (card.summary.y as u32 + card.summary.height).saturating_sub(card.overflow);
            let line_h = line_height(s);
            let pinned = card.summary.y as u32 + line_h <= bottom;
            // A display change can carry over a scroll offset from another DPI.
            let scroll_y = if pinned {
                card.scroll / line_h * line_h
            } else {
                card.scroll
            };
            let vp = card.detail_viewport(s);
            let mut write = |b: Rect, text: &str, color, weight, size| {
                let mut y = b.y;
                if !pinned || b == card.summary {
                    y -= scroll_y as i32;
                }
                let viewport = if b == card.summary {
                    vp
                } else {
                    let top = y.max(px(14.) as i32);
                    let end = (y + b.height as i32).min(bottom as i32);
                    Rect {
                        y: top,
                        height: (end - top).max(0) as u32,
                        ..b
                    }
                };
                if viewport.height == 0 {
                    return;
                }
                let mut buffer = wrap_text(&mut self.fonts, text, Some(b.width), size, weight);
                let mut scroll = buffer.scroll();
                scroll.vertical = (viewport.y - y) as f32;
                buffer.set_size(Some(b.width as f32), Some(viewport.height as f32));
                buffer.set_scroll(scroll);
                buffer.shape_until_scroll(&mut self.fonts, false);
                draw_buffer(
                    (&mut self.fonts, &mut self.cache),
                    &mut p,
                    viewport,
                    color,
                    &mut buffer,
                );
            };
            write(
                layout.status,
                &card.title,
                INK,
                Weight::SEMIBOLD,
                s * 16. / 14.,
            );
            write(card.summary, &card.detail, MUTED, Weight::NORMAL, s);
            if card.overflow > 0 && vp.height > 0 {
                let top = vp.y as u32;
                let height = vp.height;
                let thumb = height as f32 * height as f32 / (height + card.overflow) as f32;
                let y =
                    top as f32 + (height as f32 - thumb) * scroll_y as f32 / card.overflow as f32;
                if let Some(r) =
                    tiny_skia::Rect::from_xywh((b.width - px(9.)) as f32, y, 2.5 * s, thumb)
                {
                    p.fill_rect(r, &paint(SCROLL_THUMB), Transform::identity(), None);
                }
            }
            if let Some(timer) = card.timer
                && let Some(secs) = state.review_seconds(Instant::now())
            {
                self.text(
                    &mut p,
                    timer,
                    &c.format_auto_cancel(secs),
                    AMBER,
                    (13. * s, Weight::MEDIUM, Align::Left),
                    false,
                );
            }
            if let Some(r) = layout.cancel
                && let Some(path) = rounded(r, 10. * s)
            {
                fill(&mut p, &path, CANCEL_BG);
                stroke(&mut p, &path, CANCEL_RIM, (1. * s).max(1.));
                self.text(
                    &mut p,
                    r,
                    card.decline,
                    INK,
                    (14. * s, Weight::SEMIBOLD, Align::Center),
                    false,
                );
            }
            if let Some(r) = layout.confirm
                && let Some(path) = rounded(r, 10. * s)
            {
                fill_violet_cta(&mut p, r, &path, s);
                self.text(
                    &mut p,
                    r,
                    card.accept,
                    PURE_WHITE,
                    (14. * s, Weight::SEMIBOLD, Align::Center),
                    false,
                );
            }
        } else {
            let (x, y) = (21. * s, pill_orb_y);
            let center = layout.face_height() as f32 / 2.;
            let orb_r = if layout.sharing || layout.recording.is_some() {
                (7.5 * s).min(y - 2. * s).max(7.0 * s)
            } else {
                (11.8 * s).min(y - 2.5 * s).max(8.5 * s)
            };
            let segment = |p: &mut Pixmap, a, b, color, width| {
                if let Some(path) = line_path(a, b) {
                    stroke(p, &path, color, width * s);
                }
            };
            let action_chip = |p: &mut Pixmap, r: Rect, active_violet: bool| {
                let chip = inset(r, px(1.), px(1.));
                if let Some(path) = rounded(chip, chip.height as f32 * 0.5) {
                    if active_violet {
                        fill_violet_cta(p, chip, &path, s);
                    } else {
                        fill(p, &path, ACTION_CHIP_BG);
                        stroke(p, &path, ACTION_CHIP_RIM, (1. * s).max(0.9));
                    }
                }
            };
            let mic_button = |p: &mut Pixmap, cx: f32, cy: f32, muted: bool| {
                let icon_color = if muted { MUTED } else { PURE_WHITE };
                segment(p, (cx, cy - 4.4 * s), (cx, cy + 0.1 * s), icon_color, 4.1);
                let mut cradle = PathBuilder::new();
                cradle.move_to(cx - 4.5 * s, cy - 0.1 * s);
                cradle.cubic_to(
                    cx - 4.5 * s,
                    cy + 4.3 * s,
                    cx + 4.5 * s,
                    cy + 4.3 * s,
                    cx + 4.5 * s,
                    cy - 0.1 * s,
                );
                if let Some(arc) = cradle.finish() {
                    stroke(p, &arc, icon_color, 1.65 * s);
                }
                segment(p, (cx, cy + 3.4 * s), (cx, cy + 6.4 * s), icon_color, 1.6);
                segment(
                    p,
                    (cx - 2.6 * s, cy + 6.4 * s),
                    (cx + 2.6 * s, cy + 6.4 * s),
                    icon_color,
                    1.6,
                );
                if muted {
                    segment(
                        p,
                        (cx - 5.4 * s, cy - 5.4 * s),
                        (cx + 5.4 * s, cy + 5.4 * s),
                        PURE_WHITE,
                        3.5,
                    );
                    segment(
                        p,
                        (cx - 5.4 * s, cy - 5.4 * s),
                        (cx + 5.4 * s, cy + 5.4 * s),
                        OBSIDIAN,
                        1.75,
                    );
                }
            };
            let pencil = |p: &mut Pixmap, px_x: f32, px_y: f32, scale_k: f32, color: Color| {
                let k = s * scale_k;
                segment(
                    p,
                    (px_x - 4.4 * k, px_y + 4.4 * k),
                    (px_x + 3.4 * k, px_y - 3.4 * k),
                    color,
                    2.4 * scale_k,
                );
                segment(
                    p,
                    (px_x + 5.2 * k, px_y - 5.2 * k),
                    (px_x + 5.4 * k, px_y - 5.4 * k),
                    color,
                    2.4 * scale_k,
                );
            };
            if let Some(r) = layout.editor {
                if *state == PillState::Editing {
                    draw_cloud_medallion(&mut p, x, y, orb_r, s, OrbTone::Violet);
                    pencil(&mut p, x, y + orb_r * 0.08, 0.56, VIOLET_DEEP);
                    if let Some(well) = rounded(r, (r.height as f32 * 0.42).min(12. * s)) {
                        fill(&mut p, &well, Color::rgba(255, 255, 255, 240));
                        stroke(
                            &mut p,
                            &well,
                            Color::rgba(124, 58, 237, 195),
                            (1.2 * s).max(1.),
                        );
                    }
                    let pad_x = px(10.).min(r.width / 4);
                    self.editor(
                        &mut p,
                        inset(r, pad_x, 0),
                        editor,
                        c.text(PlaceholderInput),
                        s,
                    );
                } else {
                    action_chip(&mut p, r, !layout.muted);
                    mic_button(
                        &mut p,
                        r.x as f32 + r.width as f32 / 2.,
                        center,
                        layout.muted,
                    );
                }
            }
            let cloud_y = y + orb_r * 0.08;
            let key = match state {
                PillState::Listening | PillState::Ready if layout.muted => {
                    draw_cloud_medallion(&mut p, x, y, orb_r, s, OrbTone::Muted);
                    let k = orb_r / (11.8 * s);
                    for (dx, h) in [(-2.4_f32, 1.4), (0., 2.3), (2.4, 1.4)] {
                        segment(
                            &mut p,
                            (x + dx * s * k, cloud_y - h * s * k),
                            (x + dx * s * k, cloud_y + h * s * k),
                            MUTED,
                            1.35 * k,
                        );
                    }
                    segment(
                        &mut p,
                        (x - 4.0 * s * k, cloud_y - 3.6 * s * k),
                        (x + 4.0 * s * k, cloud_y + 3.6 * s * k),
                        PURE_WHITE,
                        2.8 * k,
                    );
                    segment(
                        &mut p,
                        (x - 4.0 * s * k, cloud_y - 3.6 * s * k),
                        (x + 4.0 * s * k, cloud_y + 3.6 * s * k),
                        OBSIDIAN,
                        1.4 * k,
                    );
                    StatusMicMuted
                }
                PillState::Listening => {
                    draw_cloud_medallion(&mut p, x, y, orb_r, s, OrbTone::Violet);
                    let k = orb_r / (11.8 * s);
                    for (dx, h, w, color) in [
                        (-2.6_f32, 1.45_f32, 1.5_f32, VIOLET_ACCENT),
                        (
                            0.0,
                            2.55,
                            2.0,
                            if voice.is_some() {
                                VOICE_ACTIVE_BAR
                            } else {
                                VIOLET_DEEP
                            },
                        ),
                        (2.6, 1.45, 1.5, VIOLET_ACCENT),
                    ] {
                        segment(
                            &mut p,
                            (x + dx * s * k, cloud_y - h * s * k),
                            (x + dx * s * k, cloud_y + h * s * k),
                            color,
                            w * k,
                        );
                    }
                    StatusListening
                }
                PillState::Paused => {
                    draw_cloud_medallion(&mut p, x, y, orb_r, s, OrbTone::Paused);
                    let k = orb_r / (11.8 * s);
                    for dx in [-1.6_f32, 1.6] {
                        segment(
                            &mut p,
                            (x + dx * s * k, cloud_y - 2.2 * s * k),
                            (x + dx * s * k, cloud_y + 2.2 * s * k),
                            OBSIDIAN,
                            1.65 * k,
                        );
                    }
                    if let Some(r) = layout.resume {
                        action_chip(&mut p, r, true);
                        let cx = r.x as f32 + r.width as f32 / 2.;
                        let y = center;
                        let mut triangle = PathBuilder::new();
                        triangle.move_to(cx - 3.2 * s, y - 5.2 * s);
                        triangle.line_to(cx + 5.4 * s, y);
                        triangle.line_to(cx - 3.2 * s, y + 5.2 * s);
                        triangle.close();
                        if let Some(tri) = triangle.finish() {
                            fill(&mut p, &tri, PURE_WHITE);
                            stroke(&mut p, &tri, PURE_WHITE, (1. * s).max(0.8));
                        }
                    }
                    StatusPausedShort
                }
                PillState::Running => {
                    draw_cloud_medallion(&mut p, x, y, orb_r, s, OrbTone::Running);
                    let k = orb_r / (11.8 * s);
                    if let Some(core) = PathBuilder::from_circle(x, cloud_y, 2.75 * s * k) {
                        fill(&mut p, &core, VIOLET_ACCENT);
                    }
                    if let Some(spark) = PathBuilder::from_circle(x, cloud_y, 1.15 * s * k) {
                        fill(&mut p, &spark, PURE_WHITE);
                    }
                    match phase {
                        Some(HudPhase::Thinking) => PhaseThinking,
                        Some(HudPhase::Locating) => PhaseLocating,
                        Some(HudPhase::Moving) => PhaseMoving,
                        Some(HudPhase::Clicking) => PhaseClicking,
                        Some(HudPhase::Dragging) => PhaseDragging,
                        Some(HudPhase::Scrolling) => PhaseScrolling,
                        Some(HudPhase::Typing) => PhaseTyping,
                        Some(HudPhase::Checking) => PhaseChecking,
                        None => StatusRunning,
                    }
                }
                PillState::Ready | PillState::Terminated => {
                    if *state == PillState::Terminated {
                        draw_cloud_medallion(&mut p, x, y, orb_r, s, OrbTone::Stopped);
                        if let Some(dot) = PathBuilder::from_circle(x, cloud_y, 2.1 * s) {
                            fill(&mut p, &dot, MUTED);
                        }
                        StatusStopped
                    } else {
                        draw_cloud_medallion(&mut p, x, y, orb_r, s, OrbTone::Violet);
                        draw_ready_emblem(&mut p, x, y, orb_r, s);
                        StatusReady
                    }
                }
                PillState::Editing | PillState::Reviewing(_) => StatusEditing,
            };
            let mut status = layout.status;
            if layout.review_unknown && *state != PillState::Editing {
                let height = px(16.).min(status.height / 2);
                status.height -= height;
                let label = Rect {
                    y: status.height as i32,
                    height,
                    ..status
                };
                self.text(
                    &mut p,
                    label,
                    c.text(ReviewStatusUnknown),
                    MUTED,
                    (10. * s, Weight::MEDIUM, Align::Left),
                    false,
                );
            }
            if matches!(
                state,
                PillState::Listening | PillState::Running | PillState::Ready
            ) && !layout.muted
                && layout.notice.is_none()
                && let Some(line) = voice.and_then(|line| line.label(layout.locale))
            {
                self.text(
                    &mut p,
                    status,
                    line,
                    INK,
                    (PILL_TEXT_PT * s, Weight::SEMIBOLD, Align::Right),
                    true,
                );
            } else if matches!(state, PillState::Ready | PillState::Listening)
                && !layout.muted
                && layout.notice.is_none()
                && let Some(view) = foreground
                && (view.reply.is_some() || view.notice != StatusReady)
            {
                let detail = view
                    .reply
                    .as_ref()
                    .map_or_else(|| c.text(view.notice), AssistantReply::preview);
                self.wrapped(
                    &mut p,
                    status,
                    detail,
                    s * PILL_FONT_SCALE,
                    Weight::SEMIBOLD,
                    Align::Left,
                );
            } else if *state != PillState::Editing {
                self.wrapped(
                    &mut p,
                    status,
                    c.text(layout.notice.unwrap_or(key)),
                    s * PILL_FONT_SCALE,
                    Weight::SEMIBOLD,
                    Align::Left,
                );
            }
        }
        if let Some((area, text)) = &layout.review {
            let mut buffer =
                wrap_text(&mut self.fonts, text, Some(area.width), s, Weight::SEMIBOLD);
            draw_buffer(
                (&mut self.fonts, &mut self.cache),
                &mut p,
                *area,
                AMBER,
                &mut buffer,
            );
        }
        if let Some(mark) = &layout.recording {
            self.recording_mark(&mut p, layout, mark);
        }
        if layout.sharing {
            let badge = Rect {
                x: px(14.) as i32,
                y: layout
                    .face_height()
                    .saturating_sub(px(if layout.recording.is_some() { 39. } else { 21. }))
                    as i32,
                width: px(48.),
                height: px(16.),
            };
            let path = rounded(badge, 5. * s).ok_or_else(OverlayError::sharing_unavailable)?;
            fill(&mut p, &path, LIVE_AMBER_BG);
            stroke(
                &mut p,
                &path,
                Color::rgba(196, 128, 12, 165),
                (0.85 * s).max(0.8),
            );
            if self.text(
                &mut p,
                badge,
                I18nCatalog::new(layout.locale).text(MsgKey::FrameTapLiveBadge),
                INK,
                (12. * s, Weight::BOLD, Align::Center),
                false,
            ) == 0
            {
                return Err(OverlayError::sharing_unavailable());
            }
        }
        if let Some(b) = layout.stop {
            if layout.card.is_none() {
                // Sleek icon-only circular stop chip on the floating pill.
                let pill_stop = inset(b, px(1.), px(1.));
                if let Some(path) = rounded(pill_stop, pill_stop.height as f32 * 0.5) {
                    fill_stop_pill(&mut p, pill_stop, &path, s);
                }
                let sq_w = px(9.5);
                let square = Rect {
                    x: b.x + (b.width.saturating_sub(sq_w) / 2) as i32,
                    y: b.y + (b.height.saturating_sub(sq_w) / 2) as i32,
                    width: sq_w,
                    height: sq_w,
                };
                if let Some(path) = rounded(square, 2.3 * s) {
                    fill(&mut p, &path, PURE_WHITE);
                }
            } else {
                let pill_stop = inset(b, px(0.5), px(1.));
                if let Some(path) = rounded(pill_stop, pill_stop.height as f32 * 0.5) {
                    fill_stop_pill(&mut p, pill_stop, &path, s);
                }
                let stop_text = c.text(BtnStop);
                let label_w = measure_text(
                    &mut self.fonts,
                    stop_text,
                    None,
                    s * PILL_FONT_SCALE,
                    Weight::SEMIBOLD,
                )
                .0;
                let sq_w = px(8.);
                let gap = px(5.5);
                let pad = px(7.);
                let content_w = sq_w + gap + label_w;
                let start_x = b.x
                    + (b.width.saturating_sub(content_w) / 2)
                        .max(pad)
                        .min(b.width.saturating_sub(sq_w + gap)) as i32;
                let square = Rect {
                    x: start_x,
                    y: b.y + (b.height.saturating_sub(sq_w) / 2) as i32,
                    width: sq_w,
                    height: sq_w,
                };
                if let Some(path) = rounded(square, 2.0 * s) {
                    fill(&mut p, &path, PURE_WHITE);
                }
                let label_x = start_x + (sq_w + gap) as i32;
                let label = Rect {
                    x: label_x,
                    width: (b.x + b.width as i32 - label_x).max(0) as u32,
                    ..b
                };
                self.text(
                    &mut p,
                    label,
                    stop_text,
                    PURE_WHITE,
                    (PILL_TEXT_PT * s, Weight::SEMIBOLD, Align::Left),
                    false,
                );
            }
        }
        Ok(p)
    }

    fn wrapped(
        &mut self,
        pixels: &mut Pixmap,
        mut b: Rect,
        text: &str,
        s: f32,
        weight: Weight,
        align: Align,
    ) {
        let mut buffer = wrap_text(&mut self.fonts, text, Some(b.width), s, weight);
        if align == Align::Center {
            for line in &mut buffer.lines {
                line.set_align(Some(align));
            }
            buffer.shape_until_scroll(&mut self.fonts, false);
        }
        let h = buffer
            .layout_runs()
            .last()
            .map_or(0, |r| (r.line_top + r.line_height).ceil() as u32);
        let inset = b.height.saturating_sub(h) / 2;
        b.y += inset as i32;
        b.height -= inset;
        draw_buffer(
            (&mut self.fonts, &mut self.cache),
            pixels,
            b,
            INK,
            &mut buffer,
        );
    }
}

fn alpha(c: Color, opacity: f32) -> Color {
    Color::rgba(c.r(), c.g(), c.b(), (c.a() as f32 * opacity) as u8)
}

struct Marks<'a> {
    pixels: &'a mut Pixmap,
    damage: Vec<Rect>,
    scale: f32,
}

impl Marks<'_> {
    fn mark(&mut self, path: &Path, padding: f32) {
        let b = path.bounds();
        let pad = padding * self.scale + 1.;
        let x = (b.left() - pad).floor().max(0.) as i32;
        let y = (b.top() - pad).floor().max(0.) as i32;
        let right = ((b.right() + pad).ceil() as u32).min(self.pixels.width());
        let bottom = ((b.bottom() + pad).ceil() as u32).min(self.pixels.height());
        if right > x as u32 && bottom > y as u32 {
            self.damage.push(Rect {
                x,
                y,
                width: right - x as u32,
                height: bottom - y as u32,
            });
        }
    }

    fn ring(&mut self, (x, y): (f32, f32), radius: f32, opacity: f32) {
        let s = self.scale;
        if let Some(path) = PathBuilder::from_circle(x, y, radius * s) {
            self.mark(&path, 3.);
            stroke(self.pixels, &path, alpha(COAL, opacity), 3.5 * s);
            stroke(self.pixels, &path, alpha(CANVAS_STROKE, opacity), 1.5 * s);
        }
    }

    fn target(&mut self, b: Option<Rect>, (x, y): (f32, f32), opacity: f32) {
        let s = self.scale;
        if let Some(rect) = b {
            if let Some(path) = rounded(rect, 8. * s) {
                self.mark(&path, 3.);
                fill(self.pixels, &path, alpha(GLASS_GLOW, opacity * 0.08));
                stroke(
                    self.pixels,
                    &path,
                    alpha(SOFT_SHADOW, opacity * 0.18),
                    2.6 * s,
                );
                stroke(
                    self.pixels,
                    &path,
                    alpha(GLASS_LINE, opacity * 0.85),
                    1.4 * s,
                );
            }
        } else if let Some(path) = PathBuilder::from_circle(x, y, 21.0 * s) {
            self.mark(&path, 4.);
            stroke(
                self.pixels,
                &path,
                alpha(GLASS_GLOW, opacity * 0.22),
                4. * s,
            );
            stroke(
                self.pixels,
                &path,
                alpha(SOFT_SHADOW, opacity * 0.18),
                2.4 * s,
            );
            stroke(
                self.pixels,
                &path,
                alpha(GLASS_LINE, opacity * 0.78),
                1.35 * s,
            );
        }
    }
}

impl Renderer {
    pub(super) fn cues(
        &mut self,
        pixels: &mut Pixmap,
        cues: &native::Cues,
        workspace: Rect,
        layout: &PillLayout,
    ) -> Vec<Rect> {
        let s = layout.scale;
        let point = |(x, y): (i32, i32)| {
            (
                x.saturating_sub(workspace.x) as f32 + 0.5,
                y.saturating_sub(workspace.y) as f32 + 0.5,
            )
        };
        let mut marks = Marks {
            pixels,
            damage: vec![],
            scale: s,
        };
        if let Some(p) = cues.pointing {
            let (x, y) = point(p);
            if let Some(ring) = PathBuilder::from_circle(x, y, 10.) {
                marks.mark(&ring, 4.);
                stroke(marks.pixels, &ring, COAL, 4.);
                stroke(marks.pixels, &ring, GLASS_GLOW, 2.);
            }
        }
        // #7DD3FC. Taper by sample order even for a single burst of equal timestamps.
        for (i, pair) in cues.trail.windows(2).enumerate() {
            let (x, y) = point(pair[0].0);
            let (u, v) = point(pair[1].0);
            let weight = (i + 1) as f32 / (cues.trail.len() - 1) as f32;
            let mut line = PathBuilder::new();
            line.move_to(x, y);
            line.line_to(u, v);
            if let Some(path) = line.finish() {
                marks.mark(&path, 3.);
                stroke(
                    marks.pixels,
                    &path,
                    alpha(GLASS_GLOW, (0.2 + 0.6 * weight) * pair[0].1),
                    (1. + 4. * weight) * s,
                );
            }
        }
        if let Some(&(p, opacity)) = cues.trail.last() {
            let (x, y) = point(p);
            if let Some(dot) = PathBuilder::from_circle(x, y, 3. * s) {
                marks.mark(&dot, 1.);
                fill(marks.pixels, &dot, alpha(GLASS_GLOW, opacity));
            }
        }
        for &(from, to) in &cues.paths {
            let s = self.scale_at(to, s);
            marks.scale = s;
            if let Some(path) = arrow(point(from), point(to), s) {
                marks.mark(&path, 3.);
                stroke(marks.pixels, &path, alpha(COAL, 0.9), 4.5 * s);
                stroke(marks.pixels, &path, alpha(GLASS_GLOW, 0.9), 2.5 * s);
            }
        }
        if let Some((p, t)) = cues.landing {
            let s = self.scale_at(p, s);
            marks.scale = s;
            let (x, y) = point(p);
            if let Some(ring) = PathBuilder::from_circle(x, y, (8. + 24. * t) * s) {
                marks.mark(&ring, 2.);
                stroke(marks.pixels, &ring, alpha(GLASS_GLOW, 1. - t), 2. * s);
            }
        }
        let mut occupied = Vec::new();
        for &(p, index) in &cues.badges {
            marks.scale = self.scale_at(p, s);
            marks.ring(point(p), 12., 1.);
            self.marker(
                &mut marks,
                workspace,
                p,
                &index.to_string(),
                GLASS_GLOW,
                &mut occupied,
            );
        }
        marks.scale = s;
        if let Some((target, opacity)) = cues.target {
            let b = target.bounds.map(|r| Rect {
                x: r.x.saturating_sub(workspace.x),
                y: r.y.saturating_sub(workspace.y),
                ..r
            });
            marks.target(b, point(target.point), opacity);
        }
        if let Some((from, to)) = cues.drag {
            let (x, y) = point(from);
            let (u, v) = point(to);
            let mut path = PathBuilder::new();
            path.move_to(x, y);
            path.line_to(u, v);
            if let Some(path) = path.finish() {
                marks.mark(&path, 2.);
                stroke(marks.pixels, &path, alpha(SOFT_SHADOW, 0.22), 2.4 * s);
                stroke(marks.pixels, &path, alpha(GLASS_GLOW, 0.85), 1.5 * s);
            }
            marks.ring((u, v), 8., 1.);
        }
        if let Some((p, t)) = cues.ripple {
            marks.ring(point(p), 28. - 20. * (1. - t).powi(3), 1. - t);
        }
        if let Some(text) = &cues.shortcut {
            let mut badge = layout.badge(&mut self.fonts, text);
            badge.x -= workspace.x;
            badge.y -= workspace.y;
            if let Some(path) = rounded(badge, 10. * s) {
                marks.mark(&path, 2.);
                fill(marks.pixels, &path, SURFACE_CHIP);
                stroke(marks.pixels, &path, CHIP_RIM, 1.5 * s);
                self.wrapped(
                    marks.pixels,
                    inset(badge, (10. * s).round() as u32, 0),
                    text,
                    s,
                    Weight::NORMAL,
                    Align::Center,
                );
            }
        }
        if !cues.paths.is_empty() {
            self.clip_outputs(marks.pixels, workspace, &marks.damage);
        }
        marks.damage
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cards(summary: &str) -> [(PillState, HudPresentation); 1] {
        let prompt = ReviewPrompt {
            review_id: 1,
            presentation_id: 12,
            details: ReviewDetails::from_summary(summary),
            deadline: Instant::now() + std::time::Duration::from_secs(30),
        };
        [(
            PillState::Reviewing(prompt.clone()),
            HudPresentation::Trusted(TrustedPresentation::DesktopReview {
                prompt,
                preview: None,
            }),
        )]
    }

    #[test]
    fn scrolled_preedit_keeps_the_mark_and_selection_in_the_editor() {
        let mut renderer = Renderer::new();
        for scale in [1., 2.] {
            let px = |v: f32| (v * scale) as u32;
            let field = Rect {
                x: 8,
                y: 4,
                width: px(96.),
                height: px(32.),
            };
            let prefix = "a😀".repeat(24);
            let text = format!("{prefix}にほん suffix");
            let start = prefix.len();
            let mark = start..start + "にほん".len();
            let mut paint = |selected| {
                let mut image = Pixmap::new(field.width + 16, field.height + 8).unwrap();
                EDITOR_RANGES.set(Some(EditorRanges {
                    marked: mark.clone(),
                    selected,
                }));
                renderer.editor(&mut image, field, &text, "", scale);
                assert!(EDITOR_RANGES.take().is_none());
                let anchor = CANDIDATE.take().unwrap();
                (image, anchor)
            };
            let (image, left) = paint(start..start);
            let (_, selection) = paint(start..mark.end);
            let (_, right) = paint(mark.end..mark.end);
            assert_eq!(left.width, 0);
            assert_eq!(right.width, 0);
            assert!(selection.width > 0);
            assert_eq!(left.x, selection.x);
            assert_eq!(right.x, selection.x + selection.width as i32);
            let y = (left.y + left.height as i32) as u32;
            let underline = |x| image.pixel(x, y).unwrap().blue() == GLASS_GLOW.b();
            assert!((left.x as u32..right.x as u32).all(underline));
            assert!((0..image.width()).all(|x| {
                (0..image.height()).all(|y| {
                    field.contains(x as i32, y as i32) || image.pixel(x, y).unwrap().alpha() == 0
                })
            }));
        }
    }

    #[test]
    fn private_voice_line_keeps_stop_and_the_spoken_end_at_the_trailing_edge() {
        let mut renderer = Renderer::new();
        for (width, scale) in [(1200, 1.), (1200, 1.5), (320, 1.), (220, 1.)] {
            let host = Rect {
                x: -800,
                y: 22,
                width,
                height: 600,
            };
            let scene = Scene {
                revision: 0,
                bounds: host,
                shapes: vec![],
                pill: PillState::Listening,
            };
            let mut layout = PillLayout::live_with_fonts(
                &scene,
                host,
                HudOptions {
                    scale: Some(scale),
                    ..Default::default()
                },
                &HudPresentation::None,
                &mut renderer.fonts,
            );
            let rest = layout.clone();
            let anchor = rest.bounds.x + rest.stop.unwrap().x;
            let mut previous = rest.bounds.width;
            for t in [0.25, 0.5, 0.75, 1.] {
                layout.speech_width(t);
                let b = layout.bounds;
                assert_eq!((b.y, b.height), (rest.bounds.y, rest.bounds.height));
                if width >= 320 {
                    assert_eq!(b.height, (44. * scale).round() as u32);
                }
                assert!(b.x >= host.x && b.width >= previous);
                assert_eq!(b.x + layout.stop.unwrap().x, anchor);
                assert_eq!(
                    b.y + layout.stop.unwrap().y,
                    rest.bounds.y + rest.stop.unwrap().y
                );
                previous = b.width;
            }
            assert_eq!(
                previous,
                ((448. * scale) as u32).min((width + rest.bounds.width) / 2)
            );
            if width == 1200 && scale == 1. {
                let mut paint = |text: &str| {
                    renderer
                        .pill_content(
                            &scene.pill,
                            &layout,
                            "",
                            None,
                            Some(&VoiceLine::draft(0, 1, Some(text))),
                            None,
                        )
                        .unwrap()
                };
                let short = paint("last");
                let mic = short.pixel(21, 22).unwrap();
                assert_eq!([mic.red(), mic.green(), mic.blue()], [232, 121, 249]);
                let text = layout.status;
                let right = (text.x as u32) + text.width;
                let has_ink = |x| (3..41).any(|y| short.pixel(x, y).unwrap().red() < 140);
                assert!(!(text.x as u32..right - 64).any(has_ink));
                assert!((right - 8..right).any(has_ink));
                let long = "speech ".repeat(40);
                let a = paint(&format!("A {long}today"));
                let b = paint(&format!("B {long}today"));
                let c = paint(&format!("A {long}later"));
                assert!(a.data() == b.data());
                assert!(a.data() != c.data());
            }
            layout.speech_width(0.);
            assert_eq!(layout.bounds, rest.bounds);
            assert_eq!(layout.status, rest.status);
            assert_eq!(layout.editor, rest.editor);
            assert_eq!(layout.stop, rest.stop);
        }
    }

    #[test]
    fn hud_sans_shapes_russian_letters_at_body_and_control_weights() {
        let mut fonts = font_system();
        for weight in [Weight::NORMAL, Weight::MEDIUM, Weight::SEMIBOLD] {
            let text = "ЁёЙйЩщЪъЫы";
            let buffer = wrap_text(&mut fonts, text, None, 1., weight);
            let glyphs = buffer.layout_runs().flat_map(|run| run.glyphs);
            assert_eq!(
                glyphs.filter(|g| g.glyph_id != 0).count(),
                text.chars().count()
            );
        }
    }

    #[test]
    fn trusted_cards_start_with_text_inside_a_perimeter_halo() {
        let mut renderer = Renderer::new();
        let host = Rect {
            x: -800,
            y: 40,
            width: 800,
            height: 600,
        };
        for (pill, presentation) in cards("Send report") {
            let scene = Scene {
                revision: 1,
                bounds: host,
                shapes: vec![],
                pill,
            };
            let frame = renderer
                .render(&scene, host, host, &presentation, 0)
                .unwrap();
            let color = |x, y| frame.pill.pixel(x, y).unwrap();
            let violet_halo = |x, y| {
                let c = color(x, y);
                (c.red(), c.green(), c.blue()) == (124, 58, 237)
            };
            assert!((0..12).any(|x| violet_halo(x, 38)));
            let (w, h) = (frame.pill.width(), frame.pill.height());
            assert!((w - 8..w).any(|x| violet_halo(x, 38)));
            assert!((h - 8..h).any(|y| violet_halo(40, y)));
            assert!((14..46).any(|y| (18..60).any(|x| {
                let c = color(x, y);
                c.red() < 100 && c.green() < 100 && c.blue() < 100
            })));
            assert_eq!(frame.layout.status.x, 18);
        }
    }

    #[test]
    fn localized_card_controls_fit_and_stop_stays_put() {
        use crate::{desktop::InputSource, i18n::Locale};
        let mut renderer = Renderer::new();
        for scale in [1., 1.5, 2.] {
            for logical_width in [280, 640, 800] {
                let host = Rect {
                    x: -2048,
                    y: 10,
                    width: (logical_width as f32 * scale) as u32,
                    height: 1080,
                };

                for locale in Locale::ALL {
                    for (pill, presentation) in
                        cards("Enviar informe | 送信前に内容を確認してください")
                    {
                        let scene = Scene {
                            revision: 1,
                            bounds: host,
                            shapes: vec![],
                            pill,
                        };
                        let layout = PillLayout::live_with_fonts(
                            &scene,
                            host,
                            HudOptions {
                                locale,
                                scale: Some(scale),
                                ..Default::default()
                            },
                            &presentation,
                            &mut renderer.fonts,
                        );
                        let card = layout.card.as_ref().unwrap();

                        let stop = layout.stop.unwrap();
                        assert_eq!(
                            stop.x as u32 + stop.width + (18. * scale).round() as u32,
                            layout.bounds.width
                        );
                        let buttons = [
                            (layout.confirm.unwrap(), card.accept),
                            (layout.cancel.unwrap(), card.decline),
                            (stop, I18nCatalog::new(locale).text(MsgKey::BtnStop)),
                        ];
                        for (r, label) in buttons {
                            assert!(r.x >= 0 && r.x as u32 + r.width <= layout.bounds.width);
                            assert!(r.y >= 0 && r.y as u32 + r.height <= layout.bounds.height);
                            let mut sample =
                                Buffer::new_empty(Metrics::new(14. * scale, 36. * scale));
                            sample.set_text(
                                label,
                                &Attrs::new().weight(Weight::BOLD),
                                Shaping::Advanced,
                                None,
                            );
                            sample.shape_until_scroll(&mut renderer.fonts, false);
                            assert!(
                                sample.layout_runs().all(|run| run.line_w <= r.width as f32),
                                "{label:?} {r:?}"
                            );
                            for b in [
                                Some(layout.status),
                                card.timer,
                                Some(card.summary),
                                layout.confirm,
                                layout.cancel,
                                layout.stop,
                            ]
                            .into_iter()
                            .flatten()
                            .filter(|b| *b != r)
                            {
                                assert!(
                                    r.x + r.width as i32 <= b.x
                                        || b.x + b.width as i32 <= r.x
                                        || r.y + r.height as i32 <= b.y
                                        || b.y + b.height as i32 <= r.y,
                                    "{locale:?} {r:?} overlaps {b:?}"
                                );
                            }
                        }
                        assert_eq!(
                            layout.hit_test(
                                &scene.pill,
                                stop.x + 5,
                                stop.y + 5,
                                Instant::now(),
                                InputSource::Physical
                            ),
                            Some(OverlayEvent::StopClicked)
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn narrow_cards_display_the_end_of_a_wrapped_summary() {
        let mut renderer = Renderer::new();
        let host = Rect {
            x: -280,
            y: 50,
            width: 280,
            height: 600,
        };
        let a = cards("Enviar el informe del proyecto al equipo de revisión A");
        let b = cards("Enviar el informe del proyecto al equipo de revisión B");
        for (first, second) in a.into_iter().zip(b) {
            let mut paint = |(pill, presentation)| {
                let scene = Scene {
                    revision: 1,
                    bounds: host,
                    shapes: vec![],
                    pill,
                };
                let layout = PillLayout::live_with_fonts(
                    &scene,
                    host,
                    HudOptions {
                        locale: crate::i18n::Locale::Es,
                        ..Default::default()
                    },
                    &presentation,
                    &mut renderer.fonts,
                );
                renderer.pill(&scene.pill, &layout, "", None).unwrap()
            };
            assert!(paint(first).data() != paint(second).data());
        }
    }

    #[test]
    fn frosted_violet_pill_uses_light_shell_dark_ink_and_violet_medallion() {
        let mut renderer = Renderer::new();
        let host = Rect {
            x: 0,
            y: 0,
            width: 1200,
            height: 800,
        };
        let scene = Scene {
            revision: 1,
            bounds: host,
            shapes: vec![],
            pill: PillState::Ready,
        };
        let frame = renderer
            .render(&scene, host, host, &HudPresentation::None, 0)
            .unwrap();
        let pill = &frame.pill;
        // Transparent outer corner, crisp full-alpha rim, exact 240 interior opacity on light shell.
        assert_eq!(pill.pixel(0, 0).unwrap().alpha(), 0);
        assert_eq!(pill.pixel(pill.width() / 2, 0).unwrap().alpha(), 255);
        let body = pill.pixel(pill.width() / 2, 4).unwrap();
        assert_eq!(body.alpha(), 240);
        assert!(body.red() > 200 && body.green() > 195 && body.blue() > 215);
        // Skydive-inspired violet glow exists inside the left cloud medallion region.
        let has_violet_aura = (8..34).any(|y| {
            (8..34).any(|x| {
                let c = pill.pixel(x, y).unwrap();
                c.blue() > 200 && c.red() > 100 && c.blue().saturating_sub(c.green()) > 45
            })
        });
        assert!(has_violet_aura);
        // Dark high-contrast ink exists in the status text region.
        let status = frame.layout.status;
        let has_dark_ink = (status.y as u32..status.y as u32 + status.height).any(|y| {
            (status.x as u32..status.x as u32 + status.width).any(|x| {
                let c = pill.pixel(x, y).unwrap();
                c.red() < 95 && c.green() < 90 && c.blue() < 115
            })
        });
        assert!(has_dark_ink);
    }
}
