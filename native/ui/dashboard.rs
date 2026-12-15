use super::*;

fn field(ui: &mut Ui, text: &str) {
    let (r, _) = ui.allocate_exact_size(vec2(86., 36.), Sense::hover());
    ui.painter().text(
        r.left_center(),
        Align2::LEFT_CENTER,
        text,
        FontId::proportional(14.),
        MUTED,
    );
}
fn control(ui: &mut Ui, text: &str, width: f32) -> bool {
    ui.add_sized(vec2(width, 36.), Button::new(ink(text)).corner_radius(9))
        .clicked()
}

impl App {
    pub(super) fn compare_results(&mut self, ui: &mut Ui) {
        if self.scores.is_empty() || self.s.proxy() {
            return;
        }
        let mut rows: Vec<_> = self.scores.iter().collect();
        rows.sort_by_key(|(_, time)| time.unwrap_or(u64::MAX));
        let passed = rows.iter().filter(|(_, ms)| ms.is_some()).count();
        let mut picked = None;
        box_ui(ui, |ui| {
            CollapsingHeader::new(format!(
                "Результаты подбора    ·    Прошли проверки {passed} из {}",
                rows.len()
            ))
            .id_salt("comparison")
            .show(ui, |ui| {
                note(
                    ui,
                    "Суммарное время сетевых проб. Нажмите на стратегию, чтобы выбрать её.",
                );
                ScrollArea::vertical()
                    .id_salt("times")
                    .max_height(207.)
                    .show(ui, |ui| {
                        for (name, score) in rows {
                            ui.horizontal(|ui| {
                                if ui
                                    .selectable_label(
                                        *name == self.s.strategy,
                                        catalog::label(name),
                                    )
                                    .clicked()
                                {
                                    picked = Some(name.clone());
                                }
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if let Some(ms) = score {
                                        ui.colored_label(GREEN, format!("{ms} мс"));
                                    } else {
                                        ui.colored_label(RED, "Не пройдены");
                                    }
                                });
                            });
                        }
                    });
            });
        });
        if let Some(name) = picked {
            self.choose_profile(name);
        }
    }
    pub(super) fn select_backend(&mut self, proxy: bool) {
        if proxy == self.s.proxy() {
            return;
        }
        if self.base || self.tg || self.auto {
            self.confirm = Some((
                "Остановить подключения и автозапуск ByPass для смены режима?".into(),
                Task::ChangeBackend,
            ));
        } else {
            self.queue(Task::ChangeBackend);
        }
    }
    pub(super) fn engine_controls(&mut self, ui: &mut Ui) {
        let proxy = self.s.proxy();
        let gap = 8.;
        ui.spacing_mut().item_spacing.x = gap;
        ui.spacing_mut().item_spacing.y = 8.;
        let space = ui.available_width() - 86. - gap;
        let action = ((space - 2. * gap) * 0.25).clamp(120., 165.);
        let choice = space - 2. * (action + gap);
        ui.horizontal(|ui| {
            field(ui, "Ядро");
            for (value, label) in [
                (
                    false,
                    if self.core_error.is_some() {
                        "zapret · нет файлов".into()
                    } else {
                        format!("zapret  {}", self.core)
                    },
                ),
                (
                    true,
                    if self.proxy_ready {
                        "ByeDPI  0.17.3"
                    } else {
                        "ByeDPI  ·  нет файлов"
                    }
                    .to_owned(),
                ),
            ] {
                let active = value == proxy;
                let tone = if active { GOLD } else { MUTED };
                let fill = if active {
                    GOLD.gamma_multiply(0.13)
                } else {
                    ui.visuals().widgets.inactive.weak_bg_fill
                };
                if ui
                    .add(
                        Button::new(RichText::new(label).color(tone))
                            .fill(fill)
                            .corner_radius(9)
                            .min_size(vec2(((choice - gap) * 0.5).max(145.), 36.)),
                    )
                    .clicked()
                {
                    self.select_backend(value);
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.link("Обновления").clicked() {
                    self.page = 3;
                }
            });
        });
        if proxy && !self.proxy_ready {
            ui.colored_label(
                GOLD,
                "ByeDPI отсутствует. Извлеките весь архив ByPass вместе с папкой data.",
            );
            if btn(ui, "Проверить папку") {
                self.reload();
            }
            return;
        }
        if !proxy && self.core_error.is_some() {
            self.recovery(ui);
            return;
        }
        ui.horizontal(|ui| {
            field(ui, "Стратегия");
            if proxy {
                ui.add_enabled_ui(!self.base, |ui| {
                    ComboBox::from_id_salt("proxy")
                        .width(choice)
                        .selected_text(&self.s.proxy_strategy)
                        .show_ui(ui, |ui| {
                            for m in network::MODES {
                                ui.selectable_value(&mut self.s.proxy_strategy, m.into(), m);
                            }
                        });
                });
            } else {
                let name = if self.profiles.contains(&self.s.strategy) {
                    catalog::label(&self.s.strategy)
                } else {
                    "Выбрать"
                };
                let (r, response) = ui.allocate_exact_size(vec2(choice, 36.), Sense::click());
                let p = ui.painter();
                p.rect_filled(
                    r,
                    9,
                    if response.hovered() {
                        ui.visuals().widgets.hovered.weak_bg_fill
                    } else {
                        ui.visuals().widgets.inactive.weak_bg_fill
                    },
                );
                let count = r.right_center() - vec2(38., 0.);
                p.text(
                    count,
                    Align2::CENTER_CENTER,
                    self.profiles.len(),
                    FontId::proportional(14.),
                    GOLD,
                );
                let arrow = r.right_center() - vec2(15., 0.);
                p.add(Shape::line(
                    vec![
                        arrow - vec2(5., 2.),
                        arrow + vec2(0., 3.),
                        arrow + vec2(5., -2.),
                    ],
                    (1.7, MUTED),
                ));
                let label = r.shrink2(vec2(11., 0.));
                let font = FontId::proportional(15.);
                let mut job = egui::text::LayoutJob::simple_singleline(
                    name.to_string(),
                    font,
                    Color32::WHITE,
                );
                job.wrap.max_width = (choice - 70.).max(40.);
                job.wrap.max_rows = 1;
                job.wrap.overflow_character = Some('…');
                let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
                let clip = Rect::from_min_max(label.min, pos2(count.x - 17., label.max.y));
                p.with_clip_rect(clip).galley(
                    label.left_center() - vec2(0., galley.size().y * 0.5),
                    galley,
                    Color32::WHITE,
                );
                if response
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text(format!(
                        "{} · открыть все стратегии",
                        self.s.strategy.trim_end_matches(".bat")
                    ))
                    .clicked()
                {
                    self.picker = true;
                    self.group = 0;
                    self.query.clear();
                }
                if control(ui, "Автоподбор", action) {
                    self.skip.clear();
                    self.queue(Task::Choose(true, vec![]));
                }
                if control(ui, "Сравнить все", action) {
                    self.skip.clear();
                    self.queue(Task::Choose(false, vec![]));
                }
            }
        });
        if self.base && !proxy {
            ui.horizontal(|ui| {
                field(ui, "Результат");
                let saved = self.s.working_strategy == self.s.strategy
                    && self.s.working_strategy_engine == self.s.engine;
                if saved {
                    ui.add_sized(
                        vec2(choice, 36.),
                        Button::new(RichText::new("Запомнена").color(GREEN))
                            .fill(GREEN.gamma_multiply(0.08))
                            .sense(Sense::hover())
                            .corner_radius(9),
                    );
                } else if control(ui, "Запомнить стратегию", choice) {
                    self.s.working_strategy = self.s.strategy.clone();
                    self.s.working_strategy_engine = self.s.engine.clone();
                    self.note("Стратегия будет первой при следующем подборе", false);
                }
                if control(ui, "Не работает, искать дальше", action * 2. + gap)
                {
                    self.skip.push(self.s.strategy.clone());
                    self.queue(Task::Choose(true, self.skip.clone()));
                }
            });
        }
        if !proxy && !self.profiles.contains(&self.s.strategy) {
            ui.colored_label(GOLD, "Сохранённая стратегия не найдена. Выберите другую.");
        }
    }

    pub(super) fn recovery(&mut self, ui: &mut Ui) {
        if let Some(reason) = &self.core_error {
            ui.add(Label::new(RichText::new(reason).color(GOLD)).wrap());
            ui.horizontal_wrapped(|ui|{
                if btn(ui,"Проверить папку"){self.reload();}
                if catalog::BUNDLED && btn(ui,"Восстановить ядро"){
                    self.confirm=Some(("Распаковать проверенное ядро zapret 2.0.0 в новую папку и переключиться на него? Прежние файлы и пользовательские списки сохранятся.".into(),Task::Restore));
                }
            });
            if !catalog::BUNDLED {
                note(ui, "Распакуйте архив ByPass целиком вместе с папкой data.");
            }
        }
    }
    pub(super) fn strategy_picker(&mut self, ctx: &Context) {
        let mut picked = None;
        let modal = dialog(ctx, "pick").show(ctx, |ui| {
            ui.set_width(650.);
            ui.horizontal(|ui| {
                title(ui, "Стратегии zapret");
                note(ui, format!("Всего {}", self.profiles.len()));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if btn(ui, "Закрыть") {
                        self.picker = false;
                    }
                });
            });
            ui.add(
                TextEdit::singleline(&mut self.query)
                    .margin(Margin::symmetric(12, 9))
                    .desired_width(f32::INFINITY)
                    .hint_text("Найти по названию"),
            );
            ui.horizontal_wrapped(|ui| {
                for (id, name) in catalog::GROUPS.iter().enumerate() {
                    ui.selectable_value(&mut self.group, id, *name);
                }
            });
            let needle = self.query.trim().to_ascii_lowercase();
            let matches: Vec<_> = self
                .profiles
                .iter()
                .filter(|name| {
                    (self.group == 0 || self.group == catalog::category(name))
                        && name.to_ascii_lowercase().contains(&needle)
                })
                .collect();
            if matches.is_empty() {
                note(ui, "Совпадений нет. Измените запрос или выберите «Все».");
            }
            let viewport_height = (ctx.content_rect().height() - 224.).clamp(200., 357.);
            ScrollArea::vertical()
                .id_salt(("choices", self.group, &needle))
                .min_scrolled_height(viewport_height)
                .max_height(viewport_height)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.set_width(632.);
                    for group in matches.chunks(3) {
                        ui.horizontal(|ui| {
                            for &name in group {
                                let selected = name == &self.s.strategy;
                                let label = RichText::new(catalog::label(name))
                                    .size(14.)
                                    .color(if selected { GOLD } else { Color32::WHITE });
                                let mut button = Button::new(label)
                                    .min_size(vec2(203., 35.))
                                    .corner_radius(8);
                                if selected {
                                    button = button
                                        .fill(GOLD.gamma_multiply(0.12))
                                        .stroke((1., GOLD.gamma_multiply(0.65)));
                                }
                                if ui
                                    .add(button)
                                    .on_hover_text(name.trim_end_matches(".bat"))
                                    .clicked()
                                {
                                    picked = Some(name.clone());
                                }
                            }
                        });
                    }
                });
            if self.base {
                note(ui, "Смена стратегии потребует переподключения.");
            }
        });
        if modal.should_close() {
            self.picker = false;
        }
        if let Some(choice) = picked {
            self.picker = false;
            self.choose_profile(choice);
        }
    }
    fn choose_profile(&mut self, choice: String) {
        if choice != self.s.strategy {
            self.skip.clear();
            if self.base {
                self.confirm = Some((
                    format!(
                        "Переподключиться со стратегией {}?",
                        catalog::label(&choice)
                    ),
                    Task::Apply(choice),
                ));
            } else {
                self.queue(Task::Apply(choice));
            }
        }
    }

    pub(super) fn telegram(&mut self, ui: &mut Ui) {
        if self.s.proxy() {
            box_ui(ui, |ui| {
                title(ui, "Telegram Desktop");
                note(ui,"Для отдельного подключения Telegram выберите zapret. В режиме ByeDPI доступен только браузер.");
                if btn(ui, "Перейти на zapret") {
                    self.select_backend(false);
                }
            });
            return;
        }
        box_ui(ui, |ui| {
            ui.horizontal(|ui| {
                let color = if self.tg { GREEN } else { MUTED };
                let (r, _) = ui.allocate_exact_size(vec2(15., 48.), Sense::hover());
                ui.painter().circle_filled(r.center(), 5., color);
                title(
                    ui,
                    if self.tg {
                        "Telegram подключён"
                    } else {
                        "Telegram отключён"
                    },
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .add_enabled_ui(self.tg || self.core_error.is_none(), |ui| {
                            primary(
                                ui,
                                if self.tg {
                                    "Отключить"
                                } else {
                                    "Подключить"
                                },
                                if self.tg { GREEN } else { GOLD },
                            )
                        })
                        .inner
                    {
                        self.queue(Task::Telegram(!self.tg));
                    }
                });
            });
            self.recovery(ui);
            note(ui,"Работает отдельно от YouTube и Discord. После включения перезапустите Telegram Desktop и проверьте сообщения и вложения.");
        });
        box_ui(ui, |ui| {
            title(ui, "Медиа и файлы");
            let mut relay = self.relay;
            if ui
                .add_enabled(
                    self.core_error.is_none(),
                    Checkbox::new(&mut relay, "Разрешить резервный ретранслятор Flowseal"),
                )
                .changed()
            {
                if relay {
                    self.confirm=Some(("При сбое прямого соединения ретранслятор сможет видеть ваш IP-адрес, время и объём передачи. Разрешить?".into(),Task::Relay(true)));
                } else {
                    self.queue(Task::Relay(false));
                }
            }
            note(ui,"Включайте резервный маршрут, если сообщения приходят, а фото или файлы не загружаются. Звонки не поддерживаются.");
        });
        note(
            ui,
            "Для работы оставьте ByPass в трее. При выходе подключение Telegram закроется.",
        );
    }
}
