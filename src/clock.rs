use std::fmt::Write as _;
use std::io::{self, Write};
use std::process::Command;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use crossterm::terminal;

use crate::font::{self, BRAILLE_BITS, GLYPH_H, GLYPH_W, RasterLine, TrueTypeFont};
use crate::palette::Palette;
use crate::render::{ColorMode, rgb_to_ansi16, rgb_to_ansi256};

const WEEKDAYS_EN: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
const MONTHS_EN: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

pub struct ClockOptions {
    pub color: bool,
    pub color_mode: ColorMode,
    pub palette: Option<Palette>,
    pub clean: bool,
    pub font: Option<String>,
    pub light_bg: bool,
}

struct LocalDateTime {
    year: i32,
    month: u32,
    day: u32,
    weekday: usize,
    hour: u32,
    minute: u32,
    second: u32,
    half_sec: bool,
}

pub fn run(mut opts: ClockOptions) -> Result<(), String> {
    let ttf = TrueTypeFont::load(opts.font.as_deref());
    let _guard = crate::TerminalGuard::enter()?;
    let mut stdout = io::stdout().lock();

    let mut show_seconds = true;
    let mut show_date = !opts.clean;
    let mut format_12h = false;
    let mut blink_colon = true;

    let mut tz_offset_secs = query_local_utc_offset();
    let mut last_tz_check = Instant::now();
    let mut last_rendered = String::new();
    let mut out_buf = String::with_capacity(8192);

    loop {
        let mut force_redraw = false;
        if event::poll(Duration::from_millis(80)).unwrap_or(false) {
            match event::read() {
                Ok(Event::Resize(_, _)) => force_redraw = true,
                Ok(Event::Key(key)) if key.kind == KeyEventKind::Press => match key.code {
                    KeyCode::Char('q') | KeyCode::Esc => break,
                    KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => break,
                    KeyCode::Char('c') => {
                        opts.color = !opts.color;
                        force_redraw = true;
                    }
                    KeyCode::Char('s') => {
                        show_seconds = !show_seconds;
                        force_redraw = true;
                    }
                    KeyCode::Char('d') => {
                        show_date = !show_date;
                        force_redraw = true;
                    }
                    KeyCode::Char('f') => {
                        format_12h = !format_12h;
                        force_redraw = true;
                    }
                    KeyCode::Char('b') => {
                        blink_colon = !blink_colon;
                        force_redraw = true;
                    }
                    _ => {}
                },
                _ => {}
            }
        }

        if last_tz_check.elapsed() >= Duration::from_secs(60) {
            tz_offset_secs = query_local_utc_offset();
            last_tz_check = Instant::now();
        }

        let dt = now_local(tz_offset_secs);
        let dim_colon = blink_colon && dt.half_sec;
        let (cols, rows) = terminal::size().unwrap_or((80, 24));

        let key = format!(
            "{cols}x{rows}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}",
            dt.year,
            dt.month,
            dt.day,
            dt.hour,
            dt.minute,
            if show_seconds { dt.second } else { 0 },
            dim_colon as u8,
            show_date as u8,
            format_12h as u8,
            opts.color as u8
        );

        if !force_redraw && key == last_rendered {
            continue;
        }
        last_rendered = key;

        let mode = opts.color_mode.resolve(opts.color);
        draw_clock(
            &mut stdout,
            &mut out_buf,
            cols as usize,
            rows as usize,
            &dt,
            show_seconds,
            show_date,
            format_12h,
            dim_colon,
            opts.palette.as_ref(),
            mode,
            opts.light_bg,
            ttf.as_ref(),
        )
        .map_err(|e| format!("output error: {e}"))?;
    }

    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn draw_clock<W: Write>(
    writer: &mut W,
    buf: &mut String,
    cols: usize,
    rows: usize,
    dt: &LocalDateTime,
    show_seconds: bool,
    show_date: bool,
    format_12h: bool,
    dim_colon: bool,
    palette: Option<&Palette>,
    mode: ColorMode,
    light_bg: bool,
    ttf: Option<&TrueTypeFont>,
) -> io::Result<()> {
    buf.clear();
    buf.push_str("\x1b[?2026h\x1b[0m\x1b[2J");

    let (disp_hour, suffix) = if format_12h {
        let ampm = if dt.hour < 12 { "AM" } else { "PM" };
        let h = match dt.hour % 12 {
            0 => 12,
            v => v,
        };
        (h, Some(ampm))
    } else {
        (dt.hour, None)
    };

    let time_str = if show_seconds {
        format!("{disp_hour:02}:{:02}:{:02}", dt.minute, dt.second)
    } else {
        format!("{disp_hour:02}:{:02}", dt.minute)
    };

    let date_visible = show_date && rows >= 8;
    let area_rows = if date_visible {
        rows.saturating_sub(2)
    } else {
        rows
    };

    let drawn_bot_row = if let Some(font) = ttf {
        draw_ttf_clock(
            buf,
            cols,
            area_rows,
            &time_str,
            dim_colon,
            palette,
            mode,
            light_bg,
            font,
        )
    } else {
        draw_pixel_clock(
            buf, cols, area_rows, &time_str, dim_colon, palette, mode, light_bg,
        )
    };

    if date_visible {
        let wd = WEEKDAYS_EN[dt.weekday % 7];
        let mon = MONTHS_EN[(dt.month.saturating_sub(1) as usize).min(11)];
        let mut sub = format!("{wd}, {} {mon} {}", dt.day, dt.year);
        if let Some(s) = suffix {
            sub.push_str("  ");
            sub.push_str(s);
        }
        let date_row = (drawn_bot_row + 2).min(rows.saturating_sub(1));
        let len = sub.chars().count();
        let col = cols.saturating_sub(len) / 2;
        let dim = resolve_dim_fg(mode, light_bg);
        let _ = write!(buf, "\x1b[{};{}H{dim}{sub}\x1b[0m", date_row + 1, col + 1);
    } else if let Some(s) = suffix {
        let sub_row = (drawn_bot_row + 1).min(rows.saturating_sub(1));
        let col = cols.saturating_sub(s.len()) / 2;
        let dim = resolve_dim_fg(mode, light_bg);
        let _ = write!(buf, "\x1b[{};{}H{dim}{s}\x1b[0m", sub_row + 1, col + 1);
    }

    buf.push_str("\x1b[0m\x1b[?2026l");
    writer.write_all(buf.as_bytes())?;
    writer.flush()
}

#[allow(clippy::too_many_arguments)]
fn draw_ttf_clock(
    buf: &mut String,
    cols: usize,
    area_rows: usize,
    time_str: &str,
    dim_colon: bool,
    palette: Option<&Palette>,
    mode: ColorMode,
    light_bg: bool,
    ttf: &TrueTypeFont,
) -> usize {
    let canvas_w = cols * 2;
    let canvas_h = area_rows * 4;
    let max_dot_w = cols.saturating_sub(4) * 2;
    if max_dot_w < 24 || canvas_h < 16 {
        return draw_small_clock(
            buf, cols, area_rows, time_str, dim_colon, palette, mode, light_bg,
        );
    }

    let max_px = ((canvas_h as f32) * 0.78).round().clamp(14.0, 56.0) as usize;
    let mut chosen: Option<(Vec<(char, RasterLine)>, usize, usize, usize)> = None;

    let mut px = max_px;
    while px >= 14 {
        let px_f = px as f32;
        // Fixed-width digit slots prevent horizontal jitter as seconds tick.
        let digit_slot = (0..=9)
            .map(|d| ttf.measure_width(&d.to_string(), px_f))
            .max()
            .unwrap_or(10)
            + 2;
        let colon_slot = ttf.measure_width(":", px_f).max(digit_slot / 2) + 2;

        let total_w: usize = time_str
            .chars()
            .map(|c| if c == ':' { colon_slot } else { digit_slot })
            .sum();

        let sample_h = ttf.rasterize_line("0", px_f).height;
        if total_w <= max_dot_w && sample_h <= canvas_h {
            let glyphs: Vec<(char, RasterLine)> = time_str
                .chars()
                .map(|c| (c, ttf.rasterize_line(&c.to_string(), px_f)))
                .collect();
            let max_h = glyphs.iter().map(|(_, r)| r.height).max().unwrap_or(sample_h);
            if max_h <= canvas_h {
                chosen = Some((glyphs, digit_slot, colon_slot, max_h));
                break;
            }
        }
        if px <= 14 {
            break;
        }
        px = px.saturating_sub(2).max(14);
    }

    let Some((glyphs, digit_slot, colon_slot, line_h)) = chosen else {
        return draw_small_clock(
            buf, cols, area_rows, time_str, dim_colon, palette, mode, light_bg,
        );
    };

    let total_w: usize = glyphs
        .iter()
        .map(|(c, _)| if *c == ':' { colon_slot } else { digit_slot })
        .sum();
    let start_x = canvas_w.saturating_sub(total_w) / 2;
    let start_y = canvas_h.saturating_sub(line_h) / 2;

    // 0 = empty, 1 = dim colon, 2 = active digit.
    let mut canvas = vec![0u8; canvas_w * canvas_h];
    let mut cursor_x = start_x;
    for (ch, raster) in &glyphs {
        let slot = if *ch == ':' { colon_slot } else { digit_slot };
        let pad_x = slot.saturating_sub(raster.width) / 2;
        let pad_y = line_h.saturating_sub(raster.height) / 2;
        let val = if *ch == ':' && dim_colon { 1u8 } else { 2u8 };
        for ry in 0..raster.height {
            let py = start_y + pad_y + ry;
            if py >= canvas_h {
                continue;
            }
            for rx in 0..raster.width {
                if !raster.mask[ry * raster.width + rx] {
                    continue;
                }
                let px = cursor_x + pad_x + rx;
                if px < canvas_w {
                    canvas[py * canvas_w + px] = val;
                }
            }
        }
        cursor_x += slot;
    }

    let min_col = start_x / 2;
    let span_cols = total_w.div_ceil(2).max(1);
    flush_clock_braille(
        buf,
        &canvas,
        cols,
        area_rows,
        min_col,
        span_cols,
        palette,
        mode,
        light_bg,
    );

    (start_y + line_h).div_ceil(4)
}

#[allow(clippy::too_many_arguments)]
fn flush_clock_braille(
    buf: &mut String,
    canvas: &[u8],
    cols: usize,
    area_rows: usize,
    min_col: usize,
    span_cols: usize,
    palette: Option<&Palette>,
    mode: ColorMode,
    light_bg: bool,
) {
    let canvas_w = cols * 2;
    let dim_fg = resolve_dim_fg(mode, light_bg);
    let primary_fg = resolve_primary_fg(mode);

    for row in 0..area_rows {
        let py_base = row * 4;
        let mut col = 0usize;
        while col < cols {
            let (bits, _) = sample_braille(canvas, canvas_w, col * 2, py_base);
            if bits == 0 {
                col += 1;
                continue;
            }
            let _ = write!(buf, "\x1b[{};{}H", row + 1, col + 1);
            let mut prev_key: Option<(u8, u8, u8, u8)> = None;
            while col < cols {
                let (b, state) = sample_braille(canvas, canvas_w, col * 2, py_base);
                if b == 0 {
                    break;
                }
                if state == 1 {
                    let key = (1, 0, 0, 0);
                    if prev_key != Some(key) {
                        buf.push_str("\x1b[0m");
                        buf.push_str(dim_fg);
                        prev_key = Some(key);
                    }
                } else if let Some(pal) = palette {
                    let t = (col.saturating_sub(min_col) as f32 / span_cols as f32).clamp(0.0, 1.0);
                    let rgb = pal.sample_for_bg(0.25 + 0.72 * t, light_bg);
                    let key = (2, rgb.0, rgb.1, rgb.2);
                    if prev_key != Some(key) {
                        write_rgb_bold(buf, rgb, mode);
                        prev_key = Some(key);
                    }
                } else {
                    let key = (3, 0, 0, 0);
                    if prev_key != Some(key) {
                        buf.push_str("\x1b[0m");
                        buf.push_str(primary_fg);
                        prev_key = Some(key);
                    }
                }
                buf.push(char::from_u32(0x2800 + b as u32).unwrap_or(' '));
                col += 1;
            }
            buf.push_str("\x1b[0m");
        }
    }
}

#[inline]
fn sample_braille(canvas: &[u8], canvas_w: usize, px_base: usize, py_base: usize) -> (u8, u8) {
    let mut bits = 0u8;
    let mut has_active = false;
    for dx in 0..2 {
        let px = px_base + dx;
        for dy in 0..4 {
            let v = canvas[(py_base + dy) * canvas_w + px];
            if v != 0 {
                bits |= BRAILLE_BITS[dx][dy];
                if v == 2 {
                    has_active = true;
                }
            }
        }
    }
    (bits, if has_active { 2 } else { 1 })
}

#[allow(clippy::too_many_arguments)]
fn draw_pixel_clock(
    buf: &mut String,
    cols: usize,
    area_rows: usize,
    time_str: &str,
    dim_colon: bool,
    palette: Option<&Palette>,
    mode: ColorMode,
    light_bg: bool,
) -> usize {
    let chars: Vec<char> = time_str.chars().collect();
    let px_h = area_rows * 2;
    let scale = if chars.len() * (GLYPH_W + 1) * 2 <= cols.saturating_sub(2) && GLYPH_H * 2 <= px_h
    {
        2
    } else if chars.len() * (GLYPH_W + 1) <= cols.saturating_sub(2) && GLYPH_H <= px_h {
        1
    } else {
        return draw_small_clock(
            buf, cols, area_rows, time_str, dim_colon, palette, mode, light_bg,
        );
    };

    let total_w = (chars.len() * (GLYPH_W + 1) - 1) * scale;
    let total_h = GLYPH_H * scale;
    let start_x = cols.saturating_sub(total_w) / 2;
    let start_y = px_h.saturating_sub(total_h) / 2;

    let mut canvas = vec![0u8; cols * px_h];
    for (ci, &ch) in chars.iter().enumerate() {
        let bits = font::glyph(ch);
        let val = if ch == ':' && dim_colon { 1u8 } else { 2u8 };
        let base_x = start_x + ci * (GLYPH_W + 1) * scale;
        for (gy, &row_bits) in bits.iter().enumerate() {
            for gx in 0..GLYPH_W {
                if (row_bits >> (GLYPH_W - 1 - gx)) & 1 == 0 {
                    continue;
                }
                for sy in 0..scale {
                    let py = start_y + gy * scale + sy;
                    if py >= px_h {
                        continue;
                    }
                    for sx in 0..scale {
                        let px = base_x + gx * scale + sx;
                        if px < cols {
                            canvas[py * cols + px] = val;
                        }
                    }
                }
            }
        }
    }

    let dim_fg = resolve_dim_fg(mode, light_bg);
    let primary_fg = resolve_primary_fg(mode);

    for row in 0..area_rows {
        let py0 = row * 2;
        let py1 = py0 + 1;
        let mut x = 0usize;
        while x < cols {
            let t = canvas[py0 * cols + x];
            let b = canvas[py1 * cols + x];
            if t == 0 && b == 0 {
                x += 1;
                continue;
            }
            let _ = write!(buf, "\x1b[{};{}H", row + 1, x + 1);
            while x < cols {
                let t = canvas[py0 * cols + x];
                let b = canvas[py1 * cols + x];
                if t == 0 && b == 0 {
                    break;
                }
                let state = t.max(b);
                if state == 1 {
                    buf.push_str("\x1b[0m");
                    buf.push_str(dim_fg);
                } else if let Some(pal) = palette {
                    let frac = (x.saturating_sub(start_x) as f32 / total_w.max(1) as f32)
                        .clamp(0.0, 1.0);
                    write_rgb_bold(buf, pal.sample_for_bg(0.25 + 0.72 * frac, light_bg), mode);
                } else {
                    buf.push_str("\x1b[0m");
                    buf.push_str(primary_fg);
                }
                let glyph = match (t != 0, b != 0) {
                    (true, true) => '█',
                    (true, false) => '▀',
                    (false, true) => '▄',
                    (false, false) => ' ',
                };
                buf.push(glyph);
                x += 1;
            }
            buf.push_str("\x1b[0m");
        }
    }

    (start_y + total_h).div_ceil(2)
}

#[allow(clippy::too_many_arguments)]
fn draw_small_clock(
    buf: &mut String,
    cols: usize,
    area_rows: usize,
    time_str: &str,
    dim_colon: bool,
    palette: Option<&Palette>,
    mode: ColorMode,
    light_bg: bool,
) -> usize {
    let row = area_rows / 2;
    let len = time_str.chars().count();
    let col = cols.saturating_sub(len) / 2;
    let dim_fg = resolve_dim_fg(mode, light_bg);
    let primary_fg = resolve_primary_fg(mode);
    let _ = write!(buf, "\x1b[{};{}H", row + 1, col + 1);
    for (i, ch) in time_str.chars().enumerate() {
        if ch == ':' && dim_colon {
            buf.push_str("\x1b[0m");
            buf.push_str(dim_fg);
        } else if let Some(pal) = palette {
            let t = i as f32 / len.max(1) as f32;
            write_rgb_bold(buf, pal.sample_for_bg(0.25 + 0.72 * t, light_bg), mode);
        } else {
            buf.push_str("\x1b[0m");
            buf.push_str(primary_fg);
        }
        buf.push(ch);
    }
    buf.push_str("\x1b[0m");
    row + 1
}

fn write_rgb_bold(buf: &mut String, rgb: (u8, u8, u8), mode: ColorMode) {
    match mode {
        ColorMode::Mono => buf.push_str("\x1b[0;1m"),
        ColorMode::Truecolor | ColorMode::Auto => {
            let _ = write!(buf, "\x1b[0;1;38;2;{};{};{}m", rgb.0, rgb.1, rgb.2);
        }
        ColorMode::Ansi256 => {
            let idx = rgb_to_ansi256(rgb.0, rgb.1, rgb.2);
            let _ = write!(buf, "\x1b[0;1;38;5;{idx}m");
        }
        ColorMode::Ansi16 => {
            let idx = rgb_to_ansi16(rgb.0, rgb.1, rgb.2);
            let code = if idx < 8 { 30 + idx } else { 90 + (idx - 8) };
            let _ = write!(buf, "\x1b[0;1;{code}m");
        }
    }
}

fn resolve_primary_fg(_mode: ColorMode) -> &'static str {
    "\x1b[1m"
}

fn resolve_dim_fg(mode: ColorMode, light_bg: bool) -> &'static str {
    if !light_bg {
        return "\x1b[2m";
    }
    match mode {
        ColorMode::Truecolor | ColorMode::Auto => "\x1b[38;2;122;112;116m",
        ColorMode::Ansi256 => "\x1b[38;5;243m",
        ColorMode::Ansi16 => "\x1b[90m",
        ColorMode::Mono => "\x1b[2m",
    }
}

// Read local UTC offset from system date to avoid pulling chrono/libc.
fn query_local_utc_offset() -> i64 {
    let Ok(out) = Command::new("date").arg("+%z").output() else {
        return 0;
    };
    if !out.status.success() {
        return 0;
    }
    let s = String::from_utf8_lossy(&out.stdout);
    let s = s.trim();
    if s.len() < 5 {
        return 0;
    }
    let sign = match s.as_bytes()[0] {
        b'+' => 1i64,
        b'-' => -1i64,
        _ => return 0,
    };
    let hours: i64 = s[1..3].parse().unwrap_or(0);
    let mins: i64 = s[3..5].parse().unwrap_or(0);
    sign * (hours * 3600 + mins * 60)
}

fn now_local(utc_offset_secs: i64) -> LocalDateTime {
    let dur = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let total_secs = dur.as_secs() as i64 + utc_offset_secs;
    let day_secs = total_secs.rem_euclid(86_400) as u32;
    let days = total_secs.div_euclid(86_400);

    let (year, month, day) = civil_from_days(days);
    // 1970-01-01 was a Thursday (index 3 with Monday = 0).
    let weekday = (days + 3).rem_euclid(7) as usize;

    LocalDateTime {
        year,
        month,
        day,
        weekday,
        hour: day_secs / 3600,
        minute: (day_secs % 3600) / 60,
        second: day_secs % 60,
        half_sec: dur.subsec_millis() >= 500,
    }
}

// Howard Hinnant's algorithm for converting days since 1970-01-01 to a Gregorian date.
fn civil_from_days(z: i64) -> (i32, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + if m <= 2 { 1 } else { 0 };
    (year as i32, m as u32, d as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_light_bg_uses_readable_dim_and_native_bold() {
        assert_eq!(resolve_primary_fg(ColorMode::Truecolor), "\x1b[1m");
        assert_eq!(
            resolve_dim_fg(ColorMode::Truecolor, true),
            "\x1b[38;2;122;112;116m"
        );
        assert_eq!(resolve_dim_fg(ColorMode::Truecolor, false), "\x1b[2m");
    }

    #[test]
    fn draw_clock_on_light_bg_avoids_white_washout() {
        let dt = LocalDateTime {
            year: 2026,
            month: 12,
            day: 15,
            weekday: 1,
            hour: 12,
            minute: 34,
            second: 56,
            half_sec: true,
        };
        let fire = Palette::from_theme("fire").expect("fire");
        let mut out = Vec::new();
        let mut buf = String::new();
        draw_clock(
            &mut out,
            &mut buf,
            80,
            24,
            &dt,
            true,
            true,
            false,
            true,
            Some(&fire),
            ColorMode::Truecolor,
            true,
            None,
        )
        .expect("draw_clock");
        let s = String::from_utf8(out).expect("utf8");
        assert!(!s.contains("255;255;255"));
        assert!(!s.contains("\x1b[97m"));
        assert!(s.contains("\x1b[38;2;122;112;116m"));
    }
}
