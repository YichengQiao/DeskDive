//! Optional, pre-session model discovery for built-in ACP agents.
use super::command;
use crate::{
    config::shell::valid_model_id,
    connect::descriptor::ShellKind,
    subprocess::{ShellEvent, ShellPipes, supervise_shell},
};
use serde_json::{Value, json};
use std::{
    thread,
    time::{Duration, Instant},
};
use tokio_util::sync::CancellationToken;

pub(super) fn supports_options(result: &Value) -> bool {
    result["agentCapabilities"]["sessionCapabilities"]["options"].is_object()
}

fn selector(result: &Value) -> Option<&Value> {
    let mut matches = result["configOptions"]
        .as_array()?
        .iter()
        .filter(|o| o["id"] == "model");
    let option = matches.next()?;
    (matches.next().is_none()
        && option["type"] == "select"
        && (option.get("category").is_none() || option["category"] == "model"))
        .then_some(option)
}

pub(super) fn confirmed(result: &Value, id: &str) -> bool {
    selector(result).is_some_and(|o| o["currentValue"] == id)
}

fn choices(result: &Value) -> Option<Vec<String>> {
    let mut ids = Vec::new();
    for item in selector(result)?["options"].as_array()? {
        // ACP permits both plain options and groups.
        let group = match item.get("options") {
            None => std::slice::from_ref(item),
            Some(options) => options.as_array()?.as_slice(),
        };
        for option in group {
            if let Some(id) = option["value"].as_str().filter(|s| valid_model_id(s))
                && !ids.iter().any(|seen| seen == id)
            {
                ids.push(id.to_owned());
                if ids.len() == 256 {
                    return Some(ids);
                }
            }
        }
    }
    (!ids.is_empty()).then_some(ids)
}

fn query(kind: ShellKind, cancel: CancellationToken) -> Option<Vec<String>> {
    let spec = command::model_probe(kind).ok()?;
    let cwd = spec.cwd;
    let mut pipes =
        ShellPipes::spawn(spec.program, spec.args, spec.env, &cwd, cancel.clone()).ok()?;
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut rpc = |id: u8, method: &str, params: Value| -> Option<Value> {
        let request = json!({"jsonrpc":"2.0","id":id,"method":method,"params":params});
        let mut bytes = request.to_string().into_bytes();
        bytes.push(b'\n');
        pipes.write(bytes, false).ok()?;
        while !cancel.is_cancelled() && Instant::now() < deadline {
            match pipes.read().ok()? {
                ShellEvent::Idle { .. } => thread::sleep(Duration::from_millis(2)),
                ShellEvent::Progress => {}
                ShellEvent::Exited(_) => return None,
                ShellEvent::Record(bytes) => {
                    let frame: Value = serde_json::from_slice(&bytes).ok()?;
                    if frame["jsonrpc"] != "2.0" {
                        return None;
                    }
                    if frame.get("method").is_some() {
                        // No permission or other server request can be served by setup.
                        if frame.get("id").is_some() {
                            return None;
                        }
                        continue;
                    }
                    if frame["id"] != id || frame.get("error").is_some() {
                        return None;
                    }
                    return frame.get("result").cloned();
                }
            }
        }
        None
    };
    let init = rpc(
        1,
        "initialize",
        json!({"protocolVersion":1,"clientCapabilities":{}}),
    )?;
    if init["protocolVersion"] != 1 || !supports_options(&init) {
        return None;
    }
    choices(&rpc(2, "session/options", json!({"cwd":cwd.to_str()?}))?)
}

pub(crate) async fn available_models(kind: ShellKind) -> Option<Vec<String>> {
    supervise_shell(CancellationToken::new(), move |token| query(kind, token))
        .await
        .ok()
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::ShellProfile;

    #[test]
    fn model_choices_filter_unsafe_ids_and_ambiguous_selectors() {
        let mut o = json!({"id":"model","type":"select","currentValue":"a",
            "options":[{"value":"a"},{"value":"b"},{"value":"a"},{"value":"a\nb"},{"value":""}]});
        let list = |o: &Value| json!({"configOptions":[{"id":"mode"},o]});
        assert_eq!(choices(&list(&o)).unwrap(), ["a", "b"]);
        o["options"] = json!([{"group":"one","options":[{"value":"a"}]},
                              {"group":"two","options":[{"value":"b"}]}]);
        assert_eq!(choices(&list(&o)).unwrap(), ["a", "b"]);
        assert!(choices(&json!({"configOptions":[o,o]})).is_none());
        o["category"] = json!("mode");
        assert!(!confirmed(&list(&o), "a"));
        o["category"] = json!("model");
        o["type"] = json!("boolean");
        assert!(choices(&list(&o)).is_none());
    }

    #[test]
    fn model_override_only_applies_to_builtin_acp_profiles() {
        let valid = |kind: &str, id: &str| {
            let profile: ShellProfile = serde_json::from_value(json!({
                "kind":kind, "desktop":"off", "model":id
            }))
            .unwrap();
            profile.descriptor().is_ok()
        };
        assert!(valid("agy", "provider/name:1.2+build@latest"));
        for kind in ["codex", "claude", "custom"] {
            assert!(!valid(kind, "provider/a"));
        }
        for id in ["", "two words", "abc\u{1b}[2J", &"a".repeat(161)] {
            assert!(!valid("agy", id));
        }
    }
}
