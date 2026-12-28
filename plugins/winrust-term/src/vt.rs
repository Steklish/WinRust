//! Minimal, fast VT100 / ANSI / xterm-256 / truecolor terminal grid and parser.

use std::collections::VecDeque;

pub const DEFAULT_FG: u32 = u32::MAX;
pub const DEFAULT_BG: u32 = u32::MAX;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Attr {
    /// RGB packed as Win32 COLORREF (`0x00BBGGRR`), or `DEFAULT_FG`.
    pub fg: u32,
    /// RGB packed as Win32 COLORREF (`0x00BBGGRR`), or `DEFAULT_BG`.
    pub bg: u32,
    pub bold: bool,
    pub dim: bool,
    pub italic: bool,
    pub underline: bool,
    pub inverse: bool,
}

impl Default for Attr {
    fn default() -> Self {
        Self {
            fg: DEFAULT_FG,
            bg: DEFAULT_BG,
            bold: false,
            dim: false,
            italic: false,
            underline: false,
            inverse: false,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Cell {
    pub ch: char,
    pub attr: Attr,
}

impl Default for Cell {
    fn default() -> Self {
        Self { ch: ' ', attr: Attr::default() }
    }
}

#[inline]
const fn rgb(r: u8, g: u8, b: u8) -> u32 {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

/// Maps ANSI 16-color index (`0..16`) to a pleasant palette adapted for dark/light themes.
pub fn ansi_color(idx: u8, accent: u32, light: bool) -> u32 {
    if light {
        match idx {
            0 => rgb(36, 41, 46),
            1 => rgb(186, 45, 45),
            2 => rgb(34, 128, 62),
            3 => rgb(154, 103, 0),
            4 => rgb(28, 92, 184),
            5 => rgb(130, 62, 178),
            6 => rgb(27, 124, 131),
            7 => rgb(110, 119, 129),
            8 => rgb(87, 96, 106),
            9 => rgb(214, 58, 58),
            10 => rgb(46, 160, 67),
            11 => rgb(191, 135, 0),
            12 => accent,
            13 => rgb(163, 93, 212),
            14 => rgb(36, 148, 158),
            _ => rgb(15, 18, 22),
        }
    } else {
        match idx {
            0 => rgb(24, 24, 26),
            1 => rgb(224, 108, 108),
            2 => rgb(152, 195, 121),
            3 => rgb(229, 192, 123),
            4 => rgb(120, 168, 224),
            5 => rgb(198, 138, 214),
            6 => rgb(104, 184, 192),
            7 => rgb(206, 208, 204),
            8 => rgb(108, 110, 108),
            9 => rgb(240, 128, 128),
            10 => rgb(172, 218, 140),
            11 => rgb(242, 210, 142),
            12 => accent,
            13 => rgb(216, 156, 232),
            14 => rgb(126, 208, 216),
            _ => rgb(242, 244, 240),
        }
    }
}

pub fn xterm_256(idx: u8, accent: u32, light: bool) -> u32 {
    if idx < 16 {
        return ansi_color(idx, accent, light);
    }
    if idx < 232 {
        let i = idx - 16;
        let r = i / 36;
        let g = (i % 36) / 6;
        let b = i % 6;
        let lvl = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
        return rgb(lvl(r), lvl(g), lvl(b));
    }
    let v = 8 + (idx - 232) * 10;
    rgb(v, v, v)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Ground,
    Esc,
    Csi,
    Osc,
    OscEsc,
}

pub struct Screen {
    pub cols: usize,
    pub rows: usize,
    pub grid: Vec<Vec<Cell>>,
    pub scrollback: VecDeque<Vec<Cell>>,
    max_scrollback: usize,
    pub cx: usize,
    pub cy: usize,
    pub cur: Attr,
    pub cursor_visible: bool,
    pub title: String,
    pub bell: bool,
    scroll_top: usize,
    scroll_bot: usize,
    saved_cursor: (usize, usize, Attr),
    alt_saved: Option<(Vec<Vec<Cell>>, usize, usize, Attr)>,
    state: State,
    csi_buf: String,
    osc_buf: String,
}

impl Screen {
    pub fn new(cols: usize, rows: usize) -> Self {
        let cols = cols.max(2);
        let rows = rows.max(2);
        Self {
            cols,
            rows,
            grid: vec![vec![Cell::default(); cols]; rows],
            scrollback: VecDeque::new(),
            max_scrollback: 2000,
            cx: 0,
            cy: 0,
            cur: Attr::default(),
            cursor_visible: true,
            title: String::from("WinRust Term"),
            bell: false,
            scroll_top: 0,
            scroll_bot: rows - 1,
            saved_cursor: (0, 0, Attr::default()),
            alt_saved: None,
            state: State::Ground,
            csi_buf: String::new(),
            osc_buf: String::new(),
        }
    }

    pub fn resize(&mut self, new_cols: usize, new_rows: usize) {
        let new_cols = new_cols.max(2);
        let new_rows = new_rows.max(2);
        if new_cols == self.cols && new_rows == self.rows {
            return;
        }
        // Adjust column width of existing rows.
        for row in &mut self.grid {
            row.resize(new_cols, Cell::default());
        }
        if new_rows > self.rows {
            // Pull back lines from scrollback when growing taller.
            let pull = (new_rows - self.rows).min(self.scrollback.len());
            for _ in 0..pull {
                if let Some(mut line) = self.scrollback.pop_back() {
                    line.resize(new_cols, Cell::default());
                    self.grid.insert(0, line);
                    self.cy += 1;
                }
            }
            while self.grid.len() < new_rows {
                self.grid.push(vec![Cell::default(); new_cols]);
            }
        } else {
            // Push overflowing top rows into scrollback when shrinking vertically.
            while self.grid.len() > new_rows {
                if self.cy < self.grid.len() - 1 {
                    self.grid.pop();
                } else {
                    let top = self.grid.remove(0);
                    if self.alt_saved.is_none() {
                        self.push_scrollback(top);
                    }
                    self.cy = self.cy.saturating_sub(1);
                }
            }
        }
        self.cols = new_cols;
        self.rows = new_rows;
        self.cx = self.cx.min(new_cols - 1);
        self.cy = self.cy.min(new_rows - 1);
        self.scroll_top = 0;
        self.scroll_bot = new_rows - 1;
    }

    /// Reads visible line `idx` where `scroll_offset == 0` shows the live bottom screen.
    pub fn visible_row(&self, view_row: usize, scroll_offset: usize) -> &[Cell] {
        let sb_len = self.scrollback.len();
        let off = scroll_offset.min(sb_len);
        let abs = (sb_len - off) + view_row;
        if abs < sb_len {
            &self.scrollback[abs]
        } else {
            &self.grid[(abs - sb_len).min(self.rows - 1)]
        }
    }

    /// Returns the plain text of the live row `cy` (trimmed right).
    pub fn row_text(&self, row: usize) -> String {
        let Some(r) = self.grid.get(row) else { return String::new() };
        let mut s: String = r.iter().map(|c| c.ch).collect();
        let trimmed = s.trim_end().len();
        s.truncate(trimmed);
        s
    }

    /// Extracts text between two `(abs_row, col)` endpoints inclusive.
    pub fn extract_text(&self, a: (usize, usize), b: (usize, usize)) -> String {
        let (start, end) = if a <= b { (a, b) } else { (b, a) };
        let sb_len = self.scrollback.len();
        let total = sb_len + self.rows;
        let mut out = String::new();
        for abs_r in start.0..=end.0.min(total.saturating_sub(1)) {
            let line = if abs_r < sb_len { &self.scrollback[abs_r] } else { &self.grid[abs_r - sb_len] };
            let c0 = if abs_r == start.0 { start.1 } else { 0 };
            let c1 = if abs_r == end.0 { end.1.min(line.len().saturating_sub(1)) } else { line.len().saturating_sub(1) };
            if c0 <= c1 && c0 < line.len() {
                let mut seg: String = line[c0..=c1].iter().map(|c| c.ch).collect();
                if abs_r != end.0 {
                    let tr = seg.trim_end().len();
                    seg.truncate(tr);
                }
                out.push_str(&seg);
            }
            if abs_r != end.0 {
                out.push_str("\r\n");
            }
        }
        out
    }

    pub fn feed(&mut self, bytes: &[u8], accent: u32, light: bool) {
        let text = String::from_utf8_lossy(bytes);
        for ch in text.chars() {
            self.put_char(ch, accent, light);
        }
    }

    fn put_char(&mut self, ch: char, accent: u32, light: bool) {
        match self.state {
            State::Ground => match ch {
                '\x1b' => self.state = State::Esc,
                '\r' => self.cx = 0,
                '\n' | '\x0b' | '\x0c' => self.newline(),
                '\x08' => self.cx = self.cx.saturating_sub(1),
                '\t' => {
                    let next = ((self.cx / 8) + 1) * 8;
                    self.cx = next.min(self.cols - 1);
                }
                '\x07' => self.bell = true,
                c if c.is_control() => {}
                c => {
                    if self.cx >= self.cols {
                        self.cx = 0;
                        self.newline();
                    }
                    self.grid[self.cy][self.cx] = Cell { ch: c, attr: self.cur };
                    self.cx += 1;
                }
            },
            State::Esc => match ch {
                '[' => {
                    self.csi_buf.clear();
                    self.state = State::Csi;
                }
                ']' => {
                    self.osc_buf.clear();
                    self.state = State::Osc;
                }
                '7' => {
                    self.saved_cursor = (self.cx, self.cy, self.cur);
                    self.state = State::Ground;
                }
                '8' => {
                    (self.cx, self.cy, self.cur) = self.saved_cursor;
                    self.cx = self.cx.min(self.cols - 1);
                    self.cy = self.cy.min(self.rows - 1);
                    self.state = State::Ground;
                }
                'D' => {
                    self.newline();
                    self.state = State::Ground;
                }
                'M' => {
                    if self.cy == self.scroll_top {
                        self.scroll_down(1);
                    } else {
                        self.cy = self.cy.saturating_sub(1);
                    }
                    self.state = State::Ground;
                }
                'c' => {
                    let (c, r) = (self.cols, self.rows);
                    *self = Screen::new(c, r);
                }
                '(' | ')' | '*' | '+' => self.state = State::Ground,
                _ => self.state = State::Ground,
            },
            State::Csi => {
                if ('@'..='~').contains(&ch) {
                    let buf = std::mem::take(&mut self.csi_buf);
                    self.state = State::Ground;
                    self.exec_csi(&buf, ch, accent, light);
                } else {
                    self.csi_buf.push(ch);
                    if self.csi_buf.len() > 256 {
                        self.csi_buf.clear();
                        self.state = State::Ground;
                    }
                }
            }
            State::Osc => match ch {
                '\x07' => {
                    self.exec_osc();
                    self.state = State::Ground;
                }
                '\x1b' => self.state = State::OscEsc,
                c => {
                    if self.osc_buf.len() < 512 {
                        self.osc_buf.push(c);
                    }
                }
            },
            State::OscEsc => {
                if ch == '\\' {
                    self.exec_osc();
                }
                self.state = State::Ground;
            }
        }
    }

    fn exec_osc(&mut self) {
        if let Some((code, rest)) = self.osc_buf.split_once(';') {
            if matches!(code, "0" | "2") && !rest.trim().is_empty() {
                self.title = rest.trim().to_string();
            }
        }
        self.osc_buf.clear();
    }

    fn exec_csi(&mut self, buf: &str, final_ch: char, accent: u32, light: bool) {
        let priv_mode = buf.starts_with('?');
        let cleaned = buf.trim_start_matches(['?', '>', '!']);
        let params: Vec<u16> = if cleaned.is_empty() {
            Vec::new()
        } else {
            cleaned.split(';').map(|s| s.parse::<u16>().unwrap_or(0)).collect()
        };
        let p = |i: usize, def: u16| -> u16 {
            match params.get(i).copied() {
                Some(0) | None => def,
                Some(v) => v,
            }
        };
        match final_ch {
            'A' => self.cy = self.cy.saturating_sub(p(0, 1) as usize),
            'B' | 'e' => self.cy = (self.cy + p(0, 1) as usize).min(self.rows - 1),
            'C' | 'a' => self.cx = (self.cx + p(0, 1) as usize).min(self.cols - 1),
            'D' => self.cx = self.cx.saturating_sub(p(0, 1) as usize),
            'E' => {
                self.cy = (self.cy + p(0, 1) as usize).min(self.rows - 1);
                self.cx = 0;
            }
            'F' => {
                self.cy = self.cy.saturating_sub(p(0, 1) as usize);
                self.cx = 0;
            }
            'G' | '`' => self.cx = (p(0, 1) as usize).saturating_sub(1).min(self.cols - 1),
            'd' => self.cy = (p(0, 1) as usize).saturating_sub(1).min(self.rows - 1),
            'H' | 'f' => {
                self.cy = (p(0, 1) as usize).saturating_sub(1).min(self.rows - 1);
                self.cx = (p(1, 1) as usize).saturating_sub(1).min(self.cols - 1);
            }
            'J' => {
                let mode = params.first().copied().unwrap_or(0);
                let blank = Cell { ch: ' ', attr: self.cur };
                match mode {
                    0 => {
                        for c in self.cx.min(self.cols)..self.cols {
                            self.grid[self.cy][c] = blank;
                        }
                        for r in (self.cy + 1)..self.rows {
                            self.grid[r].fill(blank);
                        }
                    }
                    1 => {
                        for r in 0..self.cy {
                            self.grid[r].fill(blank);
                        }
                        for c in 0..=self.cx.min(self.cols - 1) {
                            self.grid[self.cy][c] = blank;
                        }
                    }
                    2 | 3 => {
                        if mode == 3 {
                            self.scrollback.clear();
                        }
                        for row in &mut self.grid {
                            row.fill(blank);
                        }
                    }
                    _ => {}
                }
            }
            'K' => {
                let mode = params.first().copied().unwrap_or(0);
                let blank = Cell { ch: ' ', attr: self.cur };
                match mode {
                    0 => {
                        for c in self.cx.min(self.cols)..self.cols {
                            self.grid[self.cy][c] = blank;
                        }
                    }
                    1 => {
                        for c in 0..=self.cx.min(self.cols - 1) {
                            self.grid[self.cy][c] = blank;
                        }
                    }
                    2 => self.grid[self.cy].fill(blank),
                    _ => {}
                }
            }
            'L' => {
                let n = (p(0, 1) as usize).min(self.scroll_bot + 1 - self.cy);
                for _ in 0..n {
                    self.grid.remove(self.scroll_bot);
                    self.grid.insert(self.cy, vec![Cell { ch: ' ', attr: self.cur }; self.cols]);
                }
            }
            'M' => {
                let n = (p(0, 1) as usize).min(self.scroll_bot + 1 - self.cy);
                for _ in 0..n {
                    self.grid.remove(self.cy);
                    self.grid.insert(self.scroll_bot, vec![Cell { ch: ' ', attr: self.cur }; self.cols]);
                }
            }
            'P' => {
                let n = (p(0, 1) as usize).min(self.cols - self.cx.min(self.cols - 1));
                let row = &mut self.grid[self.cy];
                for _ in 0..n {
                    if self.cx < row.len() {
                        row.remove(self.cx);
                        row.push(Cell { ch: ' ', attr: self.cur });
                    }
                }
            }
            '@' => {
                let n = (p(0, 1) as usize).min(self.cols - self.cx.min(self.cols - 1));
                let row = &mut self.grid[self.cy];
                for _ in 0..n {
                    if self.cx < row.len() {
                        row.pop();
                        row.insert(self.cx, Cell { ch: ' ', attr: self.cur });
                    }
                }
            }
            'X' => {
                let n = p(0, 1) as usize;
                let end = (self.cx + n).min(self.cols);
                let blank = Cell { ch: ' ', attr: self.cur };
                for c in self.cx.min(self.cols)..end {
                    self.grid[self.cy][c] = blank;
                }
            }
            'S' => self.scroll_up(p(0, 1) as usize),
            'T' => self.scroll_down(p(0, 1) as usize),
            'r' => {
                let top = (p(0, 1) as usize).saturating_sub(1).min(self.rows - 1);
                let bot = (p(1, self.rows as u16) as usize).saturating_sub(1).min(self.rows - 1);
                if top < bot {
                    self.scroll_top = top;
                    self.scroll_bot = bot;
                }
                self.cx = 0;
                self.cy = 0;
            }
            's' => self.saved_cursor = (self.cx, self.cy, self.cur),
            'u' => {
                (self.cx, self.cy, self.cur) = self.saved_cursor;
                self.cx = self.cx.min(self.cols - 1);
                self.cy = self.cy.min(self.rows - 1);
            }
            'm' => self.exec_sgr(&params, accent, light),
            'h' if priv_mode => {
                for &m in &params {
                    match m {
                        25 => self.cursor_visible = true,
                        1049 | 1047 | 47 => {
                            if self.alt_saved.is_none() {
                                let saved = std::mem::replace(&mut self.grid, vec![vec![Cell::default(); self.cols]; self.rows]);
                                self.alt_saved = Some((saved, self.cx, self.cy, self.cur));
                                self.cx = 0;
                                self.cy = 0;
                            }
                        }
                        _ => {}
                    }
                }
            }
            'l' if priv_mode => {
                for &m in &params {
                    match m {
                        25 => self.cursor_visible = false,
                        1049 | 1047 | 47 => {
                            if let Some((saved, cx, cy, cur)) = self.alt_saved.take() {
                                self.grid = saved;
                                self.cx = cx.min(self.cols - 1);
                                self.cy = cy.min(self.rows - 1);
                                self.cur = cur;
                            }
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }

    fn exec_sgr(&mut self, params: &[u16], accent: u32, light: bool) {
        if params.is_empty() {
            self.cur = Attr::default();
            return;
        }
        let mut i = 0;
        while i < params.len() {
            match params[i] {
                0 => self.cur = Attr::default(),
                1 => self.cur.bold = true,
                2 => self.cur.dim = true,
                3 => self.cur.italic = true,
                4 => self.cur.underline = true,
                7 => self.cur.inverse = true,
                22 => {
                    self.cur.bold = false;
                    self.cur.dim = false;
                }
                23 => self.cur.italic = false,
                24 => self.cur.underline = false,
                27 => self.cur.inverse = false,
                30..=37 => self.cur.fg = ansi_color((params[i] - 30) as u8, accent, light),
                39 => self.cur.fg = DEFAULT_FG,
                40..=47 => self.cur.bg = ansi_color((params[i] - 40) as u8, accent, light),
                49 => self.cur.bg = DEFAULT_BG,
                90..=97 => self.cur.fg = ansi_color((params[i] - 90 + 8) as u8, accent, light),
                100..=107 => self.cur.bg = ansi_color((params[i] - 100 + 8) as u8, accent, light),
                38 | 48 => {
                    let is_fg = params[i] == 38;
                    if let Some(&mode) = params.get(i + 1) {
                        if mode == 5 && let Some(&idx) = params.get(i + 2) {
                            let c = xterm_256(idx as u8, accent, light);
                            if is_fg { self.cur.fg = c } else { self.cur.bg = c }
                            i += 2;
                        } else if mode == 2 && let (Some(&r), Some(&g), Some(&b)) = (params.get(i + 2), params.get(i + 3), params.get(i + 4)) {
                            let c = rgb(r as u8, g as u8, b as u8);
                            if is_fg { self.cur.fg = c } else { self.cur.bg = c }
                            i += 4;
                        }
                    }
                }
                _ => {}
            }
            i += 1;
        }
    }

    fn newline(&mut self) {
        if self.cy >= self.scroll_bot {
            self.scroll_up(1);
        } else {
            self.cy = (self.cy + 1).min(self.rows - 1);
        }
    }

    fn scroll_up(&mut self, n: usize) {
        for _ in 0..n {
            let line = self.grid.remove(self.scroll_top);
            if self.scroll_top == 0 && self.alt_saved.is_none() {
                self.push_scrollback(line);
            }
            self.grid.insert(self.scroll_bot, vec![Cell::default(); self.cols]);
        }
    }

    fn scroll_down(&mut self, n: usize) {
        for _ in 0..n {
            self.grid.remove(self.scroll_bot);
            self.grid.insert(self.scroll_top, vec![Cell::default(); self.cols]);
        }
    }

    fn push_scrollback(&mut self, line: Vec<Cell>) {
        self.scrollback.push_back(line);
        while self.scrollback.len() > self.max_scrollback {
            self.scrollback.pop_front();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_text_sgr_and_scrollback() {
        let mut s = Screen::new(20, 3);
        s.feed(b"\x1b[1;32mhello\x1b[0m\r\nline2\r\nline3\r\nline4", rgb(150, 119, 101), false);
        assert_eq!(s.scrollback.len(), 1);
        assert_eq!(s.scrollback[0][0].ch, 'h');
        assert!(s.scrollback[0][0].attr.bold);
        assert_eq!(s.row_text(0), "line2");
        assert_eq!(s.row_text(2), "line4");
    }

    #[test]
    fn handles_truecolor_and_erase() {
        let mut s = Screen::new(20, 2);
        s.feed(b"\x1b[38;2;10;20;30mabcdef\x1b[3D\x1b[K", 0, false);
        assert_eq!(s.row_text(0), "abc");
        assert_eq!(s.grid[0][0].attr.fg, rgb(10, 20, 30));
    }
}
