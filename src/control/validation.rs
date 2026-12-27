//! Argument checks only. Admission and desktop state belong to the owner.

use super::{
    Action, ActionBlock, ActionBlockStep, ControlError, DialogAction, FileChoiceMode, Update,
    block::MAX_WORKFLOW_TEXT_SCALARS,
};
use crate::{
    desktop::{NormPoint, Rect},
    models::{Predicate, PredicateCondition, Target, TextMechanism, TextMode, parse_label_query},
    overlay::OverlayShape,
};

pub struct ControlValidation;

impl ControlValidation {
    /// A bare application, a trailing slash and the explicit question mark
    /// all request discovery. Slashes inside a button name remain literal.
    pub(super) fn background_target(update: &Update) -> Option<(&str, &str)> {
        let Update::SemanticAction { intent, target, .. } = update else {
            return None;
        };
        if !intent.eq_ignore_ascii_case("press_button") {
            return None;
        }
        let (app, label) = target.split_once('/').unwrap_or((target, ""));
        Some((app, if label == "?" { "" } else { label }))
    }

    pub(super) fn background_intent(
        update: &Update,
    ) -> Option<crate::desktop::semantic::BackgroundActionIntent> {
        let (application, label) = Self::background_target(update)?;
        Some(
            crate::desktop::semantic::BackgroundActionIntent::PressButton {
                application: application.to_owned(),
                label: label.to_owned(),
            },
        )
    }

    pub fn model_timeout_secs(value: Option<u64>) -> Result<(), ControlError> {
        if let Some(seconds) = value {
            Self::model_timeout(std::time::Duration::from_secs(seconds))?;
        }
        Ok(())
    }

    pub(super) fn model_timeout(timeout: std::time::Duration) -> Result<(), ControlError> {
        require(!timeout.is_zero(), "model_timeout_secs must be positive")
    }

    pub(super) fn normalize(update: &mut Update) {
        match update {
            Update::Ready(Action::Key { chord }) => {
                for key in chord {
                    if key == "\x08" {
                        *key = "Backspace".into();
                    }
                }
            }
            Update::Ready(Action::Text(text)) if text == "\x08" => {
                *update = Update::Ready(Action::Key {
                    chord: vec!["Backspace".into()],
                });
            }
            _ => {}
        }
    }

    pub(super) fn still_request(update: &Update) -> bool {
        matches!(update, Update::StillExport)
            || matches!(update,
            Update::SemanticAction {intent, ..} if ["save_screenshot", "still_export"]
                .iter().any(|alias| intent.trim().eq_ignore_ascii_case(alias)))
    }

    pub fn update(update: &Update) -> Result<(), ControlError> {
        match update {
            Update::StillExport => Err(ControlError::InvalidRequest(
                super::STILL_EXPORT_UNAVAILABLE.into(),
            )),
            Update::Begin(_) => Ok(()),
            Update::Delta(text) | Update::Cancelled(text) => nonblank(text),
            Update::Ready(action) => Self::action(action),
            Update::Block(block) => Self::action_block(block),
            Update::SemanticAction {
                intent,
                target,
                expected_effect,
            } => {
                require(
                    !Self::still_request(update),
                    "Still export is not a semantic action",
                )?;
                require(
                    !intent.trim().is_empty(),
                    "intent must be a nonblank string",
                )?;
                if let Some((app, label)) = Self::background_target(update) {
                    require(
                        crate::desktop::semantic::check_application(app, &[]).is_ok()
                            && (label.is_empty()
                                || crate::desktop::semantic::valid_button_label(label)),
                        "Expected an exact application/button label or application/?",
                    )?;
                }
                if !intent.eq_ignore_ascii_case("clipboard_paste") {
                    require(
                        !target.trim().is_empty(),
                        "target must be a nonblank string",
                    )?;
                }
                require(
                    !expected_effect.trim().is_empty(),
                    "expected_effect must describe the expected change",
                )
            }
            Update::SceneDelta { changes, .. } => {
                require(changes.len() <= 16, "Expected at most 16 shapes")?;
                changes.iter().enumerate().try_for_each(|(i, shape)| {
                    Self::shape(shape).map_err(|error| match error {
                        ControlError::InvalidRequest(reason) => {
                            ControlError::InvalidRequest(format!("shapes[{i}].{reason}"))
                        }
                        other => other,
                    })
                })
            }
        }
    }

    pub(super) fn shape(shape: &OverlayShape) -> Result<(), ControlError> {
        match shape {
            OverlayShape::Circle { center, radius_px } => circle(*center, *radius_px),
            OverlayShape::Box { bounds } => rectangle(*bounds),
            OverlayShape::Arrow { from, to } => arrow(*from, *to),
            OverlayShape::Label { at, text } => label(*at, text),
        }
    }

    pub fn action(action: &Action) -> Result<(), ControlError> {
        match action {
            Action::Move { target }
            | Action::Inspect {
                target: Some(target),
            } => check_target("target", target),
            Action::Click {
                target,
                button,
                count,
                modifiers,
                option,
                ..
            } => {
                check_target("target", target)?;
                require(*count > 0, "Click count must be in [1,255]")?;
                for (index, modifier) in modifiers.iter().enumerate() {
                    require(
                        !modifiers[..index].contains(modifier),
                        "Duplicate click modifier",
                    )?;
                }
                if let Some(option) = option {
                    nonblank(option)?;
                    require(
                        matches!(button, crate::desktop::MouseButton::Left)
                            && *count == 1
                            && modifiers.is_empty(),
                        "Click option requires a plain left single click",
                    )?;
                }
                Ok(())
            }
            Action::Drag { from, to } => {
                check_target("from", from)?;
                check_target("to", to)
            }
            Action::Scroll { target, delta } => {
                check_target("target", target)?;
                require(
                    *delta != 0 && (-20..=20).contains(delta),
                    "scroll.delta must be a nonzero integer in [-20,20]",
                )
            }
            Action::TypeText {
                text,
                target,
                mode,
                mechanism,
            } => {
                if let Some(target) = target {
                    check_target("target", target)?;
                }
                if matches!(mechanism, TextMechanism::SetValue) {
                    require(target.is_some(), "Set-value text needs a target")?;
                }
                if matches!(mode, TextMode::Clear) {
                    require(
                        text.is_empty(),
                        "Clear text mode must not include replacement text",
                    )?;
                } else {
                    require(!text.is_empty(), "Text must not be empty")?;
                }
                Ok(())
            }
            Action::Key { chord } => {
                require(!chord.is_empty(), "Empty key chord")?;
                require(
                    chord.iter().all(|key| !key.trim().is_empty()),
                    "chord must contain nonblank key names",
                )
            }
            Action::Text(text) => require(!text.is_empty(), "Text must not be empty"),
            Action::HandleDialog { action, text } => {
                if let Some(text) = text {
                    require(
                        matches!(action, DialogAction::Accept),
                        "Dialog text is only valid when accepting",
                    )?;
                    nonblank(text)?;
                }
                Ok(())
            }
            Action::ChooseFile { mode, path, paths } => {
                let paths: Vec<&String> = match path {
                    Some(path) => {
                        require(
                            paths.is_empty(),
                            "Choose_file accepts path or paths, not both",
                        )?;
                        vec![path]
                    }
                    None => paths.iter().collect(),
                };
                require(!paths.is_empty(), "Choose_file needs path or paths")?;
                require(paths.len() == 1, "Choose_file accepts exactly one path")?;
                for path in &paths {
                    require(
                        !path.trim().is_empty() && !path.contains('\0'),
                        "Choose_file paths must be nonblank",
                    )?;
                    require(
                        !protected_path(path),
                        "Choose_file refuses protected system or credential paths",
                    )?;
                    if matches!(mode, FileChoiceMode::Save) {
                        let path = std::path::Path::new(path);
                        require(!path.is_dir(), "Save dialog path must name a file")?;
                    }
                }
                Ok(())
            }
            Action::Circle { center, radius_px } => circle(*center, *radius_px),
            Action::Box { bounds } => rectangle(*bounds),
            Action::Arrow { from, to } => arrow(*from, *to),
            Action::Label { at, text } => label(*at, text),
            Action::Wait(delay) => require(
                tokio::time::Instant::now().checked_add(*delay).is_some(),
                "Invalid wait",
            ),
            Action::Inspect { target: None } | Action::Stop | Action::Clear => Ok(()),
        }
    }

    pub fn workflow(workflow: &super::Workflow) -> Result<(), ControlError> {
        use super::block::*;
        let len = workflow.steps.len();
        require(
            (1..=MAX_WORKFLOW_STEPS).contains(&len),
            &format!("Expected 1 to {MAX_WORKFLOW_STEPS} workflow steps"),
        )?;
        let mut previous = 0;
        require(
            workflow.checkpoints.len() <= MAX_WORKFLOW_CHECKPOINTS
                && workflow.checkpoints.iter().all(|&ordinal| {
                    let valid = ordinal > previous && usize::from(ordinal) < len;
                    previous = ordinal;
                    valid
                }),
            &format!(
                "Expected up to {MAX_WORKFLOW_CHECKPOINTS} increasing intermediate checkpoint ordinals"
            ),
        )?;

        let mut wait = 0;
        let mut text = 0;
        let mut actuating = false;
        for step in &workflow.steps {
            match step {
                WorkflowStep::Wait { ms, until } => {
                    if let Some(predicate) = until {
                        require(*ms > 0, "Wait until needs a positive timeout")?;
                        validate_predicate(predicate)?;
                    }
                    require(
                        *ms <= MAX_WORKFLOW_WAIT_MS,
                        &format!("Workflow wait exceeds {MAX_WORKFLOW_WAIT_MS} ms"),
                    )?;
                    wait += ms;
                    require(
                        wait <= MAX_WORKFLOW_TOTAL_WAIT_MS,
                        &format!("Workflow waits exceed {MAX_WORKFLOW_TOTAL_WAIT_MS} ms"),
                    )?;
                    continue;
                }
                WorkflowStep::TypeText {
                    text: value,
                    target,
                    mode,
                    ..
                } => {
                    text += value.chars().count();
                    require(
                        text <= MAX_WORKFLOW_TEXT_SCALARS,
                        &format!("Workflow text exceeds {MAX_WORKFLOW_TEXT_SCALARS} characters"),
                    )?;
                    if target.is_some() && matches!(mode, TextMode::Clear) {
                        wait += 150;
                        require(
                            wait <= MAX_WORKFLOW_TOTAL_WAIT_MS,
                            &format!("Workflow waits exceed {MAX_WORKFLOW_TOTAL_WAIT_MS} ms"),
                        )?;
                    }
                }
                WorkflowStep::PressKey { chord } => require(
                    chord.len() <= MAX_WORKFLOW_CHORD_KEYS,
                    "Workflow chord exceeds 8 keys",
                )?,
                WorkflowStep::Click { count, option, .. } => {
                    require(
                        *count <= MAX_WORKFLOW_CLICK_COUNT,
                        "Workflow click count exceeds 3",
                    )?;
                    if let Some(option) = option {
                        nonblank(option)?;
                        // Validate the option, click, settle and commit the choice.
                        text += option.chars().count();
                        require(
                            text <= MAX_WORKFLOW_TEXT_SCALARS,
                            &format!(
                                "Workflow text exceeds {MAX_WORKFLOW_TEXT_SCALARS} characters"
                            ),
                        )?;
                        wait += 600;
                        require(
                            wait <= MAX_WORKFLOW_TOTAL_WAIT_MS,
                            &format!("Workflow waits exceed {MAX_WORKFLOW_TOTAL_WAIT_MS} ms"),
                        )?;
                    }
                }
                _ => {}
            }
            Self::action(&step.clone().into())?;
            actuating = true;
        }
        require(actuating, "Workflow needs an actuating step")
    }

    pub fn action_block(block: &ActionBlock) -> Result<(), ControlError> {
        require(
            (1..=ActionBlock::MAX_STEPS).contains(&block.steps().len()),
            "Expected 1 to 3 steps",
        )?;
        block.steps().iter().try_for_each(|step| {
            require(
                !matches!(step, ActionBlockStep::Drag { .. }),
                "Drag is only available in guarded workflows",
            )?;
            require(
                !matches!(step, ActionBlockStep::Wait { until: Some(_), .. }),
                "Wait until is only available in guarded workflows",
            )?;
            Self::action(&step.clone().into())
        })
    }
}

fn validate_predicate(predicate: &Predicate) -> Result<(), ControlError> {
    check_target("until.target", &predicate.target)?;
    match predicate.condition {
        PredicateCondition::Value => {
            let value = predicate.value.as_deref().ok_or_else(|| {
                ControlError::InvalidRequest("Predicate value is required".into())
            })?;
            nonblank(value)?;
            require(
                value.chars().count() <= MAX_WORKFLOW_TEXT_SCALARS,
                "Predicate value exceeds the text limit",
            )
        }
        _ => require(
            predicate.value.is_none(),
            "Predicate value is only valid with the value condition",
        ),
    }
}

fn protected_path(path: &str) -> bool {
    let normalized = path.trim().replace('\\', "/");
    if normalized.split('/').any(|part| part == "..") {
        return true;
    }
    let lower = normalized.to_ascii_lowercase();
    let protected_roots = [
        "/system",
        "/bin",
        "/sbin",
        "/usr",
        "/etc",
        "/private/etc",
        "/library",
    ];
    let posix = protected_roots
        .iter()
        .any(|root| lower == *root || lower.starts_with(&format!("{root}/")));
    let windows_roots = [
        "/windows",
        "/program files",
        "/program files (x86)",
        "/programdata",
        "/system32",
    ];
    let windows = lower.len() >= 3
        && lower.as_bytes()[0].is_ascii_alphabetic()
        && lower.as_bytes()[1] == b':'
        && lower.as_bytes()[2] == b'/'
        && windows_roots.iter().any(|root| {
            let rest = &lower[2..];
            rest == *root || rest.starts_with(&format!("{root}/"))
        });
    posix
        || windows
        || lower.contains("/.ssh/")
        || lower.ends_with("/.ssh")
        || lower.contains("/library/keychains")
        || lower.contains("/.gnupg")
        || lower.contains("/microsoft/credentials")
        || lower.contains("/microsoft/vault")
}

fn require(valid: bool, message: &str) -> Result<(), ControlError> {
    if valid {
        Ok(())
    } else {
        Err(ControlError::InvalidRequest(message.into()))
    }
}

fn nonblank(text: &str) -> Result<(), ControlError> {
    require(!text.trim().is_empty(), "Expected nonblank text")
}

fn check_target(field: &str, target: &Target) -> Result<(), ControlError> {
    match target {
        Target::Node(_) => Ok(()),
        Target::Point(p) => point(&format!("{field}.point"), *p),
        Target::Query(query) => {
            require(
                !query.trim().is_empty(),
                &format!("{field}.query must be a nonblank string"),
            )?;
            if query.starts_with("node:") {
                require(
                    parse_label_query(query).is_some(),
                    &format!("{field} contains an invalid semantic selector"),
                )?;
            }
            if let Some(parsed) = parse_label_query(query) {
                let bounded = |text: &str| text.chars().count() <= MAX_WORKFLOW_TEXT_SCALARS;
                match parsed {
                    crate::models::LabelQuery::Label(label) => {
                        require(
                            bounded(&label),
                            &format!("{field} label exceeds the text limit"),
                        )?;
                    }
                    crate::models::LabelQuery::Scoped { label, within } => {
                        require(
                            bounded(&label) && bounded(&within),
                            &format!("{field} label exceeds the text limit"),
                        )?;
                    }
                    crate::models::LabelQuery::Node(selector) => {
                        let fields = [
                            selector.label.as_deref(),
                            selector.within.as_deref(),
                            selector.role.as_deref(),
                            selector.name.as_deref(),
                            selector.value.as_deref(),
                        ];
                        require(
                            fields.into_iter().flatten().all(bounded),
                            &format!("{field} selector field exceeds the text limit"),
                        )?;
                    }
                }
            }
            Ok(())
        }
    }
}

fn point(field: &str, p: NormPoint) -> Result<(), ControlError> {
    if super::canvas::point(p) {
        return Ok(());
    }
    let axis = if (0.0..=1.0).contains(&p.x) { "y" } else { "x" };
    Err(ControlError::InvalidRequest(format!(
        "{field}.{axis} must be in [0,1]. Express x and y as fractions of screen width and height."
    )))
}

fn circle(center: NormPoint, radius: f64) -> Result<(), ControlError> {
    point("circle.center", center)?;
    require(
        radius.is_finite() && radius > 0.0,
        "circle.radius_px must be positive",
    )
}

fn rectangle(bounds: Rect) -> Result<(), ControlError> {
    require(
        bounds.width > 0 && bounds.height > 0,
        "box.bounds.width and height must be positive",
    )
}

fn arrow(from: NormPoint, to: NormPoint) -> Result<(), ControlError> {
    point("arrow.from", from)?;
    point("arrow.to", to)
}

fn label(at: NormPoint, text: &str) -> Result<(), ControlError> {
    point("label.at", at)?;
    nonblank(text)
}
