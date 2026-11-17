use std::io::{self, Write};
use std::process::ExitCode;

use clap::{CommandFactory, Parser};

use git_fame::cli::Args;
use git_fame::{fame, logger, output, stats};

fn run(args: &Args) -> anyhow::Result<()> {
    let cfg = fame::Config::from_args(args)?;
    let auth_stats = fame::auth_stats(&cfg)?;
    let stats_tot = stats::totals(&auth_stats);
    log::debug!("{stats_tot:?}");
    let width =
        terminal_size::terminal_size_of(io::stdout()).map_or(256, |(terminal_size::Width(w), _)| usize::from(w));
    let opts = output::Options {
        sort: args.sort.clone(),
        backend: args.format.clone(),
        cost: cfg.cost,
        row_nums: args.enumerate,
        min_sort_val: args.min,
        width,
    };
    let report = output::tabulate(&auth_stats, &stats_tot, &opts)?;
    let mut stdout = io::stdout().lock();
    match writeln!(stdout, "{report}").and_then(|()| stdout.flush()) {
        Err(e) if e.kind() != io::ErrorKind::BrokenPipe => Err(e.into()),
        _ => Ok(()),
    }
}

fn main() -> ExitCode {
    let args = Args::parse();
    if let Some(shell) = args.print_completion {
        clap_complete::generate(shell, &mut Args::command(), "git-fame", &mut io::stdout());
        return ExitCode::SUCCESS;
    }
    if args.list_formats {
        println!("{}", output::formats().join("\n"));
        return ExitCode::SUCCESS;
    }
    logger::init(logger::level(&args.log));
    log::debug!("{args:?}");
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            log::error!("{e:#}");
            ExitCode::FAILURE
        }
    }
}
