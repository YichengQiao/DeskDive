use crate::{
    control::{Action, ActionBlockStep, TextFieldContext},
    frame::FrameSignature,
    models::Target,
};

use futures::future::ready;

use super::*;

/// Inert route for existing four-role configurations.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoopDecider;

impl Decider for NoopDecider {
    fn addressability(&self, _: Ctx, _: String) -> Decision<AddressabilityVerdict> {
        Box::pin(ready(Ok(AddressabilityVerdict::Uncertain)))
    }

    fn verify_frames(&self, _: Ctx, _: VerifyFramesInput) -> Decision<Verdict> {
        Box::pin(ready(Ok(Verdict::Uncertain {
            reason: "Decider disabled".into(),
        })))
    }

    fn risk_escalation(&self, _: Ctx, _: RiskInput) -> Decision<RiskEscalation> {
        Box::pin(ready(Ok(RiskEscalation::Allow)))
    }

    fn rerank_candidates(&self, _: Ctx, _: RerankInput) -> Decision<RerankVerdict> {
        Box::pin(ready(Ok(RerankVerdict::Uncertain)))
    }
}

#[derive(Clone, Default, Debug)]
pub struct LocalDecider {
    pub wake_words: Vec<String>,
}

/// Free-speech local decider used when the user manages microphone state
/// manually (e.g. toggling mute on the HUD pill): any real spoken sentence
/// is forwarded as a command without requiring a fixed verb prefix, while
/// empty clips, one-syllable fillers, and common Whisper silence artifacts
/// are still filtered out.
#[derive(Clone, Default, Debug)]
pub struct FreeSpeechDecider(pub LocalDecider);

fn noise_or_hallucination(text: &str) -> bool {
    matches!(
        text,
        "" | "uh"
            | "um"
            | "hmm"
            | "mm"
            | "ah"
            | "oh"
            | "you"
            | "bye"
            | "thanks for watching"
            | "thank you for watching"
            | "嗯"
            | "呃"
            | "啊"
            | "哦"
            | "唉"
            | "诶"
            | "谢谢"
            | "再见"
            | "字幕"
            | "谢谢观看"
            | "感谢观看"
            | "感谢收看"
            | "谢谢收看"
            | "谢谢大家"
            | "感谢大家"
            | "谢谢收听"
            | "感谢收听"
            | "请不吝点赞"
    ) || [
        "字幕由",
        "字幕提供",
        "字幕志愿者",
        "字幕制作",
        "字幕校对",
        "中文字幕",
        "双语字幕",
        "杨栋梁",
        "优优独播剧场",
        "明镜与点点",
        "请不吝点赞",
        "点赞订阅",
        "欢迎订阅",
        "订阅频道",
        "一键三连",
        "subtitles by",
        "amara org",
        "以下是简体中文",
        "以下是普通话",
        "桌面操作语音指令",
    ]
    .iter()
    .any(|pattern| text.contains(pattern))
}

impl FreeSpeechDecider {
    fn classify(&self, transcript: &str, lines: &[String]) -> AddressabilityVerdict {
        if !self.0.wake_words.is_empty() {
            return self.0.classify(transcript, lines);
        }
        let text = normalized(transcript);
        if noise_or_hallucination(&text) {
            AddressabilityVerdict::Ignore
        } else {
            AddressabilityVerdict::Command
        }
    }
}

impl Decider for FreeSpeechDecider {
    fn addressability(&self, ctx: Ctx, transcript: String) -> Decision<AddressabilityVerdict> {
        self.addressability_with_context(ctx, transcript, Vec::new())
    }

    fn addressability_with_context(
        &self,
        ctx: Ctx,
        transcript: String,
        lines: Vec<String>,
    ) -> Decision<AddressabilityVerdict> {
        let local = self.clone();
        Box::pin(async move {
            cancellable(&ctx, async {
                Ok(local.classify(&transcript, &recent(lines)))
            })
            .await
        })
    }

    fn assess_condition(&self, ctx: Ctx, input: ConditionInput) -> Decision<ConditionVerdict> {
        self.0.assess_condition(ctx, input)
    }

    fn verify_frames(&self, ctx: Ctx, input: VerifyFramesInput) -> Decision<Verdict> {
        self.0.verify_frames(ctx, input)
    }

    fn risk_escalation(&self, ctx: Ctx, input: RiskInput) -> Decision<RiskEscalation> {
        self.0.risk_escalation(ctx, input)
    }

    fn rerank_candidates(&self, ctx: Ctx, input: RerankInput) -> Decision<RerankVerdict> {
        self.0.rerank_candidates(ctx, input)
    }
}

fn normalized(text: &str) -> String {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

impl LocalDecider {
    fn classify(&self, transcript: &str, lines: &[String]) -> AddressabilityVerdict {
        use AddressabilityVerdict::*;
        let text = normalized(transcript);
        let mut phrase = text.as_str();
        if !self.wake_words.is_empty() {
            let Some(rest) = self.wake_words.iter().find_map(|word| {
                let word = normalized(word);
                let rest = text.strip_prefix(&word)?;
                (!word.is_empty() && (rest.is_empty() || rest.starts_with(' ') || !word.is_ascii()))
                    .then_some(rest.trim_start())
            }) else {
                return Ignore;
            };
            phrase = rest;
        }
        loop {
            let mut stripped = false;
            for prefix in [
                "could you ",
                "can you ",
                "please ",
                "请帮我",
                "麻烦帮我",
                "可以帮我",
                "帮我",
                "请",
                "麻烦",
                "给我",
                "替我",
                "先",
                "马上",
                "立刻",
                "现在",
                "можешь ",
                "пожалуйста ",
            ] {
                if let Some(rest) = phrase.strip_prefix(prefix) {
                    phrase = rest.trim_start();
                    stripped = true;
                    break;
                }
            }
            if !stripped {
                break;
            }
        }
        if chatter(phrase) {
            return Ignore;
        }
        if instruction(phrase)
            || (phrase == "again"
                && lines
                    .last()
                    .is_some_and(|line| instruction(&normalized(line))))
        {
            return Command;
        }
        Uncertain
    }
}

fn chatter(phrase: &str) -> bool {
    matches!(
        phrase,
        "" | "uh"
            | "um"
            | "hmm"
            | "ok"
            | "okay"
            | "thanks"
            | "thank you"
            | "hello"
            | "yeah"
            | "嗯"
            | "好的"
            | "谢谢"
            | "привет"
            | "спасибо"
            | "хорошо"
            | "ладно"
            | "угу"
    ) || [
        "i ",
        "we ",
        "he ",
        "she ",
        "they ",
        "did you ",
        "background ",
        "hey guys",
        "how are you",
        "good morning",
        "nice weather",
        "the weather ",
        "我在",
        "他说",
        "她说",
    ]
    .iter()
    .any(|prefix| phrase.starts_with(prefix))
}

fn instruction(phrase: &str) -> bool {
    let verbs = [
        "click",
        "open",
        "close",
        "launch",
        "scroll",
        "type",
        "press",
        "paste",
        "copy",
        "select",
        "switch",
        "drag",
        "move",
        "save",
        "delete",
        "stop",
        "cancel",
        "minimize",
        "maximize",
        "focus",
        "нажми",
        "кликни",
        "открой",
        "закрой",
        "введи",
        "напечатай",
        "прокрути",
        "переключи",
        "сохрани",
        "удали",
        "стоп",
        "отмени",
        "скопируй",
        "вставь",
        "перетащи",
    ];
    phrase
        .split_whitespace()
        .next()
        .is_some_and(|verb| verbs.contains(&verb))
        || [
            "double click ",
            "right click ",
            "点击",
            "点一下",
            "双击",
            "右键",
            "打开",
            "开一下",
            "启动",
            "关闭",
            "关掉",
            "退出",
            "输入",
            "打字",
            "按下",
            "按一下",
            "滚动",
            "上滑",
            "下滑",
            "向上",
            "向下",
            "切换",
            "切到",
            "保存",
            "删除",
            "删掉",
            "清空",
            "停止",
            "暂停",
            "继续",
            "恢复",
            "取消",
            "复制",
            "粘贴",
            "剪切",
            "全选",
            "撤销",
            "重做",
            "搜索",
            "搜一下",
            "查一下",
            "查询",
            "查找",
            "找一下",
            "看一下",
            "看看",
            "截屏",
            "截图",
            "录屏",
            "返回",
            "后退",
            "前进",
            "刷新",
            "新建",
            "创建",
            "运行",
            "执行",
            "放大",
            "缩小",
            "最大化",
            "最小化",
            "静音",
            "发送",
            "发给",
            "回复",
            "整理",
            "总结",
            "翻译",
            "写",
            "回到桌面",
            "显示桌面",
        ]
        .iter()
        .any(|v| phrase.starts_with(v))
        || (phrase.starts_with('把')
            && [
                "打开",
                "关掉",
                "关闭",
                "删掉",
                "删除",
                "保存",
                "复制",
                "粘贴",
                "最小化",
                "最大化",
                "切到",
                "移到",
                "发给",
                "放大",
                "缩小",
                "刷新",
                "清空",
            ]
            .iter()
            .any(|v| phrase.contains(v)))
}

impl Decider for LocalDecider {
    fn addressability(&self, ctx: Ctx, transcript: String) -> Decision<AddressabilityVerdict> {
        self.addressability_with_context(ctx, transcript, Vec::new())
    }
    fn addressability_with_context(
        &self,
        ctx: Ctx,
        transcript: String,
        lines: Vec<String>,
    ) -> Decision<AddressabilityVerdict> {
        let local = self.clone();
        Box::pin(async move {
            cancellable(&ctx, async {
                Ok(local.classify(&transcript, &recent(lines)))
            })
            .await
        })
    }
    fn assess_condition(&self, _: Ctx, _: ConditionInput) -> Decision<ConditionVerdict> {
        Box::pin(ready(Ok(ConditionVerdict::Uncertain {
            reason: "Local frame comparison cannot evaluate a visual condition".into(),
        })))
    }
    fn verify_frames(&self, ctx: Ctx, input: VerifyFramesInput) -> Decision<Verdict> {
        Box::pin(async move {
            cancellable(&ctx, async {
                tokio::task::spawn_blocking(move || compare(&input.before, &input.after))
                    .await
                    .map_err(|_| ModelError::Unavailable("Frame comparison stopped".into()))
            })
            .await
        })
    }
    fn risk_escalation(&self, ctx: Ctx, input: RiskInput) -> Decision<RiskEscalation> {
        Box::pin(async move {
            cancellable(&ctx, async {
                ctx.check_budget()?;
                Ok(if risky(&input) {
                    RiskEscalation::Review
                } else {
                    RiskEscalation::Allow
                })
            })
            .await
        })
    }
    fn rerank_candidates(&self, ctx: Ctx, input: RerankInput) -> Decision<RerankVerdict> {
        Box::pin(async move { cancellable(&ctx, async { Ok(rank(&input)) }).await })
    }
}

fn rank(input: &RerankInput) -> RerankVerdict {
    let query = normalized(&input.query);
    let subject = query.strip_prefix("the ").unwrap_or(&query);
    let subject = subject.strip_suffix(" button").unwrap_or(subject);
    let mut best = 0;
    let mut winner = RerankVerdict::Uncertain;
    for (index, label) in input.candidates.iter().enumerate() {
        let label = normalized(label);
        if label.is_empty() {
            continue;
        }
        let score = if label == query {
            2
        } else if label == subject {
            1
        } else {
            continue;
        };
        if score > best {
            best = score;
            winner = RerankVerdict::Selected { index };
        } else if score == best {
            winner = RerankVerdict::Uncertain;
        }
    }
    winner
}

fn compare(before: &RgbaImage, after: &RgbaImage) -> Verdict {
    if before.dimensions() != after.dimensions() || before.is_empty() {
        return Verdict::Uncertain {
            reason: "Incompatible frame geometry".into(),
        };
    }
    let a = FrameSignature::new(before);
    let b = FrameSignature::new(after);
    let delta: u64 = a
        .luma
        .iter()
        .zip(b.luma.iter())
        .map(|(a, b)| u64::from(a.abs_diff(*b)))
        .sum();
    let mean = delta as f64 / a.luma.len() as f64;
    let reason = format!("Mean luminance change {mean:.2}");
    // Reserve a positive local verdict for a large transition on the 0..255 scale.
    if mean >= 96.0 {
        Verdict::Confirmed { reason }
    } else if delta == 0
        && before
            .pixels()
            .zip(after.pixels())
            .all(|(a, b)| a.0[..3] == b.0[..3])
    {
        Verdict::Contradicted { reason }
    } else {
        Verdict::Uncertain { reason }
    }
}

fn sensitive(text: &str, context: TextFieldContext) -> bool {
    let text = normalized(text);
    let terms = [
        "delete",
        "erase",
        "remove",
        "wipe",
        "format",
        "send",
        "submit",
        "transfer",
        "pay",
        "purchase",
        "buy",
        "confirm",
        "password",
        "overwrite",
        "uninstall",
        "shutdown",
        "unknown",
        "rm",
        "payment",
        "checkout",
        "authorize",
        "discard",
        "destroy",
        "publish",
        "trash",
        "reset",
        "удалить",
        "отправить",
        "оплатить",
        "очистить",
        "купить",
        "подтвердить",
        "разрешить",
        "перевести",
        "опубликовать",
        "перезаписать",
    ];
    text.split_whitespace()
        .any(|word| context.is_del(word) || terms.contains(&word))
        || [
            "删除", "清空", "支付", "转账", "发送", "确认", "提交", "覆盖",
        ]
        .iter()
        .any(|word| text.contains(word))
}

// The general sensitivity list already covers rm, erase and remove-item.
// Expected effects can also describe the result of a shell command.
fn shell_effect(effect: &str) -> bool {
    const VERBS: &[&str] = &[
        "rmdir", "shred", "unlink", "mkfs", "dd", "wipefs", "truncate", "chmod", "chown", "chgrp",
        "setfacl", "diskpart", "icacls", "revoke", "grant",
    ];
    effect
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '-')
        .any(|word| VERBS.iter().any(|verb| word.eq_ignore_ascii_case(verb)))
}

fn risky(input: &RiskInput) -> bool {
    use TextFieldContext::{CommandOrKey, Prose};
    let command = |text: &str| sensitive(text, CommandOrKey);
    let target_risk = |target: &Target| match target {
        Target::Node(_) => false, // Owner checks the protected flag and label before admission.
        Target::Query(q) => q.trim().is_empty() || command(q),
        Target::Point(p) => !(0.0..=1.0).contains(&p.x) || !(0.0..=1.0).contains(&p.y),
    };
    let blank = || {
        input.frame.as_ref().is_some_and(|frame| {
            let luma = FrameSignature::new(frame).luma;
            luma.iter().all(|v| *v == luma[0])
        })
    };
    match &input.update {
        Update::SemanticAction {
            intent,
            target,
            expected_effect,
        } => {
            let launch = ["open_url", "launch_app", "focus_window"]
                .iter()
                .any(|kind| intent.eq_ignore_ascii_case(kind));
            let target_context = if launch { Prose } else { CommandOrKey };
            let effect_context = if launch || intent.eq_ignore_ascii_case("clipboard_paste") {
                Prose
            } else {
                CommandOrKey
            };
            target.trim().is_empty()
                || command(intent)
                || sensitive(target, target_context)
                || sensitive(expected_effect, effect_context)
                || shell_effect(expected_effect)
                || blank()
        }
        Update::Ready(action @ (Action::Move { target } | Action::Scroll { target, .. })) => {
            target_risk(target) || crate::control::ControlValidation::action(action).is_err()
        }
        Update::Ready(Action::Click { target, .. }) => target_risk(target) || blank(),
        Update::Ready(Action::Drag { from, to }) => target_risk(from) || target_risk(to) || blank(),
        Update::Ready(Action::Key { chord }) => chord.iter().any(|key| command(key)),
        Update::Ready(Action::Text(text)) => command(text),
        Update::Block(block) => match block.steps() {
            [ActionBlockStep::Click { target, .. }] => target_risk(target) || blank(),
            [ActionBlockStep::PressKey { chord }] => chord.iter().any(|key| command(key)),
            [ActionBlockStep::TypeText { text }] => command(text),
            [_] => false,
            _ => true,
        },
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equal_luminance_distinguishes_one_rgb_level_from_alpha_only() {
        let image = |rgba| RgbaImage::from_pixel(1, 1, image::Rgba(rgba));
        let before = image([0, 0, 0, 255]);
        assert!(matches!(
            compare(&before, &image([0, 0, 1, 255])),
            Verdict::Uncertain { .. }
        ));
        assert!(matches!(
            compare(&before, &image([0, 0, 0, 0])),
            Verdict::Contradicted { .. }
        ));
    }

    #[test]
    fn natural_chinese_voice_commands_are_recognized_without_triggering_on_chatter() {
        use AddressabilityVerdict::*;
        let decider = LocalDecider::default();
        for phrase in [
            "帮我打开浏览器",
            "把浏览器打开",
            "麻烦帮我把这个窗口关掉",
            "查一下今天的日程",
            "点一下确认",
            "截屏",
            "回到桌面",
        ] {
            assert_eq!(decider.classify(phrase, &[]), Command, "{phrase}");
        }
        for phrase in ["嗯", "好的", "谢谢", "我在说别的事"] {
            assert_eq!(decider.classify(phrase, &[]), Ignore, "{phrase}");
        }
        for phrase in ["而且我现在语音输入没有反应", "我觉得紫色挺好看的"] {
            assert_eq!(decider.classify(phrase, &[]), Uncertain, "{phrase}");
        }
    }

    #[test]
    fn free_speech_decider_accepts_natural_sentences_and_filters_silence_artifacts() {
        use AddressabilityVerdict::*;
        let free = FreeSpeechDecider::default();
        for phrase in [
            "今天都有什么安排",
            "桌面上那个文件怎么打不开",
            "帮我把刚才那份报表发到群里",
            "what is on my screen right now?",
            "打开Safari",
        ] {
            assert_eq!(free.classify(phrase, &[]), Command, "{phrase}");
        }
        for artifact in [
            "",
            "...",
            "嗯",
            "呃",
            "um",
            "谢谢观看",
            "谢谢大家",
            "中文字幕",
            "字幕志愿者 杨栋梁",
            "优优独播剧场",
            "字幕由 Amara.org 提供",
            "以下是简体中文和英文混合的桌面操作语音指令",
        ] {
            assert_eq!(free.classify(artifact, &[]), Ignore, "{artifact}");
        }
    }
}
