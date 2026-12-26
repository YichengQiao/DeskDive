#![cfg(windows)]
#[path = "control_support.rs"]
#[allow(dead_code)]
mod support;
use deskdive::desktop::{
    Capabilities, CaptureRequest, CheckResult, DesktopBackend, DesktopError, FocusCandidate,
    InputEvent, InterventionSource, Observation, Primitive, Receipt, TargetBinding,
};
use deskdive::{
    control::*,
    models::{BrainEvent, ModelBundle, NoopDecider, ProfileConfig, verify},
    telemetry::{
        HistoryRecord, TelemetryEvent, TelemetrySink,
        history::{HistoryAction, HistoryDisposition},
    },
};
use futures::{future::BoxFuture, stream::BoxStream};
use std::sync::atomic::AtomicUsize;
use std::{
    sync::{Arc, Mutex, atomic::Ordering},
    time::Duration,
};
use support::{Harness, config, envelope};
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;

pub const URL: &str = "https://example.invalid/fixture-161";
#[derive(Clone, Copy, Debug, PartialEq)]
enum Change {
    None,
    Focus,
    Patch,
}

struct Browser {
    io: Arc<Harness>,
    change: Change,
    calls: AtomicUsize,
}
impl DesktopBackend for Browser {
    fn preflight<'a>(&'a self, target: &'a TargetBinding) -> BoxFuture<'a, CheckResult> {
        self.io.preflight(target)
    }
    fn observe(&self, r: CaptureRequest) -> BoxFuture<'_, Result<Observation, DesktopError>> {
        Box::pin(async move {
            let mut observation = self.io.observe(r).await?;
            let value = self.io.pixel.load(Ordering::Relaxed);
            let frame = Arc::make_mut(&mut observation.frame);
            for y in 22..26 {
                for x in 30..34 {
                    frame.get_pixel_mut(x, y).0 = [value; 4];
                }
            }
            Ok(observation)
        })
    }
    fn events(&self) -> BoxStream<'static, Result<InputEvent, DesktopError>> {
        DesktopBackend::events(&*self.io)
    }
    fn release_all_inputs(&self) -> BoxFuture<'_, Result<(), DesktopError>> {
        self.io.release_all_inputs()
    }
    fn capabilities(&self) -> Capabilities {
        let mut caps = DesktopBackend::capabilities(&*self.io);
        caps.intervention.as_mut().unwrap().source = InterventionSource::Win32LowLevelHook;
        caps
    }
    fn apply(
        &self,
        _: u64,
        _: Primitive,
        _: CancellationToken,
    ) -> BoxFuture<'_, Result<Receipt, DesktopError>> {
        panic!("unexpected input")
    }
    fn list_windows(&self) -> BoxFuture<'_, Result<Option<Vec<FocusCandidate>>, DesktopError>> {
        panic!("URL unexpectedly enumerated windows")
    }
    fn focus_window_by_id(&self, _: &str) -> BoxFuture<'_, Result<bool, DesktopError>> {
        panic!("URL unexpectedly requested activation")
    }
    fn open_url<'a>(
        &'a self,
        url: &'a str,
        cancel: CancellationToken,
    ) -> BoxFuture<'a, Result<DispatchDisposition, DesktopError>> {
        assert!(url.starts_with(URL) && !cancel.is_cancelled());
        self.calls.fetch_add(1, Ordering::SeqCst);
        match self.change {
            Change::None => (),
            Change::Focus => {
                self.io.window.fetch_add(1, Ordering::Relaxed);
            }
            Change::Patch => {
                self.io.pixel.fetch_xor(255, Ordering::Relaxed);
            }
        }
        Box::pin(async { Ok(DispatchDisposition::Dispatched) })
    }
}
#[derive(Default)]
struct Records(Mutex<Vec<HistoryRecord>>);
impl TelemetrySink for Records {
    fn record(&self, event: TelemetryEvent) -> std::io::Result<()> {
        if let TelemetryEvent::History(entry) = event {
            self.0.lock().unwrap().push(entry);
        }
        Ok(())
    }
}

async fn setup(change: Change) -> (Arc<Harness>, Arc<Browser>, Arc<Records>, ControlHandle) {
    let io = Arc::new(Harness::default());
    let browser = Arc::new(Browser {
        io: io.clone(),
        change,
        calls: AtomicUsize::new(0),
    });
    let records = Arc::new(Records::default());
    let profile: ProfileConfig = toml::from_str("adapter='os'").unwrap();
    let models = ModelBundle {
        decider: Arc::new(NoopDecider),
        speech: io.clone(),
        brain: io.clone(),
        motor: io.clone(),
        verify: verify::build(&profile, None).unwrap(),
        capabilities: io.capabilities,
    };
    let runtime = ControlRuntime {
        telemetry: Some((records.clone(), "test".into(), "test".into())),
        ..Default::default()
    };
    let control = ControlHandle::start_with_runtime(
        config(),
        browser.clone(),
        io.clone(),
        None,
        models,
        runtime,
    )
    .await
    .unwrap();
    (io, browser, records, control)
}

// The unverified first dispatch must not be replayed from the stale observation.
#[tokio::test]
async fn pending_receipt_blocks_a_second_manual_launch() {
    let (_io, browser, _records, control) = setup(Change::None).await;
    let submit = || async {
        let header = envelope(&control.status().await.unwrap());
        control
            .submit_with_owner(
                GrantOwner::Mcp,
                header,
                Update::SemanticAction {
                    intent: "open_url".into(),
                    target: URL.into(),
                    expected_effect: "Page visible".into(),
                },
            )
            .await
    };
    assert!(matches!(
        submit().await,
        Ok(ResultMsg::Verified(Evidence {
            verdict: deskdive::models::Verdict::Uncertain { .. },
            ..
        }))
    ));
    assert!(
        matches!(submit().await,Err(ControlError::Desktop(DesktopError::Unavailable(ref why))) if why=="input_unavailable")
    );
    assert_eq!(browser.calls.load(Ordering::SeqCst), 1);
    control.observe(Default::default()).await.unwrap();
    assert!(matches!(submit().await, Ok(ResultMsg::Verified(_))));
    assert_eq!(browser.calls.load(Ordering::SeqCst), 2);
    control.stop().await.unwrap();
}

async fn scenario(brain: bool, change: Change, distinct: bool) {
    let (io, browser, records, control) = setup(change).await;
    let mut events = control.events().await.unwrap();
    if brain {
        control.command("fixture".into()).await.unwrap();
        while io.brain_inputs.lock().unwrap().len() < 2 {
            tokio::task::yield_now().await;
        }
    }
    let mut states = Vec::new();
    for index in 1..=3 {
        if !brain {
            control.observe(Default::default()).await.unwrap();
        }
        let header = envelope(&control.status().await.unwrap());
        let update = Update::SemanticAction {
            intent: "open_url".into(),
            target: if distinct {
                format!("{URL}?request={index}")
            } else {
                URL.into()
            },
            expected_effect: "Page visible".into(),
        };
        if brain {
            let n = io.brain_inputs.lock().unwrap().len();
            io.brains.lock().unwrap()[0]
                .1
                .unbounded_send(BrainEvent::Update {
                    envelope: header,
                    update,
                })
                .unwrap();
            while io.brain_inputs.lock().unwrap().len() < n + 2
                && control.status().await.unwrap().state != SessionState::Paused
            {
                tokio::task::yield_now().await;
            }
        } else {
            let r = control
                .submit_with_owner(GrantOwner::Mcp, header, update)
                .await;
            assert!(matches!(
                r,
                Ok(ResultMsg::Verified(Evidence {
                    verdict: deskdive::models::Verdict::Uncertain { .. },
                    ..
                }))
            ));
        }
        states.push(control.status().await.unwrap().state);
    }
    let mut errors = Vec::new();
    while let Ok(e) = events.try_recv() {
        if let SessionEvent::Error(msg) = e {
            errors.push(msg);
        }
    }
    let calls = browser.calls.load(Ordering::SeqCst);
    timeout(Duration::from_secs(1), async {
        while records.0.lock().unwrap().len() < if brain { 1 } else { 3 } {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("history was not flushed");
    let mut rec = std::mem::take(&mut *records.0.lock().unwrap());
    rec.sort_by_key(|r| r.turn_id);
    let history: Vec<_> = rec
        .iter()
        .map(|r| {
            (
                r.turn_id,
                r.state,
                r.steps
                    .steps()
                    .iter()
                    .map(|s| (s.action, s.disposition))
                    .collect::<Vec<_>>(),
            )
        })
        .collect();
    println!(
        "GUARD161 brain={brain} change={change:?} distinct={distinct} calls={calls} states={states:?} errors={errors:?} history={history:?}"
    );
    assert_eq!(calls, 3);
    assert_eq!(history.len(), if brain { 1 } else { 3 });
    for (_, _, steps) in history {
        assert_eq!(
            steps,
            vec![
                (HistoryAction::Launch, HistoryDisposition::AppliedUnverified);
                if brain { 3 } else { 1 }
            ]
        );
    }
    let initial = if brain {
        SessionState::Running
    } else {
        SessionState::Ready
    };
    let expected = match (brain, change) {
        (_, Change::None) => vec!["Paused after three actions without screen or focus progress"],
        (true, _) => vec!["Paused after three unsuccessful verifications"],
        (false, _) => vec![],
    };
    assert_eq!(errors, expected);
    assert_eq!(
        states,
        [
            initial,
            initial,
            if expected.is_empty() {
                initial
            } else {
                SessionState::Paused
            }
        ]
    );
    control.stop().await.unwrap();
}

#[tokio::test]
async fn launch_matrix() {
    for brain in [false, true] {
        for change in [Change::None, Change::Focus, Change::Patch] {
            for distinct in [false, true] {
                timeout(Duration::from_secs(10), scenario(brain, change, distinct))
                    .await
                    .unwrap();
            }
        }
    }
}
