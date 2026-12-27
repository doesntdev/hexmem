#![forbid(unsafe_code)]
mod cli;
mod http;
mod mcp;
mod tools;

#[tokio::main(flavor = "current_thread")]
async fn main() -> std::process::ExitCode {
    match cli::run().await {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("hexmem: {e}");
            std::process::ExitCode::FAILURE
        }
    }
}
