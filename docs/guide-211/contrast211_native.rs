//! Run only on Linux via the repository's private Xvfb fixture.
#![cfg(target_os = "linux")]
include!("mcp_suite.rs");
#[path = "fixtures/xvfb.rs"]
mod isolated;

#[tokio::test]
async fn guide211_contrast_mcp() {
    use deskdive::{
        control::ControlConfig,
        overlay::{HudOptions, NativeOverlay},
    };
    use x11rb::{connection::Connection, image::Image, protocol::xproto::ConnectionExt};
    if std::env::var_os("GUIDE211_CONTRAST_XVFB_CHILD").is_none() {
        let (_lock, mut xvfb) = isolated::command("158").unwrap();
        let result = xvfb
            .arg(std::env::current_exe().unwrap())
            .args(["--exact", "guide211_contrast_mcp", "--nocapture"])
            .env("GUIDE211_CONTRAST_XVFB_CHILD", "1")
            .env_remove("WAYLAND_DISPLAY")
            .status()
            .unwrap();
        assert!(result.success());
        return;
    }
    let (conn, screen) = x11rb::connect(None).unwrap();
    let root = conn.setup().roots[screen].root;
    let warp = |x, y| {
        conn.warp_pointer(x11rb::NONE, root, 0, 0, 0, 0, x, y)
            .unwrap()
            .check()
            .unwrap()
    };
    let pixel = |x, y| {
        Image::get(&conn, root, x, y, 1, 1)
            .unwrap()
            .0
            .get_pixel(0, 0)
    };
    let canvas = |id, x| {
        call(
            id,
            "overlay_annotate",
            json!({"shapes":[{"box":{"bounds":{"x":x,"y":280,"width":120,"height":100}}}]}),
        )
    };
    let mut baseline = None;
    for (mode, enabled) in [
        (ExecutionMode::Guide, false),
        (ExecutionMode::Standard, false),
        (ExecutionMode::Standard, true),
        (ExecutionMode::Guide, true),
    ] {
        warp(60, 145);
        let app =
            AppConfig::from_toml_str(&format!("version=1\n[ui]\nguide_high_contrast={enabled}\n"))
                .unwrap();
        let io = Arc::new(Harness::default());
        let hud = Arc::new(
            NativeOverlay::with_options(HudOptions {
                scale: Some(1.),
                ..Default::default()
            })
            .unwrap(),
        );
        let owner = io
            .start_with_overlay(ControlConfig::from(&app), hud.clone())
            .await;
        owner.set_execution_mode(mode).await.unwrap();
        let profile = || {
            (134..=146)
                .map(|x| pixel(x, 330) & 0xffffff)
                .collect::<Vec<u32>>()
        };
        let empty = profile();
        let old = pixel(140, 330);
        let new = pixel(400, 330);
        let r = exchange(
            &owner,
            &[call(1, "desktop_observe", json!({})), canvas(2, 140)],
        )
        .await;
        assert_eq!(
            r[1]["result"]["structuredContent"]["status"], "executed",
            "{:?}",
            r[1]
        );
        tokio::time::sleep(Duration::from_millis(120)).await;
        assert_ne!(pixel(140, 330), old);
        let first = profile();
        assert_eq!(pixel(190, 330), old);
        let bright = |row: &[u32]| {
            row.iter()
                .filter(|&&rgb| (rgb >> 16) > 150 && (rgb >> 8) & 255 > 140)
                .count()
        };
        let original = baseline.get_or_insert_with(|| first.clone());
        let active = mode == ExecutionMode::Guide && enabled;
        println!(
            "PIXELS211 {}",
            json!({"mode":mode,"enabled":enabled,"row":first,"bright":bright(&first)})
        );
        if active {
            assert!(bright(&first) > bright(original));
            assert_ne!(first, *original);
        } else {
            assert_eq!(first, *original);
        }
        owner.set_muted(true).await.unwrap();
        assert_eq!(profile(), first);
        let r = exchange(&owner, &[canvas(3, 400)]).await;
        assert_eq!(r[0]["result"]["structuredContent"]["status"], "executed");
        assert_eq!(profile(), first);
        assert_ne!(pixel(400, 330), new);
        let r = exchange(&owner, &[call(4, "overlay_annotate", json!({"shapes":[]}))]).await;
        assert_eq!(r[0]["result"]["structuredContent"]["status"], "executed");
        assert_eq!(profile(), empty);
        assert_eq!(pixel(400, 330), new);
        assert!(io.applied.lock().unwrap().is_empty());
        owner.stop().await.unwrap();
        drop(owner);
        drop(hud);
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}
