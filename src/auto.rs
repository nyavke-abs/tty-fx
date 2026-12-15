use std::env;

use crate::frame::{Frame, rgb_luma};
use crate::palette::Palette;
use crate::render::Charset;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TermTheme {
    Dark,
    Light,
}

impl TermTheme {
    pub fn is_light(self) -> bool {
        matches!(self, Self::Light)
    }
}

pub fn detect_term_theme() -> TermTheme {
    #[cfg(unix)]
    if let Some((r, g, b)) = tty_query::query_osc11_bg() {
        return theme_from_rgb(r, g, b);
    }

    if let Ok(val) = env::var("COLORFGBG")
        && let Some(theme) = parse_colorfgbg(&val)
    {
        return theme;
    }

    TermTheme::Dark
}

pub fn theme_from_rgb(r: u8, g: u8, b: u8) -> TermTheme {
    if rgb_luma(r, g, b) > 0.52 {
        TermTheme::Light
    } else {
        TermTheme::Dark
    }
}

pub fn parse_colorfgbg(val: &str) -> Option<TermTheme> {
    let bg_str = val.rsplit(';').next()?.trim();
    if bg_str.is_empty() {
        return None;
    }
    let bg: u16 = bg_str.parse().ok()?;
    if bg >= 7 && bg != 8 {
        Some(TermTheme::Light)
    } else {
        Some(TermTheme::Dark)
    }
}

pub fn parse_osc11_rgb(input: &[u8]) -> Option<(u8, u8, u8)> {
    let text = std::str::from_utf8(input).ok()?;
    let after_11 = if let Some(pos) = text.find("]11;") {
        &text[pos + 4..]
    } else {
        let pos = text.find("rgb:")?;
        &text[pos..]
    };

    // Strip terminator (BEL or ST or control chars).
    let payload = after_11
        .split(['\x07', '\x1b', '\r', '\n'])
        .next()?
        .trim();

    if let Some(rgb_body) = payload.strip_prefix("rgb:") {
        let mut parts = rgb_body.split('/');
        let r = parse_hex_channel(parts.next()?)?;
        let g = parse_hex_channel(parts.next()?)?;
        let b = parse_hex_channel(parts.next()?)?;
        if parts.next().is_some() {
            return None;
        }
        return Some((r, g, b));
    }

    if let Some(hex) = payload.strip_prefix('#')
        && hex.len() == 6
    {
        let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
        let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
        let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
        return Some((r, g, b));
    }

    None
}

fn parse_hex_channel(s: &str) -> Option<u8> {
    let len = s.len();
    if !(1..=4).contains(&len) {
        return None;
    }
    let val = u32::from_str_radix(s, 16).ok()?;
    let max = (1u32 << (len * 4)) - 1;
    Some(((val * 255 + max / 2) / max) as u8)
}

#[cfg(unix)]
fn has_complete_osc11(buf: &[u8]) -> bool {
    let Some(start) = buf.windows(4).position(|w| w == b"]11;") else {
        return false;
    };
    let rest = &buf[start + 4..];
    rest.contains(&0x07) || rest.windows(2).any(|w| w == b"\x1b\\")
}

#[cfg(unix)]
mod tty_query {
    use std::ffi::{c_int, c_short, c_void};
    use std::io::{self, IsTerminal, Write};
    use std::os::unix::io::AsRawFd;
    use std::time::{Duration, Instant};

    use crossterm::terminal;

    #[cfg(target_os = "linux")]
    type Nfds = std::ffi::c_ulong;
    #[cfg(not(target_os = "linux"))]
    type Nfds = std::ffi::c_uint;

    #[repr(C)]
    struct PollFd {
        fd: c_int,
        events: c_short,
        revents: c_short,
    }

    const POLLIN: c_short = 0x0001;

    unsafe extern "C" {
        fn poll(fds: *mut PollFd, nfds: Nfds, timeout: c_int) -> c_int;
        fn read(fd: c_int, buf: *mut c_void, count: usize) -> isize;
    }

    pub fn query_osc11_bg() -> Option<(u8, u8, u8)> {
        if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
            return None;
        }
        if let Ok(term) = std::env::var("TERM") {
            let lower = term.to_ascii_lowercase();
            if lower.is_empty() || lower == "dumb" || lower == "linux" {
                return None;
            }
        }

        if terminal::enable_raw_mode().is_err() {
            return None;
        }
        struct RawGuard;
        impl Drop for RawGuard {
            fn drop(&mut self) {
                let _ = terminal::disable_raw_mode();
            }
        }
        let _raw = RawGuard;

        let mut stdout = io::stdout();
        if stdout.write_all(b"\x1b]11;?\x07").is_err() || stdout.flush().is_err() {
            return None;
        }

        let fd = io::stdin().as_raw_fd();
        let deadline = Instant::now() + Duration::from_millis(65);
        let mut buf = Vec::with_capacity(64);
        let mut tmp = [0u8; 64];

        while buf.len() < 256 {
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            let rem_ms = deadline
                .saturating_duration_since(now)
                .as_millis()
                .clamp(1, 65) as c_int;
            let mut pfd = PollFd {
                fd,
                events: POLLIN,
                revents: 0,
            };
            let ret = unsafe { poll(&mut pfd, 1 as Nfds, rem_ms) };
            if ret < 0 {
                if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                break;
            }
            if ret == 0 {
                break;
            }
            if (pfd.revents & POLLIN) != 0 {
                let n = unsafe { read(fd, tmp.as_mut_ptr().cast::<c_void>(), tmp.len()) };
                if n <= 0 {
                    break;
                }
                buf.extend_from_slice(&tmp[..n as usize]);
                if super::has_complete_osc11(&buf) {
                    break;
                }
            } else {
                break;
            }
        }

        drain_stdin(fd, Duration::from_millis(12));
        super::parse_osc11_rgb(&buf)
    }

    fn drain_stdin(fd: c_int, max_wait: Duration) {
        let deadline = Instant::now() + max_wait;
        let mut discard = [0u8; 64];
        let mut drained = 0usize;
        while drained < 256 && Instant::now() < deadline {
            let mut pfd = PollFd {
                fd,
                events: POLLIN,
                revents: 0,
            };
            let ret = unsafe { poll(&mut pfd, 1 as Nfds, 4) };
            if ret <= 0 || (pfd.revents & POLLIN) == 0 {
                break;
            }
            let n = unsafe { read(fd, discard.as_mut_ptr().cast::<c_void>(), discard.len()) };
            if n <= 0 {
                break;
            }
            drained += n as usize;
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaKind {
    LightLineart,
    DarkLineart,
    MonoPhoto,
    ColorMedia,
}

#[derive(Clone, Copy, Debug)]
#[allow(dead_code)]
pub struct MediaProfile {
    pub kind: MediaKind,
    pub mean_luma: f32,
    pub border_luma: f32,
    pub bright_ratio: f32,
    pub dark_ratio: f32,
    pub median_chroma: f32,
    pub p90_chroma: f32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AutoDecision {
    pub charset: Charset,
    pub invert: bool,
    pub color_enabled: bool,
}

#[cfg(test)]
pub fn profile_frame(frame: &Frame) -> MediaProfile {
    profile_frames(&[frame])
}

pub fn profile_frames(frames: &[&Frame]) -> MediaProfile {
    let mut luma_sum = 0.0f64;
    let mut border_sum = 0.0f64;
    let mut border_count = 0u64;
    let mut bright_count = 0u64;
    let mut dark_count = 0u64;
    let mut total_count = 0u64;
    let mut chromas: Vec<f32> = Vec::with_capacity(4096);

    for &frame in frames {
        if frame.width == 0 || frame.height == 0 {
            continue;
        }
        let (x0, y0, x1, y1) = frame
            .content_rect
            .unwrap_or((0, 0, frame.width, frame.height));
        let rw = x1.saturating_sub(x0);
        let rh = y1.saturating_sub(y0);
        if rw == 0 || rh == 0 {
            continue;
        }

        // Sample up to ~64x64 points per frame so even 4K frames analyze in <1ms.
        let step_x = (rw / 64).max(1);
        let step_y = (rh / 64).max(1);

        let mut y = y0;
        while y < y1 {
            let mut x = x0;
            while x < x1 {
                let (r, g, b) = frame.get(x, y);
                let luma = rgb_luma(r, g, b);
                let cmax = r.max(g).max(b);
                let cmin = r.min(g).min(b);
                let chroma = (cmax - cmin) as f32 / 255.0;

                luma_sum += luma as f64;
                if luma > 0.80 {
                    bright_count += 1;
                }
                if luma < 0.20 {
                    dark_count += 1;
                }
                chromas.push(chroma);
                total_count += 1;

                x += step_x;
            }
            y += step_y;
        }

        // Sample border pixels around the content rect.
        let b_step_x = (rw / 64).max(1);
        let b_step_y = (rh / 64).max(1);
        let mut bx = x0;
        while bx < x1 {
            let (r0, g0, b0) = frame.get(bx, y0);
            border_sum += rgb_luma(r0, g0, b0) as f64;
            border_count += 1;
            if y1 > y0 + 1 {
                let (r1, g1, b1) = frame.get(bx, y1 - 1);
                border_sum += rgb_luma(r1, g1, b1) as f64;
                border_count += 1;
            }
            bx += b_step_x;
        }
        let mut by = y0;
        while by < y1 {
            let (r0, g0, b0) = frame.get(x0, by);
            border_sum += rgb_luma(r0, g0, b0) as f64;
            border_count += 1;
            if x1 > x0 + 1 {
                let (r1, g1, b1) = frame.get(x1 - 1, by);
                border_sum += rgb_luma(r1, g1, b1) as f64;
                border_count += 1;
            }
            by += b_step_y;
        }
    }

    if total_count == 0 {
        return MediaProfile {
            kind: MediaKind::ColorMedia,
            mean_luma: 0.5,
            border_luma: 0.5,
            bright_ratio: 0.0,
            dark_ratio: 0.0,
            median_chroma: 0.0,
            p90_chroma: 0.0,
        };
    }

    chromas.sort_unstable_by(|a, b| a.total_cmp(b));
    let median_chroma = chromas[chromas.len() / 2];
    let p90_chroma = chromas[(chromas.len() * 9 / 10).min(chromas.len() - 1)];

    let mean_luma = (luma_sum / total_count as f64) as f32;
    let border_luma = if border_count > 0 {
        (border_sum / border_count as f64) as f32
    } else {
        mean_luma
    };
    let bright_ratio = bright_count as f32 / total_count as f32;
    let dark_ratio = dark_count as f32 / total_count as f32;

    let is_low_sat = p90_chroma < 0.10 && median_chroma < 0.06;

    let kind = if is_low_sat {
        if bright_ratio >= 0.55 && (border_luma >= 0.70 || mean_luma >= 0.70) {
            MediaKind::LightLineart
        } else if dark_ratio >= 0.55 && (border_luma <= 0.30 || mean_luma <= 0.30) {
            MediaKind::DarkLineart
        } else {
            MediaKind::MonoPhoto
        }
    } else {
        MediaKind::ColorMedia
    };

    MediaProfile {
        kind,
        mean_luma,
        border_luma,
        bright_ratio,
        dark_ratio,
        median_chroma,
        p90_chroma,
    }
}

pub fn decide_media(
    profile: MediaProfile,
    term_theme: TermTheme,
    explicit_charset: Option<Charset>,
    explicit_invert: Option<bool>,
    explicit_color: Option<bool>,
    has_palette: bool,
) -> AutoDecision {
    let default_color = match profile.kind {
        MediaKind::LightLineart | MediaKind::DarkLineart => false,
        MediaKind::MonoPhoto | MediaKind::ColorMedia => true,
    };
    let color_enabled = explicit_color.unwrap_or(default_color);

    let default_charset = match profile.kind {
        MediaKind::LightLineart | MediaKind::DarkLineart => Charset::Braille,
        MediaKind::MonoPhoto => {
            if color_enabled {
                Charset::Blocks
            } else {
                Charset::Braille
            }
        }
        MediaKind::ColorMedia => {
            if color_enabled {
                Charset::Blocks
            } else {
                Charset::Braille
            }
        }
    };
    let charset = explicit_charset.unwrap_or(default_charset);

    let default_invert = match profile.kind {
        MediaKind::LightLineart => true,
        MediaKind::DarkLineart => false,
        MediaKind::MonoPhoto | MediaKind::ColorMedia => {
            // In character-based modes (Ascii/Dense/Braille/Custom) on a light terminal,
            // inverting glyph density maps bright pixels to empty light bg and dark pixels
            // to dense glyphs, preventing washed-out white '@' walls.
            term_theme.is_light() && charset != Charset::Blocks && !has_palette
        }
    };
    let invert = explicit_invert.unwrap_or(default_invert);

    AutoDecision {
        charset,
        invert,
        color_enabled,
    }
}

/// High-contrast light-background palettes for built-in scenes when the user
/// did not request an explicit theme, gradient, or monochrome mode.
pub fn scene_light_palette(scene_name: &str) -> Palette {
    let stops = match scene_name {
        "fire" => vec![
            (210, 125, 35),
            (192, 62, 18),
            (138, 22, 12),
            (58, 12, 10),
        ],
        "matrix" => vec![
            (92, 145, 92),
            (36, 112, 46),
            (16, 76, 28),
            (8, 42, 16),
        ],
        "waves" | "rain" => vec![
            (98, 136, 172),
            (40, 88, 140),
            (18, 56, 104),
            (10, 28, 64),
        ],
        "plasma" => vec![
            (132, 58, 128),
            (62, 58, 152),
            (22, 102, 122),
            (152, 42, 72),
        ],
        _ => return Palette::for_light_scene(),
    };
    Palette { stops }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn osc11_parses_16bit_bel_and_st() {
        let bel = b"\x1b]11;rgb:eded/e4e4/e2e2\x07";
        assert_eq!(parse_osc11_rgb(bel), Some((0xed, 0xe4, 0xe2)));
        assert_eq!(theme_from_rgb(0xed, 0xe4, 0xe2), TermTheme::Light);

        let st = b"\x1b]11;rgb:0b0b/0b0b/0f0f\x1b\\";
        assert_eq!(parse_osc11_rgb(st), Some((0x0b, 0x0b, 0x0f)));
        assert_eq!(theme_from_rgb(0x0b, 0x0b, 0x0f), TermTheme::Dark);
    }

    #[test]
    fn osc11_parses_8bit_12bit_and_noisy_prefix() {
        let eight = b"\x1b]11;rgb:ff/f0/e0\x07";
        assert_eq!(parse_osc11_rgb(eight), Some((0xff, 0xf0, 0xe0)));

        let twelve = b"noise\x1b]11;rgb:fff/800/000\x1b\\extra";
        assert_eq!(parse_osc11_rgb(twelve), Some((255, 128, 0)));

        let four = b"\x1b]11;rgb:f/0/f\x07";
        assert_eq!(parse_osc11_rgb(four), Some((255, 0, 255)));

        assert_eq!(parse_osc11_rgb(b""), None);
        assert_eq!(parse_osc11_rgb(b"\x1b]11;rgb:zzzz/0000/0000\x07"), None);
    }

    #[test]
    fn colorfgbg_parsing() {
        assert_eq!(parse_colorfgbg("0;15"), Some(TermTheme::Light));
        assert_eq!(parse_colorfgbg("0;default;15"), Some(TermTheme::Light));
        assert_eq!(parse_colorfgbg("0;7"), Some(TermTheme::Light));
        assert_eq!(parse_colorfgbg("15;0"), Some(TermTheme::Dark));
        assert_eq!(parse_colorfgbg("15;8"), Some(TermTheme::Dark));
        assert_eq!(parse_colorfgbg("15;6"), Some(TermTheme::Dark));
        assert_eq!(parse_colorfgbg(""), None);
        assert_eq!(parse_colorfgbg("invalid"), None);
    }

    #[test]
    fn profile_detects_light_lineart() {
        let mut frame = Frame::new(64, 64);
        for y in 0..64 {
            for x in 0..64 {
                frame.set(x, y, 250, 250, 250);
            }
        }
        // Draw dark strokes (~6% of frame).
        for x in 10..54 {
            frame.set(x, 20, 10, 10, 10);
            frame.set(x, 44, 10, 10, 10);
        }
        for y in 20..45 {
            frame.set(10, y, 10, 10, 10);
            frame.set(53, y, 10, 10, 10);
        }

        let profile = profile_frame(&frame);
        assert_eq!(profile.kind, MediaKind::LightLineart);
        assert!(profile.bright_ratio > 0.8);
        assert!(profile.p90_chroma < 0.05);

        let dec_light = decide_media(profile, TermTheme::Light, None, None, None, false);
        assert_eq!(dec_light.charset, Charset::Braille);
        assert!(dec_light.invert);
        assert!(!dec_light.color_enabled);

        let dec_dark = decide_media(profile, TermTheme::Dark, None, None, None, false);
        assert_eq!(dec_dark, dec_light);

        // Explicit --no-invert and --color override auto decision.
        let dec_override = decide_media(
            profile,
            TermTheme::Light,
            Some(Charset::Ascii),
            Some(false),
            Some(true),
            false,
        );
        assert_eq!(dec_override.charset, Charset::Ascii);
        assert!(!dec_override.invert);
        assert!(dec_override.color_enabled);
    }

    #[test]
    fn profile_detects_dark_lineart() {
        let mut frame = Frame::new(64, 64);
        for x in 12..52 {
            frame.set(x, 32, 245, 245, 245);
        }
        let profile = profile_frame(&frame);
        assert_eq!(profile.kind, MediaKind::DarkLineart);

        let dec = decide_media(profile, TermTheme::Dark, None, None, None, false);
        assert_eq!(dec.charset, Charset::Braille);
        assert!(!dec.invert);
        assert!(!dec.color_enabled);
    }

    #[test]
    fn profile_detects_bright_colorful_photo() {
        let mut frame = Frame::new(64, 64);
        for y in 0..64 {
            for x in 0..64 {
                if y < 36 {
                    // Bright blue sky (high luma + clear chroma)
                    frame.set(x, y, 185, 225, 255);
                } else {
                    // Warm meadow
                    frame.set(x, y, 90, 180, 75);
                }
            }
        }
        let profile = profile_frame(&frame);
        assert_eq!(profile.kind, MediaKind::ColorMedia);

        let dec_light = decide_media(profile, TermTheme::Light, None, None, None, false);
        assert_eq!(dec_light.charset, Charset::Blocks);
        assert!(!dec_light.invert);
        assert!(dec_light.color_enabled);

        // Explicit -m ascii on light terminal inverts glyph density to avoid white '@' wall.
        let dec_ascii_light = decide_media(
            profile,
            TermTheme::Light,
            Some(Charset::Ascii),
            None,
            None,
            false,
        );
        assert_eq!(dec_ascii_light.charset, Charset::Ascii);
        assert!(dec_ascii_light.invert);
        assert!(dec_ascii_light.color_enabled);
    }
}
