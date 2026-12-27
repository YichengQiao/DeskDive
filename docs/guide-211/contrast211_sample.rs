//! Render the same toolbar twice from DeskDive's overlay. No desktop capture.
use deskdive::{
    desktop::{NormPoint, Rect},
    overlay::{FakeOverlay, HudContext, Overlay, OverlayShape, PillState, Scene},
};
use tiny_skia::{Paint, PathBuilder, Pixmap, Stroke, Transform};
fn bar(p: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, color: [u8; 3]) {
    let mut paint = Paint::default();
    paint.set_color_rgba8(color[0], color[1], color[2], 255);
    p.fill_rect(
        tiny_skia::Rect::from_xywh(x, y, w, h).unwrap(),
        &paint,
        Transform::identity(),
        None,
    );
}
fn toolbar() -> Pixmap {
    let mut p = Pixmap::new(688, 144).unwrap();
    bar(&mut p, 0., 0., 688., 144., [26, 28, 33]);
    bar(&mut p, 16., 56., 656., 72., [48, 51, 58]);
    let mut paint = Paint::default();
    paint.set_color_rgba8(200, 206, 217, 255);
    let stroke = Stroke {
        width: 1.75,
        line_join: tiny_skia::LineJoin::Round,
        line_cap: tiny_skia::LineCap::Round,
        ..Default::default()
    };
    for i in 0..10 {
        let x = 56. + 64. * (i as f32);
        let y = 92.;
        bar(&mut p, x - 22., y - 22., 44., 44., [60, 64, 72]);
        let mut path = PathBuilder::new();
        match i {
            0 | 4 | 7 => {
                let n = if i == 0 {
                    3
                } else if i == 4 {
                    6
                } else {
                    5
                };
                for j in 0..n {
                    let a = std::f32::consts::TAU * j as f32 / n as f32;
                    let (a, b) = (x + 11. * a.sin(), y - 11. * a.cos());
                    if j == 0 {
                        path.move_to(a, b)
                    } else {
                        path.line_to(a, b)
                    }
                }
                path.close();
            }
            1 | 6 => {
                path.push_circle(x, y, 9.);
                if i == 6 {
                    path.move_to(x + 7., y + 7.);
                    path.line_to(x + 12., y + 12.);
                }
            }
            2 | 8 => {
                for k in [-8., 0., 8.] {
                    path.move_to(x - 10., y + k);
                    path.line_to(x + 10., y + k);
                    if i == 2 {
                        path.move_to(x + k, y - 10.);
                        path.line_to(x + k, y + 10.);
                    }
                }
            }
            3 | 9 => {
                path.move_to(x - 10., y);
                path.line_to(x + 10., y);
                path.move_to(x, y - 10.);
                path.line_to(x, y + 10.);
                if i == 9 {
                    path.push_circle(x, y, 7.);
                }
            }
            _ => {
                for q in [-4., 3.] {
                    path.push_rect(
                        tiny_skia::Rect::from_xywh(x - 6. + q, y - 6. + q, 13., 13.).unwrap(),
                    );
                }
            }
        }
        p.stroke_path(
            &path.finish().unwrap(),
            &paint,
            &stroke,
            Transform::identity(),
            None,
        );
    }
    p
}
#[tokio::test]
async fn draw_style_pair() {
    let bounds = Rect {
        x: 0,
        y: 0,
        width: 688,
        height: 144,
    };
    let point = |x, y| NormPoint::from_pixel(bounds, x, y).unwrap();
    let mut out = Pixmap::new(688, 288).unwrap();
    let overlay = FakeOverlay::new();
    for active in [false, true] {
        let mut p = toolbar();
        let s = Scene {
            revision: 1,
            bounds,
            pill: PillState::Ready,
            shapes: vec![
                OverlayShape::Box {
                    bounds: Rect {
                        x: 93,
                        y: 65,
                        width: 54,
                        height: 54,
                    },
                },
                OverlayShape::Circle {
                    center: point(312, 92),
                    radius_px: 27.,
                },
                OverlayShape::Arrow {
                    from: point(630, 24),
                    to: point(574, 67),
                },
                OverlayShape::Label {
                    at: point(24, 14),
                    text: if active {
                        "Guide  /  High contrast"
                    } else {
                        "Guide  /  Default"
                    }
                    .into(),
                },
            ],
        };
        overlay
            .present_hud(
                s,
                HudContext {
                    high_contrast_annotations: active,
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        let layer = overlay.render().unwrap().unwrap().canvas;
        p.draw_pixmap(
            0,
            0,
            layer.as_ref(),
            &Default::default(),
            Transform::identity(),
            None,
        );
        out.draw_pixmap(
            0,
            if active { 144 } else { 0 },
            p.as_ref(),
            &Default::default(),
            Transform::identity(),
            None,
        );
    }
    image::save_buffer(
        std::env::var("GUIDE211_SAMPLE").unwrap(),
        out.data(),
        688,
        288,
        image::ColorType::Rgba8,
    )
    .unwrap();
}
