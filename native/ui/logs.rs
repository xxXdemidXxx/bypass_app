use super::*;

impl App {
    fn feedback(&mut self, ui: &Ui, text: impl Into<String>) {
        self.log.feedback = text.into();
        self.feedback_until = ui.input(|i| i.time) + 5.;
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs(5));
    }
    pub(super) fn journal(&mut self, ui: &mut Ui) {
        let has_entries = !self.log.entries.is_empty();
        ui.horizontal(|ui| {
            ui.selectable_value(
                &mut self.log.only_errors,
                false,
                format!(
                    "{}  {}",
                    if self.log.dropped > 0 {
                        "Последние"
                    } else {
                        "Все"
                    },
                    self.log.entries.len()
                ),
            );
            ui.selectable_value(
                &mut self.log.only_errors,
                true,
                format!("Ошибки  {}", self.log.errors),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_enabled_ui(has_entries, |ui| {
                    if btn(ui, "Очистить") {
                        self.log = Journal::default();
                        self.message.clear();
                        self.failed = false;
                    }
                    if btn(ui, "Скопировать") {
                        ui.ctx()
                            .copy_text(self.log.report(&self.s, &self.core, self.base));
                        self.feedback(ui, "Журнал скопирован");
                    }
                });
            });
        });
        // Reserve a single footer row and leave only whole event rows visible at rest.
        let height = ((ui.available_height() - 48. - 38.) / 36.).floor().max(3.) * 36.;
        box_ui(ui, |ui| {
            ui.set_height(height);
            let log = &self.log;
            let filtered = if log.only_errors {
                Some(log.entries.iter().filter(|e| e.error).collect::<Vec<_>>())
            } else {
                None
            };
            let count = filtered.as_ref().map_or(log.entries.len(), Vec::len);
            if count == 0 {
                ui.centered_and_justified(|ui| {
                    note(
                        ui,
                        if log.only_errors {
                            "В журнале нет ошибок"
                        } else {
                            "Здесь появятся события текущего сеанса"
                        },
                    )
                });
                return;
            }
            ui.spacing_mut().item_spacing.y = 2.;
            let mut selected = None;
            ScrollArea::vertical()
                .id_salt(("events", log.only_errors))
                .auto_shrink([false, false])
                .max_height(height)
                .show_rows(ui, 34., count, |ui, range| {
                    for i in range {
                        let e = if let Some(rows) = &filtered {
                            rows[i]
                        } else {
                            &log.entries[i]
                        };
                        let (r, response) = ui.allocate_exact_size(
                            vec2(ui.available_width() - 5., 34.),
                            Sense::click(),
                        );
                        let p = ui.painter();
                        if response.hovered() {
                            p.rect_filled(r, 6, ui.visuals().widgets.inactive.weak_bg_fill);
                        }
                        let color = if e.error { RED } else { MUTED };
                        p.circle_filled(r.left_center() + vec2(9., 0.), 3.5, color);
                        p.text(
                            r.left_center() + vec2(24., 0.),
                            Align2::LEFT_CENTER,
                            &e.time[11..],
                            FontId::monospace(14.),
                            MUTED,
                        );
                        let text_rect =
                            Rect::from_min_max(r.min + vec2(111., 0.), r.max - vec2(20., 0.));
                        let mut job = egui::text::LayoutJob::simple_singleline(
                            e.summary.clone(),
                            FontId::proportional(14.5),
                            if e.error {
                                RED
                            } else {
                                ui.visuals().text_color()
                            },
                        );
                        job.wrap.max_width = text_rect.width();
                        job.wrap.max_rows = 1;
                        job.wrap.overflow_character = Some('…');
                        let g = ui.fonts_mut(|fonts| fonts.layout_job(job));
                        p.galley(
                            text_rect.left_center() - vec2(0., g.size().y * 0.5),
                            g,
                            Color32::WHITE,
                        );
                        let end = r.right_center() - vec2(9., 0.);
                        p.add(Shape::line(
                            vec![end - vec2(3., 4.), end + vec2(1., 0.), end - vec2(3., -4.)],
                            (1.3, MUTED),
                        ));
                        if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                            selected = Some(e.clone());
                        }
                    }
                });
            if selected.is_some() {
                self.log.selected = selected;
            }
        });
        ui.horizontal(|ui| {
            ui.set_height(32.);
            note(ui, "Поддержка");
            if ui
                .link(RichText::new(journal::SUPPORT).size(14.))
                .on_hover_text("Скопировать адрес разработчика")
                .clicked()
            {
                ui.ctx().copy_text(journal::SUPPORT.to_owned());
                self.feedback(ui, "Адрес скопирован");
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add_enabled(
                        has_entries,
                        Button::new(ink("Сохранить TXT").size(14.)).corner_radius(8),
                    )
                    .on_hover_text("Сохранить весь доступный журнал для отправки разработчику")
                    .clicked()
                {
                    match journal::save(&self.log.report(&self.s, &self.core, self.base)) {
                        Ok(true) => {
                            self.feedback(ui, "Файл сохранён. Проверьте его и приложите к письму.")
                        }
                        Ok(false) => (),
                        Err(e) => self.feedback(ui, format!("Ошибка сохранения · {e:#}")),
                    }
                }
            });
        });
    }
    pub(super) fn log_details(&mut self, ctx: &Context) {
        let Some(e) = &self.log.selected else { return };
        let dialog = dialog(ctx, "log-entry").show(ctx, |ui| {
            ui.set_width(600.);
            title(
                ui,
                if e.error {
                    "Ошибка"
                } else {
                    "Событие"
                },
            );
            note(ui, &e.time);
            ScrollArea::vertical()
                .max_height((ctx.content_rect().height() - 224.).min(330.))
                .show(ui, |ui| {
                    ui.set_width(576.);
                    ui.add(Label::new(&e.text).wrap().selectable(true));
                });
            ui.horizontal(|ui| {
                if btn(ui, "Копировать запись") {
                    ui.ctx().copy_text(Journal::clean(&e.text));
                }
                btn(ui, "Закрыть")
            })
            .inner
        });
        if dialog.inner || dialog.should_close() {
            self.log.selected = None;
        }
    }
}
