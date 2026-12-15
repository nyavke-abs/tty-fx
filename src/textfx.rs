use std::f32::consts::TAU;
use std::fmt::Write as _;
use std::fs;
use std::io::{self, IsTerminal, Read, Write};
use std::path::Path;
use std::time::{Duration, Instant};

use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use crossterm::terminal;
use rand::Rng;

use crate::font::{self, BRAILLE_BITS, GLYPH_H, GLYPH_W, RasterLine, TrueTypeFont};
use crate::palette::Palette;
use crate::render::{ColorMode, rgb_to_ansi16, rgb_to_ansi256};

pub const EFFECT_NAMES: &[&str] = &[
    "decrypt", "beams", "rain", "matrix", "scatter", "slide", "waves", "burn", "type",
];

const SCRAMBLE_CHARS: &[char] = &[
    '!', '@', '#', '$', '%', '^', '&', '*', '+', '=', '?', '/', '<', '>', '0', '1', '2', '3', '4',
    '5', '6', '7', '8', '9', 'A', 'B', 'C', 'D', 'E', 'F', 'X', 'Z',
];

const MATRIX_CHARS: &[char] = &[
    '0', '1', '2', '3', '4', '5', '6', '7', '8', '9', 'ｱ', 'ｲ', 'ｳ', 'ｴ', 'ｵ', 'ｶ', 'ｷ', 'ｸ', 'ｹ',
    'ｺ', 'ｻ', 'ｼ', 'ｽ', 'ｾ', 'ｿ', 'ﾀ', 'ﾁ', 'ﾂ', 'ﾃ', 'ﾄ', 'ﾅ', 'ﾆ', 'ﾇ', 'ﾈ', 'ﾉ',
];

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum TextEffect {
    Decrypt,
    Beams,
    Rain,
    Matrix,
    Scatter,
    Slide,
    Waves,
    Burn,
    Type,
}

impl TextEffect {
    pub fn parse(name: &str) -> Option<Self> {
        match name.to_ascii_lowercase().as_str() {
            "decrypt" => Some(Self::Decrypt),
            "beams" => Some(Self::Beams),
            "rain" => Some(Self::Rain),
            "matrix" => Some(Self::Matrix),
            "scatter" => Some(Self::Scatter),
            "slide" => Some(Self::Slide),
            "waves" => Some(Self::Waves),
            "burn" => Some(Self::Burn),
            "type" => Some(Self::Type),
            _ => None,
        }
    }

    pub fn index(self) -> usize {
        match self {
            Self::Decrypt => 0,
            Self::Beams => 1,
            Self::Rain => 2,
            Self::Matrix => 3,
            Self::Scatter => 4,
            Self::Slide => 5,
            Self::Waves => 6,
            Self::Burn => 7,
            Self::Type => 8,
        }
    }

    pub fn from_index(idx: usize) -> Self {
        match idx % EFFECT_NAMES.len() {
            0 => Self::Decrypt,
            1 => Self::Beams,
            2 => Self::Rain,
            3 => Self::Matrix,
            4 => Self::Scatter,
            5 => Self::Slide,
            6 => Self::Waves,
            7 => Self::Burn,
            _ => Self::Type,
        }
    }

    pub fn step(self, delta: isize) -> Self {
        let n = EFFECT_NAMES.len() as isize;
        let next = (self.index() as isize + delta).rem_euclid(n) as usize;
        Self::from_index(next)
    }
}

pub struct TextFxOptions {
    pub args: Vec<String>,
    pub color: bool,
    pub color_mode: ColorMode,
    pub palette: Option<Palette>,
    pub fps: u32,
    pub looping: bool,
    pub big: Option<bool>,
    pub font: Option<String>,
    pub light_bg: bool,
}

struct Glyph {
    ch: char,
    tx: i32,
    ty: i32,
    row: usize,
    order: usize,
    grad_t: f32,
    delay: f32,
    duration: f32,
    start_x: f32,
    start_y: f32,
    arc_x: f32,
    arc_y: f32,
    seed: u32,
}

struct MatrixDrop {
    x: i32,
    delay: f32,
    speed: f32,
    tail: i32,
    seed: u32,
}

struct Layout {
    box_x0: i32,
    box_y0: i32,
    box_w: usize,
    box_h: usize,
    glyphs: Vec<Glyph>,
    drops: Vec<MatrixDrop>,
    intro_dur: f32,
    hold_dur: f32,
    outro_dur: f32,
}

#[derive(Clone, Copy)]
struct Cell {
    ch: char,
    rgb: (u8, u8, u8),
    bold: bool,
    dim: bool,
}

struct Canvas {
    cols: usize,
    rows: usize,
    cells: Vec<Option<Cell>>,
}

impl Canvas {
    fn new(cols: usize, rows: usize) -> Self {
        Self {
            cols,
            rows,
            cells: vec![None; cols * rows],
        }
    }

    fn clear(&mut self) {
        self.cells.fill(None);
    }

    fn put(&mut self, x: i32, y: i32, ch: char, rgb: (u8, u8, u8), bold: bool, dim: bool) {
        if x < 0 || y < 0 {
            return;
        }
        let (x, y) = (x as usize, y as usize);
        if x >= self.cols || y >= self.rows || ch == ' ' {
            return;
        }
        self.cells[y * self.cols + x] = Some(Cell { ch, rgb, bold, dim });
    }
}

pub fn run(mut opts: TextFxOptions) -> Result<(), String> {
    let (mut effect, raw_text) = resolve_input(&opts.args)?;
    let ttf = TrueTypeFont::load(opts.font.as_deref());
    let native_palette = if opts.light_bg {
        Palette::light_neutral()
    } else {
        Palette {
            stops: vec![(255, 255, 255)],
        }
    };

    let _guard = crate::TerminalGuard::enter()?;
    let mut stdout = io::stdout().lock();

    let (cols0, rows0) = terminal::size().unwrap_or((80, 24));
    let mut cols = cols0 as usize;
    let mut rows = rows0 as usize;
    let mut big = opts.big.unwrap_or_else(|| should_default_big(&raw_text));
    let mut layout = build_layout(&raw_text, cols, rows, effect, big, ttf.as_ref());
    let mut canvas = Canvas::new(cols, rows);
    let mut out_buf = String::with_capacity(cols * rows * 16);

    let frame_time = Duration::from_secs_f64(1.0 / opts.fps.clamp(1, 120) as f64);
    let mut last_tick = Instant::now();
    let mut elapsed = 0.0f32;
    let mut paused = false;

    loop {
        let loop_start = Instant::now();
        let (nc, nr) = terminal::size().unwrap_or((80, 24));
        if nc as usize != cols || nr as usize != rows {
            cols = nc as usize;
            rows = nr as usize;
            layout = build_layout(&raw_text, cols, rows, effect, big, ttf.as_ref());
            canvas = Canvas::new(cols, rows);
            elapsed = 0.0;
        }

        let mut quit = false;
        while event::poll(Duration::ZERO).unwrap_or(false) {
            match event::read() {
                Ok(Event::Resize(w, h)) => {
                    cols = w as usize;
                    rows = h as usize;
                    layout = build_layout(&raw_text, cols, rows, effect, big, ttf.as_ref());
                    canvas = Canvas::new(cols, rows);
                    elapsed = 0.0;
                }
                Ok(Event::Key(key)) if key.kind == KeyEventKind::Press => match key.code {
                    KeyCode::Char('q') | KeyCode::Esc => {
                        quit = true;
                        break;
                    }
                    KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                        quit = true;
                        break;
                    }
                    KeyCode::Char(' ') => paused = !paused,
                    KeyCode::Char('c') => opts.color = !opts.color,
                    KeyCode::Char('r') => {
                        layout = build_layout(&raw_text, cols, rows, effect, big, ttf.as_ref());
                        elapsed = 0.0;
                    }
                    KeyCode::Char('b') => {
                        big = !big;
                        layout = build_layout(&raw_text, cols, rows, effect, big, ttf.as_ref());
                        elapsed = 0.0;
                    }
                    KeyCode::Right => {
                        effect = effect.step(1);
                        layout = build_layout(&raw_text, cols, rows, effect, big, ttf.as_ref());
                        elapsed = 0.0;
                    }
                    KeyCode::Left => {
                        effect = effect.step(-1);
                        layout = build_layout(&raw_text, cols, rows, effect, big, ttf.as_ref());
                        elapsed = 0.0;
                    }
                    KeyCode::Char(d @ '1'..='9') => {
                        let idx = (d as u8 - b'1') as usize;
                        effect = TextEffect::from_index(idx);
                        layout = build_layout(&raw_text, cols, rows, effect, big, ttf.as_ref());
                        elapsed = 0.0;
                    }
                    _ => {}
                },
                _ => {}
            }
        }
        if quit {
            break;
        }

        let now = Instant::now();
        let dt = now.duration_since(last_tick).as_secs_f32().clamp(0.0, 0.1);
        last_tick = now;

        if !paused {
            elapsed += dt;
        }

        let cycle_dur = layout.intro_dur + layout.hold_dur + layout.outro_dur;
        if effect != TextEffect::Waves {
            if !opts.looping && elapsed >= layout.intro_dur + layout.hold_dur {
                break;
            }
            if opts.looping && elapsed >= cycle_dur {
                elapsed = 0.0;
                layout = build_layout(&raw_text, cols, rows, effect, big, ttf.as_ref());
            }
        } else if !opts.looping && elapsed >= 3.6 {
            break;
        }

        let use_palette = opts.palette.is_some();
        let active_palette = opts.palette.as_ref().unwrap_or(&native_palette);
        let color_mode = opts.color_mode.resolve(opts.color);

        canvas.clear();
        render_effect(
            &mut canvas,
            &layout,
            effect,
            elapsed,
            active_palette,
            opts.light_bg,
        );
        flush_canvas(
            &mut stdout,
            &mut out_buf,
            &canvas,
            color_mode,
            use_palette,
            opts.light_bg,
        )
        .map_err(|e| format!("output error: {e}"))?;

        let spent = loop_start.elapsed();
        if spent < frame_time {
            let _ = event::poll(frame_time - spent);
        }
    }

    Ok(())
}

fn resolve_input(args: &[String]) -> Result<(TextEffect, String), String> {
    let (effect, rest) = match args.first().and_then(|s| TextEffect::parse(s)) {
        Some(eff) => (eff, &args[1..]),
        None => (TextEffect::Decrypt, args),
    };

    if !rest.is_empty() {
        if rest.len() == 1 {
            let path = Path::new(&rest[0]);
            if path.exists() && path.is_file() {
                let text = fs::read_to_string(path)
                    .map_err(|e| format!("failed to read {}: {e}", path.display()))?;
                return check_non_empty(effect, text);
            }
        }
        return check_non_empty(effect, rest.join(" "));
    }

    if !io::stdin().is_terminal() {
        let mut piped = String::new();
        io::stdin()
            .read_to_string(&mut piped)
            .map_err(|e| format!("failed to read stdin: {e}"))?;
        return check_non_empty(effect, piped);
    }

    Err(format!(
        "provide text, a file, or pipe stdin: tty-fx text [{}] \"text\"",
        EFFECT_NAMES.join("|")
    ))
}

fn check_non_empty(effect: TextEffect, text: String) -> Result<(TextEffect, String), String> {
    if text.trim().is_empty() {
        return Err("empty input for text mode".to_string());
    }
    Ok((effect, text))
}

fn should_default_big(raw_text: &str) -> bool {
    let non_empty: Vec<&str> = raw_text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    if non_empty.len() > 3 {
        return false;
    }
    !raw_text.chars().any(|c| {
        ('\u{2500}'..='\u{259F}').contains(&c) || ('\u{2800}'..='\u{28FF}').contains(&c)
    })
}

fn build_layout(
    raw_text: &str,
    cols: usize,
    rows: usize,
    effect: TextEffect,
    big: bool,
    ttf: Option<&TrueTypeFont>,
) -> Layout {
    let lines = if big {
        rasterize_big_lines(raw_text, cols, rows, ttf)
    } else {
        prepare_plain_lines(raw_text, cols)
    };

    let box_h = lines.len().max(1);
    let box_w = lines
        .iter()
        .map(|l| l.chars().count())
        .max()
        .unwrap_or(1)
        .max(1);

    let box_x0 = (cols as i32 - box_w as i32) / 2;
    let box_y0 = (rows as i32 - box_h as i32) / 2;

    let mut rng = rand::thread_rng();
    let mut glyphs = Vec::new();

    for (row_idx, line) in lines.iter().enumerate() {
        for (col_idx, ch) in line.chars().enumerate() {
            if ch.is_whitespace() {
                continue;
            }
            let tx = box_x0 + col_idx as i32;
            let ty = box_y0 + row_idx as i32;
            let nx = if box_w > 1 {
                col_idx as f32 / (box_w - 1) as f32
            } else {
                0.5
            };
            let ny = if box_h > 1 {
                row_idx as f32 / (box_h - 1) as f32
            } else {
                0.5
            };
            let grad_t = (0.78 * nx + 0.22 * ny).clamp(0.0, 1.0);

            let (delay, duration, start_x, start_y, arc_x, arc_y) = match effect {
                TextEffect::Decrypt => {
                    let d = rng.gen_range(0.0..0.45);
                    let dur = rng.gen_range(0.9..1.85);
                    (d, dur, tx as f32, ty as f32, 0.0, 0.0)
                }
                TextEffect::Beams => {
                    let row_t = ny * 0.95;
                    let col_t = nx * 0.95;
                    let d = row_t.min(col_t);
                    (d, 0.55, tx as f32, ty as f32, 0.0, 0.0)
                }
                TextEffect::Rain => {
                    // Lower rows start slightly earlier so falling glyphs do not collide mid-air.
                    let d = (1.0 - ny) * 0.55 + rng.gen_range(0.0..0.75);
                    let dur = rng.gen_range(0.65..1.15);
                    let sy = -rng.gen_range(2.0..(rows as f32 * 0.6).max(6.0));
                    (d, dur, tx as f32, sy, 0.0, 0.0)
                }
                TextEffect::Matrix => {
                    let d = nx * 0.4;
                    (d, 0.5, tx as f32, ty as f32, 0.0, 0.0)
                }
                TextEffect::Scatter => {
                    let d = rng.gen_range(0.0..0.55);
                    let dur = rng.gen_range(0.95..1.55);
                    let sx = rng.gen_range(0.0..cols.max(1) as f32);
                    let sy = rng.gen_range(0.0..rows.max(1) as f32);
                    let mx = (sx + tx as f32) * 0.5 + rng.gen_range(-12.0..12.0);
                    let my = (sy + ty as f32) * 0.5 + rng.gen_range(-8.0..8.0);
                    (d, dur, sx, sy, mx, my)
                }
                TextEffect::Slide => {
                    let from_left = row_idx % 2 == 0;
                    let d = ny * 0.65 + (if from_left { nx } else { 1.0 - nx }) * 0.25;
                    let dur = 0.85;
                    let sx = if from_left {
                        tx as f32 - cols as f32
                    } else {
                        tx as f32 + cols as f32
                    };
                    (d, dur, sx, ty as f32, 0.0, 0.0)
                }
                TextEffect::Waves => {
                    let d = nx * 0.45;
                    (d, 0.55, tx as f32, ty as f32, 0.0, 0.0)
                }
                TextEffect::Burn => {
                    let d = (1.0 - ny) * 0.85 + rng.gen_range(0.0..0.75);
                    let dur = 0.75;
                    (d, dur, tx as f32, ty as f32, 0.0, 0.0)
                }
                TextEffect::Type => (0.0, 0.25, tx as f32, ty as f32, 0.0, 0.0),
            };

            let order = glyphs.len();
            glyphs.push(Glyph {
                ch,
                tx,
                ty,
                row: row_idx,
                order,
                grad_t,
                delay,
                duration,
                start_x,
                start_y,
                arc_x,
                arc_y,
                seed: rng.r#gen(),
            });
        }
    }

    let total_glyphs = glyphs.len().max(1);
    if effect == TextEffect::Type {
        let total_typing = (total_glyphs as f32 * 0.03).clamp(0.9, 2.6);
        for g in &mut glyphs {
            g.delay = (g.order as f32 / total_glyphs as f32) * total_typing;
        }
    }

    let mut drops = Vec::new();
    if effect == TextEffect::Matrix {
        for x in box_x0..(box_x0 + box_w as i32) {
            drops.push(MatrixDrop {
                x,
                delay: rng.gen_range(0.0..0.95),
                speed: rng.gen_range(16.0..30.0),
                tail: rng.gen_range(4..9),
                seed: rng.r#gen(),
            });
        }
        // Trigger each glyph reveal as the raindrop passes through its column.
        for g in &mut glyphs {
            if let Some(drop) = drops.iter().find(|d| d.x == g.tx) {
                let dist = (g.ty - (box_y0 - 2)).max(0) as f32;
                g.delay = drop.delay + dist / drop.speed;
            }
        }
    }

    let max_finish = glyphs
        .iter()
        .map(|g| g.delay + g.duration)
        .fold(1.2f32, f32::max);

    let intro_dur = match effect {
        TextEffect::Beams => 1.75,
        TextEffect::Waves => 1.0,
        _ => max_finish + 0.15,
    };

    Layout {
        box_x0,
        box_y0,
        box_w,
        box_h,
        glyphs,
        drops,
        intro_dur,
        hold_dur: 1.5,
        outro_dur: 0.65,
    }
}

fn prepare_plain_lines(raw_text: &str, cols: usize) -> Vec<String> {
    let raw_lines: Vec<&str> = raw_text.lines().collect();
    if raw_lines.len() > 1 {
        let mut lines: Vec<String> = raw_lines.into_iter().map(|s| s.trim_end().to_string()).collect();
        while lines.first().is_some_and(|l| l.trim().is_empty()) {
            lines.remove(0);
        }
        while lines.last().is_some_and(|l| l.trim().is_empty()) {
            lines.pop();
        }
        if !lines.is_empty() {
            return lines;
        }
    }

    let max_w = cols.saturating_sub(4).max(12);
    let trimmed = raw_text.trim();
    if trimmed.chars().count() <= max_w {
        return vec![trimmed.to_string()];
    }
    wrap_plain(trimmed, max_w)
}

fn wrap_plain(text: &str, max_w: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut cur_len = 0usize;
    for word in text.split_whitespace() {
        let wlen = word.chars().count();
        if cur_len == 0 {
            cur.push_str(word);
            cur_len = wlen;
        } else if cur_len + 1 + wlen <= max_w {
            cur.push(' ');
            cur.push_str(word);
            cur_len += 1 + wlen;
        } else {
            out.push(std::mem::take(&mut cur));
            cur.push_str(word);
            cur_len = wlen;
        }
    }
    if !cur.is_empty() || out.is_empty() {
        out.push(cur);
    }
    out
}

fn rasterize_big_lines(
    raw_text: &str,
    cols: usize,
    rows: usize,
    ttf: Option<&TrueTypeFont>,
) -> Vec<String> {
    let text = raw_text.trim();
    if let Some(font) = ttf {
        if let Some(lines) = rasterize_ttf_to_braille(font, text, cols, rows) {
            return lines;
        }
    }
    rasterize_pixel_fallback(text, cols)
}

fn rasterize_ttf_to_braille(
    ttf: &TrueTypeFont,
    text: &str,
    cols: usize,
    rows: usize,
) -> Option<Vec<String>> {
    let area_rows = rows.saturating_sub(2);
    let canvas_w = cols.saturating_sub(4) * 2;
    let canvas_h = area_rows * 4;
    if canvas_w < 20 || canvas_h < 16 {
        return None;
    }

    let max_px = ((canvas_h as f32) * 0.85).round().clamp(14.0, 52.0) as usize;
    let mut px = max_px;
    while px >= 14 {
        let px_f = px as f32;
        let wrapped = wrap_for_ttf(ttf, text, px_f, canvas_w);
        let rasters: Vec<RasterLine> = wrapped
            .iter()
            .map(|l| ttf.rasterize_line(l, px_f))
            .collect();
        let gap_y = 2usize;
        let total_h = rasters.iter().map(|r| r.height).sum::<usize>()
            + rasters.len().saturating_sub(1) * gap_y;
        let max_w = rasters.iter().map(|r| r.width).max().unwrap_or(0);
        if max_w <= canvas_w && total_h <= canvas_h {
            return Some(rasters_to_braille_lines(&rasters, max_w, total_h, gap_y));
        }
        if px <= 14 {
            break;
        }
        px = px.saturating_sub(2).max(14);
    }

    None
}

fn wrap_for_ttf(ttf: &TrueTypeFont, text: &str, px: f32, max_w: usize) -> Vec<String> {
    let mut out = Vec::new();
    for raw_line in text.lines() {
        let mut cur = String::new();
        for word in raw_line.split_whitespace() {
            if cur.is_empty() {
                cur.push_str(word);
            } else {
                let cand = format!("{cur} {word}");
                if ttf.measure_width(&cand, px) <= max_w {
                    cur = cand;
                } else {
                    out.push(std::mem::take(&mut cur));
                    cur.push_str(word);
                }
            }
        }
        if !cur.is_empty() {
            out.push(cur);
        }
    }
    if out.is_empty() {
        out.push(text.to_string());
    }
    out
}

fn rasters_to_braille_lines(
    rasters: &[RasterLine],
    max_w: usize,
    total_h: usize,
    gap_y: usize,
) -> Vec<String> {
    let cell_cols = max_w.div_ceil(2);
    let cell_rows = total_h.div_ceil(4);
    let w = cell_cols * 2;
    let h = cell_rows * 4;
    let mut dots = vec![false; w * h];

    let mut cur_y = 0usize;
    for r in rasters {
        let start_x = w.saturating_sub(r.width) / 2;
        for ry in 0..r.height {
            for rx in 0..r.width {
                if r.mask[ry * r.width + rx] {
                    dots[(cur_y + ry) * w + (start_x + rx)] = true;
                }
            }
        }
        cur_y += r.height + gap_y;
    }

    let mut lines = Vec::with_capacity(cell_rows);
    for row in 0..cell_rows {
        let mut s = String::with_capacity(cell_cols);
        for col in 0..cell_cols {
            let mut bits = 0u8;
            for dx in 0..2 {
                for dy in 0..4 {
                    if dots[(row * 4 + dy) * w + (col * 2 + dx)] {
                        bits |= BRAILLE_BITS[dx][dy];
                    }
                }
            }
            if bits == 0 {
                s.push(' ');
            } else {
                s.push(char::from_u32(0x2800 + bits as u32).unwrap_or(' '));
            }
        }
        lines.push(s);
    }
    lines
}

fn rasterize_pixel_fallback(text: &str, cols: usize) -> Vec<String> {
    let max_chars = (cols.saturating_sub(2) + 1) / (GLYPH_W + 1);
    let lines = wrap_plain(text, max_chars.max(4));
    let mut out = Vec::new();
    for (idx, line) in lines.iter().enumerate() {
        if idx > 0 {
            out.push(String::new());
        }
        let chars: Vec<char> = line.chars().collect();
        let w = chars.len() * (GLYPH_W + 1);
        let mut grid = vec![false; w * GLYPH_H];
        for (ci, &ch) in chars.iter().enumerate() {
            let bits = font::glyph(ch);
            for (gy, &row_bits) in bits.iter().enumerate() {
                for gx in 0..GLYPH_W {
                    if (row_bits >> (GLYPH_W - 1 - gx)) & 1 != 0 {
                        grid[gy * w + ci * (GLYPH_W + 1) + gx] = true;
                    }
                }
            }
        }
        for row in 0..GLYPH_H.div_ceil(2) {
            let py0 = row * 2;
            let py1 = py0 + 1;
            let mut s = String::with_capacity(w);
            for x in 0..w {
                let t = grid[py0 * w + x];
                let b = py1 < GLYPH_H && grid[py1 * w + x];
                s.push(match (t, b) {
                    (true, true) => '█',
                    (true, false) => '▀',
                    (false, true) => '▄',
                    (false, false) => ' ',
                });
            }
            out.push(s);
        }
    }
    out
}

fn render_effect(
    canvas: &mut Canvas,
    layout: &Layout,
    effect: TextEffect,
    t: f32,
    palette: &Palette,
    light_bg: bool,
) {
    let outro_start = layout.intro_dur + layout.hold_dur;
    let in_outro = effect != TextEffect::Waves && t > outro_start;
    let outro_p = if in_outro {
        ((t - outro_start) / layout.outro_dur).clamp(0.0, 1.0)
    } else {
        0.0
    };

    if in_outro {
        for g in &layout.glyphs {
            let wave = (outro_p * 1.4 - g.grad_t * 0.4).clamp(0.0, 1.0);
            if wave >= 0.96 {
                continue;
            }
            let base = palette.sample_for_bg(g.grad_t, light_bg);
            let faded = fade_rgb(base, 1.0 - wave, light_bg);
            let dim = wave > 0.45;
            canvas.put(g.tx, g.ty, g.ch, faded, false, dim);
        }
        return;
    }

    match effect {
        TextEffect::Decrypt => render_decrypt(canvas, layout, t, palette, light_bg),
        TextEffect::Beams => render_beams(canvas, layout, t, palette, light_bg),
        TextEffect::Rain => render_rain(canvas, layout, t, palette, light_bg),
        TextEffect::Matrix => render_matrix(canvas, layout, t, palette, light_bg),
        TextEffect::Scatter => render_scatter(canvas, layout, t, palette, light_bg),
        TextEffect::Slide => render_slide(canvas, layout, t, palette, light_bg),
        TextEffect::Waves => render_waves(canvas, layout, t, palette, light_bg),
        TextEffect::Burn => render_burn(canvas, layout, t, palette, light_bg),
        TextEffect::Type => render_type(canvas, layout, t, palette, light_bg),
    }
}

fn render_decrypt(
    canvas: &mut Canvas,
    layout: &Layout,
    t: f32,
    palette: &Palette,
    light_bg: bool,
) {
    let tick = (t * 20.0) as u32;
    let flash_rgb = flash_target(light_bg);
    for g in &layout.glyphs {
        if t < g.delay {
            continue;
        }
        let lock_t = g.delay + g.duration;
        let target_rgb = palette.sample_for_bg(g.grad_t, light_bg);
        if t < lock_t {
            let idx = (g.seed.wrapping_add(tick.wrapping_mul(17))) as usize % SCRAMBLE_CHARS.len();
            let p = ((t - g.delay) / g.duration).clamp(0.0, 1.0);
            let rgb = fade_rgb(target_rgb, 0.35 + 0.45 * p, light_bg);
            canvas.put(g.tx, g.ty, SCRAMBLE_CHARS[idx], rgb, false, p < 0.5);
        } else {
            let since = t - lock_t;
            let flash = (1.0 - since / 0.28).clamp(0.0, 1.0);
            let rgb = lerp_rgb(target_rgb, flash_rgb, flash * 0.85);
            canvas.put(g.tx, g.ty, g.ch, rgb, flash > 0.25, false);
        }
    }
}

fn render_beams(
    canvas: &mut Canvas,
    layout: &Layout,
    t: f32,
    palette: &Palette,
    light_bg: bool,
) {
    let beam_dur = 1.15f32;
    let p = (t / beam_dur).clamp(0.0, 1.0);
    let beam_col = layout.box_x0 + (p * layout.box_w as f32) as i32;
    let beam_row = layout.box_y0 + (p * layout.box_h as f32) as i32;
    let flash_rgb = flash_target(light_bg);

    if t < beam_dur + 0.12 {
        let beam_rgb = lerp_rgb(palette.sample_for_bg(p, light_bg), flash_rgb, 0.7);
        for x in (layout.box_x0 - 2)..=(layout.box_x0 + layout.box_w as i32 + 1) {
            let dist = (x - beam_col).abs();
            let ch = if dist == 0 { '╋' } else { '━' };
            let glow = if dist < 6 { 1.0 } else { 0.45 };
            canvas.put(x, beam_row, ch, fade_rgb(beam_rgb, glow, light_bg), dist < 3, false);
        }
        for y in (layout.box_y0 - 1)..=(layout.box_y0 + layout.box_h as i32) {
            let dist = (y - beam_row).abs();
            let ch = if dist == 0 { '╋' } else { '┃' };
            let glow = if dist < 4 { 1.0 } else { 0.45 };
            canvas.put(beam_col, y, ch, fade_rgb(beam_rgb, glow, light_bg), dist < 2, false);
        }
    }

    for g in &layout.glyphs {
        let hit_col = (g.tx - layout.box_x0) as f32 / layout.box_w.max(1) as f32 * beam_dur;
        let hit_row = (g.ty - layout.box_y0) as f32 / layout.box_h.max(1) as f32 * beam_dur;
        let hit_t = hit_col.min(hit_row);
        if t < hit_t {
            continue;
        }
        let since = t - hit_t;
        let flash = (1.0 - since / 0.35).clamp(0.0, 1.0);
        let base = palette.sample_for_bg(g.grad_t, light_bg);
        let rgb = lerp_rgb(base, flash_rgb, flash);
        canvas.put(g.tx, g.ty, g.ch, rgb, flash > 0.2, false);
    }
}

fn render_rain(
    canvas: &mut Canvas,
    layout: &Layout,
    t: f32,
    palette: &Palette,
    light_bg: bool,
) {
    let flash_rgb = flash_target(light_bg);
    for g in &layout.glyphs {
        if t < g.delay {
            continue;
        }
        let p = ((t - g.delay) / g.duration).clamp(0.0, 1.0);
        let ease = ease_out_cubic(p);
        let y = (g.start_y + (g.ty as f32 - g.start_y) * ease).round() as i32;
        let base = palette.sample_for_bg(g.grad_t, light_bg);

        if p < 1.0 {
            let trail = fade_rgb(base, 0.45, light_bg);
            canvas.put(g.tx, y - 1, '·', trail, false, true);
            let rgb = lerp_rgb(base, flash_rgb, (1.0 - p) * 0.5);
            canvas.put(g.tx, y, g.ch, rgb, false, false);
        } else {
            let since = t - (g.delay + g.duration);
            let flash = (1.0 - since / 0.22).clamp(0.0, 1.0);
            let rgb = lerp_rgb(base, flash_rgb, flash * 0.7);
            canvas.put(g.tx, g.ty, g.ch, rgb, flash > 0.2, false);
        }
    }
}

fn render_matrix(
    canvas: &mut Canvas,
    layout: &Layout,
    t: f32,
    palette: &Palette,
    light_bg: bool,
) {
    let tick = (t * 14.0) as u32;
    let top_y = layout.box_y0 - 2;
    let bot_y = layout.box_y0 + layout.box_h as i32 + 3;
    let flash_rgb = flash_target(light_bg);
    let head_rgb = if light_bg {
        (16, 62, 32)
    } else {
        (235, 255, 235)
    };

    for drop in &layout.drops {
        if t < drop.delay {
            continue;
        }
        let head_y = top_y + ((t - drop.delay) * drop.speed) as i32;
        if head_y - drop.tail > bot_y {
            continue;
        }
        let nx = ((drop.x - layout.box_x0) as f32 / layout.box_w.max(1) as f32).clamp(0.0, 1.0);
        let col_rgb = palette.sample_for_bg(nx, light_bg);
        for k in 0..=drop.tail {
            let y = head_y - k;
            if y < top_y || y > bot_y {
                continue;
            }
            let idx = (drop.seed.wrapping_add(tick).wrapping_add(y as u32 * 31)) as usize
                % MATRIX_CHARS.len();
            let fade = 1.0 - (k as f32 / (drop.tail + 1) as f32);
            let rgb = if k == 0 {
                head_rgb
            } else {
                fade_rgb(col_rgb, fade * 0.85, light_bg)
            };
            canvas.put(drop.x, y, MATRIX_CHARS[idx], rgb, k == 0, k > drop.tail / 2);
        }
    }

    for g in &layout.glyphs {
        if t < g.delay {
            continue;
        }
        let since = t - g.delay;
        let flash = (1.0 - since / 0.30).clamp(0.0, 1.0);
        let base = palette.sample_for_bg(g.grad_t, light_bg);
        let rgb = lerp_rgb(base, flash_rgb, flash * 0.85);
        canvas.put(g.tx, g.ty, g.ch, rgb, flash > 0.2, false);
    }
}

fn render_scatter(
    canvas: &mut Canvas,
    layout: &Layout,
    t: f32,
    palette: &Palette,
    light_bg: bool,
) {
    let flash_rgb = flash_target(light_bg);
    for g in &layout.glyphs {
        let p = ((t - g.delay) / g.duration).clamp(0.0, 1.0);
        let u = ease_in_out_cubic(p);
        let inv = 1.0 - u;
        let x = (inv * inv * g.start_x + 2.0 * inv * u * g.arc_x + u * u * g.tx as f32).round() as i32;
        let y = (inv * inv * g.start_y + 2.0 * inv * u * g.arc_y + u * u * g.ty as f32).round() as i32;
        let base = palette.sample_for_bg(g.grad_t, light_bg);
        let rgb = if p < 1.0 {
            lerp_rgb(fade_rgb(base, 0.55, light_bg), base, u)
        } else {
            let since = t - (g.delay + g.duration);
            let flash = (1.0 - since / 0.22).clamp(0.0, 1.0);
            lerp_rgb(base, flash_rgb, flash * 0.65)
        };
        canvas.put(x, y, g.ch, rgb, p >= 1.0 && t - (g.delay + g.duration) < 0.15, p < 0.35);
    }
}

fn render_slide(
    canvas: &mut Canvas,
    layout: &Layout,
    t: f32,
    palette: &Palette,
    light_bg: bool,
) {
    let flash_rgb = flash_target(light_bg);
    for g in &layout.glyphs {
        if t < g.delay {
            continue;
        }
        let p = ((t - g.delay) / g.duration).clamp(0.0, 1.0);
        let u = ease_out_quint(p);
        let x = (g.start_x + (g.tx as f32 - g.start_x) * u).round() as i32;
        let base = palette.sample_for_bg(g.grad_t, light_bg);
        let sheen = if p >= 1.0 {
            let since = t - (g.delay + g.duration);
            (1.0 - since / 0.25).clamp(0.0, 1.0) * 0.6
        } else {
            0.0
        };
        let rgb = lerp_rgb(base, flash_rgb, sheen);
        canvas.put(x, g.ty, g.ch, rgb, sheen > 0.2, false);
    }
}

fn render_waves(
    canvas: &mut Canvas,
    layout: &Layout,
    t: f32,
    palette: &Palette,
    light_bg: bool,
) {
    let amp = if layout.box_h <= 2 { 2.0 } else { 1.35 };
    let flash_rgb = flash_target(light_bg);
    for g in &layout.glyphs {
        if t < g.delay {
            continue;
        }
        let appear = ((t - g.delay) / g.duration).clamp(0.0, 1.0);
        let phase = g.grad_t * TAU * 1.4 - t * 4.2 + g.row as f32 * 0.45;
        let dy = (phase.sin() * amp * appear).round() as i32;
        let color_t = (g.grad_t - t * 0.32).rem_euclid(1.0);
        let base = palette.sample_for_bg(color_t, light_bg);
        let crest = ((phase.sin() + 1.0) * 0.5).powf(3.0);
        let rgb = fade_rgb(lerp_rgb(base, flash_rgb, crest * 0.35), appear, light_bg);
        canvas.put(g.tx, g.ty + dy, g.ch, rgb, crest > 0.75, appear < 0.4);
    }
}

fn render_burn(
    canvas: &mut Canvas,
    layout: &Layout,
    t: f32,
    palette: &Palette,
    light_bg: bool,
) {
    const EMBER: [char; 4] = ['░', '▒', '▓', '█'];
    for g in &layout.glyphs {
        if t < g.delay {
            continue;
        }
        let p = ((t - g.delay) / g.duration).clamp(0.0, 1.0);
        let target = palette.sample_for_bg(g.grad_t, light_bg);
        if p < 0.65 {
            let stage = ((p / 0.65) * 4.0).min(3.0) as usize;
            let heat = if light_bg {
                match stage {
                    0 => (148, 86, 66),
                    1 => (176, 44, 14),
                    2 => (198, 82, 0),
                    _ => (74, 20, 14),
                }
            } else {
                match stage {
                    0 => (160, 35, 10),
                    1 => (235, 95, 15),
                    2 => (255, 185, 45),
                    _ => (255, 248, 210),
                }
            };
            canvas.put(g.tx, g.ty, EMBER[stage], heat, stage >= 2, stage == 0);
        } else {
            let cool = (p - 0.65) / 0.35;
            let hot_start = if light_bg {
                (186, 72, 12)
            } else {
                (255, 235, 175)
            };
            let rgb = lerp_rgb(hot_start, target, ease_out_cubic(cool));
            canvas.put(g.tx, g.ty, g.ch, rgb, cool < 0.35, false);
        }
    }
}

fn render_type(
    canvas: &mut Canvas,
    layout: &Layout,
    t: f32,
    palette: &Palette,
    light_bg: bool,
) {
    let flash_rgb = flash_target(light_bg);
    let cursor_rgb = if light_bg {
        (26, 20, 24)
    } else {
        (245, 245, 245)
    };
    let mut head: Option<&Glyph> = None;
    for g in &layout.glyphs {
        if t < g.delay {
            continue;
        }
        head = Some(g);
        let since = t - g.delay;
        let flash = (1.0 - since / 0.22).clamp(0.0, 1.0);
        let base = palette.sample_for_bg(g.grad_t, light_bg);
        let rgb = lerp_rgb(base, flash_rgb, flash * 0.85);
        canvas.put(g.tx, g.ty, g.ch, rgb, flash > 0.2, false);
    }

    let blink = ((t * 3.2) as u32).is_multiple_of(2);
    if blink {
        if let Some(last) = head {
            canvas.put(last.tx + 1, last.ty, '█', cursor_rgb, true, false);
        } else if let Some(first) = layout.glyphs.first() {
            canvas.put(first.tx, first.ty, '█', cursor_rgb, true, false);
        }
    }
}

fn flush_canvas<W: Write>(
    writer: &mut W,
    buf: &mut String,
    canvas: &Canvas,
    mode: ColorMode,
    use_palette: bool,
    light_bg: bool,
) -> io::Result<()> {
    buf.clear();
    buf.push_str("\x1b[?2026h\x1b[0m\x1b[2J");

    for y in 0..canvas.rows {
        let mut x = 0usize;
        while x < canvas.cols {
            if canvas.cells[y * canvas.cols + x].is_none() {
                x += 1;
                continue;
            }
            let _ = write!(buf, "\x1b[{};{}H", y + 1, x + 1);
            let mut prev_style: Option<((u8, u8, u8), bool, bool)> = None;
            while x < canvas.cols {
                let Some(cell) = canvas.cells[y * canvas.cols + x] else {
                    break;
                };
                let style = if !use_palette || mode == ColorMode::Mono {
                    ((0, 0, 0), cell.bold, cell.dim)
                } else {
                    (cell.rgb, cell.bold, cell.dim)
                };
                if prev_style != Some(style) {
                    write_cell_style(
                        buf,
                        cell.rgb,
                        cell.bold,
                        cell.dim,
                        mode,
                        use_palette,
                        light_bg,
                    );
                    prev_style = Some(style);
                }
                buf.push(cell.ch);
                x += 1;
            }
            buf.push_str("\x1b[0m");
        }
    }

    buf.push_str("\x1b[0m\x1b[?2026l");
    writer.write_all(buf.as_bytes())?;
    writer.flush()
}

fn write_cell_style(
    buf: &mut String,
    rgb: (u8, u8, u8),
    bold: bool,
    dim: bool,
    mode: ColorMode,
    use_palette: bool,
    light_bg: bool,
) {
    if !use_palette || mode == ColorMode::Mono {
        if bold {
            buf.push_str("\x1b[0;1m");
        } else if dim {
            if light_bg {
                match mode {
                    ColorMode::Truecolor | ColorMode::Auto => {
                        buf.push_str("\x1b[0;38;2;122;112;116m");
                    }
                    ColorMode::Ansi256 => buf.push_str("\x1b[0;38;5;243m"),
                    ColorMode::Ansi16 => buf.push_str("\x1b[0;90m"),
                    ColorMode::Mono => buf.push_str("\x1b[0;2m"),
                }
            } else {
                buf.push_str("\x1b[0;2m");
            }
        } else {
            buf.push_str("\x1b[0m");
        }
        return;
    }

    buf.push_str("\x1b[0");
    if bold {
        buf.push_str(";1");
    } else if dim && !light_bg {
        buf.push_str(";2");
    }
    match mode {
        ColorMode::Mono => buf.push('m'),
        ColorMode::Truecolor | ColorMode::Auto => {
            let (r, g, b) = rgb;
            let _ = write!(buf, ";38;2;{r};{g};{b}m");
        }
        ColorMode::Ansi256 => {
            let idx = rgb_to_ansi256(rgb.0, rgb.1, rgb.2);
            let _ = write!(buf, ";38;5;{idx}m");
        }
        ColorMode::Ansi16 => {
            let idx = rgb_to_ansi16(rgb.0, rgb.1, rgb.2);
            let code = if idx < 8 { 30 + idx } else { 90 + (idx - 8) };
            let _ = write!(buf, ";{code}m");
        }
    }
}

#[inline]
fn flash_target(light_bg: bool) -> (u8, u8, u8) {
    if light_bg {
        (22, 18, 24)
    } else {
        (255, 255, 255)
    }
}

#[inline]
fn fade_rgb(c: (u8, u8, u8), factor: f32, light_bg: bool) -> (u8, u8, u8) {
    if light_bg {
        lerp_rgb((206, 196, 198), c, factor)
    } else {
        scale_rgb(c, factor)
    }
}

#[inline]
fn ease_out_cubic(t: f32) -> f32 {
    let inv = 1.0 - t;
    1.0 - inv * inv * inv
}

#[inline]
fn ease_in_out_cubic(t: f32) -> f32 {
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        let f = -2.0 * t + 2.0;
        1.0 - f * f * f * 0.5
    }
}

#[inline]
fn ease_out_quint(t: f32) -> f32 {
    let inv = 1.0 - t;
    1.0 - inv * inv * inv * inv * inv
}

#[inline]
fn lerp_rgb(a: (u8, u8, u8), b: (u8, u8, u8), t: f32) -> (u8, u8, u8) {
    let t = t.clamp(0.0, 1.0);
    (
        (a.0 as f32 + (b.0 as f32 - a.0 as f32) * t).round() as u8,
        (a.1 as f32 + (b.1 as f32 - a.1 as f32) * t).round() as u8,
        (a.2 as f32 + (b.2 as f32 - a.2 as f32) * t).round() as u8,
    )
}

#[inline]
fn scale_rgb(c: (u8, u8, u8), factor: f32) -> (u8, u8, u8) {
    let f = factor.clamp(0.0, 1.0);
    (
        (c.0 as f32 * f).round() as u8,
        (c.1 as f32 * f).round() as u8,
        (c.2 as f32 * f).round() as u8,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn textfx_light_bg_dim_uses_readable_charcoal() {
        let mut buf = String::new();
        write_cell_style(
            &mut buf,
            (0, 0, 0),
            false,
            true,
            ColorMode::Truecolor,
            false,
            true,
        );
        assert_eq!(buf, "\x1b[0;38;2;122;112;116m");
    }

    #[test]
    fn textfx_light_bg_waves_and_type_avoid_white_flash() {
        let pal = Palette::from_theme("nord").expect("nord");
        let layout = build_layout("HI", 40, 12, TextEffect::Type, false, None);
        let mut canvas = Canvas::new(40, 12);
        render_effect(&mut canvas, &layout, TextEffect::Type, 0.0, &pal, true);
        let mut out = Vec::new();
        let mut buf = String::new();
        flush_canvas(&mut out, &mut buf, &canvas, ColorMode::Truecolor, true, true)
            .expect("flush");
        let s = std::str::from_utf8(&out).expect("utf8");
        assert!(!s.contains("245;245;245"));
        assert!(!s.contains("255;255;255"));

        let wave_layout = build_layout("WAVE", 40, 12, TextEffect::Waves, false, None);
        canvas.clear();
        render_effect(&mut canvas, &wave_layout, TextEffect::Waves, 1.2, &pal, true);
        out.clear();
        flush_canvas(&mut out, &mut buf, &canvas, ColorMode::Truecolor, true, true)
            .expect("flush waves");
        let ws = std::str::from_utf8(&out).expect("utf8");
        assert!(!ws.contains("255;255;255"));
    }
}
