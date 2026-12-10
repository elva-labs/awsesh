use crate::platform;
use anyhow::{Result, ensure};
use crossterm::{
    cursor::{Hide, MoveToColumn, MoveUp, Show},
    event::{self, Event, KeyCode, KeyEventKind, KeyModifiers},
    queue,
    terminal::{self, Clear, ClearType},
};
use std::io::{self, IsTerminal, Write};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

struct Prompt<W: Write> {
    output: W,
    rows: u16,
}

impl<W: Write> Prompt<W> {
    fn new(output: W) -> Result<Self> {
        terminal::enable_raw_mode()?;
        let mut prompt = Self { output, rows: 0 };
        queue!(prompt.output, Hide)?;
        Ok(prompt)
    }

    fn draw(&mut self, lines: &[String]) -> Result<()> {
        if self.rows > 0 {
            queue!(
                self.output,
                MoveUp(self.rows),
                MoveToColumn(0),
                Clear(ClearType::FromCursorDown)
            )?;
        }
        for line in lines {
            write!(self.output, "{line}\r\n")?;
        }
        self.output.flush()?;
        self.rows = u16::try_from(lines.len())?;
        Ok(())
    }
}

impl<W: Write> Drop for Prompt<W> {
    fn drop(&mut self) {
        let _ = queue!(self.output, Show);
        let _ = self.output.flush();
        let _ = terminal::disable_raw_mode();
    }
}

pub(super) fn select<'a, T>(
    subject: &str,
    options: &'a [T],
    describe: impl Fn(&T) -> (&str, Option<&str>),
    quiet: bool,
) -> Result<Option<&'a T>> {
    if options.is_empty() {
        return Ok(None);
    }
    let interactive_output = if quiet {
        io::stderr().is_terminal()
    } else {
        io::stdout().is_terminal()
    };
    ensure!(
        io::stdin().is_terminal() && interactive_output,
        "Select {subject} in a terminal or specify it on the command line."
    );
    let output: Box<dyn Write> = if quiet {
        Box::new(io::stderr().lock())
    } else {
        Box::new(io::stdout().lock())
    };
    let mut prompt = Prompt::new(output)?;
    let choices: Vec<_> = options
        .iter()
        .map(describe)
        .map(|(label, hint)| (platform::display(label), hint.map(platform::display)))
        .collect();
    let mut selected = 0;
    loop {
        let (columns, rows) = terminal::size().unwrap_or((80, 24));
        let frame = menu(subject, &choices, selected, columns, rows);
        prompt.draw(&frame)?;
        loop {
            let key = match event::read()? {
                Event::Resize(..) => break,
                Event::Key(key) if key.kind != KeyEventKind::Release => key,
                _ => continue,
            };
            let cancelled = key.code == KeyCode::Esc
                || (matches!(key.code, KeyCode::Char('c' | 'd'))
                    && key.modifiers.contains(KeyModifiers::CONTROL));
            if cancelled || key.code == KeyCode::Enter {
                prompt.draw(&summary(subject, &choices[selected].0, columns, cancelled))?;
                return Ok((!cancelled).then_some(&options[selected]));
            }
            if key
                .modifiers
                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
            {
                continue;
            }
            match key.code {
                KeyCode::Up | KeyCode::Left | KeyCode::Char('k' | 'h') => {
                    selected = selected.checked_sub(1).unwrap_or(options.len() - 1);
                }
                KeyCode::Down | KeyCode::Right | KeyCode::Char('j' | 'l') => {
                    selected = (selected + 1) % options.len();
                }
                _ => continue,
            }
            break;
        }
    }
}

fn menu(
    subject: &str,
    choices: &[(String, Option<String>)],
    selected: usize,
    columns: u16,
    rows: u16,
) -> Vec<String> {
    let width = usize::from(columns.saturating_sub(6));
    let visible = usize::from(rows.saturating_sub(5)).max(3);
    let start = selected
        .saturating_sub(visible.saturating_sub(3).max(1))
        .min(choices.len().saturating_sub(visible));
    let end = (start + visible).min(choices.len());
    let rail = platform::paint("36", "│");
    let mut lines = vec![
        platform::paint("90", "│"),
        heading("36", "◆", subject, columns),
    ];
    for (index, (label, hint)) in choices.iter().enumerate().take(end).skip(start) {
        let line = if (index == start && start > 0) || (index + 1 == end && end < choices.len()) {
            platform::paint("2", "...")
        } else if index == selected {
            let label = clipped(label, width);
            let remaining = width.saturating_sub(label.width() + 1);
            let hint = hint
                .as_ref()
                .filter(|_| remaining > 0)
                .map(|hint| {
                    format!(
                        " {}",
                        platform::paint("2", clipped(&format!("({hint})"), remaining))
                    )
                })
                .unwrap_or_default();
            format!("{} {label}{hint}", platform::paint("32", "●"))
        } else {
            format!(
                "{} {}",
                platform::paint("2", "○"),
                platform::paint("2", clipped(label, width))
            )
        };
        lines.push(format!("{rail}  {line}"));
    }
    let instructions = "↑/↓ to navigate • Enter: confirm";
    let instructions = if instructions.width() + 3 < usize::from(columns) {
        format!(
            "{} to navigate • {} confirm",
            platform::paint("2", "↑/↓"),
            platform::paint("2", "Enter:")
        )
    } else {
        clipped(instructions, usize::from(columns.saturating_sub(4))).to_owned()
    };
    lines.push(format!("{rail}  {instructions}"));
    lines.push(platform::paint("36", "└"));
    lines
}

fn summary(subject: &str, choice: &str, columns: u16, cancelled: bool) -> Vec<String> {
    let rail = platform::paint("90", "│");
    let choice = clipped(choice, usize::from(columns.saturating_sub(4)));
    let mut lines = vec![
        rail.clone(),
        if cancelled {
            heading("31", "■", subject, columns)
        } else {
            heading("32", "◇", subject, columns)
        },
        format!(
            "{rail}  {}",
            platform::paint(if cancelled { "9;2" } else { "2" }, choice)
        ),
    ];
    if cancelled {
        lines.push(rail);
    }
    lines
}

fn heading(color: &str, symbol: &str, subject: &str, columns: u16) -> String {
    format!(
        "{}  {}",
        platform::paint(color, symbol),
        clipped(
            &format!("Select {subject}"),
            usize::from(columns.saturating_sub(4))
        )
    )
}

fn clipped(text: &str, columns: usize) -> &str {
    let mut width = 0;
    for (index, character) in text.char_indices() {
        width += character.width().unwrap_or_default();
        if width > columns {
            return &text[..index];
        }
    }
    text
}
