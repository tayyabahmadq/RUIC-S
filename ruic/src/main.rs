use clap::Parser;

fn main() -> anyhow::Result<()> {
    let cli = ruic::cli::Cli::parse();
    ruic::cli::dispatch(cli)
}
