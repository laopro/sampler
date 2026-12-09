//! Interfaz: menús, paneles acomodables, biblioteca, propiedades y ventanas.
use std::path::PathBuf;
use std::time::Duration;

use eframe::egui::{self, Align, Align2, Button, Color32, Frame, Key, Layout, Modifiers, RichText, Sense, Stroke, Ui, UiBuilder, pos2, vec2};

use crate::app::*;
use crate::audio::PlayMode;
use crate::model::*;

struct Viewer<'a> {
    app: &'a mut App,
}

impl egui_dock::TabViewer for Viewer<'_> {
    type Tab = Pane;
    fn title(&mut self, t: &mut Pane) -> egui::WidgetText {
        match t {
            Pane::Library => "📁 Biblioteca",
            Pane::Properties => "🎛 Propiedades del clip",
            Pane::Timeline => "🎞 Timeline",
        }
        .into()
    }
    fn ui(&mut self, ui: &mut Ui, t: &mut Pane) {
        let t0 = std::time::Instant::now();
        match t {
            Pane::Library => self.app.library_ui(ui),
            Pane::Properties => self.app.properties_ui(ui),
            Pane::Timeline => self.app.timeline_ui(ui),
        }
        crate::app::prof(match t { Pane::Library => "lib", Pane::Properties => "props", Pane::Timeline => "timeline" }, t0);
    }
    fn closeable(&mut self, _: &mut Pane) -> bool {
        false
    }
    fn scroll_bars(&self, t: &Pane) -> [bool; 2] {
        if matches!(t, Pane::Timeline) { [false, false] } else { [false, true] }
    }
}

impl App {
    pub fn dock_ui(&mut self, ctx: &egui::Context) {
        let mut dock = std::mem::replace(&mut self.dock, egui_dock::DockState::new(vec![]));
        egui::CentralPanel::default().frame(Frame::new().fill(ctx.style().visuals.panel_fill)).show(ctx, |ui| {
            let mut style = egui_dock::Style::from_egui(ui.style().as_ref());
            style.tab_bar.fill_tab_bar = true;
            egui_dock::DockArea::new(&mut dock)
                .style(style)
                .show_close_buttons(false)
                .show_add_buttons(false)
                .show_leaf_close_all_buttons(false)
                .show_leaf_collapse_buttons(false)
                .show_inside(ui, &mut Viewer { app: self });
        });
        self.dock = dock;
    }

    // ---------- barra superior ----------
    pub fn menu_bar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("menu").show(ctx, |ui| {
            egui::menu::bar(ui, |ui| {
                ui.menu_button("Archivo", |ui| {
                    if ui.button("🗋 Nuevo proyecto…").clicked() {
                        self.player.stop();
                        self.save_layout();
                        self.home = true;
                        ui.close_menu();
                    }
                    if ui.button("📂 Abrir proyecto…").clicked() {
                        ui.close_menu();
                        self.open_dialog();
                    }
                    if ui.button("💾 Guardar   (Ctrl+S)").clicked() {
                        ui.close_menu();
                        self.save();
                    }
                    if ui.button("💾 Guardar como…").clicked() {
                        ui.close_menu();
                        self.save_as();
                    }
                    let recents = self.recents();
                    ui.add_enabled_ui(!recents.is_empty(), |ui| {
                        ui.menu_button("🕘 Proyectos recientes", |ui| {
                            for p in &recents {
                                let name = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
                                let folder = p.parent().and_then(|d| d.file_name()).map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
                                if ui.button(format!("{folder} / {name}")).on_hover_text(p.display().to_string()).clicked() {
                                    ui.close_menu();
                                    self.load_project(p);
                                }
                            }
                        });
                    });
                    ui.separator();
                    if !self.home && ui.button("🔗 Importar desde enlace…").on_hover_text("Descarga de YouTube, TikTok… con yt-dlp").clicked() {
                        ui.close_menu();
                        self.show_link = true;
                    }
                    if !self.home && ui.button("⬇ Importar audio…").clicked() {
                        ui.close_menu();
                        self.import_dialog();
                    }
                    if !self.home && ui.button("📤 Exportar (WAV/MP3)…").clicked() {
                        ui.close_menu();
                        self.export();
                    }
                    if !self.home && ui.button("📤 Exportar región…   (I / O)").on_hover_text("Solo el tramo entre la entrada (I) y la salida (O)").clicked() {
                        ui.close_menu();
                        self.export_region();
                    }
                    ui.separator();
                    if ui.button("✖ Salir").clicked() {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                });
                if !self.home {
                ui.menu_button("Editar", |ui| {
                    let has = !self.selected_ids().is_empty();
                    if ui.button("⟲ Deshacer   (Ctrl+Z)").clicked() {
                        self.undo();
                        ui.close_menu();
                    }
                    if ui.add_enabled(!self.redo.is_empty(), Button::new("⟳ Rehacer   (Ctrl+Y)")).clicked() {
                        self.redo();
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui.add_enabled(has, Button::new("📋 Copiar   (Ctrl+C)")).clicked() {
                        self.copy_clip();
                        ui.close_menu();
                    }
                    if ui.add_enabled(has, Button::new("✂ Cortar   (Ctrl+X)")).clicked() {
                        self.cut_clip();
                        ui.close_menu();
                    }
                    if ui.add_enabled(!self.clipboard.is_empty(), Button::new("📌 Pegar en el cabezal   (Ctrl+V)")).clicked() {
                        self.paste_clip();
                        ui.close_menu();
                    }
                    if ui.add_enabled(self.selected_ids().len() > 1, Button::new("🔗 Unir clips   (Ctrl+J)")).clicked() {
                        self.join_clips();
                        ui.close_menu();
                    }
                    if ui.add_enabled(has, Button::new("⧉ Duplicar   (Ctrl+D)")).clicked() {
                        self.duplicate_clip();
                        ui.close_menu();
                    }
                    if ui.add_enabled(self.can_split(), Button::new("🔪 Dividir en el cabezal   (S)")).clicked() {
                        self.split_clip();
                        ui.close_menu();
                    }
                    if ui.add_enabled(has, Button::new("🗑 Eliminar   (Supr)")).clicked() {
                        self.delete_clip();
                        ui.close_menu();
                    }
                    if ui.add_enabled(has, Button::new("⇤ Eliminar y cerrar el hueco   (Mayús+Supr)")).clicked() {
                        self.ripple_delete();
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui.button("☑ Seleccionar todo   (Ctrl+A)").clicked() {
                        self.select_all();
                        ui.close_menu();
                    }
                });
                ui.menu_button("Ver", |ui| {
                    if ui.button("➕ Acercar").clicked() {
                        self.zoom = (self.zoom * 1.25).min(8.0);
                    }
                    if ui.button("➖ Alejar").clicked() {
                        self.zoom = (self.zoom / 1.25).max(0.01);
                    }
                    if ui.button("↔ Zoom 100 %").clicked() {
                        self.zoom = 1.0;
                        ui.close_menu();
                    }
                    ui.separator();
                    let mut eco = self.eco();
                    if ui
                        .checkbox(&mut eco, "⚡ Modo ahorro")
                        .on_hover_text("Para equipos modestos: la interfaz se dibuja a 15 cuadros por segundo al reproducir y sin suavizado de bordes. Se activa solo en equipos con 4 núcleos o menos o 4 GB de RAM o menos.")
                        .changed()
                    {
                        self.toggle_eco();
                    }
                    let mut snap = self.cfg.snap;
                    if ui.checkbox(&mut snap, "🧲 Imán   (N)").on_hover_text("Los clips se pegan a bordes y al cabezal").changed() {
                        self.toggle_snap();
                    }
                    ui.separator();
                    ui.label(RichText::new("Arrastra las pestañas de los paneles para acomodarlos").small().weak());
                    if ui.button("⟲ Restablecer diseño de paneles").clicked() {
                        self.dock = default_dock();
                        self.save_layout();
                        ui.close_menu();
                    }
                });
                ui.menu_button("Herramientas", |ui| {
                    if ui.button("🎤 Separar voz y música…").clicked() {
                        ui.close_menu();
                        self.open_separation(None);
                    }
                    if ui.add_enabled(
                        self.sel_lib.is_some(),
                        Button::new("✂ Recortar audio seleccionado…"),
                    ).clicked() {
                        if let Some(a) = self.sel_lib {
                            self.open_trim(a);
                        }
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui.add_enabled(!self.installing, Button::new("⬇ Instalar Demucs (Python)")).clicked() {
                        self.install_demucs();
                        ui.close_menu();
                    }
                });
                }
                ui.menu_button("Ayuda", |ui| {
                    if ui.button("❓ Gestos básicos").clicked() {
                        self.show_help = true;
                        ui.close_menu();
                    }
                    if ui.button("ℹ Acerca de").clicked() {
                        self.show_about = true;
                        ui.close_menu();
                    }
                });
                if self.home {
                    return;
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.add(primary_button("📤 Exportar")).on_hover_text("Exportar la mezcla del timeline a WAV o MP3").clicked() {
                        self.export();
                    }
                    if ui.add(Button::new("💾 Guardar").min_size(vec2(0.0, 26.0))).on_hover_text("Guardar proyecto (Ctrl+S)").clicked() {
                        self.save();
                    }
                });
            });
        });
    }

    // ---------- biblioteca ----------
    pub fn library_ui(&mut self, ui: &mut Ui) {
        ui.add_space(4.0);
        let hovering_files = ui.ctx().input(|i| !i.raw.hovered_files.is_empty());
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 56.0), Sense::click());
        let col = if hovering_files || resp.hovered() { ACCENT } else { Color32::from_gray(110) };
        if hovering_files || resp.hovered() {
            ui.painter().rect_filled(rect, 6.0, ACCENT.gamma_multiply(0.12));
        }
        let r = rect.shrink(1.0);
        let pts = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()];
        ui.painter().extend(egui::Shape::dashed_line(&pts, Stroke::new(1.5_f32, col), 6.0, 4.0));
        ui.painter()
            .text(
                rect.center(),
                Align2::CENTER_CENTER,
                "⬇ Suelta audios aquí\no haz clic para importar",
                egui::FontId::proportional(12.5),
                col,
            );
        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            self.import_dialog();
        }
        if ui.add_enabled(self.link_job.is_none(), Button::new("🔗 Importar desde enlace…")).on_hover_text("YouTube, TikTok… (requiere yt-dlp)").clicked() {
            self.show_link = true;
        }
        let ids: Vec<u64> = self.st.assets.iter().map(|a| a.id).collect();
        if ids.is_empty() {
            ui.label(RichText::new("Aún no hay audios importados.").small().weak());
        }
        for id in ids {
            self.lib_row(ui, id);
        }
    }

    fn lib_row(&mut self, ui: &mut Ui, id: u64) {
        let Some((name, kind)) = self.st.asset(id).map(|a| (a.name.clone(), a.kind)) else { return };
        let status = if self.failed.contains_key(&id) {
            "⚠ no se pudo leer".to_string()
        } else {
            self.audio.get(&id).map(|d| fmt_time(d.duration())).unwrap_or_else(|| "cargando…".into())
        };
        let selected = self.sel_lib == Some(id);
        let hl = self.highlight.contains_key(&id);
        let fill = if selected {
            ACCENT.gamma_multiply(0.28)
        } else if hl {
            GREEN.gamma_multiply(0.3)
        } else {
            ui.visuals().faint_bg_color
        };
        let stroke = if selected { Stroke::new(1.5_f32, ACCENT) } else { Stroke::NONE };
        let mut action: Option<u8> = None;
        let renaming = matches!(&self.renaming, Some((r, _)) if *r == id);
        let resp = ui
            .scope_builder(UiBuilder::new().sense(Sense::click_and_drag()), |ui| {
                Frame::new().fill(fill).stroke(stroke).corner_radius(5.0).inner_margin(5.0).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    if renaming {
                        if let Some((_, txt)) = &mut self.renaming {
                            let r = ui.add(egui::TextEdit::singleline(txt).desired_width(f32::INFINITY));
                            r.request_focus();
                            if r.lost_focus() || ui.input(|i| i.key_pressed(Key::Enter)) {
                                action = Some(9);
                            }
                        }
                    } else {
                        ui.horizontal(|ui| {
                            let (r, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
                            ui.painter().circle_filled(r.center(), 5.0, kind_color(kind));
                            ui.add(egui::Label::new(RichText::new(&name).strong()).truncate().selectable(false));
                        });
                    }
                    ui.add(egui::Label::new(RichText::new(&status).small().weak()).selectable(false));
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(3.0, 3.0);
                        ui.spacing_mut().button_padding = vec2(4.0, 2.0);
                        if ui.small_button("▶ Oír").clicked() {
                            action = Some(1);
                        }
                        if ui.small_button("✂ Recortar").on_hover_text("Elegir un trozo y añadirlo al timeline").clicked() {
                            action = Some(2);
                        }
                        if ui.small_button("+ Añadir").on_hover_text("Añadir al timeline en el cabezal").clicked() {
                            action = Some(3);
                        }
                    });
                });
            })
            .response
            .on_hover_text("Arrastra al timeline · doble clic: añadir en el cabezal · clic derecho: más opciones");
        if resp.drag_started() {
            self.lib_drag = Some(id);
        }
        if resp.clicked() {
            self.sel_lib = Some(id);
        }
        if resp.double_clicked() {
            action = Some(3);
        }
        resp.context_menu(|ui| {
            if let Some(a) = self.lib_menu(ui, id) {
                action = Some(a);
            }
        });
        self.lib_do(id, name, action);
    }

    /// Menú contextual de un elemento de la biblioteca; devuelve la acción elegida.
    fn lib_menu(&mut self, ui: &mut Ui, id: u64) -> Option<u8> {
        let mut action: Option<u8> = None;
        for (i, label) in [
            (1u8, "▶ Oír"),
            (3, "+ Añadir al timeline (en el cabezal)"),
            (2, "✂ Recortar…"),
            (5, "🎤 Separar voz y música…"),
            (6, "✎ Renombrar"),
        ] {
            if ui.button(label).clicked() {
                action = Some(i);
                ui.close_menu();
            }
        }
        ui.menu_button("🎨 Tipo / color", |ui| {
            for k in Kind::ALL {
                if ui.button(RichText::new(k.label()).color(kind_color(k))).clicked() {
                    if let Some(a) = self.st.assets.iter_mut().find(|a| a.id == id) {
                        a.kind = k;
                    }
                    ui.close_menu();
                }
            }
        });
        ui.separator();
        if ui.button("🗑 Eliminar").clicked() {
            action = Some(7);
            ui.close_menu();
        }
        action
    }

    /// Ejecuta la acción elegida sobre un elemento de la biblioteca.
    fn lib_do(&mut self, id: u64, name: String, action: Option<u8>) {
        match action {
            Some(1) => self.play_asset(id),
            Some(2) => self.open_trim(id),
            Some(3) => self.add_to_timeline(id, None, self.playhead),
            Some(5) => self.open_separation(Some(SepSrc::Asset(id))),
            Some(6) => self.renaming = Some((id, name)),
            Some(7) => self.delete_asset(id),
            Some(9) => {
                if let Some((_, txt)) = self.renaming.take() {
                    let txt = txt.trim().to_string();
                    if let Some(a) = self.st.assets.iter_mut().find(|a| a.id == id).filter(|_| !txt.is_empty()) {
                        a.name = txt;
                    }
                }
            }
            _ => {}
        }
    }

    pub fn properties_ui(&mut self, ui: &mut Ui) {
        ui.add_space(4.0);
        ui.spacing_mut().slider_width = (ui.available_width() - 70.0).clamp(80.0, 260.0);
        let Some(id) = self.sel_clip else {
            ui.label(RichText::new("Selecciona un clip del timeline para ver sus propiedades.").weak());
            return;
        };
        let others: Vec<u64> = self.sel.iter().copied().filter(|x| *x != id).collect();
        let Some(c) = self.st.clip_mut(id) else { return };
        ui.add(egui::Label::new(RichText::new(&c.name).strong()).truncate());
        ui.label(RichText::new(format!("{} → {}", fmt_time(c.start), fmt_time(c.end()))).small().weak());
        let len = c.length;
        let before = c.fx.clone();
        fx_ui(ui, &mut c.fx, len);
        let after = c.fx.clone();
        if !others.is_empty() {
            ui.label(RichText::new(format!("Los cambios se aplican a los {} clips seleccionados", others.len() + 1)).small().color(ACCENT));
            if after != before {
                for o in others {
                    if let Some(oc) = self.st.clip_mut(o) {
                        oc.fx = after.clone();
                    }
                }
            }
        }
    }

    // ---------- ventanas ----------
    pub fn trim_window(&mut self, ctx: &egui::Context) {
        let Some(t) = &mut self.trim else { return };
        let Some(data) = self.audio.get(&t.asset).cloned() else {
            self.trim = None;
            return;
        };
        let dur = data.duration();
        let asset_name = self.st.asset(t.asset).map(|a| a.name.clone()).unwrap_or_default();
        let preview_pos = if self.player.is(PlayMode::Preview) { self.player.peek() } else { None };
        let mut act = 0u8;
        egui::Window::new("Recortar audio").collapsible(false).resizable(false).anchor(Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
            ui.label(format!("Audio: {asset_name}  ({})", fmt_time(dur)));
            ui.horizontal(|ui| {
                ui.label("Nombre del clip:");
                ui.add(egui::TextEdit::singleline(&mut t.name).desired_width(300.0));
            });
            let (rect, resp) = ui.allocate_exact_size(vec2(760.0, 180.0), Sense::click_and_drag());
            // zoom: rueda / pellizco / Ctrl+rueda sobre la onda; desplazamiento lateral con dos dedos o Shift+rueda
            if resp.hovered() {
                let (sd, zd) = ui.input(|i| (i.smooth_scroll_delta, i.zoom_delta()));
                let pinch = std::mem::replace(&mut self.pinch, 1.0);
                let span = t.v1 - t.v0;
                let mut factor = (-(sd.y as f64) * 0.004).exp() / (zd * pinch) as f64;
                if !factor.is_finite() {
                    factor = 1.0;
                }
                let px = resp.hover_pos().map(|p| ((p.x - rect.left()) / rect.width()) as f64).unwrap_or(0.5);
                let anchor = t.v0 + px * span;
                let ns = (span * factor).clamp(0.05_f64.min(dur), dur);
                let pan = -(sd.x as f64) / rect.width() as f64 * ns;
                t.v0 = (anchor - px * ns + pan).clamp(0.0, dur - ns);
                t.v1 = t.v0 + ns;
            }
            let (v0, v1) = (t.v0, t.v1);
            let p = ui.painter_at(rect);
            p.rect_filled(rect, 4.0, Color32::from_rgb(22, 23, 25));
            let t2x = |tt: f64| rect.left() + ((tt - v0) / (v1 - v0)) as f32 * rect.width();
            let x2t = |x: f32| (v0 + ((x - rect.left()) / rect.width()) as f64 * (v1 - v0)).clamp(0.0, dur);
            let (xs, xe) = (t2x(t.start), t2x(t.end));
            let mid = rect.center().y;
            let mut mesh = egui::Mesh::default();
            let mut x = rect.left();
            while x < rect.right() {
                let pk = (data.peak(x2t(x), x2t(x + 2.0)) * rect.height() * 0.46).max(0.5);
                let c = if x >= xs && x <= xe { ACCENT } else { Color32::from_gray(90) };
                mesh.add_colored_rect(egui::Rect::from_x_y_ranges(x..=x + 2.0, mid - pk..=mid + pk), c);
                x += 2.0;
            }
            p.add(mesh);
            let shade = Color32::from_black_alpha(120);
            let (xs, xe) = (xs.clamp(rect.left(), rect.right()), xe.clamp(rect.left(), rect.right()));
            p.rect_filled(egui::Rect::from_x_y_ranges(rect.left()..=xs, rect.y_range()), 0.0, shade);
            p.rect_filled(egui::Rect::from_x_y_ranges(xe..=rect.right(), rect.y_range()), 0.0, shade);
            for (i, hx) in [(0u8, xs), (1u8, xe)] {
                let col = if t.handle == Some(i) { Color32::WHITE } else { Color32::from_rgb(200, 220, 255) };
                p.line_segment([pos2(hx, rect.top()), pos2(hx, rect.bottom())], Stroke::new(2.5_f32, col));
                let tab = egui::Rect::from_center_size(pos2(hx, rect.top() + 14.0), vec2(26.0, 26.0));
                p.rect_filled(tab, 4.0, col);
                p.text(tab.center(), Align2::CENTER_CENTER, if i == 0 { "I" } else { "F" }, egui::FontId::proportional(14.0), Color32::BLACK);
                p.rect_filled(egui::Rect::from_center_size(pos2(hx, rect.bottom() - 14.0), vec2(14.0, 26.0)), 4.0, col);
            }
            if let Some(pp) = preview_pos {
                let px = t2x(pp);
                p.line_segment([pos2(px, rect.top()), pos2(px, rect.bottom())], Stroke::new(2.0_f32, AMBER));
                ui.ctx().request_repaint();
            }
            if let Some(pos) = resp.hover_pos() {
                if (pos.x - xs).abs() < 16.0 || (pos.x - xe).abs() < 16.0 {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                }
            }
            let pick = |pos: egui::Pos2| if (pos.x - xs).abs() <= (pos.x - xe).abs() { 0u8 } else { 1u8 };
            if resp.drag_started() {
                t.handle = Some(pick(ui.input(|i| i.pointer.press_origin()).unwrap_or_default()));
            }
            let pointer = resp.interact_pointer_pos();
            let mut set = |h: u8, v: f64| if h == 0 { t.start = v.min(t.end - 0.02) } else { t.end = v.max(t.start + 0.02) };
            if let (Some(h), Some(pos)) = (t.handle.filter(|_| resp.dragged()), pointer) {
                set(h, x2t(pos.x));
            }
            if let (true, Some(pos)) = (resp.clicked(), pointer) {
                set(pick(pos), x2t(pos.x));
            }
            if resp.drag_stopped() {
                t.handle = None;
            }
            t.start = t.start.max(0.0);
            t.end = t.end.min(dur);
            ui.horizontal(|ui| {
                ui.label(format!("Inicio: {}    Fin: {}    Largo: {}", fmt_time(t.start), fmt_time(t.end), fmt_time(t.end - t.start)));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(RichText::new(format!("Vista {}–{}", fmt_time(t.v0), fmt_time(t.v1))).small().weak());
                    if ui.small_button("🎯 Ver recorte").clicked() {
                        let pad = ((t.end - t.start) * 0.15).max(0.05);
                        t.v0 = (t.start - pad).max(0.0);
                        t.v1 = (t.end + pad).min(dur);
                    }
                    if ui.small_button("↔ Ver todo").clicked() {
                        t.v0 = 0.0;
                        t.v1 = dur;
                    }
                    let mid = (t.v0 + t.v1) / 2.0;
                    if ui.small_button("➖").on_hover_text("Alejar").clicked() {
                        let ns = ((t.v1 - t.v0) * 1.5).min(dur);
                        t.v0 = (mid - ns / 2.0).clamp(0.0, dur - ns);
                        t.v1 = t.v0 + ns;
                    }
                    if ui.small_button("➕").on_hover_text("Acercar").clicked() {
                        let ns = ((t.v1 - t.v0) / 1.5).max(0.05_f64.min(dur));
                        t.v0 = (mid - ns / 2.0).clamp(0.0, dur - ns);
                        t.v1 = t.v0 + ns;
                    }
                    ui.label("🔍");
                });
            });
            ui.label(RichText::new("Arrastra I (inicio) y F (fin) · rueda o pellizco sobre la onda: zoom · dos dedos a los lados: moverte").small().weak());
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if ui.add(Button::new("▶ Probar").min_size(vec2(90.0, 28.0))).clicked() {
                    act = 1;
                }
                if ui.add(Button::new("⏹ Detener").min_size(vec2(90.0, 28.0))).clicked() {
                    act = 2;
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.add(primary_button("✔ Añadir al timeline").min_size(vec2(150.0, 28.0))).clicked() {
                        act = 3;
                    }
                    if ui.add(Button::new("Cancelar").min_size(vec2(90.0, 28.0))).clicked() {
                        act = 4;
                    }
                });
            });
        });
        match act {
            1 => {
                let t = self.trim.as_ref().unwrap();
                self.player.play_preview(data.clone(), t.start, t.end);
            }
            2 => self.player.stop(),
            3 => {
                let t = self.trim.take().unwrap();
                self.player.stop();
                let name = Some(t.name.trim().to_string()).filter(|n| !n.is_empty());
                self.add_region(t.asset, t.start, t.end, name, None, self.playhead);
                self.toast_ok("Recorte añadido al timeline en el cabezal");
            }
            4 => {
                self.player.stop();
                self.trim = None;
            }
            _ => {}
        }
    }

    pub fn mini_window(&mut self, ctx: &egui::Context) {
        let Some(m) = &self.mini else { return };
        let asset = m.asset;
        let Some(d) = self.audio.get(&asset).cloned() else {
            self.mini = None;
            return;
        };
        let dur = d.duration();
        let playing = self.player.is(PlayMode::Preview) && self.trim.is_none();
        if playing {
            if let (Some(p), Some(m)) = (self.player.peek(), &mut self.mini) {
                m.pos = p.min(dur);
            }
            ctx.request_repaint();
        } else if self.mini.as_ref().is_some_and(|m| m.pos >= dur - 0.02) {
            if let Some(m) = &mut self.mini {
                m.pos = 0.0;
            }
        }
        let pos = self.mini.as_ref().map(|m| m.pos).unwrap_or(0.0);
        let name = self.st.asset(asset).map(|a| a.name.clone()).unwrap_or_default();
        let mut open = true;
        let mut act: Option<(u8, f64)> = None;
        egui::Window::new("🎧 Reproductor")
            .id(egui::Id::new("mini_player"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_pos(ctx.screen_rect().right_bottom() - vec2(440.0, 230.0))
            .show(ctx, |ui| {
                ui.add(egui::Label::new(RichText::new(&name).strong()).truncate());
                let (rect, resp) = ui.allocate_exact_size(vec2(400.0, 64.0), Sense::click_and_drag());
                let p = ui.painter_at(rect);
                p.rect_filled(rect, 4.0, Color32::from_rgb(22, 23, 25));
                let px = rect.left() + (pos / dur.max(1e-6)) as f32 * rect.width();
                let mut mesh = egui::Mesh::default();
                let mut x = rect.left();
                let mid = rect.center().y;
                while x < rect.right() {
                    let t0 = ((x - rect.left()) / rect.width()) as f64 * dur;
                    let t1 = ((x + 2.0 - rect.left()) / rect.width()) as f64 * dur;
                    let pk = (d.peak(t0, t1) * rect.height() * 0.46).max(0.5);
                    let c = if x <= px { ACCENT } else { Color32::from_gray(110) };
                    mesh.add_colored_rect(egui::Rect::from_x_y_ranges(x..=x + 2.0, mid - pk..=mid + pk), c);
                    x += 2.0;
                }
                p.add(mesh);
                p.line_segment([pos2(px, rect.top()), pos2(px, rect.bottom())], Stroke::new(2.0_f32, Color32::WHITE));
                if let Some(pp) = resp.interact_pointer_pos().filter(|_| resp.clicked() || resp.drag_stopped()) {
                    act = Some((3, ((pp.x - rect.left()) / rect.width()) as f64 * dur));
                }
                if resp.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                ui.horizontal(|ui| {
                    let b = if playing { primary_button("⏸ Pausa") } else { primary_button("▶ Reproducir") };
                    if ui.add(b.min_size(vec2(110.0, 28.0))).clicked() {
                        act = Some((if playing { 1 } else { 2 }, pos));
                    }
                    if ui.add(Button::new("⏮ Inicio").min_size(vec2(0.0, 28.0))).clicked() {
                        act = Some((4, 0.0));
                    }
                    ui.label(RichText::new(format!("{} / {}", fmt_time(pos), fmt_time(dur))).monospace());
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button("+ Añadir").on_hover_text("Añadir al timeline en el cabezal").clicked() {
                            act = Some((5, 0.0));
                        }
                    });
                });
            });
        match act {
            Some((1, _)) => self.player.stop(),
            Some((2, p)) => self.mini_play_from(p),
            Some((3, p)) | Some((4, p)) => {
                if playing {
                    self.mini_play_from(p);
                } else if let Some(m) = &mut self.mini {
                    m.pos = p;
                }
            }
            Some((5, _)) => self.add_to_timeline(asset, None, self.playhead),
            _ => {}
        }
        if !open {
            if self.player.is(PlayMode::Preview) {
                self.player.stop();
            }
            self.mini = None;
        }
    }

    pub fn sep_window(&mut self, ctx: &egui::Context) {
        let Some(w) = &self.sep else { return };
        let Some((name, len)) = self.sep_info(w) else {
            self.sep = None;
            return;
        };
        let installing = self.installing;
        let mut act = 0u8;
        let w = self.sep.as_mut().unwrap();
        egui::Window::new("sep")
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .fixed_size(vec2(440.0, 0.0))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("🎤 Separar voz y música").heading());
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button("✖ Cerrar").clicked() {
                            act = 1;
                        }
                    });
                });
                ui.separator();
                Frame::new().fill(ui.visuals().faint_bg_color).corner_radius(6.0).inner_margin(8.0).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new(format!("🎵 {name}")).strong());
                    ui.label(format!("Duración: {}", fmt_time(len)));
                });
                if !w.demucs_ok {
                    ui.add_space(4.0);
                    Frame::new().fill(AMBER.gamma_multiply(0.15)).stroke(Stroke::new(1.0_f32, AMBER)).corner_radius(6.0).inner_margin(8.0).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new("⚠ Demucs no está instalado en Python.").color(AMBER).strong());
                        ui.label(RichText::new("Puedes instalarlo aquí (crea un entorno propio, descarga ~1 GB) o con: pip install demucs==4.0.1 soundfile").small());
                        ui.horizontal(|ui| {
                            if ui.add_enabled(!installing, Button::new("⬇ Instalar Demucs")).clicked() {
                                act = 3;
                            }
                            if installing {
                                ui.add(egui::Spinner::new());
                                ui.label("Instalando…");
                            }
                        });
                    });
                }
                ui.add_space(6.0);
                ui.label(RichText::new("Qué obtener").strong());
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("Rápido:").small().weak());
                    for (label, set) in [
                        ("Solo voz", [true, false, false, false, false, false]),
                        ("Solo música", [false, true, false, false, false, false]),
                        ("Voz + música", [true, true, false, false, false, false]),
                        ("Todo separado", [true, false, true, true, true, false]),
                    ] {
                        if ui.add(Button::new(label).selected(w.stems == set)).clicked() {
                            w.stems = set;
                        }
                    }
                });
                egui::Grid::new("stems").num_columns(2).spacing([18.0, 4.0]).show(ui, |ui| {
                    let labels = [
                        "🎤 Voz",
                        "🎶 Música sin voz (instrumental)",
                        "🥁 Batería",
                        "🎸 Bajo",
                        "🎹 Melodía y otros",
                        "🎼 Todo menos la batería",
                    ];
                    for (i, l) in labels.iter().enumerate() {
                        ui.checkbox(&mut w.stems[i], *l);
                        if i % 2 == 1 {
                            ui.end_row();
                        }
                    }
                });
                ui.add_space(4.0);
                ui.label(RichText::new("Calidad").strong());
                ui.radio_value(&mut w.hq, false, "Normal (rápida)");
                ui.radio_value(&mut w.hq, true, "Alta (más limpia, ~4× más lenta; la 1.ª vez descarga ~300 MB)");
                ui.add_space(4.0);
                ui.label(RichText::new("Dónde poner el resultado").strong());
                let can_replace = matches!(w.src, SepSrc::Clip(_)) && w.stems.iter().filter(|x| **x).count() == 1;
                ui.add_enabled_ui(can_replace, |ui| {
                    ui.radio_value(&mut w.dest, 2, "Reemplazar este clip (queda en su mismo lugar)")
                        .on_disabled_hover_text("Disponible al separar un clip del timeline eligiendo una sola cosa (por ejemplo solo la voz)");
                });
                ui.radio_value(&mut w.dest, 0, "Agregar a Importados");
                ui.radio_value(&mut w.dest, 1, "Poner en el timeline, en pistas nuevas");
                if w.dest == 2 && !can_replace {
                    ui.label(RichText::new("Con esta selección no se puede reemplazar: irá a Importados.").small().color(AMBER));
                }
                ui.add_space(6.0);
                ui.label(
                    RichText::new("ℹ La separación tarda según la duración del audio. Puedes seguir trabajando mientras tanto.")
                        .small()
                        .weak(),
                );
                ui.add_space(6.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.add_enabled(w.demucs_ok && w.stems.iter().any(|x| *x), primary_button("✂ Separar").min_size(vec2(110.0, 30.0))).clicked() {
                        act = 2;
                    }
                    if ui.add(Button::new("Cancelar").min_size(vec2(90.0, 30.0))).clicked() {
                        act = 1;
                    }
                });
            });
        match act {
            1 => self.sep = None,
            2 => self.start_separation(),
            3 => self.install_demucs(),
            _ => {}
        }
    }

    pub fn info_windows(&mut self, ctx: &egui::Context) {
        egui::Window::new("Gestos básicos").open(&mut self.show_help).collapsible(false).resizable(false).show(ctx, |ui| {
            for (a, b) in [
                ("Importar", "Suelta archivos en la ventana o haz clic en la zona punteada"),
                ("Añadir clip", "Arrastra un audio de la biblioteca al timeline, o «+ Añadir»"),
                ("Mover clip", "Arrastra desde el centro (también entre pistas)"),
                ("Cambiar largo", "Arrastra los bordes izquierdo o derecho del clip"),
                ("Seleccionar varios", "Encierra clips arrastrando en zona vacía · Ctrl+clic suma/quita · Ctrl+A todos"),
                ("Copiar y pegar", "Ctrl+C / Ctrl+V (en el cabezal) o clic derecho → Pegar aquí"),
                ("Cabezal", "Clic o arrastre en la regla de tiempos"),
                ("Ajuste fino", "← / → mueven lo seleccionado 10 ms (Shift: 100 ms, Alt: 1 ms)"),
                ("Color de pista", "Clic en el cuadrito de color de la pista"),
                ("Volumen / fundidos", "En un clip seleccionado: arrastra la línea amarilla o las bolitas de las esquinas"),
                ("Silenciar clip", "M o clic derecho → Silenciar"),
                ("Zoom", "Pellizco en el touchpad, Ctrl + rueda o el regulador"),
                ("Paneles", "Arrastra sus pestañas para acomodarlos; Ver → Restablecer diseño"),
                ("Atajos", "Espacio: reproducir · Ctrl+Z: deshacer · Supr: borrar · S: dividir · Esc: quitar selección"),
            ] {
                ui.horizontal(|ui| {
                    ui.add_sized([130.0, 18.0], egui::Label::new(RichText::new(a).strong()));
                    ui.label(b);
                });
            }
        });
        egui::Window::new("Acerca de Sampler").open(&mut self.show_about).collapsible(false).resizable(false).show(ctx, |ui| {
            ui.label("Sampler 0.2 — mezclas y memes con audio.");
            ui.label("Rust + egui · symphonia · rodio · Demucs");
        });
    }

    /// «Importar desde enlace» (yt-dlp).
    pub fn link_window(&mut self, ctx: &egui::Context) {
        if !self.show_link {
            return;
        }
        let mut open = true;
        let mut go = false;
        let mut cancel = false;
        egui::Window::new("🔗 Importar desde enlace").open(&mut open).collapsible(false).resizable(false).anchor(Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
            ui.label("Pega el enlace (YouTube, TikTok…): se descarga el audio (MP3).");
            let te = ui.add(egui::TextEdit::singleline(&mut self.link_url).hint_text("https://…").desired_width(380.0));
            if !te.has_focus() && self.link_url.is_empty() {
                te.request_focus();
            }
            let enter = te.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            ui.horizontal(|ui| {
                if ui.add(primary_button("⬇ Descargar")).clicked() || enter {
                    go = true;
                }
                if ui.button("Cancelar").clicked() {
                    cancel = true;
                }
            });
        });
        if go {
            self.start_link_import();
        } else if cancel || !open {
            self.show_link = false;
        }
    }

    pub fn status_and_toasts(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::bottom("status").show(ctx, |ui| {
            ui.horizontal(|ui| {
                let dir = self.project_file.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| "Proyecto sin guardar".into());
                ui.label(RichText::new(dir).small().weak());
                let ready = self.worker.as_ref().is_some_and(|w| w.ready);
                for (i, j) in self.jobs.iter().enumerate() {
                    ui.separator();
                    ui.add(egui::Spinner::new().size(14.0));
                    let el = j.started.elapsed().as_secs_f32();
                    let txt = if i > 0 {
                        format!("En cola: «{}»", j.name)
                    } else if !ready {
                        format!("Cargando modelo para «{}»…", j.name)
                    } else if j.progress > 0.03 {
                        format!("Separando «{}» · faltan ~{:.0} s", j.name, el / j.progress * (1.0 - j.progress))
                    } else {
                        format!("Separando «{}»…", j.name)
                    };
                    ui.label(RichText::new(txt).color(ACCENT));
                    if i == 0 {
                        ui.add(egui::ProgressBar::new(j.progress).desired_width(140.0).show_percentage());
                    }
                }
                let loading = self.st.assets.iter().filter(|a| !self.audio.contains_key(&a.id) && !self.failed.contains_key(&a.id)).count();
                if loading > 0 {
                    ui.separator();
                    ui.add(egui::Spinner::new().size(14.0));
                    ui.label(format!("Cargando {loading} audio(s)…"));
                }
                if let Some(f) = self.link_job {
                    ui.separator();
                    ui.add(egui::Spinner::new().size(14.0));
                    ui.label(RichText::new("Descargando enlace…").color(ACCENT));
                    if f > 0.0 {
                        ui.add(egui::ProgressBar::new(f).desired_width(140.0).show_percentage());
                    }
                }
                if self.installing {
                    ui.separator();
                    ui.add(egui::Spinner::new().size(14.0));
                    ui.label("Instalando Demucs…");
                }
            });
        });
        self.toasts.retain(|t| t.at.elapsed().as_secs_f32() < t.secs);
        if self.toasts.is_empty() {
            return;
        }
        let mut dismiss = None;
        egui::Area::new(egui::Id::new("toasts")).order(egui::Order::Foreground).anchor(Align2::RIGHT_BOTTOM, [-14.0, -40.0]).show(ctx, |ui| {
            for (i, t) in self.toasts.iter().enumerate().rev().take(5) {
                let r = Frame::new()
                    .fill(Color32::from_rgb(28, 29, 33))
                    .stroke(Stroke::new(1.5_f32, t.color))
                    .corner_radius(6.0)
                    .inner_margin(10.0)
                    .show(ui, |ui| {
                        ui.set_max_width(380.0);
                        ui.label(RichText::new(&t.text).color(Color32::WHITE));
                    })
                    .response
                    .interact(Sense::click());
                if r.clicked() {
                    dismiss = Some(i);
                }
            }
        });
        if let Some(i) = dismiss {
            self.toasts.remove(i);
        }
        ctx.request_repaint_after(Duration::from_millis(500));
    }

    pub fn handle_input(&mut self, ctx: &egui::Context) {
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().filter_map(|f| f.path.clone()).collect());
        for p in dropped {
            self.import_file(&p, Kind::Meme, None);
        }
        if ctx.wants_keyboard_input() || self.trim.is_some() {
            return;
        }
        let k = |m: Modifiers, key: Key| ctx.input_mut(|i| i.consume_key(m, key));
        if k(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z) || k(Modifiers::COMMAND, Key::Y) {
            self.redo();
        } else if k(Modifiers::COMMAND, Key::Z) {
            self.undo();
        }
        if k(Modifiers::COMMAND, Key::S) {
            self.save();
        }
        // egui convierte Ctrl+C/X/V en eventos de portapapeles
        let (copy, cut, paste) = ctx.input(|i| {
            let mut r = (false, false, false);
            for e in &i.events {
                match e {
                    egui::Event::Copy => r.0 = true,
                    egui::Event::Cut => r.1 = true,
                    egui::Event::Paste(_) => r.2 = true,
                    _ => {}
                }
            }
            r
        });
        if copy || k(Modifiers::COMMAND, Key::C) {
            self.copy_clip();
        }
        if cut || k(Modifiers::COMMAND, Key::X) {
            self.cut_clip();
        }
        if paste || k(Modifiers::COMMAND, Key::V) {
            self.paste_clip();
        }
        if k(Modifiers::COMMAND, Key::J) {
            self.join_clips();
        }
        if k(Modifiers::COMMAND, Key::D) {
            self.duplicate_clip();
        }
        if k(Modifiers::COMMAND, Key::A) {
            self.select_all();
        }
        if k(Modifiers::NONE, Key::Space) {
            self.toggle_play();
        }
        if k(Modifiers::NONE, Key::S) {
            self.split_clip();
        }
        if k(Modifiers::ALT, Key::X) {
            self.clear_region();
        }
        if k(Modifiers::NONE, Key::I) {
            self.set_region_in();
        }
        if k(Modifiers::NONE, Key::O) {
            self.set_region_out();
        }
        if k(Modifiers::NONE, Key::N) {
            self.toggle_snap();
        }
        if k(Modifiers::NONE, Key::M) {
            self.toggle_mute_clips();
        }
        if k(Modifiers::NONE, Key::Escape) {
            self.clear_sel();
        }
        // flechas: un toque = paso fino; mantener = acelera poco a poco
        let (press, held, mods, dt) = ctx.input_mut(|i| {
            let mut press = 0.0f64;
            i.events.retain(|e| match e {
                egui::Event::Key { key: Key::ArrowRight | Key::ArrowLeft, pressed, repeat, .. } => {
                    if let egui::Event::Key { key, pressed: true, repeat: false, .. } = e {
                        press = if *key == Key::ArrowRight { 1.0 } else { -1.0 };
                    }
                    let _ = (pressed, repeat);
                    false
                }
                _ => true,
            });
            let held = match (i.key_down(Key::ArrowRight), i.key_down(Key::ArrowLeft)) {
                (true, false) => 1.0,
                (false, true) => -1.0,
                _ => 0.0,
            };
            (press, held, i.modifiers, i.stable_dt.min(0.05) as f64)
        });
        let step = if mods.shift { 0.1 } else if mods.alt { 0.001 } else { 0.01 };
        if press != 0.0 {
            self.nudge(press * step);
            self.arrow_hold = Some(std::time::Instant::now());
        }
        match (held != 0.0, self.arrow_hold) {
            (true, Some(t0)) => {
                let t = t0.elapsed().as_secs_f64() - 0.35;
                if t > 0.0 {
                    // ~6 pasos/s al inicio, sube hasta ~60 pasos/s
                    let rate = (6.0 + t * 30.0).min(60.0);
                    self.nudge(held * step * rate * dt);
                }
                ctx.request_repaint();
            }
            (false, Some(_)) => self.arrow_hold = None,
            _ => {}
        }
        if k(Modifiers::SHIFT, Key::Delete) || k(Modifiers::SHIFT, Key::Backspace) {
            self.ripple_delete();
        }
        if k(Modifiers::NONE, Key::Delete) || k(Modifiers::NONE, Key::Backspace) {
            self.delete_clip();
        }
        if k(Modifiers::NONE, Key::Comma) {
            self.step_frames(-1);
        }
        if k(Modifiers::NONE, Key::Period) {
            self.step_frames(1);
        }
        if k(Modifiers::NONE, Key::Home) {
            self.player.stop();
            self.playhead = 0.0;
        }
        if k(Modifiers::NONE, Key::End) {
            self.player.stop();
            self.playhead = self.st.end_time();
        }
    }

    pub fn lib_drag_overlay(&mut self, ctx: &egui::Context) {
        let Some(id) = self.lib_drag else { return };
        if let Some(pos) = ctx.pointer_latest_pos() {
            let name = self.st.asset(id).map(|a| a.name.clone()).unwrap_or_default();
            egui::Area::new(egui::Id::new("libdrag")).order(egui::Order::Tooltip).fixed_pos(pos + vec2(14.0, 10.0)).interactable(false).show(ctx, |ui| {
                Frame::popup(ui.style()).show(ui, |ui| {
                    ui.label(RichText::new(format!("🎵 {name}")).strong());
                });
            });
            ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
        }
    }
}

/// Volumen, velocidad, tono, reverb y fundidos de un clip.
pub fn fx_ui(ui: &mut Ui, fx: &mut Fx, len: f64) {
    let half = (len / 2.0).max(0.01) as f32;
    ui.add_space(4.0);
    ui.label("🔊 Volumen");
    ui.add(egui::Slider::new(&mut fx.volume, 0.0..=2.0).custom_formatter(|v, _| format!("{:.0} %", v * 100.0)));
    {
        ui.label("⏩ Velocidad (sin cambiar el tono)");
        ui.horizontal(|ui| {
            ui.add(egui::Slider::new(&mut fx.tempo, 0.5..=2.0).step_by(0.01).custom_formatter(|v, _| format!("×{v:.2}")));
            if ui.add_enabled(fx.tempo != 1.0, Button::new("⟲")).on_hover_text("Velocidad normal (×1)").clicked() {
                fx.tempo = 1.0;
            }
        });
        ui.label("🎵 Tono (semitonos)");
        ui.horizontal(|ui| {
            ui.add(egui::Slider::new(&mut fx.pitch, -12.0..=12.0).step_by(0.5).custom_formatter(|v, _| format!("{v:+.1}")));
            if ui.add_enabled(fx.pitch != 0.0, Button::new("⟲")).on_hover_text("Tono original").clicked() {
                fx.pitch = 0.0;
            }
        });
        if (fx.ratio() - 1.0).abs() > 1e-3 {
            ui.label(RichText::new(format!("el clip consume el original a ×{:.2}", fx.ratio())).small().weak());
        }
    }
    ui.label("🌫 Reverb");
    ui.add(egui::Slider::new(&mut fx.reverb, 0.0..=1.0).custom_formatter(|v, _| format!("{:.0} %", v * 100.0)));
    ui.label("◢ Fade in");
    ui.add(egui::Slider::new(&mut fx.fade_in, 0.0..=half).custom_formatter(|v, _| format!("{v:.2} s")));
    ui.label("◣ Fade out");
    ui.add(egui::Slider::new(&mut fx.fade_out, 0.0..=half).custom_formatter(|v, _| format!("{v:.2} s")));
    fx.fade_in = fx.fade_in.min(half);
    fx.fade_out = fx.fade_out.min(half);
    ui.add_space(4.0);
    if ui.button("⟲ Restablecer ajustes").clicked() {
        *fx = Fx::default();
    }
}
