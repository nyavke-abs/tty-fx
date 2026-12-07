use std::env;
use std::io::{self, Write};

use crate::frame::{Frame, rgb_luma};
use crate::palette::Palette;

const ASCII_RAMP: &[char] = &[' ', '.', ':', '-', '=', '+', '*', '#', '%', '@'];
const DENSE_RAMP: &[char] = &[
    ' ', '.', '\'', '`', '^', '"', ',', ':', ';', 'I', 'l', '!', 'i', '>', '<', '~', '+', '_', '-',
    '?', ']', '[', '}', '{', '1', ')', '(', '|', '\\', '/', 't', 'f', 'j', 'r', 'x', 'n', 'u', 'v',
    'c', 'z', 'X', 'Y', 'U', 'J', 'C', 'L', 'Q', '0', 'O', 'Z', 'm', 'w', 'q', 'p', 'd', 'b', 'k',
    'h', 'a', 'o', '*', '#', 'M', 'W', '&', '8', '%', 'B', '@', '$',
];

// Матрица Бейера 4x4 для дизеринга в режиме шрифта Брайля.
const BAYER_4X4: [[f32; 4]; 4] = [
    [0.0 / 16.0, 8.0 / 16.0, 2.0 / 16.0, 10.0 / 16.0],
    [12.0 / 16.0, 4.0 / 16.0, 14.0 / 16.0, 6.0 / 16.0],
    [3.0 / 16.0, 11.0 / 16.0, 1.0 / 16.0, 9.0 / 16.0],
    [15.0 / 16.0, 7.0 / 16.0, 13.0 / 16.0, 5.0 / 16.0],
];

// Битовые смещения точек Брайля в Unicode (U+2800..U+28FF): левая колонка, затем правая.
const BRAILLE_BITS: [[u8; 4]; 2] = [[0x01, 0x02, 0x04, 0x40], [0x08, 0x10, 0x20, 0x80]];

const ANSI16_RGB: [(u8, u8, u8); 16] = [
    (0, 0, 0),
    (170, 0, 0),
    (0, 170, 0),
    (170, 85, 0),
    (0, 0, 170),
    (170, 0, 170),
    (0, 170, 170),
    (170, 170, 170),
    (85, 85, 85),
    (255, 85, 85),
    (85, 255, 85),
    (255, 255, 85),
    (85, 85, 255),
    (255, 85, 255),
    (85, 255, 255),
    (255, 255, 255),
];

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ColorMode {
    Auto,
    Truecolor,
    Ansi256,
    Ansi16,
    Mono,
}

impl ColorMode {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.to_ascii_lowercase().as_str() {
            "auto" => Ok(Self::Auto),
            "truecolor" | "24bit" | "rgb" => Ok(Self::Truecolor),
            "256" | "ansi256" => Ok(Self::Ansi256),
            "16" | "ansi16" => Ok(Self::Ansi16),
            "mono" | "none" | "off" => Ok(Self::Mono),
            _ => Err(format!(
                "неизвестный color_mode '{s}', доступны: auto, truecolor, 256, 16, mono"
            )),
        }
    }

    pub fn resolve(self, color_enabled: bool) -> Self {
        if !color_enabled {
            return Self::Mono;
        }
        match self {
            Self::Auto => detect_color_mode(),
            other => other,
        }
    }
}

pub fn detect_color_mode() -> ColorMode {
    let colorterm = env::var("COLORTERM").unwrap_or_default().to_ascii_lowercase();
    if colorterm.contains("truecolor") || colorterm.contains("24bit") {
        return ColorMode::Truecolor;
    }
    let term = env::var("TERM").unwrap_or_default().to_ascii_lowercase();
    if term == "dumb" || term.is_empty() {
        return ColorMode::Mono;
    }
    if term.contains("kitty")
        || term.contains("alacritty")
        || term.contains("wezterm")
        || term.contains("ghostty")
        || term.contains("foot")
    {
        return ColorMode::Truecolor;
    }
    if term.contains("256color") {
        return ColorMode::Ansi256;
    }
    ColorMode::Ansi16
}

#[derive(Clone, PartialEq, Eq)]
pub enum Charset {
    Ascii,
    Dense,
    Blocks,
    Braille,
    Custom(Vec<char>),
}

impl Charset {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.to_ascii_lowercase().as_str() {
            "ascii" => Ok(Self::Ascii),
            "dense" => Ok(Self::Dense),
            "blocks" => Ok(Self::Blocks),
            "braille" => Ok(Self::Braille),
            _ => Err(format!(
                "неизвестный charset '{s}', доступны: ascii, dense, blocks, braille"
            )),
        }
    }

    pub fn next(&self) -> Self {
        match self {
            Self::Ascii => Self::Dense,
            Self::Dense => Self::Blocks,
            Self::Blocks => Self::Braille,
            Self::Braille => Self::Ascii,
            Self::Custom(_) => Self::Ascii,
        }
    }

    pub fn pixel_size(&self, cols: usize, rows: usize) -> (usize, usize) {
        match self {
            Self::Ascii | Self::Dense | Self::Custom(_) => (cols, rows),
            Self::Blocks => (cols, rows * 2),
            Self::Braille => (cols * 2, rows * 4),
        }
    }

    // Обычная ячейка терминала примерно вдвое выше своей ширины.
    pub fn cell_aspect(&self) -> f32 {
        match self {
            Self::Ascii | Self::Dense | Self::Custom(_) => 0.5,
            Self::Blocks | Self::Braille => 1.0,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Cell {
    ch: char,
    fg: Option<(u8, u8, u8)>,
    bg: Option<(u8, u8, u8)>,
}

pub struct Renderer {
    cols: usize,
    rows: usize,
    prev: Vec<Cell>,
    next: Vec<Cell>,
    out_buf: String,
}

impl Renderer {
    pub fn new(cols: usize, rows: usize) -> Self {
        let len = cols * rows;
        Self {
            cols,
            rows,
            prev: Vec::new(),
            next: vec![
                Cell {
                    ch: ' ',
                    fg: None,
                    bg: None
                };
                len
            ],
            out_buf: String::with_capacity(len * 16),
        }
    }

    pub fn resize(&mut self, cols: usize, rows: usize) {
        self.cols = cols;
        self.rows = rows;
        self.prev.clear();
        self.next.resize(
            cols * rows,
            Cell {
                ch: ' ',
                fg: None,
                bg: None,
            },
        );
    }

    pub fn invalidate(&mut self) {
        self.prev.clear();
    }

    pub fn draw<W: Write>(
        &mut self,
        writer: &mut W,
        frame: &Frame,
        charset: &Charset,
        color_mode: ColorMode,
        palette: Option<&Palette>,
        invert: bool,
    ) -> io::Result<()> {
        if self.cols == 0 || self.rows == 0 {
            return Ok(());
        }

        match charset {
            Charset::Ascii => self.fill_ramp(frame, ASCII_RAMP, color_mode, palette, invert),
            Charset::Dense => self.fill_ramp(frame, DENSE_RAMP, color_mode, palette, invert),
            Charset::Custom(chars) => {
                let ramp = if chars.is_empty() { ASCII_RAMP } else { chars.as_slice() };
                self.fill_ramp(frame, ramp, color_mode, palette, invert);
            }
            Charset::Blocks => self.fill_blocks(frame, color_mode, palette, invert),
            Charset::Braille => self.fill_braille(frame, color_mode, palette, invert),
        }

        self.flush(writer, color_mode)
    }

    fn fill_ramp(
        &mut self,
        frame: &Frame,
        ramp: &[char],
        color_mode: ColorMode,
        palette: Option<&Palette>,
        invert: bool,
    ) {
        let max_idx = ramp.len() - 1;
        for y in 0..self.rows {
            for x in 0..self.cols {
                let (r, g, b) = if x < frame.width && y < frame.height {
                    frame.get(x, y)
                } else {
                    (0, 0, 0)
                };
                let mut luma = rgb_luma(r, g, b);
                if invert {
                    luma = 1.0 - luma;
                }
                let idx = (luma * max_idx as f32).round() as usize;
                let ch = ramp[idx.min(max_idx)];
                let fg = pick_color(r, g, b, luma, color_mode, palette);
                self.next[y * self.cols + x] = Cell { ch, fg, bg: None };
            }
        }
    }

    fn fill_blocks(
        &mut self,
        frame: &Frame,
        color_mode: ColorMode,
        palette: Option<&Palette>,
        invert: bool,
    ) {
        for y in 0..self.rows {
            let py0 = y * 2;
            let py1 = py0 + 1;
            for x in 0..self.cols {
                let (r0, g0, b0) = if x < frame.width && py0 < frame.height {
                    frame.get(x, py0)
                } else {
                    (0, 0, 0)
                };
                let (r1, g1, b1) = if x < frame.width && py1 < frame.height {
                    frame.get(x, py1)
                } else {
                    (0, 0, 0)
                };
                let mut l0 = rgb_luma(r0, g0, b0);
                let mut l1 = rgb_luma(r1, g1, b1);
                if invert {
                    l0 = 1.0 - l0;
                    l1 = 1.0 - l1;
                }

                if color_mode == ColorMode::Mono {
                    let ch = match (l0 > 0.45, l1 > 0.45) {
                        (true, true) => '█',
                        (true, false) => '▀',
                        (false, true) => '▄',
                        (false, false) => ' ',
                    };
                    self.next[y * self.cols + x] = Cell {
                        ch,
                        fg: None,
                        bg: None,
                    };
                } else {
                    let fg = pick_color(r0, g0, b0, l0, color_mode, palette);
                    let bg = pick_color(r1, g1, b1, l1, color_mode, palette);
                    self.next[y * self.cols + x] = Cell { ch: '▀', fg, bg };
                }
            }
        }
    }

    fn fill_braille(
        &mut self,
        frame: &Frame,
        color_mode: ColorMode,
        palette: Option<&Palette>,
        invert: bool,
    ) {
        for y in 0..self.rows {
            for x in 0..self.cols {
                let mut bits = 0u8;
                let (mut r_sum, mut g_sum, mut b_sum, mut l_sum) = (0u32, 0u32, 0u32, 0.0f32);
                let mut lit = 0u32;

                for dx in 0..2 {
                    for dy in 0..4 {
                        let px = x * 2 + dx;
                        let py = y * 4 + dy;
                        let (r, g, b) = if px < frame.width && py < frame.height {
                            frame.get(px, py)
                        } else {
                            (0, 0, 0)
                        };
                        let mut luma = rgb_luma(r, g, b);
                        if invert {
                            luma = 1.0 - luma;
                        }
                        let threshold = BAYER_4X4[py & 3][px & 3];
                        if luma > threshold + 0.04 {
                            bits |= BRAILLE_BITS[dx][dy];
                            r_sum += r as u32;
                            g_sum += g as u32;
                            b_sum += b as u32;
                            l_sum += luma;
                            lit += 1;
                        }
                    }
                }

                let ch = char::from_u32(0x2800 + bits as u32).unwrap_or(' ');
                let fg = if lit > 0 {
                    pick_color(
                        (r_sum / lit) as u8,
                        (g_sum / lit) as u8,
                        (b_sum / lit) as u8,
                        l_sum / lit as f32,
                        color_mode,
                        palette,
                    )
                } else {
                    None
                };
                self.next[y * self.cols + x] = Cell { ch, fg, bg: None };
            }
        }
    }

    fn flush<W: Write>(&mut self, writer: &mut W, color_mode: ColorMode) -> io::Result<()> {
        use std::fmt::Write as _;

        self.out_buf.clear();
        // Синхронизированный вывод DEC 2026 убирает разрывы кадра в современных терминалах и безопасно игнорируется старыми.
        self.out_buf.push_str("\x1b[?2026h");

        let full_redraw = self.prev.len() != self.next.len();
        if full_redraw {
            self.out_buf.push_str("\x1b[0m\x1b[2J\x1b[H");
        }

        let mut cur_x = usize::MAX;
        let mut cur_y = usize::MAX;
        let mut cur_fg: Option<(u8, u8, u8)> = None;
        let mut cur_bg: Option<(u8, u8, u8)> = None;

        for y in 0..self.rows {
            for x in 0..self.cols {
                let idx = y * self.cols + x;
                let cell = self.next[idx];
                if !full_redraw && self.prev[idx] == cell {
                    continue;
                }

                if cur_y != y || cur_x != x {
                    let _ = write!(self.out_buf, "\x1b[{};{}H", y + 1, x + 1);
                }

                if cell.fg != cur_fg {
                    write_fg(&mut self.out_buf, cell.fg, color_mode);
                    cur_fg = cell.fg;
                }
                if cell.bg != cur_bg {
                    write_bg(&mut self.out_buf, cell.bg, color_mode);
                    cur_bg = cell.bg;
                }

                self.out_buf.push(cell.ch);
                cur_x = x + 1;
                cur_y = y;
            }
        }

        if cur_fg.is_some() || cur_bg.is_some() {
            self.out_buf.push_str("\x1b[0m");
        }
        self.out_buf.push_str("\x1b[?2026l");

        writer.write_all(self.out_buf.as_bytes())?;
        writer.flush()?;

        if full_redraw {
            self.prev = self.next.clone();
        } else {
            self.prev.copy_from_slice(&self.next);
        }
        Ok(())
    }
}

fn pick_color(
    r: u8,
    g: u8,
    b: u8,
    luma: f32,
    color_mode: ColorMode,
    palette: Option<&Palette>,
) -> Option<(u8, u8, u8)> {
    if color_mode == ColorMode::Mono {
        return None;
    }
    if let Some(pal) = palette {
        Some(pal.sample(luma))
    } else {
        Some((r, g, b))
    }
}

pub fn write_fg(buf: &mut String, color: Option<(u8, u8, u8)>, mode: ColorMode) {
    use std::fmt::Write as _;
    match (color, mode) {
        (None, _) | (_, ColorMode::Mono) => buf.push_str("\x1b[39m"),
        (Some((r, g, b)), ColorMode::Truecolor | ColorMode::Auto) => {
            let _ = write!(buf, "\x1b[38;2;{r};{g};{b}m");
        }
        (Some((r, g, b)), ColorMode::Ansi256) => {
            let idx = rgb_to_ansi256(r, g, b);
            let _ = write!(buf, "\x1b[38;5;{idx}m");
        }
        (Some((r, g, b)), ColorMode::Ansi16) => {
            let idx = rgb_to_ansi16(r, g, b);
            let code = if idx < 8 { 30 + idx } else { 90 + (idx - 8) };
            let _ = write!(buf, "\x1b[{code}m");
        }
    }
}

fn write_bg(buf: &mut String, color: Option<(u8, u8, u8)>, mode: ColorMode) {
    use std::fmt::Write as _;
    match (color, mode) {
        (None, _) | (_, ColorMode::Mono) => buf.push_str("\x1b[49m"),
        (Some((r, g, b)), ColorMode::Truecolor | ColorMode::Auto) => {
            let _ = write!(buf, "\x1b[48;2;{r};{g};{b}m");
        }
        (Some((r, g, b)), ColorMode::Ansi256) => {
            let idx = rgb_to_ansi256(r, g, b);
            let _ = write!(buf, "\x1b[48;5;{idx}m");
        }
        (Some((r, g, b)), ColorMode::Ansi16) => {
            let idx = rgb_to_ansi16(r, g, b);
            let code = if idx < 8 { 40 + idx } else { 100 + (idx - 8) };
            let _ = write!(buf, "\x1b[{code}m");
        }
    }
}

pub fn rgb_to_ansi256(r: u8, g: u8, b: u8) -> u8 {
    let ri = ((r as u16 * 5 + 127) / 255) as u8;
    let gi = ((g as u16 * 5 + 127) / 255) as u8;
    let bi = ((b as u16 * 5 + 127) / 255) as u8;
    let cube_idx = 16 + 36 * ri + 6 * gi + bi;
    let cr = if ri == 0 { 0 } else { 55 + ri * 40 };
    let cg = if gi == 0 { 0 } else { 55 + gi * 40 };
    let cb = if bi == 0 { 0 } else { 55 + bi * 40 };
    let cube_dist = color_dist(r, g, b, cr, cg, cb);

    let gray = ((r as u16 + g as u16 + b as u16) / 3) as u8;
    let gray_idx = if gray < 8 {
        0
    } else if gray > 238 {
        23
    } else {
        (gray - 8) / 10
    };
    let gv = 8 + gray_idx * 10;
    let gray_dist = color_dist(r, g, b, gv, gv, gv);

    if gray_dist < cube_dist {
        232 + gray_idx
    } else {
        cube_idx
    }
}

pub fn rgb_to_ansi16(r: u8, g: u8, b: u8) -> u8 {
    let mut best = 0u8;
    let mut best_dist = u32::MAX;
    for (i, &(ar, ag, ab)) in ANSI16_RGB.iter().enumerate() {
        let d = color_dist(r, g, b, ar, ag, ab);
        if d < best_dist {
            best_dist = d;
            best = i as u8;
        }
    }
    best
}

fn color_dist(r0: u8, g0: u8, b0: u8, r1: u8, g1: u8, b1: u8) -> u32 {
    let dr = r0 as i32 - r1 as i32;
    let dg = g0 as i32 - g1 as i32;
    let db = b0 as i32 - b1 as i32;
    (dr * dr + dg * dg + db * db) as u32
}
