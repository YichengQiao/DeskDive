//! #161: real controller, OS verifier and Gemini Live socket. No OS action or cloud API.
use crate::{
    control::{SessionEvent, SessionState, start_control},
    models::routing::{RoutingConfig, build_models},
    support::{Harness, config},
};
use futures::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    sync::{Arc, atomic::Ordering},
    time::Duration,
};
use tokio::{
    net::{TcpListener, TcpStream},
    time::{Instant, timeout, timeout_at},
};
use tokio_tungstenite::{
    WebSocketStream, accept_async,
    tungstenite::{Error, Message, error::ProtocolError},
};

pub const URL: &str = "https://example.invalid/fixture-161";
type Socket = WebSocketStream<TcpStream>;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Change {
    None,
    Focus,
    // The stock Harness flips one green channel in its synthetic 64x48 raster.
    Pixel,
}

thread_local! {
    static FIXTURE: RefCell<Option<(Arc<Harness>, Change, usize)>> = const { RefCell::new(None) };
}

// Called only on the single-thread test runtime, in place of the native launcher.
pub fn launch() {
    FIXTURE.with_borrow_mut(|slot| {
        let (io, change, count) = slot.as_mut().unwrap();
        *count += 1;
        if *change == Change::Focus {
            io.window.fetch_add(1, Ordering::Relaxed);
        } else if *change == Change::Pixel {
            io.pixel.fetch_xor(255, Ordering::Relaxed);
        }
    });
}

async fn read(ws: &mut Socket) -> Option<Value> {
    loop {
        match ws.next().await {
            Some(Ok(Message::Ping(_))) => ws.flush().await.unwrap(),
            None
            | Some(Ok(Message::Close(_)))
            | Some(Err(Error::Protocol(ProtocolError::ResetWithoutClosingHandshake))) => {
                return None;
            }
            Some(Ok(message)) => {
                return Some(serde_json::from_slice(&message.into_data()).unwrap());
            }
            Some(Err(e)) => panic!("socket failed: {e}"),
        }
    }
}

async fn send(ws: &mut Socket, data: Value) {
    ws.send(Message::text(data.to_string())).await.unwrap();
}

async fn scenario(change: Change) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let routes = RoutingConfig::from_toml_str(&format!(
        r#"
        [routing]
        speech = "passthrough"
        brain = "live"
        motor = "direct"
        verify = "os"
        [profiles.live]
        adapter = "gemini-live"
        model = "fixture"
        api_key_env = "CARGO_PKG_NAME"
        endpoint = "ws://{}"
    "#,
        listener.local_addr().unwrap()
    ))
    .unwrap();
    let io = Arc::new(Harness::default());
    FIXTURE.replace(Some((io.clone(), change, 0)));
    let control = start_control(
        config(),
        io.clone(),
        io.clone(),
        None,
        build_models(&routes).unwrap(),
    )
    .await
    .unwrap();
    let mut events = control.events().await.unwrap();
    control.command("Open the fixture".into()).await.unwrap();
    let mut ws = accept_async(listener.accept().await.unwrap().0)
        .await
        .unwrap();
    let setup = read(&mut ws).await.unwrap();
    assert_eq!(setup["setup"]["model"], "models/fixture");
    send(&mut ws, json!({"setupComplete":{}})).await;
    assert_eq!(
        read(&mut ws).await.unwrap()["realtimeInput"]["text"],
        "Open the fixture"
    );
    let first = read(&mut ws).await.unwrap();
    let initial = &first["realtimeInput"]["video"];
    assert_eq!(initial["mimeType"], "image/jpeg");
    assert!(!initial["data"].as_str().unwrap().is_empty());
    println!("{change:?} initial_frame=image/jpeg");
    for step in 1..=3 {
        let id = format!("launch-{step}");
        let started = Instant::now();
        send(
            &mut ws,
            json!({"toolCall":{"functionCalls":[{
                "id":id,"name":"semantic_action",
                "args":{"intent":"open_url","target":URL,"expected_effect":"Page visible"}
            }]}}),
        )
        .await;
        // Give the one-frame-per-second Live uploader a full interval before retrying.
        let deadline = started + Duration::from_millis(1400);
        let (mut replies, mut frames, mut closed) = (0, 0, false);
        while let Ok(item) = timeout_at(deadline, read(&mut ws)).await {
            let ms = started.elapsed().as_millis();
            let Some(item) = item else {
                closed = true;
                println!("{change:?} step={step} +{ms}ms socket_closed");
                break;
            };
            if let Some(video) = item["realtimeInput"].get("video") {
                frames += 1;
                println!(
                    "{change:?} step={step} +{ms}ms video_same_as_initial={}",
                    video == initial
                );
                assert_eq!(replies, 1, "frame preceded tool feedback");
                assert_eq!(video["mimeType"], "image/jpeg");
                assert_eq!(video == initial, change != Change::Pixel || step == 2);
            } else {
                let responses = item["toolResponse"]["functionResponses"]
                    .as_array()
                    .expect("expected tool response");
                assert_eq!(responses.len(), 1);
                let reply = &responses[0];
                println!("{change:?} step={step} +{ms}ms reply={reply}");
                assert_eq!(reply["id"], id);
                assert_eq!(reply["name"], "semantic_action");
                let result = &reply["response"]["result"];
                assert_eq!(result["status"], "verified");
                assert!(result["observation_id"].is_u64());
                assert_eq!(
                    result["verdict"]["uncertain"]["reason"],
                    "Insufficient local evidence"
                );
                replies += 1;
            }
        }
        let state = control.status().await.unwrap().state;
        println!(
            "{change:?} step={step} replies={replies} frames={frames} closed={closed} state={state:?}"
        );
        assert_eq!(FIXTURE.with_borrow(|f| f.as_ref().unwrap().2), step);
        if step < 3 {
            assert_eq!(state, SessionState::Running);
            assert_eq!(replies, 1);
            assert_eq!(frames, usize::from(change != Change::None));
            assert!(!closed);
        } else {
            assert_eq!(state, SessionState::Paused);
            assert_eq!((replies, frames, closed), (0, 0, true));
        }
    }
    let mut errors = Vec::new();
    while let Ok(event) = events.try_recv() {
        if let SessionEvent::Error(e) = event {
            errors.push(e);
        }
    }
    println!("{change:?} errors={errors:?}");
    assert_eq!(
        errors,
        [match change {
            Change::None => "Paused after three actions without screen or focus progress",
            Change::Focus | Change::Pixel => "Paused after three unsuccessful verifications",
        }]
    );
    FIXTURE.take();
    control.stop().await.unwrap();
}

#[tokio::test]
async fn live_launch_feedback() {
    for change in [Change::None, Change::Focus, Change::Pixel] {
        timeout(Duration::from_secs(12), scenario(change))
            .await
            .expect("loopback scenario timed out");
    }
}
