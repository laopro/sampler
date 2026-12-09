//! Pantalla de inicio: proyecto nuevo, abrir y recientes.
use eframe::egui::{self, Align2, Color32, CursorIcon, FontId, Frame, Rect, RichText, Sense, Stroke, StrokeKind, pos2, vec2};

use crate::app::*;

impl App {
    pub fn welcome_ui(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default().frame(Frame::new().fill(Color32::from_rgb(22, 23, 26))).show(ctx, |ui| {
            let area = ui.available_rect_before_wrap();
            let card = vec2(290.0, 240.0);
            let top = area.center().y - (card.y / 2.0 + 70.0);
            let p = ui.painter();
            p.text(pos2(area.center().x, top), Align2::CENTER_TOP, "Sampler", FontId::proportional(36.0), Color32::WHITE);
            p.text(pos2(area.center().x, top + 46.0), Align2::CENTER_TOP, "Mezclas y memes con audio", FontId::proportional(17.0), Color32::from_gray(150));
            let y = top + 92.0;
            let x0 = area.center().x - card.x / 2.0;
            let cards = [("🎵", "Proyecto nuevo", "Mezcla audios, separa voz y música,\nrecorta y arma memes de audio.", Color32::from_rgb(168, 85, 247))];
            for (i, (icon, title, desc, col)) in cards.into_iter().enumerate() {
                let r = Rect::from_min_size(pos2(x0, y), card);
                let resp = ui.interact(r, egui::Id::new(("home-card", i)), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
                let hov = resp.hovered();
                let p = ui.painter();
                p.rect_filled(r, 14.0, if hov { Color32::from_rgb(44, 45, 52) } else { Color32::from_rgb(34, 35, 40) });
                p.rect_stroke(r, 14.0, Stroke::new(if hov { 2.0_f32 } else { 1.0 }, if hov { col } else { Color32::from_gray(60) }), StrokeKind::Inside);
                let ic = pos2(r.center().x, r.min.y + 68.0);
                p.circle_filled(ic, 40.0, col.gamma_multiply(if hov { 0.35 } else { 0.22 }));
                p.text(ic, Align2::CENTER_CENTER, icon, FontId::proportional(40.0), col);
                p.text(pos2(r.center().x, r.min.y + 132.0), Align2::CENTER_TOP, title, FontId::proportional(22.0), Color32::WHITE);
                p.text(pos2(r.center().x, r.min.y + 168.0), Align2::CENTER_TOP, desc, FontId::proportional(13.5), Color32::from_gray(160));
                if resp.clicked() {
                    self.start_new();
                }
            }
            let br = Rect::from_center_size(pos2(area.center().x, y + card.y + 44.0), vec2(200.0, 32.0));
            if ui.put(br, egui::Button::new(RichText::new("📂 Abrir proyecto…").size(14.0))).clicked() {
                self.open_dialog();
            }
            // proyectos recientes
            let recents = self.recents();
            if !recents.is_empty() {
                let top = br.max.y + 18.0;
                let rr = Rect::from_min_max(pos2(area.center().x - 230.0, top), pos2(area.center().x + 230.0, area.max.y - 8.0));
                if rr.height() > 30.0 {
                    let mut open = None;
                    ui.scope_builder(egui::UiBuilder::new().max_rect(rr), |ui| {
                        ui.label(RichText::new("Proyectos recientes").color(Color32::from_gray(150)));
                        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                            for p in &recents {
                                let name = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
                                let folder = p.parent().map(|d| d.display().to_string()).unwrap_or_default();
                                let r = ui.add(egui::Button::new(RichText::new(format!("{name}   ·   {folder}"))).min_size(vec2(rr.width() - 14.0, 26.0)));
                                if r.on_hover_text(p.display().to_string()).clicked() {
                                    open = Some(p.clone());
                                }
                            }
                        });
                    });
                    if let Some(p) = open {
                        self.load_project(&p);
                    }
                }
            }
            // copia de recuperación de un cierre inesperado
            if self.recovery.is_some() {
                let bw = 560.0f32.min(area.width() - 20.0);
                let b = Rect::from_min_size(pos2(area.center().x - bw / 2.0, area.min.y + 16.0), vec2(bw, 46.0));
                ui.painter().rect_filled(b, 8.0, AMBER.gamma_multiply(0.18));
                ui.painter().rect_stroke(b, 8.0, Stroke::new(1.5_f32, AMBER), StrokeKind::Inside);
                let (mut rec, mut disc) = (false, false);
                ui.scope_builder(egui::UiBuilder::new().max_rect(b.shrink2(vec2(12.0, 8.0))), |ui| {
                    ui.horizontal_centered(|ui| {
                        ui.label(RichText::new("⚠ Recuperar proyecto sin guardar").strong().color(AMBER));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            disc = ui.button("Descartar").clicked();
                            rec = ui.add(primary_button("Recuperar")).clicked();
                        });
                    });
                });
                if rec {
                    self.recover();
                } else if disc {
                    self.discard_recovery();
                }
            }
        });
    }
}
