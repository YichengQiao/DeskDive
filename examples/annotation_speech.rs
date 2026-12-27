//! Manual NVDA Speech Viewer fixture. No capture, model calls or input injection.
use deskdive::{
    desktop::{NormPoint, Rect},
    overlay::{HudContext, NativeOverlay, Overlay, OverlayShape, PillState, Scene},
};
use std::time::Duration;

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let overlay = NativeOverlay::new()?;
    let frames: &[&[&str]] = &[
        &[],
        &["SaffronLark"],
        &["SaffronLark"],
        &[],
        &["QuartzHeron", "VioletBirch"],
        &["QuartzHeron", "VioletBirch"],
        &["AmberKite"],
        &[],
    ];
    for (revision, labels) in frames.iter().enumerate() {
        let scene = Scene {
            revision: revision as u64 + 1,
            bounds: Rect {
                x: 0,
                y: 0,
                width: 800,
                height: 600,
            },
            pill: PillState::Ready,
            shapes: labels
                .iter()
                .enumerate()
                .map(|(i, text)| OverlayShape::Label {
                    at: NormPoint {
                        x: 0.35,
                        y: 0.35 + 0.18 * i as f64,
                    },
                    text: (*text).to_owned(),
                })
                .collect(),
        };
        overlay.present_hud(scene, HudContext::default()).await?;
        println!("frame {} labels {}", revision + 1, labels.len());
        tokio::time::sleep(Duration::from_millis(1300)).await;
    }
    Ok(())
}
