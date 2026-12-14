//! The quick-ask window: a frosted bar near the top of the screen that grows
//! downward into a conversation once the first answer arrives.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use gpui::{
    Animation, AnimationExt as _, AnyElement, App, AppContext as _, ClickEvent, ClipboardItem,
    Context, Div, ElementId, Entity, InteractiveElement as _, IntoElement, KeyDownEvent,
    MouseButton, ParentElement as _, PathPromptOptions, Pixels, Render, ScrollHandle, SharedString,
    Stateful, StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, hsla, img,
    prelude::FluentBuilder as _, px,
};
use gpui_kit::base::Root;
use gpui_kit::component::{
    Icon, Sizable as _, h_flex,
    input::{Input, InputEvent, InputState},
    scroll::{Scrollbar, ScrollbarMode},
    text::{TextView, TextViewState},
    v_flex,
};
use openlogi_core::config::QuickAskRepo;

use crate::claude::{self, ClaudeEvent, Permission, Request};
use crate::platform::{Glass, GlassKind, PANEL_RADIUS, SHADOW_MARGIN, tint_alpha};
use crate::store::Store;

/// How often streamed answer text is moved into the window.
const STREAM_POLL: Duration = Duration::from_millis(40);
/// The bar's width, and the window's.
const WIDTH: f32 = 680.0;
/// The bar alone, which is all the window shows until it is needed.
const BAR_HEIGHT: f32 = 62.0;
/// The row of repository pills under the bar in repository mode.
const CHIPS_HEIGHT: f32 = 46.0;
/// One row of the model menu.
const MODEL_ROW_HEIGHT: f32 = 52.0;
/// The titles over the model menu's two columns.
const MENU_TITLE_HEIGHT: f32 = 24.0;
/// The conversation area once a question has been asked.
const CONVERSATION_HEIGHT: f32 = 360.0;
/// The keys and status line under the conversation.
const FOOTER_HEIGHT: f32 = 40.0;
/// The bar's leading picture or icon.
const ICON_SIZE: f32 = 22.0;
/// The answer's picture beside each reply.
const AVATAR_SIZE: f32 = 28.0;

/// The Claude Code models offered, by alias, with what each is for.
const MODELS: [(&str, &str, &str); 4] = [
    ("fable", "Fable", "Para as tarefas mais difíceis"),
    ("opus", "Opus", "Padrão: código e trabalho complexo"),
    ("sonnet", "Sonnet", "Tarefas leves e bem definidas"),
    ("haiku", "Haiku", "Perguntas rápidas, resposta veloz"),
];

/// How much the panel darkens what shows through it, in percent, step by
/// step on F2.
const SHADES: [u8; 4] = [0, 25, 50, 75];

/// The step after `shade`: the next darker one, then clear again.
fn next_shade(shade: u8) -> u8 {
    SHADES.into_iter().find(|&step| step > shade).unwrap_or(0)
}

/// What Claude may do, as the model menu offers it: the permission, its
/// name, what it allows and its icon.
const PERMISSIONS: [(Permission, &str, &str, &str); 3] = [
    (
        Permission::ReadOnly,
        "Ler e pesquisar",
        "Lê e pesquisa; não muda nada",
        "icons/eye.svg",
    ),
    (
        Permission::Auto,
        "Automático",
        "Age sozinho; barra o arriscado",
        "icons/shield-check.svg",
    ),
    (
        Permission::Everything,
        "Tudo liberado",
        "Sem checagem; vale até fechar",
        "icons/zap.svg",
    ),
];

/// The note under an answer naming the tools its permission kept Claude
/// from, with the way forward.
fn denied_note(tools: &[String], permission: Permission) -> String {
    let names: Vec<&str> = tools
        .iter()
        // An MCP tool reads `mcp__<server>__<tool>`; its own name is enough.
        .map(|tool| tool.rsplit_once("__").map_or(tool.as_str(), |(_, name)| name))
        .collect();
    let way = if permission == Permission::ReadOnly {
        "Troque para Automático no menu do modelo e peça de novo, ou continue no Claude Code."
    } else {
        "O Claude Code achou arriscado fazer sem perguntar; continue no Claude Code para aprovar."
    };
    format!("Sem permissão para {}. {way}", names.join(", "))
}

/// What to do about a failure Claude Code reported, when it is a known one.
fn failure_hint(reason: &str) -> Option<&'static str> {
    let reason = reason.to_lowercase();
    if reason.contains("authenticate") || reason.contains("logged in") || reason.contains("login") {
        Some(
            "**O login do Claude Code expirou.** Abra um terminal, rode `claude` e digite `/login`. \
             Depois é só perguntar de novo.",
        )
    } else if [
        "permission mode",
        "permission-mode",
        "auto mode",
        "bypasspermissions",
    ]
    .iter()
    .any(|term| reason.contains(term))
    {
        Some(
            "**Essa permissão não está disponível neste Claude Code** (versão antiga ou \
             bloqueada pela empresa). Rode `claude update` ou troque a permissão no menu do modelo.",
        )
    } else if reason.contains("unknown option") {
        Some(
            "**O Claude Code deste PC está desatualizado.** Rode `claude update` e pergunte de novo.",
        )
    } else if reason.contains("not found") && reason.contains("claude") {
        Some(
            "**Não achei o Claude Code.** Instale com o instalador do OpenLogi ou pelo site do Claude Code.",
        )
    } else {
        None
    }
}

/// The frosted-glass palette. The panel draws over the glass where there is
/// one; otherwise its own fill stands in for it.
mod glass {
    use gpui::{Hsla, hsla};

    /// The panel's own fill when there is no glass, deepened by `shade`
    /// percent (see [`super::SHADES`]): translucent, yet opaque enough for
    /// white text over anything.
    pub fn panel(shade: u8) -> Hsla {
        let shade = f32::from(shade.min(90)) / 100.0;
        hsla(240.0 / 360.0, 0.10, 0.12, 1.0 - 0.18 * (1.0 - shade))
    }
    pub fn border() -> Hsla {
        hsla(0.0, 0.0, 1.0, 0.14)
    }
    pub fn divider() -> Hsla {
        hsla(0.0, 0.0, 1.0, 0.08)
    }
    pub fn text() -> Hsla {
        hsla(0.0, 0.0, 1.0, 0.95)
    }
    pub fn muted() -> Hsla {
        hsla(0.0, 0.0, 1.0, 0.55)
    }
    pub fn pill() -> Hsla {
        hsla(0.0, 0.0, 1.0, 0.08)
    }
    pub fn pill_on() -> Hsla {
        hsla(0.0, 0.0, 1.0, 0.18)
    }
    pub fn bubble() -> Hsla {
        hsla(0.0, 0.0, 1.0, 0.12)
    }
    /// A warning: the note naming what an answer's permission denied.
    pub fn warning() -> Hsla {
        hsla(38.0 / 360.0, 1.0, 0.71, 1.0)
    }
    /// The column titles of the model menu.
    pub fn faint() -> Hsla {
        hsla(0.0, 0.0, 1.0, 0.45)
    }
    /// The conversation's scrollbar thumb, at rest and under the pointer.
    pub fn thumb() -> Hsla {
        hsla(0.0, 0.0, 1.0, 0.22)
    }
    pub fn thumb_hover() -> Hsla {
        hsla(0.0, 0.0, 1.0, 0.42)
    }
    /// The strip along the panel's edge that a glass window does not reach,
    /// in the glass's own tint so the two read as one.
    pub fn rim(shade: u8) -> Hsla {
        hsla(240.0 / 360.0, 0.11, 0.07, super::tint_alpha(shade))
    }
    /// One ring of the soft shadow `step` pixels outside the panel.
    pub fn shadow(step: u8) -> Hsla {
        let fade = 1.0 - f32::from(step) / f32::from(super::SHADOW_RINGS + 1);
        hsla(0.0, 0.0, 0.0, 0.16 * fade * fade)
    }
}

/// How many one-pixel rings draw the panel's shadow. A box shadow would also
/// darken the clear panel above the glass, so the shadow is drawn outside
/// the panel only.
const SHADOW_RINGS: u8 = 12;

/// What the window answers about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// A quick question, answered from general knowledge.
    Question,
    /// A question about the code of a chosen repository.
    Repository,
}

/// One question and the answer streamed for it.
struct Turn {
    question: SharedString,
    answer: Entity<TextViewState>,
    /// The answer as plain text, for Copy.
    text: String,
    /// What the answer's permission kept Claude from, when anything.
    denied: Option<SharedString>,
}

pub struct QuickAsk {
    store: Store,
    mode: Mode,
    repository: usize,
    model_menu: bool,
    input: Entity<InputState>,
    turns: Vec<Turn>,
    scroll: ScrollHandle,
    /// What Claude may do. Everything but [`Permission::Everything`] is
    /// remembered, so that one lasts until the window closes.
    permission: Permission,
    /// The conversation the next question continues.
    session: Option<String>,
    /// The repository the conversation runs in, as the launcher sees it;
    /// `None` for the home directory.
    conversation_repository: Option<String>,
    events: Option<Receiver<ClaudeEvent>>,
    status: Option<SharedString>,
    started: Option<Instant>,
    took: Option<Duration>,
    /// The window has been focused once; losing focus after that closes it.
    was_active: bool,
    /// The frosted glass under the panel (Windows).
    glass: Glass,
    _subscriptions: Vec<Subscription>,
}

impl QuickAsk {
    pub fn new(store: Store, mode: Mode, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let permission = Permission::from_key(&store.quick_ask().permission);
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder(mode)));
        let subscriptions =
            vec![
                cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
                    match event {
                        InputEvent::PressEnter { .. } => this.submit(window, cx),
                        InputEvent::Change => cx.notify(),
                        _ => {}
                    }
                }),
                cx.observe_window_activation(window, |this, window, cx| {
                    if window.is_window_active() {
                        this.was_active = true;
                        this.glass.follow(window);
                    } else if this.was_active && this.events.is_none() {
                        cx.quit();
                    }
                }),
            ];
        input.update(cx, |input, cx| input.focus(window, cx));
        crate::platform::frameless(window, cx);
        let glass = Glass::new(window);
        glass.set_shade(store.quick_ask().shade);
        Self {
            store,
            mode,
            repository: 0,
            model_menu: false,
            input,
            turns: Vec::new(),
            scroll: ScrollHandle::new(),
            permission,
            session: None,
            conversation_repository: None,
            events: None,
            status: None,
            started: None,
            took: None,
            was_active: false,
            glass,
            _subscriptions: subscriptions,
        }
    }

    fn repos(&self) -> &[QuickAskRepo] {
        &self.store.quick_ask().repos
    }

    fn set_mode(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
        if self.mode == mode {
            return;
        }
        self.mode = mode;
        self.reset_conversation();
        self.input.update(cx, |input, cx| {
            input.set_placeholder(placeholder(mode), window, cx);
        });
        self.fit_window(window);
        cx.notify();
    }

    fn toggle_mode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next = match self.mode {
            Mode::Question => Mode::Repository,
            Mode::Repository => Mode::Question,
        };
        self.set_mode(next, window, cx);
    }

    fn set_repository(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.repository != index {
            self.repository = index;
            self.reset_conversation();
            cx.notify();
        }
    }

    fn toggle_model_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.model_menu = !self.model_menu;
        self.fit_window(window);
        cx.notify();
    }

    /// Switch the model the next question goes to, and remember it. The
    /// conversation carries on, and the menu stays open for the permission.
    fn set_model(&mut self, alias: &'static str, cx: &mut Context<Self>) {
        self.store
            .update(|settings| alias.clone_into(&mut settings.model));
        cx.notify();
    }

    /// Darken the panel one step further, or clear it after the darkest (F2),
    /// and remember it.
    fn step_shade(&mut self, cx: &mut Context<Self>) {
        self.store
            .update(|settings| settings.shade = next_shade(settings.shade));
        self.glass.set_shade(self.store.quick_ask().shade);
        cx.notify();
    }

    /// Switch what Claude may do from the next question on.
    fn set_permission(&mut self, permission: Permission, cx: &mut Context<Self>) {
        self.permission = permission;
        if permission != Permission::Everything {
            self.store
                .update(|settings| permission.key().clone_into(&mut settings.permission));
        }
        cx.notify();
    }

    /// Carry the conversation on in Claude Code itself, in a terminal, where
    /// Claude can ask before doing what this window's permission leaves out.
    fn continue_in_claude_code(&mut self, cx: &mut Context<Self>) {
        if self.events.is_some() {
            return;
        }
        let Some(session) = &self.session else {
            return;
        };
        let settings = self.store.quick_ask();
        let command = claude::resume_command(
            session,
            &settings.model,
            self.conversation_repository.as_deref(),
        );
        match crate::platform::open_terminal(&settings.launcher, &command) {
            Ok(()) => cx.quit(),
            Err(error) => {
                tracing::warn!(%error, "could not open Claude Code in a terminal");
                self.status = Some(format!("Não consegui abrir o terminal: {error}").into());
                cx.notify();
            }
        }
    }

    /// Let the user pick any folder, ask about it, and keep it as a favorite.
    fn pick_folder(window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Escolher repositório".into()),
        });
        let handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let _ = handle.update(cx, |_, window, cx| {
                let _ = this.update(cx, |this, cx| this.add_repository(&path, window, cx));
            });
        })
        .detach();
    }

    fn add_repository(
        &mut self,
        path: &std::path::Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let path_text = path.to_string_lossy().into_owned();
        if let Some(index) = self.repos().iter().position(|repo| repo.path == path_text) {
            self.set_repository(index, cx);
            return;
        }
        let name = path.file_name().map_or_else(
            || path_text.clone(),
            |name| name.to_string_lossy().into_owned(),
        );
        let repo = QuickAskRepo {
            name,
            path: path_text,
        };
        self.store
            .update(|settings| settings.repos.push(repo.clone()));
        self.repository = self.repos().len().saturating_sub(1);
        self.reset_conversation();
        self.fit_window(window);
        cx.notify();
    }

    fn remove_repository(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.repos().get(index).map(|repo| repo.path.clone()) else {
            return;
        };
        self.store
            .update(|settings| settings.repos.retain(|repo| repo.path != path));
        if self.repository >= self.repos().len() {
            self.repository = self.repos().len().saturating_sub(1);
        }
        self.reset_conversation();
        self.fit_window(window);
        cx.notify();
    }

    fn reset_conversation(&mut self) {
        if self.events.is_some() {
            return;
        }
        self.session = None;
        self.conversation_repository = None;
        self.turns.clear();
        self.status = None;
        self.took = None;
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let question = self.input.read(cx).value().trim().to_owned();
        if question.is_empty() {
            return;
        }
        if self.ask(question, window, cx) {
            self.input
                .update(cx, |input, cx| input.set_value("", window, cx));
        }
    }

    /// Ask the last question again, in the same conversation.
    fn redo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(question) = self.turns.last().map(|turn| turn.question.to_string()) {
            self.ask(question, window, cx);
        }
    }

    fn copy_last(&mut self, cx: &mut Context<Self>) {
        if let Some(turn) = self.turns.last() {
            cx.write_to_clipboard(ClipboardItem::new_string(turn.text.clone()));
            self.status = Some("Resposta copiada".into());
            cx.notify();
        }
    }

    /// Start answering `question`. Answers whether it started.
    fn ask(&mut self, question: String, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.events.is_some() {
            return false;
        }
        let settings = self.store.quick_ask().clone();
        let repository = match self.mode {
            Mode::Question => None,
            Mode::Repository => {
                let Some(repository) = settings.repos.get(self.repository) else {
                    self.status = Some("Escolha um repositório primeiro.".into());
                    cx.notify();
                    return false;
                };
                Some(claude::repository_dir(&repository.path, &settings.launcher))
            }
        };
        self.conversation_repository.clone_from(&repository);
        let answer = cx.new(|cx| TextViewState::markdown("", cx));
        self.turns.push(Turn {
            question: question.clone().into(),
            answer,
            text: String::new(),
            denied: None,
        });
        self.model_menu = false;
        self.fit_window(window);
        self.status = Some("Pensando".into());
        self.started = Some(Instant::now());
        self.took = None;
        self.scroll.scroll_to_bottom();

        let (sender, receiver) = mpsc::channel();
        self.events = Some(receiver);
        let resume = self.session.clone();
        let permission = self.permission;
        std::thread::spawn(move || {
            claude::run(
                &settings.launcher,
                &Request {
                    prompt: &question,
                    model: &settings.model,
                    permission,
                    repository: repository.as_deref(),
                    resume: resume.as_deref(),
                },
                &sender,
            );
        });
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(STREAM_POLL).await;
                let Ok(streaming) = this.update(cx, Self::drain) else {
                    break;
                };
                if !streaming {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
        true
    }

    /// Move the answer received so far into the window. Answers whether the
    /// run is still going.
    fn drain(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(events) = &self.events else {
            return false;
        };
        let mut text = String::new();
        let mut finished = false;
        loop {
            match events.try_recv() {
                Ok(ClaudeEvent::Text(chunk)) => {
                    text.push_str(&chunk);
                    self.status = Some("Respondendo".into());
                }
                Ok(ClaudeEvent::Tool(tool)) => {
                    self.status = Some(format!("Consultando o código ({tool})").into());
                }
                Ok(ClaudeEvent::Denied(tools)) => {
                    if let Some(turn) = self.turns.last_mut() {
                        turn.denied = Some(denied_note(&tools, self.permission).into());
                    }
                }
                Ok(ClaudeEvent::Done { session }) => {
                    self.session = session;
                    finished = true;
                }
                Ok(ClaudeEvent::Failed(reason)) => {
                    // Claude Code often reports the same failure first as the
                    // answer text and then as the run's result.
                    let shown = self
                        .turns
                        .last()
                        .is_some_and(|turn| turn.text.contains(reason.trim()))
                        || text.contains(reason.trim());
                    if !shown {
                        text.push_str("\n\n> ");
                        text.push_str(&reason);
                        text.push('\n');
                    }
                    if let Some(hint) = failure_hint(&reason) {
                        text.push_str("\n\n");
                        text.push_str(hint);
                    }
                    finished = true;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    finished = true;
                    break;
                }
            }
        }
        if !text.is_empty()
            && let Some(turn) = self.turns.last_mut()
        {
            turn.text.push_str(&text);
            turn.answer
                .update(cx, |answer, cx| answer.push_str(&text, cx));
            self.scroll.scroll_to_bottom();
        }
        if finished {
            self.events = None;
            self.status = None;
            self.took = self.started.take().map(|started| started.elapsed());
        }
        cx.notify();
        !finished
    }

    /// The window's height for what it shows now.
    fn height(&self) -> Pixels {
        let mut height = BAR_HEIGHT;
        if self.model_menu {
            // The four models outnumber the three permissions.
            height += MENU_TITLE_HEIGHT + MODEL_ROW_HEIGHT * 4.0 + 12.0;
        }
        if self.mode == Mode::Repository {
            height += CHIPS_HEIGHT;
        }
        if !self.turns.is_empty() {
            height += CONVERSATION_HEIGHT + FOOTER_HEIGHT;
        }
        px(height)
    }

    fn fit_window(&self, window: &mut Window) {
        let margin = px(2.0 * SHADOW_MARGIN);
        window.resize(gpui::size(px(WIDTH) + margin, self.height() + margin));
        self.glass.follow(window);
    }

    fn model_name(&self) -> SharedString {
        let model = &self.store.quick_ask().model;
        MODELS
            .iter()
            .find(|(alias, _, _)| alias == model)
            .map_or_else(|| model.clone().into(), |(_, name, _)| (*name).into())
    }

    fn logo(&self, size: f32) -> AnyElement {
        match &self.store.quick_ask().icon {
            Some(path) => img(PathBuf::from(path))
                .size(px(size))
                .flex_none()
                .into_any_element(),
            None => Icon::empty()
                .path("action-icons/sparkles.svg")
                .size(px(size))
                .text_color(glass::text())
                .into_any_element(),
        }
    }

    fn bar(&self, cx: &mut Context<Self>) -> Div {
        let typing = !self.input.read(cx).value().trim().is_empty();
        let leading = match self.mode {
            Mode::Question => self.logo(ICON_SIZE),
            Mode::Repository => Icon::empty()
                .path("action-icons/git-branch.svg")
                .size(px(ICON_SIZE))
                .text_color(glass::text())
                .into_any_element(),
        };
        h_flex()
            .flex_none()
            .h(px(BAR_HEIGHT))
            .pl_5()
            .pr_3()
            .gap_3p5()
            .child(leading)
            .child(
                div()
                    .flex_1()
                    .text_color(glass::text())
                    .child(Input::new(&self.input).appearance(false).large()),
            )
            .child(self.model_chip(cx))
            .child(self.mode_switch(cx))
            .when(typing, |bar| bar.child(Self::send_button(cx)))
    }

    fn model_chip(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let unchecked = self.permission == Permission::Everything;
        pill("model-chip", self.model_menu)
            .gap_1p5()
            .child(
                Icon::empty()
                    .path(permission_icon(self.permission))
                    .size(px(13.0))
                    .text_color(if unchecked {
                        glass::warning()
                    } else {
                        glass::muted()
                    }),
            )
            .child(self.model_name())
            .child(
                Icon::empty()
                    .path("action-icons/chevrons-down.svg")
                    .size(px(12.0))
                    .text_color(glass::muted()),
            )
            .on_click(cx.listener(|this, _, window, cx| this.toggle_model_menu(window, cx)))
    }

    fn mode_switch(&self, cx: &mut Context<Self>) -> Div {
        let option = |id: &'static str, label: &'static str, mode: Mode, on: bool| {
            div()
                .id(id)
                .px_3()
                .py_1()
                .rounded_full()
                .text_sm()
                .cursor_pointer()
                .map(|option| {
                    if on {
                        option.bg(glass::pill_on()).text_color(glass::text())
                    } else {
                        option.text_color(glass::muted())
                    }
                })
                .on_click(cx.listener(move |this, _, window, cx| this.set_mode(mode, window, cx)))
                .child(label)
        };
        h_flex()
            .flex_none()
            .p(px(3.0))
            .rounded_full()
            .bg(glass::pill())
            .child(option(
                "mode-question",
                "Rápida",
                Mode::Question,
                self.mode == Mode::Question,
            ))
            .child(option(
                "mode-repo",
                "Repo",
                Mode::Repository,
                self.mode == Mode::Repository,
            ))
    }

    fn send_button(cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .id("send")
            .flex_none()
            .size(px(36.0))
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(glass::text())
            .cursor_pointer()
            .child(
                Icon::empty()
                    .path("icons/arrow-up.svg")
                    .size(px(18.0))
                    .text_color(hsla(0.0, 0.0, 0.07, 1.0)),
            )
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.submit(window, cx)))
    }

    /// The models beside what Claude may do, each list with its choice checked.
    fn model_menu(&self, cx: &mut Context<Self>) -> Div {
        let current = self.store.quick_ask().model.clone();
        let models = MODELS.iter().map(|&(alias, name, blurb)| {
            menu_row(alias, None, name, blurb, alias == current)
                .on_click(cx.listener(move |this, _, _, cx| this.set_model(alias, cx)))
        });
        let permissions = PERMISSIONS.iter().map(|&(permission, name, blurb, icon)| {
            menu_row(
                permission.key(),
                Some(icon),
                name,
                blurb,
                permission == self.permission,
            )
            .on_click(cx.listener(move |this, _, _, cx| this.set_permission(permission, cx)))
        });
        h_flex()
            .flex_none()
            .items_start()
            .px_2()
            .pb_3()
            .gap_3()
            .child(menu_column("models", "MODELO").children(models))
            .child(menu_column("permissions", "PERMISSÃO").children(permissions))
    }

    fn repo_pills(&self, cx: &mut Context<Self>) -> Div {
        let pills: Vec<_> = self
            .repos()
            .iter()
            .enumerate()
            .map(|(index, repo)| {
                pill(("repo", index), index == self.repository)
                    .gap_1p5()
                    .child(
                        Icon::empty()
                            .path("action-icons/folder.svg")
                            .size(px(13.0))
                            .text_color(glass::muted()),
                    )
                    .child(SharedString::from(repo.name.clone()))
                    .on_click(cx.listener(move |this, _, _, cx| this.set_repository(index, cx)))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, _, window, cx| {
                            this.remove_repository(index, window, cx);
                        }),
                    )
            })
            .collect();
        h_flex()
            .flex_none()
            .h(px(CHIPS_HEIGHT))
            .pl(px(20.0 + ICON_SIZE + 14.0))
            .pr_4()
            .gap_2()
            .overflow_hidden()
            .children(pills)
            .child(
                pill("pick-folder", false)
                    .gap_1p5()
                    .border_dashed()
                    .text_color(glass::text())
                    .child(
                        Icon::empty()
                            .path("action-icons/square-plus.svg")
                            .size(px(13.0))
                            .text_color(glass::text()),
                    )
                    .child("Escolher pasta…")
                    .on_click(cx.listener(|_, _, window, cx| Self::pick_folder(window, cx))),
            )
    }

    fn conversation(&self, cx: &mut Context<Self>) -> Div {
        let streaming = self.events.is_some();
        let last = self.turns.len().saturating_sub(1);
        let turns = div()
            .id("conversation")
            .size_full()
            .px_5()
            .py_4()
            .track_scroll(&self.scroll)
            .overflow_y_scroll()
            .child(v_flex().gap_4().children(self.turns.iter().enumerate().map(
                |(index, turn)| {
                    v_flex()
                        .gap_3()
                        .child(
                            h_flex().justify_end().child(
                                div()
                                    .max_w(px(WIDTH * 0.72))
                                    .px_4()
                                    .py_2()
                                    .rounded_tl(px(18.0))
                                    .rounded_tr(px(18.0))
                                    .rounded_bl(px(18.0))
                                    .rounded_br(px(6.0))
                                    .bg(glass::bubble())
                                    .border_1()
                                    .border_color(glass::divider())
                                    .text_sm()
                                    .text_color(glass::text())
                                    .child(turn.question.clone()),
                            ),
                        )
                        .child(
                            h_flex()
                                .items_start()
                                .gap_3()
                                .child(
                                    div()
                                        .flex_none()
                                        .size(px(AVATAR_SIZE))
                                        .rounded_full()
                                        .bg(glass::pill())
                                        .border_1()
                                        .border_color(glass::divider())
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(self.logo(16.0)),
                                )
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .text_color(glass::text())
                                        .child(TextView::new(&turn.answer).selectable(true))
                                        .when_some(turn.denied.clone(), |answer, note| {
                                            answer.child(denied_line(note))
                                        })
                                        .when(index == last && !streaming, |answer| {
                                            answer.child(Self::answer_actions(cx))
                                        }),
                                ),
                        )
                },
            )));
        // A thin bar over the text's right edge, in the panel's own colours.
        let scrollbar = Scrollbar::vertical(&self.scroll)
            .id("conversation-scrollbar")
            .mode(ScrollbarMode::Always)
            .viewport_from_layout()
            .styles(|styles| {
                styles
                    .track(|track| track.bg(gpui::transparent_black()))
                    .track_hover(|track| track.bg(gpui::transparent_black()))
                    .track_active(|track| track.bg(gpui::transparent_black()))
                    .thumb(|thumb| thumb.bg(glass::thumb()).width(px(5.0)).radius(px(2.5)))
                    .thumb_hover(|thumb| {
                        thumb
                            .bg(glass::thumb_hover())
                            .width(px(7.0))
                            .radius(px(3.5))
                    })
                    .thumb_active(|thumb| {
                        thumb
                            .bg(glass::thumb_hover())
                            .width(px(7.0))
                            .radius(px(3.5))
                    })
            });
        div()
            .flex_none()
            .relative()
            .h(px(CONVERSATION_HEIGHT))
            .w_full()
            .border_t_1()
            .border_color(glass::divider())
            .child(turns)
            .child(div().absolute().inset_0().child(scrollbar))
    }

    fn answer_actions(cx: &mut Context<Self>) -> Div {
        let action = |id: &'static str, icon: &'static str, label: &'static str| {
            h_flex()
                .id(id)
                .gap_1()
                .text_xs()
                .text_color(glass::muted())
                .cursor_pointer()
                .hover(|action| action.text_color(glass::text()))
                .child(Icon::empty().path(icon).size(px(13.0)))
                .child(label)
        };
        h_flex()
            .mt_2()
            .gap_4()
            .child(
                action("copy", "action-icons/copy.svg", "Copiar")
                    .on_click(cx.listener(|this, _, _, cx| this.copy_last(cx))),
            )
            .child(
                action("redo", "action-icons/rotate-cw.svg", "Refazer")
                    .on_click(cx.listener(|this, _, window, cx| this.redo(window, cx))),
            )
    }

    fn footer(&self, cx: &mut Context<Self>) -> Div {
        let resumable = self.session.is_some() && self.events.is_none();
        let left: AnyElement = match (&self.status, self.events.is_some(), self.took) {
            (Some(status), true, _) => h_flex()
                .gap_2()
                .child(thinking_dots())
                .child(status.clone())
                .into_any_element(),
            (Some(status), false, _) => div().child(status.clone()).into_any_element(),
            (None, _, Some(took)) => div()
                .child(format!("Respondido em {} s", took.as_secs().max(1)))
                .into_any_element(),
            (None, _, None) => div().into_any_element(),
        };
        h_flex()
            .flex_none()
            .h(px(FOOTER_HEIGHT))
            .px_5()
            .justify_between()
            .text_xs()
            .text_color(glass::muted())
            .child(
                h_flex()
                    .gap_3()
                    .child(left)
                    .when(resumable, |left| left.child(Self::continue_button(cx))),
            )
            .child(
                h_flex()
                    .gap_3()
                    .child(key_hint("↵", "enviar"))
                    .child(key_hint("Tab", "modo"))
                    .child(key_hint("Esc", "fechar")),
            )
    }

    /// Opens the conversation in Claude Code (also Ctrl+O).
    fn continue_button(cx: &mut Context<Self>) -> Stateful<Div> {
        pill("continue-in-claude-code", false)
            .gap_1p5()
            .py_0p5()
            .text_xs()
            .text_color(glass::text())
            .child("Continuar no Claude Code")
            .child(
                Icon::empty()
                    .path("icons/square-arrow-out-up-right.svg")
                    .size(px(12.0))
                    .text_color(glass::muted()),
            )
            .on_click(cx.listener(|this, _, _, cx| this.continue_in_claude_code(cx)))
    }
}

/// The icon that stands for `permission`.
fn permission_icon(permission: Permission) -> &'static str {
    PERMISSIONS
        .iter()
        .find(|(entry, ..)| *entry == permission)
        .map_or("icons/shield-check.svg", |&(.., icon)| icon)
}

/// A titled column of the model menu.
fn menu_column(id: &'static str, title: &'static str) -> Stateful<Div> {
    v_flex().id(id).flex_1().min_w_0().child(
        div()
            .h(px(MENU_TITLE_HEIGHT))
            .px_3()
            .flex()
            .items_center()
            .text_xs()
            .text_color(glass::faint())
            .child(title),
    )
}

/// One choice in the model menu: an icon when it has one, its name over
/// what it does, and a check when chosen.
fn menu_row(
    id: impl Into<ElementId>,
    icon: Option<&'static str>,
    name: &'static str,
    blurb: &'static str,
    selected: bool,
) -> Stateful<Div> {
    h_flex()
        .id(id)
        .h(px(MODEL_ROW_HEIGHT))
        .px_3()
        .gap_2p5()
        .rounded_xl()
        .cursor_pointer()
        .when(selected, |row| row.bg(glass::bubble()))
        .hover(|row| row.bg(glass::pill()))
        .when_some(icon, |row, icon| {
            row.child(
                Icon::empty()
                    .path(icon)
                    .size(px(16.0))
                    .text_color(glass::muted()),
            )
        })
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .text_sm()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(glass::text())
                        .child(name),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(glass::muted())
                        .truncate()
                        .child(blurb),
                ),
        )
        .when(selected, |row| {
            row.child(
                Icon::empty()
                    .path("icons/check.svg")
                    .size(px(16.0))
                    .text_color(glass::text()),
            )
        })
}

/// The warning under an answer whose permission kept Claude from a tool.
fn denied_line(note: SharedString) -> Div {
    h_flex()
        .mt_2()
        .gap_1p5()
        .items_start()
        .text_xs()
        .text_color(glass::warning())
        .child(
            Icon::empty()
                .path("icons/triangle-alert.svg")
                .size(px(13.0))
                .mt(px(1.0)),
        )
        .child(div().flex_1().child(note))
}

fn placeholder(mode: Mode) -> &'static str {
    match mode {
        Mode::Question => "Como posso ajudar você hoje?",
        Mode::Repository => "Pergunte sobre o repositório…",
    }
}

/// A rounded pill, lit when `on`.
fn pill(id: impl Into<gpui::ElementId>, on: bool) -> Stateful<Div> {
    h_flex()
        .id(id)
        .flex_none()
        .px_3()
        .py_1()
        .rounded_full()
        .border_1()
        .text_sm()
        .cursor_pointer()
        .map(|pill| {
            if on {
                pill.bg(glass::pill_on())
                    .border_color(glass::border())
                    .text_color(glass::text())
            } else {
                pill.bg(glass::pill())
                    .border_color(glass::divider())
                    .text_color(glass::muted())
            }
        })
}

fn key_hint(key: &'static str, label: &'static str) -> Div {
    h_flex()
        .gap_1()
        .child(
            div()
                .px_1p5()
                .rounded(px(5.0))
                .border_1()
                .border_b_2()
                .border_color(glass::border())
                .bg(glass::pill())
                .text_color(glass::text())
                .child(key),
        )
        .child(label)
}

/// Three dots that rise in turn while Claude works.
fn thinking_dots() -> Div {
    h_flex().gap_1().children((0..3_u8).map(|index| {
        div()
            .size(px(5.0))
            .rounded_full()
            .bg(glass::text())
            .with_animation(
                ("dot", usize::from(index)),
                Animation::new(Duration::from_millis(1200)).repeat(),
                move |dot, delta| {
                    let phase = (delta - f32::from(index) * 0.15).rem_euclid(1.0);
                    let lift = (phase * std::f32::consts::TAU).sin().max(0.0);
                    dot.opacity(0.3 + 0.7 * lift)
                },
            )
    }))
}

impl Render for QuickAsk {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.glass.follow(window);
        let has_turns = !self.turns.is_empty();
        let bar = self.bar(cx);
        let glass_kind = self.glass.kind();
        let shade = self.store.quick_ask().shade;
        let panel = v_flex()
            .id("quick-ask")
            .size_full()
            .relative()
            .overflow_hidden()
            .rounded(px(PANEL_RADIUS))
            .border_1()
            .border_color(glass::border())
            .when(glass_kind == GlassKind::Absent, |panel| {
                panel.bg(glass::panel(shade))
            })
            .text_color(glass::text())
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                match event.keystroke.key.as_str() {
                    "escape" => {
                        if this.model_menu {
                            this.toggle_model_menu(window, cx);
                        } else {
                            cx.quit();
                        }
                        cx.stop_propagation();
                    }
                    "tab" => {
                        this.toggle_mode(window, cx);
                        cx.stop_propagation();
                    }
                    "f2" => {
                        this.step_shade(cx);
                        cx.stop_propagation();
                    }
                    "o" if event.keystroke.modifiers.secondary(cx) => {
                        this.continue_in_claude_code(cx);
                        cx.stop_propagation();
                    }
                    _ => {}
                }
            }))
            // The strip a glass window stops short of (see `platform`).
            .when(glass_kind == GlassKind::Inset, |panel| {
                panel.child(
                    div()
                        .absolute()
                        .inset_0()
                        .rounded(px(PANEL_RADIUS - 1.0))
                        .border_4()
                        .border_color(glass::rim(shade)),
                )
            })
            .child(bar)
            .when(self.model_menu, |column| column.child(self.model_menu(cx)))
            .when(self.mode == Mode::Repository, |column| {
                column.child(self.repo_pills(cx))
            })
            .when(has_turns, |column| {
                column.child(self.conversation(cx)).child(self.footer(cx))
            });
        div()
            .size_full()
            .relative()
            .p(px(SHADOW_MARGIN))
            .children((1..=SHADOW_RINGS).map(|step| {
                let reach = f32::from(step);
                // A little lower than wide, as light from above would cast.
                div()
                    .absolute()
                    .left(px(SHADOW_MARGIN - reach))
                    .right(px(SHADOW_MARGIN - reach))
                    .top(px(SHADOW_MARGIN - reach + 2.0))
                    .bottom(px(SHADOW_MARGIN - reach - 2.0))
                    .rounded(px(PANEL_RADIUS + reach))
                    .border_1()
                    .border_color(glass::shadow(step))
            }))
            .child(panel)
    }
}

/// Open the window in `mode`.
pub fn open(store: Store, mode: Mode, cx: &mut App) -> anyhow::Result<()> {
    let height = if mode == Mode::Repository {
        BAR_HEIGHT + CHIPS_HEIGHT
    } else {
        BAR_HEIGHT
    };
    let size = gpui::size(
        px(WIDTH + 2.0 * SHADOW_MARGIN),
        px(height + 2.0 * SHADOW_MARGIN),
    );
    let bounds = cx.primary_display().map_or_else(
        || gpui::Bounds::centered(None, size, cx),
        |display| {
            let screen = display.bounds();
            gpui::Bounds::new(
                gpui::point(
                    screen.origin.x + (screen.size.width - size.width) / 2.0,
                    screen.origin.y + screen.size.height / 5.0 - px(SHADOW_MARGIN),
                ),
                size,
            )
        },
    );
    let options = gpui::WindowOptions {
        window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
        titlebar: None,
        focus: true,
        show: true,
        is_resizable: false,
        is_minimizable: false,
        // See-through: the panel draws its own corners and shadow, and on
        // Windows the glass window shows through it.
        window_background: gpui::WindowBackgroundAppearance::Transparent,
        ..gpui::WindowOptions::default()
    };
    cx.open_window(options, move |window, cx| {
        let view = cx.new(|cx| QuickAsk::new(store, mode, window, cx));
        // The kit's root fills the whole window with the theme's background,
        // which would hide everything behind the bar: the shadow margin, and
        // on Windows the glass under the panel.
        cx.new(|cx| Root::new(view, window, cx).bg(gpui::transparent_black()))
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{Permission, denied_note, failure_hint, next_shade};

    #[test]
    fn f2_darkens_step_by_step_then_clears() {
        assert_eq!(next_shade(0), 25);
        assert_eq!(next_shade(25), 50);
        assert_eq!(next_shade(50), 75);
        assert_eq!(next_shade(75), 0);
        // A value set by hand moves to the next step, or back to clear.
        assert_eq!(next_shade(30), 50);
        assert_eq!(next_shade(200), 0);
    }

    #[test]
    fn a_denied_tool_is_named_with_the_way_forward() {
        let read = denied_note(
            &["WebSearch".into(), "mcp__github__create_issue".into()],
            Permission::ReadOnly,
        );
        assert!(read.starts_with("Sem permissão para WebSearch, create_issue."));
        assert!(read.contains("Automático"));
        assert!(
            denied_note(&["Bash".into()], Permission::Auto).contains("continue no Claude Code")
        );
    }

    #[test]
    fn an_unavailable_permission_or_old_claude_code_says_to_update() {
        assert!(
            failure_hint("Error: auto mode is disabled by your organization")
                .is_some_and(|hint| hint.contains("claude update"))
        );
        assert!(
            failure_hint("error: unknown option '--permission-mode'")
                .is_some_and(|hint| hint.contains("claude update"))
        );
    }

    #[test]
    fn an_expired_login_gets_a_way_out_and_other_failures_none() {
        assert!(
            failure_hint(
                "Failed to authenticate: OAuth session expired and could not be refreshed"
            )
            .is_some_and(|hint| hint.contains("/login"))
        );
        assert_eq!(failure_hint("rate limited, try again"), None);
    }
}
