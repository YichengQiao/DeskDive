//! Local debug probe for #299. Relative timestamps only. No separate input listener.
use super::*;
use crate::desktop::MouseButton;
use std::io::Write;

#[derive(Default)]
pub(super) struct Timing {
    down: Option<(u64, Instant)>,
    up: Option<Instant>,
    accepted: Option<(u64, Instant)>,
    waiting: bool,
}

fn offset(t: Instant, zero: Instant) -> i128 {
    if t >= zero {
        (t - zero).as_micros() as i128
    } else {
        -((zero - t).as_micros() as i128)
    }
}

impl Owner {
    pub(super) fn time_review_button(&mut self, event: &InputEvent) {
        let Some(t) = self.review_timing.as_mut() else {
            return;
        };
        if self.protected_input {
            *t = Timing::default();
            return;
        }
        let InputKind::Button {
            button: MouseButton::Left,
            pressed,
            on_overlay,
        } = event.kind
        else {
            return;
        };
        if event.source != InputSource::Physical {
            return;
        }
        if pressed {
            t.down = self
                .pending
                .as_ref()
                .filter(|_| on_overlay)
                .map(|p| (p.prompt.presentation_id, event.at));
            t.up = None;
            t.waiting = false;
        } else if let Some((id, down)) = t.down
            && t.up.is_none()
            && event.at >= down
            && event.at - down <= Duration::from_secs(3)
        {
            t.up = Some(event.at);
            if t.waiting
                && let Some((active, zero)) = t.accepted
                && id == active
            {
                let _ = writeln!(
                    std::io::stderr(),
                    "review299 followup_up_us={}",
                    offset(event.at, zero)
                );
                *t = Timing::default();
            }
        }
    }

    pub(super) fn time_review_activation(&mut self, id: u64, origin: ReviewOrigin) {
        if let Some(t) = self.review_timing.as_mut() {
            t.waiting = false;
            t.accepted = (!self.protected_input && origin == ReviewOrigin::PhysicalHud)
                .then(|| (id, Instant::now()));
        }
    }

    pub(super) fn review_motion_report(&mut self, sampled: Instant) -> Option<Report> {
        let t = self.review_timing.as_mut()?;
        let (id, zero) = t.accepted?;
        let pending = self.pending.as_ref()?;
        if self.protected_input || !pending.rechecking() || pending.prompt.presentation_id != id {
            return None;
        }
        let down = t.down.filter(|(p, at)| {
            *p == id && sampled >= *at && sampled - *at <= Duration::from_secs(3)
        });
        let up = down.and(t.up);
        t.waiting = down.is_some() && up.is_none();
        Some(Report {
            down: down.map(|d| d.1),
            up,
            zero,
            sampled,
            processed: Instant::now(),
        })
    }
}

pub(super) struct Report {
    down: Option<Instant>,
    up: Option<Instant>,
    zero: Instant,
    sampled: Instant,
    processed: Instant,
}

impl Report {
    pub(super) fn print(self) {
        let zero = self.zero;
        let stamp = |x: Option<Instant>| {
            x.map(|at| offset(at, zero).to_string())
                .unwrap_or_else(|| "unknown".into())
        };
        let _ = writeln!(
            std::io::stderr(),
            "review299 recheck_us=0 down_us={} motion_us={} processed_us={} up_us={}",
            stamp(self.down),
            offset(self.sampled, zero),
            offset(self.processed, zero),
            stamp(self.up)
        );
    }
}
