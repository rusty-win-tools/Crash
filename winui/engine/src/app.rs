use anyhow::{Context, Result, bail, ensure};
use chrono::Days;
use rusty_crash_engine::{
    capture, files,
    report::{Filter, GroupBy, Kind, Report, Results, Source, Time},
    work::Work,
};
use serde_json::{Value, json};
use std::{
    path::Path,
    sync::Arc,
    thread::{self, JoinHandle},
};

#[derive(Default)]
pub struct Engine {
    report: Option<Report>,
    scan: Option<Scan>,
}

struct Scan {
    work: Arc<Work>,
    worker: JoinHandle<Result<Report>>,
}

impl Drop for Engine {
    fn drop(&mut self) {
        if let Some(scan) = self.scan.take() {
            scan.work.cancel();
            let _ = scan.worker.join();
        }
    }
}

fn stamp(at: Time) -> String {
    at.format("%Y-%m-%d %H:%M:%S").to_string()
}

fn sources(report: Option<&Report>) -> Value {
    Value::Array(
        Source::ALL
            .into_iter()
            .map(|source| {
                let coverage = report.and_then(|r| r.coverage.iter().find(|c| c.source == source));
                json!({
                    "name":source.name(), "description":source.description(), "coverage":coverage,
                    "count":report.map(|r| r.events.iter().filter(|e| e.source == source).count())
                })
            })
            .collect(),
    )
}

fn record(report: &Report, index: usize) -> Value {
    let item = &report.events[index];
    json!({
        "id":index, "title":item.title(), "kind":item.kind.label(), "at":stamp(item.at),
        "source":item.source.name(), "code":item.code, "module":item.module, "reference":item.reference()
    })
}

fn detail(report: &Report, index: usize) -> Result<Value> {
    let event = report
        .events
        .get(index)
        .context("Choose a record from this report.")?;
    let related = report
        .related(index)
        .into_iter()
        .map(|(i, reason)| {
            let mut row = record(report, i);
            row["reason"] = json!(reason);
            row
        })
        .collect::<Vec<_>>();
    Ok(json!({
        "title":event.title(), "at":event.at.format("%Y-%m-%d %H:%M:%S%.3f").to_string(),
        "kind":event.kind.label(), "reference":event.reference(), "summary":event.summary(),
        "module":event.module, "code":event.code, "report":event.report_id, "details":event.details,
        "advice":event.kind.advice(), "related":related
    }))
}

fn filtered(report: &Report, request: &Value, operation: &str) -> Result<Value> {
    let group_by = match request["mode"].as_str() {
        Some("module") => GroupBy::Module,
        Some("code") => GroupBy::Code,
        _ => GroupBy::Signature,
    };
    let filter = Filter {
        query: request["query"].as_str().unwrap_or("").to_owned(),
        kind: Kind::ALL
            .into_iter()
            .find(|k| Some(k.label()) == request["kind"].as_str()),
        source: Source::ALL
            .into_iter()
            .find(|s| Some(s.name()) == request["source"].as_str()),
        days: request["days"]
            .as_u64()
            .unwrap_or_default()
            .try_into()
            .context("Invalid date range")?,
        day: request["day"]
            .as_str()
            .map(str::parse)
            .transpose()
            .context("Invalid UTC date")?,
        group: request["group"]
            .as_str()
            .map(|key| (group_by, key.to_owned())),
    };
    let matches = Results::build(report, &filter, group_by);
    let offset = request["offset"].as_u64().unwrap_or_default() as usize;
    let total = matches.indices.len();
    match operation {
        "trends" => {
            let end = filter.day.unwrap_or_else(|| report.captured.date_naive());
            let len = if filter.day.is_some() {
                1
            } else if filter.days == 7 {
                7
            } else {
                30
            };
            let points = (0..len)
                .rev()
                .filter_map(|i| {
                    let date = end.checked_sub_days(Days::new(i))?;
                    Some(
                        json!({"date":date, "count":matches.days.get(&date).copied().unwrap_or(0)}),
                    )
                })
                .collect::<Vec<_>>();
            let counts = matches
                .counts
                .iter()
                .map(|(kind, n)| json!({"kind":kind.label(),"count":n}))
                .collect::<Vec<_>>();
            Ok(json!({
                "total":total, "points":points, "counts":counts,
                "latest":matches.indices.first().map(|&i| record(report,i))
            }))
        }
        "timeline" => {
            let rows = matches
                .indices
                .into_iter()
                .skip(offset)
                .take(100)
                .map(|i| record(report, i))
                .collect::<Vec<_>>();
            Ok(json!({"total":total,"rows":rows}))
        }
        "repeats" => {
            let rows = matches
                .groups
                .iter()
                .skip(offset)
                .take(100)
                .map(|group| {
                    json!({
                        "key":group.key, "first":stamp(group.first), "latest":stamp(group.latest),
                        "count":group.count, "known":group.reports.len()
                    })
                })
                .collect::<Vec<_>>();
            Ok(json!({"total":matches.groups.len(),"rows":rows}))
        }
        _ => bail!("Unknown report view"),
    }
}

impl Engine {
    fn replace(&mut self, report: Report) -> Value {
        let metadata = json!({
            "captured":stamp(report.captured), "total":report.events.len(),
            "partial":report.coverage.len() < Source::ALL.len() ||
                report.coverage.iter().any(|c| c.skipped > 0 || c.limited || c.error.is_some())
        });
        self.report = Some(report);
        metadata
    }

    fn finish_scan(&mut self) -> Result<Value> {
        let scan = self.scan.take().context("No scan is running.")?;
        let report = scan
            .worker
            .join()
            .map_err(|_| anyhow::anyhow!("The scan stopped unexpectedly."))?;
        if scan.work.cancelled() {
            return Ok(json!({"cancelled":true}));
        }
        Ok(self.replace(report?))
    }

    pub fn handle(&mut self, request: &Value) -> Result<Value> {
        let op = request["op"]
            .as_str()
            .context("Choose a Crash operation.")?;
        let path = || {
            request["path"]
                .as_str()
                .map(Path::new)
                .context("Choose a local file.")
        };
        match op {
            "cancel" => {
                if let Some(scan) = &self.scan {
                    scan.work.cancel();
                }
                return Ok(json!(self.scan.is_some()));
            }
            "progress" => {
                let scan = self.scan.as_ref().context("No scan is running.")?;
                if !scan.worker.is_finished() {
                    return Ok(json!({"phase":scan.work.phase()}));
                }
                return self.finish_scan();
            }
            "scan" | "open" | "export" if self.scan.is_some() => {
                bail!("Wait for the scan or cancel it first.")
            }
            "scan" => {
                let work = Arc::new(Work::default());
                let token = Arc::clone(&work);
                let worker = thread::Builder::new()
                    .name("Crash history".into())
                    .spawn(move || capture::scan(&token))?;
                self.scan = Some(Scan { work, worker });
                return Ok(json!({"phase":"Starting history scan…"}));
            }
            "open" => {
                let source = match request.get("inputs") {
                    None => path()?,
                    Some(Value::Array(items)) if items.len() == 1 && request["path"].is_null() => {
                        Path::new(items[0].as_str().context("Choose a local report file.")?)
                    }
                    _ => bail!("Choose exactly one Crash JSON report."),
                };
                ensure!(
                    crate::store::local(source),
                    "Use a full path to a local file."
                );
                return Ok(self.replace(files::report(source)?));
            }
            "sources" => return Ok(sources(self.report.as_ref())),
            "header" => return files::header(path()?),
            _ => {}
        }
        let report = self
            .report
            .as_ref()
            .context("Scan or open a report on Trends first.")?;
        match op {
            "trends" | "timeline" | "repeats" => filtered(report, request, op),
            "event" => detail(
                report,
                request["id"].as_u64().context("Choose a record.")? as usize,
            ),
            "export" => {
                ensure!(
                    request["confirmed"] == true,
                    "Confirm export of all private report details."
                );
                files::export(report, path()?)?;
                Ok(json!(true))
            }
            _ => bail!("Unknown Crash operation"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusty_crash_engine::report::{Coverage, Event};

    fn fixture() -> Report {
        let captured: Time = "2026-06-01T12:00:00Z".parse().unwrap();
        let mut report = Report::new(captured);
        report.coverage.push(Coverage {
            source: Source::Application,
            skipped: 0,
            limited: false,
            error: None,
        });
        for days in [0, 1, 7] {
            let mut event = Event::new(
                captured - Days::new(days),
                Source::Application,
                "Test provider",
                Kind::Crash,
            );
            event.subject = "Éditeur".into();
            event.code = "0x00000001".into();
            report.events.push(event);
        }
        report.finish().unwrap()
    }

    #[test]
    fn bad_handoffs_preserve_the_current_timeline_and_do_not_read_dumps() -> Result<()> {
        let mut engine = Engine {
            report: Some(fixture()),
            scan: None,
        };
        for inputs in [
            json!([]),
            json!(["C:\\a.json", "C:\\b.json"]),
            json!(["\\\\other\\report.json"]),
            json!(["C:\\dump.dmp"]),
        ] {
            assert!(
                engine
                    .handle(&json!({"op":"open","inputs":inputs}))
                    .is_err()
            );
        }
        assert_eq!(engine.handle(&json!({"op":"timeline"}))?["total"], 3);
        Ok(())
    }

    #[test]
    fn cancel_after_collection_but_before_publication_preserves_the_timeline() -> Result<()> {
        let work = Arc::new(Work::default());
        let worker = thread::spawn(|| Ok(fixture()));
        let mut previous = fixture();
        previous.events.truncate(1);
        let mut engine = Engine {
            report: Some(previous),
            scan: Some(Scan { work, worker }),
        };
        assert_eq!(engine.handle(&json!({"op":"cancel"}))?, true);
        assert_eq!(engine.finish_scan()?["cancelled"], true);
        assert_eq!(engine.handle(&json!({"op":"timeline"}))?["total"], 1);
        Ok(())
    }

    #[test]
    fn chart_and_group_drill_down_use_the_reports_utc_calendar() {
        let report = fixture();
        let mut request = json!({"days":7,"query":"ÉDIT","mode":"code"});
        let chart = filtered(&report, &request, "trends").unwrap();
        assert_eq!(chart["total"], 2);
        assert_eq!(chart["points"][6]["date"], "2026-06-01");
        let repeats = filtered(&report, &request, "repeats").unwrap();
        request["group"] = repeats["rows"][0]["key"].clone();
        request["day"] = json!("2026-05-31");
        let timeline = filtered(&report, &request, "timeline").unwrap();
        assert_eq!(timeline["total"], 1);
        assert_eq!(timeline["rows"][0]["id"], 1);
        let chart = filtered(&report, &request, "trends").unwrap();
        assert_eq!(chart["points"], json!([{"date":"2026-05-31","count":1}]));
    }

    #[test]
    fn missing_providers_and_invalid_record_ids_are_explicit() {
        let report = fixture();
        let status = sources(Some(&report));
        assert_eq!(status[0]["count"], 3);
        assert!(status[1]["coverage"].is_null());
        assert!(detail(&report, 4).is_err());
        let mut engine = Engine {
            report: Some(report),
            scan: None,
        };
        assert!(
            engine
                .handle(&json!({"op":"export"}))
                .unwrap_err()
                .to_string()
                .contains("Confirm")
        );
    }
}
