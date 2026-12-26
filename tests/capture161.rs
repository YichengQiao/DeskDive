//! Diagnostic for #161 on v0.5.2. Requires Chrome as the Windows HTTP handler.
//! MCP and the handler lookup are real. All desktop operations use a fake backend.
//! Run with cargo test --test capture161 -- --ignored --nocapture
#![cfg(windows)]
#[path = "control_support.rs"]
#[allow(dead_code)]
mod support;
use deskdive::desktop::{
    Capabilities, CaptureRequest, CheckResult, DesktopBackend, DesktopError, FocusCandidate,
    InputEvent, InterventionSource, Observation, Primitive, Receipt, TargetBinding,
};
use deskdive::{
    config::AppConfig,
    control::*,
    daemon::{DaemonServer, LocalIpcClient, spawn_ipc_server},
    host::{Host, IpcHost, LocalHost},
    mcp::Dispatcher,
    models::{ModelBundle, NoopDecider, ProfileConfig, verify},
    overlay::FakeOverlay,
    telemetry::JsonlLedger,
};
use futures::{future::BoxFuture, stream::BoxStream};
use serde_json::{Value, json};
use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use support::{Harness, config};
use tokio_util::sync::CancellationToken;

struct Browser {
    io: Arc<Harness>,
    blocked: AtomicUsize,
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
            if self.io.fail_capture.load(Ordering::SeqCst) {
                self.blocked.fetch_add(1, Ordering::SeqCst);
                return Err(DesktopError::Unavailable(
                    "Protected content window overlaps the selected display".into(),
                ));
            }
            let mut observation = self.io.observe(r).await?;
            let w = observation.active_window.as_mut().unwrap();
            w.app = Some(
                if w.id == "42" {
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
        self.lists.fetch_add(1, Ordering::SeqCst);
        let window = |id: &str, app: &str| FocusCandidate {
            id: id.into(),
            title: "Draft".into(),
            app: Some(app.into()),
            class: Some("Chrome_WidgetWin_1".into()),
        };
        let windows = vec![window("0", "msedge.exe"), window("42", "chrome.exe")];
        Box::pin(async move { Ok(Some(windows)) })
    }
    fn focus_window_by_id(&self, id: &str) -> BoxFuture<'_, Result<bool, DesktopError>> {
        assert_eq!(id, "42");
        self.focus.fetch_add(1, Ordering::SeqCst);
        self.io.window.store(42, Ordering::Relaxed);
        Box::pin(async move { Ok(true) })
    }
    fn open_url<'a>(
        &'a self,
        url: &'a str,
        cancel: CancellationToken,
    ) -> BoxFuture<'a, Result<DispatchDisposition, DesktopError>> {
        assert!(url.ends_with("://example.invalid/fixture-161") && !cancel.is_cancelled());
        self.calls.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { Ok(DispatchDisposition::Dispatched) })
    }
}

async fn setup() -> (Arc<Browser>, ControlHandle) {
    let io = Arc::new(Harness::default());
    let browser = Arc::new(Browser {
        io: io.clone(),
        blocked: AtomicUsize::new(0),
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

fn ipc_peer(control: &ControlHandle, dir: &std::path::Path) -> (DaemonServer, Arc<LocalIpcClient>) {
    let server = DaemonServer::new(
        control.clone(),
        Arc::new(FakeOverlay::new()),
        dir.join("app.toml"),
        &AppConfig::default(),
        JsonlLedger::new(dir.join("logs")).unwrap(),
    )
    .unwrap();
    let endpoint =
        std::path::PathBuf::from(format!(r"\\.\pipe\deskdive-test-{}", uuid::Uuid::new_v4()));
    (server, Arc::new(LocalIpcClient::new(endpoint)))
}

fn call(id: i64, name: &str, arguments: Value) -> Value {
    json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":name,"arguments":arguments}})
}

#[tokio::test]
#[ignore = "requires Chrome as Windows HTTP handler for the simulated recovery step"]
async fn capture_failure_precedes_url_dispatch() {
    for remote in [false, true] {
        for failures in [2_i64, 3] {
            for refresh in [false, true] {
                run_case(remote, failures, refresh).await;
            }
        }
    }
}

async fn run_case(remote: bool, failures: i64, refresh: bool) {
    let (browser, control) = setup().await;
    let dir = tempfile::tempdir().unwrap();
    let (server, ipc) = ipc_peer(&control, dir.path());
    let listener = remote.then(|| spawn_ipc_server(ipc.endpoint(), server.clone()).unwrap());
    let host: Box<dyn Host> = if remote {
        Box::new(IpcHost::new(ipc))
    } else {
        Box::new(LocalHost::new(control.clone()))
    };
    let dispatcher = Dispatcher::new(host.as_ref());
    let act = |id| {
        call(
            id,
            "desktop_act",
            json!({"update":{"semantic_action":{
                "intent":"open_url","target":"http://example.invalid/fixture-161",
                "expected_effect":"Browser foreground"
            }}}),
        )
    };
    browser.io.fail_capture.store(true, Ordering::SeqCst);
    for id in 1..=failures + 1 {
        let retry = id > failures;
        if retry {
            browser.io.fail_capture.store(false, Ordering::SeqCst);
        }
        if retry && refresh {
            let observed = dispatcher
                .dispatch(call(10, "desktop_observe", json!({})))
                .await
                .unwrap();
            assert_eq!(observed["result"]["isError"], false);
        }

        let reply = tokio::time::timeout(Duration::from_secs(9), dispatcher.dispatch(act(id)))
            .await
            .unwrap()
            .unwrap();
        let status = control.status().await.unwrap();
        let counts = (
            browser.blocked.load(Ordering::SeqCst),
            browser.calls.load(Ordering::SeqCst),
            browser.lists.load(Ordering::SeqCst),
            browser.focus.load(Ordering::SeqCst),
        );
        let result = &reply["result"]["structuredContent"];
        assert_eq!(status.state, SessionState::Ready);
        assert!(reply.get("error").is_none());
        // The repeat guard counts identical submissions, including failures
        // before URL dispatch. A successful observation does not reset it.
        let dispatched = retry && failures == 2;
        let total = usize::from(dispatched);
        assert_eq!(
            counts,
            (id.min(failures) as usize, total, total, total),
            "{reply:?}"
        );
        assert_eq!(reply["result"]["isError"], !dispatched);
        if !retry {
            assert_eq!(result["status"], "failed");
            assert_eq!(result["reason"], "input_unavailable");
        } else if dispatched {
            assert_eq!(result["status"], "verified", "{result}");
        } else {
            assert_eq!(result["status"], "nack");
            assert!(
                result["reason"]
                    .as_str()
                    .unwrap()
                    .contains("Repeated identical")
            );
        }
        if retry {
            println!(
                "CASE {}",
                json!({
                    "ipc": remote,
                    "failures": failures,
                    "observe": refresh,
                    "status": result["status"],
                    "blocked_captures": counts.0,
                    "dispatches": counts.1,
                    "lists": counts.2,
                    "focus": counts.3,
                    "session": format!("{:?}", status.state)
                })
            );
        }
    }
    dispatcher.retire().await;
    if let Some(task) = listener {
        server.cancellation_token().cancel();
        task.await.unwrap().unwrap();
    }
    control.stop().await.unwrap();
}
