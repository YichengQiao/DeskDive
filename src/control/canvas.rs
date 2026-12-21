use super::*;
use crate::overlay::Scene;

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
        // The renderer takes a single reference rectangle. Include both captures,
        // even if a previously annotated monitor has since been disconnected.
        let bounds = enclosing(scene.bounds, frame.bounds)?;
        rebase_points(&mut scene.shapes, scene.bounds, bounds)?;
        rebase_points(&mut changes, frame.bounds, bounds)?;
        scene.bounds = bounds;
    }
    scene.shapes.extend(changes);
    Ok(())
}

fn enclosing(a: Rect, b: Rect) -> Result<Rect, DesktopError> {
    let span = |x: i32, width: u32, y: i32, other: u32| {
        let end = (i64::from(x) + i64::from(width)).max(i64::from(y) + i64::from(other));
        u32::try_from(end - i64::from(x.min(y)))
            .map_err(|_| DesktopError::InvalidInput("canvas extent".into()))
    };
    Ok(Rect {
        x: a.x.min(b.x),
        y: a.y.min(b.y),
        width: span(a.x, a.width, b.x, b.width)?,
        height: span(a.y, a.height, b.y, b.height)?,
    })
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
