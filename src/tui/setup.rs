use super::*;
use crate::{
    config::{PromptTarget, ShellProfile},
    connect::descriptor::{McpDelivery, ShellDescriptor},
};
use models::{FormEvent, ProviderForm, credential};
use std::{fs, io::Write};

pub fn detect_config(path: &Path) -> io::Result<Option<AppConfig>> {
    detect_settings(path, true)
}

pub(super) fn detect_settings(path: &Path, explicit: bool) -> io::Result<Option<AppConfig>> {
    match fs::symlink_metadata(path) {
        Ok(_) => crate::cli::owner_settings(explicit.then_some(path))
            .map(Some)
            .map_err(|_| io::ErrorKind::InvalidData.into()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

pub(super) fn posture(body: &mut Rows, ui: Ui, review: Option<crate::control::ReviewStatus>) {
    let Some(review) = review else {
        body.push(ui.text(K::ReviewStatusUnknown));
        return;
    };
    let [policy, scope, entry, state] = review.posture_labels().map(|key| ui.text(key));
    body.push(format!("{policy}    {scope}"));
    body.push(format!("{entry}    {state}"));
}

pub(super) fn confirm_unattended(frame: &mut Frame<'_>, ui: Ui, cfg: &AppConfig) {
    let mut page = Page::new(ui, frame.area().width);
    let review = configured_review(cfg);
    page.body.heading(ui.text(
        if review.app_scope == crate::control::AppScope::Unrestricted {
            K::ReviewBadgeUnattendedUnrestricted
        } else {
            K::ReviewBadgeUnattendedScoped
        },
    ));
    page.body.push(ui.text(K::ReviewUnattendedStartupNotice));
    page.body.blank();
    posture(&mut page.body, ui, Some(review));
    page.hints.extend([("U", K::LiveStart), BACK]);
    page.draw(
        frame,
        Line::from(ui.text(K::ReviewPolicyUnattended)),
        &Scroll::default(),
    );
}

pub(super) fn configured_review(cfg: &AppConfig) -> crate::control::ReviewStatus {
    crate::control::ReviewStatus {
        review_policy: cfg.control.review_policy,
        app_scope: crate::control::AppScope::from_lists(
            &cfg.policy.allowed_apps,
            &cfg.policy.denied_apps,
        ),
        require_verified_non_protected_entry: cfg.policy.require_verified_non_protected_entry,
        local_resume_required: false,
        handoff_ready: None,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Preset {
    SglangOmni,
    Ollama,
    OpenAI,
    Anthropic,
    DeepSeek,
    Gemini,
    GeminiHttp,
    DashScope(QwenRegion),
    AgentShell,
    Custom,
    Skip,
}
impl Preset {
    pub fn choices() -> Vec<Self> {
        vec![
            Self::SglangOmni,
            Self::Ollama,
            Self::OpenAI,
            Self::Anthropic,
            Self::DeepSeek,
            Self::Gemini,
            Self::GeminiHttp,
            Self::DashScope(QwenRegion::Beijing),
            Self::AgentShell,
            Self::Custom,
            Self::Skip,
        ]
    }
    fn kind(&self) -> &'static str {
        match self {
            Self::SglangOmni => "sglang-omni",
            Self::Ollama => "ollama",
            Self::OpenAI => "openai-responses",
            Self::Anthropic => "anthropic",
            Self::DeepSeek => "deepseek-chat",
            Self::Gemini => "gemini-live",
            Self::GeminiHttp => "gemini-http",
            Self::DashScope(_) => "qwen-omni-realtime",
            _ => "",
        }
    }
    fn label(&self, ui: Ui) -> String {
        match self {
            Self::AgentShell => ui.text(K::ShellAgentShell).into(),
            Self::Custom => ui.text(K::SetupCustom).into(),
            Self::Skip => ui.text(K::SetupStep2Skip).into(),
            _ => models::protocol(self.kind(), ui),
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Step {
    #[default]
    Language,
    Model,
    Mode,
}
#[derive(Default)]
struct Agents {
    choices: Vec<(&'static ShellDescriptor, bool)>,
    selected: usize,
}

impl Agents {
    fn label(ui: Ui, d: &ShellDescriptor, desktop: bool) -> String {
        let mode = ui.text(if desktop {
            K::SetupAgentRequired
        } else {
            K::SetupAgentOff
        });
        format!("{} / {mode}", d.executable)
    }
}

pub struct Wizard {
    pub step: Step,
    pub locale: Locale,
    pub presets: Vec<Preset>,
    pub selected: usize,
    pub mode: ExecutionMode,
    pub pacing: ActionPacing,
    pub display: Display,
    pub notice: Option<K>,
    pub(super) checks: Checks,
    store: EnvFileStore,
    form: Option<ProviderForm>,
    custom: Option<usize>,
    agents: Option<Agents>,
    scroll: Scroll,
}
impl Default for Wizard {
    fn default() -> Self {
        Self::new(&crate::config::default_config_dir().unwrap_or_default())
    }
}
#[derive(PartialEq, Eq, Debug)]
pub enum WizardAction {
    Continue,
    SelfCheck,
    FindAgents,
    Save,
    Quit,
}
impl Wizard {
    pub fn new(root: &Path) -> Self {
        Self {
            step: Step::Language,
            locale: Locale::detect_system(),
            presets: Preset::choices(),
            selected: 0,
            mode: ExecutionMode::Standard,
            pacing: ActionPacing::Standard,
            display: Display::detect(),
            form: None,
            custom: None,
            agents: None,
            notice: None,
            checks: Checks::default(),
            store: EnvFileStore::new(root.join("env")),
            scroll: Scroll::default(),
        }
    }
    pub(super) fn agents_found(&mut self, found: Vec<&'static ShellDescriptor>) {
        let Some(agents) = &mut self.agents else {
            return;
        };
        if found.is_empty() {
            self.agents = None;
            self.notice = Some(K::SetupNoAgents);
            return;
        }
        for d in found {
            agents.choices.push((d, false));
            if d.mcp != McpDelivery::None {
                agents.choices.push((d, true));
            }
        }
    }

    fn begin_form(&mut self, kind: &str) {
        let mut form = ProviderForm::new(kind, true);
        if let Preset::DashScope(r) = self.presets[self.selected] {
            form.provider.region = Some(r)
        }
        form.refresh_source(&self.store, &AppConfig::default());
        self.form = Some(form)
    }
    pub(super) fn accepts_paste(&self) -> bool {
        self.step == Step::Model && self.form.as_ref().is_some_and(ProviderForm::accepts_paste)
    }
    pub(super) fn writing(&self) -> bool {
        self.form.as_ref().is_some_and(ProviderForm::writing)
    }
    pub fn paste(&mut self, text: &str) {
        if self.step == Step::Model
            && let Some(form) = &mut self.form
        {
            form.paste(text)
        }
    }
    pub fn handle(&mut self, key: KeyCode) -> WizardAction {
        use WizardAction::*;
        self.notice = None;
        let page = self.scroll.page.get().max(1);
        if key == Char('h') && !self.writing() && !self.checks.running {
            self.checks = Checks {
                running: true,
                ..Default::default()
            };
            return SelfCheck;
        }
        match self.step {
            Step::Language => {
                let mut i = index(&Locale::ALL, &self.locale);
                if navigate(key, &mut i, Locale::ALL.len(), page) {
                    self.locale = Locale::ALL[i]
                } else if key == Esc {
                    return Quit;
                } else if key == Enter {
                    self.step = Step::Model
                }
            }
            Step::Model => {
                if let Some(form) = &mut self.form {
                    match form.handle(
                        key,
                        self.display.ui(self.locale),
                        &AppConfig::default(),
                        &self.store,
                        page,
                    ) {
                        Ok(FormEvent::Save) => self.step = Step::Mode,
                        Ok(FormEvent::Close) => self.form = None,
                        Err(k) => self.notice = Some(k),
                        _ => {}
                    }
                } else if let Some(agents) = &mut self.agents {
                    if key == Esc {
                        self.agents = None;
                    } else if !agents.choices.is_empty() {
                        if key == Enter {
                            self.step = Step::Mode;
                        } else {
                            navigate(key, &mut agents.selected, agents.choices.len(), page);
                        }
                    }
                } else if let Some(i) = &mut self.custom {
                    if key == Esc {
                        self.custom = None
                    } else if key == Enter {
                        let kind = models::kinds()[*i];
                        self.custom = None;
                        self.begin_form(kind);
                    } else {
                        navigate(key, i, models::kinds().len(), page);
                    }
                } else if key == Esc {
                    self.step = Step::Language
                } else if key == Enter {
                    match &self.presets[self.selected] {
                        Preset::AgentShell => {
                            self.agents = Some(Agents::default());
                            return FindAgents;
                        }
                        Preset::Custom => self.custom = Some(0),
                        Preset::Skip => self.step = Step::Mode,
                        p => self.begin_form(p.kind()),
                    }
                } else {
                    navigate(key, &mut self.selected, self.presets.len(), page);
                }
            }
            Step::Mode => {
                if key == Esc {
                    self.step = Step::Model
                } else if key == Char('c') {
                    self.pacing = PACING[(index(&PACING, &self.pacing) + 1) % PACING.len()]
                } else if key == Enter {
                    return Save;
                } else {
                    let mut i = index(&MODES, &self.mode);
                    navigate(key, &mut i, MODES.len(), page);
                    self.mode = MODES[i]
                }
            }
        }
        Continue
    }
    pub fn save(&self, path: &Path, store: &EnvFileStore) -> Result<AppConfig, Error> {
        let mut cfg = AppConfig::default();
        cfg.ui.locale = Some(self.locale.tag().into());
        cfg.ui.onboarding_completed = true;
        cfg.control.execution_mode = self.mode;
        cfg.control.pacing = self.pacing;
        let mut pending = None;
        if let Some(form) = &self.form {
            let p = form.prepared();
            *models::route_mut(&mut cfg, form.role) = form.name.as_str().into();
            if matches!(
                crate::models::Catalog.resolve_protocol(&p)?,
                crate::models::WireProtocol::DashScopeRealtime
                    | crate::models::WireProtocol::GeminiLive
                    | crate::models::WireProtocol::OpenAiRealtime
            ) {
                cfg.routing.speech = "passthrough".into()
            }
            if let Some(key) = &form.secret {
                let name =
                    credential(&p).ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
                if store
                    .lookup(&name)?
                    .is_some_and(|existing| existing.expose() != key.expose())
                {
                    return Err(io::Error::from(io::ErrorKind::AlreadyExists).into());
                }
                pending = Some((name, key));
            } else {
                store.resolve(&p)?;
            }
            cfg.providers.insert(form.name.clone(), p);
        } else if let Some(agents) = &self.agents {
            let &(d, desktop) = agents
                .choices
                .get(agents.selected)
                .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
            cfg.shells
                .insert(d.id.into(), ShellProfile::builtin(d.kind, desktop));
            cfg.shell.selected = Some(d.id.into());
            cfg.routing.prompt_target = PromptTarget::AgentShell;
        } else if self.presets[self.selected] != Preset::Skip {
            return Err(io::Error::from(io::ErrorKind::InvalidInput).into());
        }
        let raw = toml::to_string(&cfg)?;
        let validated = AppConfig::from_toml_str(&raw)?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?
        }
        let mut file = fs::File::create_new(path)?;
        let result = (|| -> Result<(), Error> {
            file.write_all(raw.as_bytes())?;
            file.sync_all()?;
            if let Some((name, key)) = pending {
                store.store(&name, key)?
            }
            Ok(())
        })();
        drop(file);
        if result.is_err() {
            let _ = fs::remove_file(path);
        }
        result?;
        Ok(validated)
    }
    pub fn render(&self, frame: &mut Frame<'_>, notice: &str) {
        let ui = self.display.ui(self.locale);
        let t = |k| ui.text(k);
        let mut page = Page::new(ui, frame.area().width);
        match self.step {
            Step::Language => page.menu(
                K::SetupStep1,
                Locale::ALL.map(|l| ui.language(l).into()),
                index(&Locale::ALL, &self.locale),
            ),
            Step::Model => {
                if let Some(form) = &self.form {
                    form.render(&mut page)
                } else if let Some(agents) = &self.agents {
                    if agents.choices.is_empty() {
                        page.body.heading(t(K::ShellAgentShell));
                        page.body.push(t(K::StatusRunning));
                        page.hints.push(BACK);
                    } else {
                        page.menu(
                            K::ShellAgentShell,
                            agents
                                .choices
                                .iter()
                                .map(|(d, desktop)| Agents::label(ui, d, *desktop)),
                            agents.selected,
                        );
                        page.body.push(t(K::ShellScopeDisclosure));
                    }
                } else if let Some(i) = self.custom {
                    page.menu(
                        K::ModelsProtocol,
                        models::kinds()
                            .into_iter()
                            .map(|kind| models::protocol(kind, ui)),
                        i,
                    )
                } else {
                    page.menu(
                        K::SetupStep2,
                        self.presets.iter().map(|p| p.label(ui)),
                        self.selected,
                    )
                }
            }
            Step::Mode => {
                page.body.heading(t(K::SetupStep3));
                page.body.blank();
                if let Some(agents) = &self.agents {
                    let (d, desktop) = agents.choices[agents.selected];
                    page.body.push(Agents::label(ui, d, desktop));
                    page.body
                        .push(format!("{} / {}", t(K::ModelsModelId), t(K::TuiDefault)));
                    page.body.push(t(K::ShellScopeDisclosure));
                } else {
                    page.body.push(self.form.as_ref().map_or_else(
                        || self.presets[self.selected].label(ui),
                        |f| ui.safe(&f.name),
                    ));
                }
                page.body.blank();
                for mode in MODES {
                    page.body.item(mode == self.mode, t(mode_keys(mode).0))
                }
                page.body.blank();
                page.body.push(t(mode_keys(self.mode).1));
                page.body.blank();
                page.body.push(format!(
                    "[c] {}   {}",
                    t(K::PanelPacing),
                    t(pacing_key(self.pacing))
                ));
                page.hints.extend([("Enter", K::SetupFinish), BACK]);
            }
        }
        if !self.form.as_ref().is_some_and(ProviderForm::writing) {
            page.hints.push(("h", K::SelfCheckBtn))
        }
        page.notice = if let Some(k) = self.notice {
            t(k).into()
        } else if !notice.is_empty() {
            ui.safe(notice)
        } else {
            self.checks.lines(ui).join("   /   ")
        };
        let header = Line::styled(
            format!("{}    {}/3", t(K::SetupTitle), self.step as usize + 1),
            Style::default().bold(),
        );
        page.draw(frame, header, &self.scroll)
    }
}

#[cfg(test)]
mod agent_tests {
    use super::*;
    use crate::connect::descriptor::{SHELL_DESCRIPTORS, ShellKind};

    fn picker(root: &Path) -> Wizard {
        let mut wizard = Wizard::new(root);
        wizard.handle(Enter);
        wizard.selected = index(&wizard.presets, &Preset::AgentShell);
        assert_eq!(wizard.handle(Enter), WizardAction::FindAgents);
        wizard
    }

    #[test]
    fn agent_setup_saves_only_the_selected_preset_and_explicit_attachment() {
        for d in SHELL_DESCRIPTORS
            .iter()
            .filter(|d| d.kind != ShellKind::Custom)
        {
            for attach in [false, true] {
                let dir = tempfile::tempdir().unwrap();
                let path = dir.path().join("settings.toml");
                let store = EnvFileStore::new(dir.path().join("env"));
                let mut wizard = picker(dir.path());
                wizard.agents_found(vec![d]);
                if attach {
                    wizard.handle(Down);
                }
                wizard.handle(Enter);
                assert_eq!(wizard.step, Step::Mode);
                assert!(!path.exists());
                assert_eq!(wizard.handle(Enter), WizardAction::Save);
                wizard.save(&path, &store).unwrap();
                let cfg = detect_config(&path).unwrap().unwrap();
                assert_eq!(cfg.routing.prompt_target, PromptTarget::AgentShell);
                assert_eq!(cfg.shell.selected.as_deref(), Some(d.id));
                assert_eq!(cfg.shells.len(), 1);
                let profile = &cfg.shells[d.id];
                assert_eq!(profile.descriptor().unwrap().kind, d.kind);
                assert_eq!(
                    profile.desktop_required(),
                    attach && d.mcp != McpDelivery::None
                );
                assert!(cfg.providers.is_empty() && !store.path.exists());
                let saved = fs::read(&path).unwrap();
                assert!(wizard.save(&path, &store).is_err());
                assert_eq!(fs::read(path).unwrap(), saved);
            }
        }
    }

    #[test]
    fn cancelled_or_empty_discovery_cannot_route_a_skipped_setup_to_an_agent() {
        let dir = tempfile::tempdir().unwrap();
        let mut w = picker(dir.path());
        w.handle(Enter);
        assert_eq!(w.step, Step::Model);
        w.handle(Esc);
        w.agents_found(vec![&SHELL_DESCRIPTORS[0]]);
        assert_eq!(w.handle(Enter), WizardAction::FindAgents);
        w.agents_found(vec![]);
        assert_eq!(w.notice, Some(K::SetupNoAgents));
        assert_eq!(w.handle(Enter), WizardAction::FindAgents);
        w.agents_found(vec![&SHELL_DESCRIPTORS[0]]);
        for key in [Down, Enter, Esc, Esc, End, Enter] {
            w.handle(key);
        }
        assert_eq!(w.handle(Enter), WizardAction::Save);
        let cfg = w
            .save(
                &dir.path().join("settings.toml"),
                &EnvFileStore::new(dir.path().join("env")),
            )
            .unwrap();
        assert!(cfg.shells.is_empty() && cfg.shell.selected.is_none());
        assert_eq!(cfg.routing.prompt_target, PromptTarget::LocalBrain);
    }
}
