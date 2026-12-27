//! `detomate-service --config <file>` runs the service; `--print-default-config` prints a starting config;
//! `replay` runs recorded visits through another config and reports who would be treated differently.

use std::io::BufRead as _;
use std::process::ExitCode;

use detomate_service::app::build;
use detomate_service::config::Config;
use detomate_service::flow::{PeerInfo, system_clock};
use detomate_service::replay::{self, with_overrides};

const USAGE: &str = "usage: detomate-service --config <file> | --print-default-config | healthcheck [--addr HOST:PORT] [--config <file>] | replay --config <file> [--set key=value]... [--base <file>] [--show N] <record file or directory>...";

fn load(path: &str) -> Result<Config, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    Config::from_toml(&text).map_err(|e| format!("{path}: {e}"))
}

fn replay(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let (mut config, mut base, mut show) = (None, None, 20);
    let (mut sets, mut files) = (Vec::new(), Vec::new());
    let mut args = args.iter();
    while let Some(a) = args.next() {
        let mut value = || args.next().ok_or(USAGE);
        match a.as_str() {
            "--config" => config = Some(value()?),
            "--set" => sets.push(value()?.clone()),
            "--base" => base = Some(load(value()?)?),
            "--show" => show = value()?.parse()?,
            path if std::path::Path::new(path).is_dir() => {
                let mut found = Vec::new();
                for entry in std::fs::read_dir(path)? {
                    let p = entry?.path();
                    if p.extension().is_some_and(|e| e == "jsonl") {
                        found.push(p);
                    }
                }
                found.sort();
                files.extend(found);
            }
            path => files.push(path.into()),
        }
    }
    let path = config.ok_or(USAGE)?;
    if files.is_empty() {
        return Err(USAGE.into());
    }
    let candidate = if sets.is_empty() {
        load(path)?
    } else {
        // With overrides alone, the question is what they change in this file.
        base = Some(base.map_or_else(|| load(path), Ok)?);
        let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
        with_overrides(&text, &sets).map_err(|e| format!("{path}: {e}"))?
    };
    let mut readers = Vec::new();
    for f in &files {
        let file = std::fs::File::open(f).map_err(|e| format!("{}: {e}", f.display()))?;
        readers.push(std::io::BufReader::new(file).lines());
    }
    let mut failed = None;
    let lines = readers
        .into_iter()
        .flatten()
        .map_while(|l| l.map_err(|e| failed = Some(e)).ok());
    let report = replay::replay(&candidate, base.as_ref(), lines)?;
    if let Some(e) = failed {
        return Err(format!("reading the record: {e}").into());
    }
    print!("{}", report.render(show));
    Ok(())
}

#[tokio::main]
async fn main() -> ExitCode {
    let level = std::env::var("DETOMATE_LOG")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(tracing::Level::INFO);
    tracing_subscriber::fmt().with_max_level(level).init();
    match run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("detomate-service: {e}");
            ExitCode::FAILURE
        }
    }
}

async fn run() -> Result<(), Box<dyn std::error::Error>> {
    let all: Vec<String> = std::env::args().skip(1).collect();
    match all.first().map(String::as_str) {
        Some("healthcheck") => {
            return detomate_service::healthcheck::run(&all[1..]).map_err(Into::into);
        }
        Some("replay") => return replay(&all[1..]),
        _ => {}
    }
    let mut args = all.into_iter();
    let config = match (args.next().as_deref(), args.next(), args.next()) {
        (Some("--print-default-config"), None, _) => {
            print!("{}", Config::default_toml()?);
            return Ok(());
        }
        (Some("--config"), Some(path), None) => load(&path)?,
        _ => return Err(USAGE.into()),
    };
    if let Some(dir) = &config.record.dir {
        tracing::warn!(
            "RECORD MODE IS ON: every evaluated load is written to {} (user agents, networks, timings; no IPs). \
             Development only; never enable on a production site.",
            dir.display()
        );
    }
    let listen = config.service.listen;
    let gates = detomate_service::gates::build_gates(&config.gates)?;
    let built = build(config, system_clock(), gates)?;
    eprint!("{}", built.report);
    // Installed before "listening" is logged, so a stop arriving right then is not missed.
    let stop = stop_signal()?;
    let listener = tokio::net::TcpListener::bind(listen).await?;
    tracing::info!("listening on {listen}");
    axum::serve(
        listener,
        built
            .router
            .into_make_service_with_connect_info::<PeerInfo>(),
    )
    .with_graceful_shutdown(stop)
    .await?;
    Ok(())
}

/// Resolves on Ctrl-C or, on Unix, SIGTERM: what `docker stop` sends, and what a container's
/// PID 1 ignores unless it has a handler.
fn stop_signal() -> std::io::Result<impl Future<Output = ()> + Send + 'static> {
    #[cfg(unix)]
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    Ok(async move {
        #[cfg(unix)]
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = term.recv() => {}
        }
        #[cfg(not(unix))]
        let _ = tokio::signal::ctrl_c().await;
    })
}
