//! The `molt` binary: arguments, a tokio runtime, Ctrl-C, and the real engine.
#![forbid(unsafe_code)]

use std::io::{stderr, stdout};
use std::process::ExitCode;
use std::time::Duration;

use molt_cli::engine::start_engine;
use molt_cli::{Io, run};
use molt_engine::SystemClock;
use molt_store::Env;
use tokio::sync::mpsc;

fn main() -> ExitCode {
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("Molt couldn't start its runtime: {error}.");
            return ExitCode::from(molt_cli::exit::Exit::Error.code());
        }
    };
    let exit = runtime.block_on(async {
        let (press, interrupts) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            while tokio::signal::ctrl_c().await.is_ok() {
                if press.send(()).is_err() {
                    break;
                }
            }
        });
        let env = Env::from_process();
        let (mut out, mut err) = (stdout(), stderr());
        run(
            std::env::args_os(),
            Io {
                stdout: &mut out,
                stderr: &mut err,
                clock: &SystemClock,
                env: &env,
                interrupts,
            },
            start_engine,
        )
        .await
    });
    // Don't wait for stray background work (the Ctrl-C listener, a download that was
    // abandoned) once the run is over.
    runtime.shutdown_timeout(Duration::from_secs(2));
    ExitCode::from(exit.code())
}
