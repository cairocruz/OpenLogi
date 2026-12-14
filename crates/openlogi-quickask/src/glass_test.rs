//! `openlogi-quickask --glass-test`: one small window per way of putting
//! glass behind a window, side by side and lettered, so a single screenshot
//! on a real Windows desktop shows which ones work there. Escape in any of
//! them closes all.

use gpui::{
    App, AppContext as _, Context, Hsla, InteractiveElement as _, IntoElement, KeyDownEvent,
    ParentElement as _, Render, SharedString, Styled as _, Window, WindowBackgroundAppearance, div,
    hsla, px,
};

use crate::platform::{self, Backdrop, Chrome};

/// How one test window asks for its glass.
#[derive(Clone, Copy)]
enum Extra {
    None,
    Chrome(Chrome),
    /// The `window-vibrancy` crate Tauri uses.
    VibrancyAcrylic,
    VibrancyMica,
    VibrancyBlur,
}

struct Variant {
    letter: &'static str,
    what: &'static str,
    background: WindowBackgroundAppearance,
    extra: Extra,
    /// Opacity of the dark fill the panel paints over the backdrop.
    fill: f32,
}

fn variants() -> Vec<Variant> {
    let acrylic = |extend_frame| {
        Extra::Chrome(Chrome {
            backdrop: Some(Backdrop::Acrylic),
            extend_frame,
        })
    };
    vec![
        Variant {
            letter: "A",
            what: "Desfoque do kit (1ª tentativa)",
            background: WindowBackgroundAppearance::Blurred,
            extra: Extra::None,
            fill: 0.48,
        },
        Variant {
            letter: "B",
            what: "Acrílico do Windows 11 (2ª tentativa)",
            background: WindowBackgroundAppearance::Transparent,
            extra: acrylic(true),
            fill: 0.48,
        },
        Variant {
            letter: "C",
            what: "Acrílico do Windows 11, sem escurecer",
            background: WindowBackgroundAppearance::Transparent,
            extra: acrylic(true),
            fill: 0.0,
        },
        Variant {
            letter: "D",
            what: "Acrílico sem estender a moldura",
            background: WindowBackgroundAppearance::Transparent,
            extra: acrylic(false),
            fill: 0.3,
        },
        Variant {
            letter: "E",
            what: "Mica do Windows 11",
            background: WindowBackgroundAppearance::Transparent,
            extra: Extra::Chrome(Chrome {
                backdrop: Some(Backdrop::Mica),
                extend_frame: true,
            }),
            fill: 0.3,
        },
        Variant {
            letter: "F",
            what: "Mica Alt do Windows 11",
            background: WindowBackgroundAppearance::Transparent,
            extra: Extra::Chrome(Chrome {
                backdrop: Some(Backdrop::MicaAlt),
                extend_frame: true,
            }),
            fill: 0.3,
        },
        Variant {
            letter: "G",
            what: "Mica do próprio kit",
            background: WindowBackgroundAppearance::MicaBackdrop,
            extra: Extra::None,
            fill: 0.3,
        },
        Variant {
            letter: "H",
            what: "window-vibrancy: acrílico (Tauri)",
            background: WindowBackgroundAppearance::Transparent,
            extra: Extra::VibrancyAcrylic,
            fill: 0.3,
        },
        Variant {
            letter: "I",
            what: "window-vibrancy: mica (Tauri)",
            background: WindowBackgroundAppearance::Transparent,
            extra: Extra::VibrancyMica,
            fill: 0.3,
        },
        Variant {
            letter: "J",
            what: "window-vibrancy: desfoque antigo",
            background: WindowBackgroundAppearance::Transparent,
            extra: Extra::VibrancyBlur,
            fill: 0.3,
        },
        Variant {
            letter: "K",
            what: "Só transparente, sem desfoque",
            background: WindowBackgroundAppearance::Transparent,
            extra: Extra::None,
            fill: 0.48,
        },
    ]
}

struct Sample {
    letter: SharedString,
    what: SharedString,
    note: SharedString,
    fill: Hsla,
}

impl Render for Sample {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("sample")
            .size_full()
            .flex()
            .items_center()
            .gap_4()
            .px_5()
            .bg(self.fill)
            .rounded(px(8.0))
            .text_color(hsla(0.0, 0.0, 1.0, 0.95))
            .on_key_down(|event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    cx.quit();
                }
            })
            .child(div().text_3xl().child(self.letter.clone()))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(div().text_base().child(self.what.clone()))
                    .child(
                        div()
                            .text_xs()
                            .text_color(hsla(0.0, 0.0, 1.0, 0.6))
                            .child(self.note.clone()),
                    ),
            )
    }
}

fn apply_extra(window: &Window, extra: Extra) {
    let result = match extra {
        Extra::None => Ok(()),
        Extra::Chrome(chrome) => {
            platform::apply(window, chrome);
            Ok(())
        }
        Extra::VibrancyAcrylic => vibrancy_acrylic(window),
        Extra::VibrancyMica => vibrancy_mica(window),
        Extra::VibrancyBlur => vibrancy_blur(window),
    };
    if let Err(error) = result {
        tracing::warn!(%error, "window-vibrancy refused");
    }
}

#[cfg(target_os = "windows")]
fn vibrancy_acrylic(window: &Window) -> Result<(), String> {
    window_vibrancy::apply_acrylic(window, Some((18, 18, 18, 125))).map_err(|e| e.to_string())
}
#[cfg(target_os = "windows")]
fn vibrancy_mica(window: &Window) -> Result<(), String> {
    window_vibrancy::apply_mica(window, Some(true)).map_err(|e| e.to_string())
}
#[cfg(target_os = "windows")]
fn vibrancy_blur(window: &Window) -> Result<(), String> {
    window_vibrancy::apply_blur(window, Some((18, 18, 18, 125))).map_err(|e| e.to_string())
}
#[cfg(not(target_os = "windows"))]
fn vibrancy_acrylic(_window: &Window) -> Result<(), String> {
    Err("Windows only".into())
}
#[cfg(not(target_os = "windows"))]
fn vibrancy_mica(_window: &Window) -> Result<(), String> {
    Err("Windows only".into())
}
#[cfg(not(target_os = "windows"))]
fn vibrancy_blur(_window: &Window) -> Result<(), String> {
    Err("Windows only".into())
}

/// Open every test window in a grid on the primary display.
pub fn open(cx: &mut App) {
    let note: SharedString = match platform::transparency_enabled() {
        Some(true) => "Efeitos de transparência do Windows: LIGADOS".into(),
        Some(false) => "Efeitos de transparência do Windows: DESLIGADOS".into(),
        None => "Efeitos de transparência do Windows: não consegui ler".into(),
    };
    let (width, height, gap) = (px(460.0), px(96.0), px(16.0));
    let origin = cx.primary_display().map_or_else(
        || gpui::point(px(40.0), px(40.0)),
        |display| display.bounds().origin + gpui::point(px(40.0), px(40.0)),
    );
    for (index, variant) in variants().into_iter().enumerate() {
        let (column, row) = (index % 3, index / 3);
        #[expect(clippy::cast_precision_loss, reason = "a handful of grid cells")]
        let at = origin + gpui::point((width + gap) * column as f32, (height + gap) * row as f32);
        let options = gpui::WindowOptions {
            window_bounds: Some(gpui::WindowBounds::Windowed(gpui::Bounds::new(
                at,
                gpui::size(width, height),
            ))),
            titlebar: None,
            focus: index == 0,
            show: true,
            is_resizable: false,
            is_minimizable: false,
            window_background: variant.background,
            ..gpui::WindowOptions::default()
        };
        let note = note.clone();
        let opened = cx.open_window(options, move |window, cx| {
            platform::apply(
                window,
                Chrome {
                    backdrop: None,
                    extend_frame: false,
                },
            );
            apply_extra(window, variant.extra);
            cx.new(|_| Sample {
                letter: variant.letter.into(),
                what: variant.what.into(),
                note,
                fill: hsla(240.0 / 360.0, 0.10, 0.12, variant.fill),
            })
        });
        if let Err(error) = opened {
            tracing::warn!(%error, letter = variant.letter, "could not open a test window");
        }
    }
}
