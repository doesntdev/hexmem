//! Verify and summarize captured evidence. Never initiates a timed workload.
#![forbid(unsafe_code)]
use clap::Parser;
use std::path::PathBuf;
#[derive(Parser)]
struct Options {
    #[arg(long)]
    suite: String,
    #[arg(long)]
    corpus: PathBuf,
}
fn main() -> std::process::ExitCode {
    let args = Options::parse();
    match hexmem::metrics::report(&args.corpus, &args.suite) {
        Ok(data) => {
            println!("{data}");
            std::process::ExitCode::SUCCESS
        }
        Err(message) => {
            eprintln!("evidence rejected: {message}");
            std::process::ExitCode::FAILURE
        }
    }
}
