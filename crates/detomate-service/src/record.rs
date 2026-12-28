//! Development record mode: one JSON line per evaluated load, for calibrating modules.
//! Off unless `record.dir` is set. This is the single exception to "store nothing about
//! visitors": the client address is dropped, everything else the modules saw is kept.
//! Line format: `docs/contracts/service-protocol.md`, section "Record lines".

use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

use detomate_proto::{Scores, Signals, Stage, Value};
use serde::Serialize;

use crate::turnstile::Would;

/// Where an evaluation came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Src {
    /// The proxy mirrored a page view to `P/check`.
    Mirror,
    /// The widget's API calls.
    Widget,
    /// The check page answering its challenge, or its no-script continuation.
    Interstitial,
    /// `P/check` as forward-auth.
    Guard,
}

/// What was decided for the load at this stage.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Dec {
    /// Let through at the passive stage, no challenge.
    Allow,
    /// A puzzle (or a gate redirect) was handed out.
    Challenge,
    /// Let through after a challenge.
    Pass,
    Refuse,
}

/// A puzzle: the one a line answers (`ms` set), or the one that was never answered (`expired`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Price {
    pub bits: u8,
    /// Memory the puzzle needs, KiB; 0 for the stage-2 hash-cash.
    pub mem_kib: u32,
    pub count: u8,
    /// Solve time as the service measured it, ms; on answering lines only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ms: Option<u64>,
}

/// What the label header of a request said. Every field is absent without a header.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct LabelRec {
    /// `<kind>-<device>` of a signed label, or the whole header of an allowed unsigned one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label_ok: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label_run: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label_bad: Option<bool>,
}

/// One evaluated load.
#[derive(Serialize)]
pub struct Line<'a> {
    pub ts: u64,
    pub stage: Stage,
    pub run: &'a str,
    pub src: Src,
    pub rel: &'a str,
    /// The sitekey, on the lines of a Turnstile-style flow.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub site: Option<&'a str>,
    pub dec: Dec,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub price: Option<Price>,
    pub sig: &'a Signals,
    pub cli: &'a BTreeMap<String, Value>,
    pub scores: &'a Scores,
    #[serde(flatten)]
    pub label: &'a LabelRec,
}

/// A visitor's own physics-page dump (`POST P/api/physics`): the page's measurement object as sent.
#[derive(Serialize)]
pub struct PhysicsLine<'a> {
    pub ts: u64,
    /// Always `"physics"`.
    pub stage: &'static str,
    pub rel: &'a str,
    pub sig: &'a Signals,
    pub data: &'a serde_json::Value,
    #[serde(flatten)]
    pub label: &'a LabelRec,
}

/// A challenge that was issued and never answered.
#[derive(Serialize)]
pub struct ExpiredLine<'a> {
    pub ts: u64,
    /// Always `"expired"`.
    pub stage: &'static str,
    pub run: &'a str,
    pub src: Src,
    pub rel: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub site: Option<&'a str>,
    pub price: Price,
    /// The stage whose puzzle was never answered.
    pub reached: Stage,
    /// `ttl`, `evicted` or `wrong`.
    pub why: &'static str,
}

/// A `siteverify` with a right secret.
#[derive(Serialize)]
pub struct VerifyLine<'a> {
    pub ts: u64,
    /// Always `"verify"`.
    pub stage: &'static str,
    pub site: &'a str,
    pub rel: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run: Option<&'a str>,
    pub would: Would,
    pub shadow: bool,
    pub success: bool,
}

/// A site's word on what a run turned out to be.
#[derive(Serialize)]
pub struct OutcomeLine<'a> {
    pub ts: u64,
    /// Always `"outcome"`.
    pub stage: &'static str,
    pub site: &'a str,
    pub rel: &'a str,
    pub run: &'a str,
    pub outcome: &'a str,
}

#[derive(Default)]
struct State {
    /// The `YYYYMMDD` the open file and the counters belong to.
    day: String,
    file: Option<File>,
    /// Bytes in today's file.
    bytes: u64,
    capped: bool,
}

pub struct Recorder {
    dir: PathBuf,
    /// Most bytes per day; 0 is unlimited.
    cap: u64,
    state: Mutex<State>,
}

impl Recorder {
    pub fn new(dir: impl Into<PathBuf>, max_bytes_per_day: u64) -> io::Result<Self> {
        let dir = dir.into();
        fs::create_dir_all(&dir)?;
        Ok(Self {
            dir,
            cap: max_bytes_per_day,
            state: Mutex::new(State::default()),
        })
    }

    /// Append one evaluated load. Failures are logged, never raised: a full disk must not take the
    /// service down. The client address is dropped.
    pub fn write(&self, line: &Line<'_>) {
        let mut sig = line.sig.clone();
        sig.ip = None;
        let out = Line {
            ts: line.ts,
            stage: line.stage,
            run: line.run,
            src: line.src,
            rel: line.rel,
            site: line.site,
            dec: line.dec,
            price: line.price,
            sig: &sig,
            cli: line.cli,
            scores: line.scores,
            label: line.label,
        };
        self.push(line.ts, &out);
    }

    /// Append a `physics` line. The client address is dropped.
    pub fn write_physics(&self, line: &PhysicsLine<'_>) {
        let mut sig = line.sig.clone();
        sig.ip = None;
        self.push(
            line.ts,
            &PhysicsLine {
                ts: line.ts,
                stage: line.stage,
                rel: line.rel,
                sig: &sig,
                data: line.data,
                label: line.label,
            },
        );
    }

    /// Append an `expired` line.
    pub fn write_expired(&self, line: &ExpiredLine<'_>) {
        self.push(line.ts, line);
    }

    /// Append a `verify` line.
    pub fn write_verify(&self, line: &VerifyLine<'_>) {
        self.push(line.ts, line);
    }

    /// Append an `outcome` line.
    pub fn write_outcome(&self, line: &OutcomeLine<'_>) {
        self.push(line.ts, line);
    }

    fn push(&self, now_ms: u64, line: &impl Serialize) {
        let mut text = match serde_json::to_string(line) {
            Ok(t) => t,
            Err(e) => {
                tracing::warn!("record: cannot encode line: {e}");
                return;
            }
        };
        text.push('\n');
        if let Err(e) = self.append(&day(now_ms), text.as_bytes()) {
            tracing::warn!("record: cannot write: {e}");
        }
    }

    /// Whether today's lines are being dropped because the day's byte limit was reached.
    pub fn capped(&self, now_ms: u64) -> bool {
        let st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        st.capped && st.day == day(now_ms)
    }

    fn append(&self, day: &str, bytes: &[u8]) -> io::Result<()> {
        let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if st.day != day {
            *st = State {
                day: day.to_owned(),
                ..State::default()
            };
        }
        if st.capped {
            return Ok(());
        }
        if st.file.is_none() {
            let mut opts = OpenOptions::new();
            opts.append(true).create(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
            let f = opts.open(self.dir.join(format!("record-{day}.jsonl")))?;
            // A restart keeps counting from what the file already holds.
            st.bytes = f.metadata()?.len();
            st.file = Some(f);
        }
        if self.cap > 0 && st.bytes + bytes.len() as u64 > self.cap {
            st.capped = true;
            tracing::warn!(
                "record: the {day} file reached record.max_bytes_per_day ({}); further lines are dropped until tomorrow",
                self.cap
            );
            return Ok(());
        }
        let len = st.bytes;
        let f = st.file.as_mut().expect("opened above");
        if let Err(e) = f.write_all(bytes) {
            // Cut off a partial line (full disk), or the next one would be glued to it.
            let _ = f.set_len(len);
            return Err(e);
        }
        st.bytes += bytes.len() as u64;
        Ok(())
    }
}

/// `YYYYMMDD` (UTC) of a unix-millisecond time.
fn day(ms: u64) -> String {
    let (y, m, d) = date(ms);
    format!("{y:04}{m:02}{d:02}")
}

/// `YYYY-MM-DDTHH:MM:SS.mmmZ` of a unix-millisecond time.
pub(crate) fn rfc3339(ms: u64) -> String {
    let (y, m, d) = date(ms);
    let t = ms % 86_400_000;
    let (h, min, s, milli) = (t / 3_600_000, t / 60_000 % 60, t / 1000 % 60, t % 1000);
    format!("{y:04}-{m:02}-{d:02}T{h:02}:{min:02}:{s:02}.{milli:03}Z")
}

/// `(year, month, day)` (UTC) of a unix-millisecond time.
fn date(ms: u64) -> (i64, i64, i64) {
    let z = (ms / 86_400_000) as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scores() -> Scores {
        Scores {
            v: 1,
            ver: "1".into(),
            stage: Stage::Probe,
            bot: 0.5,
            proxy: 0.5,
            auto: 0.5,
            reasons: vec![],
        }
    }

    #[test]
    fn day_matches_known_dates() {
        assert_eq!(day(0), "19700101");
        assert_eq!(day(951_782_400_000), "20000229");
        assert_eq!(day(1_767_225_599_999), "20251231");
        assert_eq!(day(1_767_225_600_000), "20260101");
        assert_eq!(rfc3339(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(rfc3339(1_767_225_599_999), "2025-12-31T23:59:59.999Z");
    }

    #[test]
    fn lines_drop_the_ip_and_keep_the_rest() {
        let dir = tempfile::tempdir().unwrap();
        let rec = Recorder::new(dir.path(), 0).unwrap();
        let sig = Signals {
            ip: Some("203.0.113.9".into()),
            ua: Some("ua".into()),
            ..Signals::default()
        };
        let scores = scores();
        let cli = BTreeMap::from([("m".to_owned(), Value::Map(vec![("k".into(), 1.into())]))]);
        let signed = LabelRec {
            label: Some("human-phone".into()),
            label_ok: Some(true),
            label_run: Some("abcdefghijkl".into()),
            label_bad: None,
        };
        let none = LabelRec::default();
        let mut line = Line {
            ts: 1_767_225_600_000,
            stage: Stage::Probe,
            run: "run1",
            src: Src::Widget,
            rel: "0.2.0/deadbeef",
            site: None,
            dec: Dec::Pass,
            price: Some(Price {
                bits: 8,
                mem_kib: 0,
                count: 4,
                ms: Some(120),
            }),
            sig: &sig,
            cli: &cli,
            scores: &scores,
            label: &signed,
        };
        rec.write(&line);
        line.ts = 1_767_225_601_000;
        line.price = None;
        line.label = &none;
        rec.write(&line);
        let text = fs::read_to_string(dir.path().join("record-20260101.jsonl")).unwrap();
        assert!(!text.contains("203.0.113.9"));
        let lines: Vec<serde_json::Value> = text
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0]["label"], "human-phone");
        assert_eq!(lines[0]["label_ok"], true);
        assert_eq!(lines[0]["label_run"], "abcdefghijkl");
        assert_eq!(lines[0]["run"], "run1");
        assert_eq!(lines[0]["src"], "widget");
        assert_eq!(lines[0]["dec"], "pass");
        assert_eq!(lines[0]["price"]["ms"], 120);
        assert_eq!(lines[0]["sig"]["ua"], "ua");
        assert_eq!(lines[0]["cli"]["m"]["k"], 1);
        for k in ["label", "label_ok", "label_run", "label_bad", "price"] {
            assert!(lines[1].get(k).is_none(), "{k}");
        }
    }

    #[test]
    fn expired_lines_name_the_stage_and_the_puzzle() {
        let dir = tempfile::tempdir().unwrap();
        let rec = Recorder::new(dir.path(), 0).unwrap();
        rec.write_expired(&ExpiredLine {
            ts: 1_767_225_600_000,
            stage: "expired",
            run: "r",
            src: Src::Guard,
            rel: "x/y",
            site: None,
            price: Price {
                bits: 3,
                mem_kib: 2048,
                count: 4,
                ms: None,
            },
            reached: Stage::Heavy,
            why: "ttl",
        });
        let text = fs::read_to_string(dir.path().join("record-20260101.jsonl")).unwrap();
        let v: serde_json::Value = serde_json::from_str(text.trim()).unwrap();
        assert_eq!(v["stage"], "expired");
        assert_eq!(v["reached"], "heavy");
        assert_eq!(v["price"]["mem_kib"], 2048);
        assert!(v["price"].get("ms").is_none());
    }

    #[test]
    fn the_day_cap_drops_lines_reports_it_and_survives_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let t = 1_767_225_600_000;
        let sig = Signals::default();
        let scores = scores();
        let cli = BTreeMap::new();
        let none = LabelRec::default();
        let line = |ts| Line {
            ts,
            stage: Stage::Passive,
            run: "r",
            src: Src::Guard,
            rel: "x",
            site: None,
            dec: Dec::Allow,
            price: None,
            sig: &sig,
            cli: &cli,
            scores: &scores,
            label: &none,
        };
        let one = {
            let probe = Recorder::new(dir.path().join("probe"), 0).unwrap();
            probe.write(&line(t));
            fs::metadata(dir.path().join("probe/record-20260101.jsonl"))
                .unwrap()
                .len()
        };
        let cap = one * 3 + one / 2;
        let rec = Recorder::new(dir.path().join("rec"), cap).unwrap();
        for i in 0..3 {
            rec.write(&line(t + i));
        }
        assert!(!rec.capped(t));
        rec.write(&line(t + 3));
        assert!(rec.capped(t));
        rec.write(&line(t + 4));
        let file = dir.path().join("rec/record-20260101.jsonl");
        assert_eq!(fs::read_to_string(&file).unwrap().lines().count(), 3);
        // The cap is for one UTC day: tomorrow starts clean.
        assert!(!rec.capped(t + 86_400_000));
        rec.write(&line(t + 86_400_000));
        assert!(dir.path().join("rec/record-20260102.jsonl").exists());
        // A restarted recorder counts what the file already holds.
        let again = Recorder::new(dir.path().join("rec"), cap).unwrap();
        again.write(&line(t + 5));
        again.write(&line(t + 6));
        assert!(again.capped(t));
        assert_eq!(fs::read_to_string(&file).unwrap().lines().count(), 3);
    }
}
