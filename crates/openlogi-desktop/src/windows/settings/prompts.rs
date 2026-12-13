//! Prompts page: the library the Actions Ring types into the focused app.
//! Starring a prompt puts it on every Actions Ring fan made of prompts.

use gpui_kit::component::input::{Textarea, TextareaState};
use openlogi_core::config::{Prompt, PromptLibrary};

use super::{
    App, AppContext, AppState, ButtonVariants, Context, Entity, Icon, IconName, InputEvent,
    InputState, ParentElement, Selectable as _, SettingField, SettingGroup, SettingItem,
    SettingPage, SettingsView, SharedString, Styled, Window, div, h_flex, px, v_flex,
};
use crate::ui::components::{Toggle, control_button, control_input};
use crate::ui::theme::Typography as _;

/// What the open editor is writing.
#[derive(Clone, PartialEq, Eq)]
enum Editing {
    New,
    Existing(String),
}

/// The Prompts page's scratch: search text and the open editor, if any.
pub(super) struct PromptEditor {
    search: Entity<InputState>,
    title: Entity<InputState>,
    context: Entity<InputState>,
    text: Entity<TextareaState>,
    /// `None` while the editor is closed.
    editing: Option<Editing>,
    submit: bool,
    error: Option<SharedString>,
}

impl PromptEditor {
    pub(super) fn new(window: &mut Window, cx: &mut Context<SettingsView>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(tr!("prompts.search")));
        cx.subscribe(&search, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();
        Self {
            search,
            title: cx.new(|cx| InputState::new(window, cx)),
            context: cx.new(|cx| InputState::new(window, cx)),
            text: cx.new(|cx| TextareaState::new(window, cx).auto_grow(4, 12)),
            editing: None,
            submit: false,
            error: None,
        }
    }

    /// Re-seat the search placeholder in the active language.
    pub(super) fn localize(&self, window: &mut Window, cx: &mut App) {
        crate::ui::components::localize_placeholder(
            &self.search,
            tr!("prompts.search"),
            window,
            cx,
        );
    }
}

/// Everything the page draws, read once per render.
pub(super) struct PromptsSnapshot {
    library: PromptLibrary,
    query: String,
    editing: Option<Editing>,
    submit: bool,
    error: Option<SharedString>,
    search: Entity<InputState>,
    title: Entity<InputState>,
    context: Entity<InputState>,
    text: Entity<TextareaState>,
}

impl PromptsSnapshot {
    pub(super) fn read(editor: &PromptEditor, cx: &App) -> Self {
        Self {
            library: AppState::try_read(cx)
                .map(|state| state.prompt_library().clone())
                .unwrap_or_default(),
            query: editor.search.read(cx).value().trim().to_lowercase(),
            editing: editor.editing.clone(),
            submit: editor.submit,
            error: editor.error.clone(),
            search: editor.search.clone(),
            title: editor.title.clone(),
            context: editor.context.clone(),
            text: editor.text.clone(),
        }
    }
}

/// Whether `prompt` matches the lowercase search `query`.
fn matches(prompt: &Prompt, query: &str) -> bool {
    query.is_empty()
        || [&prompt.title, &prompt.context, &prompt.text]
            .iter()
            .any(|field| field.to_lowercase().contains(query))
}

/// The prompts grouped by context, in the order each context first appears.
fn grouped<'a>(library: &'a PromptLibrary, query: &str) -> Vec<(String, Vec<&'a Prompt>)> {
    let mut groups: Vec<(String, Vec<&Prompt>)> = Vec::new();
    for prompt in library.prompts().iter().filter(|p| matches(p, query)) {
        match groups
            .iter_mut()
            .find(|(context, _)| *context == prompt.context)
        {
            Some((_, prompts)) => prompts.push(prompt),
            None => groups.push((prompt.context.clone(), vec![prompt])),
        }
    }
    groups
}

/// The one-line preview under a prompt's title.
fn preview(text: &str) -> SharedString {
    let line = text
        .lines()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("");
    let mut preview: String = line.chars().take(110).collect();
    if line.chars().count() > 110 || text.lines().count() > 1 {
        preview.push('…');
    }
    preview.into()
}

pub(super) fn prompts_page(view: &Entity<SettingsView>, snapshot: &PromptsSnapshot) -> SettingPage {
    let starred = snapshot
        .library
        .prompts()
        .iter()
        .filter(|prompt| prompt.favorite)
        .count();
    let page = SettingPage::new(tr!("prompts.page"))
        .icon(Icon::empty().path("action-icons/message-square-text.svg"))
        .description(tr!("prompts.page_description"))
        .resettable(false)
        .group(toolbar_group(view, snapshot, starred));
    let page = match editor_group(view, snapshot) {
        Some(group) => page.group(group),
        None => page,
    };
    if snapshot.library.is_empty() {
        return page.group(
            SettingGroup::new().item(
                SettingItem::new(tr!("prompts.empty"), SettingField::render(|_, _, _| div()))
                    .description(tr!("prompts.empty_description")),
            ),
        );
    }
    let groups = grouped(&snapshot.library, &snapshot.query);
    if groups.is_empty() {
        return page.group(SettingGroup::new().item(SettingItem::new(
            tr!("prompts.no_match"),
            SettingField::render(|_, _, _| div()),
        )));
    }
    let mut row = 0;
    page.groups(groups.into_iter().map(|(context, prompts)| {
        let title: SharedString = if context.is_empty() {
            tr!("prompts.no_group")
        } else {
            context.into()
        };
        SettingGroup::new()
            .title(title)
            .items(prompts.into_iter().map(|prompt| {
                row += 1;
                prompt_item(view, prompt, row)
            }))
    }))
}

fn toolbar_group(
    view: &Entity<SettingsView>,
    snapshot: &PromptsSnapshot,
    starred: usize,
) -> SettingGroup {
    let search = snapshot.search.clone();
    let view = view.clone();
    SettingGroup::new().item(
        SettingItem::new(
            tr!("prompts.library"),
            SettingField::render(move |_, _, _| {
                let new_view = view.clone();
                h_flex()
                    .gap_2()
                    .child(div().w(px(200.)).child(control_input(&search)))
                    .child(
                        control_button("prompts-new")
                            .icon(IconName::Plus)
                            .label(tr!("prompts.new"))
                            .on_click(move |_, window, cx| {
                                new_view.update(cx, |this, cx| {
                                    this.open_prompt(Editing::New, window, cx);
                                });
                            }),
                    )
                    .child(
                        control_button("prompts-restore")
                            .ghost()
                            .label(tr!("prompts.restore"))
                            .on_click(|_, _, cx| restore_prompts(cx)),
                    )
            }),
        )
        .description(tr!(
            "prompts.library_description",
            count => starred.to_string()
        )),
    )
}

fn editor_group(view: &Entity<SettingsView>, snapshot: &PromptsSnapshot) -> Option<SettingGroup> {
    let editing = snapshot.editing.clone()?;
    let heading = if editing == Editing::New {
        tr!("prompts.new")
    } else {
        tr!("prompts.edit_title")
    };
    let (title, context, text) = (
        snapshot.title.clone(),
        snapshot.context.clone(),
        snapshot.text.clone(),
    );
    let (submit, error, view) = (snapshot.submit, snapshot.error.clone(), view.clone());
    Some(
        SettingGroup::new()
            .title(heading)
            .item(SettingItem::render(move |_, _, cx| {
                let pal = crate::ui::theme::palette(cx);
                let label = |text: SharedString| {
                    div().text_caption().text_color(pal.text_muted).child(text)
                };
                let (save_view, cancel_view, submit_view) =
                    (view.clone(), view.clone(), view.clone());
                v_flex()
                    .w_full()
                    .gap_2()
                    .child(
                        h_flex()
                            .w_full()
                            .gap_3()
                            .child(
                                v_flex()
                                    .flex_1()
                                    .gap_1()
                                    .child(label(tr!("prompts.field_title")))
                                    .child(control_input(&title)),
                            )
                            .child(
                                v_flex()
                                    .w(px(220.))
                                    .gap_1()
                                    .child(label(tr!("prompts.field_context")))
                                    .child(control_input(&context)),
                            ),
                    )
                    .child(label(tr!("prompts.field_text")))
                    .child(Textarea::new(&text))
                    .child(label(tr!("prompts.placeholders")))
                    .child(
                        h_flex()
                            .w_full()
                            .gap_2()
                            .child(
                                h_flex()
                                    .gap_2()
                                    .child(
                                        Toggle::new("prompts-submit").selected(submit).on_change(
                                            move |submit, _, cx| {
                                                submit_view.update(cx, |this, cx| {
                                                    this.prompts.submit = *submit;
                                                    cx.notify();
                                                });
                                            },
                                        ),
                                    )
                                    .child(div().text_body().child(tr!("prompts.submit"))),
                            )
                            .child(div().flex_1())
                            .children(error.clone().map(|error| {
                                div()
                                    .text_caption()
                                    .text_color(pal.text_danger)
                                    .child(error)
                            }))
                            .child(
                                control_button("prompts-cancel")
                                    .ghost()
                                    .label(tr!("prompts.cancel"))
                                    .on_click(move |_, _, cx| {
                                        cancel_view.update(cx, |this, cx| {
                                            this.prompts.editing = None;
                                            this.prompts.error = None;
                                            cx.notify();
                                        });
                                    }),
                            )
                            .child(
                                control_button("prompts-save")
                                    .primary()
                                    .label(tr!("prompts.save"))
                                    .on_click(move |_, _, cx| {
                                        save_view.update(cx, SettingsView::save_prompt);
                                    }),
                            ),
                    )
            })),
    )
}

fn prompt_item(view: &Entity<SettingsView>, prompt: &Prompt, row: usize) -> SettingItem {
    let (id, favorite) = (prompt.id.clone(), prompt.favorite);
    let view = view.clone();
    SettingItem::new(
        SharedString::from(prompt.title.clone()),
        SettingField::render(move |_, _, _| {
            let (star_view, edit_view, delete_view) = (view.clone(), view.clone(), view.clone());
            let (star_id, edit_id, delete_id) = (id.clone(), id.clone(), id.clone());
            h_flex()
                .gap_1()
                .child(
                    control_button(("prompt-star", row))
                        .ghost()
                        .icon(if favorite {
                            IconName::StarFill
                        } else {
                            IconName::Star
                        })
                        .tooltip(tr!("prompts.favorite"))
                        .on_click(move |_, _, cx| {
                            star_view.update(cx, |this, cx| this.toggle_favorite(&star_id, cx));
                        }),
                )
                .child(
                    control_button(("prompt-edit", row))
                        .ghost()
                        .label(tr!("prompts.edit"))
                        .on_click(move |_, window, cx| {
                            edit_view.update(cx, |this, cx| {
                                this.open_prompt(Editing::Existing(edit_id.clone()), window, cx);
                            });
                        }),
                )
                .child(
                    control_button(("prompt-delete", row))
                        .ghost()
                        .label(tr!("prompts.delete"))
                        .on_click(move |_, _, cx| {
                            delete_view.update(cx, |this, cx| this.delete_prompt(&delete_id, cx));
                        }),
                )
        }),
    )
    .description(preview(&prompt.text))
}

impl SettingsView {
    fn library(cx: &App) -> PromptLibrary {
        AppState::try_read(cx)
            .map(|state| state.prompt_library().clone())
            .unwrap_or_default()
    }

    fn commit_library(prompts: Vec<Prompt>, cx: &mut Context<Self>) -> Result<(), SharedString> {
        let library = PromptLibrary::new(prompts).map_err(|error| error.to_string())?;
        AppState::apply(cx, |state| state.commit_prompts(library));
        Ok(())
    }

    fn open_prompt(&mut self, editing: Editing, window: &mut Window, cx: &mut Context<Self>) {
        let prompt = match &editing {
            Editing::New => None,
            Editing::Existing(id) => Self::library(cx).get(id).cloned(),
        };
        let (title, context, text, submit) = prompt.map_or_else(
            || (String::new(), String::new(), String::new(), false),
            |p| (p.title, p.context, p.text, p.submit),
        );
        self.prompts
            .title
            .update(cx, |state, cx| state.set_value(title, window, cx));
        self.prompts
            .context
            .update(cx, |state, cx| state.set_value(context, window, cx));
        self.prompts
            .text
            .update(cx, |state, cx| state.set_value(text, window, cx));
        self.prompts.submit = submit;
        self.prompts.error = None;
        self.prompts.editing = Some(editing);
        cx.notify();
    }

    fn save_prompt(&mut self, cx: &mut Context<Self>) {
        let Some(editing) = self.prompts.editing.clone() else {
            return;
        };
        let title = self.prompts.title.read(cx).value().trim().to_owned();
        let context = self.prompts.context.read(cx).value().trim().to_owned();
        let text = self.prompts.text.read(cx).value().to_string();
        let error = if title.is_empty() {
            Some(tr!("prompts.missing_title"))
        } else if text.trim().is_empty() {
            Some(tr!("prompts.missing_text"))
        } else {
            None
        };
        if let Some(error) = error {
            self.prompts.error = Some(error);
            cx.notify();
            return;
        }
        let library = Self::library(cx);
        let mut prompts = library.prompts().to_vec();
        let existing = match &editing {
            Editing::New => None,
            Editing::Existing(id) => prompts.iter_mut().find(|p| &p.id == id),
        };
        match existing {
            Some(prompt) => {
                prompt.title = title;
                prompt.context = context;
                prompt.text = text;
                prompt.submit = self.prompts.submit;
            }
            None => prompts.push(Prompt {
                id: library.fresh_id(&title),
                title,
                text,
                context,
                favorite: false,
                submit: self.prompts.submit,
            }),
        }
        match Self::commit_library(prompts, cx) {
            Ok(()) => {
                self.prompts.editing = None;
                self.prompts.error = None;
            }
            Err(error) => self.prompts.error = Some(error),
        }
        cx.notify();
    }

    fn toggle_favorite(&mut self, id: &str, cx: &mut Context<Self>) {
        let mut prompts = Self::library(cx).prompts().to_vec();
        if let Some(prompt) = prompts.iter_mut().find(|p| p.id == id) {
            prompt.favorite = !prompt.favorite;
            if let Err(error) = Self::commit_library(prompts, cx) {
                self.prompts.error = Some(error);
            }
        }
        cx.notify();
    }

    fn delete_prompt(&mut self, id: &str, cx: &mut Context<Self>) {
        let mut prompts = Self::library(cx).prompts().to_vec();
        prompts.retain(|p| p.id != id);
        if self.prompts.editing == Some(Editing::Existing(id.to_owned())) {
            self.prompts.editing = None;
        }
        if let Err(error) = Self::commit_library(prompts, cx) {
            self.prompts.error = Some(error);
        }
        cx.notify();
    }
}

/// Add back every starter prompt the library lacks.
fn restore_prompts(cx: &mut App) {
    let restored = SettingsView::library(cx).with_starter();
    AppState::apply(cx, |state| state.commit_prompts(restored));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompts_group_by_context_in_library_order() {
        let library = PromptLibrary::starter();
        let groups = grouped(&library, "");
        assert_eq!(
            groups.iter().map(|(_, p)| p.len()).sum::<usize>(),
            library.prompts().len()
        );
        assert_eq!(groups[0].0, library.prompts()[0].context);
        let commit = grouped(&library, "commit");
        assert!(
            commit
                .iter()
                .all(|(_, prompts)| { prompts.iter().all(|p| matches(p, "commit")) })
        );
        assert!(!commit.is_empty());
    }

    #[test]
    fn previews_keep_the_first_line() {
        assert_eq!(preview("\nlinha um\nlinha dois").as_ref(), "linha um…");
        assert_eq!(preview("curto").as_ref(), "curto");
    }
}
