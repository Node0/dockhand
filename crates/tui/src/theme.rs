//! Colors. Truecolor by default, with ANSI-16 and plain alternatives.
use crate::screen::{Cell, Tone};
use ratatui::style::{Color, Modifier, Style};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorMode {
    Truecolor,
    Ansi16,
    /// No color at all. Meaning is carried by text, symbols, bold, and reverse.
    Plain,
}

impl ColorMode {
    /// From the environment: NO_COLOR wins, then COLORTERM.
    pub fn detect() -> Self {
        if std::env::var_os("NO_COLOR").is_some() {
            return ColorMode::Plain;
        }
        match std::env::var("COLORTERM").as_deref() {
            Ok("truecolor" | "24bit") => ColorMode::Truecolor,
            _ => ColorMode::Ansi16,
        }
    }

    pub fn style(self, cell: Cell) -> Style {
        match self {
            ColorMode::Truecolor => {
                let rgb = |hex: u32| Color::Rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8);
                let (navy, panel, mint, focus) = (rgb(0x0c1521), rgb(0x122031), rgb(0x5ae2ca), rgb(0x1c4050));
                let bg = if cell.panel { panel } else { navy };
                let base = Style::default().bg(bg);
                match cell.tone {
                    Tone::Text => base.fg(rgb(0xedf5ff)),
                    Tone::Muted => base.fg(rgb(0x96acc0)),
                    Tone::Active => base.fg(mint).add_modifier(Modifier::BOLD),
                    Tone::Warning => base.fg(rgb(0xffbf78)),
                    Tone::Error => base.fg(rgb(0xff938c)),
                    Tone::Inverse => Style::default().fg(navy).bg(mint).add_modifier(Modifier::BOLD),
                    Tone::Focus => Style::default().fg(rgb(0xedf5ff)).bg(focus),
                    Tone::Border => base.fg(rgb(0x25394e)),
                }
            }
            ColorMode::Ansi16 => match cell.tone {
                Tone::Text => Style::default(),
                Tone::Muted | Tone::Border => Style::default().fg(Color::DarkGray),
                Tone::Active => Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD),
                Tone::Warning => Style::default().fg(Color::Yellow),
                Tone::Error => Style::default().fg(Color::Red),
                Tone::Inverse => Style::default().fg(Color::Black).bg(Color::Cyan),
                Tone::Focus => Style::default().add_modifier(Modifier::REVERSED),
            },
            ColorMode::Plain => match cell.tone {
                Tone::Active | Tone::Error => Style::default().add_modifier(Modifier::BOLD),
                Tone::Inverse | Tone::Focus => Style::default().add_modifier(Modifier::REVERSED),
                _ => Style::default(),
            },
        }
    }
}
