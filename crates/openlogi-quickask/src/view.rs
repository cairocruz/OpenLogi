//! The quick-ask window: a prompt at the top and the answer streaming in
//! below it, in question or repository mode.

use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

use gpui::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, KeyDownEvent,
    ParentElement as _, Render, ScrollHandle, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_kit::component::{
    ActiveTheme as _, Selectable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState},
    text::{TextView, TextViewState},
    v_flex,
};
use openlogi_core::config::QuickAskConfig;

use crate::claude::{self, ClaudeEvent, Request};

/// How often streamed answer text is moved into the window.
const STREAM_POLL: Duration = Duration::from_millis(40);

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

    fn mode_button(
        &self,
        id: &'static str,
        label: &'static str,
        mode: Mode,
        cx: &mut Context<Self>,
    ) -> Button {
        Button::new(id)
            .label(label)
            .small()
            .ghost()
            .selected(self.mode == mode)
            .on_click(cx.listener(move |this, _, window, cx| this.set_mode(mode, window, cx)))
    }
}

fn placeholder(mode: Mode) -> &'static str {
    match mode {
        Mode::Question => "Pergunte ao Claude…",
        Mode::Repository => "Pergunte sobre o código do repositório…",
    }
}

impl Render for QuickAsk {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (background, border, muted) = (theme.background, theme.border, theme.muted_foreground);
        let repos: Vec<(usize, SharedString)> = self
            .config
            .repos
            .iter()
            .enumerate()
            .map(|(index, repository)| (index, SharedString::from(repository.name.clone())))
            .collect();
        let showing_repos = self.mode == Mode::Repository;
        let selected_repository = self.repository;
        let repo_buttons: Vec<_> = repos
            .into_iter()
            .map(|(index, name)| {
                Button::new(("repo", index))
                    .label(name)
                    .small()
                    .outline()
                    .selected(index == selected_repository)
                    .on_click(cx.listener(move |this, _, _, cx| this.set_repository(index, cx)))
            })
            .collect();
        let no_repos = showing_repos && repo_buttons.is_empty();

        v_flex()
            .id("quick-ask")
            .size_full()
            .p_3()
            .gap_2()
            .bg(background)
            .border_1()
            .border_color(border)
            .rounded_xl()
            .capture_key_down(|event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    cx.quit();
                }
            })
            .child(Input::new(&self.input).large())
            .child(
                h_flex()
                    .gap_1()
                    .flex_wrap()
                    .child(self.mode_button("mode-question", "Pergunta rápida", Mode::Question, cx))
                    .child(self.mode_button("mode-repo", "Repositório", Mode::Repository, cx))
                    .when(showing_repos, |row| {
                        row.child(div().w(px(8.0))).children(repo_buttons)
                    }),
            )
            .when(no_repos, |column| {
                column.child(div().text_sm().text_color(muted).child(
                    "Adicione repositórios em [[quick_ask.repos]] no config.toml do OpenLogi.",
                ))
            })
            .when(self.has_answer, |column| {
                column.child(
                    div()
                        .id("answer")
                        .flex_1()
                        .w_full()
                        .track_scroll(&self.scroll)
                        .overflow_y_scroll()
                        .child(TextView::new(&self.answer).selectable(true)),
                )
            })
            .child(
                h_flex()
                    .justify_between()
                    .text_xs()
                    .text_color(muted)
                    .child(self.status.clone().unwrap_or_default())
                    .child("Enter envia · Esc fecha"),
            )
    }
}

/// Open the window for `config` in `mode`.
pub fn open(config: QuickAskConfig, mode: Mode, cx: &mut App) -> anyhow::Result<()> {
    let size = gpui::size(px(760.0), px(520.0));
    let bounds = cx.primary_display().map_or_else(
        || gpui::Bounds::centered(None, size, cx),
        |display| {
            let screen = display.bounds();
            gpui::Bounds::new(
                gpui::point(
                    screen.origin.x + (screen.size.width - size.width) / 2.0,
                    screen.origin.y + px(96.0),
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
