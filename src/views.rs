use crate::{
    files::Dump,
    report::{Filter, GroupBy, Kind, Report, Results, Source},
};
use chrono::{Days, NaiveDate};
use pulse_ui::{Palette, badge, egui::*, empty, item, panel, property, row, section, small};

#[derive(Default)]
pub struct View {
    pub detail: Option<usize>,
    filter: Filter,
    mode: GroupBy,
    cached: Option<(Filter, GroupBy)>,
    results: Results,
    timeline_page: usize,
    groups_page: usize,
}

fn pages(ui: &mut Ui, index: &mut usize, count: usize) -> std::ops::Range<usize> {
    let last = count.saturating_sub(1) / 40;
    *index = (*index).min(last);
    if last > 0 {
        ui.horizontal(|ui| {
            if ui
                .add_enabled(*index > 0, Button::new("Previous"))
                .clicked()
            {
                *index -= 1;
            }
            ui.label(format!("Page {} of {}", *index + 1, last + 1));
            if ui.add_enabled(*index < last, Button::new("Next")).clicked() {
                *index += 1;
            }
        });
    }
    *index * 40..count.min((*index + 1) * 40)
}

impl View {
    pub fn show(&mut self, ui: &mut Ui, t: Palette, report: &Report, page: &mut usize) {
        if report.events.is_empty() {
            empty(
                ui,
                t,
                "\u{e946}",
                "No records in this report",
                "Check access and coverage under Sources, or open another report.",
            );
            return;
        }
        panel(ui, t, |ui| {
            pulse_ui::search(
                ui,
                &mut self.filter.query,
                "Search apps, modules, codes, messages or dates",
                ui.available_width() - 22.,
            );
            ui.horizontal_wrapped(|ui| {
                ComboBox::from_id_salt("kind")
                    .width(154.)
                    .selected_text(self.filter.kind.map_or("All types", Kind::label))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.filter.kind, None, "All types");
                        for kind in Kind::ALL {
                            ui.selectable_value(&mut self.filter.kind, Some(kind), kind.label());
                        }
                    });
                ComboBox::from_id_salt("source")
                    .width(135.)
                    .selected_text(self.filter.source.map_or("All sources", Source::name))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.filter.source, None, "All sources");
                        for source in Source::ALL {
                            ui.selectable_value(
                                &mut self.filter.source,
                                Some(source),
                                source.name(),
                            );
                        }
                    });
                let range = if self.filter.days == 0 {
                    "All dates".into()
                } else {
                    format!("Last {} days", self.filter.days)
                };
                ComboBox::from_id_salt("range")
                    .width(132.)
                    .selected_text(range)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.filter.days, 0, "All dates");
                        for days in [7, 30, 90] {
                            ui.selectable_value(
                                &mut self.filter.days,
                                days,
                                format!("Last {days} days"),
                            );
                        }
                    })
                    .response
                    .on_hover_text("UTC calendar days through capture time");
                if ui.button("Reset").clicked() {
                    self.filter = Filter::default();
                }
            });
            if let Some(date) = self.filter.day
                && ui.button(format!("{date}  ·  Clear day")).clicked()
            {
                self.filter.day = None;
            }
            if let Some((_, key)) = &self.filter.group
                && ui
                    .horizontal(|ui| {
                        let clear = ui.button("Clear group").clicked();
                        ui.add(Label::new(key).truncate()).on_hover_text(key);
                        clear
                    })
                    .inner
            {
                self.filter.group = None;
            }
        });
        if *page == 2 {
            ui.horizontal_wrapped(|ui| {
                ui.label(small(t, "Group by"));
                ui.selectable_value(&mut self.mode, GroupBy::Signature, "App + module + code");
                ui.selectable_value(&mut self.mode, GroupBy::Module, "Module");
                ui.selectable_value(&mut self.mode, GroupBy::Code, "Code");
            });
        }
        if self
            .cached
            .as_ref()
            .is_none_or(|(filter, mode)| *filter != self.filter || *mode != self.mode)
        {
            self.results = Results::build(report, &self.filter, self.mode);
            self.timeline_page = 0;
            self.groups_page = 0;
            self.cached = Some((self.filter.clone(), self.mode));
        }
        if self.results.indices.is_empty() {
            empty(
                ui,
                t,
                "\u{e721}",
                "No matching records",
                "Reset the filters or choose a different source.",
            );
        } else {
            match *page {
                0 => self.trends(ui, t, report, page),
                1 => self.timeline(ui, t, report),
                _ => self.repeats(ui, t, page),
            }
        }
    }

    fn trends(&mut self, ui: &mut Ui, t: Palette, report: &Report, page: &mut usize) {
        panel(ui, t, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(section("Daily activity"));
                badge(
                    ui,
                    t,
                    &format!("{} matching records", self.results.indices.len()),
                );
                if ui.button("Open timeline").clicked() {
                    *page = 1;
                }
            });
            let end = self.filter.day.unwrap_or(report.captured.date_naive());
            let len = if self.filter.day.is_some() {
                1
            } else if self.filter.days == 7 {
                7
            } else {
                30
            };
            let points: Vec<_> = (0..len)
                .rev()
                .filter_map(|i| {
                    let day = end.checked_sub_days(Days::new(i))?;
                    Some((day, *self.results.days.get(&day).unwrap_or(&0)))
                })
                .collect();
            if let Some(date) = bars(ui, t, &points) {
                self.filter.day = Some(date);
                *page = 1;
            }
            if len == 30 {
                let last_week: usize = points[23..].iter().map(|p| p.1).sum();
                let previous: usize = points[16..23].iter().map(|p| p.1).sum();
                ui.label(format!(
                    "Last 7 days: {last_week}   ·   Previous 7: {previous}"
                ));
            }
            ui.label(small(t, "Chart ends at capture or selected day. Select a bar to see records. Multiple sources may describe one incident; zero means no matching evidence."));
        });
        panel(ui, t, |ui| {
            ui.label(section("Across all matching dates"));
            let total = self.results.indices.len() as f32;
            for (kind, count) in &self.results.counts {
                ui.horizontal(|ui| {
                    if ui
                        .add_sized([178., 30.], Button::new(kind.label()))
                        .clicked()
                    {
                        self.filter.kind = Some(*kind);
                        *page = 1;
                    }
                    ui.label(format!("{count}"));
                    pulse_ui::meter(ui, t, *count as f32 / total, t.series[*kind as usize]);
                });
            }
            let latest = &report.events[self.results.indices[0]];
            ui.label(small(t, "Most recent match"));
            if item(
                ui,
                t,
                latest.title(),
                &format!(
                    "{}   ·   {}   ·   {}",
                    latest.at.format("%Y-%m-%d %H:%M:%S"),
                    latest.kind.label(),
                    latest.source.name()
                ),
                false,
            )
            .clicked()
            {
                self.detail = Some(self.results.indices[0]);
            }
        });
    }

    fn timeline(&mut self, ui: &mut Ui, t: Palette, report: &Report) {
        panel(ui, t, |ui| {
            ui.label(small(
                t,
                format!(
                    "{} matches  ·  Newest first  ·  Select a row for details and correlations",
                    self.results.indices.len()
                ),
            ));
            let range = pages(ui, &mut self.timeline_page, self.results.indices.len());
            let cells = |ui: &mut Ui,
                         header,
                         at: &str,
                         subject: &str,
                         label: &str,
                         code: &str,
                         source: &str| {
                row(
                    ui,
                    t,
                    &[
                        (at, 0.24, Align::Min),
                        (subject, 0.27, Align::Min),
                        (label, 0.19, Align::Min),
                        (code, 0.15, Align::Min),
                        (source, 0.15, Align::Min),
                    ],
                    header,
                    false,
                )
            };
            cells(ui, true, "UTC", "Subject", "Type", "Code", "Source");
            for &i in &self.results.indices[range] {
                let e = &report.events[i];
                let date = e.at.format("%Y-%m-%d %H:%M").to_string();
                if cells(
                    ui,
                    false,
                    &date,
                    e.title(),
                    e.kind.label(),
                    &e.code,
                    e.source.name(),
                )
                .on_hover_text(format!("{}\n{}\n{}", e.title(), e.reference(), e.module))
                .clicked()
                {
                    self.detail = Some(i);
                }
            }
        });
    }

    fn repeats(&mut self, ui: &mut Ui, t: Palette, page: &mut usize) {
        panel(ui, t, |ui| {
            ui.label(small(t, "Crashes, hangs and blue screens with at least two matches. One count per known report ID within a group. Other records can overlap; these are leads, not confirmed incident counts."));
            if self.results.groups.is_empty() {
                ui.label("No repeats for this grouping. Try another grouping or a broader filter.");
                return;
            }
            let range = pages(ui, &mut self.groups_page, self.results.groups.len());
            for group in &self.results.groups[range] {
                let when = format!(
                    "{} matches   ·   {} to {} UTC",
                    group.count,
                    group.first.format("%Y-%m-%d %H:%M"),
                    group.latest.format("%Y-%m-%d %H:%M")
                );
                if item(ui, t, &group.key, &when, false)
                    .on_hover_text(&group.key)
                    .clicked()
                {
                    self.filter.group = Some((self.mode, group.key.clone()));
                    *page = 1;
                }
            }
        });
    }

    pub fn inspect(&mut self, ctx: &Context, t: Palette, report: &Report) {
        let Some(index) = self.detail else { return };
        let e = &report.events[index];
        let modal = Modal::new("event".into()).frame(pulse_ui::card(t)).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 100.).min(710.));
            ui.horizontal_wrapped(|ui| {
                ui.label(section(e.kind.label()));
                if ui.button("Copy event").clicked() {
                    ctx.copy_text(e.summary());
                }
                if ui.button("Close").clicked() {
                    self.detail = None;
                }
            });
            ScrollArea::vertical().id_salt(index).max_height(ctx.content_rect().height() - 180.).show(ui, |ui| {
                ui.label(RichText::new(e.title()).strong().color(t.accent));
                ui.label(format!("{} UTC", e.at.format("%Y-%m-%d %H:%M:%S%.3f")));
                ui.label(e.reference());
                for (key, value) in [("Module", &e.module), ("Code", &e.code), ("Report ID", &e.report_id)] {
                    if !value.is_empty() {
                        property(ui, t, key, value);
                    }
                }
                if !e.details.is_empty() {
                    ui.add(Label::new(&e.details).wrap().selectable(true));
                }
                ui.separator();
                ui.label(section("Next checks"));
                ui.label(e.kind.advice());
                ui.label(section("Related evidence"));
                ui.label(small(t, "Across the full report, up to 16 matches. Proximity does not imply causation."));
                let related = report.related(index);
                if related.is_empty() {
                    ui.label("No matching report IDs or other entries within two minutes.");
                }
                for (id, reason) in related {
                    let candidate = &report.events[id];
                    let detail = format!("{reason}   ·   {}   ·   {}", candidate.at.format("%Y-%m-%d %H:%M:%S"), candidate.source.name());
                    if item(ui, t, &format!("{}  ·  {}", candidate.kind.label(), candidate.title()), &detail, false).clicked() {
                        self.detail = Some(id);
                    }
                }
            });
        });
        if modal.should_close() {
            self.detail = None;
        }
    }
}

fn bars(ui: &mut Ui, t: Palette, days: &[(NaiveDate, usize)]) -> Option<NaiveDate> {
    let max = days.iter().map(|d| d.1).max()?.max(1) as f32;
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 124.), Sense::hover());
    let width = rect.width() / days.len() as f32;
    let mut selected = None;
    for (i, &(date, n)) in days.iter().enumerate() {
        let slot = Rect::from_min_size(
            rect.min + vec2(width * i as f32, 0.),
            vec2(width, rect.height()),
        );
        let response = ui
            .interact(slot, ui.id().with(date), Sense::click())
            .on_hover_text(format!("{date} UTC   ·   {n} records"));
        let height = (rect.height() * n as f32 / max).max(3.);
        let bar = Rect::from_min_size(
            pos2(slot.left() + 2., slot.bottom() - height),
            vec2((width - 4.).max(1.), height),
        );
        let color = if response.hovered() {
            t.ink
        } else if n == 0 {
            t.line
        } else {
            t.accent
        };
        ui.painter().rect_filled(bar, 3, color);
        if response.clicked() && n > 0 {
            selected = Some(date);
        }
    }
    ui.horizontal(|ui| {
        ui.label(small(t, days[0].0.to_string()));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(small(t, days.last().unwrap().0.to_string()));
        });
    });
    selected
}

pub fn sources(ui: &mut Ui, t: Palette, report: Option<&Report>) {
    if let Some(r) = report
        && r.events.is_empty()
    {
        ui.colored_label(
            t.warning,
            "No matching records returned. Review the source statuses below.",
        );
    }
    for source in Source::ALL {
        panel(ui, t, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(section(source.name()));
                if let Some(r) = report {
                    let n = r.events.iter().filter(|e| e.source == source).count();
                    badge(ui, t, &format!("{n} records"));
                }
            });
            ui.label(small(t, source.description()));
            if let Some(r) = report {
                if let Some(info) = r.coverage.iter().find(|s| s.source == source) {
                    if let Some(error) = &info.error {
                        ui.colored_label(t.warning, format!("Unavailable: {error}"));
                    }
                    if info.limited {
                        ui.colored_label(
                            t.warning,
                            "Collection limit reached. Older records may be absent.",
                        );
                    }
                    if info.skipped > 0 {
                        ui.colored_label(
                            t.warning,
                            format!(
                                "{} unreadable, duplicate or unsupported entries skipped.",
                                info.skipped
                            ),
                        );
                    }
                } else {
                    ui.label("Not collected in this report.");
                }
            }
        });
    }
}

pub fn dump_info(ui: &mut Ui, t: Palette, dump: &Dump) {
    panel(ui, t, |ui| {
        ui.label(section(&dump.name));
        property(ui, t, "File size", &pulse_ui::bytes(dump.size));
        for (label, value) in &dump.fields {
            property(ui, t, label, value);
        }
        if let Some(at) = dump.at {
            property(
                ui,
                t,
                "Header time (UTC)",
                &at.format("%Y-%m-%d %H:%M:%S").to_string(),
            );
        }
        ui.label(small(t, "Header declarations only. Compare the time or stop code with the timeline; file completeness and event association are not verified."));
    });
}
