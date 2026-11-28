use clap::Parser;

#[derive(Parser)]
#[command(version, about = chevren::messages::ABOUT)]
struct Cli {}

fn main() {
    let _cli = Cli::parse();
}
