#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod capture;
mod events;
mod files;
mod report;
mod views;
mod work;

use pulse_ui::{Shell, body, eframe, egui::*, header, panel, primary, section, small};
use report::Report;
use std::{path::PathBuf, sync::Arc};
use views::View;
use work::Job;

const NAV: &[(&str, &str)] = &[
    ("\u{e9d2}", "Trends"),
    ("\u{e81c}", "Timeline"),
    ("\u{e8fd}", "Repeats"),
    ("\u{e8b7}", "Dump header"),
    ("\u{e946}", "Sources"),
];

fn main() {
    pulse_ui::run("Crash", |_, shell| Crash {
        shell,
        page: 0,
        view: View::default(),
        job: Job::default(),
        data: None,
        dump: None,
        confirm_export: false,
    });
}

enum Output {
    Report(Arc<Report>, String),
    Dump(files::Dump),
    Message(String),
}

struct Crash {
    shell: Shell,
    page: usize,
    view: View,
    job: Job<Output>,
    data: Option<(Arc<Report>, String)>,
    dump: Option<files::Dump>,
    confirm_export: bool,
}

impl Crash {
    fn scan(&mut self, ctx: &Context) {
        self.job.start(ctx, "Preparing read-only scan…", |work| {
            Ok(Some(Output::Report(
                Arc::new(capture::scan(work)?),
                "This PC".into(),
            )))
        });
    }

    fn open(&mut self, ctx: &Context, file: Option<PathBuf>) {
        self.job.start(ctx, "Opening report…", move |work| {
            Ok(files::open(work, file)?.map(|(r, name)| Output::Report(Arc::new(r), name)))
        });
    }

    fn inputs(&mut self, ctx: &Context) {
        let mut paths = pulse_ui::dropped(ctx);
        let blocked = self.job.busy() || self.confirm_export || self.view.detail.is_some();
        if !paths.is_empty() {
            if blocked || paths.len() != 1 {
                self.shell
                    .notice("Drop one Crash JSON report after closing other tasks.");
            } else {
                self.open(ctx, paths.pop());
            }
        } else if !blocked {
            if ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::O)) {
                self.open(ctx, None);
            } else if ctx.input(|i| i.key_pressed(Key::F5)) {
                self.scan(ctx);
            }
        }
    }

    fn content(&mut self, ui: &mut Ui) {
        let t = self.shell.t;
        let report = self.data.as_ref().map(|(r, _)| r.as_ref());
        if self.page == 3 {
            panel(ui, t, |ui| {
                ui.label(section("Offline dump metadata"));
                ui.label("Inspect the first 64 bytes only. No memory streams, symbols or stack analysis. This stays separate from JSON history.");
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add_enabled(!self.job.busy(), Button::new("Choose dump…"))
                        .clicked()
                    {
                        self.job.start(ui.ctx(), "Choosing dump…", |w| {
                            Ok(files::dump(w)?.map(Output::Dump))
                        });
                    }
                    if self.dump.is_some() && ui.button("Clear header").clicked() {
                        self.dump = None;
                    }
                });
            });
            if let Some(dump) = &self.dump {
                views::dump_info(ui, t, dump);
            }
            return;
        }
        if let Some((r, label)) = &self.data {
            let line = format!(
                "{label}   ·   {} records   ·   Captured {} UTC",
                r.events.len(),
                r.captured.format("%Y-%m-%d %H:%M:%S")
            );
            ui.add(Label::new(small(t, &line)).truncate())
                .on_hover_text(line);
            let partial = r
                .coverage
                .iter()
                .any(|c| c.error.is_some() || c.skipped > 0 || c.limited);
            if partial
                && self.page != 4
                && ui
                    .link("Coverage is partial or limited. Review sources")
                    .clicked()
            {
                self.page = 4;
            }
        }
        if self.page == 4 {
            views::sources(ui, t, report);
        } else if let Some(report) = report {
            self.view.show(ui, t, report, &mut self.page);
        } else {
            panel(ui, t, |ui| {
                ui.label(section("What failed, and when?"));
                ui.label("Compare application faults, blue screens, reliability history and Windows Error Reporting. Explore repeated modules and codes, then inspect nearby evidence.");
                ui.add_enabled_ui(!self.job.busy(), |ui| {
                    ui.horizontal_wrapped(|ui| {
                        if primary(ui, t, "Read Windows history").clicked() {
                            self.scan(ui.ctx());
                        }
                        if ui.button("Open saved report…").clicked() {
                            self.open(ui.ctx(), None);
                        }
                    });
                });
                ui.label(small(t, "Nothing is scanned on launch. Drop one Crash JSON report here. Read-only scans may show private names, paths and event messages."));
            });
            views::sources(ui, t, None);
        }
    }
}

impl eframe::App for Crash {
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        match self.job.poll(ctx) {
            Some(Output::Report(report, label)) => {
                self.view = View::default();
                self.page = if report.events.is_empty() {
                    4
                } else if self.page >= 3 {
                    0
                } else {
                    self.page
                };
                self.data = Some((report, label));
                self.shell.notice("History ready. Times are in UTC.");
            }
            Some(Output::Dump(dump)) => {
                self.dump = Some(dump);
                self.page = 3;
            }
            Some(Output::Message(message)) => self.shell.notice(message),
            None => {}
        }
        self.inputs(ctx);
        self.shell.nav(
            ctx,
            &mut self.page,
            NAV,
            "F5   Read history\nCtrl+O   Open report\nCtrl+F   Search",
        );
        let t = self.shell.t;
        body(t).show(ctx, |ui| {
            header(ui, NAV[self.page].1, |ui| {
                ui.add_enabled_ui(!self.job.busy(), |ui| {
                    if primary(ui, t, "Scan this PC").clicked() {
                        self.scan(ctx);
                    }
                    if ui.button("Open…").clicked() {
                        self.open(ctx, None);
                    }
                    if ui
                        .add_enabled(self.data.is_some(), Button::new("Export…"))
                        .clicked()
                    {
                        self.confirm_export = true;
                    }
                });
            });
            self.job.status(ui, t);
            ScrollArea::vertical()
                .auto_shrink([false, false])
                .id_salt(("view", self.page))
                .show(ui, |ui| self.content(ui));
        });
        if let Some((report, _)) = &self.data {
            self.view.inspect(ctx, t, report);
            if self.confirm_export
                && pulse_ui::dialog(ctx, t, "Export the complete report?", |ui| {
                    ui.label("The JSON includes all records, not just matches. Messages, filenames, paths, IDs and error text may be private. No dump contents or header are included.");
                    ui.horizontal(|ui| {
                        if primary(ui, t, "Choose new file…").clicked() {
                            let report = report.clone();
                            self.job.start(ctx, "Exporting…", move |work| {
                                Ok(files::export(work, &report)?.map(Output::Message))
                            });
                            true
                        } else {
                            ui.button("Cancel").clicked()
                        }
                    })
                    .inner
                })
            {
                self.confirm_export = false;
            }
        }
        self.shell.finish(ctx);
    }
}
