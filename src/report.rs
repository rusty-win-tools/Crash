use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Datelike, Days, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub type Time = DateTime<Utc>;
pub const LIMIT: usize = 24 * 1024 * 1024;
const FORMAT: &str = "rusty.crash/1";

#[derive(Clone, Copy, Debug, Serialize, Deserialize, Eq, PartialEq, Ord, PartialOrd)]
pub enum Source {
    Application,
    System,
    Reliability,
    UserWer,
    MachineWer,
}

impl Source {
    pub const ALL: [Self; 5] = [
        Self::Application,
        Self::System,
        Self::Reliability,
        Self::UserWer,
        Self::MachineWer,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Application => "Application",
            Self::System => "System",
            Self::Reliability => "Reliability",
            Self::UserWer => "User WER",
            Self::MachineWer => "Machine WER",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Application => {
                "Application Error 1000, hangs 1002, .NET Runtime 1026 and Windows Error Reporting 1001."
            }
            Self::System => {
                "BugCheck / WER 1001, Kernel-Power 41 and EventLog 6008. A reboot alone is not proof of a stop error."
            }
            Self::Reliability => {
                "Win32_ReliabilityRecords, including software changes. History may be disabled or incomplete on this edition of Windows."
            }
            Self::UserWer => {
                "Report.wer metadata in the current account’s ReportArchive and ReportQueue."
            }
            Self::MachineWer => {
                "Report.wer metadata in ProgramData. Windows may restrict access or have already cleared these files."
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Ord, PartialOrd)]
pub enum Kind {
    Crash,
    Hang,
    BlueScreen,
    Shutdown,
    Report,
    Change,
}

impl Kind {
    pub const ALL: [Self; 6] = [
        Self::Crash,
        Self::Hang,
        Self::BlueScreen,
        Self::Shutdown,
        Self::Report,
        Self::Change,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Crash => "App crash",
            Self::Hang => "Hang",
            Self::BlueScreen => "Blue screen",
            Self::Shutdown => "Unexpected stop",
            Self::Report => "Other WER",
            Self::Change => "Reliability history",
        }
    }

    pub fn advice(self) -> &'static str {
        match self {
            Self::Crash => {
                "Compare the application and module versions across repeats. Check the publisher’s release notes and recent changes; a faulting module is not necessarily the cause."
            }
            Self::Hang => {
                "Check for repeated hangs in the same version. Record the last operation and whether other apps were also unresponsive before contacting the publisher."
            }
            Self::BlueScreen => {
                "Compare the stop code with other restarts and recent driver or hardware changes. Preserve the time, code and any dump reference for support. Back up important files before recovery work."
            }
            Self::Shutdown => {
                "Look for a nearby bug check or power event. Check power loss, forced restarts and battery history; this entry alone does not diagnose a blue screen."
            }
            Self::Report => {
                "Match the report identifier to the original fault. A queued or repeated submission need not represent a separate failure."
            }
            Self::Change => {
                "Compare this Windows reliability entry with the first occurrence of the fault. Timing alone does not establish a cause."
            }
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Event {
    pub at: Time,
    pub source: Source,
    pub kind: Kind,
    pub provider: String,
    pub id: Option<u32>,
    pub record: Option<u64>,
    pub subject: String,
    pub module: String,
    pub code: String,
    pub report_id: String,
    pub details: String,
}

impl Event {
    pub fn new(at: Time, source: Source, provider: &str, kind: Kind) -> Self {
        Self {
            at,
            source,
            kind,
            provider: clean(provider, 256),
            id: None,
            record: None,
            subject: String::new(),
            module: String::new(),
            code: String::new(),
            report_id: String::new(),
            details: String::new(),
        }
    }

    pub fn title(&self) -> &str {
        if self.subject.is_empty() {
            &self.provider
        } else {
            &self.subject
        }
    }

    pub fn reference(&self) -> String {
        let mut s = format!("{} · {}", self.source.name(), self.provider);
        if let Some(id) = self.id {
            s.push_str(&format!(" · Event {id}"));
        }
        if let Some(n) = self.record {
            s.push_str(&format!(" · Record {n}"));
        }
        s
    }

    pub fn summary(&self) -> String {
        let mut s = format!(
            "{} UTC · {}\n{}\n{}",
            self.at.format("%Y-%m-%d %H:%M:%S"),
            self.kind.label(),
            self.reference(),
            self.title()
        );
        for (label, value) in [
            ("Module", &self.module),
            ("Code", &self.code),
            ("Report ID", &self.report_id),
            ("Details", &self.details),
        ] {
            if !value.is_empty() {
                s.push_str(&format!("\n{label}: {value}"));
            }
        }
        s
    }
}

pub fn clean(s: &str, max: usize) -> String {
    let mut s = s.trim().replace(char::is_control, " ");
    s.truncate(s.floor_char_boundary(max));
    s
}

pub fn report_id(s: &str) -> String {
    let s = s.trim().trim_matches(['{', '}']);
    if s.len() == 36
        && s.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
        && s.bytes().any(|b| b != b'0' && b != b'-')
    {
        s.to_ascii_lowercase()
    } else {
        String::new()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Coverage {
    pub source: Source,
    pub skipped: u32,
    pub limited: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Report {
    format: String,
    pub captured: Time,
    pub coverage: Vec<Coverage>,
    pub events: Vec<Event>,
}

impl Report {
    pub fn new(captured: Time) -> Self {
        Self {
            captured,
            format: FORMAT.into(),
            coverage: vec![],
            events: vec![],
        }
    }

    pub fn finish(mut self) -> Result<Self> {
        ensure!(self.format == FORMAT, "Unsupported Crash report version");
        ensure!(
            (1970..=9999).contains(&self.captured.year()) && self.events.len() <= 6500,
            "Invalid capture time or more than 6,500 records"
        );
        let mut seen = BTreeSet::new();
        for s in &self.coverage {
            ensure!(
                seen.insert(s.source) && s.error.as_ref().is_none_or(|e| e.len() <= 2048),
                "Invalid source status"
            );
        }
        ensure!(!seen.is_empty(), "Missing source status");
        for e in &mut self.events {
            ensure!(
                seen.contains(&e.source)
                    && (1970..=9999).contains(&e.at.year())
                    && !e.provider.is_empty()
                    && [&e.provider, &e.subject, &e.module, &e.code]
                        .iter()
                        .all(|s| s.len() <= 1024 && !s.chars().any(char::is_control))
                    && e.details.len() <= 6144
                    && (e.report_id.is_empty() || !report_id(&e.report_id).is_empty()),
                "Invalid Crash event or unsupported field size"
            );
            e.report_id = report_id(&e.report_id);
        }
        self.events
            .sort_by_key(|e| std::cmp::Reverse((e.at, e.record)));
        Ok(self)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self> {
        ensure!(bytes.len() <= LIMIT, "Reports are limited to 24 MiB");
        let data = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes);
        let report: Self =
            serde_json::from_slice(data).context("Choose a Rusty Crash JSON report")?;
        report.finish()
    }

    pub fn encode(&self) -> Result<Vec<u8>> {
        let data = serde_json::to_vec(self)?;
        ensure!(data.len() <= LIMIT, "Report exceeds 24 MiB");
        Ok(data)
    }

    pub fn related(&self, index: usize) -> Vec<(usize, &'static str)> {
        let event = &self.events[index];
        let mut found = vec![];
        for (i, candidate) in self.events.iter().enumerate() {
            if i == index {
                continue;
            }
            let distance = (candidate.at - event.at).num_milliseconds().unsigned_abs();
            let (rank, reason) =
                if !event.report_id.is_empty() && event.report_id == candidate.report_id {
                    (0, "Matching report ID")
                } else if distance > 120_000 {
                    continue;
                } else if !event.subject.is_empty()
                    && event.subject.eq_ignore_ascii_case(&candidate.subject)
                {
                    (1, "Same subject within 2 min")
                } else {
                    (2, "Within 2 min")
                };
            found.push((rank, distance, i, reason));
        }
        found.sort_unstable();
        found
            .into_iter()
            .take(16)
            .map(|(_, _, i, why)| (i, why))
            .collect()
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum GroupBy {
    #[default]
    Signature,
    Module,
    Code,
}

impl GroupBy {
    pub fn key(self, e: &Event) -> Option<String> {
        if matches!(e.kind, Kind::Change | Kind::Report | Kind::Shutdown) {
            return None;
        }
        let value = match self {
            Self::Signature => [e.kind.label(), e.subject.as_str(), &e.module, &e.code]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" · "),
            Self::Module => e.module.clone(),
            Self::Code => e.code.clone(),
        };
        if value.is_empty() || (e.subject.is_empty() && e.module.is_empty() && e.code.is_empty()) {
            None
        } else {
            Some(value.to_lowercase())
        }
    }
}

#[derive(Debug, Default, PartialEq, Clone)]
pub struct Filter {
    pub query: String,
    pub kind: Option<Kind>,
    pub source: Option<Source>,
    pub days: u32,
    pub day: Option<NaiveDate>,
    pub group: Option<(GroupBy, String)>,
}

#[derive(Debug)]
pub struct Group {
    pub key: String,
    pub first: Time,
    pub latest: Time,
    pub count: usize,
    pub reports: BTreeSet<String>,
}

#[derive(Default)]
pub struct Results {
    pub indices: Vec<usize>,
    pub groups: Vec<Group>,
    pub days: BTreeMap<NaiveDate, usize>,
    pub counts: BTreeMap<Kind, usize>,
}

impl Results {
    pub fn build(report: &Report, filter: &Filter, mode: GroupBy) -> Self {
        let mut out = Self::default();
        let mut groups = BTreeMap::new();
        let mut text = pulse_ui::TextFilter::new(filter.query.trim());
        let end = report.captured.date_naive();
        let from = end.checked_sub_days(Days::new(u64::from(filter.days.saturating_sub(1))));
        for (i, e) in report.events.iter().enumerate() {
            let date = e.at.date_naive();
            if filter.source.is_some_and(|s| s != e.source)
                || filter.kind.is_some_and(|k| k != e.kind)
                || filter.day.is_some_and(|d| d != date)
                || (filter.days != 0 && (Some(date) < from || date > end))
                || filter
                    .group
                    .as_ref()
                    .is_some_and(|(by, key)| by.key(e).as_ref() != Some(key))
                || (!filter.query.trim().is_empty() && !text.matches(&e.summary()))
            {
                continue;
            }
            out.indices.push(i);
            *out.days.entry(date).or_default() += 1;
            *out.counts.entry(e.kind).or_default() += 1;
            if let Some(key) = mode.key(e) {
                let group = groups.entry(key.clone()).or_insert_with(|| Group {
                    key,
                    first: e.at,
                    latest: e.at,
                    count: 0,
                    reports: BTreeSet::new(),
                });
                group.first = group.first.min(e.at);
                if e.report_id.is_empty() || group.reports.insert(e.report_id.clone()) {
                    group.count += 1;
                }
            }
        }
        out.groups = groups.into_values().filter(|g| g.count > 1).collect();
        out.groups
            .sort_by_key(|g| std::cmp::Reverse((g.count, g.latest)));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Report {
        let now: Time = "2026-05-08T10:00:00Z".parse().unwrap();
        let mut report = Report::new(now);
        report.coverage.push(Coverage {
            source: Source::Application,
            skipped: 0,
            limited: false,
            error: None,
        });
        for (sec, id) in [(1, "A"), (20, "B"), (3600, "A"), (9 * 86400, "C")] {
            let mut e = Event::new(
                now - chrono::Duration::seconds(sec),
                Source::Application,
                "Application Error",
                Kind::Crash,
            );
            e.subject = "Editor.exe".into();
            e.module = if id == "B" { "UTIL.dll" } else { "util.dll" }.into();
            e.code = "0xC0000005".into();
            e.report_id = format!("{id}aaaaaaa-0000-0000-0000-000000000000");
            report.events.push(e);
        }
        report.finish().unwrap()
    }

    #[test]
    fn imports_are_typed_versioned_and_bounded() {
        let report = fixture();
        let bytes = report.encode().unwrap();
        assert_eq!(Report::decode(&bytes).unwrap().events.len(), 4);
        let mut invalid = serde_json::to_value(&report).unwrap();
        invalid["format"] = "wrong".into();
        assert!(Report::decode(&serde_json::to_vec(&invalid).unwrap()).is_err());
        invalid["format"] = FORMAT.into();
        invalid["events"][0]["module"] = "a".repeat(1025).into();
        assert!(Report::decode(&serde_json::to_vec(&invalid).unwrap()).is_err());
    }

    #[test]
    fn grouping_counts_reports_once_without_hiding_evidence_or_old_correlations() {
        let report = fixture();
        let mut filter = Filter {
            query: "EdITOR".into(),
            days: 7,
            ..Default::default()
        };
        let results = Results::build(&report, &filter, GroupBy::Module);
        assert_eq!(results.indices.len(), 3);
        assert_eq!(results.groups[0].count, 2);
        assert_eq!(
            report.related(0),
            vec![(2, "Matching report ID"), (1, "Same subject within 2 min")]
        );
        filter.days = 0;
        filter.group = Some((GroupBy::Code, "0xc0000005".into()));
        let results = Results::build(&report, &filter, GroupBy::Code);
        assert_eq!(results.groups[0].count, 3);
        assert_eq!(results.days.len(), 2);
        filter.source = Some(Source::System);
        assert!(
            Results::build(&report, &filter, GroupBy::Code)
                .indices
                .is_empty()
        );
    }
}
