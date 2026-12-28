//! A grid of styled cells. Every screen is drawn here first, as plain data,
//! so the same picture feeds the terminal, the tests, and the snapshots.
use unicode_width::UnicodeWidthChar;

/// What a cell means. The theme turns a tone into colors; the meaning is also
/// always carried by text or a symbol, never by color alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tone {
    #[default]
    Text,
    Muted,
    /// Mint: titles, checked rows, the active choice.
    Active,
    Warning,
    Error,
    /// Dark text on mint: the active tab and the focused button.
    Inverse,
    /// The row under the cursor.
    Focus,
    Border,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cell {
    pub ch: char,
    pub tone: Tone,
    /// Drawn on the panel color rather than the page background.
    pub panel: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Screen {
    pub width: u16,
    pub height: u16,
    cells: Vec<Cell>,
}

/// Backend output and labels are untrusted: control characters, including
/// terminal escape sequences, are shown as visible marks and never emitted.
pub fn sanitize(text: &str) -> String {
    text.chars().map(|c| if c.is_control() { '\u{FFFD}' } else { c }).collect()
}

/// Truncates to a number of display cells, marking the cut with an ellipsis.
pub fn fit(text: &str, cells: usize) -> String {
    let mut out = String::new();
    let mut used = 0;
    let total: usize = text.chars().map(|c| c.width().unwrap_or(0)).sum();
    for c in text.chars() {
        let w = c.width().unwrap_or(0);
        if total > cells && used + w > cells.saturating_sub(1) {
            out.push('…');
            return out;
        }
        used += w;
        out.push(c);
    }
    out
}

/// Greedy word wrap by display cells.
pub fn wrap(text: &str, cells: usize) -> Vec<String> {
    let mut lines = Vec::new();
    for paragraph in text.split('\n') {
        let mut line = String::new();
        for word in paragraph.split(' ') {
            let width = |s: &str| s.chars().map(|c| c.width().unwrap_or(0)).sum::<usize>();
            if !line.is_empty() && width(&line) + 1 + width(word) > cells {
                lines.push(std::mem::take(&mut line));
            }
            if !line.is_empty() {
                line.push(' ');
            }
            line.push_str(word);
        }
        lines.push(line);
    }
    lines
}

impl Screen {
    pub fn new(width: u16, height: u16) -> Self {
        let blank = Cell { ch: ' ', tone: Tone::Text, panel: false };
        Self { width, height, cells: vec![blank; usize::from(width) * usize::from(height)] }
    }

    pub fn cell(&self, x: u16, y: u16) -> Cell {
        self.cells[usize::from(y) * usize::from(self.width) + usize::from(x)]
    }

    fn set(&mut self, x: u16, y: u16, cell: Cell) {
        if x < self.width && y < self.height {
            self.cells[usize::from(y) * usize::from(self.width) + usize::from(x)] = cell;
        }
    }

    /// Writes text at a position, clipped to the screen, keeping each cell's
    /// panel flag. Returns the x just past the text.
    pub fn put(&mut self, x: u16, y: u16, text: &str, tone: Tone) -> u16 {
        let mut at = x;
        for c in sanitize(text).chars() {
            let w = c.width().unwrap_or(0) as u16;
            if w == 0 || at >= self.width || y >= self.height {
                continue;
            }
            let panel = self.cell(at, y).panel;
            self.set(at, y, Cell { ch: c, tone, panel });
            // A wide character occupies two cells; the second stays blank.
            for extra in 1..w {
                self.set(at + extra, y, Cell { ch: ' ', tone, panel });
            }
            at += w;
        }
        at
    }

    /// Writes text clipped to `cells` display cells.
    pub fn put_fit(&mut self, x: u16, y: u16, text: &str, cells: u16, tone: Tone) {
        self.put(x, y, &fit(&sanitize(text), usize::from(cells)), tone);
    }

    /// Fills a rectangle with blanks of one tone, on the panel color.
    pub fn fill(&mut self, x: u16, y: u16, width: u16, height: u16, tone: Tone) {
        for row in y..y.saturating_add(height).min(self.height) {
            for col in x..x.saturating_add(width).min(self.width) {
                self.set(col, row, Cell { ch: ' ', tone, panel: true });
            }
        }
    }

    /// A titled box on the panel color.
    pub fn frame(&mut self, x: u16, y: u16, width: u16, height: u16, title: &str) {
        if width < 4 || height < 2 {
            return;
        }
        self.fill(x, y, width, height, Tone::Text);
        let bar = "─".repeat(usize::from(width) - 2);
        self.put(x, y, &format!("┌{bar}┐"), Tone::Border);
        self.put(x, y + height - 1, &format!("└{bar}┘"), Tone::Border);
        for row in y + 1..y + height - 1 {
            self.put(x, row, "│", Tone::Border);
            self.put(x + width - 1, row, "│", Tone::Border);
        }
        self.put_fit(x + 2, y, &format!(" {title} "), width - 4, Tone::Active);
    }

    /// Dims everything, for the page behind a dialog.
    pub fn dim(&mut self) {
        for cell in &mut self.cells {
            cell.tone = Tone::Muted;
        }
    }

    /// The screen as plain text, one line per row, trailing blanks removed.
    /// This is what CI diffs.
    pub fn to_plain(&self) -> String {
        let mut out = String::new();
        for y in 0..self.height {
            let mut line = String::new();
            let mut skip = 0;
            for x in 0..self.width {
                if skip > 0 {
                    skip -= 1;
                    continue;
                }
                let c = self.cell(x, y).ch;
                skip = c.width().unwrap_or(1).saturating_sub(1);
                line.push(c);
            }
            out.push_str(line.trim_end());
            out.push('\n');
        }
        out
    }

    pub fn contains(&self, needle: &str) -> bool {
        self.to_plain().contains(needle)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_characters_never_reach_the_grid() {
        let mut screen = Screen::new(40, 2);
        screen.put(0, 0, "label\x1b[31m\x07red", Tone::Text);
        let plain = screen.to_plain();
        assert!(!plain.contains('\x1b') && !plain.contains('\x07'));
        assert!(plain.contains("label\u{FFFD}[31m\u{FFFD}red"));
    }

    #[test]
    fn text_is_fitted_by_display_cells() {
        assert_eq!(fit("nvme0n1p1", 20), "nvme0n1p1");
        assert_eq!(fit("a-very-long-device-name", 10), "a-very-lo…");
        // Wide characters count as two cells.
        assert_eq!(fit("日本語のラベル", 7), "日本語…");
        assert_eq!(wrap("one two three four", 9), ["one two", "three", "four"]);
    }
}
