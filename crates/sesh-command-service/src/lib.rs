mod activation;
pub mod exec;
pub mod help;
mod identity;
mod login;
mod platform;
mod progress;
pub mod project;
pub mod resolve;
mod select;
mod shell;

pub use login::authenticate;
pub use platform::{
    aws_directory, copy_to_clipboard, display_collation, failure, key_value, local_date,
    open_browser, paint, run_picker_eval,
};
pub use select::select;
pub use shell::RoleEnvironment;

use anyhow::{Result, anyhow};
use clap::{Args, CommandFactory, Parser, Subcommand, error::ErrorKind};
use sesh_credentials::CredentialStore;
use sesh_storage::{Session, Storage, TokenCache};
use sesh_workflow::{SnapshotPaths, Workflow};

#[derive(Parser)]
#[command(name = "awsesh", args_override_self = true)]
struct Arguments {
    /// Output environment variables for shell eval.
    #[arg(short = 'e', long, global = true, overrides_with = "no_eval")]
    eval: bool,
    #[arg(long, global = true, hide = true, overrides_with = "eval")]
    no_eval: bool,
    /// Open the AWS console for the active default profile.
    #[arg(short, long, overrides_with = "no_browser")]
    browser: bool,
    /// Cancel an earlier --browser flag.
    #[arg(long, overrides_with = "browser")]
    no_browser: bool,
    /// Legacy flag accepted for compatibility.
    #[arg(long, global = true, overrides_with = "no_print_logs")]
    print_logs: bool,
    /// Legacy flag accepted for compatibility.
    #[arg(long, global = true, overrides_with = "print_logs")]
    no_print_logs: bool,
    /// Legacy flag accepted for compatibility.
    #[arg(long, global = true, overrides_with = "no_log_file")]
    log_file: bool,
    /// Legacy flag accepted for compatibility.
    #[arg(long, global = true, overrides_with = "log_file")]
    no_log_file: bool,
    /// Legacy flag accepted for compatibility.
    #[arg(long, global = true, value_parser = ["DEBUG", "INFO", "WARN", "ERROR"])]
    log_level: Option<String>,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Authenticate with AWS SSO.
    Auth(Auth),
    /// Directly set credentials for a specific account and role.
    Session {
        /// Configured SSO session name (or role name when --account-id is used).
        sso_session: Option<String>,
        /// AWS account name or 12-digit account ID.
        account_name: Option<String>,
        /// IAM role name. If omitted, use the last role for this session and account.
        role_name: Option<String>,
        /// Target name from awsesh.toml.
        #[arg(long)]
        target: Option<String>,
        /// 12-digit AWS account ID (resolves the owning local SSO session automatically).
        #[arg(long, visible_alias = "account")]
        account_id: Option<String>,
        /// SSO start URL to disambiguate when an account appears in multiple SSO organizations.
        #[arg(long)]
        start_url: Option<String>,
        /// IAM role name.
        #[arg(long = "role")]
        role_flag: Option<String>,
        #[command(flatten)]
        options: activation::Options,
    },
    /// Set AWS credentials for an account and role.
    Set {
        /// Configured SSO session name (or role name when --account-id is used).
        session: Option<String>,
        /// AWS account name or 12-digit account ID.
        account: Option<String>,
        /// IAM role to select.
        role: Option<String>,
        /// Target name from awsesh.toml.
        #[arg(long)]
        target: Option<String>,
        /// 12-digit AWS account ID (resolves the owning local SSO session automatically).
        #[arg(long, visible_alias = "account")]
        account_id: Option<String>,
        /// SSO start URL to disambiguate when an account appears in multiple SSO organizations.
        #[arg(long)]
        start_url: Option<String>,
        /// IAM role name.
        #[arg(long = "role")]
        role_flag: Option<String>,
        /// Output the resulting credential metadata as JSON.
        #[arg(short, long)]
        json: bool,
        #[command(flatten)]
        options: activation::Options,
    },
    /// List active credentials.
    Credentials {
        /// Limit the list to a configured SSO session.
        session: Option<String>,
        /// Output as JSON.
        #[arg(short, long)]
        json: bool,
        /// Include expired credentials.
        #[arg(short, long)]
        all: bool,
    },
    /// Show current AWS identity.
    Whoami {
        /// Output as JSON.
        #[arg(short, long)]
        json: bool,
    },
    /// Open the configuration directory in an editor.
    Config,
    /// Open the data directory in an editor.
    Data,
}

#[derive(Args)]
struct Auth {
    /// Configured SSO session name.
    session: Option<String>,
    /// List configured SSO sessions.
    #[arg(short, long)]
    list: bool,
    /// Delete an SSO session by name.
    #[arg(short, long)]
    delete: Option<String>,
    /// Open the verification URL in a browser (default).
    #[arg(long, overrides_with = "no_browser")]
    browser: bool,
    /// Skip opening a browser on headless hosts.
    #[arg(long, overrides_with = "browser")]
    no_browser: bool,
}

struct Context {
    paths: SnapshotPaths,
    storage: Storage,
    credentials: CredentialStore,
    workflow: Workflow,
}

impl Context {
    fn new() -> Result<Self> {
        let paths = SnapshotPaths::from_environment().map_err(anyhow::Error::msg)?;
        let storage = Storage::new(&paths.config_dir, &paths.data_dir);
        let config_dir = paths.config_dir.clone();
        let resolve = move || aws_directory(&config_dir);
        let credentials = CredentialStore::new(paths.data_dir.join("storage"), resolve.clone());
        let workflow = Workflow::with_aws_directory(paths.clone(), resolve);
        Ok(Self {
            paths,
            storage,
            credentials,
            workflow,
        })
    }

    async fn login(&self, session: &Session, browser: bool) -> Result<TokenCache> {
        platform::info(&format!(
            "Authenticating with session '{}'...",
            platform::display(&session.name)
        ));
        platform::info(&format!(
            "Start URL: {}",
            platform::display(&session.start_url)
        ));
        platform::info(&format!(
            "SSO Region: {}\n",
            platform::display(&session.sso_region)
        ));
        let prompt = self.workflow.start_login(&session.name).await?;
        platform::info("Please visit the following URL and enter the code:\n");
        println!(
            "  URL:  {}\n  Code: {}\n",
            platform::display(&prompt.url),
            platform::display(&prompt.code)
        );
        if platform::copy_to_clipboard(&prompt.code) {
            platform::info("Verification code copied to clipboard!\n");
        }
        platform::info(if browser && platform::open_browser(&prompt.url) {
            "Opening browser...\n"
        } else {
            "Visit the URL above to authorize.\n"
        });
        platform::info("Waiting for authorization...");
        login::wait_for_authorization(&self.workflow, &session.name)
            .await
            .map_err(|error| anyhow!("Authentication failed: {error}"))?;
        login::cached_token(&self.storage, session)
    }

    async fn auth(&self, args: Auth) -> Result<i32> {
        if args.list {
            let sessions = self.storage.sessions_in_directory_order()?;
            if sessions.is_empty() {
                platform::info("No SSO sessions configured.");
                platform::info("Run 'awsesh auth' to create a new session.");
            } else {
                platform::info(&format!("Found {} SSO session(s):\n", sessions.len()));
                for session in sessions {
                    println!("  - {}", platform::display(&session.name));
                    println!("    Start URL: {}", platform::display(&session.start_url));
                    println!("    SSO Region: {}", platform::display(&session.sso_region));
                    println!(
                        "    Default Region: {}\n",
                        platform::display(&session.default_region)
                    );
                }
            }
            return Ok(0);
        }
        if let Some(name) = args.delete.filter(|name| !name.is_empty()) {
            let label = platform::display(&name);
            if !self.storage.session_exists(&name)? {
                return Ok(platform::failure(&format!(
                    "SSO Session '{label}' does not exist."
                )));
            }
            self.storage.remove_session(&name)?;
            platform::success(&format!("SSO Session '{label}' deleted successfully."));
            return Ok(0);
        }
        let Some(name) = args.session.filter(|name| !name.is_empty()) else {
            let status = platform::failure("No SSO session specified.");
            platform::info("Usage: awsesh auth <session>");
            platform::info("   or: awsesh auth --list");
            platform::info("\nTo create a new session, run 'awsesh' and follow the prompts.");
            return Ok(status);
        };
        let Some(session) = self.storage.session(&name)? else {
            let status = platform::failure(&format!(
                "SSO Session '{}' not found.",
                platform::display(&name)
            ));
            platform::info("Run 'awsesh auth --list' to see available sessions.");
            return Ok(status);
        };
        let token = self.login(&session, !args.no_browser).await?;
        platform::success("Authentication successful!");
        platform::info(&format!(
            "Token cached and will expire at {}",
            platform::local_date(token.expires_at)
        ));
        Ok(0)
    }
}

fn handles(args: &[String]) -> bool {
    let mut root_action = false;
    let mut command = None;
    let mut log_level = false;
    let mut help_flag = false;
    let mut help_command = false;
    for arg in args {
        if log_level {
            log_level = false;
            continue;
        }
        match arg.as_str() {
            "--" => break,
            "--version" | "-v" => return false,
            "--help" | "-h" => help_flag = true,
            "--log-level" => log_level = true,
            "--eval" | "-e" | "--browser" | "-b" => root_action = true,
            _ if arg.starts_with('-') && !arg.starts_with("--") => {
                root_action |= arg.contains(['b', 'e']);
            }
            _ if arg.starts_with('-') => {}
            "help" if command.is_none() && !help_command => help_command = true,
            _ if command.is_none() => command = Some(arg.as_str()),
            _ => {}
        }
    }
    if let Some(command) = command {
        matches!(
            command,
            "auth" | "session" | "set" | "credentials" | "whoami" | "config" | "data"
        )
    } else {
        root_action && !help_flag && !help_command
    }
}

/// Run a legacy command with arguments excluding the executable name.
/// Return `None` when the caller should dispatch the command.
pub async fn run(args: &[String]) -> std::result::Result<Option<i32>, String> {
    run_with_terminal_width(args, None).await
}

/// Run a legacy command with the terminal width available for help formatting.
pub async fn run_with_terminal_width(
    args: &[String],
    columns: Option<u16>,
) -> std::result::Result<Option<i32>, String> {
    if !handles(args) {
        return Ok(None);
    }
    let args = std::iter::once("awsesh").chain(args.iter().map(String::as_str));
    let arguments = match Arguments::try_parse_from(args.clone()) {
        Ok(arguments) => arguments,
        Err(error) => {
            if error.kind() == ErrorKind::DisplayHelp {
                help::print(Arguments::command(), args, columns, false)
                    .map_err(|error| error.to_string())?;
                return Ok(Some(0));
            }
            error.print().map_err(|error| error.to_string())?;
            return Ok(Some(1));
        }
    };
    run_command(arguments)
        .await
        .map(Some)
        .map_err(|error| format!("{error:#}"))
}

async fn run_command(args: Arguments) -> Result<i32> {
    let context = Context::new()?;
    match args.command {
        Some(Command::Auth(auth)) => context.auth(auth).await,
        Some(Command::Session {
            sso_session,
            account_name,
            role_name,
            target,
            account_id,
            start_url,
            role_flag,
            options,
        }) => activation::direct(
            &context,
            activation::DirectRequest {
                sso_session,
                account_name,
                role_name,
                target,
                account_id,
                start_url,
                role_flag,
                options,
                eval: args.eval,
            },
        )
        .await
        .map_err(|error| anyhow!("Failed to set credentials: {error}")),
        Some(Command::Set {
            session,
            account,
            role,
            target,
            account_id,
            start_url,
            role_flag,
            json,
            options,
        }) => {
            activation::set(
                &context,
                activation::SetRequest {
                    session,
                    account,
                    role,
                    target,
                    account_id,
                    start_url,
                    role_flag,
                    options,
                    eval: args.eval,
                    json,
                },
            )
            .await
        }
        Some(Command::Credentials { session, json, all }) => {
            identity::list(&context, session.as_deref(), json, all)
        }
        Some(Command::Whoami { json }) => identity::whoami(&context, json),
        Some(Command::Config) => platform::open_path("config", &context.paths.config_dir),
        Some(Command::Data) => platform::open_path("data", &context.paths.data_dir),
        None if args.browser => identity::open_default(&context),
        None if args.eval => run_picker_eval(None),
        None => Ok(0),
    }
}
