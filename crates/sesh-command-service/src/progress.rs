use crate::{platform, select::clipped};
use anyhow::Result;
use crossterm::{
    cursor::{Hide, MoveToColumn, Show},
    event::{self, Event, KeyCode, KeyEventKind, KeyModifiers},
    queue,
    terminal::{self, Clear, ClearType},
};
use std::{
    future::Future,
    io::{self, IsTerminal, Write},
    time::Duration,
};
use tokio::time::{self, Instant, MissedTickBehavior};

pub(super) async fn run<T>(
    quiet: bool,
    message: &str,
    completed: &str,
    operation: impl Future<Output = Result<T>>,
) -> Result<Option<T>> {
    if quiet || !io::stdout().is_terminal() {
        let value = operation.await?;
        if !quiet {
            platform::success(completed);
        }
        return Ok(Some(value));
    }

    #[cfg(unix)]
    let mut interrupt = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt())?;
    #[cfg(unix)]
    let mut terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    let interrupted = async {
        #[cfg(unix)]
        tokio::select! {
            _ = interrupt.recv() => {}
            _ = terminate.recv() => {}
        }
        #[cfg(not(unix))]
        tokio::signal::ctrl_c().await?;
        Ok::<(), io::Error>(())
    };

    let mut spinner = Spinner::start()?;
    let period = Duration::from_millis(80);
    let mut ticks = time::interval_at(Instant::now() + period, period);
    ticks.set_missed_tick_behavior(MissedTickBehavior::Skip);
    tokio::pin!(operation, interrupted);
    loop {
        tokio::select! {
            biased;
            result = &mut interrupted => {
                result?;
                spinner.settle("32", "◇", "Canceled")?;
                return Ok(None);
            }
            _ = ticks.tick() => {
                if spinner.cancel_requested()? {
                    spinner.settle("32", "◇", "Canceled")?;
                    return Ok(None);
                }
                spinner.tick(message)?;
            }
            result = &mut operation => {
                match result {
                    Ok(value) => {
                        spinner.settle("32", "◇", completed)?;
                        return Ok(Some(value));
                    }
                    Err(error) => {
                        spinner.settle("31", "▲", "Something went wrong")?;
                        return Err(error);
                    }
                }
            }
        }
    }
}

struct Spinner {
    output: io::Stdout,
    raw: bool,
    frame: usize,
    settled: bool,
}

impl Spinner {
    fn start() -> io::Result<Self> {
        let raw = io::stdin().is_terminal();
        if raw {
            terminal::enable_raw_mode()?;
        }
        let mut spinner = Self {
            output: io::stdout(),
            raw,
            frame: 0,
            settled: false,
        };
        queue!(spinner.output, Hide)?;
        spinner.line(&platform::paint("90", "│"))?;
        spinner.output.flush()?;
        Ok(spinner)
    }

    fn cancel_requested(&self) -> io::Result<bool> {
        if self.raw
            && event::poll(Duration::ZERO)?
            && let Event::Key(key) = event::read()?
        {
            return Ok(key.kind != KeyEventKind::Release
                && (key.code == KeyCode::Esc
                    || (key.code == KeyCode::Char('c')
                        && key.modifiers.contains(KeyModifiers::CONTROL))));
        }
        Ok(false)
    }

    fn tick(&mut self, message: &str) -> io::Result<()> {
        const FRAMES: [&str; 4] = ["◒", "◐", "◓", "◑"];
        const DOTS: [&str; 4] = ["", ".", "..", "..."];
        self.clear()?;
        let frame = platform::paint("35", FRAMES[self.frame % FRAMES.len()]);
        let dots = DOTS[self.frame / 8 % DOTS.len()];
        let columns = terminal::size().map_or(80, |(columns, _)| usize::from(columns));
        let text = format!("{message}{dots}");
        write!(
            self.output,
            "{frame}  {}",
            clipped(&text, columns.saturating_sub(4))
        )?;
        self.output.flush()?;
        self.frame += 1;
        Ok(())
    }

    fn clear(&mut self) -> io::Result<()> {
        queue!(
            self.output,
            MoveToColumn(0),
            Clear(ClearType::FromCursorDown)
        )
    }

    fn settle(&mut self, color: &str, marker: &str, message: &str) -> io::Result<()> {
        self.clear()?;
        self.line(&format!("{}  {message}", platform::paint(color, marker)))?;
        self.settled = true;
        Ok(())
    }

    fn line(&mut self, line: &str) -> io::Result<()> {
        if self.raw {
            write!(self.output, "{line}\r\n")
        } else {
            writeln!(self.output, "{line}")
        }
    }
}

impl Drop for Spinner {
    fn drop(&mut self) {
        if !self.settled {
            let _ = self.clear();
        }
        let _ = queue!(self.output, Show);
        let _ = self.output.flush();
        if self.raw {
            let _ = terminal::disable_raw_mode();
        }
    }
}
