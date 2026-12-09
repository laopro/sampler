use std::collections::BTreeSet;

use eframe::egui::{self, Align, Align2, Button, Color32, CursorIcon, FontId, Id, Layout, Rect, RichText, Sense, Stroke, StrokeKind, Ui, pos2, vec2};

use crate::app::*;
use crate::audio::PlayMode;
use crate::model::*;

const LABEL_W: f32 = 120.0;
const RULER_H: f32 = 30.0;
const TRACK_H: f32 = 68.0;
const EDGE: f32 = 12.0;

impl App {
    pub fn timeline_ui(&mut self, ui: &mut Ui) {
        self.timeline_toolbar(ui);
        ui.separator();
        let help_h = 24.0;
        let h = (ui.available_height() - help_h).max(100.0);
        let view_w = ui.available_width();
        let mut sa = egui::ScrollArea::both().id_salt("timeline").drag_to_scroll(false).auto_shrink([false, false]).max_height(h);
        let mut forced = None;
        if let Some((z, off)) = self.tl_pending.take() {
            self.zoom = z;
            forced = Some(off.max(0.0));
        } else if self.player.is(PlayMode::Timeline) && self.follow {
            // seguimiento continuo: el cabezal se queda fijo y la vista se desliza
            let off = self.playhead as f32 * 100.0 * self.zoom - (view_w - LABEL_W) * 0.35;
            if off > 0.0 {
                forced = Some(off);
            }
        }
        if let Some(off) = forced {
            sa = sa.horizontal_scroll_offset(off);
        }
        let mut forced = forced;
        // si el usuario desplaza a los lados a mano mientras suena, se apaga «Seguir»
        let area = ui.available_rect_before_wrap();
        let (hover, sdx) = ui.input(|i| (i.pointer.hover_pos(), i.smooth_scroll_delta.x + i.raw_scroll_delta.x));
        if self.player.is(PlayMode::Timeline) && self.follow && sdx.abs() > 0.5 && hover.is_some_and(|p| area.contains(p)) {
            self.follow = false;
            forced = None;
            sa = egui::ScrollArea::both().id_salt("timeline").drag_to_scroll(false).auto_shrink([false, false]).max_height(h);
        }
        let out = sa.show_viewport(ui, |ui, _vp| self.tracks_area(ui));
        // arrastrar la barra de desplazamiento también cuenta como desplazar a mano
        if let Some(off) = forced {
            let dragging_bar = ui.input(|i| i.pointer.primary_down()) && self.drag.is_none() && self.marquee.is_none() && self.ruler_drag.is_none() && self.lib_drag.is_none();
            if dragging_bar && (out.state.offset.x - off).abs() > 4.0 && hover.is_some_and(|p| area.contains(p)) {
                self.follow = false;
            }
        }
        ui.add(
            egui::Label::new(
                RichText::new(
                    "Arrastra un clip para moverlo (también entre pistas) · bordes: cambiar largo · arrastra en zona vacía para encerrar y seleccionar varios (Ctrl suma) · \
                     clic en la regla mueve el cabezal, ←/→ ajuste fino (10 ms) · pellizco o Ctrl+rueda: zoom",
                )
                .small()
                .weak(),
            )
            .truncate(),
        );
    }

    fn timeline_toolbar(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            let sz = vec2(0.0, 30.0);
            let playing = self.player.is(PlayMode::Timeline);
            let play = if playing { primary_button("⏸ Pausa") } else { primary_button("▶ Reproducir") };
            if ui.add(play.min_size(vec2(118.0, 30.0))).on_hover_text("Espacio").clicked() {
                self.toggle_play();
            }
            if ui.add(Button::new("⏮ Inicio").min_size(sz)).clicked() {
                self.player.stop();
                self.playhead = 0.0;
            }
            if ui
                .add(Button::new(if self.follow { "👁 Seguir: sí" } else { "👁 Seguir: no" }).selected(self.follow).min_size(sz))
                .on_hover_text("Encendido: la vista avanza con el cabezal mientras suena. Se apaga solo si desplazas a los lados a mano.")
                .clicked()
            {
                self.follow = !self.follow;
            }
            if ui
                .add(Button::new("🧲 Imán").selected(self.cfg.snap).min_size(sz))
                .on_hover_text("Imán (N): los clips se pegan a bordes de otros clips, al inicio y al cabezal")
                .clicked()
            {
                self.toggle_snap();
            }
            ui.separator();
            if ui
                .add_enabled(self.can_split(), Button::new("🔪 Dividir").min_size(sz))
                .on_hover_text("Divide el clip seleccionado en el cabezal (S)")
                .on_disabled_hover_text("Selecciona un clip y pon el cabezal dentro de él")
                .clicked()
            {
                self.split_clip();
            }
            if ui.add(Button::new("⟲ Deshacer").min_size(sz)).on_hover_text("Ctrl+Z").clicked() {
                self.undo();
            }
            ui.label(RichText::new(fmt_time(self.playhead)).monospace().size(15.0).color(ACCENT));
            let n = self.selected_ids().len();
            if n > 1 {
                ui.label(RichText::new(format!("{n} clips seleccionados")).color(ACCENT));
            }
            if let Some((a, b)) = self.st.region {
                ui.label(RichText::new(format!("⇥ Región {} → {}", fmt_time(a), fmt_time(b))).small().color(AMBER)).on_hover_text("I: entrada · O: salida · Alt+X: quitar");
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(RichText::new(format!("{:.0} %", self.zoom * 100.0)).monospace());
                if ui.add(Button::new("➕").min_size(vec2(28.0, 28.0))).on_hover_text("Acercar").clicked() {
                    self.zoom = (self.zoom * 1.25).min(8.0);
                }
                ui.add(egui::Slider::new(&mut self.zoom, 0.01..=8.0).logarithmic(true).show_value(false));
                if ui.add(Button::new("➖").min_size(vec2(28.0, 28.0))).on_hover_text("Alejar").clicked() {
                    self.zoom = (self.zoom / 1.25).max(0.01);
                }
                ui.label("🔍 Zoom");
            });
        });
    }

    fn tracks_area(&mut self, ui: &mut Ui) {
        let pps = 100.0 * self.zoom;
        let n = self.st.tracks.len();
        let end = self.st.end_time().max(self.playhead);
        let content_w = (LABEL_W + (end as f32 + 30.0) * pps).max(ui.available_width());
        let content_h = (RULER_H + n as f32 * TRACK_H + 50.0).max(ui.available_height());
        let (rect, bg) = ui.allocate_exact_size(vec2(content_w, content_h), Sense::click_and_drag());
        let vis = ui.clip_rect();
        let painter = ui.painter().clone();
        let x0 = rect.min.x + LABEL_W;
        let t2x = |t: f64| x0 + t as f32 * pps;
        let x2t = |x: f32| ((x - x0) / pps).max(0.0) as f64;
        let label_r = vis.min.x + LABEL_W;
        let ruler_b = vis.min.y + RULER_H;
        let tracks_top = rect.min.y + RULER_H;
        #[cfg(test)]
        {
            self.tl_geo = (x0, tracks_top);
        }
        let ty = |i: usize| tracks_top + i as f32 * TRACK_H;
        let y2track = |y: f32| ((y - tracks_top) / TRACK_H).floor().max(0.0) as usize;
        let lanes = Rect::from_min_max(pos2(label_r, ruler_b), vis.max);
        let (ptr, press, down, released, multi) = ui.input(|i| {
            (
                i.pointer.latest_pos(),
                i.pointer.press_origin(),
                i.pointer.primary_down(),
                i.pointer.any_released(),
                i.modifiers.command || i.modifiers.shift,
            )
        });

        // Zoom: pellizco del touchpad o Ctrl + rueda, anclado al puntero
        let on_top = ptr.is_some_and(|p| ui.ctx().layer_id_at(p) == Some(ui.layer_id()));
        let pinch = if self.trim.is_some() || !on_top { 1.0 } else { std::mem::replace(&mut self.pinch, 1.0) };
        let zd = if on_top && ui.rect_contains_pointer(vis) { ui.input(|i| i.zoom_delta()) } else { 1.0 } * pinch;
        if (zd - 1.0).abs() > 1e-4 {
            let cx = ptr.filter(|p| lanes.contains(*p)).map(|p| p.x).unwrap_or(lanes.center().x);
            let t = x2t(cx);
            let nz = (self.zoom * zd).clamp(0.01, 8.0);
            self.tl_pending = Some((nz, vis.min.x + LABEL_W + t as f32 * 100.0 * nz - cx));
            ui.ctx().request_repaint();
        }

        // fondo de pistas
        painter.rect_filled(vis, 0.0, Color32::from_rgb(26, 27, 30));
        for (i, t) in self.st.tracks.iter().enumerate() {
            let r = Rect::from_x_y_ranges(label_r..=vis.max.x, ty(i)..=ty(i) + TRACK_H);
            let c = if i % 2 == 0 { Color32::from_rgb(33, 34, 38) } else { Color32::from_rgb(29, 30, 34) };
            painter.rect_filled(r, 0.0, if t.muted { Color32::from_rgb(24, 24, 26) } else { c });
            painter.line_segment([pos2(label_r, ty(i) + TRACK_H), pos2(vis.max.x, ty(i) + TRACK_H)], Stroke::new(1.0_f32, Color32::from_gray(45)));
        }
        // cuadrícula
        let step = [0.1, 0.25, 0.5, 1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0, 1200.0].into_iter().find(|s| *s as f32 * pps >= 70.0).unwrap_or(3600.0);
        let t_first = (x2t(vis.min.x + LABEL_W) / step).floor() * step;
        let t_last = x2t(vis.max.x);
        let mut tt = t_first;
        while tt <= t_last {
            let x = t2x(tt);
            if x >= label_r {
                painter.line_segment([pos2(x, ruler_b), pos2(x, vis.max.y)], Stroke::new(1.0_f32, Color32::from_gray(40)));
            }
            tt += step;
        }
        // ---- fondo: selección por recuadro ----
        if bg.drag_started() {
            if let Some(o) = press.filter(|o| lanes.contains(*o)) {
                let base = if multi { self.sel.clone() } else { BTreeSet::new() };
                if !multi {
                    self.clear_sel();
                }
                self.marquee = Some((x2t(o.x), o.y - rect.min.y, base));
            }
        }
        if let (Some((t0, y0, base)), Some(p)) = (self.marquee.clone(), ptr) {
            if down {
                let t1 = x2t(p.x);
                let y1 = p.y - rect.min.y;
                let (ta, tb) = (t0.min(t1), t0.max(t1));
                let (ya, yb) = (y0.min(y1), y0.max(y1));
                let mut set = base;
                for c in &self.st.clips {
                    let Some(ti) = self.st.track_index(c.track) else { continue };
                    let top = RULER_H + ti as f32 * TRACK_H;
                    if c.start < tb && c.end() > ta && top + TRACK_H - 3.0 > ya && top + 3.0 < yb {
                        set.insert(c.id);
                    }
                }
                self.sel_clip = set.iter().next().copied();
                self.sel = set;
                let r = Rect::from_x_y_ranges(t2x(ta)..=t2x(tb), rect.min.y + ya..=rect.min.y + yb).intersect(lanes);
                painter.rect_filled(r, 2.0, ACCENT.gamma_multiply(0.12));
                painter.rect_stroke(r, 2.0, Stroke::new(1.5_f32, ACCENT), StrokeKind::Inside);
                // desplazar al llegar al borde
                if p.x > vis.max.x - 30.0 || p.x < label_r + 10.0 {
                    let dx = if p.x > vis.max.x - 30.0 { 12.0 } else { -12.0 };
                    ui.scroll_with_delta(vec2(-dx, 0.0));
                    ui.ctx().request_repaint();
                }
            }
        }
        if !down {
            self.marquee = None;
        }
        if bg.clicked() && !multi {
            self.clear_sel();
        }
        let paste_id = Id::new("paste_pos");
        if bg.secondary_clicked() {
            if let Some(p) = bg.interact_pointer_pos().filter(|p| lanes.contains(*p)) {
                let ti = y2track(p.y);
                ui.data_mut(|d| d.insert_temp(paste_id, (x2t(p.x), ti)));
            }
        }
        bg.context_menu(|ui| {
            let at: Option<(f64, usize)> = ui.data(|d| d.get_temp(paste_id));
            if ui.add_enabled(!self.clipboard.is_empty() && at.is_some(), Button::new("📌 Pegar aquí")).clicked() {
                if let Some((t, ti)) = at {
                    self.paste_at(t, Some(ti));
                }
                ui.close_menu();
            }
            if ui.add_enabled(!self.clipboard.is_empty(), Button::new("📌 Pegar en el cabezal   (Ctrl+V)")).clicked() {
                self.paste_clip();
                ui.close_menu();
            }
            if ui.button("☑ Seleccionar todo   (Ctrl+A)").clicked() {
                self.select_all();
                ui.close_menu();
            }
            if ui.button("+ Agregar pista").clicked() {
                self.st.add_track();
                ui.close_menu();
            }
        });

        // ---- clips ----
        let clips = self.st.clips.clone();
        let drag_ids: Vec<u64> = self.drag.as_ref().map(|d| d.group.iter().map(|g| g.0).collect()).unwrap_or_default();
        let drag_mode = self.drag.as_ref().map(|d| d.mode);
        let mut menu_action: Option<(u64, u8)> = None;
        let mut sel_rects: Vec<(u64, Rect, Rect)> = Vec::new();
        let mut order: Vec<&Clip> = clips.iter().collect();
        order.sort_by_key(|c| (drag_ids.contains(&c.id), self.sel.contains(&c.id)));
        for c in order {
            let Some(ti) = self.st.track_index(c.track) else { continue };
            let full = Rect::from_x_y_ranges(t2x(c.start)..=t2x(c.end()).max(t2x(c.start) + 4.0), ty(ti) + 3.0..=ty(ti) + TRACK_H - 3.0);
            let r = full.intersect(lanes);
            if r.width() <= 0.0 || r.height() <= 0.0 {
                continue;
            }
            let resp = ui.interact(r, Id::new(("clip", c.id)), Sense::click_and_drag());
            let selected = self.sel.contains(&c.id) || self.sel_clip == Some(c.id);
            let dragging = drag_ids.contains(&c.id);
            let edge = EDGE.min(full.width() / 3.0);
            let zone = |x: f32| {
                if x < full.min.x + edge {
                    DragMode::Left
                } else if x > full.max.x - edge {
                    DragMode::Right
                } else {
                    DragMode::Move
                }
            };
            let hover_zone = resp.hover_pos().map(|p| zone(p.x));
            match (dragging, drag_mode, hover_zone) {
                (true, Some(DragMode::Move), _) => ui.ctx().set_cursor_icon(CursorIcon::Grabbing),
                (true, _, _) | (false, _, Some(DragMode::Left | DragMode::Right)) => ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal),
                (false, _, Some(DragMode::Move)) => ui.ctx().set_cursor_icon(CursorIcon::Grab),
                _ => {}
            }
            if resp.drag_started() {
                let o = press.unwrap_or(r.center());
                let mode = zone(o.x);
                if !selected {
                    if multi {
                        self.toggle_sel(c.id);
                    } else {
                        self.select_only(c.id);
                    }
                }
                self.sel_clip = Some(c.id);
                self.sel.insert(c.id);
                let group: Vec<(u64, f64, usize)> = if mode == DragMode::Move {
                    let ids = self.selected_ids();
                    self.st.clips.iter().filter(|x| ids.contains(&x.id)).filter_map(|x| Some((x.id, x.start, self.st.track_index(x.track)?))).collect()
                } else {
                    vec![(c.id, c.start, ti)]
                };
                self.drag = Some(ItemDrag { id: c.id, mode, start: c.start, len: c.length, offset: c.offset, group });
                self.sel_lib = None;
            }
            if resp.clicked() {
                if multi {
                    self.toggle_sel(c.id);
                } else {
                    self.select_only(c.id);
                }
                self.sel_lib = None;
            }
            resp.context_menu(|ui| {
                if !self.sel.contains(&c.id) {
                    self.select_only(c.id);
                }
                let many = self.sel.len() > 1;
                for (i, label) in [
                    (1u8, "🔪 Dividir en el cabezal"),
                    (2, if many { "✂ Cortar seleccionados" } else { "✂ Cortar" }),
                    (3, if many { "⧉ Duplicar seleccionados" } else { "⧉ Duplicar" }),
                    (4, if many { "📋 Copiar seleccionados" } else { "📋 Copiar" }),
                    (7, if c.muted { "🔊 Activar sonido   (M)" } else { "🔇 Silenciar   (M)" }),
                    (8, "🔗 Unir seleccionados   (Ctrl+J)"),
                    (5, "🎤 Separar voz y música…"),
                    (6, if many { "🗑 Eliminar seleccionados" } else { "🗑 Eliminar" }),
                ] {
                    if i == 6 {
                        ui.separator();
                    }
                    if ui.button(label).clicked() {
                        menu_action = Some((c.id, i));
                        ui.close_menu();
                    }
                }
            });
            let hl = self.highlight.contains_key(&c.id);
            let tc = self.st.tracks[ti].color;
            let muted = c.muted || self.st.tracks[ti].muted;
            self.paint_clip(&painter, x0, Color32::from_rgb(tc[0], tc[1], tc[2]), full, r, c, selected || dragging, hl, resp.hovered(), hover_zone, muted);
            if selected && self.drag.is_none() {
                sel_rects.push((c.id, full, r));
            }
        }
        if let Some((id, a)) = menu_action {
            self.sel_clip = Some(id);
            match a {
                1 => self.split_clip(),
                2 => self.cut_clip(),
                3 => self.duplicate_clip(),
                4 => self.copy_clip(),
                5 => self.open_separation(Some(SepSrc::Clip(id))),
                6 => self.delete_clip(),
                7 => self.toggle_mute_clips(),
                8 => self.join_clips(),
                _ => {}
            }
        }

        // ---- controles del clip seleccionado: línea de volumen y manijas de fundido ----
        let yellow = Color32::from_rgb(255, 214, 80);
        for (id, full, r) in sel_rects {
            if full.width() < 24.0 {
                continue;
            }
            let Some(c) = self.st.clip(id).cloned() else { continue };
            let top = full.min.y + 22.0;
            let bot = full.max.y - 4.0;
            let vy = |v: f32| bot - (v / 2.0) * (bot - top);
            let pc = painter.with_clip_rect(r);
            // volumen: arrastrar la línea arriba/abajo (0 % – 200 %)
            let y = vy(c.fx.volume);
            let lr = Rect::from_x_y_ranges((full.min.x + 14.0).max(r.min.x)..=(full.max.x - 14.0).min(r.max.x), y - 5.0..=y + 5.0);
            let mut vol_active = false;
            if lr.width() > 4.0 {
                let lresp = ui.interact(lr, Id::new(("vol", id)), Sense::click_and_drag()).on_hover_text("Volumen: arrastra arriba/abajo · doble clic = 100 %");
                vol_active = lresp.hovered() || lresp.dragged();
                if vol_active {
                    ui.ctx().set_cursor_icon(CursorIcon::ResizeVertical);
                }
                let mut nv = None;
                if let (true, Some(p)) = (lresp.dragged(), ptr) {
                    let v = ((bot - p.y) / (bot - top) * 2.0).clamp(0.0, 2.0);
                    nv = Some(if (v - 1.0).abs() < 0.04 { 1.0 } else { v });
                }
                if lresp.double_clicked() {
                    nv = Some(1.0);
                }
                if let (Some(v), Some(cm)) = (nv, self.st.clip_mut(id)) {
                    cm.fx.volume = v;
                }
            }
            let c = self.st.clip(id).cloned().unwrap_or(c);
            let y = vy(c.fx.volume);
            pc.line_segment([pos2(full.min.x, y), pos2(full.max.x, y)], Stroke::new(if vol_active { 2.5_f32 } else { 1.5 }, yellow));
            let ly = if y - top > 14.0 { y - 8.0 } else { y + 9.0 };
            pc.text(pos2(r.min.x.max(full.min.x) + 18.0, ly), Align2::LEFT_CENTER, format!("{:.0} %", c.fx.volume * 100.0), FontId::proportional(11.0), yellow);
            // fundidos: bolitas en las esquinas de arriba, se arrastran hacia adentro
            let half = (c.length / 2.0).max(0.0) as f32;
            for (is_in, fval) in [(true, c.fx.fade_in), (false, c.fx.fade_out)] {
                let hx = if is_in { full.min.x + fval * pps } else { full.max.x - fval * pps };
                let hc = pos2(hx.clamp(full.min.x + 7.0, full.max.x - 7.0), full.min.y + 9.0);
                let hr = Rect::from_center_size(hc, vec2(18.0, 18.0)).intersect(r);
                if hr.width() <= 0.0 {
                    continue;
                }
                let tip = if is_in { "Fade in: arrastra hacia la derecha" } else { "Fade out: arrastra hacia la izquierda" };
                let hresp = ui.interact(hr, Id::new(("fade", id, is_in)), Sense::drag()).on_hover_text(tip);
                let act = hresp.hovered() || hresp.dragged();
                if act {
                    ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
                }
                if let (true, Some(p)) = (hresp.dragged(), ptr) {
                    let v = if is_in { (p.x - full.min.x) / pps } else { (full.max.x - p.x) / pps }.clamp(0.0, half);
                    if let Some(cm) = self.st.clip_mut(id) {
                        if is_in {
                            cm.fx.fade_in = v;
                        } else {
                            cm.fx.fade_out = v;
                        }
                    }
                }
                pc.circle(hc, if act { 7.0 } else { 5.5 }, Color32::WHITE, Stroke::new(1.5_f32, Color32::BLACK));
                if act || fval > 0.0 {
                    let txt = format!("{:.2} s", fval);
                    let (al, tx) = if is_in { (Align2::LEFT_CENTER, hc.x + 10.0) } else { (Align2::RIGHT_CENTER, hc.x - 10.0) };
                    pc.text(pos2(tx, full.min.y + 30.0), al, txt, FontId::proportional(10.5), Color32::WHITE);
                }
            }
        }

        // ---- arrastre de clip(s) en curso ----
        if let Some(d) = self.drag.clone() {
            if down {
                if let (Some(o), Some(p)) = (press, ptr) {
                    let dt = ((p.x - o.x) / pps) as f64;
                    let thr = (8.0 / pps) as f64;
                    let ids: Vec<u64> = d.group.iter().map(|g| g.0).collect();
                    let mut cands = vec![0.0, self.playhead];
                    for oc in self.st.clips.iter().filter(|x| !ids.contains(&x.id)) {
                        cands.extend([oc.start, oc.end()]);
                    }
                    let snap_on = self.cfg.snap;
                    let snap = |v: f64| cands.iter().filter(|_| snap_on).copied().filter(|c| (c - v).abs() < thr).min_by(|a, b| (a - v).abs().total_cmp(&(b - v).abs()));
                    let dur = self.st.clip(d.id).and_then(|c| self.audio.get(&c.asset)).map(|a| a.duration());
                    match d.mode {
                        DragMode::Move => {
                            let min_start = d.group.iter().map(|g| g.1).fold(f64::MAX, f64::min);
                            let mut ns = d.start + dt;
                            if let Some(s) = snap(ns) {
                                ns = s;
                            } else if let Some(e) = snap(ns + d.len) {
                                ns = e - d.len;
                            }
                            let shift = (ns - d.start).max(-min_start);
                            let (lo, hi) = d.group.iter().fold((usize::MAX, 0), |(lo, hi), g| (lo.min(g.2), hi.max(g.2)));
                            let dtr = (y2track(p.y) as i64 - y2track(o.y) as i64).clamp(-(lo as i64), n as i64 - 1 - hi as i64);
                            let track_ids: Vec<u64> = self.st.tracks.iter().map(|t| t.id).collect();
                            for (id, s0, tix) in d.group.iter() {
                                if let Some(c) = self.st.clip_mut(*id) {
                                    c.start = s0 + shift;
                                    if let Some(t) = track_ids.get((*tix as i64 + dtr) as usize) {
                                        c.track = *t;
                                    }
                                }
                            }
                        }
                        DragMode::Left => {
                            if let Some(c) = self.st.clip_mut(d.id) {
                                let ratio = c.fx.ratio();
                                let min_start = (d.start - d.offset / ratio).max(0.0);
                                let mut ns = d.start + dt;
                                if let Some(s) = snap(ns) {
                                    ns = s;
                                }
                                // (sin `clamp`: en clips más cortos que 0.05 s sería min > max y entra en pánico)
                                let ns = ns.min(d.start + d.len - 0.05).max(min_start);
                                c.offset = d.offset + (ns - d.start) * ratio;
                                c.length = d.len - (ns - d.start);
                                c.start = ns;
                            }
                        }
                        DragMode::Right => {
                            if let Some(c) = self.st.clip_mut(d.id) {
                                let ratio = c.fx.ratio();
                                let max_len = dur.map(|du| (du - d.offset) / ratio).unwrap_or(d.len).max(0.05);
                                let mut ne = d.start + d.len + dt;
                                if let Some(s) = snap(ne) {
                                    ne = s;
                                }
                                c.length = (ne - d.start).clamp(0.05, max_len);
                            }
                        }
                    }
                    if p.x > vis.max.x - 30.0 {
                        ui.scroll_with_delta(vec2(-12.0, 0.0));
                        ui.ctx().request_repaint();
                    }
                }
            } else {
                self.drag = None;
            }
        }

        // ---- soltar desde la biblioteca ----
        if let (Some(s), Some(p)) = (self.lib_drag, ptr) {
            if lanes.contains(p) {
                let ti = y2track(p.y);
                let len = self.audio.get(&s).map(|d| d.duration()).unwrap_or(1.0);
                let gy = ty(ti.min(n));
                let ghost = Rect::from_x_y_ranges(p.x..=p.x + len as f32 * pps, gy + 3.0..=gy + TRACK_H - 3.0);
                painter.rect_stroke(ghost.intersect(lanes), 6.0, Stroke::new(2.0_f32, ACCENT), StrokeKind::Inside);
                painter.rect_filled(ghost.intersect(lanes), 6.0, ACCENT.gamma_multiply(0.15));
                if released {
                    let track = if ti >= n { self.st.add_track() } else { self.st.tracks[ti].id };
                    self.add_to_timeline(s, Some(track), x2t(p.x));
                    self.lib_drag = None;
                }
            }
        }

        // ---- etiquetas de pistas (fijas a la izquierda) ----
        painter.rect_filled(Rect::from_x_y_ranges(vis.min.x..=label_r, vis.min.y..=vis.max.y), 0.0, Color32::from_rgb(36, 37, 41));
        let tracks = self.st.tracks.clone();
        for (i, t) in tracks.iter().enumerate() {
            let r = Rect::from_x_y_ranges(vis.min.x..=label_r - 1.0, ty(i)..=ty(i) + TRACK_H - 1.0);
            if r.max.y < ruler_b || r.min.y > vis.max.y {
                continue;
            }
            let r_vis = r.intersect(Rect::from_min_max(pos2(vis.min.x, ruler_b), vis.max));
            painter.line_segment([pos2(vis.min.x, r.max.y), pos2(label_r, r.max.y)], Stroke::new(1.0_f32, Color32::from_gray(50)));
            if let Some((tid, txt)) = &mut self.track_renaming {
                if *tid == t.id {
                    let te = ui.put(Rect::from_center_size(r.center(), vec2(LABEL_W - 12.0, 24.0)), egui::TextEdit::singleline(txt));
                    te.request_focus();
                    if te.lost_focus() || ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        let txt = txt.trim().to_string();
                        if !txt.is_empty() {
                            if let Some(tm) = self.st.tracks.iter_mut().find(|x| x.id == t.id) {
                                tm.name = txt;
                            }
                        }
                        self.track_renaming = None;
                    }
                    continue;
                }
            }
            let resp = ui.interact(r_vis, Id::new(("track", t.id)), Sense::click());
            if resp.hovered() {
                painter.rect_filled(r_vis, 0.0, Color32::from_rgb(44, 45, 50));
            }
            let col = if t.muted { Color32::from_gray(110) } else { Color32::from_gray(220) };
            let lp = painter.with_clip_rect(r_vis);
            let tcol = Color32::from_rgb(t.color[0], t.color[1], t.color[2]);
            lp.rect_filled(Rect::from_min_max(r.min, pos2(r.min.x + 4.0, r.max.y)), 0.0, tcol);
            lp.text(pos2(r.min.x + 12.0, r.min.y + 13.0), Align2::LEFT_CENTER, t.name.clone(), FontId::proportional(14.0), col);
            // cuadrito de color: clic para elegir
            let sw = Rect::from_min_size(pos2(r.max.x - 22.0, r.min.y + 5.0), vec2(16.0, 16.0));
            if sw.min.y >= ruler_b {
                let mut c = t.color;
                let cr = ui.scope_builder(egui::UiBuilder::new().id_salt(("swatch", t.id)).max_rect(sw), |ui| {
                    ui.spacing_mut().interact_size = vec2(16.0, 16.0);
                    egui::color_picker::color_edit_button_srgb(ui, &mut c).on_hover_text("Color de la pista")
                });
                if cr.inner.changed() && c != t.color {
                    if let Some(tm) = self.st.tracks.iter_mut().find(|x| x.id == t.id) {
                        tm.color = c;
                    }
                }
            }
            // botón de silencio (clic directo)
            // volumen de la pista
            let vr = Rect::from_min_size(pos2(r.min.x + 8.0, r.min.y + 27.0), vec2(LABEL_W - 24.0, 18.0));
            if vr.min.y >= ruler_b {
                let mut g = t.gain * 100.0;
                let vresp = ui.scope_builder(egui::UiBuilder::new().id_salt(("vol", t.id)).max_rect(vr), |ui| {
                    ui.spacing_mut().interact_size = vec2(vr.width(), 18.0);
                    ui.add_sized(
                        vr.size(),
                        egui::DragValue::new(&mut g).range(0.0..=200.0).speed(0.5).custom_formatter(|v, _| format!("🔊 {v:.0} %")),
                    )
                    .on_hover_text("Volumen de la pista (0–200 %): arrastra, o doble clic para escribir")
                });
                if vresp.inner.changed() {
                    if let Some(tm) = self.st.tracks.iter_mut().find(|x| x.id == t.id) {
                        tm.gain = (g / 100.0).clamp(0.0, 2.0);
                    }
                }
            }
            // solo
            let sr = Rect::from_min_size(pos2(r.min.x + 84.0, r.min.y + 48.0), vec2(22.0, 16.0));
            let sresp = ui.interact(sr.intersect(r_vis), Id::new(("solo", t.id)), Sense::click()).on_hover_text("Solo: oír únicamente las pistas en solo");
            lp.rect_filled(sr, 4.0, if t.solo { GREEN.gamma_multiply(0.45) } else if sresp.hovered() { Color32::from_rgb(55, 57, 63) } else { Color32::from_rgb(44, 45, 50) });
            lp.text(sr.center(), Align2::CENTER_CENTER, "S", FontId::proportional(11.5), if t.solo { GREEN } else { Color32::from_gray(170) });
            if sresp.clicked() {
                if let Some(tm) = self.st.tracks.iter_mut().find(|x| x.id == t.id) {
                    tm.solo = !tm.solo;
                }
            }
            // botones de la pista: silenciar  S
            let tm_click = |ui: &mut Ui, rect: Rect, id: Id, on: bool, on_col: Color32, label: &str, tip: &str| -> bool {
                let rr = ui.interact(rect.intersect(r_vis), id, Sense::click()).on_hover_text(tip);
                let fill = if on { on_col.gamma_multiply(0.35) } else if rr.hovered() { Color32::from_rgb(55, 57, 63) } else { Color32::from_rgb(44, 45, 50) };
                lp.rect_filled(rect, 4.0, fill);
                lp.text(rect.center(), Align2::CENTER_CENTER, label, FontId::proportional(10.5), if on { on_col } else { Color32::from_gray(170) });
                rr.clicked()
            };
            let row_y = r.min.y + 48.0;
            let mute_r = Rect::from_min_size(pos2(r.min.x + 8.0, row_y), vec2(72.0, 16.0));
            let mlabel = if t.muted { "🔇 Silenciada" } else { "🔊 Silenciar" };
            if tm_click(ui, mute_r, Id::new(("mute", t.id)), t.muted, AMBER, mlabel, if t.muted { "Activar el sonido de la pista" } else { "Silenciar el sonido de la pista" }) {
                if let Some(tm) = self.st.tracks.iter_mut().find(|x| x.id == t.id) {
                    tm.muted = !tm.muted;
                }
            }
            if resp.double_clicked() {
                self.track_renaming = Some((t.id, t.name.clone()));
            }
            let resp = resp.on_hover_text("Doble clic: renombrar · clic derecho: opciones");
            resp.context_menu(|ui| {
                if ui.button("✎ Renombrar").clicked() {
                    self.track_renaming = Some((t.id, t.name.clone()));
                    ui.close_menu();
                }
                if ui.button(if t.muted { "🔊 Activar sonido" } else { "🔇 Silenciar" }).clicked() {
                    if let Some(tm) = self.st.tracks.iter_mut().find(|x| x.id == t.id) {
                        tm.muted = !tm.muted;
                    }
                    ui.close_menu();
                }
                if ui.button("🎲 Color al azar").clicked() {
                    if let Some(tm) = self.st.tracks.iter_mut().find(|x| x.id == t.id) {
                        tm.color = random_color();
                    }
                    ui.close_menu();
                }
                if ui.button("☑ Seleccionar clips de esta pista").clicked() {
                    self.sel = self.st.clips.iter().filter(|c| c.track == t.id).map(|c| c.id).collect();
                    self.sel_clip = self.sel.iter().next().copied();
                    ui.close_menu();
                }
                if ui.button("+ Agregar pista").clicked() {
                    self.st.add_track();
                    ui.close_menu();
                }
                ui.separator();
                if ui.add_enabled(tracks.len() > 1, Button::new("🗑 Eliminar pista (y sus clips)")).clicked() {
                    self.st.tracks.retain(|x| x.id != t.id);
                    self.st.clips.retain(|c| c.track != t.id);
                    ui.close_menu();
                }
            });
        }
        let add_r = Rect::from_min_size(pos2(vis.min.x + 8.0, ty(n) + 8.0), vec2(LABEL_W - 16.0, 28.0));
        if add_r.min.y > ruler_b && add_r.max.y < vis.max.y && ui.put(add_r, Button::new("+ Agregar pista")).clicked() {
            self.st.add_track();
        }

        // ---- regla (fija arriba) ----
        let ruler = Rect::from_x_y_ranges(vis.min.x..=vis.max.x, vis.min.y..=ruler_b);
        painter.rect_filled(ruler, 0.0, Color32::from_rgb(40, 41, 46));
        painter.line_segment([pos2(vis.min.x, ruler_b), pos2(vis.max.x, ruler_b)], Stroke::new(1.0_f32, Color32::from_gray(70)));
        let rp = painter.with_clip_rect(Rect::from_min_max(pos2(label_r, vis.min.y), pos2(vis.max.x, ruler_b)));
        let mut tt = t_first;
        while tt <= t_last {
            let x = t2x(tt);
            rp.line_segment([pos2(x, ruler_b - 9.0), pos2(x, ruler_b)], Stroke::new(1.0_f32, Color32::from_gray(150)));
            let sub = t2x(tt + step / 2.0);
            rp.line_segment([pos2(sub, ruler_b - 4.0), pos2(sub, ruler_b)], Stroke::new(1.0_f32, Color32::from_gray(100)));
            let label = if step < 1.0 { format!("{:.2}s", tt) } else { fmt_time(tt).trim_end_matches(".00").to_string() };
            rp.text(pos2(x + 3.0, vis.min.y + 4.0), Align2::LEFT_TOP, label, FontId::monospace(11.0), Color32::from_gray(190));
            tt += step;
        }
        painter.text(pos2(vis.min.x + 8.0, vis.min.y + RULER_H / 2.0), Align2::LEFT_CENTER, "Tiempo", FontId::proportional(12.0), Color32::from_gray(150));
        let ruler_hit = Rect::from_min_max(pos2(label_r, vis.min.y), pos2(vis.max.x, ruler_b));
        let rresp = ui.interact(ruler_hit, Id::new("ruler"), Sense::click_and_drag()).on_hover_cursor(CursorIcon::PointingHand);
        // clic o arrastre en la regla: mover el cabezal
        let resume_id = Id::new("scrub_resume");
        if rresp.drag_started() {
            let playing = self.player.is(PlayMode::Timeline);
            ui.data_mut(|d| d.insert_temp(resume_id, playing));
            self.player.stop();
            self.ruler_drag = Some(None);
        }
        if let (true, Some(p)) = (rresp.dragged(), ptr) {
            self.playhead = x2t(p.x);
        }
        if rresp.drag_stopped() {
            self.ruler_drag = None;
            if ui.data(|d| d.get_temp::<bool>(resume_id)).unwrap_or(false) {
                self.toggle_play();
            }
        }
        if rresp.clicked() {
            if let Some(p) = rresp.interact_pointer_pos() {
                self.playhead = x2t(p.x);
                if self.player.is(PlayMode::Timeline) {
                    self.player.stop();
                    self.toggle_play();
                }
            }
        }

        // ---- región de exportación ----
        if let Some((ra, rb)) = self.st.region {
            let (xa, xb) = (t2x(ra), t2x(rb));
            let strip = Rect::from_x_y_ranges(xa..=xb, vis.min.y..=ruler_b).intersect(Rect::from_min_max(pos2(label_r, vis.min.y), vis.max));
            let body = Rect::from_x_y_ranges(xa..=xb, ruler_b..=vis.max.y).intersect(lanes);
            painter.rect_filled(body, 0.0, AMBER.gamma_multiply(0.10));
            painter.rect_filled(strip, 0.0, AMBER.gamma_multiply(0.35));
            let mut new = (ra, rb);
            for (i, x) in [xa, xb].into_iter().enumerate() {
                let h = Rect::from_x_y_ranges(x - 5.0..=x + 5.0, vis.min.y..=ruler_b);
                if x < label_r - 5.0 || x > vis.max.x + 5.0 {
                    continue;
                }
                let hr = ui.interact(h.intersect(Rect::from_min_max(pos2(label_r, vis.min.y), vis.max)), Id::new(("region-h", i)), Sense::drag()).on_hover_cursor(CursorIcon::ResizeHorizontal);
                if let (true, Some(p)) = (hr.dragged(), ptr) {
                    let t = x2t(p.x);
                    if i == 0 { new.0 = t.min(rb - 0.05) } else { new.1 = t.max(ra + 0.05) }
                }
                painter.rect_filled(Rect::from_x_y_ranges(x - 2.0..=x + 2.0, vis.min.y..=vis.max.y).intersect(Rect::from_min_max(pos2(label_r, vis.min.y), vis.max)), 0.0, AMBER);
                painter.text(pos2(x + if i == 0 { 5.0 } else { -5.0 }, ruler_b - 8.0), if i == 0 { Align2::LEFT_CENTER } else { Align2::RIGHT_CENTER }, if i == 0 { "I" } else { "O" }, FontId::proportional(10.0), Color32::WHITE);
            }
            if new != (ra, rb) {
                self.st.region = Some(new);
            }
        }

        // ---- cabezal ----
        let px = t2x(self.playhead);
        if px >= label_r && px <= vis.max.x {
            painter.line_segment([pos2(px, vis.min.y), pos2(px, vis.max.y)], Stroke::new(2.0_f32, ACCENT));
            let tri = vec![pos2(px - 9.0, vis.min.y), pos2(px + 9.0, vis.min.y), pos2(px, vis.min.y + 14.0)];
            painter.add(egui::Shape::convex_polygon(tri, ACCENT, Stroke::NONE));
        }
        if self.st.clips.is_empty() && self.lib_drag.is_none() {
            painter.text(
                pos2(label_r + 20.0, ty(0) + TRACK_H / 2.0),
                Align2::LEFT_CENTER,
                "Arrastra aquí un audio de la Biblioteca",
                FontId::proportional(15.0),
                Color32::from_gray(110),
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_clip(&self, painter: &egui::Painter, ox: f32, col: Color32, full: Rect, vis: Rect, c: &Clip, selected: bool, hl: bool, hovered: bool, zone: Option<DragMode>, muted: bool) {
        let p = painter.with_clip_rect(vis.expand(2.0));
        let col = if muted { Color32::from_gray(95) } else { col };
        let body = col.gamma_multiply(if muted { 0.25 } else if selected { 0.55 } else { 0.38 });
        p.rect_filled(full, 6.0, Color32::from_rgb(24, 25, 28));
        p.rect_filled(full, 6.0, body);
        let header = Rect::from_min_max(full.min, pos2(full.max.x, full.min.y + 18.0));
        p.rect_filled(header, egui::CornerRadius { nw: 6, ne: 6, sw: 0, se: 0 }, col.gamma_multiply(if selected { 1.0 } else { 0.8 }));
        let tp = p.with_clip_rect(header.intersect(vis).shrink2(vec2(4.0, 0.0)));
        let title = if muted { format!("🔇 {}", c.name) } else { c.name.clone() };
        let tx = vis.min.x.max(full.min.x) + if selected { 16.0 } else { 6.0 };
        tp.text(pos2(tx, header.center().y), Align2::LEFT_CENTER, title, FontId::proportional(13.0), Color32::BLACK);
        let wave = Rect::from_min_max(pos2(full.min.x, header.max.y + 2.0), full.max - vec2(0.0, 3.0));
        if let Some(d) = self.audio.get(&c.asset) {
            let pps = full.width() as f64 / c.length.max(1e-6);
            let ratio = c.fx.ratio();
            let (mid, hh) = (wave.center().y, wave.height() * 0.5);

            // columnas fijas respecto al origen del timeline: no "bailan" al desplazar
            const COL: f32 = 2.0;
            let xs = vis.min.x.max(full.min.x);
            let xe = vis.max.x.min(full.max.x);
            let mut x = ox + ((xs - ox) / COL).floor() * COL;
            let wc = Color32::from_white_alpha(if muted { 55 } else { 170 });
            // forma de onda como una sola franja continua (sin huecos que parpadeen)
            let mut mesh = egui::Mesh::default();
            while x <= xe + COL {
                let xc = x.clamp(xs, xe);
                let t = ((xc - full.min.x) as f64 / pps).clamp(0.0, c.length.max(0.0));
                let s0 = c.offset + t * ratio;
                let s1 = s0 + (COL as f64 / pps) * ratio;
                let mut g = c.fx.volume.min(2.0) / 2.0 * 1.6;
                if c.fx.fade_in > 0.0 && t < c.fx.fade_in as f64 {
                    g *= (t / c.fx.fade_in as f64) as f32;
                }
                let to_end = c.length - t;
                if c.fx.fade_out > 0.0 && to_end < c.fx.fade_out as f64 {
                    g *= (to_end / c.fx.fade_out as f64) as f32;
                }
                let pk = ((d.peak(s0, s1) * g).min(1.0) * hh).max(0.5);
                let n = mesh.vertices.len() as u32;
                mesh.colored_vertex(pos2(xc, mid - pk), wc);
                mesh.colored_vertex(pos2(xc, mid + pk), wc);
                if n >= 2 {
                    mesh.add_triangle(n - 2, n - 1, n);
                    mesh.add_triangle(n - 1, n, n + 1);
                }
                if xc >= xe {
                    break;
                }
                x += COL;
            }
            p.add(mesh);
            // fundidos: esquina oscurecida + línea, como en los editores de audio y video
            let shade = Color32::from_black_alpha(120);
            let fs = Stroke::new(1.5_f32, Color32::from_white_alpha(220));
            if c.fx.fade_in > 0.0 {
                let fx = full.min.x + (c.fx.fade_in as f64 * pps) as f32;
                p.add(egui::Shape::convex_polygon(vec![pos2(full.min.x, wave.min.y), pos2(fx, wave.min.y), pos2(full.min.x, wave.max.y)], shade, Stroke::NONE));
                p.line_segment([pos2(full.min.x, wave.max.y), pos2(fx, wave.min.y)], fs);
            }
            if c.fx.fade_out > 0.0 {
                let fx = full.max.x - (c.fx.fade_out as f64 * pps) as f32;
                p.add(egui::Shape::convex_polygon(vec![pos2(fx, wave.min.y), pos2(full.max.x, wave.min.y), pos2(full.max.x, wave.max.y)], shade, Stroke::NONE));
                p.line_segment([pos2(fx, wave.min.y), pos2(full.max.x, wave.max.y)], fs);
            }
        } else if !self.audio.contains_key(&c.asset) {
            p.text(full.center(), Align2::CENTER_CENTER, "cargando…", FontId::proportional(12.0), Color32::WHITE);
        }
        if muted {
            // rayado diagonal + aviso
            let hp = p.with_clip_rect(wave.intersect(vis));
            let hcol = Color32::from_white_alpha(28);
            let mut x = full.min.x - wave.height();
            while x < full.max.x {
                hp.line_segment([pos2(x, wave.max.y), pos2(x + wave.height(), wave.min.y)], Stroke::new(1.0_f32, hcol));
                x += 9.0;
            }
            let lab = pos2(vis.min.x.max(full.min.x) + 8.0, wave.center().y);
            hp.text(lab, Align2::LEFT_CENTER, "SILENCIADO", FontId::proportional(12.0), Color32::from_gray(170));
        }
        let edge = EDGE.min(full.width() / 3.0);
        for (side, er) in [
            (DragMode::Left, Rect::from_min_max(full.min, pos2(full.min.x + edge, full.max.y))),
            (DragMode::Right, Rect::from_min_max(pos2(full.max.x - edge, full.min.y), full.max)),
        ] {
            if hovered || selected {
                let active = hovered && zone == Some(side);
                p.rect_filled(er.shrink2(vec2(2.0, 22.0)), 2.0, Color32::from_white_alpha(if active { 200 } else { 70 }));
            }
        }
        let stroke = if selected {
            Stroke::new(2.5_f32, Color32::WHITE)
        } else if hl {
            Stroke::new(2.5_f32, GREEN)
        } else if hovered {
            Stroke::new(1.5_f32, Color32::from_white_alpha(140))
        } else {
            Stroke::new(1.0_f32, col)
        };
        p.rect_stroke(full, 6.0, stroke, StrokeKind::Inside);
    }
}
