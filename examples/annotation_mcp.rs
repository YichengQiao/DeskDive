//! Windows NVDA fixture for the standalone MCP protocol. Only the HUD is native.
//! No desktop capture, physical input, microphone or model service is used.
use std::sync::Arc;

use deskdive::{
    config::{HudAnchor, HudStyle},
    control::{ControlConfig, ExecutionMode, start_control},
    desktop::{FakeDesktop, MonitorInfo, Rect},
    host::LocalHost,
    i18n::Locale,
    mcp::serve_stdio,
    models::routing::{RoutingConfig, build_models},
    overlay::{HudOptions, NativeOverlay},
};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let display = MonitorInfo {
        id: "nvda-test".into(),
        bounds: Rect {
            x: 0,
            y: 0,
            width: 1366,
            height: 768,
        },
        scale_factor: 1.0,
        primary: true,
        work_area: None,
    };
    let desktop = Arc::new(FakeDesktop::with_monitors(vec![display])?);
    let control = start_control(
        ControlConfig {
            execution_mode: ExecutionMode::Guide,
            ..ControlConfig::default()
        },
        desktop.clone(),
        Arc::new(NativeOverlay::with_options(HudOptions {
            locale: Locale::Ru,
            anchor: HudAnchor::TopRight,
            style: HudStyle::Pill,
            ..HudOptions::default()
        })?),
        None,
        build_models(&RoutingConfig::default())?,
    )
    .await?;
    serve_stdio(&LocalHost::new(control)).await?;
    assert!(desktop.recorded().is_empty());
    Ok(())
}
