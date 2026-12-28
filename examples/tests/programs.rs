//! Runs both programs, which check their own results, on every backend in the build.

use std::process::Command;

fn run(program: &str) {
    let mut backends = vec!["native"];
    if cfg!(feature = "tokio") {
        backends.push("tokio");
    }
    for backend in backends {
        let output = Command::new(program)
            .env("TURUL_BACKEND", backend)
            .output()
            .expect("the program starts");
        assert!(
            output.status.success(),
            "on {backend}: {}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[test]
fn rpc_on_rt() {
    run(env!("CARGO_BIN_EXE_rpc-on-rt"));
}

#[test]
fn rpc_over_http() {
    run(env!("CARGO_BIN_EXE_rpc-over-http"));
}
