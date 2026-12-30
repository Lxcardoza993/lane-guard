pub mod cli;
pub mod conflict;
pub mod gate;
pub mod git;
pub mod glob;
pub mod handoff;
pub mod manifest;
pub mod store;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::process::exit(cli::run(&args));
}
