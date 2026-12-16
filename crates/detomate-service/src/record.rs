//! Development record mode: one JSON line per evaluated load, for calibrating modules.
//! Off unless `record.dir` is set. This is the single exception to "store nothing about
//! visitors": the client address is dropped, everything else the modules saw is kept.

use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

use detomate_proto::{Scores, Signals, Stage, Value};
use serde::Serialize;

pub struct Recorder {
    dir: PathBuf,
    /// The open file and the `YYYYMMDD` it belongs to.
    file: Mutex<Option<(String, File)>>,
}

#[derive(Serialize)]
struct Line<'a> {
    ts: u64,
    stage: Stage,
    sig: Signals,
    cli: &'a BTreeMap<String, Value>,
    scores: &'a Scores,
    #[serde(skip_serializing_if = "Option::is_none")]
    label: Option<&'a str>,
}

impl Recorder {
    pub fn new(dir: impl Into<PathBuf>) -> io::Result<Self> {
        let dir = dir.into();
        fs::create_dir_all(&dir)?;
        Ok(Self {
            dir,
            file: Mutex::new(None),
        })
    }

    /// Append one line to `record-YYYYMMDD.jsonl`. Failures are logged, never raised: a full
    /// disk must not take the service down.
    pub fn write(
        &self,
        now_ms: u64,
        stage: Stage,
        sig: &Signals,
        cli: &BTreeMap<String, Value>,
        scores: &Scores,
        label: Option<&str>,
    ) {
        let mut sig = sig.clone();
        sig.ip = None;
        let line = Line {
            ts: now_ms,
            stage,
            sig,
            cli,
            scores,
            label,
        };
        let mut text = match serde_json::to_string(&line) {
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

    fn append(&self, day: &str, bytes: &[u8]) -> io::Result<()> {
        let mut slot = self.file.lock().unwrap_or_else(PoisonError::into_inner);
        if slot.as_ref().is_none_or(|(d, _)| d != day) {
            let mut opts = OpenOptions::new();
            opts.append(true).create(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
            *slot = Some((
                day.to_owned(),
                opts.open(self.dir.join(format!("record-{day}.jsonl")))?,
            ));
        }
        let (_, f) = slot.as_mut().expect("opened above");
        f.write_all(bytes)
    }
}

/// `YYYYMMDD` (UTC) of a unix-millisecond time.
fn day(ms: u64) -> String {
    let z = (ms / 86_400_000) as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}{m:02}{d:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn day_matches_known_dates() {
        assert_eq!(day(0), "19700101");
        assert_eq!(day(951_782_400_000), "20000229");
        assert_eq!(day(1_767_225_599_999), "20251231");
        assert_eq!(day(1_767_225_600_000), "20260101");
    }

    #[test]
    fn lines_drop_the_ip_and_keep_the_rest() {
        let dir = tempfile::tempdir().unwrap();
        let rec = Recorder::new(dir.path()).unwrap();
        let sig = Signals {
            ip: Some("203.0.113.9".into()),
            ua: Some("ua".into()),
            ..Signals::default()
        };
        let scores = Scores {
            v: 1,
            ver: "1".into(),
            stage: Stage::Probe,
            bot: 0.5,
            proxy: 0.5,
            auto: 0.5,
            reasons: vec![],
        };
        let cli = BTreeMap::from([("m".to_owned(), Value::Map(vec![("k".into(), 1.into())]))]);
        rec.write(
            1_767_225_600_000,
            Stage::Probe,
            &sig,
            &cli,
            &scores,
            Some("bot-a"),
        );
        rec.write(1_767_225_601_000, Stage::Probe, &sig, &cli, &scores, None);
        let text = fs::read_to_string(dir.path().join("record-20260101.jsonl")).unwrap();
        assert!(!text.contains("203.0.113.9"));
        let lines: Vec<serde_json::Value> = text
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0]["label"], "bot-a");
        assert_eq!(lines[0]["sig"]["ua"], "ua");
        assert_eq!(lines[0]["cli"]["m"]["k"], 1);
        assert!(lines[1].get("label").is_none());
    }
}
