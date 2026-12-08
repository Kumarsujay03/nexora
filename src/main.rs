// Nexora: keeps the desktop responsive when RAM + swap run low by freezing apps
// you are not using, and closing one only as a last resort. std only, no dependencies.

mod act;
mod cli;
mod config;
mod cpu;
mod daemon;
mod notify;
mod squeeze;
mod state;
mod sys;
mod update;

fn main() {
    sys::default_sigpipe();
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::process::exit(cli::run(args));
}
