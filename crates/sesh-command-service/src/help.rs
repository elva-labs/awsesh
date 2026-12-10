use clap::{
    ColorChoice, Command,
    builder::styling::{AnsiColor, Styles},
};
use std::{
    env,
    ffi::OsString,
    io::{self, IsTerminal},
};

const ACCENT: clap::builder::styling::Style = AnsiColor::Cyan.on_default().bold();
const WORDMARK: &str = r"                                      _
                                     ( )
   _ _  _   _   _   ___    __    ___ | |__
 /'_` )( ) ( ) ( )/',__) /'__`\/',__)|  _ `\
( (_| || \_/ \_/ |\__, \(  ___/\__, \| | | |
`\__,_)`\___x___/'(____/`\____)(____/(_) (_)";

fn configure(command: Command, width: usize) -> Command {
    command
        .before_help(format!("{ACCENT}awsesh by elva{ACCENT:#}"))
        .styles(Styles::styled().header(ACCENT))
        .term_width(width.min(80))
        .next_line_help(width < 60)
        .mut_subcommands(|subcommand| configure(subcommand, width))
}

fn color_choice(terminal: bool) -> ColorChoice {
    let force = env::var_os("FORCE_COLOR");
    if env::var_os("NO_COLOR").is_some() || force.as_deref().is_some_and(|value| value == "0") {
        ColorChoice::Never
    } else if force.is_some_and(|value| !value.is_empty()) {
        ColorChoice::Always
    } else if terminal && env::var_os("TERM").is_none_or(|value| value != "dumb") {
        ColorChoice::Auto
    } else {
        ColorChoice::Never
    }
}

/// Render a previously recognized help request without styling ordinary parser errors.
pub fn print(
    command: Command,
    args: impl IntoIterator<Item = impl Into<OsString> + Clone>,
    columns: Option<u16>,
    root_banner: bool,
) -> io::Result<()> {
    let terminal = io::stdout().is_terminal();
    let width = usize::from(columns.unwrap_or(80));
    let color = color_choice(terminal);
    let mut command = configure(command.bin_name("awsesh").color(color), width);
    if root_banner && terminal && width >= 60 && color != ColorChoice::Never {
        command = command.before_help(format!(
            "{ACCENT}{WORDMARK}{ACCENT:#}\n         AWS Session Manager by Elva"
        ));
    }
    if let Err(help) = command.try_get_matches_from(args) {
        help.print()?;
    }
    Ok(())
}
