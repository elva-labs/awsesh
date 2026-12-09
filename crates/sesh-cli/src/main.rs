mod access_sets;
mod migration;
mod picker;
mod sessions;
mod shell;
mod snapshot;

use anyhow::{Result, bail, ensure};
use clap::{
    CommandFactory, Parser, Subcommand,
    error::{ContextKind, ContextValue, ErrorKind},
};
use serde::Serialize;
use sesh_command_service::help;
use sesh_core::SnapshotPaths;
use sesh_storage::Storage;
use sesh_workflow::Workflow;
use std::{
    env, fs,
    io::{self, IsTerminal, Write},
    path::{Path, PathBuf},
};

#[derive(Parser)]
#[command(
    name = "sesh",
    version,
    disable_version_flag = true,
    about = "Manage AWS SSO sessions and credentials",
    after_help = "Run 'awsesh' without a command to open the interactive account picker."
)]
struct Cli {
    /// Print version.
    #[arg(short = 'v', long, action = clap::ArgAction::Version)]
    version: Option<bool>,
    /// Print embedded license notices and relinking information.
    #[arg(long)]
    licenses: bool,
    /// Output shell commands for the current terminal.
    #[arg(short, long, global = true)]
    eval: bool,
    /// Open the AWS console for the active default profile.
    #[arg(short, long)]
    browser: bool,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Open the interactive account picker.
    Tui {
        /// Open the picker for this SSO session.
        session: Option<String>,
    },
    #[command(hide = true)]
    TuiEval {
        capture: PathBuf,
        #[arg(long)]
        session: Option<String>,
    },
    /// List all SSO sessions.
    Sessions {
        /// Output as JSON.
        #[arg(short, long)]
        json: bool,
    },
    /// List accounts for an SSO session.
    Accounts {
        /// Configured SSO session name.
        session: Option<String>,
        /// Output as JSON.
        #[arg(short, long)]
        json: bool,
        /// Read only locally cached accounts.
        #[arg(long)]
        cached: bool,
    },
    /// Authenticate with AWS SSO.
    Auth,
    /// List active credentials.
    Credentials,
    /// Show current AWS identity.
    Whoami,
    /// Set AWS credentials for an account and role.
    Set,
    /// Directly set credentials for a specific account and role.
    Session,
    /// Manage and use local AWS access sets.
    #[command(visible_aliases = ["access-sets", "profiles"], subcommand)]
    AccessSet(access_sets::AccessSet),
    /// Open the config directory in an editor.
    Config,
    /// Open the data directory in an editor.
    Data,
    /// Migrate sessions from the legacy INI configuration.
    Migrate {
        /// Preview the migration without writing changes.
        #[arg(long)]
        dry_run: bool,
        /// Proceed even if local sessions already exist.
        #[arg(long)]
        force: bool,
    },
    /// Print the local snapshot as JSON.
    Snapshot,
}

struct Context {
    paths: SnapshotPaths,
    storage: Storage,
}

impl Context {
    fn new() -> Result<Self> {
        let paths = SnapshotPaths::from_environment().map_err(anyhow::Error::msg)?;
        let storage = Storage::new(&paths.config_dir, &paths.data_dir);
        Ok(Self { paths, storage })
    }

    fn workflow(&self) -> Workflow {
        let config = self.paths.config_dir.clone();
        Workflow::with_aws_directory(self.paths.clone(), move || {
            sesh_command_service::aws_directory(&config)
        })
    }

    fn picker(&self, session: Option<&str>, eval: bool) -> Result<Option<picker::Selection>> {
        ensure!(
            io::stdin().is_terminal() && io::stdout().is_terminal(),
            "the account picker needs an interactive terminal; use 'sesh accounts --json' for scripts"
        );
        picker::pick(self.workflow(), session, eval)
    }
}

fn write_json(output: &mut impl Write, value: &impl Serialize) -> Result<()> {
    serde_json::to_writer_pretty(&mut *output, value)?;
    writeln!(output)?;
    Ok(())
}

fn choose<'a, T>(
    label: &str,
    options: &'a [T],
    display_option: impl Fn(&T) -> String,
) -> Result<Option<&'a T>> {
    ensure!(
        io::stdin().is_terminal() && io::stderr().is_terminal(),
        "specify {label} on the command line"
    );
    let mut output = io::stderr().lock();
    writeln!(output, "Select {label}:")?;
    for (index, option) in options.iter().enumerate() {
        writeln!(
            output,
            "  {}. {}",
            index + 1,
            snapshot::display(&display_option(option))
        )?;
    }
    loop {
        write!(output, "Number (Enter to cancel): ")?;
        output.flush()?;
        let mut input = String::new();
        io::stdin().read_line(&mut input)?;
        if input.trim().is_empty() {
            return Ok(None);
        }
        if let Some(value) = input
            .trim()
            .parse::<usize>()
            .ok()
            .and_then(|index| index.checked_sub(1))
            .and_then(|index| options.get(index))
        {
            return Ok(Some(value));
        }
    }
}

async fn run(cli: Cli) -> Result<i32> {
    if cli.licenses {
        ensure!(
            cli.command.is_none() && !cli.eval && !cli.browser,
            "use --licenses on its own"
        );
        io::stdout()
            .lock()
            .write_all(include_bytes!(concat!(env!("OUT_DIR"), "/licenses.txt")))?;
        return Ok(0);
    }
    let context = Context::new()?;
    match cli.command {
        None if cli.browser => bail!("root browser command was not handled"),
        None => return run_picker(&context, None, cli.eval),
        Some(Command::Tui { session }) => {
            return run_picker(&context, session.as_deref(), cli.eval);
        }
        Some(Command::TuiEval { capture, session }) => {
            run_eval_picker(&context, session.as_deref(), &capture)?;
        }
        Some(Command::Sessions { json }) => sessions::list(&context, json)?,
        Some(Command::Accounts {
            session,
            json,
            cached,
        }) => {
            sessions::accounts(&context, session.as_deref(), json, cached).await?;
        }
        Some(Command::AccessSet(command)) => {
            return access_sets::run(&context, command, cli.eval).await;
        }
        Some(Command::Migrate { dry_run, force }) => {
            let args = [(dry_run, "--dry-run"), (force, "--force")]
                .into_iter()
                .filter(|(enabled, _)| *enabled)
                .map(|(_, flag)| flag.to_owned())
                .collect::<Vec<_>>();
            migration::run(&args).map_err(anyhow::Error::msg)?;
        }
        Some(Command::Snapshot) => {
            let snapshot = context
                .paths
                .desktop_startup()
                .map_err(anyhow::Error::msg)?;
            write_json(&mut io::stdout().lock(), &snapshot)?;
        }
        Some(
            Command::Auth
            | Command::Credentials
            | Command::Whoami
            | Command::Set
            | Command::Session
            | Command::Config
            | Command::Data,
        ) => bail!("command was not handled"),
    }
    Ok(0)
}

fn run_picker(context: &Context, session: Option<&str>, eval: bool) -> Result<i32> {
    if eval {
        return sesh_command_service::run_picker_eval(session);
    }
    context.picker(session, false)?;
    Ok(0)
}

fn run_eval_picker(context: &Context, session: Option<&str>, capture: &Path) -> Result<()> {
    let metadata = fs::symlink_metadata(capture)?;
    ensure!(
        metadata.is_file() && metadata.len() == 0,
        "invalid picker capture file"
    );
    let mut output = fs::OpenOptions::new().write(true).open(capture)?;
    if let Some(selection) = context.picker(session, true)? {
        writeln!(output, "{}", selection.shell_environment()?)?;
    }
    Ok(())
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let result = run_cli().await;
    match result {
        Ok(0) => {}
        Ok(status) => std::process::exit(status),
        Err(error) => {
            eprintln!("sesh: {}", snapshot::display(&format!("{error:#}")));
            std::process::exit(1);
        }
    }
}

async fn run_cli() -> Result<i32> {
    let columns = opentui::term::size().ok().map(|(columns, _)| columns);
    let args = env::args_os()
        .skip(1)
        .map(|arg| arg.into_string())
        .collect::<Result<Vec<_>, _>>();
    if let Ok(args) = args
        && !args
            .iter()
            .take_while(|arg| *arg != "--")
            .any(|arg| arg == "--licenses")
        && let Some(status) = sesh_command_service::run_with_terminal_width(&args, columns)
            .await
            .map_err(anyhow::Error::msg)?
    {
        return Ok(status);
    }
    let cli = Cli::try_parse().unwrap_or_else(|error| {
        if error.kind() == ErrorKind::DisplayHelp {
            let _ = help::print(Cli::command(), env::args_os(), columns, true);
            std::process::exit(0);
        }
        if error.kind() == ErrorKind::DisplayVersion {
            println!("{}", env!("CARGO_PKG_VERSION"));
            std::process::exit(0);
        }
        if error.kind() == ErrorKind::InvalidSubcommand
            && let Some(ContextValue::String(argument)) = error.get(ContextKind::InvalidSubcommand)
        {
            eprintln!("sesh: Unknown argument: {}", snapshot::display(argument));
            std::process::exit(1);
        }
        let usage_error = error.use_stderr();
        let _ = error.print();
        if usage_error {
            std::process::exit(1);
        }
        std::process::exit(0);
    });
    run(cli).await
}
