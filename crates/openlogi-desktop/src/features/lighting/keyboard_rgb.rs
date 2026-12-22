//! RGB keyboard lighting controls.
//!
//! An on/off toggle, a theme and an effect, a palette of color swatches,
//! speed and brightness sliders, and the Claude Code toggle, persisted per
//! device via [`AppState::commit_lighting`] and pushed to the
//! keyboard through `openlogi_agent_core::hardware::set_lighting_in_background`
//! (the agent, over IPC — the GUI has no device I/O of its own).

use crate::ui::theme::FocusRingStyle as _;
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, Focusable as _, Hsla, InteractiveElement,
    IntoElement, ParentElement, Render, Rgba, Role, SharedString, StatefulInteractiveElement as _,
    Styled, Subscription, Toggled, Window, div, prelude::FluentBuilder as _, px, rgb,
};
use gpui_kit::base::Button as BaseButton;
use gpui_kit::component::color_picker::{ColorPicker, ColorPickerEvent, ColorPickerState};
use gpui_kit::component::input::InputEvent;
use gpui_kit::component::select::{SelectEvent, SelectItem, SelectState};
use gpui_kit::component::slider::{Slider, SliderEvent};
use gpui_kit::component::{IconName, Selectable as _, Sizable as _, Size, h_flex, v_flex};
use openlogi_core::color::Rgb;
use openlogi_core::config::{Lighting, LightingEffect, LightingTheme};

use crate::state::{AppState, DeviceRecord, StateEvent};
use crate::ui::commit_slider::{CommitSlider, SliderRange};
use crate::ui::components::{Toggle, control_select, toggle_row};
use crate::ui::slider_row::SliderRow;
use crate::ui::theme::{self, Palette, Typography as _};

/// The coloured face of a swatch.
const SWATCH: f32 = 24.;
/// The selection ring around a swatch, and the clear gap between the two.
const SWATCH_RING: f32 = 2.;
const SWATCH_RING_GAP: f32 = 2.;

/// Preset colors. Deliberately small — covering the common keyboard accent
/// colors.
const PALETTE: &[Rgb] = &[
    Rgb::new(0xff, 0x3b, 0x30),
    Rgb::new(0xff, 0x95, 0x00),
    Rgb::new(0xff, 0xcc, 0x00),
    Rgb::new(0x34, 0xc7, 0x59),
    Rgb::new(0x00, 0xc7, 0xbe),
    Rgb::new(0x00, 0x7a, 0xff),
    Rgb::new(0x58, 0x56, 0xd6),
    Rgb::new(0xaf, 0x52, 0xde),
    Rgb::WHITE,
];

/// The effects on offer, in menu order.
const EFFECTS: [LightingEffect; 6] = [
    LightingEffect::Fixed,
    LightingEffect::Breathing,
    LightingEffect::Cycle,
    LightingEffect::Wave,
    LightingEffect::Ripple,
    LightingEffect::Onboard,
];

/// A named look: a color shown with an effect, at a speed.
struct Theme {
    /// A proper name, the same in every language.
    name: &'static str,
    color: Rgb,
    effect: LightingEffect,
    speed: u8,
}

/// The themes on offer, after the editors and palettes they are named for.
const THEMES: [Theme; 7] = [
    Theme {
        name: "Claude",
        color: Rgb::new(0xd9, 0x77, 0x57),
        effect: LightingEffect::Fixed,
        speed: 50,
    },
    Theme {
        name: "Cursor",
        color: Rgb::new(0xc8, 0xcc, 0xd4),
        effect: LightingEffect::Fixed,
        speed: 50,
    },
    Theme {
        name: "Dracula",
        color: Rgb::new(0xbd, 0x93, 0xf9),
        effect: LightingEffect::Breathing,
        speed: 40,
    },
    Theme {
        name: "Tokyo Night",
        color: Rgb::new(0x7a, 0xa2, 0xf7),
        effect: LightingEffect::Fixed,
        speed: 50,
    },
    Theme {
        name: "Catppuccin",
        color: Rgb::new(0xcb, 0xa6, 0xf7),
        effect: LightingEffect::Fixed,
        speed: 50,
    },
    Theme {
        name: "Matrix",
        color: Rgb::new(0x00, 0xff, 0x41),
        effect: LightingEffect::Ripple,
        speed: 50,
    },
    Theme {
        name: "Synthwave",
        color: Rgb::new(0xff, 0x7e, 0xdb),
        effect: LightingEffect::Wave,
        speed: 50,
    },
];

/// The theme `current` shows, if any: one with its color and effect.
fn theme_of(current: &Lighting) -> Option<&'static Theme> {
    THEMES
        .iter()
        .find(|theme| theme.color == current.color && theme.effect == current.effect)
}

/// An effect in the effect menu.
#[derive(Clone)]
struct EffectOption(LightingEffect);

impl SelectItem for EffectOption {
    type Value = LightingEffect;

    /// Looked up per call, so a language change reaches a menu on screen.
    fn title(&self) -> SharedString {
        match self.0 {
            LightingEffect::Fixed => tr!("lighting.effect_fixed"),
            LightingEffect::Breathing => tr!("lighting.effect_breathing"),
            LightingEffect::Cycle => tr!("lighting.effect_cycle"),
            LightingEffect::Wave => tr!("lighting.effect_wave"),
            LightingEffect::Ripple => tr!("lighting.effect_ripple"),
            LightingEffect::Onboard => tr!("lighting.effect_onboard"),
        }
    }

    fn value(&self) -> &Self::Value {
        &self.0
    }
}

/// A theme in the theme menu.
#[derive(Clone)]
struct ThemeOption(&'static Theme);

impl SelectItem for ThemeOption {
    type Value = &'static str;

    fn title(&self) -> SharedString {
        self.0.name.into()
    }

    fn value(&self) -> &Self::Value {
        &self.0.name
    }
}

/// Show the keys' color with `effect`, turning the lighting on.
fn pick_effect(effect: LightingEffect, cx: &mut App) {
    AppState::apply(cx, |state| {
        let mut next = state.lighting();
        next.enabled = true;
        next.effect = effect;
        state.commit_lighting(next)
    });
}

/// Show `theme`, turning the lighting on.
fn pick_theme(theme: &Theme, cx: &mut App) {
    AppState::apply(cx, |state| {
        let mut next = state.lighting();
        next.enabled = true;
        next.color = theme.color;
        next.effect = theme.effect;
        next.speed = theme.speed;
        state.commit_lighting(next)
    });
}

/// Whether the keys show `current`'s own color.
fn shows_its_color(current: &Lighting) -> bool {
    current.enabled && current.effect.uses_color()
}

/// The color the custom control stands for: the current color when the keys
/// show it and it is none of the presets.
fn custom_color(current: &Lighting) -> Option<Rgb> {
    (shows_its_color(current) && !PALETTE.contains(&current.color)).then_some(current.color)
}

/// A picker color as the 8-bit RGB the keyboard takes. The keys have no
/// alpha, so a translucent pick lights them at full color.
fn rgb_of(color: Hsla) -> Rgb {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped to 0.0..=255.0 before the cast"
    )]
    fn channel(value: f32) -> u8 {
        (value.clamp(0., 1.) * 255.).round() as u8
    }
    let color = Rgba::from(color);
    Rgb::new(channel(color.r), channel(color.g), channel(color.b))
}

/// One report from the custom-color picker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PickerReport {
    /// It opened, closed or redrew, showing `shown`.
    Notified { shown: Option<Rgb> },
    /// Its color changed to this one.
    Changed(Rgb),
    /// A slider thumb was let go on this color.
    Released(Rgb),
    /// Its hex field was typed in.
    Typed,
    /// Its hex field lost focus, showing `shown`. Leaving the page does that
    /// too, by no longer drawing the field.
    FieldLeft { shown: Option<Rgb> },
}

/// Where an edit in the custom-color picker stands.
///
/// A palette pick or a hex commit closes the picker before it reports the
/// color, so a color a closed picker reports is final. A slider drag reports
/// every step while the picker stays open; its release writes it, the way
/// [`CommitSlider`] does, because leaving the page does not close the picker.
/// A typed hex color is only previewed, so it is written on Enter, when the
/// picker is dismissed, or when the field loses focus — which leaving the
/// page does without closing the picker.
///
/// Those last two can come after the selection moved to another device: a
/// deep link opens it before the old field stops drawing, and the one panel
/// serves every device. A typed color therefore keeps the device it was typed
/// for, and is dropped unless that device is still the selected one.
#[derive(Clone, Debug, PartialEq, Eq)]
enum PickerEdit {
    /// The picker is closed and holds nothing to write.
    Closed,
    /// The picker is open with nothing waiting to be written.
    Open,
    /// The picker is open on a color typed for `owner`, only previewed.
    Typed { owner: Owner },
}

/// The device an edit is for: the selected record's key, if any.
type Owner = Option<String>;

impl PickerEdit {
    /// The edit after the picker, now `open` with `current` selected, sent
    /// `report`, and the color to write now, if any.
    fn next(self, open: bool, current: &Owner, report: PickerReport) -> (Self, Option<Rgb>) {
        let resting = if open { Self::Open } else { Self::Closed };
        match report {
            PickerReport::Changed(color) if !open => (Self::Closed, Some(color)),
            // A drag step; it replaces a typed color, and its release writes.
            PickerReport::Changed(_) => (Self::Open, None),
            PickerReport::Released(color) => (resting, Some(color)),
            PickerReport::Typed if open => (
                Self::Typed {
                    owner: current.clone(),
                },
                None,
            ),
            PickerReport::Typed => (Self::Closed, None),
            PickerReport::FieldLeft { shown } => (resting, self.typed_for(current, shown)),
            PickerReport::Notified { shown } => match (self, open) {
                (edit @ Self::Typed { .. }, false) => {
                    (Self::Closed, edit.typed_for(current, shown))
                }
                (Self::Closed, true) => (Self::Open, None),
                (edit, true) => (edit, None),
                (_, false) => (Self::Closed, None),
            },
        }
    }

    /// `shown`, when this edit is a color typed for `current`.
    fn typed_for(&self, current: &Owner, shown: Option<Rgb>) -> Option<Rgb> {
        match self {
            Self::Typed { owner } if owner == current => shown,
            _ => None,
        }
    }
}

/// Turn the lighting on in `color`, steady if the effect shows no color.
/// Every explicit pick is written, even one that matches what the panel
/// shows: with nothing saved, that is only the default.
fn light_the_keys(color: Rgb, cx: &mut App) {
    AppState::apply(cx, |state| {
        let mut next = state.lighting();
        next.enabled = true;
        next.color = color;
        if !next.effect.uses_color() {
            next.effect = LightingEffect::Fixed;
        }
        state.commit_lighting(next)
    });
}

pub struct LightingPanel {
    brightness: CommitSlider<u8>,
    speed: CommitSlider<u8>,
    theme_select: Entity<SelectState<Vec<ThemeOption>>>,
    effect_select: Entity<SelectState<Vec<EffectOption>>>,
    /// The picker behind the custom-color control.
    picker: Entity<ColorPickerState>,
    /// The edit in that picker. Only [`Self::picker_reported`] moves it.
    edit: PickerEdit,
    _state_obs: Subscription,
    _picker_subscriptions: Vec<Subscription>,
    _select_subscriptions: [Subscription; 2],
}

impl LightingPanel {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let initial = AppState::try_read(cx).map_or(100, |s| s.lighting().brightness);
        // The slider drives the device only on release, to avoid streaming a
        // frame burst to the keyboard for every intermediate drag value.
        let brightness = CommitSlider::new(
            SliderRange::new(0, 100).step(5.),
            initial,
            cx,
            |_, pct, cx| {
                AppState::apply(cx, |state| {
                    let mut lighting = state.lighting();
                    lighting.enabled = true;
                    lighting.brightness = pct;
                    state.commit_lighting(lighting)
                });
            },
        );
        let speed = CommitSlider::new(
            SliderRange::new(1, 100).step(1.),
            AppState::try_read(cx).map_or(50, |s| s.lighting().speed),
            cx,
            |_, speed, cx| {
                AppState::apply(cx, |state| {
                    let mut lighting = state.lighting();
                    lighting.enabled = true;
                    lighting.speed = speed;
                    state.commit_lighting(lighting)
                });
            },
        );
        let theme_select = cx.new(|cx| {
            SelectState::new(
                THEMES.iter().map(ThemeOption).collect::<Vec<_>>(),
                None,
                window,
                cx,
            )
        });
        let effect_select = cx.new(|cx| {
            SelectState::new(
                EFFECTS.into_iter().map(EffectOption).collect::<Vec<_>>(),
                None,
                window,
                cx,
            )
        });
        let select_subscriptions = [
            cx.subscribe(
                &theme_select,
                |_, _, event: &SelectEvent<Vec<ThemeOption>>, cx| {
                    if let SelectEvent::Confirm(Some(name)) = event
                        && let Some(theme) = THEMES.iter().find(|theme| theme.name == *name)
                    {
                        pick_theme(theme, cx);
                    }
                },
            ),
            cx.subscribe(
                &effect_select,
                |_, _, event: &SelectEvent<Vec<EffectOption>>, cx| {
                    if let SelectEvent::Confirm(Some(effect)) = event {
                        pick_effect(*effect, cx);
                    }
                },
            ),
        ];
        let state_obs =
            AppState::repaint_on(cx, |event| matches!(event, StateEvent::LightingChanged(_)));
        let picker = cx.new(|cx| ColorPickerState::new(window, cx));
        let (hex_input, sliders) = {
            let picker = picker.read(cx);
            (picker.hex_input().clone(), picker.sliders().clone())
        };
        let hex_focus = hex_input.read(cx).focus_handle(cx);
        let mut subscriptions = vec![
            cx.subscribe(&picker, |this, _, event: &ColorPickerEvent, cx| {
                if let ColorPickerEvent::Change(Some(color)) = event {
                    this.picker_reported(PickerReport::Changed(rgb_of(*color)), cx);
                }
            }),
            // Opening and closing only notify.
            cx.observe(&picker, |this, picker, cx| {
                let shown = picker.read(cx).displayed_color().map(rgb_of);
                this.picker_reported(PickerReport::Notified { shown }, cx);
            }),
            // Only a typed edit changes the field; the picker writes it
            // without an event.
            cx.subscribe(&hex_input, |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.picker_reported(PickerReport::Typed, cx);
                }
            }),
            cx.on_blur(&hex_focus, window, |this, _, cx| {
                let shown = this.picker.read(cx).displayed_color().map(rgb_of);
                this.picker_reported(PickerReport::FieldLeft { shown }, cx);
            }),
        ];
        for slider in [
            sliders.hue(),
            sliders.saturation(),
            sliders.lightness(),
            sliders.alpha(),
        ] {
            // Each drag step already moved the picker's color, so it holds
            // the released one.
            subscriptions.push(cx.subscribe(slider, |this, _, event: &SliderEvent, cx| {
                if let SliderEvent::Release(_) = event
                    && let Some(color) = this.picker.read(cx).value()
                {
                    this.picker_reported(PickerReport::Released(rgb_of(color)), cx);
                }
            }));
        }
        Self {
            brightness,
            speed,
            theme_select,
            effect_select,
            picker,
            edit: PickerEdit::Closed,
            _state_obs: state_obs,
            _picker_subscriptions: subscriptions,
            _select_subscriptions: select_subscriptions,
        }
    }

    /// Move the picker edit on a picker report, and write what it settles.
    fn picker_reported(&mut self, report: PickerReport, cx: &mut Context<Self>) {
        let open = self.picker.read(cx).is_open();
        let current = AppState::try_read(cx)
            .and_then(AppState::current_record)
            .map(DeviceRecord::record_key);
        let (edit, write) =
            std::mem::replace(&mut self.edit, PickerEdit::Closed).next(open, &current, report);
        self.edit = edit;
        if let Some(color) = write {
            light_the_keys(color, cx);
        }
    }

    /// Make the menus show `lighting`'s theme and effect. Called from render,
    /// so it writes only to a menu showing something else: a write notifies,
    /// and rewriting an unchanged menu every frame would repaint forever.
    fn show_choices(&self, lighting: &Lighting, window: &mut Window, cx: &mut Context<Self>) {
        let effect = lighting.effect;
        if self.effect_select.read(cx).selected_value() != Some(&effect) {
            self.effect_select.update(cx, |select, cx| {
                select.set_selected_value(&effect, window, cx);
            });
        }
        let theme = theme_of(lighting).map(|theme| theme.name);
        if self.theme_select.read(cx).selected_value() != theme.as_ref() {
            self.theme_select.update(cx, |select, cx| match theme {
                Some(name) => select.set_selected_value(&name, window, cx),
                None => select.set_selected_index(None, window, cx),
            });
        }
    }

    /// The custom-color control: the picker's trigger in a swatch-sized ring.
    /// It shows the current color when that is none of the presets, and a
    /// palette icon otherwise.
    fn custom_control(
        &self,
        current: &Lighting,
        pal: Palette,
        window: &Window,
        cx: &App,
    ) -> impl IntoElement {
        let custom = custom_color(current);
        // The trigger is the picker's own focus target, so the ring it shares
        // with the swatches goes on this frame, under the same keyboard-only
        // rule as `focus_visible`.
        let focus_visible = self.picker.read(cx).focus_handle(cx).is_focused(window)
            && window.last_input_was_keyboard();
        let label = match custom {
            Some(color) => format!("{} #{:06X}", tr!("lighting.custom_color"), color.packed()),
            None => tr!("lighting.custom_color").to_string(),
        };
        let outer = SWATCH_RING + SWATCH_RING_GAP;
        div()
            .debug_selector(|| "lighting-custom-color".into())
            .flex()
            .items_center()
            .justify_center()
            .size(px(SWATCH + 2. * outer))
            .p(px(SWATCH_RING_GAP))
            .rounded(pal.control_radius + px(outer))
            .border(px(SWATCH_RING))
            .border_color(if custom.is_some() {
                theme::accent()
            } else {
                gpui::transparent_black()
            })
            .when(focus_visible, |frame| frame.focus_ring(pal))
            .child(
                ColorPicker::new(&self.picker)
                    .with_size(Size::Size(px(SWATCH)))
                    .featured_colors(
                        PALETTE
                            .iter()
                            .map(|color| Hsla::from(rgb(color.packed())))
                            .collect(),
                    )
                    .accessibility_label(label)
                    .when(custom.is_none(), |picker| picker.icon(IconName::Palette)),
            )
    }
}

impl Render for LightingPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pal = theme::palette(cx);
        let lighting = AppState::try_read(cx).map_or_else(Default::default, AppState::lighting);

        // Pull the slider thumb to the active device's brightness whenever it
        // changed in `AppState` (device switch / external edit), without
        // disturbing an in-progress drag.
        self.brightness.sync(lighting.brightness, window, cx);
        self.speed.sync(lighting.speed, window, cx);
        self.show_choices(&lighting, window, cx);

        // Keep the closed picker on the device's color, so it opens there
        // after a device switch or a preset pick.
        let color = Hsla::from(rgb(lighting.color.packed()));
        let picker = self.picker.read(cx);
        if !picker.is_open() && picker.value() != Some(color) {
            self.picker
                .update(cx, |picker, cx| picker.set_value(color, window, cx));
        }

        let swatches: Vec<_> = PALETTE
            .iter()
            .map(|&color| swatch(color, &lighting, pal))
            .collect();
        let custom = self.custom_control(&lighting, pal, window, cx);

        let field = |label: SharedString, select: AnyElement| {
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_1()
                .child(
                    div()
                        .text_caption()
                        .text_color(pal.text_muted)
                        .child(label),
                )
                // A select's root fills its parent, so give it a control's height.
                .child(
                    div()
                        .w_full()
                        .h(px(theme::CONTROL_H))
                        .child(select),
                )
        };

        v_flex()
            .gap_3()
            .w_full()
            // The tab and the card already say "Lighting"; the row names what
            // the switch does to the keyboard instead.
            .child(toggle_row(
                "light-row",
                pal,
                tr!("device.light_the_keys"),
                tr!("lighting.keyboard_lighting_description"),
                Toggle::new("light-toggle")
                    .selected(lighting.enabled)
                    .on_change(|enabled, _window, cx| {
                        AppState::apply(cx, |state| {
                            let mut next = state.lighting();
                            next.enabled = *enabled;
                            state.commit_lighting(next)
                        });
                    }),
            ))
            .child(
                h_flex()
                    .gap_3()
                    .items_start()
                    .child(field(
                        tr!("lighting.theme"),
                        control_select(&self.theme_select)
                            .placeholder(tr!("lighting.theme_custom"))
                            .accessibility_label(tr!("lighting.theme"))
                            .into_any_element(),
                    ))
                    .child(field(
                        tr!("lighting.effect"),
                        control_select(&self.effect_select)
                            .accessibility_label(tr!("lighting.effect"))
                            .into_any_element(),
                    )),
            )
            // The rings' clear gaps already space the faces; a full gap on top
            // would spread the row.
            .child(
                h_flex()
                    .gap_1()
                    .flex_wrap()
                    .children(swatches)
                    .child(custom),
            )
            .when(lighting.effect.has_speed(), |panel| {
                panel.child(
                    SliderRow::new(
                        tr!("lighting.speed"),
                        Slider::new(self.speed.slider()).horizontal(),
                    )
                    .value(format!("{}%", self.speed.shown(lighting.speed)), ["100%"]),
                )
            })
            .child(
                SliderRow::new(
                    tr!("camera.brightness"),
                    Slider::new(self.brightness.slider()).horizontal(),
                )
                .value(
                    format!("{}%", self.brightness.shown(lighting.brightness)),
                    ["100%"],
                ),
            )
            .child(toggle_row(
                "claude-theme-row",
                pal,
                tr!("lighting.claude_code"),
                tr!("lighting.claude_code_description"),
                Toggle::new("claude-theme-toggle")
                    .selected(lighting.enabled && lighting.theme == LightingTheme::Claude)
                    .on_change(|on, _window, cx| {
                        AppState::apply(cx, |state| {
                            let mut next = state.lighting();
                            if *on {
                                next.enabled = true;
                                next.theme = LightingTheme::Claude;
                            } else {
                                next.theme = LightingTheme::Fixed;
                            }
                            state.commit_lighting(next)
                        });
                    }),
            ))
    }
}

/// One color swatch. Clicking it turns lighting on and sets that color.
///
/// The selection ring sits a gap outside the colour, the way the keypad's
/// photo keys are ringed: a ring drawn on the swatch's own edge vanishes
/// against a blue or indigo swatch. The ring also shows, muted, under the
/// pointer, so the swatches read as pressable before one is pressed.
fn swatch(color: Rgb, current: &Lighting, pal: Palette) -> impl IntoElement {
    let selected = shows_its_color(current) && current.color == color;
    let outer = SWATCH_RING + SWATCH_RING_GAP;
    BaseButton::new(("light-swatch", color.packed()))
        .role(Role::RadioButton)
        .selected(selected)
        .accessibility_label(format!(
            "{} #{:06X}",
            tr!("device.lighting"),
            color.packed()
        ))
        .aria_toggled(if selected {
            Toggled::True
        } else {
            Toggled::False
        })
        .aria_selected(selected)
        .size(px(SWATCH + 2. * outer))
        .p(px(SWATCH_RING_GAP))
        // The ring follows the swatch's corner, one gap further out.
        .rounded(pal.control_radius + px(outer))
        .border(px(SWATCH_RING))
        .border_color(if selected {
            theme::accent()
        } else {
            gpui::transparent_black()
        })
        .hover(move |style| {
            style.border_color(if selected {
                theme::accent()
            } else {
                pal.text_muted
            })
        })
        .cursor_pointer()
        .focus_visible(move |style| style.focus_ring(pal))
        .child(
            // The hairline keeps a white or pale swatch visible on the card.
            div()
                .size_full()
                .rounded(pal.control_radius)
                .border_1()
                .border_color(pal.border)
                .bg(rgb(color.packed())),
        )
        .on_click(move |_event, _window, cx| light_the_keys(color, cx))
}

#[cfg(test)]
mod tests;
