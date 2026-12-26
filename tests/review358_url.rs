//! Opt-in Windows controller check. Requires Chrome for both URL schemes.
//! Only the handler lookup is native. No URL, input or focus request leaves the fixture.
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
    models::{ModelBundle, NoopDecider, ProfileConfig, verify},
};
use futures::{future::BoxFuture, stream::BoxStream};
use std::sync::atomic::AtomicUsize;
use std::{
    sync::{Arc, atomic::Ordering},
    time::Duration,
};
use support::{Harness, config, envelope};

use tokio_util::sync::CancellationToken;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Change {
    Already,
    Recover,
    Late,
    Ambiguous,
    Refused,
    WrongId,
}

struct Browser {
    io: Arc<Harness>,
    change: Change,
    calls: AtomicUsize,
    lists: AtomicUsize,
    focus: AtomicUsize,
}
impl DesktopBackend for Browser {
    fn preflight<'a>(&'a self, target: &'a TargetBinding) -> BoxFuture<'a, CheckResult> {
        self.io.preflight(target)
    }
    fn observe(&self, r: CaptureRequest) -> BoxFuture<'_, Result<Observation, DesktopError>> {
        Box::pin(async move {
            let mut observation = self.io.observe(r).await?;
            let w = observation.active_window.as_mut().unwrap();
            w.app = Some(
                if w.id == "42" || w.id == "43" {
                    "chrome.exe"
                } else {
                    "msedge.exe"
                }
                .into(),
            );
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
        let pass = self.lists.fetch_add(1, Ordering::SeqCst);
        let window = |id: &str, app: &str| FocusCandidate {
            id: id.into(),
            title: "Draft".into(),
            app: Some(app.into()),
            class: Some("Chrome_WidgetWin_1".into()),
        };
        let mut windows = vec![window("0", "msedge.exe")];
        if self.change != Change::Late || pass > 0 {
            windows.push(window("42", "chrome.exe"));
        }
        if self.change == Change::Ambiguous {
            windows.push(window("43", "chrome.exe"));
        }
        Box::pin(async move { Ok(Some(windows)) })
    }
    fn focus_window_by_id(&self, id: &str) -> BoxFuture<'_, Result<bool, DesktopError>> {
        assert_eq!(id, "42");
        self.focus.fetch_add(1, Ordering::SeqCst);
        let accepted = self.change != Change::Refused;
        if accepted {
            self.io.window.store(
                if self.change == Change::WrongId {
                    43
                } else {
                    42
                },
                Ordering::Relaxed,
            );
        }
        Box::pin(async move { Ok(accepted) })
    }
    fn open_url<'a>(
        &'a self,
        url: &'a str,
        cancel: CancellationToken,
    ) -> BoxFuture<'a, Result<DispatchDisposition, DesktopError>> {
        assert!(url.ends_with("://example.invalid/fixture-161") && !cancel.is_cancelled());
        self.calls.fetch_add(1, Ordering::SeqCst);
        if self.change == Change::Already {
            self.io.window.store(42, Ordering::Relaxed);
        }
        Box::pin(async { Ok(DispatchDisposition::Dispatched) })
    }
}
async fn setup(change: Change) -> (Arc<Browser>, ControlHandle) {
    let io = Arc::new(Harness::default());
    let browser = Arc::new(Browser {
        io: io.clone(),
        change,
        calls: AtomicUsize::new(0),
        lists: AtomicUsize::new(0),
        focus: AtomicUsize::new(0),
    });

    let profile: ProfileConfig = toml::from_str("adapter='os'").unwrap();
    let models = ModelBundle {
        decider: Arc::new(NoopDecider),
        speech: io.clone(),
        brain: io.clone(),
        motor: io.clone(),
        verify: verify::build(&profile, None).unwrap(),
        capabilities: io.capabilities,
    };
    let runtime = ControlRuntime::default();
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
    (browser, control)
}

#[tokio::test]
#[ignore = "requires chrome.exe as the Windows HTTP and HTTPS handler"]
async fn verify_default_browser_foreground() {
    use Change::*;
    for scheme in ["http", "https"] {
        for (change, lists, focus, confirmed) in [
            (Already, 1, 0, true),
            (Recover, 1, 1, true),
            (Late, 2, 1, true),
            (Ambiguous, 1, 0, false),
            (Refused, 1, 1, false),
            (WrongId, 1, 1, false),
        ] {
            let (browser, control) = setup(change).await;
            control.observe(Default::default()).await.unwrap();
            let header = envelope(&control.status().await.unwrap());
            let update = Update::SemanticAction {
                intent: "open_url".into(),
                target: format!("{scheme}://example.invalid/fixture-161"),
                expected_effect: "Browser foreground".into(),
            };
            let result = tokio::time::timeout(
                Duration::from_secs(9),
                control.submit_with_owner(GrantOwner::Mcp, header, update),
            )
            .await
            .unwrap()
            .unwrap();
            let verified = match result {
                ResultMsg::Verified(Evidence {
                    verdict: deskdive::models::Verdict::Confirmed { .. },
                    ..
                }) => true,
                ResultMsg::AppliedUnverified { .. } => false,
                other => panic!("unexpected result {other:?}"),
            };
            let counts = (
                browser.calls.load(Ordering::SeqCst),
                browser.lists.load(Ordering::SeqCst),
                browser.focus.load(Ordering::SeqCst),
                verified,
            );
            control.stop().await.unwrap();
            println!("{scheme} {change:?} {counts:?}");
            assert_eq!(counts, (1, lists, focus, confirmed), "{scheme} {change:?}");
        }
    }
}
