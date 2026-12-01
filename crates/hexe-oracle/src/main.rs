//! The `hexe-oracle` binary: loads the config, starts the listeners, logs to
//! stderr (journald / `docker logs`), and exits on SIGINT / SIGTERM.
//!
//! ```text
//! hexe-oracle --config /etc/hexe-oracle/config.toml
//! hexe-oracle --check --config /etc/hexe-oracle/config.toml
//! ```

use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "usage: hexe-oracle [--check] --config <path>
  --config <path>  the server configuration (TOML); see docs/ORACLE.md
  --check          validate the configuration and the certificate, then exit
  --version        print the version
Authorized use only: run it for engagements you are permitted to test.";

fn main() -> ExitCode {
    let mut config: Option<PathBuf> = None;
    let mut check = false;
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--config" | "-c") => config = args.next().map(PathBuf::from),
            Some("--check") => check = true,
            Some("--version" | "-V") => {
                println!("hexe-oracle {}", env!("CARGO_PKG_VERSION"));
                return ExitCode::SUCCESS;
            }
            Some("--help" | "-h") => {
                println!("{USAGE}");
                return ExitCode::SUCCESS;
            }
            _ => {
                eprintln!("{USAGE}");
                return ExitCode::from(2);
            }
        }
    }
    let Some(path) = config else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_env("HEXE_ORACLE_LOG")
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .init();
    let config = match hexe_oracle::Config::load(&path) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("hexe-oracle: {e}");
            return ExitCode::from(2);
        }
    };
    if check {
        if let Some(files) = &config.tls {
            if let Err(e) = hexe_oracle::tls::acceptor(&files.cert, &files.key) {
                eprintln!("hexe-oracle: {e}");
                return ExitCode::from(2);
            }
        }
        println!("hexe-oracle: configuration OK ({})", config.domain);
        return ExitCode::SUCCESS;
    }
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(r) => r,
        Err(e) => {
            eprintln!("hexe-oracle: cannot start the runtime: {e}");
            return ExitCode::FAILURE;
        }
    };
    runtime.block_on(async move {
        let mut running = match hexe_oracle::start(config).await {
            Ok(r) => r,
            Err(e) => {
                eprintln!("hexe-oracle: {e}");
                return ExitCode::FAILURE;
            }
        };
        tokio::select! {
            () = shutdown_signal() => {
                tracing::info!("shutting down");
                running.shutdown().await;
                ExitCode::SUCCESS
            }
            () = running.wait() => {
                tracing::error!("a listener stopped");
                ExitCode::FAILURE
            }
        }
    })
}

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        match signal(SignalKind::terminate()) {
            Ok(mut term) => {
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => {}
                    _ = term.recv() => {}
                }
            }
            Err(_) => {
                let _ = tokio::signal::ctrl_c().await;
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}
