//! Shape at device scale, lay out the rows, then crop pixels and hits to one viewport.
use cosmic_text::{
    Attrs, Buffer, Color, Ellipsize, EllipsizeHeightLimit, FontSystem, Metrics, Shaping,
    SwashCache, Weight, Wrap,
};
use tiny_skia::{PathBuilder, Pixmap, PixmapPaint, Transform};

use super::*;
use crate::{
    daemon::{WatchState, WatchStatus},
    i18n::measure::measure_width,
    overlay::{
        OverlayError,
        foreground::target_key,
        render::{
            AMBER as PAUSE, INK, MUTED as SECONDARY, OBSIDIAN, PURE_WHITE, VIOLET_ACCENT,
            draw_app_cloud_logo, draw_buffer, face, fill, fill_stop_pill, rounded, stroke,
        },
    },
    recording::{RecordingErrorCode, RecordingState, RecordingStatus},
};

const TILE_BG: Color = Color::rgba(255, 255, 255, 232);
const TILE_RIM: Color = Color::rgba(139, 92, 246, 108);
const FOOTER_BG: Color = Color::rgba(255, 255, 255, 200);
const FOOTER_RIM: Color = Color::rgba(17, 15, 28, 42);
const SELECTED_BG: Color = Color::rgba(139, 92, 246, 30);
const SELECTED_RIM: Color = Color::rgba(124, 58, 237, 142);
const HOVER_BG: Color = Color::rgba(124, 58, 237, 22);
const HOVER_DARK_BG: Color = Color::rgba(255, 255, 255, 26);
const DIVIDER_INK: Color = Color::rgba(139, 92, 246, 56);
const SCROLL_THUMB: Color = Color::rgba(104, 94, 138, 136);

impl WatchStatus {
    pub(crate) fn ui_state(&self) -> Option<MsgKey> {
        Some(match self.state {
            WatchState::Idle if self == &Self::default() => return None,
            WatchState::Idle => MsgKey::WatchIdle,
            WatchState::Watching => MsgKey::WatchActive,
            WatchState::Matched => MsgKey::WatchMatched,
            WatchState::LocalOnly => MsgKey::WatchLocalOnly,
            WatchState::Unavailable => MsgKey::WatchUnavailable,
        })
    }
}

// The popover and console share status semantics, including the ASCII catalog.
impl RecordingStatus {
    pub(crate) fn ui_status(&self, text: impl Fn(MsgKey) -> &'static str) -> String {
        if self.is_active() {
            text(MsgKey::RecActive).replace("{elapsed}", &self.formatted_elapsed())
        } else if self.state == RecordingState::Unavailable {
            text(MsgKey::RecUnavailable).into()
        } else {
            text(MsgKey::RecOff).into()
        }
    }

    pub(crate) fn ui_notice(&self) -> Option<MsgKey> {
        use MsgKey::*;
        match self.error_code {
            Some(RecordingErrorCode::DiskFull) => Some(RecDiskFull),
            Some(RecordingErrorCode::NoFfmpeg) => Some(RecNoFfmpeg),
            Some(RecordingErrorCode::CleanUnsupported) => Some(RecCleanUnsupported),
            _ if self.state == RecordingState::ProtectedPaused => Some(RecProtectedPaused),
            Some(_) => Some(RecNoticeFailed),
            None if self.state == RecordingState::Failed => Some(RecNoticeFailed),
            None => None,
        }
    }
}

impl QuickPanel {
    /// Bind the label and the explicit action to the same menu snapshot.
    pub fn recording_action(&self) -> Option<(&'static str, PanelAction)> {
        let catalog = I18nCatalog::new(self.settings.locale);
        if self.recording.is_active() {
            Some((catalog.text(MsgKey::RecStop), PanelAction::StopRecording))
        } else if self.recording.state == RecordingState::Unavailable
            || self
                .review
                .is_some_and(|review| review.handoff_ready.is_some())
        {
            None
        } else {
            Some((catalog.text(MsgKey::RecStart), PanelAction::StartRecording))
        }
    }

    /// Bind the tray menu HUD visibility label and hidden state to the same snapshot.
    pub fn hud_visibility_entry(&self) -> (bool, &'static str) {
        let catalog = I18nCatalog::new(self.settings.locale);
        if self.settings.hud_style == HudStyle::TrayOnly {
            (true, catalog.text(MsgKey::PanelShowHud))
        } else {
            (false, catalog.text(MsgKey::PanelTrayOnly))
        }
    }
}

pub fn render(
    panel: &QuickPanel,
    locale: Locale,
    anchor: Rect,
    workspace: Rect,
    scale: f32,
    fonts: &mut FontSystem,
) -> Result<PanelView, OverlayError> {
    let mut model = panel.clone();
    model.settings.locale = locale;
    Popover::default().render(
        &model,
        model.settings.hud_style,
        anchor,
        workspace,
        scale,
        fonts,
    )
}

#[derive(Clone, Copy)]
enum Type {
    Body,
    Value,
    Hint,
    Route,
}

struct Label {
    buffer: Buffer,
    width: f32,
    height: f32,
}

impl Label {
    fn shape(fonts: &mut FontSystem, text: &str, kind: Type, max: f32, s: f32) -> Self {
        let (size, line, weight) = match kind {
            Type::Body => (14., 20., Weight::NORMAL),
            Type::Value => (14., 20., Weight::SEMIBOLD),
            Type::Hint | Type::Route => (13., 18., Weight::MEDIUM),
        };
        let mut buffer = Buffer::new_empty(Metrics::new(size * s, line * s));
        buffer.set_size(Some((max * s).floor().max(1.)), None);
        buffer.set_wrap(Wrap::WordOrGlyph);
        if matches!(kind, Type::Route) {
            buffer.set_ellipsize(Ellipsize::Middle(EllipsizeHeightLimit::Lines(1)));
        }
        buffer.set_text(text, &Attrs::new().weight(weight), Shaping::Advanced, None);
        buffer.shape_until_scroll(fonts, false);
        let (width, height) = buffer.layout_runs().fold((0_f32, 0_f32), |(w, _), r| {
            (w.max(r.line_w), r.line_top + r.line_height)
        });
        Self {
            buffer,
            width: width.ceil() / s,
            height: height.ceil() / s,
        }
    }
}

#[derive(Clone, Copy)]
enum Symbol {
    Status,
    Pause,
    Resume,
    Mic(bool),
    Stop,
    Check,
    Forward,
    Back,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TargetStyle {
    Row,
    Tile,
    DangerTile,
    Footer,
}

enum Content {
    Target(PanelTarget, bool, TargetStyle),
    Text(Box<Buffer>, Color),
    Icon(Symbol),
    Divider,
}

struct Item {
    // Logical edges are rounded once, using the same transform for paint and input.
    rect: [f32; 4],
    content: Content,
}

struct Sheet<'a> {
    fonts: &'a mut FontSystem,
    locale: I18nCatalog,
    s: f32,
    width: f32,
    right: f32,
    y: f32,
    items: Vec<Item>,
}

fn pacing_label(pacing: ActionPacing) -> MsgKey {
    match pacing {
        ActionPacing::Calm => MsgKey::PacingCalm,
        ActionPacing::Standard => MsgKey::PacingStandard,
        ActionPacing::Fast => MsgKey::PacingFast,
    }
}

fn strip(panel: &QuickPanel) -> [(MsgKey, Symbol, PanelAction); 3] {
    [
        if panel.state() == SessionState::Paused {
            (MsgKey::BtnResume, Symbol::Resume, PanelAction::Resume)
        } else {
            (MsgKey::BtnPause, Symbol::Pause, PanelAction::Pause)
        },
        (
            if panel.settings.muted {
                MsgKey::PanelMicOff
            } else {
                MsgKey::PanelMicOn
            },
            Symbol::Mic(panel.settings.muted),
            PanelAction::ToggleMute,
        ),
        (MsgKey::BtnStop, Symbol::Stop, PanelAction::Stop),
    ]
}

impl Sheet<'_> {
    fn label(&mut self, value: &str, kind: Type, width: f32) -> Label {
        Label::shape(self.fonts, value, kind, width, self.s)
    }

    fn add(&mut self, rect: [f32; 4], content: Content) {
        self.items.push(Item { rect, content });
    }

    fn text(&mut self, label: Label, left: f32, top: f32, ink: Color) {
        self.add(
            [left, top, label.width + 2., label.height],
            Content::Text(Box::new(label.buffer), ink),
        );
    }

    fn icon(&mut self, icon: Symbol, left: f32, center: f32) {
        self.add([left, center - 8., 16., 16.], Content::Icon(icon));
    }

    fn header(&mut self, panel: &QuickPanel) {
        let right = self.width - 16.;
        let status = self.label(panel.status_label(), Type::Value, right - 38.);
        let height = status.height;
        let center = 14. + height / 2.;
        self.icon(Symbol::Status, 16., center);
        self.text(status, 38., 14., INK);
        self.y = 18. + height;
        let show_route = panel.shell_models.is_empty();
        let mut room = right - 38.;
        let mut row_height = 0_f32;
        if let Some(key) = panel.watch.ui_state() {
            // Share the existing route baseline, keeping both runs single-line.
            let state = self.locale.text(key);
            let full = format!("{} · {state}", self.locale.text(MsgKey::WatchRow));
            let max = room * 0.7;
            let mut watch = self.label(&full, Type::Hint, room);
            if watch.width > max || watch.height > 20. {
                watch = self.label(state, Type::Route, max);
            }
            room -= watch.width + 12.;
            row_height = row_height.max(watch.height);
            self.text(watch, 38. + room + 12., self.y, SECONDARY);
        }
        if panel.review.is_none() {
            let label = self.label(
                self.locale.text(MsgKey::ReviewStatusUnknown),
                Type::Route,
                room * 0.55,
            );
            room -= label.width + 8.;
            row_height = row_height.max(label.height);
            self.text(label, 38. + room + 8., self.y, SECONDARY);
        }
        if show_route {
            let route = self.label(panel.route(), Type::Route, room);
            row_height = row_height.max(route.height);
            self.text(route, 38., self.y, SECONDARY);
        }
        self.y = if row_height > 0. {
            self.y + row_height + 8.
        } else {
            14. + height + 12.
        };
    }

    fn immediate(&mut self, panel: &QuickPanel, labels: [Label; 3]) {
        let room = self.width - 48.;
        let required = labels.each_ref().map(|l| l.width + 32.);
        let spare = room - required.iter().sum::<f32>();
        let even = required.iter().all(|w| *w <= room / 3.);
        let mut height = 40_f32;
        let mut left = 16.;
        for (mut label, (key, icon, action)) in labels.into_iter().zip(strip(panel)) {
            let stop = action == PanelAction::Stop;
            let width = if even {
                room / 3.
            } else if spare >= 0. {
                label.width + 32. + spare / 3.
            } else if stop {
                left = 16.;
                self.y += height + 4.;
                height = 40.;
                self.width - 32.
            } else {
                (self.width - 40.) / 2.
            };
            if action == PanelAction::Resume
                && panel.review.is_some_and(|r| r.local_resume_required)
            {
                let hint = format!(
                    "{} → {}",
                    self.locale.text(MsgKey::HudPill),
                    self.locale.text(MsgKey::BtnResume)
                );
                let hint = self.label(&hint, Type::Hint, width - 12.);
                height = height.max(hint.height + 12.);
                let x = left + (width - hint.width) / 2.;
                let top = self.y + (height - hint.height) / 2.;
                self.text(hint, x, top, SECONDARY);
                left += width + 8.;
                continue;
            }
            if label.width + 24. > width {
                label = self.label(self.locale.text(key), Type::Value, width - 24.);
            }
            height = height.max(label.height + 12.);
            self.add(
                [left, self.y, width, height],
                Content::Target(
                    PanelTarget::Action(action),
                    false,
                    if stop {
                        TargetStyle::DangerTile
                    } else {
                        TargetStyle::Tile
                    },
                ),
            );
            let x = left + (width - label.width - 20.) / 2.;
            self.icon(icon, x, self.y + height / 2.);
            let top = self.y + (height - label.height) / 2.;
            self.text(label, x + 20., top, if stop { PURE_WHITE } else { INK });
            left += width + 8.;
        }
        self.y += height;
    }

    fn divider(&mut self) {
        // Reuse 12 LU of padding per group for the 36 LU recording row.
        // Keep every hit at full height and the nominal sheet at 336 × 424.
        self.add([24., self.y + 2., self.right - 32., 1.], Content::Divider);
        self.y += 4.;
    }

    fn row(
        &mut self,
        title: &str,
        value: Option<&str>,
        target: Option<PanelTarget>,
        selected: bool,
        detail: Option<&str>,
    ) {
        let back = target == Some(PanelTarget::Back);
        let disclosure = matches!(
            target,
            Some(
                PanelTarget::Mode
                    | PanelTarget::Pacing
                    | PanelTarget::Language
                    | PanelTarget::Skin
                    | PanelTarget::Destination
                    | PanelTarget::ShellModel
                    | PanelTarget::Assistant
            )
        );
        let x = if back { 44. } else { 24. };
        let right = self.right - if selected || disclosure { 24. } else { 8. };
        let room = right - x;
        let title_label = self.label(title, Type::Body, room);
        let value = value.map(|s| self.label(s, Type::Value, room));
        let stack = value.as_ref().is_some_and(|v| {
            title_label.height > 21.
                || v.height > 21.
                || measure_width(self.fonts, title, 14. * self.s).ceil() / self.s + 12. + v.width
                    > room
        });
        let mut height = title_label.height;
        if let Some(v) = &value {
            height = if stack {
                height + v.height
            } else {
                height.max(v.height)
            };
        }
        let detail = detail.map(|s| self.label(s, Type::Hint, room));
        let h = (height + detail.as_ref().map_or(0., |d| d.height + 2.) + 12.).max(36.);
        let center = self.y + h / 2.;
        let top = if detail.is_none() {
            center - height / 2.
        } else {
            self.y + 6.
        };
        let ink = if target.is_some() { INK } else { SECONDARY };
        if let Some(target) = target {
            self.add(
                [16., self.y, self.right - 16., h],
                Content::Target(target, selected, TargetStyle::Row),
            );
        }
        if selected || disclosure {
            self.icon(
                if selected {
                    Symbol::Check
                } else {
                    Symbol::Forward
                },
                self.right - 20.,
                center,
            );
        }
        if back {
            self.icon(Symbol::Back, 22., center);
        }
        if let Some(value) = value {
            let left = right - value.width;
            let y = if stack { top + title_label.height } else { top };
            self.text(value, left, y, ink);
        }
        self.text(title_label, x, top, ink);
        if let Some(detail) = detail {
            self.text(detail, x, top + height + 2., SECONDARY);
        }
        self.y += h;
    }

    fn footer(&mut self) {
        let quit = self.label(
            self.locale.text(MsgKey::PanelQuit),
            Type::Value,
            self.right * 0.4,
        );
        let quit_left = self.right - quit.width - 16.;
        let console = self.label(
            self.locale.text(MsgKey::PanelOpenConsole),
            Type::Value,
            quit_left - 44.,
        );
        let h = (console.height.max(quit.height) + 12.).max(40.);
        for (label, x, action) in [
            (console, 16., PanelAction::OpenConsole),
            (quit, quit_left, PanelAction::Quit),
        ] {
            self.add(
                [x, self.y, label.width + 16., h],
                Content::Target(PanelTarget::Action(action), false, TargetStyle::Footer),
            );
            let top = self.y + (h - label.height) / 2.;
            self.text(label, x + 8., top, INK);
        }
        self.y += h;
    }

    fn main(&mut self, model: &QuickPanel, style: HudStyle, last_visible: HudStyle) {
        use PanelTarget::*;
        let l = self.locale;
        let settings = &model.settings;
        self.divider();
        self.row(
            l.text(MsgKey::PanelMode),
            Some(l.text(settings.mode.label())),
            Some(Mode),
            false,
            None,
        );
        self.row(
            l.text(MsgKey::PanelPacing),
            Some(l.text(pacing_label(settings.pacing))),
            Some(Pacing),
            false,
            None,
        );
        let replay = model.replay_action().map(Action);
        let reason = if model.replay_busy() {
            MsgKey::PanelReplayBusy
        } else {
            MsgKey::PanelNoTrace
        };
        let reason = replay.is_none().then(|| l.text(reason));
        self.row(l.text(MsgKey::BtnReplay), reason, replay, false, None);
        self.row(
            l.text(MsgKey::RecRow),
            Some(&model.recording.ui_status(|key| l.text(key))),
            model.recording_action().map(|(_, action)| Action(action)),
            false,
            model.recording.ui_notice().map(|key| l.text(key)),
        );
        self.divider();
        self.row(
            l.text(MsgKey::PanelLanguage),
            Some(l.locale.native_name()),
            Some(Language),
            false,
            None,
        );
        let builtin = SkinId::default();
        if style == HudStyle::Companion
            && (settings.skin != builtin || model.available_skins.iter().any(|id| id != &builtin))
        {
            let name = if settings.skin == builtin {
                l.text(MsgKey::PanelSkinDefault)
            } else {
                settings.skin.as_str()
            };
            self.row(
                l.text(MsgKey::PanelSkin),
                Some(name),
                Some(Skin),
                false,
                None,
            );
        }
        let (key, style) = if settings.hud_style == HudStyle::TrayOnly {
            (MsgKey::PanelShowHud, last_visible)
        } else {
            (MsgKey::PanelTrayOnly, HudStyle::TrayOnly)
        };
        self.row(
            l.text(key),
            (style == HudStyle::TrayOnly).then(|| l.text(MsgKey::TuiOff)),
            Some(Action(PanelAction::SetHudStyle(style))),
            false,
            None,
        );
        self.row(
            l.text(MsgKey::PanelResetSession),
            None,
            Some(Action(PanelAction::ResetSession)),
            false,
            None,
        );
        self.divider();
        self.footer();
    }

    fn choices(&mut self, model: &QuickPanel, picker: &PanelTarget, notice: Option<MsgKey>) {
        use PanelAction::*;
        use PanelTarget::*;
        let l = self.locale;
        let settings = &model.settings;
        match picker {
            Mode => {
                for (mode, desc) in [
                    (ExecutionMode::Guide, MsgKey::ModeGuideDesc),
                    (ExecutionMode::DryRun, MsgKey::ModeDryRunDesc),
                    (ExecutionMode::StepConfirm, MsgKey::ModeStepDesc),
                    (ExecutionMode::Standard, MsgKey::ModeStdDesc),
                ] {
                    self.row(
                        l.text(mode.label()),
                        None,
                        Some(Action(SetMode(mode))),
                        mode == settings.mode,
                        Some(l.text(desc)),
                    );
                }
            }
            Pacing => {
                for pacing in [
                    ActionPacing::Calm,
                    ActionPacing::Standard,
                    ActionPacing::Fast,
                ] {
                    self.row(
                        l.text(pacing_label(pacing)),
                        None,
                        Some(Action(SetPacing(pacing))),
                        pacing == settings.pacing,
                        None,
                    );
                }
            }
            Language => {
                for locale in Locale::ALL {
                    self.row(
                        locale.native_name(),
                        None,
                        Some(Action(SetLocale(locale))),
                        l.locale == locale,
                        None,
                    );
                }
            }
            Skin => {
                let builtin = SkinId::default();
                if let Some(key) = notice {
                    self.row(l.text(key), None, None, false, None);
                }
                self.row(
                    l.text(MsgKey::PanelSkinDefault),
                    None,
                    Some(Action(SelectSkin(builtin.clone()))),
                    settings.skin == builtin,
                    None,
                );
                for skin in model.available_skins.iter().filter(|s| **s != builtin) {
                    self.row(
                        skin.as_str(),
                        None,
                        Some(Action(SelectSkin(skin.clone()))),
                        skin == &settings.skin,
                        None,
                    );
                }
            }
            ShellModel => {
                for (id, name) in &model.shell_models {
                    self.row(
                        name,
                        None,
                        model.shell_profile.as_ref().map(|profile| {
                            Action(SetShellModel {
                                profile: profile.clone(),
                                model: id.clone(),
                            })
                        }),
                        model.shell_model.as_deref() == Some(id.as_str()),
                        None,
                    );
                }
            }
            _ => unreachable!(),
        }
    }
}

fn position(
    style: HudStyle,
    anchor: Rect,
    host: Rect,
    width: u32,
    height: u32,
    min_height: u32,
    s: f32,
) -> Rect {
    let gap = (8. * s).round() as i32;
    let right = host.x + host.width as i32;
    let bottom = host.y + host.height as i32;
    let center = anchor.x + (anchor.width / 2) as i32;
    let mut x = center - (width / 2) as i32;
    let mut y;
    let mut height = height.min(host.height);
    let left_side = anchor.x - gap - width as i32;
    let right_side = anchor.x + anchor.width as i32 + gap;
    if style == HudStyle::TrayOnly {
        let inset = (12. * s).round() as i32;
        x = right - width as i32 - inset;
        y = host.y + inset;
    } else if style == HudStyle::Companion
        && (left_side >= host.x || right_side + width as i32 <= right)
    {
        x = if center < host.x + host.width as i32 / 2 {
            right_side
        } else {
            left_side
        };
        y = anchor.y + anchor.height as i32 / 2 - height as i32 / 2;
    } else {
        let under = anchor.y + anchor.height as i32 + gap;
        let above = anchor.y - gap - host.y;
        let below = bottom - under;
        let up = below < height as i32 && above > below;
        let space = above.max(below);
        if space >= min_height as i32 {
            height = height.min(space as u32);
        }
        y = if up {
            anchor.y - gap - height as i32
        } else {
            under
        };
    }
    y = y.clamp(host.y, bottom - height as i32);
    Rect {
        x: x.clamp(host.x, right - width as i32),
        y,
        width,
        height,
    }
}

impl Popover {
    /// Render a dedicated, auto-sizing frosted text reply window below the HUD pill.
    pub(in crate::overlay) fn render_reply(
        &mut self,
        text: &str,
        style: HudStyle,
        anchor: Rect,
        host: Rect,
        scale: f32,
        fonts: &mut FontSystem,
    ) -> Result<PanelView, OverlayError> {
        let s = if scale.is_finite() {
            scale.clamp(0.5, 3.)
        } else {
            1.
        };
        let px = |v: f32| (v * s).round() as u32;
        let pad_left = 18_f32;
        let pad_top = 14_f32;
        let pad_bottom = 14_f32;
        let mut pad_right = 40_f32;
        let max_card_w = (host.width as f32 / s - 24.).clamp(200., 440.);
        let min_card_w = 180_f32.min(max_card_w);
        let max_card_h = (host.height as f32 / s * 0.46).clamp(140., 420.);

        let shape_reply = |fonts: &mut FontSystem, max_w: f32| {
            let mut buffer = Buffer::new_empty(Metrics::new(14. * s, 21. * s));
            buffer.set_size(Some((max_w * s).floor().max(1.)), None);
            buffer.set_wrap(Wrap::WordOrGlyph);
            buffer.set_text(
                text,
                &Attrs::new().weight(Weight::NORMAL),
                Shaping::Advanced,
                None,
            );
            buffer.shape_until_scroll(fonts, false);
            let (width, height) = buffer.layout_runs().fold((0_f32, 0_f32), |(w, _), r| {
                (w.max(r.line_w), r.line_top + r.line_height)
            });
            Label {
                buffer,
                width: width.ceil() / s,
                height: height.ceil() / s,
            }
        };

        let mut label = shape_reply(fonts, (max_card_w - pad_left - pad_right).max(100.));
        let mut overflowing = pad_top + label.height + pad_bottom > max_card_h;
        if overflowing {
            pad_right = 44.;
            label = shape_reply(fonts, (max_card_w - pad_left - pad_right).max(100.));
            overflowing = pad_top + label.height + pad_bottom > max_card_h;
        }
        let card_w = if overflowing {
            max_card_w
        } else {
            (pad_left + label.width + pad_right).clamp(min_card_w, max_card_w)
        };
        let content_h = label.height.max(21.);
        let desired_h = (pad_top + content_h + pad_bottom).min(max_card_h);
        let width = px(card_w).min(host.width);
        let height = px(desired_h).min(host.height);
        let bounds = position(style, anchor, host, width, height, height.min(px(120.)), s);
        let pixels = Pixmap::new(width, bounds.height)
            .ok_or_else(|| OverlayError::Backend(format!("reply card pixmap {bounds:?}")))?;
        let radius_px = px(18.).min(width.min(bounds.height) / 2);
        let mut view = PanelView {
            pixels,
            bounds,
            radius_px,
            hits: Vec::new(),
            scroll: None,
        };
        face(&mut view.pixels, radius_px, s, 245);

        let top_px = px(pad_top).min(bounds.height);
        let bottom_px = bounds.height.saturating_sub(px(pad_bottom)).max(top_px);
        let visible_px = bottom_px - top_px;
        let content_px = px(content_h);
        let max_scroll = content_px.saturating_sub(visible_px);
        self.offset = self.offset.min(max_scroll);

        let cache = self.cache.get_or_insert_with(SwashCache::new);
        let text_w = width.saturating_sub(px(pad_left + pad_right)).max(1);
        if visible_px > 0
            && let Some(mut viewport) = Pixmap::new(text_w, visible_px)
        {
            let text_box = Rect {
                x: 0,
                y: -(self.offset as i32),
                width: text_w,
                height: content_px.max(visible_px),
            };
            draw_buffer(
                (fonts, cache),
                &mut viewport,
                text_box,
                INK,
                &mut label.buffer,
            );
            view.pixels.draw_pixmap(
                px(pad_left) as i32,
                top_px as i32,
                viewport.as_ref(),
                &PixmapPaint::default(),
                Transform::identity(),
                None,
            );
        }

        // Top-right subtle close button (`×`).
        let close_side = px(22.);
        let close_rect = Rect {
            x: (width as i32 - px(30.) as i32).max(0),
            y: px(8.) as i32,
            width: close_side,
            height: close_side,
        };
        let hovered_close = self.hovered.as_ref() == Some(&PanelTarget::DismissReply);
        if hovered_close && let Some(pill) = rounded(close_rect, close_side as f32 * 0.5) {
            fill(&mut view.pixels, &pill, HOVER_BG);
        }
        let cx = close_rect.x as f32 + close_rect.width as f32 * 0.5;
        let cy = close_rect.y as f32 + close_rect.height as f32 * 0.5;
        let arm = 4.2 * s;
        let close_ink = if hovered_close { INK } else { SECONDARY };
        for (dx, dy) in [(arm, arm), (arm, -arm)] {
            let mut pb = PathBuilder::new();
            pb.move_to(cx - dx, cy - dy);
            pb.line_to(cx + dx, cy + dy);
            if let Some(path) = pb.finish() {
                stroke(&mut view.pixels, &path, close_ink, (1.6 * s).max(1.1));
            }
        }
        view.hits.push((close_rect, PanelTarget::DismissReply));

        if max_scroll > 0 && visible_px > 0 {
            let track_top =
                (close_rect.y + close_rect.height as i32 + px(4.) as i32).max(top_px as i32) as u32;
            let track_h = bottom_px.saturating_sub(track_top);
            if track_h > px(24.) {
                let thumb_h = ((track_h as f32 * visible_px as f32 / content_px as f32).round()
                    as u32)
                    .max(px(24.))
                    .min(track_h.saturating_sub(1));
                let dy = ((track_h - thumb_h) as f32 * self.offset as f32 / max_scroll as f32)
                    .round() as i32;
                let track = Rect {
                    x: width as i32 - px(22.) as i32,
                    y: track_top as i32,
                    width: px(22.),
                    height: track_h,
                };
                let thumb = Rect {
                    y: track.y + dy,
                    height: thumb_h,
                    ..track
                };
                let visual = Rect {
                    x: width as i32 - px(13.) as i32,
                    width: px(4.5),
                    ..thumb
                };
                if let Some(path) = rounded(visual, 2.5 * s) {
                    fill(&mut view.pixels, &path, SCROLL_THUMB);
                }
                view.scroll = Some(Scrollbar {
                    track,
                    thumb,
                    max: max_scroll,
                    step: px(36.),
                });
            }
        }
        Ok(view)
    }

    pub(in crate::overlay) fn render(
        &mut self,
        model: &QuickPanel,
        style: HudStyle,
        anchor: Rect,
        host: Rect,
        scale: f32,
        fonts: &mut FontSystem,
    ) -> Result<PanelView, OverlayError> {
        let s = if scale.is_finite() {
            scale.clamp(0.5, 3.)
        } else {
            1.
        };
        let px = |v: f32| (v * s).round() as u32;
        let locale = I18nCatalog::new(model.settings.locale);
        let labels = strip(model)
            .map(|(key, _, _)| Label::shape(fonts, locale.text(key), Type::Value, 384., s));
        let natural = 48. + labels.iter().map(|label| label.width + 32.).sum::<f32>();
        let width = px(natural.clamp(336., 384.)).min(host.width);
        let mut sheet = Sheet {
            fonts,
            locale,
            s,
            width: width as f32 / s,
            right: width as f32 / s - 16.,
            y: 0.,
            items: Vec::new(),
        };
        if self.picker.is_some() {
            sheet.y = 12.;
            sheet.row(
                locale.text(MsgKey::TuiBack),
                None,
                Some(PanelTarget::Back),
                false,
                None,
            );
        } else {
            sheet.header(model);
            sheet.immediate(model, labels);
        }
        // Keep elevated posture warnings pinned with the fixed controls while
        // the list scrolls; normal safe Standard mode stays clean and quiet.
        if let Some(review) = model.review.filter(|r| {
            r.review_policy != crate::control::ReviewPolicy::Standard
                || r.local_resume_required
                || r.handoff_ready.is_some()
        }) {
            let [policy, scope, entry, state] = review.posture_labels().map(|key| locale.text(key));
            let posture = format!("{policy} · {scope}\n{entry}    {state}");
            let label = sheet.label(&posture, Type::Hint, sheet.width - 48.);
            let y = sheet.y + 8.;
            sheet.y = y + label.height + 2.;
            sheet.text(label, 24., y, PAUSE);
        }
        let split = sheet.items.len();
        let top = sheet.y;
        let mut bounds;
        loop {
            if let Some((picker, _, _)) = &self.picker {
                match picker {
                    PanelTarget::Destination => {
                        if let Some(view) = &self.foreground {
                            for choice in [PromptTarget::LocalBrain, PromptTarget::AgentShell] {
                                let idle = matches!(
                                    model.state(),
                                    SessionState::Ready | SessionState::Listening
                                );
                                sheet.row(
                                    locale.text(target_key(choice)),
                                    None,
                                    idle.then_some(PanelTarget::SelectTarget(choice)),
                                    choice == view.target,
                                    (choice == PromptTarget::AgentShell)
                                        .then(|| locale.text(MsgKey::ShellScopeDisclosure)),
                                );
                            }
                        }
                    }
                    PanelTarget::Assistant => {
                        if let Some(reply) = self.foreground.as_ref().and_then(|v| v.reply.as_ref())
                        {
                            sheet.row(
                                locale.text(MsgKey::ShellAssistant),
                                None,
                                None,
                                false,
                                Some(reply.text()),
                            );
                        }
                    }
                    _ => sheet.choices(model, picker, self.skin_notice),
                }
            } else {
                for (key, ink) in
                    crate::control::ReviewStatus::notices(model.review, model.handoff_stop_failed)
                        .map(|key| (key, PAUSE))
                        .chain(
                            [
                                self.pause_cause.map(|cause| (cause.message_key(), PAUSE)),
                                self.sharing_annotations
                                    .then_some((MsgKey::ShareAnnotationsActive, SECONDARY)),
                            ]
                            .into_iter()
                            .flatten(),
                        )
                {
                    let label = sheet.label(locale.text(key), Type::Hint, sheet.right - 32.);
                    let y = sheet.y + 6.;
                    sheet.y = y + label.height + 2.;
                    sheet.text(label, 24., y, ink);
                }
                if let Some(view) = &self.foreground {
                    let idle =
                        matches!(model.state(), SessionState::Ready | SessionState::Listening);
                    sheet.row(
                        locale.text(MsgKey::ShellDestination),
                        Some(locale.text(target_key(view.target))),
                        idle.then_some(PanelTarget::Destination),
                        false,
                        (view.target == PromptTarget::AgentShell
                            && view.notice != MsgKey::StatusReady)
                            .then(|| locale.text(view.notice)),
                    );
                    if let Some(reply) = &view.reply {
                        sheet.row(
                            locale.text(MsgKey::ShellAssistant),
                            None,
                            Some(PanelTarget::Assistant),
                            false,
                            Some(reply.preview()),
                        );
                    }
                }
                if !model.shell_models.is_empty()
                    && self
                        .foreground
                        .as_ref()
                        .is_none_or(|view| view.target == PromptTarget::AgentShell)
                {
                    let current = model
                        .shell_model_label()
                        .unwrap_or_else(|| locale.text(MsgKey::PanelSkinDefault));
                    sheet.row(
                        locale.text(MsgKey::CliModel),
                        Some(current),
                        Some(PanelTarget::ShellModel),
                        false,
                        None,
                    );
                }
                sheet.main(model, style, self.last_visible);
            }
            let height = px(sheet.y) + px(16.);
            // The first enabled row follows the measured header, posture and any notices.
            let min_height = sheet.items[split..]
                .iter()
                .find(|item| matches!(item.content, Content::Target(..)))
                .map_or(height, |item| px(item.rect[1] + item.rect[3]) + px(16.));
            bounds = position(style, anchor, host, width, height, min_height, s);
            if let Some((_, old_y, _)) = self.picker {
                let bottom = host.y + host.height as i32;
                let min_height = min_height.min(bounds.height);
                bounds.y = old_y.clamp(host.y, bottom - min_height as i32);
                bounds.height = bounds.height.min((bottom - bounds.y) as u32);
            }
            if bounds.height >= height || sheet.right < sheet.width - 16. {
                break;
            }
            // Make room for the thumb's 24 LU hit track only on overflow.
            sheet.right = sheet.width - 24.;
            sheet.items.truncate(split);
            sheet.y = top;
        }
        let pixels = Pixmap::new(width, bounds.height)
            .ok_or_else(|| OverlayError::Backend(format!("panel pixmap {bounds:?}")))?;
        let radius_px = px(18.).min(width.min(bounds.height) / 2);
        let mut view = PanelView {
            pixels,
            bounds,
            radius_px,
            hits: Vec::new(),
            scroll: None,
        };
        face(&mut view.pixels, radius_px, s, 245);
        let first = px(top).min(bounds.height);
        let last = bounds.height.saturating_sub(px(16.)).max(first);
        let visible = last - first;
        let content = px(sheet.y).saturating_sub(first);
        let max = content.saturating_sub(visible);
        self.offset = self.offset.min(max);
        let cache = self.cache.get_or_insert_with(SwashCache::new);
        let mut painter = Painter {
            fonts: sheet.fonts,
            cache,
            s,
            hits: &mut view.hits,
            hovered: self.hovered.as_ref(),
        };
        let (header, body) = sheet.items.split_at_mut(split);
        painter.paint(&mut view.pixels, header, 0, 0);
        if let Some(mut viewport) = Pixmap::new(width, visible) {
            painter.paint(&mut viewport, body, first, self.offset);
            view.pixels.draw_pixmap(
                0,
                first as i32,
                viewport.as_ref(),
                &PixmapPaint::default(),
                Transform::identity(),
                None,
            );
        }
        if max > 0 && visible > 0 {
            let h = ((visible as f32 * visible as f32 / content as f32).round() as u32)
                .max(px(24.))
                .min(visible.saturating_sub(1));
            let dy = ((visible - h) as f32 * self.offset as f32 / max as f32).round() as i32;
            let track = Rect {
                x: width as i32 - px(24.) as i32,
                y: first as i32,
                width: px(24.),
                height: visible,
            };
            let thumb = Rect {
                y: track.y + dy,
                height: h,
                ..track
            };
            let visual = Rect {
                x: width as i32 - px(14.) as i32,
                width: px(5.),
                ..thumb
            };
            if let Some(path) = rounded(visual, 3. * s) {
                fill(&mut view.pixels, &path, SCROLL_THUMB);
            }
            view.scroll = Some(Scrollbar {
                track,
                thumb,
                max,
                step: px(36.),
            });
        }
        Ok(view)
    }
}

struct Painter<'a> {
    fonts: &'a mut FontSystem,
    cache: &'a mut SwashCache,
    s: f32,
    hits: &'a mut Vec<(Rect, PanelTarget)>,
    hovered: Option<&'a PanelTarget>,
}

impl Painter<'_> {
    fn paint(&mut self, pixels: &mut Pixmap, items: &mut [Item], top: u32, offset: u32) {
        let s = self.s;
        let px = |v: f32| (v * s).round() as i32;
        for Item {
            rect: [x, y, w, h],
            content,
        } in items
        {
            let b = Rect {
                x: px(*x),
                y: px(*y) - (top + offset) as i32,
                width: (px(*x + *w) - px(*x)).max(0) as u32,
                height: (px(*y + *h) - px(*y)).max(0) as u32,
            };
            let bottom = (b.y + b.height as i32).min(pixels.height() as i32);
            if bottom <= b.y.max(0) {
                continue;
            }
            match content {
                Content::Target(target, selected, style) => {
                    let hit = Rect {
                        y: b.y.max(0) + top as i32,
                        height: (bottom - b.y.max(0)) as u32,
                        ..b
                    };
                    self.hits.push((hit, target.clone()));
                    let radius = match style {
                        TargetStyle::Tile | TargetStyle::DangerTile => 11. * s,
                        TargetStyle::Footer => 10. * s,
                        TargetStyle::Row => 9. * s,
                    };
                    let visual = if *style == TargetStyle::Footer {
                        let pad = (2. * s).round() as u32;
                        Rect {
                            y: b.y + pad as i32,
                            height: b.height.saturating_sub(pad),
                            ..b
                        }
                    } else {
                        b
                    };
                    if let Some(path) = rounded(visual, radius) {
                        match style {
                            TargetStyle::Tile => {
                                fill(pixels, &path, TILE_BG);
                                stroke(pixels, &path, TILE_RIM, (1. * s).max(0.9));
                            }
                            TargetStyle::DangerTile => {
                                fill_stop_pill(pixels, visual, &path, s);
                            }
                            TargetStyle::Footer => {
                                fill(pixels, &path, FOOTER_BG);
                                stroke(pixels, &path, FOOTER_RIM, (1. * s).max(0.9));
                            }
                            TargetStyle::Row => {
                                if *selected {
                                    fill(pixels, &path, SELECTED_BG);
                                    stroke(pixels, &path, SELECTED_RIM, (1. * s).max(0.9));
                                }
                            }
                        }
                        if self.hovered == Some(target) {
                            fill(
                                pixels,
                                &path,
                                if *style == TargetStyle::DangerTile {
                                    HOVER_DARK_BG
                                } else {
                                    HOVER_BG
                                },
                            );
                        }
                    }
                }
                Content::Text(buffer, ink) => {
                    draw_buffer((self.fonts, self.cache), pixels, b, *ink, buffer)
                }
                Content::Icon(icon) => icon.draw(pixels, b, s),
                Content::Divider => {
                    if let Some(path) = rounded(Rect { height: 1, ..b }, 0.) {
                        fill(pixels, &path, DIVIDER_INK);
                    }
                }
            }
        }
    }
}

impl Symbol {
    fn draw(self, dst: &mut Pixmap, b: Rect, s: f32) {
        let x = b.x as f32;
        let y = b.y as f32;
        let line = |dst: &mut Pixmap, points: &[(f32, f32)], color, width| {
            let mut path = PathBuilder::new();
            path.move_to(x + points[0].0 * s, y + points[0].1 * s);
            for &(u, v) in &points[1..] {
                path.line_to(x + u * s, y + v * s);
            }
            if let Some(path) = path.finish() {
                stroke(dst, &path, color, width * s);
            }
        };
        let cx = x + 8. * s;
        let cy = y + 8. * s;
        match self {
            Self::Status => {
                draw_app_cloud_logo(dst, cx, cy, 8.2 * s, s);
            }
            Self::Pause => {
                for x in [5., 11.] {
                    line(dst, &[(x, 3.), (x, 13.)], OBSIDIAN, 2.6);
                }
            }
            Self::Stop => {
                let inset = (3. * s).round() as i32;
                let side = (10. * s).round() as u32;
                if let Some(path) = rounded(
                    Rect {
                        x: b.x + inset,
                        y: b.y + inset,
                        width: side,
                        height: side,
                    },
                    2.2 * s,
                ) {
                    fill(dst, &path, PURE_WHITE);
                }
            }
            Self::Resume => line(
                dst,
                &[(4., 2.), (13., 8.), (4., 14.), (4., 2.)],
                VIOLET_ACCENT,
                1.8,
            ),
            Self::Forward => line(dst, &[(6., 4.), (10., 8.), (6., 12.)], SECONDARY, 1.6),
            Self::Back => line(dst, &[(10., 4.), (6., 8.), (10., 12.)], SECONDARY, 1.6),
            Self::Check => line(dst, &[(2., 8.), (6., 12.), (14., 4.)], VIOLET_ACCENT, 2.2),
            Self::Mic(muted) => {
                let mic_color = if muted { SECONDARY } else { VIOLET_ACCENT };
                line(dst, &[(8., 3.), (8., 7.)], mic_color, 3.8);
                line(
                    dst,
                    &[(3., 7.), (4., 10.), (8., 12.), (12., 10.), (13., 7.)],
                    mic_color,
                    1.6,
                );
                line(dst, &[(8., 12.), (8., 15.)], mic_color, 1.6);
                if muted {
                    line(dst, &[(2., 2.), (14., 14.)], PURE_WHITE, 3.8);
                    line(dst, &[(2., 2.), (14., 14.)], OBSIDIAN, 1.7);
                }
            }
        }
    }
}
