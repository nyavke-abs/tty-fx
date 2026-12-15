use std::f32::consts::TAU;
use std::fmt::Write as _;
use std::io::{self, Read, Write};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use crossterm::terminal;

use crate::palette::Palette;
use crate::render::{ColorMode, rgb_to_ansi16, rgb_to_ansi256};

const SAMPLE_RATE: f32 = 44_100.0;
const FFT_SIZE: usize = 2048;
const RING_CAP: usize = 4096;
const SUB_BLOCKS: [char; 9] = [' ', '▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
const BRAILLE_UP: [char; 5] = [' ', '⣀', '⣤', '⣶', '⣿'];
const BRAILLE_DOWN: [char; 5] = [' ', '⠉', '⠛', '⠿', '⣿'];

pub struct AudioOptions {
    pub source: Option<String>,
    pub color: bool,
    pub color_mode: ColorMode,
    pub palette: Option<Palette>,
    pub fps: u32,
    pub light_bg: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum VizStyle {
    Dots,
    Thin,
    Mirror,
    Blocks,
}

impl VizStyle {
    fn next(self) -> Self {
        match self {
            Self::Dots => Self::Thin,
            Self::Thin => Self::Mirror,
            Self::Mirror => Self::Blocks,
            Self::Blocks => Self::Dots,
        }
    }

    fn bar_geometry(self, cols: usize) -> (usize, usize, usize) {
        let (bar_w, gap) = match self {
            Self::Dots | Self::Blocks => (2usize, 1usize),
            Self::Thin | Self::Mirror => (1usize, 1usize),
        };
        let step = bar_w + gap;
        let count = ((cols + gap) / step).max(1);
        (count, bar_w, gap)
    }
}

struct SampleRing {
    buf: Vec<f32>,
    pos: usize,
}

impl SampleRing {
    fn new() -> Self {
        Self {
            buf: vec![0.0; RING_CAP],
            pos: 0,
        }
    }

    fn push_s16le(&mut self, bytes: &[u8]) {
        for chunk in bytes.chunks_exact(2) {
            let sample = i16::from_le_bytes([chunk[0], chunk[1]]) as f32 / 32768.0;
            self.buf[self.pos] = sample;
            self.pos = (self.pos + 1) % RING_CAP;
        }
    }

    fn copy_latest(&self, out: &mut [f32]) {
        let n = out.len().min(RING_CAP);
        let start = (self.pos + RING_CAP - n) % RING_CAP;
        for (i, dst) in out.iter_mut().take(n).enumerate() {
            *dst = self.buf[(start + i) % RING_CAP];
        }
    }
}

struct AudioCapture {
    ring: Arc<Mutex<SampleRing>>,
    stop: Arc<AtomicBool>,
    child: Child,
    reader: Option<JoinHandle<()>>,
}

impl AudioCapture {
    fn start(explicit_source: Option<&str>) -> Result<Self, String> {
        let mut child = spawn_audio_source(explicit_source)?;
        let Some(mut stdout) = child.stdout.take() else {
            let _ = child.kill();
            let _ = child.wait();
            return Err("failed to open audio stream".to_string());
        };

        let ring = Arc::new(Mutex::new(SampleRing::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let ring_bg = Arc::clone(&ring);
        let stop_bg = Arc::clone(&stop);

        let reader = thread::spawn(move || {
            let mut raw = [0u8; 2048];
            let mut leftover: Option<u8> = None;
            let mut aligned = Vec::with_capacity(2050);

            while !stop_bg.load(Ordering::Relaxed) {
                match stdout.read(&mut raw) {
                    Ok(0) => break,
                    Ok(n) => {
                        aligned.clear();
                        if let Some(b) = leftover.take() {
                            aligned.push(b);
                        }
                        aligned.extend_from_slice(&raw[..n]);
                        if aligned.len() % 2 == 1 {
                            leftover = aligned.pop();
                        }
                        if let Ok(mut guard) = ring_bg.lock() {
                            guard.push_s16le(&aligned);
                        }
                    }
                    Err(ref e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
            }
        });

        Ok(Self {
            ring,
            stop,
            child,
            reader: Some(reader),
        })
    }

    fn read_window(&self, out: &mut [f32]) {
        if let Ok(guard) = self.ring.lock() {
            guard.copy_latest(out);
        }
    }
}

impl Drop for AudioCapture {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(handle) = self.reader.take() {
            let _ = handle.join();
        }
    }
}

fn spawn_audio_source(explicit_source: Option<&str>) -> Result<Child, String> {
    if let Some(src) = explicit_source {
        if let Ok(child) = spawn_parec(Some(src)) {
            return Ok(child);
        }
        if let Ok(child) = spawn_pw_record(Some(src)) {
            return Ok(child);
        }
        return Err(format!("failed to open audio source '{src}'"));
    }

    // Try native PipeWire first (automatically follows sink changes), then PulseAudio.
    if let Ok(child) = spawn_pw_record(None) {
        return Ok(child);
    }

    let monitor = detect_pulse_monitor();
    if let Ok(child) = spawn_parec(monitor.as_deref()) {
        return Ok(child);
    }

    Err("failed to capture system audio: requires PipeWire (pw-record) or PulseAudio (parec)".to_string())
}

fn spawn_pw_record(target: Option<&str>) -> Result<Child, String> {
    let mut cmd = Command::new("pw-record");
    cmd.args([
        "--raw",
        "--latency=20ms",
        "--rate=44100",
        "--channels=1",
        "--format=s16",
    ]);
    if let Some(t) = target {
        cmd.args(["--target", t]);
    } else {
        cmd.args(["-P", "{ stream.capture.sink=true }"]);
    }
    cmd.arg("-")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());

    let mut child = cmd.spawn().map_err(|e| e.to_string())?;
    thread::sleep(Duration::from_millis(90));
    match child.try_wait() {
        Ok(Some(_)) => Err("pw-record exited immediately".to_string()),
        Ok(None) => Ok(child),
        Err(e) => Err(e.to_string()),
    }
}

fn spawn_parec(device: Option<&str>) -> Result<Child, String> {
    let mut cmd = Command::new("parec");
    cmd.args([
        "--raw",
        "--format=s16le",
        "--rate=44100",
        "--channels=1",
        "--latency-msec=20",
    ]);
    if let Some(dev) = device {
        cmd.args(["-d", dev]);
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());

    let mut child = cmd.spawn().map_err(|e| e.to_string())?;
    thread::sleep(Duration::from_millis(90));
    match child.try_wait() {
        Ok(Some(_)) => Err("parec exited immediately".to_string()),
        Ok(None) => Ok(child),
        Err(e) => Err(e.to_string()),
    }
}

fn detect_pulse_monitor() -> Option<String> {
    if let Ok(out) = Command::new("pactl").arg("get-default-sink").output() {
        if out.status.success() {
            let sink = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !sink.is_empty() {
                return Some(format!("{sink}.monitor"));
            }
        }
    }
    if let Ok(out) = Command::new("pactl").args(["list", "short", "sources"]).output() {
        if out.status.success() {
            let text = String::from_utf8_lossy(&out.stdout);
            for line in text.lines() {
                if let Some(name) = line.split_whitespace().nth(1) {
                    if name.ends_with(".monitor") {
                        return Some(name.to_string());
                    }
                }
            }
        }
    }
    None
}

struct Spectrum {
    hann: Vec<f32>,
    pcm: Vec<f32>,
    re: Vec<f32>,
    im: Vec<f32>,
    mags: Vec<f32>,
    raw_bars: Vec<f32>,
    smooth_bars: Vec<f32>,
    bars: Vec<f32>,
    vel: Vec<f32>,
    auto_sens: f32,
}

impl Spectrum {
    fn new(bar_count: usize) -> Self {
        let hann = (0..FFT_SIZE)
            .map(|i| 0.5 * (1.0 - (TAU * i as f32 / (FFT_SIZE - 1) as f32).cos()))
            .collect();
        Self {
            hann,
            pcm: vec![0.0; FFT_SIZE],
            re: vec![0.0; FFT_SIZE],
            im: vec![0.0; FFT_SIZE],
            mags: vec![0.0; FFT_SIZE / 2],
            raw_bars: vec![0.0; bar_count],
            smooth_bars: vec![0.0; bar_count],
            bars: vec![0.0; bar_count],
            vel: vec![0.0; bar_count],
            auto_sens: 2.2,
        }
    }

    fn resize(&mut self, bar_count: usize) {
        if self.bars.len() == bar_count {
            return;
        }
        self.raw_bars.resize(bar_count, 0.0);
        self.smooth_bars.resize(bar_count, 0.0);
        self.bars.resize(bar_count, 0.0);
        self.vel.resize(bar_count, 0.0);
    }

    fn update(&mut self, capture: &AudioCapture, dt: f32, user_gain: f32) {
        capture.read_window(&mut self.pcm);

        let mut energy = 0.0f32;
        for i in 0..FFT_SIZE {
            let s = self.pcm[i];
            energy += s * s;
            self.re[i] = s * self.hann[i];
            self.im[i] = 0.0;
        }
        let rms = (energy / FFT_SIZE as f32).sqrt();

        let n_bars = self.bars.len().max(1);
        if rms < 0.0008 {
            self.raw_bars.fill(0.0);
        } else {
            fft_radix2(&mut self.re, &mut self.im);
            let scale = 2.0 / FFT_SIZE as f32;
            for i in 0..(FFT_SIZE / 2) {
                self.mags[i] = (self.re[i] * self.re[i] + self.im[i] * self.im[i]).sqrt() * scale;
            }

            let min_freq = 50.0f32;
            let max_freq = 14_000.0f32;
            let freq_ratio = max_freq / min_freq;
            let bin_hz = SAMPLE_RATE / FFT_SIZE as f32;
            let max_bin = (FFT_SIZE / 2 - 1) as f32;

            for b in 0..n_bars {
                let f0 = min_freq * freq_ratio.powf(b as f32 / n_bars as f32);
                let f1 = min_freq * freq_ratio.powf((b + 1) as f32 / n_bars as f32);
                let pos0 = (f0 / bin_hz).clamp(1.0, max_bin);
                let pos1 = (f1 / bin_hz).clamp(pos0, max_bin);
                let i0 = pos0.floor() as usize;
                let i1 = pos1.ceil() as usize;

                let band_val = if i1 <= i0 + 1 {
                    let frac = pos0 - i0 as f32;
                    let a = self.mags[i0];
                    let c = self.mags[(i0 + 1).min(FFT_SIZE / 2 - 1)];
                    a + (c - a) * frac
                } else {
                    let mut sum = 0.0f32;
                    let mut peak = 0.0f32;
                    let count = (i1 - i0) as f32;
                    for &m in &self.mags[i0..i1] {
                        sum += m;
                        if m > peak {
                            peak = m;
                        }
                    }
                    0.55 * (sum / count) + 0.45 * peak
                };

                // Compensate for high-frequency roll-off in typical music so the right side stays lively.
                let t = b as f32 / n_bars.max(1) as f32;
                let eq = 1.0 + 0.75 * t.powf(1.25);
                self.raw_bars[b] = (band_val * eq).powf(0.66);
            }
        }

        // Mild neighbor smoothing reduces isolated single-bin spikes.
        for i in 0..n_bars {
            let left = if i > 0 { self.raw_bars[i - 1] } else { self.raw_bars[i] };
            let right = if i + 1 < n_bars {
                self.raw_bars[i + 1]
            } else {
                self.raw_bars[i]
            };
            self.smooth_bars[i] = 0.84 * self.raw_bars[i] + 0.08 * (left + right);
        }

        let peak = self.smooth_bars.iter().copied().fold(0.0f32, f32::max);
        let scaled_peak = peak * self.auto_sens * user_gain;
        if scaled_peak > 1.02 {
            self.auto_sens = (self.auto_sens * 0.92).max(0.25);
        } else if peak > 0.012 && scaled_peak < 0.72 {
            self.auto_sens = (self.auto_sens * 1.012).min(24.0);
        }

        let gain = self.auto_sens * user_gain;
        let gravity = 5.4f32;
        for i in 0..n_bars {
            let target = (self.smooth_bars[i] * gain).clamp(0.0, 1.0);
            if target >= self.bars[i] {
                self.bars[i] = self.bars[i] * 0.28 + target * 0.72;
                self.vel[i] = 0.0;
            } else {
                self.vel[i] += gravity * dt;
                self.bars[i] = (self.bars[i] - self.vel[i] * dt).max(target).max(0.0);
            }
        }
    }
}

fn fft_radix2(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    let mut j = 0usize;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }

    let mut len = 2usize;
    while len <= n {
        let half = len / 2;
        let angle = -TAU / len as f32;
        let wlen_re = angle.cos();
        let wlen_im = angle.sin();
        let mut start = 0usize;
        while start < n {
            let mut w_re = 1.0f32;
            let mut w_im = 0.0f32;
            for k in 0..half {
                let u_re = re[start + k];
                let u_im = im[start + k];
                let v_re = re[start + k + half] * w_re - im[start + k + half] * w_im;
                let v_im = re[start + k + half] * w_im + im[start + k + half] * w_re;
                re[start + k] = u_re + v_re;
                im[start + k] = u_im + v_im;
                re[start + k + half] = u_re - v_re;
                im[start + k + half] = u_im - v_im;
                let next_re = w_re * wlen_re - w_im * wlen_im;
                w_im = w_re * wlen_im + w_im * wlen_re;
                w_re = next_re;
            }
            start += len;
        }
        len <<= 1;
    }
}

pub fn run(mut opts: AudioOptions) -> Result<(), String> {
    let capture = AudioCapture::start(opts.source.as_deref())?;
    let _guard = crate::TerminalGuard::enter()?;
    let mut stdout = io::stdout().lock();

    let (cols0, rows0) = terminal::size().unwrap_or((80, 24));
    let mut cols = cols0 as usize;
    let mut rows = rows0 as usize;
    let mut style = VizStyle::Dots;
    let (bar_count0, _, _) = style.bar_geometry(cols);
    let mut spectrum = Spectrum::new(bar_count0);
    let mut user_gain = 1.0f32;
    let mut paused = false;
    let mut out_buf = String::with_capacity(cols * rows * 12);

    let frame_time = Duration::from_secs_f64(1.0 / opts.fps.clamp(1, 120) as f64);
    let mut last_tick = Instant::now();
    let light_default_palette = Palette::light_neutral();

    loop {
        let loop_start = Instant::now();
        let (nc, nr) = terminal::size().unwrap_or((80, 24));
        if nc as usize != cols || nr as usize != rows {
            cols = nc as usize;
            rows = nr as usize;
        }

        let mut quit = false;
        while event::poll(Duration::ZERO).unwrap_or(false) {
            match event::read() {
                Ok(Event::Resize(w, h)) => {
                    cols = w as usize;
                    rows = h as usize;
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
                    KeyCode::Char('m') => style = style.next(),
                    KeyCode::Char('+') | KeyCode::Char('=') | KeyCode::Up => {
                        user_gain = (user_gain * 1.15).min(6.0);
                    }
                    KeyCode::Char('-') | KeyCode::Down => {
                        user_gain = (user_gain / 1.15).max(0.2);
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
        let dt = now.duration_since(last_tick).as_secs_f32().clamp(0.001, 0.1);
        last_tick = now;

        let (bar_count, bar_w, gap) = style.bar_geometry(cols);
        spectrum.resize(bar_count);
        if !paused {
            spectrum.update(&capture, dt, user_gain);
        }

        let color_mode = opts.color_mode.resolve(opts.color);
        let active_palette = opts.palette.as_ref().or(if opts.light_bg {
            Some(&light_default_palette)
        } else {
            None
        });
        draw_bars(
            &mut stdout,
            &mut out_buf,
            cols,
            rows,
            &spectrum.bars,
            bar_w,
            gap,
            style,
            active_palette,
            color_mode,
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

#[allow(clippy::too_many_arguments)]
fn draw_bars<W: Write>(
    writer: &mut W,
    buf: &mut String,
    cols: usize,
    rows: usize,
    bars: &[f32],
    bar_w: usize,
    gap: usize,
    style: VizStyle,
    palette: Option<&Palette>,
    mode: ColorMode,
    light_bg: bool,
) -> io::Result<()> {
    buf.clear();
    buf.push_str("\x1b[?2026h\x1b[0m\x1b[2J");

    if rows == 0 || cols == 0 || bars.is_empty() {
        buf.push_str("\x1b[0m\x1b[?2026l");
        writer.write_all(buf.as_bytes())?;
        return writer.flush();
    }

    let step = bar_w + gap;
    let total_w = bars.len() * step - gap;
    let left_pad = cols.saturating_sub(total_w) / 2;

    match style {
        VizStyle::Mirror => draw_mirror_braille(
            buf, cols, rows, bars, left_pad, bar_w, step, palette, mode, light_bg,
        ),
        VizStyle::Blocks => draw_vertical_bars(
            buf,
            cols,
            rows,
            bars,
            left_pad,
            bar_w,
            step,
            palette,
            mode,
            light_bg,
            &SUB_BLOCKS,
        ),
        VizStyle::Dots | VizStyle::Thin => draw_vertical_bars(
            buf,
            cols,
            rows,
            bars,
            left_pad,
            bar_w,
            step,
            palette,
            mode,
            light_bg,
            &BRAILLE_UP,
        ),
    }

    buf.push_str("\x1b[0m\x1b[?2026l");
    writer.write_all(buf.as_bytes())?;
    writer.flush()
}

#[allow(clippy::too_many_arguments)]
fn draw_vertical_bars(
    buf: &mut String,
    cols: usize,
    rows: usize,
    bars: &[f32],
    left_pad: usize,
    bar_w: usize,
    step: usize,
    palette: Option<&Palette>,
    mode: ColorMode,
    light_bg: bool,
    ramp: &[char],
) {
    let levels = ramp.len().saturating_sub(1).max(1);
    let max_sub = rows * levels;
    for row in 0..rows {
        let row_from_bottom = rows - 1 - row;
        let row_base = row_from_bottom * levels;
        let grad_t = if rows > 1 {
            row_from_bottom as f32 / (rows - 1) as f32
        } else {
            0.5
        };

        let mut row_has_ink = false;
        for &v in bars {
            if (v * max_sub as f32).round() as usize > row_base {
                row_has_ink = true;
                break;
            }
        }
        if !row_has_ink {
            continue;
        }

        let _ = write!(buf, "\x1b[{};1H", row + 1);
        write_row_color(buf, palette, grad_t, mode, light_bg);

        let mut cur_x = 0usize;
        for (i, &v) in bars.iter().enumerate() {
            let sub = (v * max_sub as f32).round() as usize;
            if sub <= row_base {
                continue;
            }
            let level = (sub - row_base).min(levels);
            let ch = ramp[level];
            let x0 = left_pad + i * step;
            if x0 >= cols {
                break;
            }
            if x0 > cur_x {
                let _ = write!(buf, "\x1b[{};{}H", row + 1, x0 + 1);
            }
            let draw_w = bar_w.min(cols - x0);
            for _ in 0..draw_w {
                buf.push(ch);
            }
            cur_x = x0 + draw_w;
        }
        buf.push_str("\x1b[0m");
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_mirror_braille(
    buf: &mut String,
    cols: usize,
    rows: usize,
    bars: &[f32],
    left_pad: usize,
    bar_w: usize,
    step: usize,
    palette: Option<&Palette>,
    mode: ColorMode,
    light_bg: bool,
) {
    let half = (rows / 2).max(1);
    let levels = BRAILLE_UP.len() - 1;
    let max_sub = half * levels;

    for row in 0..rows {
        let is_top = row < half;
        let dist = if is_top {
            half - 1 - row
        } else {
            row - half
        };
        let row_base = dist * levels;
        let grad_t = (dist as f32 / half.max(1) as f32).clamp(0.0, 1.0);

        let mut row_has_ink = false;
        for &v in bars {
            if (v * max_sub as f32).round() as usize > row_base {
                row_has_ink = true;
                break;
            }
        }
        if !row_has_ink {
            continue;
        }

        let _ = write!(buf, "\x1b[{};1H", row + 1);
        write_row_color(buf, palette, grad_t, mode, light_bg);

        let mut cur_x = 0usize;
        for (i, &v) in bars.iter().enumerate() {
            let sub = (v * max_sub as f32).round() as usize;
            if sub <= row_base {
                continue;
            }
            let level = (sub - row_base).min(levels);
            let ch = if is_top {
                BRAILLE_UP[level]
            } else {
                BRAILLE_DOWN[level]
            };
            let x0 = left_pad + i * step;
            if x0 >= cols {
                break;
            }
            if x0 > cur_x {
                let _ = write!(buf, "\x1b[{};{}H", row + 1, x0 + 1);
            }
            let draw_w = bar_w.min(cols - x0);
            for _ in 0..draw_w {
                buf.push(ch);
            }
            cur_x = x0 + draw_w;
        }
        buf.push_str("\x1b[0m");
    }
}

fn write_row_color(
    buf: &mut String,
    palette: Option<&Palette>,
    t: f32,
    mode: ColorMode,
    light_bg: bool,
) {
    if mode == ColorMode::Mono {
        return;
    }
    let Some(pal) = palette else {
        return;
    };
    let (r, g, b) = pal.sample_for_bg(0.15 + 0.85 * t, light_bg);
    match mode {
        ColorMode::Truecolor | ColorMode::Auto => {
            let _ = write!(buf, "\x1b[38;2;{r};{g};{b}m");
        }
        ColorMode::Ansi256 => {
            let idx = rgb_to_ansi256(r, g, b);
            let _ = write!(buf, "\x1b[38;5;{idx}m");
        }
        ColorMode::Ansi16 => {
            let idx = rgb_to_ansi16(r, g, b);
            let code = if idx < 8 { 30 + idx } else { 90 + (idx - 8) };
            let _ = write!(buf, "\x1b[{code}m");
        }
        ColorMode::Mono => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_row_color_adapts_bright_themes_on_light_bg() {
        let fire = Palette::from_theme("fire").expect("fire theme");
        let mut buf = String::new();
        write_row_color(&mut buf, Some(&fire), 1.0, ColorMode::Truecolor, true);
        assert!(buf.starts_with("\x1b[38;2;"));
        assert!(!buf.contains("255;255;255"), "peak fire bar should not be white on light bg");
    }

    #[test]
    fn light_neutral_audio_bars_emit_dark_ink_contrast() {
        let pal = Palette::light_neutral();
        let mut out = Vec::new();
        let mut buf = String::new();
        draw_bars(
            &mut out,
            &mut buf,
            16,
            6,
            &[0.3, 0.8, 1.0],
            2,
            1,
            VizStyle::Dots,
            Some(&pal),
            ColorMode::Truecolor,
            true,
        )
        .expect("draw_bars");
        let s = String::from_utf8(out).expect("utf8");
        assert!(s.contains("\x1b[38;2;24;18;22m"));
    }

    #[test]
    fn mono_mode_emits_no_color_escapes() {
        let pal = Palette::light_neutral();
        let mut buf = String::new();
        write_row_color(&mut buf, Some(&pal), 0.7, ColorMode::Mono, true);
        assert!(buf.is_empty());
    }
}
