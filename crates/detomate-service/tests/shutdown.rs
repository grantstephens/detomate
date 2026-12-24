//! The binary shuts down cleanly on SIGTERM, which is what `docker stop` sends. As a
//! container's PID 1 a process without a handler ignores it and is killed at the stop timeout.
#![cfg(unix)]

use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[test]
fn sigterm_shuts_the_service_down() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("detomate.toml");
    std::fs::write(
        &config,
        format!(
            "[service]\nlisten = \"127.0.0.1:0\"\nsecret_file = \"{}\"\n",
            dir.path().join("secret").display()
        ),
    )
    .unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_detomate-service"))
        .arg("--config")
        .arg(&config)
        .env_remove("DETOMATE_LOG")
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    // Kept open until the child is gone, so its last log lines have somewhere to go.
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    assert!(
        lines.any(|l| l.unwrap().contains("listening on")),
        "the service did not start"
    );
    let sent = Command::new("kill")
        .args(["-TERM", &child.id().to_string()])
        .status()
        .unwrap();
    assert!(sent.success());
    let deadline = Instant::now() + Duration::from_secs(10);
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if Instant::now() > deadline {
            child.kill().unwrap();
            panic!("still running 10 s after SIGTERM");
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(status.success(), "not a clean exit: {status}");
}
