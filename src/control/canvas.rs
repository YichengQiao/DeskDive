use super::*;
use crate::{desktop::CoordinateMapper, overlay::Scene};

pub(super) struct Canvas {
    pub bounds: Rect,
    pub shapes: Vec<OverlayShape>,
}

pub(super) fn append(
    scene: &mut Scene,
    mut changes: Vec<OverlayShape>,
    frame: &Observation,
) -> Result<(), DesktopError> {
    if scene.shapes.is_empty() {
        scene.bounds = frame.bounds;
    } else if scene.bounds != frame.bounds {
        // The renderer uses one reference rectangle for every normalized point.
        let desktop = CoordinateMapper::new(frame.monitors.clone())?.bounds(None)?;
        rebase_points(&mut scene.shapes, scene.bounds, desktop)?;
        rebase_points(&mut changes, frame.bounds, desktop)?;
        scene.bounds = desktop;
    }
    scene.shapes.extend(changes);
    Ok(())
}

fn rebase_points(shapes: &mut [OverlayShape], from: Rect, to: Rect) -> Result<(), DesktopError> {
    if from == to {
        return Ok(());
    }
    let convert = |p: &mut NormPoint| -> Result<(), DesktopError> {
        let (x, y) = p.to_pixel(from)?;
        *p = NormPoint::from_pixel(to, x, y)?;
        Ok(())
    };
    for shape in shapes {
        match shape {
            OverlayShape::Circle { center, .. } => convert(center)?,
            OverlayShape::Arrow { from, to } => {
                convert(from)?;
                convert(to)?;
            }
            OverlayShape::Label { at, .. } => convert(at)?,
            OverlayShape::Box { .. } => {}
        }
    }
    Ok(())
}

pub(super) fn changes(update: &Update) -> Option<Vec<OverlayShape>> {
    Some(match update {
        Update::SceneDelta { changes, .. } => changes.clone(),
        Update::Ready(Action::Clear) => vec![],
        Update::Ready(Action::Circle { center, radius_px }) => vec![OverlayShape::Circle {
            center: *center,
            radius_px: *radius_px,
        }],
        Update::Ready(Action::Box { bounds }) => vec![OverlayShape::Box { bounds: *bounds }],
        Update::Ready(Action::Arrow { from, to }) => vec![OverlayShape::Arrow {
            from: *from,
            to: *to,
        }],
        Update::Ready(Action::Label { at, text }) => vec![OverlayShape::Label {
            at: *at,
            text: text.clone(),
        }],
        _ => return None,
    })
}

pub(super) fn point(p: NormPoint) -> bool {
    (0.0..=1.0).contains(&p.x) && (0.0..=1.0).contains(&p.y)
}
