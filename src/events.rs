use crate::report::{Event, Kind, Source, Time, clean, report_id};
use anyhow::{Context, Result, ensure};
use chrono::Utc;
use roxmltree::{Document, Node, ParsingOptions};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub struct Batch {
    pub events: Vec<Event>,
    pub skipped: u32,
    pub limited: bool,
}

fn hex(value: &str) -> String {
    let token = value.trim().split([' ', '(', ',']).next().unwrap_or("");
    let digits = token
        .strip_prefix("0x")
        .or_else(|| token.strip_prefix("0X"))
        .unwrap_or(token);
    u32::from_str_radix(digits, 16)
        .ok()
        .map(|n| format!("0x{n:08X}"))
        .unwrap_or_default()
}

fn signature(event: &mut Event, name: &str, sig: impl Fn(usize) -> String) {
    let kind = name.to_ascii_uppercase();
    if kind == "BLUESCREEN" {
        event.kind = Kind::BlueScreen;
        event.subject = "Windows".into();
        event.code = hex(&sig(0));
    } else if kind.starts_with("APPHANG") || kind == "MOAPPHANG" {
        event.kind = Kind::Hang;
        event.subject = sig(0);
    } else if kind == "MOAPPCRASH" {
        event.kind = Kind::Crash;
        event.subject = sig(0);
        event.module = sig(4);
        event.code = hex(&sig(7));
    } else if matches!(kind.as_str(), "APPCRASH" | "BEX" | "BEX64" | "CLR20R3") {
        event.kind = Kind::Crash;
        event.subject = sig(0);
        event.module = sig(3);
        if kind != "CLR20R3" {
            event.code = hex(&sig(if kind.starts_with("BEX") { 7 } else { 6 }));
        }
    } else {
        event.subject = clean(name, 256);
    }
    event.details = clean(
        &format!(
            "Type: {name}\n{}",
            (0..10)
                .filter_map(|i| {
                    let value = sig(i);
                    (!value.is_empty()).then(|| format!("P{}: {value}", i + 1))
                })
                .collect::<Vec<_>>()
                .join("   ·   ")
        ),
        2048,
    );
}

fn child<'a, 'b>(n: Node<'a, 'b>, name: &str) -> Option<Node<'a, 'b>> {
    n.children()
        .find(|c| c.is_element() && c.tag_name().name() == name)
}

fn from_xml(node: Node<'_, '_>, source: Source) -> Option<Event> {
    let system = child(node, "System")?;
    let provider = child(system, "Provider")?.attribute("Name")?;
    let id = child(system, "EventID")?.text()?.trim().parse().ok()?;
    let at = child(system, "TimeCreated")?
        .attribute("SystemTime")?
        .parse::<Time>()
        .ok()?;
    let mut e = Event::new(at, source, provider, Kind::Crash);
    e.id = Some(id);
    e.record = child(system, "EventRecordID").and_then(|n| n.text()?.parse().ok());
    let fields: Vec<_> = child(node, "EventData")
        .into_iter()
        .flat_map(|n| n.children())
        .filter(|n| n.has_tag_name("Data"))
        .map(|n| {
            (
                n.attribute("Name").unwrap_or_default(),
                n.text().unwrap_or_default().trim(),
            )
        })
        .collect();
    let get = |name: &str, fallback: usize| {
        fields
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .or_else(|| fields.get(fallback).filter(|(key, _)| key.is_empty()))
            .map(|(_, value)| *value)
            .unwrap_or_default()
    };
    match (source, provider, id) {
        (Source::Application, "Application Error", 1000) => {
            e.subject = clean(get("AppName", 0), 512);
            e.module = clean(get("ModuleName", 3), 512);
            e.code = hex(get("ExceptionCode", 6));
            e.report_id = report_id(get("IntegratorReportId", 12));
            if e.report_id.is_empty() {
                e.report_id = report_id(get("ReportId", 12));
            }
            e.details = [
                ("Application version", get("AppVersion", 1)),
                ("Module version", get("ModuleVersion", 4)),
                ("Process ID", get("ProcessId", 8)),
                ("Application path", get("AppPath", 10)),
                ("Module path", get("ModulePath", 11)),
            ]
            .iter()
            .filter(|(_, v)| !v.is_empty())
            .map(|(k, v)| format!("{k}: {}", clean(v, 512)))
            .collect::<Vec<_>>()
            .join("\n");
        }
        (Source::Application, "Application Hang", 1002) => {
            e.kind = Kind::Hang;
            e.subject = clean(get("AppName", 0), 512);
            e.report_id = report_id(get("ReportId", 6));
            e.details = format!(
                "Version: {}  ·  Hang type: {}",
                clean(get("AppVersion", 1), 128),
                clean(get("HangType", 9), 256)
            );
        }
        (Source::Application, ".NET Runtime", 1026) => {
            let description = get("Message", 0);
            if let Some((_, app)) = description.lines().next()?.split_once(':') {
                e.subject = clean(app, 512);
            }
            e.details = clean(description, 2048);
        }
        (Source::Application, "Windows Error Reporting", 1001) => {
            e.kind = Kind::Report;
            e.report_id = report_id(get("ReportId", 19));
            signature(&mut e, get("EventName", 2), |i| {
                clean(get(&format!("P{}", i + 1), i + 5), 256)
            });
        }
        (Source::System, "Microsoft-Windows-WER-SystemErrorReporting" | "BugCheck", 1001) => {
            e.kind = Kind::BlueScreen;
            e.subject = "Windows".into();
            e.code = hex(get("param1", 0));
            e.report_id = report_id(get("param3", 2));
            let dump = get("param2", 1);
            if !dump.is_empty() {
                e.details = format!("Reported dump path: {}", clean(dump, 1024));
            }
        }
        (Source::System, "Microsoft-Windows-Kernel-Power", 41) => {
            e.subject = "Windows".into();
            if let Ok(n @ 1..) = get("BugcheckCode", 0).parse::<u32>() {
                e.kind = Kind::BlueScreen;
                e.code = format!("0x{n:08X}");
                e.details = "Kernel-Power recorded a nonzero bug check code at restart.".into();
            } else {
                e.kind = Kind::Shutdown;
                e.details = "Windows restarted without a clean shutdown. No nonzero bug check code recorded.".into();
            }
        }
        (Source::System, "EventLog", 6008) => {
            e.kind = Kind::Shutdown;
            e.subject = "Windows".into();
            e.details = format!(
                "Unexpected shutdown. Windows reported local time: {} {}",
                clean(get("Date", 1), 80),
                clean(get("Time", 0), 80)
            );
        }
        _ => return None,
    }
    Some(e)
}

pub fn xml(text: &str, source: Source, max: usize) -> Result<Batch> {
    let mut out = Batch::default();
    if text.trim().is_empty() {
        return Ok(out);
    }
    let options = ParsingOptions {
        nodes_limit: 500_000,
        ..Default::default()
    };
    let doc =
        Document::parse_with_options(text, options).context("Unreadable Windows event XML")?;
    let mut seen = BTreeSet::new();
    for (index, node) in doc
        .descendants()
        .filter(|n| n.has_tag_name("Event"))
        .enumerate()
    {
        out.limited = index + 1 >= max;
        if index >= max {
            break;
        }
        if let Some(e) = from_xml(node, source)
            && e.record.is_none_or(|n| seen.insert((n, e.at)))
        {
            out.events.push(e);
        } else {
            out.skipped += 1;
        }
    }
    Ok(out)
}

#[derive(Deserialize)]
struct Reliability {
    at: Time,
    source: String,
    product: String,
    event: u32,
    number: u64,
    message: String,
}

pub fn reliability(text: &str) -> Result<Batch> {
    let rows: Vec<Reliability> =
        serde_json::from_str(text).context("Unreadable reliability records")?;
    ensure!(rows.len() <= 1500, "Unexpected reliability record count");
    let mut out = Batch {
        limited: rows.len() >= 1500,
        ..Default::default()
    };
    for row in rows {
        if row.source.trim().is_empty() {
            out.skipped += 1;
            continue;
        }
        let kind = match (row.source.as_str(), row.event) {
            ("Application Error", 1000) | (".NET Runtime", 1026) => Kind::Crash,
            ("Application Hang", 1002) => Kind::Hang,
            ("Microsoft-Windows-WER-SystemErrorReporting" | "BugCheck", 1001) => Kind::BlueScreen,
            ("Windows Error Reporting", 1001) => Kind::Report,
            ("EventLog", 6008) | ("Microsoft-Windows-Kernel-Power", 41) => Kind::Shutdown,
            _ => Kind::Change,
        };
        let mut event = Event::new(row.at, Source::Reliability, &row.source, kind);
        event.id = Some(row.event);
        event.record = Some(row.number);
        event.subject = clean(&row.product, 512);
        event.details = clean(&row.message, 2048);
        out.events.push(event);
    }
    Ok(out)
}

pub fn wer(text: &str, source: Source) -> Option<Event> {
    let data: BTreeMap<_, _> = text
        .lines()
        .filter_map(|line| line.split_once('='))
        .collect();
    let ticks: i64 = data.get("EventTime")?.parse().ok()?;
    let micros = (ticks / 10).checked_sub(11_644_473_600_000_000)?;
    if micros < 0 {
        return None;
    }
    let at = chrono::DateTime::<Utc>::from_timestamp_micros(micros)?;
    let name = data.get("EventType")?;
    let mut event = Event::new(at, source, "Report.wer", Kind::Report);
    event.report_id = report_id(data.get("ReportIdentifier").copied().unwrap_or_default());
    signature(&mut event, name, |i| {
        clean(
            data.get(format!("Sig[{i}].Value").as_str())
                .copied()
                .unwrap_or_default(),
            256,
        )
    });
    if event.subject.is_empty()
        && let Some(app) = data.get("AppName")
    {
        event.subject = clean(app, 512);
    }
    Some(event)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(provider: &str, id: u32, body: &str) -> String {
        format!(
            "<Event xmlns='http://schemas.microsoft.com/win/2004/08/events/event'><System><Provider Name='{provider}'/><EventID>{id}</EventID><TimeCreated SystemTime='2026-04-01T00:00:00.0000000Z'/><EventRecordID>12</EventRecordID></System><EventData>{body}</EventData></Event>"
        )
    }

    #[test]
    fn provider_filter_named_fields_duplicates_and_legacy_positional_fields() {
        let fault = event(
            "Application Error",
            1000,
            "<Data Name='ModuleName'>demo.dll</Data><Data Name='AppName'>demo.exe</Data><Data Name='ExceptionCode'>c0000005</Data>",
        );
        let other = event("Another provider", 1000, "<Data>Ignore</Data>");
        let batch = xml(
            &format!("<Events>{fault}{other}{fault}</Events>"),
            Source::Application,
            10,
        )
        .unwrap();
        assert_eq!(batch.skipped, 2);
        assert_eq!(batch.events[0].module, "demo.dll");
        assert_eq!(batch.events[0].code, "0xC0000005");
        let older = event(
            "Application Hang",
            1002,
            "<Data>old.exe</Data><Data>1.0</Data>",
        );
        assert_eq!(
            xml(&older, Source::Application, 8).unwrap().events[0].subject,
            "old.exe"
        );
        assert!(xml("<!DOCTYPE x><Events/>", Source::System, 1).is_err());
    }

    #[test]
    fn packaged_wer_uses_the_packaged_signature_layout_and_normalizes_report_ids() {
        let data = "<Data Name='EventName'>MoAppCrash</Data><Data Name='P1'>Company.Editor</Data><Data Name='P5'>editor.dll</Data><Data Name='P8'>80000003</Data><Data Name='ReportId'>{ABCDEFAB-0000-0000-0000-000000000000}</Data>";
        let xml_text = event("Windows Error Reporting", 1001, data);
        let batch = xml(&xml_text, Source::Application, 20).unwrap();
        let fault = &batch.events[0];
        assert_eq!(fault.kind, Kind::Crash);
        assert_eq!(fault.module, "editor.dll");
        assert_eq!(fault.code, "0x80000003");
        assert_eq!(fault.report_id, "abcdefab-0000-0000-0000-000000000000");
    }

    #[test]
    fn reboot_is_not_always_a_blue_screen_and_decimal_codes_are_normalized() {
        for (n, kind, code) in [
            (0, Kind::Shutdown, ""),
            (159, Kind::BlueScreen, "0x0000009F"),
        ] {
            let body = format!("<Data Name='BugcheckCode'>{n}</Data>");
            let row = event("Microsoft-Windows-Kernel-Power", 41, &body);
            let batch = xml(&row, Source::System, 1).unwrap();
            assert_eq!(
                (batch.events[0].kind, batch.events[0].code.as_str()),
                (kind, code)
            );
        }
        let row = event(
            "Microsoft-Windows-WER-SystemErrorReporting",
            1001,
            "<Data Name='param1'>0x0000009f (0x0000)</Data>",
        );
        assert_eq!(
            xml(&row, Source::System, 2).unwrap().events[0].code,
            "0x0000009F"
        );
    }

    #[test]
    fn archive_signatures_ignore_attachments_and_cim_changes_remain_context() {
        let raw = "EventType=APPCRASH\r\nEventTime=132223104000000000\r\nSig[0].Value=Editor.exe\r\nSig[3].Value=foo.dll\r\nSig[6].Value=80000003\r\nFile[0].Path=private.txt";
        let e = wer(raw, Source::UserWer).unwrap();
        assert_eq!(e.at.to_rfc3339(), "2020-01-01T00:00:00+00:00");
        assert_eq!(e.module, "foo.dll");
        assert_eq!(e.code, "0x80000003");
        assert!(!e.summary().contains("private"));
        assert!(wer("EventType=BlueScreen", Source::MachineWer).is_none());
        let rows = reliability(r#"[{"at":"2026-01-01T00:00:00Z","number":7,"source":"MsiInstaller","product":"Synthetic","event":1033,"message":"Installed"}]"#).unwrap();
        assert_eq!(rows.events[0].kind, Kind::Change);
    }
}
