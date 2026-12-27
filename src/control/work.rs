//! One in-flight operation. Only the owner polls this future, so cancellation
//! never leaves a detached task able to inject input into a later generation.
use std::future::Future;
use tokio_util::sync::CancellationToken;

use crate::{
    desktop::{FocusMatch, Primitive, TextEntryEvidence, focus::pick_focus_window},
    models::{
        Check, Ctx, Decider, LabelQuery, Motor, MotorGoal, OsPredicate, Verify, motor::telemetry,
        parse_label_query,
    },
    overlay::{
        ConfirmPreview, HudContext, HudPresentation, PillState, ReviewPrompt, Scene,
        TrustedPresentation,
    },
};

use super::owner::session::Location;
use super::query::{self, LabelMiss, label_bounds};
use super::*;

#[derive(Debug)]
enum LabelResolution {
    Resolved(ResolvedTarget),
    Missing,
    Ambiguous,
}

pub(super) struct SemanticBinding {
    pub source: crate::host::observation::SemanticSource,
    pub sample: crate::desktop::SemanticSnapshot,
    pub geometry: Option<crate::desktop::WindowGeometry>,
    pub monitors: Vec<crate::desktop::MonitorInfo>,
}

impl Update {
    pub(super) fn node_ids(&self) -> impl Iterator<Item = u64> {
        let targets = match self {
            Self::Ready(
                Action::Move { target }
                | Action::Click { target, .. }
                | Action::Scroll { target, .. }
                | Action::Inspect {
                    target: Some(target),
                },
            ) => [Some(target), None],
            Self::Ready(Action::Drag { from, to }) => [Some(from), Some(to)],
            _ => [None, None],
        };
        targets.into_iter().filter_map(|target| match target {
            Some(Target::Node(id)) => Some(*id),
            _ => None,
        })
    }
}

pub(super) struct Work {
    pub ctx: Ctx,
    pub attempt: Option<Arc<execution::Attempt>>,
    pub binding: SurfaceBinding,
    pub topology: u64,
    pub semantic: Option<Arc<SemanticBinding>>,
    pub policy: Arc<execution::Policy>,
    #[allow(dead_code)]
    pub(super) review_policy: crate::control::ReviewPolicy,
    pub pacing: ActionPacing,
    pub post_action: PostAction,
    pub declared_transition: bool,
    pub entry: Option<TextEntryEvidence>,
    pub desktop: Arc<dyn DesktopBackend>,
    pub verify: Arc<dyn Verify>,
    pub motor: Arc<dyn Motor>,
    pub decider: Arc<dyn Decider>,
    pub decider_calls_saved: u64,
    pub continuous: bool,
    pub marker: Option<OverlayShape>,
    pub location: Option<Location>,
    pub overlay: Arc<dyn Overlay>,
    pub capture_request: CaptureRequest,
    pub capture_failed: std::sync::atomic::AtomicBool,
    /// Client captures return to their own slot and never become Brain feedback.
    pub client_frame: bool,
    pub last: Option<Observation>,
}

impl Workflow {
    /// Compute once at acceptance. Owner carries this same instant in the
    /// context (including waits) and in each actuating attempt through review.
    pub fn deadline(accepted_at: Instant, turn: Instant, grant: Option<Instant>) -> Instant {
        let limit = accepted_at + Duration::from_secs(block::WORKFLOW_DEADLINE_SECS);
        limit.min(turn).min(grant.unwrap_or(turn))
    }
}

// A sequence of inconclusive tool results must not drive an unbounded
// re-plan / re-apply loop, even if the model varies its proposed coordinates.
#[derive(Default)]
pub(super) struct VerifyBudget {
    misses: u8,
}

impl VerifyBudget {
    pub fn exhausted(&mut self, result: &Result<ResultMsg, ControlError>) -> bool {
        match result {
            Ok(ResultMsg::Verified(Evidence {
                verdict: Verdict::Confirmed { .. },
                ..
            })) => self.misses = 0,
            Ok(ResultMsg::Verified(_) | ResultMsg::AppliedUnverified { .. }) => self.misses += 1,
            _ => return false,
        }
        self.misses >= 3
    }
}

struct OptionClick<'a> {
    target: &'a Target,
    button: MouseButton,
    count: u8,
    modifiers: &'a [crate::models::ClickModifier],
    transition: bool,
    option: &'a str,
}

impl Work {
    // Owner builds fresh work for review and verification. A new model timeout
    // cannot extend the original grant or the accepted workflow.
    fn deadline(&self) -> Instant {
        self.attempt
            .as_ref()
            .map_or(self.ctx.deadline, |a| a.deadline.min(self.ctx.deadline))
    }

    /// Focus evidence can lag the press that moved focus into a field.
    /// Poll briefly for a conclusive sample; protected and unavailable
    /// samples stop at once so refusal and platform defaults are unchanged.
    pub(super) async fn settled_entry_evidence(&self) -> Result<TextEntryEvidence, ControlError> {
        let settle = Instant::now() + Duration::from_millis(600);
        let deadline = self
            .attempt
            .as_ref()
            .map_or(settle, |a| settle.min(a.deadline));
        loop {
            let current = self.wait(self.desktop.text_entry_evidence()).await?;
            if matches!(
                current,
                TextEntryEvidence::Clear
                    | TextEntryEvidence::Protected
                    | TextEntryEvidence::Unavailable
            ) || Instant::now() >= deadline
            {
                return Ok(current);
            }
            self.wait(async {
                tokio::time::sleep(Duration::from_millis(50)).await;
                Ok::<(), ControlError>(())
            })
            .await?;
        }
    }

    /// Node numbers are local to a traversal. They are never motor queries.
    pub(super) fn node_location(
        &self,
        id: u64,
        screen: Rect,
    ) -> Result<(NormPoint, Rect), RefusalCode> {
        let binding = self.semantic.as_ref().ok_or(RefusalCode::StaleContext)?;
        let node = binding
            .sample
            .nodes
            .iter()
            .find(|n| u64::from(n.id) == id)
            .ok_or(RefusalCode::StaleTarget)?;
        if node.protected {
            return Err(RefusalCode::ProtectedEntry);
        }
        let bounds = node.bounds.ok_or(RefusalCode::StaleTarget)?;
        let center =
            crate::models::motor::center(bounds, screen).map_err(|_| RefusalCode::StaleTarget)?;
        Ok((center, bounds))
    }

    /// Re-sample off the input loop, before policy and again after confirmation.
    /// The press edge still uses only the ordinary lightweight native preflight.
    pub(super) async fn check_nodes(
        &self,
        update: &Update,
        frame: &Observation,
    ) -> Result<bool, RefusalCode> {
        use RefusalCode::{ProtectedEntry, StaleContext, StaleTarget};
        let binding = self.semantic.as_ref().ok_or(StaleContext)?;
        let sample = &binding.sample;
        let access = &binding.source.access;
        if self.binding.kind != SurfaceKind::Native
            || access.session_id != self.ctx.session_id
            || access.generation_id != self.ctx.generation_id
            || access.binding != self.binding
            || self.desktop.binding() != self.binding
            || sample.binding != self.binding.reference
            || access.topology_revision != self.topology
            || sample.topology_revision != self.topology
            || frame.monitors != binding.monitors
        {
            return Err(StaleContext);
        }
        let window = binding.geometry.ok_or(StaleTarget)?;
        if sample.window.id.trim().is_empty()
            || self.desktop.window_identity(frame).as_ref() != Some(&sample.window)
            || execution::window_geometry(self.desktop.as_ref(), frame) != Some(window)
        {
            return Err(StaleTarget);
        }
        let now = || access.clock_origin.elapsed().as_micros() as u64;
        let started = now();
        let live = self
            .wait(binding.source.snapshot())
            .await
            .map_err(|_| StaleContext)?;
        if live.binding != sample.binding || live.topology_revision != sample.topology_revision {
            return Err(StaleContext);
        }
        if sample.sampled_mono_us > started
            || !(started..=now()).contains(&live.sampled_mono_us)
            || live.window != sample.window
        {
            return Err(StaleTarget);
        }
        let mut review = false;
        for id in update.node_ids() {
            let (center, bounds) = self.node_location(id, frame.bounds)?;
            // The coordinator admits only parent-first trees with unique IDs.
            // Compare the entire path, without rejecting unrelated sibling edits.
            let mut current = Some(id);
            while let Some(node_id) = current {
                let node = live
                    .nodes
                    .iter()
                    .find(|n| u64::from(n.id) == node_id)
                    .ok_or(StaleTarget)?;
                if node.protected {
                    return Err(ProtectedEntry);
                }
                if !sample.nodes.contains(node) {
                    return Err(StaleTarget);
                }
                review |= node.name.as_deref().is_some_and(gate::destructive);
                current = node.parent.map(u64::from);
            }
            let visible = window.visible_frame_bounds.unwrap_or(window.outer_bounds);
            crate::models::motor::center(bounds, visible).map_err(|_| StaleTarget)?;
            let point = center.to_pixel(frame.bounds).map_err(|_| StaleTarget)?;
            if (!frame.monitors.is_empty()
                && !frame
                    .monitors
                    .iter()
                    .any(|m| m.bounds.contains(point.0, point.1)))
                || self.hit_window(point, &sample.window).await?.as_ref() != Some(&sample.window)
            {
                return Err(StaleTarget);
            }
        }
        Ok(review)
    }

    // A short advisory call may expire independently of the enclosing action.
    pub(super) async fn decide<T>(
        &self,
        start: impl FnOnce(&dyn Decider, Ctx) -> crate::models::decider::Decision<T>,
    ) -> Result<T, ModelError> {
        let deadline = self
            .deadline()
            .min(Instant::now() + Duration::from_millis(2500));
        let token = self.ctx.cancellation_token.child_token();
        let _cancel = token.clone().drop_guard();
        let ctx = Ctx {
            deadline,
            cancellation_token: token,
            ..self.ctx.clone()
        };
        tokio::select! {
            biased;
            _ = self.ctx.cancellation_token.cancelled() => Err(ModelError::Cancelled),
            _ = tokio::time::sleep_until(deadline) => Err(ModelError::DeadlineExceeded),
            result = start(self.decider.as_ref(), ctx) => result,
        }
    }

    pub async fn wait<T, E: Into<ControlError>>(
        &self,
        future: impl Future<Output = Result<T, E>>,
    ) -> Result<T, ControlError> {
        tokio::select! {
            biased;
            _ = self.ctx.cancellation_token.cancelled() => Err(ModelError::Cancelled.into()),
            _ = tokio::time::sleep_until(self.deadline()) => {
                self.ctx.cancellation_token.cancel();
                Err(ModelError::DeadlineExceeded.into())
            }
            result = future => result.map_err(Into::into),
        }
    }

    pub(super) async fn present_review(
        &self,
        mut scene: Scene,
        mut context: HudContext,
        mut prompt: ReviewPrompt,
        preview: Option<ConfirmPreview>,
        timeout: Duration,
        workflow_deadline: Option<Instant>,
    ) -> Result<(), ControlError> {
        scene.shapes.clear();
        let limit = workflow_deadline.map_or(self.deadline(), |d| d.min(self.deadline()));
        prompt.deadline = prompt.deadline.min(limit);
        self.wait(self.overlay.present_trusted(
            scene.clone(),
            context.clone(),
            TrustedPresentation::DesktopReview {
                prompt: prompt.clone(),
                preview: preview.clone(),
            },
        ))
        .await?;
        // The trusted slot has acknowledged the draw. Synchronize its immutable
        // countdown with the owner, keeping the same target and presentation ID
        // so the native 250 ms settle guard is neither bypassed nor restarted.
        prompt.deadline = (Instant::now() + timeout).min(limit);
        scene.pill = PillState::Reviewing(prompt.clone());
        context.presentation =
            HudPresentation::Trusted(TrustedPresentation::DesktopReview { prompt, preview });
        self.wait(self.overlay.present_hud(scene, context)).await
    }

    pub(super) async fn capture_raw(
        &self,
        request: CaptureRequest,
        stop: Option<&CancellationToken>,
    ) -> Result<Observation, ControlError> {
        let result = self.observe(request, stop).await;
        self.capture_failed
            .store(result.is_err(), std::sync::atomic::Ordering::Relaxed);
        result
    }

    async fn observe(
        &self,
        request: CaptureRequest,
        stop: Option<&CancellationToken>,
    ) -> Result<Observation, ControlError> {
        if stop.is_some_and(CancellationToken::is_cancelled)
            || self.ctx.cancellation_token.is_cancelled()
        {
            return Err(ModelError::Cancelled.into());
        }
        if Instant::now() >= self.deadline() {
            self.ctx.cancellation_token.cancel();
            return Err(ModelError::DeadlineExceeded.into());
        }
        let observe = async {
            self.wait(self.overlay.hide_for_capture()).await?;
            self.wait(self.desktop.observe(request)).await
        };
        let result = match stop {
            Some(local) => tokio::select! {
                biased;
                _ = local.cancelled() => Err(ModelError::Cancelled.into()),
                frame = observe => frame,
            },
            None => observe.await,
        };
        // Local playback completion must drain restoration without cancelling the command.
        let restored = self.overlay.restore_after_capture().await;
        match result {
            Ok(observation) => {
                restored?;
                if Instant::now() >= self.deadline() {
                    self.ctx.cancellation_token.cancel();
                    return Err(ModelError::DeadlineExceeded.into());
                }
                Ok(observation)
            }
            Err(ControlError::Model(ModelError::Cancelled))
                if stop.is_some_and(CancellationToken::is_cancelled)
                    && !self.ctx.cancellation_token.is_cancelled() =>
            {
                restored?;
                Err(ModelError::Cancelled.into())
            }
            Err(err) => Err(err),
        }
    }

    pub async fn release_all(&self) -> Result<(), ControlError> {
        let started = Instant::now();
        let result = self.desktop.release_all_inputs().await;
        telemetry::record_release(started.elapsed());
        Ok(result?)
    }

    pub async fn capture(&mut self, request: CaptureRequest) -> Result<Observation, ControlError> {
        let observation = self.capture_raw(request.clone(), None).await?;
        self.capture_request = request;
        self.last = Some(observation.clone());
        Ok(observation)
    }

    pub async fn before(&mut self) -> Result<Observation, ControlError> {
        match &self.last {
            Some(value) => Ok(value.clone()),
            None => self.capture(self.capture_request.clone()).await,
        }
    }

    // A failed refresh after an input cannot leave its original frame current.
    pub async fn after(&mut self, receipt: Receipt) -> Result<Observation, ResultMsg> {
        self.last = None;
        let capture = || async {
            self.capture_raw(self.capture_request.clone(), None)
                .await
                .map_err(|err| ResultMsg::AppliedUnverified {
                    receipt,
                    reason: format!("Action executed. Capture failed: {err}"),
                })
        };
        let mut frame = capture().await?;
        // A capture already in flight at dispatch cannot verify the action.
        // Allow one more sample, with no change to idle capture cadence.
        if frame.captured_at < receipt.completed_at && self.attempt.is_some() {
            frame = capture().await?;
        }
        if frame.captured_at < receipt.completed_at {
            self.capture_failed
                .store(true, std::sync::atomic::Ordering::Relaxed);
            return Err(ResultMsg::AppliedUnverified {
                receipt,
                reason: "Action executed. No fresh observation available.".into(),
            });
        }
        self.last = Some(frame.clone());
        Ok(frame)
    }

    pub(super) async fn apply_now(
        &self,
        frame: &Observation,
        primitive: Primitive,
    ) -> Result<Receipt, ControlError> {
        if self.ctx.cancellation_token.is_cancelled() {
            return Err(DesktopError::Cancelled.into());
        }
        if self
            .ctx
            .execution_mode
            .is_stricter_than(ExecutionMode::StepConfirm)
        {
            return Err(ControlError::InvalidRequest(
                "Desktop input disabled".into(),
            ));
        }
        self.apply_edge(frame, primitive, None, self.deadline())
            .await
    }

    // A step resolved at dispatch has no prior confirmation for this decision.
    pub(super) async fn evaluate_at_dispatch(
        &self,
        frame: &Observation,
        step: ResolvedStep,
    ) -> Result<(), ControlError> {
        let pin = ResolvedAction {
            observation_id: frame.observation_id,
            bounds: frame.bounds,
            step,
        };
        if let PolicyDecision::RequireReview { .. } = self.evaluate(frame, &pin).await? {
            let a = self.attempt.as_ref().expect("admitted step");
            return Err(a.refuse(RefusalCode::ConfirmationUnavailable));
        }
        Ok(())
    }

    pub(super) async fn apply_edge(
        &self,
        frame: &Observation,
        primitive: Primitive,
        press: Option<NormPoint>,
        deadline: Instant,
    ) -> Result<Receipt, ControlError> {
        use DispatchDisposition::*;
        let a = self.attempt.as_ref().ok_or(ControlError::Unavailable)?;
        if a.effect != Effect::DesktopInput || self.binding.kind != SurfaceKind::Native {
            return Err(a.refuse(RefusalCode::InputUnavailable));
        }
        let id = frame.observation_id;
        let deadline = deadline.min(a.deadline).min(self.ctx.deadline);
        let release = matches!(primitive, Primitive::Release { .. });
        let sampled_move =
            <dyn DesktopBackend>::sample_timing() && matches!(primitive, Primitive::Move { .. });
        let target = |point: NormPoint| -> Result<ResolvedTarget, DesktopError> {
            Ok(ResolvedTarget {
                point: point.to_pixel(frame.bounds)?,
                bounds: None,
            })
        };
        let anchor = match &primitive {
            Primitive::Move { point }
            | Primitive::Click { point, .. }
            | Primitive::Scroll { target: point, .. }
            | Primitive::Drag { from: point, .. } => Some(target(*point)?.point),
            Primitive::Press { .. } => {
                Some(target(press.ok_or(DesktopError::StaleObservation(id))?)?.point)
            }
            _ => None,
        };
        if a.bound.get().is_none() && !release {
            let step = match &primitive {
                Primitive::Move { point } => ResolvedStep::Move(target(*point)?),
                Primitive::Click {
                    point,
                    button,
                    count,
                    modifiers,
                } => ResolvedStep::Click {
                    target: target(*point)?,
                    button: *button,
                    count: *count,
                    modifiers: modifiers.clone(),
                    transition: false,
                    option: None,
                },
                Primitive::Drag { from, to, .. } => ResolvedStep::Drag {
                    from: target(*from)?,
                    to: target(*to)?,
                },
                Primitive::Scroll { target: p, delta } => ResolvedStep::Scroll {
                    target: target(*p)?,
                    delta: *delta,
                },
                Primitive::Key { chord } => ResolvedStep::Key {
                    chord: chord.clone(),
                },
                Primitive::Text(text) => ResolvedStep::Text(text.clone()),
                Primitive::SetValue { value } => ResolvedStep::TypeText {
                    target: None,
                    text: value.clone(),
                    mode: crate::models::TextMode::Append,
                    mechanism: crate::models::TextMechanism::SetValue,
                },
                _ => return Err(a.refuse(RefusalCode::StaleContext)),
            };
            self.evaluate_at_dispatch(frame, step).await?;
        }
        // Held travel is checked by the trajectory. A wheel edge is a
        // separate effect, even when it shares a row with button up.
        let pin =
            if release || (sampled_move && a.progress.lock().unwrap().dispatch != NotDispatched) {
                None
            } else if let Primitive::Scroll {
                target: point,
                delta,
            } = &primitive
                && <dyn DesktopBackend>::sample_timing()
            {
                Some((
                    tokio::time::timeout_at(
                        deadline,
                        self.sampled_scroll(frame, target(*point)?, *delta),
                    )
                    .await
                    .map_err(|_| a.refuse(RefusalCode::StaleTarget))??,
                    None,
                ))
            } else {
                // The first approach sample can precede the pickup point.
                let anchor = if sampled_move {
                    a.bound
                        .get()
                        .expect("bound trajectory")
                        .request()
                        .target
                        .anchor
                } else {
                    anchor
                };
                Some(self.preflight_edge(frame, anchor).await?)
            };
        if !release && (Instant::now() >= deadline || self.ctx.cancellation_token.is_cancelled()) {
            return Err(DesktopError::Cancelled.into());
        }
        let sent = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let action = self.desktop.apply_paced(
            id,
            primitive,
            self.pacing,
            self.ctx.cancellation_token.clone(),
        );
        let result = if let Some((pin, destination)) = pin {
            let foreground = pin.evidence.foreground.clone();
            let dispatch = <dyn DesktopBackend>::with_target_detail(
                pin,
                destination,
                deadline,
                sent.clone(),
                a.elevated.clone(),
                action,
            );
            self.wait(
                self.policy
                    .track_entry(self.binding.reference, foreground, dispatch),
            )
            .await
        } else if sampled_move {
            // Keep the trajectory deadline in force after the actuator lock.
            // Sampled motion uses only Action::check, with no hit or focus probe.
            let bound = a.bound.get().expect("preflighted trajectory");
            self.wait(<dyn DesktopBackend>::with_target(
                bound.request().target.clone(),
                deadline,
                sent.clone(),
                action,
            ))
            .await
        } else {
            self.wait(action).await
        };
        a.record_edge(id, &result, sent.load(std::sync::atomic::Ordering::Relaxed));
        result
    }

    pub(super) fn record_pointer(
        &mut self,
        frame: &Observation,
        from: Option<NormPoint>,
        to: NormPoint,
    ) -> Result<(), DesktopError> {
        self.location = Some(Location::new(
            frame,
            from.map(|point| point.to_pixel(frame.bounds)).transpose()?,
            to.to_pixel(frame.bounds)?,
        )?);
        Ok(())
    }

    pub async fn apply(
        &mut self,
        frame: &Observation,
        primitive: Primitive,
    ) -> Result<Receipt, ControlError> {
        match primitive {
            Primitive::Move { point }
            | Primitive::Click { point, .. }
            | Primitive::Scroll { target: point, .. } => self.record_pointer(frame, None, point)?,
            Primitive::Drag { from, to, .. } => self.record_pointer(frame, Some(from), to)?,
            _ => {}
        }
        // Even a backend returning immediately must give pending takeover events
        // a chance to preempt the next primitive in a burst.
        tokio::task::yield_now().await;
        #[cfg(windows)]
        if matches!(primitive, Primitive::Text(_))
            && let Some(attempt) = &self.attempt
        {
            return crate::desktop::win32::TEXT_STEP
                .scope(attempt.step.clone(), self.apply_now(frame, primitive))
                .await;
        }
        #[cfg(target_os = "macos")]
        if let Some(focus @ TextEntryEvidence::UnknownFocus { .. }) = self.entry.take() {
            let apply = self.apply_now(frame, primitive);
            return crate::desktop::macos::protected::with_reviewed_focus(focus, apply).await;
        }
        self.apply_now(frame, primitive).await
    }

    pub(super) async fn resolve(
        &self,
        update: &Update,
        frame: &Observation,
        source: Rect,
    ) -> Result<ResolvedAction, ControlError> {
        let step = match update {
            Update::StillExport => ResolvedStep::StillExport,
            Update::Ready(Action::Move { target }) => {
                ResolvedStep::Move(self.step_target(frame, source, target, "move").await?)
            }
            Update::Ready(Action::Click {
                target,
                button,
                count,
                modifiers,
                transition,
                option,
            }) => ResolvedStep::Click {
                target: self.step_target(frame, source, target, "click").await?,
                button: *button,
                count: *count,
                modifiers: modifiers.clone(),
                transition: *transition,
                option: option.clone(),
            },
            Update::Ready(Action::Scroll { target, delta }) => ResolvedStep::Scroll {
                target: self.step_target(frame, source, target, "scroll").await?,
                delta: *delta,
            },
            Update::Ready(Action::Drag { from, to }) => ResolvedStep::Drag {
                from: self.step_target(frame, source, from, "drag.from").await?,
                to: self.step_target(frame, source, to, "drag.to").await?,
            },
            Update::Ready(Action::Key { chord }) => ResolvedStep::Key {
                chord: chord.clone(),
            },
            Update::Ready(Action::Text(text)) => ResolvedStep::Text(text.clone()),
            Update::Ready(Action::TypeText {
                text,
                target,
                mode,
                mechanism,
            }) => ResolvedStep::TypeText {
                target: match target {
                    Some(target) => {
                        Some(self.step_target(frame, source, target, "type_text").await?)
                    }
                    None => None,
                },
                text: text.clone(),
                mode: *mode,
                mechanism: *mechanism,
            },
            Update::Ready(Action::Inspect {
                target: Some(target),
            }) => ResolvedStep::Inspect {
                target: self.step_target(frame, source, target, "inspect").await?,
            },
            Update::Ready(Action::HandleDialog { action, text }) => ResolvedStep::HandleDialog {
                action: *action,
                text: text.clone(),
            },
            Update::Ready(Action::ChooseFile { mode, path, paths }) => {
                let paths = match path {
                    Some(path) => vec![path.clone()],
                    None => paths.clone(),
                };
                ResolvedStep::ChooseFile { mode: *mode, paths }
            }
            Update::SemanticAction { intent, target, .. } => {
                match intent.to_ascii_lowercase().as_str() {
                    "open_url" => ResolvedStep::OpenUrl(target.clone()),
                    "launch_app" => {
                        ResolvedStep::LaunchApp(native::resolve_launch(self, target).await?)
                    }
                    "focus_window" => ResolvedStep::FocusWindow(target.clone()),
                    "clipboard_paste" if target.is_empty() => ResolvedStep::Key {
                        chord: self.desktop.paste_chord(),
                    },
                    "clipboard_paste" => ResolvedStep::Text(target.clone()),
                    name if name == "click" || gate::destructive(name) => ResolvedStep::Click {
                        target: self
                            .locate(frame, source, &Target::Query(target.clone()), "click")
                            .await?,
                        button: MouseButton::Left,
                        count: 1,
                        modifiers: Vec::new(),
                        transition: false,
                        option: None,
                    },
                    _ => {
                        return Err(ControlError::InvalidRequest(
                            "Unsupported semantic action".into(),
                        ));
                    }
                }
            }
            Update::Block(_) => {
                return Err(ControlError::InvalidRequest(
                    "Action block resolution pending scheduler integration".into(),
                ));
            }
            _ => {
                return Err(ControlError::InvalidRequest(
                    "Unsupported desktop action".into(),
                ));
            }
        };
        Ok(ResolvedAction {
            observation_id: frame.observation_id,
            bounds: frame.bounds,
            step,
        })
    }

    /// Resolve an exact visible label (optionally scoped to one row) against
    /// a fresh semantic snapshot sampled now. Direct-motor labels cannot rely
    /// on grounding, and a fresh sample also sees controls such as open menus
    /// that did not exist in the admission-time tree. Boxed so the retry state
    /// does not inflate every workflow future on the test/runtime stack.
    fn label_target<'a>(
        &'a self,
        query: &'a LabelQuery,
    ) -> std::pin::Pin<Box<dyn Future<Output = Result<LabelResolution, ControlError>> + Send + 'a>>
    {
        Box::pin(self.label_target_inner(query))
    }

    async fn label_target_inner(
        &self,
        query: &LabelQuery,
    ) -> Result<LabelResolution, ControlError> {
        let deadline = Instant::now() + Duration::from_millis(800);
        loop {
            let snapshot = if let Some(binding) = &self.semantic {
                let sample = binding
                    .source
                    .snapshot()
                    .await
                    .map_err(ControlError::Desktop)?;
                if sample.binding != self.binding.reference
                    || sample.topology_revision != self.topology
                    || sample.window.id.trim().is_empty()
                {
                    return Ok(LabelResolution::Missing);
                }
                sample
            } else {
                let Some(coordinator) = crate::desktop::semantic::platform(Instant::now()) else {
                    return Err(ControlError::Desktop(DesktopError::Unavailable(
                        "label targets require a semantic snapshot provider".into(),
                    )));
                };
                coordinator
                    .semantic_only(
                        false,
                        self.binding,
                        self.topology,
                        &[],
                        crate::desktop::semantic::SnapshotLimits {
                            nodes: 512,
                            depth: 32,
                            string_bytes: 64 * 1024,
                            timeout: Duration::from_millis(1500),
                        },
                    )
                    .await
                    .map_err(ControlError::Desktop)?
                    .ok_or_else(|| {
                        ControlError::Desktop(DesktopError::Unavailable(
                            "label targets require a semantic snapshot".into(),
                        ))
                    })?
            };
            match label_bounds(&snapshot.nodes, query) {
                Ok(bounds) => {
                    return Ok(LabelResolution::Resolved(ResolvedTarget {
                        point: (
                            bounds.x + (bounds.width / 2) as i32,
                            bounds.y + (bounds.height / 2) as i32,
                        ),
                        bounds: Some(bounds),
                    }));
                }
                Err(LabelMiss::Ambiguous) => return Ok(LabelResolution::Ambiguous),
                Err(LabelMiss::Missing) => {}
            }
            // A newly shown WebView can answer the first AX traversal with only
            // window chrome. Retry an obviously incomplete cold tree briefly;
            // a populated tree that lacks the label fails closed at once.
            if snapshot.nodes.len() >= 64 || Instant::now() >= deadline {
                return Ok(LabelResolution::Missing);
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// Target resolution for guarded steps: explicit label queries resolve
    /// portably through the semantic provider; Click/TypeText also accept a raw
    /// label query. Everything else keeps the existing locate path.
    async fn step_target(
        &self,
        frame: &Observation,
        source: Rect,
        target: &Target,
        operation: &'static str,
    ) -> Result<ResolvedTarget, ControlError> {
        if let Target::Query(query) = target {
            if let Some(parsed) = parse_label_query(query) {
                let description = parsed.describe();
                return match self.label_target(&parsed).await? {
                    LabelResolution::Resolved(resolved) => Ok(resolved),
                    LabelResolution::Missing => Err(ControlError::InvalidRequest(format!(
                        "Label target not found: {description}"
                    ))),
                    LabelResolution::Ambiguous => Err(ControlError::InvalidRequest(format!(
                        "Label target is ambiguous: {description}"
                    ))),
                };
            }
            if self.semantic.is_some()
                && matches!(operation, "click" | "type_text")
                && !crate::models::motor::is_explicit_query(query)
                && let Ok(LabelResolution::Resolved(resolved)) =
                    self.label_target(&LabelQuery::Label(query.clone())).await
            {
                return Ok(resolved);
            }
        }
        self.locate(frame, source, target, operation).await
    }

    async fn drive_fresh(
        &mut self,
        before: &mut Observation,
        goal: MotorGoal,
        pin: Option<&ResolvedAction>,
    ) -> Result<(Receipt, Option<Rect>), ControlError> {
        if let Some(pin) = pin {
            let point = |(x, y)| NormPoint::from_pixel(before.bounds, x, y);
            let primitive = match &pin.step {
                ResolvedStep::Move(target) => Primitive::Move {
                    point: point(target.point)?,
                },
                ResolvedStep::Click {
                    target,
                    button,
                    count,
                    modifiers,
                    ..
                } => Primitive::Click {
                    point: point(target.point)?,
                    button: *button,
                    count: *count,
                    modifiers: modifiers.clone(),
                },
                ResolvedStep::Scroll { target, delta } => Primitive::Scroll {
                    target: point(target.point)?,
                    delta: *delta,
                },
                ResolvedStep::Drag { from, to } => Primitive::Drag {
                    from: point(from.point)?,
                    to: point(to.point)?,
                    button: MouseButton::Left,
                },
                _ => {
                    return Err(ControlError::ReviewRejected(
                        ReviewRejection::EvidenceUnavailable,
                    ));
                }
            };
            let roi = match &pin.step {
                ResolvedStep::Click { target, .. } | ResolvedStep::Scroll { target, .. } => {
                    motion::target_roi(before.bounds, *target, None)
                }
                ResolvedStep::Drag { from, to } => {
                    motion::target_roi(before.bounds, *from, Some(*to))
                }
                _ => None,
            };
            let receipt = self.apply(before, primitive).await?;
            return Ok((receipt, roi));
        }
        if self.continuous
            && motion::needs_continuous_samples(&goal)
            && before.captured_at.elapsed() >= motion::FRAME_PERIOD
        {
            *before = self.capture(self.capture_request.clone()).await?;
        }
        self.drive(before, goal).await
    }

    /// Refresh the live foreground observation whenever `before` appears to
    /// match the requested window (whether `before` came from cache or from
    /// before async `list_windows()`), updating `Owner`'s progress baseline so
    /// subsequent activation compares live pre-activation against post-activation.
    async fn confirm_already_focused(
        &mut self,
        before: &mut Observation,
        before_out: Option<&mut Observation>,
        started_at: Instant,
        matches: impl Fn(&Observation) -> bool,
    ) -> Result<Option<ResultMsg>, ControlError> {
        if !matches(before) {
            return Ok(None);
        }
        *before = self.capture(self.capture_request.clone()).await?;
        if let Some(baseline) = before_out {
            *baseline = before.clone();
        }
        Ok(matches(before).then(|| {
            self.attempt
                .as_ref()
                .unwrap()
                .mark(before.observation_id, DispatchDisposition::AlreadySatisfied);
            ResultMsg::Verified(Evidence {
                observation_id: before.observation_id,
                verdict: Verdict::Confirmed {
                    reason: "Window already focused".into(),
                },
                elapsed: started_at.elapsed(),
            })
        }))
    }

    pub(super) async fn export_still(
        &self,
        settings: crate::config::ScreenshotSettings,
        original: Option<Box<Observation>>,
        mut scene: Scene,
        mut context: HudContext,
    ) -> ResultMsg {
        use crate::i18n::MsgKey::{StillExportFailed, StillExportSaved, StillExportSaving};
        let save = async {
            let source = match original {
                Some(frame) => *frame,
                None => self
                    .capture_raw(self.capture_request.clone(), None)
                    .await
                    .ok()?,
            };
            if source.observation_id == 0
                || source.frame.len() > crate::desktop::FRAME_HISTORY_BYTES
                || !self.overlay.is_visible_surface()
            {
                return None;
            }
            scene.shapes.clear();
            context.notice = Some(StillExportSaving);
            self.wait(self.overlay.present_hud(scene.clone(), context.clone()))
                .await
                .ok()?;
            let cancel = self.ctx.cancellation_token.clone();
            let pixels = source.frame.clone();
            let staged = tokio::task::spawn_blocking(move || {
                let mut png = std::io::Cursor::new(Vec::new());
                pixels.write_to(&mut png, image::ImageFormat::Png).ok()?;
                crate::screenshots::stage_png(&settings, png.get_ref(), &cancel).ok()
            })
            .await
            .ok()??;
            // Poll any queued cancellation before allowing publication.
            tokio::task::yield_now().await;
            if self.ctx.cancellation_token.is_cancelled()
                || Instant::now() >= self.deadline()
                || !self.overlay.is_visible_surface()
            {
                return None;
            }
            self.preflight(&source, None).await.ok()?;
            tokio::task::spawn_blocking(move || staged.commit())
                .await
                .ok()?
                .ok()?;
            self.attempt
                .as_ref()?
                .mark(source.observation_id, DispatchDisposition::Dispatched);
            Some(source.observation_id)
        }
        .await;
        if !self.ctx.cancellation_token.is_cancelled() {
            context.notice = Some(if save.is_some() {
                StillExportSaved
            } else {
                StillExportFailed
            });
            let _ = self.wait(self.overlay.present_hud(scene, context)).await;
        }
        save.map_or_else(
            || ResultMsg::Failed(STILL_EXPORT_UNAVAILABLE.into()),
            |observation_id| ResultMsg::StillExported { observation_id },
        )
    }

    pub async fn execute(
        &mut self,
        update: Update,
        instant: bool,
        pin: Option<&ResolvedAction>,
        before_out: Option<&mut Observation>,
    ) -> Result<ResultMsg, ControlError> {
        self.ctx.deadline = self.deadline();
        let result = telemetry::scope_motion(Box::pin(
            self.execute_inner(update, instant, pin, before_out),
        ))
        .await;
        if result.is_err()
            && let Some(a) = &self.attempt
            && a.elevated.load(std::sync::atomic::Ordering::Relaxed)
        {
            let p = a.progress.lock().unwrap();
            if p.refusal == Some(RefusalCode::InputUnavailable)
                && p.dispatch == DispatchDisposition::NotDispatched
            {
                return Ok(ResultMsg::Failed(
                    a.refusal_detail(RefusalCode::InputUnavailable).into(),
                ));
            }
        }
        result
    }

    async fn before_native(
        &self,
        frame: &Observation,
        destination: Option<&str>,
        focus: Option<&str>,
    ) -> Result<(), ControlError> {
        let a = self.attempt.as_ref().unwrap();
        if a.bound.get().is_none()
            && let Some(query) = focus
        {
            // A focus lookup can refresh its baseline while enumerating windows.
            self.evaluate_at_dispatch(frame, ResolvedStep::FocusWindow(query.into()))
                .await?;
        }
        if self.binding.kind != SurfaceKind::Native
            || a.bound
                .get()
                .and_then(|b| b.request().destination.as_ref())
                .is_some_and(|w| Some(w.id.as_str()) != destination)
        {
            return Err(a.refuse(RefusalCode::StaleTarget));
        }
        self.preflight(frame, None).await?;
        a.mark(frame.observation_id, DispatchDisposition::Uncertain);
        Ok(())
    }

    async fn fresh_semantic_snapshot(
        &self,
        frame: Option<&Observation>,
    ) -> Result<Option<crate::desktop::SemanticSnapshot>, ControlError> {
        let snapshot = if let Some(binding) = &self.semantic {
            binding
                .source
                .snapshot()
                .await
                .map_err(ControlError::Desktop)?
        } else if let Some(coordinator) = crate::desktop::semantic::platform(Instant::now()) {
            coordinator
                .semantic_only(
                    false,
                    self.binding,
                    self.topology,
                    &[],
                    crate::desktop::semantic::SnapshotLimits {
                        nodes: 512,
                        depth: 32,
                        string_bytes: 64 * 1024,
                        timeout: Duration::from_millis(1500),
                    },
                )
                .await
                .map_err(ControlError::Desktop)?
                .ok_or_else(|| {
                    ControlError::Desktop(DesktopError::Unavailable(
                        "semantic snapshot unavailable".into(),
                    ))
                })?
        } else {
            return Ok(None);
        };
        if snapshot.binding != self.binding.reference
            || snapshot.topology_revision != self.topology
            || snapshot.window.id.trim().is_empty()
        {
            return Err(ControlError::Desktop(DesktopError::Preflight(
                RefusalCode::StaleContext,
            )));
        }
        if let Some(frame) = frame
            && let Some(identity) = self.desktop.window_identity(frame)
            && snapshot.window != identity
        {
            return Err(ControlError::Desktop(DesktopError::Preflight(
                RefusalCode::StaleTarget,
            )));
        }
        Ok(Some(snapshot))
    }

    async fn confirm_dialog(&self, before: &Observation) -> Result<bool, ControlError> {
        let Some(snapshot) = self.fresh_semantic_snapshot(Some(before)).await? else {
            return Err(ControlError::InvalidRequest(
                "Dialog mediation requires a semantic snapshot".into(),
            ));
        };
        if snapshot.truncated {
            return Ok(false);
        }
        Ok(query::dialog_present(&snapshot.nodes))
    }

    async fn option_value(
        &self,
        frame: &Observation,
        point: (i32, i32),
    ) -> Result<Option<String>, ControlError> {
        let Some(snapshot) = self.fresh_semantic_snapshot(Some(frame)).await? else {
            return Ok(None);
        };
        Ok(query::node_value_at(&snapshot.nodes, point))
    }

    async fn confirm_option_value(
        &self,
        before: &Observation,
        point: (i32, i32),
        option: &str,
    ) -> Result<(), ControlError> {
        let expected = option.trim();
        for attempt in 0..6 {
            if let Some(value) = self.option_value(before, point).await? {
                let trimmed = value.trim();
                if trimmed.is_empty() || trimmed == expected {
                    return Ok(());
                }
                if attempt + 1 < 6 {
                    self.wait(async {
                        tokio::time::sleep(Duration::from_millis(100)).await;
                        Ok::<(), ControlError>(())
                    })
                    .await?;
                    continue;
                }
                return Err(ControlError::InvalidRequest(
                    "Option selection postcondition was not confirmed".into(),
                ));
            }
            if attempt + 1 < 6 {
                self.wait(async {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    Ok::<(), ControlError>(())
                })
                .await?;
            }
        }
        Ok(())
    }

    async fn execute_click_option(
        &mut self,
        before: &mut Observation,
        click: OptionClick<'_>,
    ) -> Result<(Receipt, Option<Rect>), ControlError> {
        let OptionClick {
            target,
            button,
            count,
            modifiers,
            transition,
            option,
        } = click;
        if !matches!(button, MouseButton::Left) || count != 1 || !modifiers.is_empty() {
            return Err(ControlError::InvalidRequest(
                "Click option requires a plain left single click".into(),
            ));
        }
        let located = self
            .step_target(before, before.bounds, target, "click")
            .await?;
        let roi = motion::target_roi(before.bounds, located, None);
        let resolved = ResolvedAction {
            observation_id: before.observation_id,
            bounds: before.bounds,
            step: ResolvedStep::Click {
                target: located,
                button,
                count,
                modifiers: modifiers.to_vec(),
                transition,
                option: Some(option.to_owned()),
            },
        };
        if let PolicyDecision::RequireReview { .. } = self.evaluate(before, &resolved).await? {
            let attempt = self.attempt.as_ref().expect("admitted step");
            return Err(attempt.refuse(RefusalCode::ConfirmationUnavailable));
        }
        self.apply(
            before,
            Primitive::Click {
                point: NormPoint::from_pixel(before.bounds, located.point.0, located.point.1)?,
                button,
                count,
                modifiers: modifiers.to_vec(),
            },
        )
        .await?;
        tokio::time::sleep(Duration::from_millis(150)).await;
        let deadline = Instant::now() + Duration::from_millis(450);
        let choice = loop {
            let Some(snapshot) = self.fresh_semantic_snapshot(Some(before)).await? else {
                return Err(ControlError::InvalidRequest(
                    "Click option selection requires a semantic snapshot".into(),
                ));
            };
            match query::resolve_option(
                &snapshot.nodes,
                option,
                Some(located.point),
                Some(before.bounds),
            ) {
                Ok(choice) => break choice,
                Err(query::OptionMiss::Ambiguous) => {
                    return Err(ControlError::InvalidRequest(
                        "Click option is ambiguous".into(),
                    ));
                }
                Err(query::OptionMiss::Disabled) => {
                    return Err(ControlError::InvalidRequest(
                        "Click option is disabled".into(),
                    ));
                }
                Err(query::OptionMiss::Missing) => {}
            }
            if Instant::now() >= deadline {
                return Err(ControlError::InvalidRequest(
                    "Click option was not found".into(),
                ));
            }
            self.wait(async {
                tokio::time::sleep(Duration::from_millis(50)).await;
                Ok::<(), ControlError>(())
            })
            .await?;
        };
        let evidence = self.settled_entry_evidence().await?;
        if matches!(evidence, TextEntryEvidence::Protected) {
            let attempt = self.attempt.as_ref().expect("admitted step");
            return Err(attempt.refuse(RefusalCode::ProtectedEntry));
        }
        self.entry = Some(evidence);
        let receipt = match choice {
            query::ResolvedOption::Named(_) => {
                self.apply(before, Primitive::Text(option.to_owned()))
                    .await?;
                let receipt = self
                    .apply(
                        before,
                        Primitive::Key {
                            chord: vec!["Return".into()],
                        },
                    )
                    .await?;
                tokio::time::sleep(Duration::from_millis(200)).await;
                receipt
            }
            query::ResolvedOption::Index(bounds) => {
                let point = (
                    bounds.x + (bounds.width / 2) as i32,
                    bounds.y + (bounds.height / 2) as i32,
                );
                let target = ResolvedTarget {
                    point,
                    bounds: Some(bounds),
                };
                self.evaluate_at_dispatch(
                    before,
                    ResolvedStep::Click {
                        target,
                        button: MouseButton::Left,
                        count: 1,
                        modifiers: Vec::new(),
                        transition: false,
                        option: None,
                    },
                )
                .await?;
                let receipt = self
                    .apply(
                        before,
                        Primitive::Click {
                            point: NormPoint::from_pixel(before.bounds, point.0, point.1)?,
                            button: MouseButton::Left,
                            count: 1,
                            modifiers: Vec::new(),
                        },
                    )
                    .await?;
                tokio::time::sleep(Duration::from_millis(150)).await;
                receipt
            }
        };
        self.confirm_option_value(before, located.point, option)
            .await?;
        Ok((receipt, roi))
    }

    async fn confirm_text_value(
        &self,
        before: &Observation,
        point: (i32, i32),
        expected: Option<&str>,
        append: Option<&str>,
    ) -> Result<(), ControlError> {
        for attempt in 0..2 {
            if let Some(value) = self.option_value(before, point).await? {
                let matches = match (expected, append) {
                    (Some(expected), _) => value == expected,
                    (_, Some(text)) => value.ends_with(text),
                    _ => true,
                };
                if matches {
                    return Ok(());
                }
                if attempt == 0 {
                    self.wait(async {
                        tokio::time::sleep(Duration::from_millis(100)).await;
                        Ok::<(), ControlError>(())
                    })
                    .await?;
                    continue;
                }
                return Err(ControlError::InvalidRequest(
                    "Type-text value postcondition was not confirmed".into(),
                ));
            }
            if attempt == 0 {
                self.wait(async {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    Ok::<(), ControlError>(())
                })
                .await?;
            }
        }
        Ok(())
    }

    async fn execute_type_text(
        &mut self,
        before: &mut Observation,
        target: &Option<Target>,
        text: &str,
        mode: crate::models::TextMode,
        mechanism: crate::models::TextMechanism,
    ) -> Result<(Receipt, Option<Rect>), ControlError> {
        use crate::models::{TextMechanism, TextMode};
        if matches!(mechanism, TextMechanism::SetValue) && target.is_none() {
            return Err(ControlError::InvalidRequest(
                "Set-value text needs a target".into(),
            ));
        }
        if matches!(mode, TextMode::Clear) && !text.is_empty() {
            return Err(ControlError::InvalidRequest(
                "Clear text mode must not include replacement text".into(),
            ));
        }
        let mut receipt: Option<Receipt> = None;
        let mut roi = None;
        let mut located_point = None;
        let mut existing_value = None;
        if let Some(target) = target {
            let located = self
                .step_target(before, before.bounds, target, "type_text")
                .await?;
            located_point = Some(located.point);
            if matches!(mechanism, TextMechanism::SetValue) && matches!(mode, TextMode::Append) {
                existing_value = self.option_value(before, located.point).await?;
                if existing_value.is_none() {
                    return Err(ControlError::InvalidRequest(
                        "Set-value append requires a readable target value".into(),
                    ));
                }
            }
            roi = motion::target_roi(before.bounds, located, None);
            let resolved = ResolvedAction {
                observation_id: before.observation_id,
                bounds: before.bounds,
                step: ResolvedStep::TypeText {
                    target: Some(located),
                    text: text.to_owned(),
                    mode,
                    mechanism,
                },
            };
            if let PolicyDecision::RequireReview { .. } = self.evaluate(before, &resolved).await? {
                let attempt = self.attempt.as_ref().expect("admitted step");
                return Err(attempt.refuse(RefusalCode::ConfirmationUnavailable));
            }
            let click = self
                .apply(
                    before,
                    Primitive::Click {
                        point: NormPoint::from_pixel(
                            before.bounds,
                            located.point.0,
                            located.point.1,
                        )?,
                        button: MouseButton::Left,
                        count: 1,
                        modifiers: Vec::new(),
                    },
                )
                .await?;
            receipt = Some(click);
            tokio::time::sleep(Duration::from_millis(150)).await;
            let evidence = self.settled_entry_evidence().await?;
            if matches!(evidence, TextEntryEvidence::Protected) {
                let attempt = self.attempt.as_ref().expect("admitted step");
                return Err(attempt.refuse(RefusalCode::ProtectedEntry));
            }
            self.entry = Some(evidence);
        } else if matches!(mode, TextMode::Replace | TextMode::Clear) {
            let evidence = self.settled_entry_evidence().await?;
            if matches!(evidence, TextEntryEvidence::Protected) {
                let attempt = self.attempt.as_ref().expect("admitted step");
                return Err(attempt.refuse(RefusalCode::ProtectedEntry));
            }
            self.entry = Some(evidence);
        }
        let set_value = if matches!(mechanism, TextMechanism::SetValue) {
            Some(match mode {
                TextMode::Clear => String::new(),
                TextMode::Replace => text.to_owned(),
                TextMode::Append => {
                    let mut value = existing_value.clone().unwrap_or_default();
                    value.push_str(text);
                    value
                }
            })
        } else {
            None
        };
        let receipt = if let Some(value) = &set_value {
            self.apply(
                before,
                Primitive::SetValue {
                    value: value.clone(),
                },
            )
            .await?
        } else {
            let mut last = receipt;
            let select_all = self.desktop.select_all_chord();
            if matches!(mode, TextMode::Replace | TextMode::Clear) {
                // Clear and replace explicitly select the current value first.
                last = Some(
                    self.apply(before, Primitive::Key { chord: select_all })
                        .await?,
                );
            }
            if matches!(mode, TextMode::Clear) {
                last = Some(
                    self.apply(
                        before,
                        Primitive::Key {
                            chord: vec!["Backspace".into()],
                        },
                    )
                    .await?,
                );
            } else if !text.is_empty() {
                last = Some(self.apply(before, Primitive::Text(text.to_owned())).await?);
            }
            last.unwrap_or_else(|| {
                let now = Instant::now();
                Receipt {
                    observation_id: before.observation_id,
                    started_at: now,
                    completed_at: now,
                }
            })
        };
        if let Some(point) = located_point {
            if let Some(value) = &set_value {
                self.confirm_text_value(before, point, Some(value), None)
                    .await?;
            } else {
                match mode {
                    TextMode::Clear => {
                        self.confirm_text_value(before, point, Some(""), None)
                            .await?;
                    }
                    TextMode::Replace => {
                        self.confirm_text_value(before, point, Some(text), None)
                            .await?;
                    }
                    TextMode::Append => {
                        self.confirm_text_value(before, point, None, Some(text))
                            .await?;
                    }
                }
            }
        }
        Ok((receipt, roi))
    }

    async fn inspect_structured(&mut self, target: &Target) -> Result<ResultMsg, ControlError> {
        let frame = self.capture(self.capture_request.clone()).await?;
        let snapshot = if let Some(binding) = &self.semantic {
            let sample = binding
                .source
                .snapshot()
                .await
                .map_err(ControlError::Desktop)?;
            if sample.binding != self.binding.reference
                || sample.topology_revision != self.topology
                || sample.window.id.trim().is_empty()
            {
                return Ok(ResultMsg::Failed(RefusalCode::StaleContext.label().into()));
            }
            sample
        } else if let Some(coordinator) = crate::desktop::semantic::platform(Instant::now()) {
            coordinator
                .semantic_only(
                    false,
                    self.binding,
                    self.topology,
                    &[],
                    crate::desktop::semantic::SnapshotLimits {
                        nodes: 512,
                        depth: 32,
                        string_bytes: 64 * 1024,
                        timeout: Duration::from_millis(1500),
                    },
                )
                .await
                .map_err(ControlError::Desktop)?
                .ok_or_else(|| {
                    ControlError::Desktop(DesktopError::Unavailable(
                        "semantic snapshot unavailable".into(),
                    ))
                })?
        } else {
            return Ok(ResultMsg::Failed(RefusalCode::StaleContext.label().into()));
        };
        let inspection = match query::inspect_target(&snapshot.nodes, target, Some(frame.bounds)) {
            Ok(inspection) => inspection,
            Err(LabelMiss::Missing) => {
                return Ok(ResultMsg::Failed("inspect_target_missing".into()));
            }
            Err(LabelMiss::Ambiguous) => {
                return Ok(ResultMsg::Failed("inspect_target_ambiguous".into()));
            }
        };
        Ok(ResultMsg::Inspected {
            observation_id: frame.observation_id,
            inspection: Box::new(inspection),
        })
    }

    async fn execute_inner(
        &mut self,
        update: Update,
        instant: bool,
        pin: Option<&ResolvedAction>,
        before_out: Option<&mut Observation>,
    ) -> Result<ResultMsg, ControlError> {
        if self.ctx.cancellation_token.is_cancelled() {
            return Err(ModelError::Cancelled.into());
        }
        if let Update::Ready(Action::Wait(delay)) = update {
            let started_at = Instant::now();
            let until = started_at
                .checked_add(delay)
                .ok_or_else(|| ControlError::InvalidRequest("Invalid wait".into()))?;
            self.wait(async {
                tokio::time::sleep_until(until).await;
                Ok::<_, ModelError>(())
            })
            .await?;
            let observation_id = self
                .last
                .as_ref()
                .map(|o| o.observation_id)
                .unwrap_or_default();
            return Ok(executed(
                Receipt {
                    observation_id,
                    started_at,
                    completed_at: Instant::now(),
                },
                None,
            ));
        }
        if let Update::Ready(Action::Inspect {
            target: Some(target),
        }) = &update
        {
            return self.inspect_structured(target).await;
        }
        if matches!(update, Update::Ready(Action::Inspect { target: None })) {
            let started_at = Instant::now();
            let observation_id = self
                .capture(self.capture_request.clone())
                .await?
                .observation_id;
            return Ok(executed(
                Receipt {
                    observation_id,
                    started_at,
                    completed_at: Instant::now(),
                },
                None,
            ));
        }
        match gate::effect(&update) {
            gate::Effect::ReadOnly | gate::Effect::DesktopInput => {}
            gate::Effect::ExternalInput => {
                // The native worker has no external dispatch path.
                return Ok(ResultMsg::Failed("adapter_unavailable".into()));
            }
            gate::Effect::StillExport => {
                return Ok(ResultMsg::Failed(STILL_EXPORT_UNAVAILABLE.into()));
            }
        }
        let mut before = if instant && matches!(update, Update::Ready(Action::Key { .. })) {
            let fresh = if pin.is_some() {
                self.before().await?
            } else {
                self.capture(self.capture_request.clone()).await?
            };
            if !instant::is_browser(fresh.active_window.as_ref()) {
                return Ok(ResultMsg::Failed(
                    "Focused window is no longer a browser".into(),
                ));
            }
            fresh
        } else {
            self.before().await?
        };
        let mut id = before.observation_id;
        let started_at = Instant::now();
        let mut predicate = None;
        let mut resolved_window_id: Option<String> = None;
        let mut grounded = false;
        let mut effect = String::new();
        let declared_click = matches!(
            &update,
            Update::Ready(Action::Click {
                transition: true,
                ..
            })
        );
        let (receipt, target_roi) = match update {
            Update::SemanticAction {
                intent,
                target,
                expected_effect,
            } => {
                effect = expected_effect;
                match intent.to_ascii_lowercase().as_str() {
                    "press_button" => return self.press_button(&before).await,
                    "clipboard_paste" => {
                        let primitive = if target.is_empty() {
                            Primitive::Key {
                                chord: self.desktop.paste_chord(),
                            }
                        } else {
                            Primitive::Text(target)
                        };
                        (self.apply(&before, primitive).await?, None)
                    }
                    "focus_window" => {
                        native::validate_focus_target(&target)?;
                        if let Some(candidates) = self.wait(self.desktop.list_windows()).await? {
                            match pick_focus_window(&candidates, &target) {
                                FocusMatch::Unique(chosen) => {
                                    if let Some(confirmed) = self
                                        .confirm_already_focused(
                                            &mut before,
                                            before_out,
                                            started_at,
                                            |obs| {
                                                obs.active_window.as_ref().is_some_and(|active| {
                                                    active.id.eq_ignore_ascii_case(&chosen.id)
                                                })
                                            },
                                        )
                                        .await?
                                    {
                                        return Ok(confirmed);
                                    }
                                    id = before.observation_id;
                                    self.before_native(&before, Some(&chosen.id), Some(&target))
                                        .await?;
                                    let activated = self
                                        .wait(self.desktop.focus_window_by_id(&chosen.id))
                                        .await?;
                                    // A unique ID or app can still have a shared title.
                                    // Never retry by title if it loses that distinction.
                                    if !activated
                                        && matches!(
                                            pick_focus_window(&candidates, &chosen.title),
                                            FocusMatch::Unique(window) if window.id == chosen.id
                                        )
                                    {
                                        // The exact-ID check below reports the real
                                        // outcome, so a fallback that exits non-zero
                                        // (AppActivate sometimes does after it has
                                        // focused the window) must not end the step.
                                        // Cancellation and deadline errors still do.
                                        self.before_native(
                                            &before,
                                            Some(&chosen.id),
                                            Some(&target),
                                        )
                                        .await?;
                                        match self
                                            .wait(native::launch("focus_window", &chosen.title))
                                            .await
                                        {
                                            Ok(())
                                            | Err(ControlError::Desktop(DesktopError::Backend(
                                                _,
                                            ))) => {}
                                            Err(error) => return Err(error),
                                        }
                                    }
                                    resolved_window_id = Some(chosen.id.clone());
                                }
                                FocusMatch::Ambiguous(matches) => {
                                    return Ok(ResultMsg::Failed(
                                        crate::desktop::focus::format_ambiguous(&target, &matches),
                                    ));
                                }
                                FocusMatch::None => {
                                    return Err(DesktopError::Backend(format!(
                                        "focus_window failed: no window matches \"{target}\""
                                    ))
                                    .into());
                                }
                            }
                        } else {
                            if let Some(confirmed) = self
                                .confirm_already_focused(
                                    &mut before,
                                    before_out,
                                    started_at,
                                    |obs| native::focused(obs, &target),
                                )
                                .await?
                            {
                                return Ok(confirmed);
                            }
                            id = before.observation_id;
                            self.before_native(&before, None, Some(&target)).await?;
                            self.wait(native::launch("focus_window", &target)).await?;
                            predicate = Some(OsPredicate::WindowTitleContains(target));
                        }
                        self.attempt
                            .as_ref()
                            .unwrap()
                            .mark(id, DispatchDisposition::Dispatched);
                        let receipt = Receipt {
                            observation_id: id,
                            started_at,
                            completed_at: Instant::now(),
                        };
                        (receipt, None)
                    }
                    name @ ("open_url" | "launch_app") => {
                        let target = if name == "launch_app" {
                            let attempt = self.attempt.as_ref().expect("admitted step");
                            let Some(policy::PolicyAction::Native(ResolvedStep::LaunchApp(id))) =
                                attempt.bound.get().map(|b| &b.request().action)
                            else {
                                return Err(attempt.refuse(RefusalCode::StaleTarget));
                            };
                            id.clone()
                        } else {
                            target
                        };
                        self.before_native(&before, None, None).await?;
                        let dispatch = native::dispatch(self, name, &target).await?;
                        self.attempt.as_ref().unwrap().mark(id, dispatch);
                        if dispatch != DispatchDisposition::Dispatched {
                            return Ok(ResultMsg::Failed(format!("Native dispatch: {dispatch:?}")));
                        }
                        let receipt = Receipt {
                            observation_id: id,
                            started_at,
                            completed_at: Instant::now(),
                        };
                        #[cfg(windows)]
                        if name == "open_url" && self.policy.win32() {
                            let cancel = self.ctx.cancellation_token.clone();
                            return Ok(crate::desktop::win32::Launcher::reconcile_open_url(
                                &target,
                                receipt,
                                cancel,
                                |handler| async move {
                                    native::reconcile_foreground(self, &handler, receipt).await
                                },
                            )
                            .await);
                        }
                        if name == "launch_app" && self.policy.win32() {
                            let result = native::reconcile_foreground(self, &target, receipt).await;
                            return Ok(match result {
                                Ok(evidence) => ResultMsg::Verified(evidence),
                                Err(error) => ResultMsg::AppliedUnverified {
                                    receipt,
                                    reason: format!(
                                        "Launch dispatched. Foreground unverified: {error}"
                                    ),
                                },
                            });
                        }
                        (receipt, None)
                    }
                    name if name == "click" || gate::destructive(name) => {
                        let query = if target.trim().is_empty() {
                            intent
                        } else {
                            target
                        };
                        let goal = motion::goal(Action::Click {
                            target: Target::Query(query),
                            button: MouseButton::Left,
                            count: 1,
                            modifiers: Vec::new(),
                            transition: false,
                            option: None,
                        })?;
                        grounded = true;
                        self.drive_fresh(&mut before, goal, pin).await?
                    }
                    _ => return Ok(ResultMsg::Failed("Unsupported semantic action".into())),
                }
            }
            Update::Ready(Action::Key { chord }) => {
                (self.apply(&before, Primitive::Key { chord }).await?, None)
            }
            Update::Ready(Action::Text(text)) => {
                (self.apply(&before, Primitive::Text(text)).await?, None)
            }
            Update::Ready(Action::Click {
                target,
                button,
                count,
                modifiers,
                transition,
                option: Some(option),
            }) => {
                effect = "The requested option was selected.".into();
                grounded = true;
                self.execute_click_option(
                    &mut before,
                    OptionClick {
                        target: &target,
                        button,
                        count,
                        modifiers: &modifiers,
                        transition,
                        option: &option,
                    },
                )
                .await?
            }
            Update::Ready(Action::TypeText {
                text,
                target: None,
                mode: crate::models::TextMode::Append,
                mechanism: crate::models::TextMechanism::Keyboard,
            }) => (self.apply(&before, Primitive::Text(text)).await?, None),
            Update::Ready(Action::TypeText {
                text,
                target,
                mode,
                mechanism,
            }) => {
                effect = "The field was filled.".into();
                grounded = target.is_some();
                self.execute_type_text(&mut before, &target, &text, mode, mechanism)
                    .await?
            }
            Update::Ready(Action::HandleDialog { action, text }) => {
                if !self.confirm_dialog(&before).await? {
                    return Ok(ResultMsg::Failed(
                        "No active dialog confirmed in the foreground window".into(),
                    ));
                }
                let started_at = Instant::now();
                let has_text = text.is_some();
                let dialog_action = action;
                self.wait(self.desktop.handle_dialog(
                    action,
                    text,
                    self.ctx.cancellation_token.clone(),
                ))
                .await?;
                if let Some(attempt) = &self.attempt {
                    attempt.mark(before.observation_id, DispatchDisposition::Dispatched);
                }
                let reason = match dialog_action {
                    crate::control::DialogAction::Accept if has_text => {
                        "Dialog accept with prompt text dispatched. Outcome unverified."
                    }
                    crate::control::DialogAction::Accept => {
                        "Dialog accept dispatched. Outcome unverified."
                    }
                    crate::control::DialogAction::Dismiss => {
                        "Dialog dismiss dispatched. Outcome unverified."
                    }
                };
                return Ok(ResultMsg::AppliedUnverified {
                    receipt: Receipt {
                        observation_id: before.observation_id,
                        started_at,
                        completed_at: Instant::now(),
                    },
                    reason: reason.into(),
                });
            }
            Update::Ready(Action::ChooseFile { mode, path, paths }) => {
                if !self.confirm_dialog(&before).await? {
                    return Ok(ResultMsg::Failed(
                        "No active file dialog confirmed in the foreground window".into(),
                    ));
                }
                let paths = match path {
                    Some(path) => vec![path],
                    None => paths,
                };
                let started_at = Instant::now();
                self.wait(self.desktop.choose_file(
                    mode,
                    paths,
                    self.ctx.cancellation_token.clone(),
                ))
                .await?;
                if let Some(attempt) = &self.attempt {
                    attempt.mark(before.observation_id, DispatchDisposition::Dispatched);
                }
                return Ok(ResultMsg::AppliedUnverified {
                    receipt: Receipt {
                        observation_id: before.observation_id,
                        started_at,
                        completed_at: Instant::now(),
                    },
                    reason: format!("File chooser {mode:?} dispatched. Outcome unverified."),
                });
            }
            Update::Ready(Action::Scroll {
                target: Target::Point(target),
                delta,
            }) if instant && pin.is_none() => (
                self.apply(&before, Primitive::Scroll { target, delta })
                    .await?,
                None,
            ),
            Update::Ready(action) => {
                effect = match &action {
                    Action::Click { .. } => "The requested target was clicked.",
                    Action::Drag { .. } => "The item moved to its destination.",
                    Action::Scroll { .. } => "The target scrolled.",
                    _ => "",
                }
                .into();
                grounded = true;
                self.drive_fresh(&mut before, motion::goal(action)?, pin)
                    .await?
            }
            Update::Block(_) => {
                return Ok(ResultMsg::Failed(
                    "Action block execution pending scheduler integration".into(),
                ));
            }
            _ => return Ok(ResultMsg::Failed("Unsupported action".into())),
        };
        if instant || effect.is_empty() || self.post_action == PostAction::ClientManaged {
            // Owner checks the latest motor sample against the caller's freshness requirements.
            let grounding =
                grounded.then(|| receipt.started_at.saturating_duration_since(started_at));
            return Ok(executed(receipt, grounding));
        }
        let after = match self.after(receipt).await {
            Ok(frame) => frame,
            Err(failure) => return Ok(failure),
        };
        let observation_id = after.observation_id;
        let check = Check {
            target_roi,
            before,
            after,
            expected_effect: effect,
            predicate,
            stop_condition: None,
        };
        let verdict = if let Some(expected_id) = resolved_window_id.as_deref() {
            native::verify_focused_window_id(&check.after, expected_id)
        } else if let Some(OsPredicate::WindowTitleContains(target)) = &check.predicate
            && native::focused(&check.after, target)
        {
            Verdict::Confirmed {
                reason: "Window focused".into(),
            }
        } else {
            let ctx = Ctx {
                deadline: self.deadline(),
                ..self.ctx.clone()
            };
            let declared = self.declared_transition || declared_click;
            match self.wait(self.verify.assess(ctx, check)).await {
                Ok(verdict) => declared_transition_verdict(declared, verdict),
                Err(error) => {
                    return Ok(ResultMsg::AppliedUnverified {
                        receipt,
                        reason: format!("Action executed. Verification failed: {error}"),
                    });
                }
            }
        };
        Ok(ResultMsg::Verified(Evidence {
            observation_id,
            verdict,
            elapsed: started_at.elapsed(),
        }))
    }
}

impl execution::Attempt {
    fn record_edge(&self, id: u64, result: &Result<Receipt, ControlError>, sent: bool) {
        use DispatchDisposition::*;
        match result {
            Ok(_) => self.mark(id, Dispatched),
            Err(ControlError::Desktop(DesktopError::Preflight(code))) => {
                self.refuse(*code);
                if sent {
                    self.mark(id, Partial);
                }
            }
            Err(ControlError::Desktop(DesktopError::Cancelled)) if sent => self.mark(id, Partial),
            Err(ControlError::Desktop(DesktopError::Backend(_))) => self.mark(id, Uncertain),
            Err(_) if sent => self.mark(id, Uncertain),
            Err(_) => {}
        }
    }
}

/// A declared page transition still requires visual evidence that the screen
/// changed; it only accepts a clear change outside the clicked target region.
fn declared_transition_verdict(declared: bool, verdict: Verdict) -> Verdict {
    if declared
        && let Verdict::Uncertain { reason } = &verdict
        && reason == "Screen changed outside the target region"
    {
        return Verdict::Confirmed {
            reason: "Declared transition changed the screen".into(),
        };
    }
    verdict
}

pub(super) fn executed(receipt: Receipt, grounding: Option<Duration>) -> ResultMsg {
    ResultMsg::Executed {
        timings: Timings {
            queued: Duration::ZERO,
            grounding,
            execution: receipt.completed_at.duration_since(receipt.started_at),
        },
        receipt,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn workflow_deadline_is_absolute_across_review_and_verification() {
        let accepted = Instant::now();
        let at = |seconds| accepted + Duration::from_secs(seconds);
        assert_eq!(Workflow::deadline(accepted, at(7), Some(at(8))), at(7));
        assert_eq!(Workflow::deadline(accepted, at(10), Some(at(8))), at(8));
        let cap = block::WORKFLOW_DEADLINE_SECS;
        tokio::time::advance(Duration::from_secs(11)).await;
        assert_eq!(Workflow::deadline(accepted, at(50), None), at(cap));
        assert_eq!(Workflow::deadline(accepted, at(50), Some(at(cap))), at(cap));
    }

    fn semantic_node(
        id: u32,
        role: &str,
        name: Option<&str>,
        bounds: Option<Rect>,
        protected: bool,
    ) -> crate::desktop::semantic::SemanticNode {
        crate::desktop::semantic::SemanticNode {
            id,
            parent: None,
            role: role.into(),
            protected,
            name: name.map(str::to_owned),
            bounds,
            ..Default::default()
        }
    }

    fn bounds(x: i32) -> Rect {
        Rect {
            x,
            y: 10,
            width: 100,
            height: 40,
        }
    }

    #[test]
    fn label_resolution_prefers_unique_actionable_controls_and_fails_closed() {
        let query = LabelQuery::Label("Save changes".into());
        let label = semantic_node(
            1,
            "AXStaticText",
            Some("Save changes"),
            Some(bounds(0)),
            false,
        );
        let button = semantic_node(2, "AXButton", Some("Save changes"), Some(bounds(20)), false);

        assert_eq!(
            label_bounds(&[label.clone(), button.clone()], &query),
            Ok(bounds(20))
        );
        assert_eq!(
            label_bounds(std::slice::from_ref(&label), &query),
            Err(LabelMiss::Missing)
        );
        assert_eq!(
            label_bounds(
                &[
                    button.clone(),
                    semantic_node(3, "AXButton", Some("Save changes"), Some(bounds(40)), false),
                ],
                &query
            ),
            Err(LabelMiss::Ambiguous)
        );
        assert_eq!(
            label_bounds(
                &[
                    semantic_node(4, "AXButton", Some("Save changes"), None, false),
                    semantic_node(5, "AXButton", Some("Save changes"), Some(bounds(60)), true),
                ],
                &query
            ),
            Err(LabelMiss::Missing)
        );
        assert_eq!(
            label_bounds(
                &[
                    label,
                    semantic_node(6, "AXButton", Some("save changes"), Some(bounds(80)), false),
                ],
                &LabelQuery::Label("Save changes".into())
            ),
            Ok(bounds(80))
        );
    }

    #[test]
    fn scoped_label_resolution_uses_the_unique_row_and_fails_closed() {
        let node = |id, role, name, x, y| {
            semantic_node(
                id,
                role,
                Some(name),
                Some(Rect {
                    x,
                    y,
                    width: if role == "AXButton" { 80 } else { 90 },
                    height: if role == "AXButton" { 40 } else { 30 },
                }),
                false,
            )
        };
        let queue = [
            node(1, "AXStaticText", "T-104", 10, 10),
            node(2, "AXButton", "Edit", 300, 5),
            node(3, "AXStaticText", "T-205", 10, 70),
            node(4, "AXButton", "Edit", 300, 65),
            node(5, "AXStaticText", "T-205", 10, 70),
            node(6, "AXButton", "Edit", 300, 65),
        ];
        let scoped = |label: &str, within: &str| LabelQuery::Scoped {
            label: label.into(),
            within: within.into(),
        };
        let expected = Rect {
            x: 300,
            y: 65,
            width: 80,
            height: 40,
        };
        assert_eq!(label_bounds(&queue, &scoped("Edit", "T-205")), Ok(expected));
        assert_eq!(
            label_bounds(&queue, &scoped("Edit", "T-999")),
            Err(LabelMiss::Missing)
        );
        assert_eq!(
            label_bounds(
                &[
                    node(1, "AXStaticText", "T-205", 10, 10),
                    node(2, "AXButton", "Edit", 300, 5),
                    node(3, "AXStaticText", "T-205", 10, 70),
                    node(4, "AXButton", "Edit", 300, 65),
                ],
                &scoped("Edit", "T-205")
            ),
            Err(LabelMiss::Ambiguous)
        );
        assert_eq!(
            label_bounds(
                &[
                    node(1, "AXStaticText", "T-205", 10, 10),
                    node(2, "AXButton", "Edit", 300, 5),
                    node(3, "AXButton", "Edit", 300, 25),
                ],
                &scoped("Edit", "T-205")
            ),
            Err(LabelMiss::Ambiguous)
        );
    }

    #[test]
    fn declared_transitions_only_accept_a_clear_screen_change() {
        let outside = Verdict::Uncertain {
            reason: "Screen changed outside the target region".into(),
        };
        assert_eq!(declared_transition_verdict(false, outside.clone()), outside);
        assert!(matches!(
            declared_transition_verdict(true, outside),
            Verdict::Confirmed { reason } if reason == "Declared transition changed the screen"
        ));
        let unchanged = Verdict::Uncertain {
            reason: "No visible change at the target or elsewhere".into(),
        };
        assert_eq!(
            declared_transition_verdict(true, unchanged.clone()),
            unchanged
        );
        let contradicted = Verdict::Contradicted {
            reason: "Region did not change".into(),
        };
        assert_eq!(
            declared_transition_verdict(true, contradicted.clone()),
            contradicted
        );
    }

    #[test]
    fn late_protection_or_editor_drift_preserves_refusal_and_any_landed_prefix() {
        use DispatchDisposition::{NotDispatched, Partial};
        for code in [
            RefusalCode::ProtectedEntry,
            RefusalCode::StaleTarget,
            RefusalCode::PreflightUnavailable,
        ] {
            for (sent, expected) in [(false, NotDispatched), (true, Partial)] {
                let attempt = execution::Attempt::new(
                    StepRef {
                        origin: ProposalOrigin {
                            session_id: "entry".into(),
                            epoch: ExecutionEpoch(1),
                            generation_id: 1,
                            turn_id: 1,
                        },
                        proposal_id: 1,
                        step_index: 0,
                    },
                    Effect::DesktopInput,
                    EvidenceRefs::default(),
                    Instant::now() + Duration::from_secs(1),
                );
                let error = DesktopError::Preflight(code);
                attempt.record_edge(1, &Err(error.into()), sent);
                let progress = attempt.progress.lock().unwrap();
                assert_eq!(progress.refusal, Some(code));
                assert_eq!(progress.dispatch, expected);
            }
        }
    }
}
