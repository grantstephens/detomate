//! `detomate-service --config <file>` runs the service; `--print-default-config` prints a starting config.

use std::process::ExitCode;

use detomate_service::app::build;
use detomate_service::config::Config;
use detomate_service::flow::{PeerInfo, system_clock};

const USAGE: &str = "usage: detomate-service --config <file> | --print-default-config | healthcheck [--addr HOST:PORT] [--config <file>]";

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
    if all.first().map(String::as_str) == Some("healthcheck") {
        return detomate_service::healthcheck::run(&all[1..]).map_err(Into::into);
    }
    let mut args = all.into_iter();
    let config = match (args.next().as_deref(), args.next(), args.next()) {
        (Some("--print-default-config"), None, _) => {
            print!("{}", Config::default_toml()?);
            return Ok(());
        }
        (Some("--config"), Some(path), None) => {
            let text = std::fs::read_to_string(&path).map_err(|e| format!("{path}: {e}"))?;
            Config::from_toml(&text).map_err(|e| format!("{path}: {e}"))?
        }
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
