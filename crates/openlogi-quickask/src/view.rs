//! The quick-ask window: a prompt at the top and the answer streaming in
//! below it, in question or repository mode.

use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

use gpui::{
    AnyElement, App, AppContext as _, Context, Div, Entity, Hsla, InteractiveElement as _,
    IntoElement, KeyDownEvent, ParentElement as _, Pixels, Render, ScrollHandle, SharedString,
    Stateful, StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, img,
    prelude::FluentBuilder as _, px,
};
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _, h_flex,
    input::{Input, InputEvent, InputState},
    text::{TextView, TextViewState},
    v_flex,
};
use openlogi_core::config::QuickAskConfig;

use crate::claude::{self, ClaudeEvent, Request};

/// How often streamed answer text is moved into the window.
const STREAM_POLL: Duration = Duration::from_millis(40);
/// The bar's width, and the window's.
const WIDTH: f32 = 680.0;
/// The bar alone, which is all the window shows until the first answer.
const BAR_HEIGHT: f32 = 58.0;
/// The row of repository chips under the bar in repository mode.
const CHIPS_HEIGHT: f32 = 40.0;
/// The window once a conversation is showing.
const EXPANDED_HEIGHT: f32 = 460.0;
/// The bar's leading picture or icon.
const ICON_SIZE: f32 = 20.0;
/// Where text below the bar starts, in line with the prompt after the icon.
const INDENT: f32 = 16.0 + ICON_SIZE + 12.0;

/// What the window answers about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// A quick question, answered from general knowledge.
    Question,
    /// A question about the code of a configured repository.
    Repository,
}

pub struct QuickAsk {
    config: QuickAskConfig,
    mode: Mode,
    repository: usize,
    input: Entity<InputState>,
    answer: Entity<TextViewState>,
    scroll: ScrollHandle,
    /// The conversation the next question continues, per mode and repository.
    session: Option<String>,
    events: Option<Receiver<ClaudeEvent>>,
    status: Option<SharedString>,
    has_answer: bool,
    /// The window has been focused once; losing focus after that closes it.
    was_active: bool,
    _subscriptions: Vec<Subscription>,
}

impl QuickAsk {
    pub fn new(
        config: QuickAskConfig,
        mode: Mode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder(mode)));
        let answer = cx.new(|cx| TextViewState::markdown("", cx));
        let subscriptions = vec![
            cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    this.submit(window, cx);
                }
            }),
            cx.observe_window_activation(window, |this, window, cx| {
                if window.is_window_active() {
                    this.was_active = true;
                } else if this.was_active && this.events.is_none() {
                    cx.quit();
                }
            }),
        ];
        input.update(cx, |input, cx| input.focus(window, cx));
        Self {
            config,
            mode,
            repository: 0,
            input,
            answer,
            scroll: ScrollHandle::new(),
            session: None,
            events: None,
            status: None,
            has_answer: false,
            was_active: false,
            _subscriptions: subscriptions,
        }
    }

    fn set_mode(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
        if self.mode == mode {
            return;
        }
        self.mode = mode;
        self.reset_conversation(cx);
        self.input.update(cx, |input, cx| {
            input.set_placeholder(placeholder(mode), window, cx);
        });
        self.fit_window(window);
        cx.notify();
    }

    fn set_repository(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.repository != index {
            self.repository = index;
            self.reset_conversation(cx);
            cx.notify();
        }
    }

    fn reset_conversation(&mut self, cx: &mut Context<Self>) {
        self.session = None;
        self.has_answer = false;
        self.status = None;
        self.answer.update(cx, |answer, cx| answer.set_text("", cx));
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.events.is_some() {
            return;
        }
        let question = self.input.read(cx).value().trim().to_owned();
        if question.is_empty() {
            return;
        }
        let repository = match self.mode {
            Mode::Question => None,
            Mode::Repository => {
                let Some(repository) = self.config.repos.get(self.repository) else {
                    self.status = Some("Nenhum repositório configurado.".into());
                    cx.notify();
                    return;
                };
                Some(repository.path.clone())
            }
        };
        self.input
            .update(cx, |input, cx| input.set_value("", window, cx));
        let heading = if self.has_answer { "\n\n---\n\n" } else { "" };
        let echo = format!("{heading}**Você:** {question}\n\n");
        self.answer
            .update(cx, |answer, cx| answer.push_str(&echo, cx));
        self.has_answer = true;
        self.fit_window(window);
        self.status = Some("Pensando…".into());

        let (sender, receiver) = mpsc::channel();
        self.events = Some(receiver);
        let launcher = self.config.launcher.clone();
        let model = self.config.model.clone();
        let resume = self.session.clone();
        std::thread::spawn(move || {
            claude::run(
                &launcher,
                &Request {
                    prompt: &question,
                    model: &model,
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
                    self.status = Some("Respondendo…".into());
                }
                Ok(ClaudeEvent::Tool(tool)) => {
                    self.status = Some(format!("Consultando o código ({tool})…").into());
                }
                Ok(ClaudeEvent::Done { session }) => {
                    self.session = session;
                    self.status = None;
                    finished = true;
                }
                Ok(ClaudeEvent::Failed(reason)) => {
                    text.push_str("\n\n> ⚠️ ");
                    text.push_str(&reason);
                    text.push('\n');
                    self.status = None;
                    finished = true;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    finished = true;
                    self.status = None;
                    break;
                }
            }
        }
        if !text.is_empty() {
            self.answer
                .update(cx, |answer, cx| answer.push_str(&text, cx));
            self.scroll.scroll_to_bottom();
        }
        if finished {
            self.events = None;
        }
        cx.notify();
        !finished
    }

    fn toggle_mode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next = match self.mode {
            Mode::Question => Mode::Repository,
            Mode::Repository => Mode::Question,
        };
        self.set_mode(next, window, cx);
    }

    /// The window's height for what it shows now: the bar alone, the bar
    /// with the repository chips, or the whole conversation.
    fn height(&self) -> Pixels {
        if self.has_answer {
            px(EXPANDED_HEIGHT)
        } else if self.mode == Mode::Repository {
            px(BAR_HEIGHT + CHIPS_HEIGHT)
        } else {
            px(BAR_HEIGHT)
        }
    }

    fn fit_window(&self, window: &mut Window) {
        window.resize(gpui::size(px(WIDTH), self.height()));
    }

    fn mode_chip(
        &self,
        accent: Hsla,
        muted: Hsla,
        border: Hsla,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let label = match self.mode {
            Mode::Question => "Rápida · Tab",
            Mode::Repository => "Repo · Tab",
        };
        div()
            .id("mode-chip")
            .flex_none()
            .px_2p5()
            .py_0p5()
            .rounded_full()
            .text_xs()
            .border_1()
            .map(|chip| match self.mode {
                Mode::Question => chip.border_color(border).text_color(muted),
                Mode::Repository => chip.border_color(accent).text_color(accent),
            })
            .cursor_pointer()
            .on_click(cx.listener(|this, _, window, cx| this.toggle_mode(window, cx)))
            .child(label)
    }

    fn repo_chips(&self, accent: Hsla, muted: Hsla, border: Hsla, cx: &mut Context<Self>) -> Div {
        let chips: Vec<_> = self
            .config
            .repos
            .iter()
            .enumerate()
            .map(|(index, repository)| {
                let selected = index == self.repository;
                div()
                    .id(("repo", index))
                    .px_2p5()
                    .py_0p5()
                    .rounded_full()
                    .text_xs()
                    .border_1()
                    .cursor_pointer()
                    .map(|chip| {
                        if selected {
                            chip.border_color(accent).text_color(accent)
                        } else {
                            chip.border_color(border).text_color(muted)
                        }
                    })
                    .on_click(cx.listener(move |this, _, _, cx| this.set_repository(index, cx)))
                    .child(SharedString::from(repository.name.clone()))
            })
            .collect();
        let empty = chips.is_empty();
        h_flex()
            .h(px(CHIPS_HEIGHT))
            .pl(px(INDENT))
            .pr_4()
            .gap_1p5()
            .flex_wrap()
            .children(chips)
            .when(empty, |row| {
                row.text_xs()
                    .text_color(muted)
                    .child("Adicione repositórios em [quick_ask] repos no config.toml.")
            })
    }

    fn leading_icon(&self, muted: Hsla) -> AnyElement {
        match (&self.config.icon, self.mode) {
            (Some(path), Mode::Question) => img(std::path::PathBuf::from(path))
                .size(px(ICON_SIZE))
                .flex_none()
                .into_any_element(),
            (_, Mode::Question) => Icon::empty()
                .path("action-icons/sparkles.svg")
                .size(px(ICON_SIZE))
                .text_color(muted)
                .into_any_element(),
            (_, Mode::Repository) => Icon::empty()
                .path("action-icons/git-branch.svg")
                .size(px(ICON_SIZE))
                .text_color(muted)
                .into_any_element(),
        }
    }
}

fn placeholder(mode: Mode) -> &'static str {
    match mode {
        Mode::Question => "Como posso ajudar você hoje?",
        Mode::Repository => "Pergunte sobre o repositório…",
    }
}

impl Render for QuickAsk {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (background, border, muted, accent) = (
            theme.background,
            theme.border,
            theme.muted_foreground,
            theme.primary,
        );
        let model = SharedString::from(self.config.model.clone());

        v_flex()
            .id("quick-ask")
            .size_full()
            .overflow_hidden()
            .bg(background)
            .border_1()
            .border_color(border)
            .rounded(px(16.0))
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                match event.keystroke.key.as_str() {
                    "escape" => cx.quit(),
                    "tab" => {
                        this.toggle_mode(window, cx);
                        cx.stop_propagation();
                    }
                    _ => {}
                }
            }))
            .child(
                h_flex()
                    .flex_none()
                    .h(px(BAR_HEIGHT))
                    .px_4()
                    .gap_3()
                    .when(self.has_answer, |bar| bar.border_b_1().border_color(border))
                    .child(self.leading_icon(muted))
                    .child(
                        div()
                            .flex_1()
                            .child(Input::new(&self.input).appearance(false).large()),
                    )
                    .when(self.has_answer, |bar| {
                        bar.child(div().flex_none().text_xs().text_color(muted).child(model))
                    })
                    .child(self.mode_chip(accent, muted, border, cx)),
            )
            .when(self.mode == Mode::Repository, |column| {
                column.child(self.repo_chips(accent, muted, border, cx))
            })
            .when(self.has_answer, |column| {
                column
                    .child(
                        div()
                            .id("answer")
                            .flex_1()
                            .w_full()
                            .pl(px(INDENT))
                            .pr_4()
                            .py_3()
                            .track_scroll(&self.scroll)
                            .overflow_y_scroll()
                            .child(TextView::new(&self.answer).selectable(true)),
                    )
                    .child(
                        h_flex()
                            .flex_none()
                            .px_4()
                            .pb_2()
                            .justify_between()
                            .text_xs()
                            .text_color(muted)
                            .child(self.status.clone().unwrap_or_default())
                            .child("Enter envia · Tab troca o modo · Esc fecha"),
                    )
            })
    }
}

/// Open the window for `config` in `mode`.
pub fn open(config: QuickAskConfig, mode: Mode, cx: &mut App) -> anyhow::Result<()> {
    let height = if mode == Mode::Repository {
        BAR_HEIGHT + CHIPS_HEIGHT
    } else {
        BAR_HEIGHT
    };
    let size = gpui::size(px(WIDTH), px(height));
    let bounds = cx.primary_display().map_or_else(
        || gpui::Bounds::centered(None, size, cx),
        |display| {
            let screen = display.bounds();
            gpui::Bounds::new(
                gpui::point(
                    screen.origin.x + (screen.size.width - size.width) / 2.0,
                    screen.origin.y + screen.size.height / 5.0,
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
        window_background: gpui::WindowBackgroundAppearance::Transparent,
        ..gpui::WindowOptions::default()
    };
    gpui_kit::open_window(options, cx, move |window, cx| {
        cx.new(|cx| QuickAsk::new(config, mode, window, cx))
    })?;
    Ok(())
}
