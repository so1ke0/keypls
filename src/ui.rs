use crate::{
    Res, setup,
    storage::{self, MODES, Request},
};
use eframe::egui::*;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Duration,
};
use zeroize::{Zeroize, Zeroizing};

#[cfg(target_os = "macos")]
fn desktop() -> bool {
    #[link(name = "ApplicationServices", kind = "framework")]
    unsafe extern "C" {
        fn CGSessionCopyCurrentDictionary() -> *const std::ffi::c_void;
    }
    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFRelease(value: *const std::ffi::c_void);
    }
    unsafe {
        let session = CGSessionCopyCurrentDictionary();
        if session.is_null() {
            return false;
        }
        CFRelease(session);
        true
    }
}
#[cfg(windows)]
use crate::win::desktop;
#[cfg(target_os = "linux")]
fn desktop() -> bool {
    ["DISPLAY", "WAYLAND_DISPLAY", "WAYLAND_SOCKET"]
        .iter()
        .any(|name| std::env::var_os(name).is_some_and(|v| !v.is_empty()))
}

fn icon() -> IconData {
    let mut rgba = Vec::with_capacity(64 * 64 * 4);
    for y in -32i32..32 {
        for x in -32i32..32 {
            let d = (x + 10).pow(2) + y.pow(2);
            let key = (30..=130).contains(&d)
                || ((0..=21).contains(&x) && y.abs() <= 2)
                || (y > 0 && y <= 10 && ((x - 10).abs() <= 2 || (x - 19).abs() <= 2));
            let corner = (x.abs() - 14).max(0).pow(2) + (y.abs() - 14).max(0).pow(2) > 18 * 18;
            rgba.extend_from_slice(if key {
                &[9, 44, 39, 255]
            } else if corner {
                &[0; 4]
            } else {
                &[98, 223, 186, 255]
            });
        }
    }
    IconData {
        rgba,
        width: 64,
        height: 64,
    }
}
fn launch(title: &str, height: f32, app: Box<dyn eframe::App>) -> Res<()> {
    if !desktop() {
        return Err("gui_unavailable");
    }
    let options = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_inner_size([536., height])
            .with_min_inner_size([420., 350.])
            .with_icon(icon())
            .with_app_id("KeyPls"),
        centered: true,
        run_and_return: true,
        persist_window: false,
        ..Default::default()
    };
    eframe::run_native(
        title,
        options,
        Box::new(move |cc| {
            for theme in [Theme::Light, Theme::Dark] {
                let dark = theme == Theme::Dark;
                let mut style = (*cc.egui_ctx.style_of(theme)).clone();
                let v = &mut style.visuals;
                v.panel_fill = if dark { rgb(0x111920) } else { rgb(0xf4f7f8) };
                v.extreme_bg_color = if dark { rgb(0x0a1117) } else { Color32::WHITE };
                v.widgets.inactive.bg_fill = if dark { rgb(0x25323e) } else { rgb(0xe3eaee) };
                v.widgets.inactive.weak_bg_fill = v.widgets.inactive.bg_fill;
                v.widgets.inactive.fg_stroke.color =
                    if dark { rgb(0xe7eff5) } else { rgb(0x182932) };
                v.widgets.noninteractive.fg_stroke.color = v.widgets.inactive.fg_stroke.color;
                v.selection.bg_fill = rgb(0x137565);
                v.selection.stroke =
                    Stroke::new(1.0_f32, if dark { rgb(0x6ce3c2) } else { Color32::WHITE });
                v.text_cursor.stroke.color = if dark { rgb(0x6ce3c2) } else { rgb(0x126856) };
                for w in [
                    &mut v.widgets.active,
                    &mut v.widgets.inactive,
                    &mut v.widgets.hovered,
                    &mut v.widgets.open,
                    &mut v.widgets.noninteractive,
                ] {
                    w.corner_radius = CornerRadius::same(7)
                }
                style.spacing.item_spacing = vec2(10., 7.);
                style.spacing.interact_size.y = 30.;
                style.spacing.button_padding = vec2(12., 6.);
                style
                    .text_styles
                    .insert(TextStyle::Body, FontId::proportional(15.));
                style
                    .text_styles
                    .insert(TextStyle::Button, FontId::proportional(15.));
                cc.egui_ctx.set_style_of(theme, style);
            }
            Ok(app)
        }),
    )
    .map_err(|_| "gui_unavailable")
}
fn rgb(n: u32) -> Color32 {
    Color32::from_rgb((n >> 16) as u8, (n >> 8) as u8, n as u8)
}
fn accent(ui: &Ui) -> Color32 {
    if ui.visuals().dark_mode {
        rgb(0x70e3c3)
    } else {
        rgb(0x006858)
    }
}
fn muted(ui: &Ui) -> Color32 {
    if ui.visuals().dark_mode {
        rgb(0xa7b7c5)
    } else {
        rgb(0x506575)
    }
}
fn warn(ui: &Ui) -> Color32 {
    if ui.visuals().dark_mode {
        rgb(0xffca85)
    } else {
        rgb(0x92430a)
    }
}
fn close(ctx: &Context) {
    ctx.send_viewport_cmd(ViewportCommand::Close)
}
fn shell(ctx: &Context, title: &str, body: impl FnOnce(&mut Ui)) {
    CentralPanel::default()
        .frame(Frame::central_panel(&ctx.style()).inner_margin(22))
        .show(ctx, |ui| {
            ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let (rect, _) = ui.allocate_exact_size(vec2(32., 32.), Sense::hover());
                        let p = ui.painter();
                        let a = rect.center();
                        p.rect_filled(rect, 10., rgb(0x62dfba));
                        let stroke = Stroke::new(2.5_f32, rgb(0x092c27));
                        p.circle_stroke(a + vec2(-5., 0.), 4.3, stroke);
                        p.line_segment([a, a + vec2(10., 0.)], stroke);
                        for x in [5., 9.] {
                            p.line_segment([a + vec2(x, 0.), a + vec2(x, 4.)], stroke);
                        }
                        ui.label(RichText::new("KeyPls").size(21.).strong());
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(RichText::new(title).size(14.).color(muted(ui)));
                        });
                    });
                    ui.add_space(5.);
                    body(ui)
                });
        });
}
fn note(ui: &mut Ui, text: &str, color: Color32) {
    ui.label(RichText::new(text).size(14.).color(color));
}
fn path(ui: &mut Ui, text: &str) {
    ui.add(Label::new(RichText::new(text).monospace().size(13.).color(muted(ui))).truncate())
        .on_hover_text(text);
}
fn primary(ui: &mut Ui, text: &str) -> bool {
    ui.add_sized(
        [178., 38.],
        Button::new(RichText::new(text).color(rgb(0x082b25)).strong())
            .fill(rgb(0x62dfba))
            .corner_radius(9.),
    )
    .clicked()
}

struct Installer {
    clients: [setup::Client; 3],
    selected: [bool; 3],
    status: [Option<Res<()>>; 3],
    exe: String,
    copied: bool,
}
pub fn setup() {
    let result = (|| {
        let clients = setup::clients()?;
        let selected = clients.each_ref().map(|c| c.detected);
        let installer = Installer {
            clients,
            selected,
            status: [None; 3],
            exe: setup::exe()?,
            copied: false,
        };
        launch("KeyPls · Подключение", 486., Box::new(installer))
    })();
    if result.is_err() {
        std::process::exit(1)
    }
}
impl eframe::App for Installer {
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            close(ctx);
            return;
        }
        shell(ctx, "Настройка MCP", |ui| {
            ui.label(RichText::new("Подключение к клиентам").size(24.).strong());
            note(
                ui,
                "Выберите приложения для текущего пользователя.",
                muted(ui),
            );
            ui.add_space(2.);
            for (i, c) in self.clients.iter().enumerate() {
                Frame::new()
                    .fill(ui.visuals().extreme_bg_color)
                    .corner_radius(10.)
                    .inner_margin(Margin::symmetric(13, 6))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing.y = 1.;
                        ui.horizontal(|ui| {
                            if ui
                                .checkbox(
                                    &mut self.selected[i],
                                    RichText::new(c.title).strong().size(16.),
                                )
                                .changed()
                            {
                                self.status[i] = None;
                            }
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                match self.status[i] {
                                    Some(Ok(())) => note(ui, "Подключён", accent(ui)),
                                    Some(Err(e)) => note(ui, e, warn(ui)),
                                    None if c.detected => note(ui, "Обнаружен", accent(ui)),
                                    None => note(ui, "Не обнаружен", muted(ui)),
                                }
                            });
                        });
                        path(ui, &c.path.display().to_string());
                    });
            }
            ui.add_space(2.);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Вручную · stdio").strong());
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .button(if self.copied {
                            "JSON скопирован"
                        } else {
                            "Копировать JSON"
                        })
                        .clicked()
                    {
                        ctx.copy_text(setup::manual(&self.exe));
                        self.copied = true;
                    }
                });
            });
            path(ui, &format!("\"{}\" --mcp", self.exe));
            ui.separator();
            note(
                ui,
                "После подключения перезапустите клиент. Оставьте KeyPls в этой папке.",
                muted(ui),
            );
            ui.add_space(3.);
            ui.horizontal(|ui| {
                if ui.add_sized([116., 38.], Button::new("Закрыть")).clicked() {
                    close(ctx)
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add_enabled_ui(self.selected.contains(&true), |ui| {
                        if primary(ui, "Подключить") {
                            for (i, c) in self.clients.iter().enumerate() {
                                if self.selected[i] {
                                    self.status[i] = Some(setup::install(c, &self.exe))
                                }
                            }
                        }
                    });
                });
            });
        })
    }
}

struct Prompt {
    req: Request,
    cancelled: Arc<AtomicBool>,
    result: mpsc::Sender<Res<serde_json::Value>>,
    value: Zeroizing<String>,
    focus: bool,
    show: bool,
    confirm: bool,
    hint: &'static str,
    message: &'static str,
}
pub fn prompt(req: Request, cancelled: Arc<AtomicBool>) -> Res<serde_json::Value> {
    if cancelled.load(Ordering::Acquire) {
        return Err("cancelled");
    }
    let (result, rx) = mpsc::channel();
    let hint = req.hint();
    let app = Prompt {
        req,
        cancelled,
        result,
        value: Zeroizing::new(String::with_capacity(131072)),
        focus: true,
        show: false,
        confirm: false,
        hint,
        message: "",
    };
    launch("KeyPls · Запрос секрета", 500., Box::new(app))?;
    rx.try_recv().unwrap_or(Err("cancelled"))
}
impl Prompt {
    fn save(&mut self, ctx: &Context) {
        if self.cancelled.load(Ordering::Acquire) {
            close(ctx);
            return;
        }
        match self.req.save(&self.value, self.confirm) {
            Err("overwrite_required") => {
                self.confirm = true;
                self.message = "Секрет уже существует. Заменить сохранённое значение?";
            }
            Err("invalid_value") => {
                self.focus = true;
                self.message = "Введите значение в одну строку без управляющих символов."
            }
            Err("value_too_long") => self.message = "Значение слишком длинное для этого хранилища.",
            Err("unsupported_dotenv_value") => {
                self.message =
                    r"В .env не поддерживаются символы '  \  $. Выберите другое хранилище."
            }
            outcome => {
                self.value.zeroize();
                let _ = self.result.send(outcome.map(|_| self.req.result()));
                close(ctx);
            }
        }
    }
}
impl eframe::App for Prompt {
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        ctx.request_repaint_after(Duration::from_millis(100));
        if self.cancelled.load(Ordering::Acquire)
            || ctx.input(|i| i.viewport().close_requested() || i.key_pressed(Key::Escape))
        {
            self.value.zeroize();
            close(ctx);
            return;
        }
        // Single-line TextEdit normally converts pasted newlines to spaces.
        // Reject the whole paste instead of changing a credential silently.
        let mut rejected = false;
        ctx.input_mut(|i| {
            i.events.retain_mut(|event| {
                if let Event::Paste(text) = event
                    && (text.len() > 131064 || text.chars().any(char::is_control))
                {
                    text.zeroize();
                    rejected = true;
                    return false;
                }
                true
            })
        });
        if rejected {
            self.value.zeroize();
            self.confirm = false;
            self.focus = true;
            self.message = "Вставьте одно значение без переносов строк, до 32 766 символов.";
        }
        let enter = ctx.input(|i| {
            i.events.iter().any(|e| {
                matches!(
                    e,
                    Event::Key {
                        key: Key::Enter,
                        pressed: true,
                        repeat: false,
                        ..
                    }
                )
            })
        });
        let mut submit = false;
        let mut cancel = false;
        shell(ctx, "Запрос секрета", |ui| {
            ui.add(
                Label::new(RichText::new(&self.req.name).monospace().size(21.).strong()).truncate(),
            )
            .on_hover_text(&self.req.name);
            let caller = if self.req.client.trim().is_empty() {
                "MCP-клиент"
            } else {
                &self.req.client
            };
            ui.add(Label::new(RichText::new(caller).color(accent(ui))).truncate())
                .on_hover_text(caller);
            path(ui, &self.req.project.display().to_string());
            ScrollArea::vertical()
                .id_salt("reason")
                .max_height(52.)
                .show(ui, |ui| {
                    ui.label(&self.req.reason);
                });
            ui.add_space(4.);
            ui.label(RichText::new("Значение секрета").strong());
            ui.horizontal(|ui| {
                let id = ui.make_persistent_id("value");
                if self.focus {
                    ui.memory_mut(|m| m.request_focus(id));
                    self.focus = false;
                }
                let field = ui.add_sized(
                    [ui.available_width() - 112., 38.],
                    TextEdit::singleline(&mut *self.value)
                        .id(id)
                        .password(!self.show)
                        .margin(Margin::symmetric(10, 8))
                        .hint_text(if cfg!(target_os = "macos") {
                            "Вставьте ключ   ·   Cmd + V"
                        } else {
                            "Вставьте ключ   ·   Ctrl + V"
                        }),
                );
                if field.changed() {
                    self.confirm = false;
                    self.message = "";
                }
                if enter && (field.has_focus() || field.lost_focus()) {
                    submit = true;
                }
                if ui
                    .add_sized(
                        [102., 38.],
                        Button::new(if self.show {
                            "Скрыть"
                        } else {
                            "Показать"
                        }),
                    )
                    .clicked()
                {
                    self.show = !self.show;
                    self.focus = true;
                }
            });
            ui.add_space(3.);
            ui.label(RichText::new("Где сохранить").strong());
            let old = self.req.mode;
            ui.spacing_mut().interact_size.y = 35.;
            ComboBox::from_id_salt("storage")
                .width(ui.available_width())
                .selected_text(storage::label(old))
                .show_ui(ui, |ui| {
                    for &mode in MODES {
                        ui.selectable_value(&mut self.req.mode, mode, storage::label(mode));
                    }
                });
            if old != self.req.mode {
                self.hint = self.req.hint();
                self.message = "";
                self.confirm = false;
                self.focus = true;
                submit = false;
            }
            path(ui, &self.req.target());
            note(
                ui,
                self.hint,
                if self.req.mode == storage::SYSTEM {
                    muted(ui)
                } else {
                    warn(ui)
                },
            );
            ui.add_space(4.);
            ui.separator();
            if self.message.is_empty() {
                note(
                    ui,
                    "Агент получит только имя и место сохранения.",
                    accent(ui),
                )
            } else {
                note(ui, self.message, warn(ui))
            }
            ui.add_space(3.);
            ui.horizontal(|ui| {
                cancel = ui.add_sized([116., 38.], Button::new("Отмена")).clicked();
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    submit |= primary(
                        ui,
                        if self.confirm {
                            "Заменить"
                        } else {
                            "Сохранить"
                        },
                    );
                });
            });
        });
        ctx.input_mut(|i| {
            for event in &mut i.events {
                if let Event::Paste(text) | Event::Text(text) = event {
                    text.zeroize()
                }
            }
        });
        if cancel {
            self.value.zeroize();
            close(ctx)
        } else if submit && !rejected {
            self.save(ctx)
        }
    }
}
