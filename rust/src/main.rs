#![forbid(unsafe_code)]
mod blink;
mod cli;
#[cfg(target_os = "linux")]
mod hermes;
mod http;
mod managed;
mod mcp;
mod setup;
mod tools;

#[tokio::main(flavor = "current_thread")]
async fn main() -> std::process::ExitCode {
    if let Some(status) = setup::dispatch(&std::env::args_os().collect::<Vec<_>>()).await {
        return status;
    }
    match cli::run().await {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("hexmem: {e}");
            std::process::ExitCode::FAILURE
        }
    }
}
