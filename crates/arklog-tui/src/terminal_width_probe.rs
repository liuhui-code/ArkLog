use std::io::{self, IsTerminal};

use ratatui::{
    backend::Backend,
    crossterm::{
        cursor::{self, MoveTo},
        execute,
        style::{Attribute, Print, SetAttribute},
    },
    DefaultTerminal,
};

/// Measures caret advances on the freshly entered alternate screen before the first frame.
pub(crate) fn probe(
    terminal: &mut DefaultTerminal,
    samples: &[&'static str],
) -> io::Result<Vec<(&'static str, u16)>> {
    if samples.is_empty() || !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Ok(Vec::new());
    }
    let size = terminal.size()?;
    // Leave at least one column after the widest possible sample to avoid line wrap.
    if size.height == 0
        || samples
            .iter()
            .any(|sample| sample.chars().count().saturating_mul(2) >= usize::from(size.width))
    {
        return Ok(Vec::new());
    }

    let result = measure(terminal, samples, size.width);
    // The previous Ratatui buffer is still blank. Clear through the backend because
    // Terminal::clear asks for another cursor report, even if the first timed out.
    let cleared = terminal.backend_mut().clear();
    let widths = result?;
    cleared?;
    Ok(widths)
}

fn measure(
    terminal: &mut DefaultTerminal,
    samples: &[&'static str],
    columns: u16,
) -> io::Result<Vec<(&'static str, u16)>> {
    let mut widths = Vec::with_capacity(samples.len());
    for &sample in samples {
        execute!(
            terminal.backend_mut(),
            MoveTo(0, 0),
            SetAttribute(Attribute::Hidden),
            Print(sample),
            SetAttribute(Attribute::NoHidden)
        )?;
        // Crossterm routes cursor reports separately from queued keyboard input.
        match cursor::position() {
            Ok((width, 0)) if (1..columns).contains(&width) => widths.push((sample, width)),
            // Unix sends the request to stdout. A failed write or flush is an output
            // error. A missing reply is reported as Other without an OS error code.
            #[cfg(unix)]
            Err(error)
                if error.kind() != io::ErrorKind::Other || error.raw_os_error().is_some() =>
            {
                return Err(error);
            }
            // Do not attempt any more reports (or use a partial profile) on fallback.
            _ => return Ok(Vec::new()),
        }
    }
    Ok(widths)
}
