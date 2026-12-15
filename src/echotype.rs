use std::collections::HashMap;
use std::fs;
use std::io::{self, IsTerminal, Read, Write};
use std::path::Path;
use std::time::{Duration, Instant};

use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use crossterm::terminal;
use serde::Deserialize;
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::{OwnedValue, Value};

use crate::font::{self, BRAILLE_BITS, GLYPH_H, GLYPH_W, RasterLine, TrueTypeFont};
use crate::palette::Palette;
use crate::render::{ColorMode, rgb_to_ansi16, rgb_to_ansi256};

const MPRIS_PREFIX: &str = "org.mpris.MediaPlayer2.";
const MPRIS_PATH: &str = "/org/mpris/MediaPlayer2";
const MPRIS_PLAYER_IFACE: &str = "org.mpris.MediaPlayer2.Player";

#[derive(Clone)]
pub struct LyricLine {
    pub time_secs: f64,
    pub text: String,
    pub words: Vec<(f64, usize)>,
}

#[derive(Clone)]
enum LyricsData {
    Synced(Vec<LyricLine>),
    Estimated(Vec<LyricLine>),
    Missing,
}

impl LyricsData {
    fn lines(&self) -> Option<&[LyricLine]> {
        match self {
            Self::Synced(v) | Self::Estimated(v) => Some(v),
            Self::Missing => None,
        }
    }

    fn is_estimated(&self) -> bool {
        matches!(self, Self::Estimated(_))
    }
}

struct TrackInfo {
    artist: String,
    title: String,
    album: String,
    duration_secs: Option<f64>,
    position_secs: f64,
    playing: bool,
}

#[derive(Deserialize)]
struct LrcLibResponse {
    #[serde(rename = "trackName")]
    track_name: Option<String>,
    #[serde(rename = "artistName")]
    artist_name: Option<String>,
    #[serde(rename = "syncedLyrics")]
    synced_lyrics: Option<String>,
    #[serde(rename = "plainLyrics")]
    plain_lyrics: Option<String>,
    duration: Option<f64>,
}

pub struct EchoTypeOptions {
    pub input: Option<String>,
    pub player: Option<String>,
    pub speed_cps: f32,
    pub color: bool,
    pub color_mode: ColorMode,
    pub palette: Option<Palette>,
    pub clean: bool,
    pub font: Option<String>,
    pub light_bg: bool,
}

pub fn run(mut opts: EchoTypeOptions) -> Result<(), String> {
    let ttf = TrueTypeFont::load(opts.font.as_deref());

    if let Some(input) = opts.input.take() {
        let path = Path::new(&input);
        if path.exists() && path.is_file() {
            let content = fs::read_to_string(path)
                .map_err(|e| format!("failed to read {}: {e}", path.display()))?;
            let lines = parse_lrc(&content);
            if !lines.is_empty() {
                let title = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("lyrics")
                    .to_string();
                return run_local_lrc(title, lines, opts, ttf.as_ref());
            }
            return run_text_karaoke(&content, opts, ttf.as_ref());
        }
        return run_text_karaoke(&input, opts, ttf.as_ref());
    }

    if !io::stdin().is_terminal() {
        let mut piped = String::new();
        io::stdin()
            .read_to_string(&mut piped)
            .map_err(|e| format!("failed to read stdin: {e}"))?;
        if !piped.trim().is_empty() {
            return run_text_karaoke(&piped, opts, ttf.as_ref());
        }
    }

    run_live_lyrics(opts, ttf.as_ref())
}

fn run_text_karaoke(
    text: &str,
    opts: EchoTypeOptions,
    ttf: Option<&TrueTypeFont>,
) -> Result<(), String> {
    let lines: Vec<String> = text
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect();
    if lines.is_empty() {
        return Ok(());
    }
    let cps = opts.speed_cps.max(2.0) as f64;
    let mut timed = Vec::with_capacity(lines.len());
    let mut t = 0.0;
    for line in lines {
        let dur = (line.chars().count() as f64 / cps).max(1.2);
        timed.push(LyricLine {
            time_secs: t,
            text: line,
            words: Vec::new(),
        });
        t += dur;
    }
    run_local_lrc(String::new(), timed, opts, ttf)
}

fn run_local_lrc(
    title: String,
    lines: Vec<LyricLine>,
    mut opts: EchoTypeOptions,
    ttf: Option<&TrueTypeFont>,
) -> Result<(), String> {
    let _guard = crate::TerminalGuard::enter()?;
    let mut stdout = io::stdout().lock();
    let mut pos = 0.0f64;
    let mut paused = false;
    let mut offset = 0.0f64;
    let mut last_tick = Instant::now();
    let total_dur = lines.last().map(|l| l.time_secs + 4.0).unwrap_or(10.0);
    let data = LyricsData::Synced(lines);

    loop {
        if event::poll(Duration::from_millis(33)).unwrap_or(false) {
            if let Ok(Event::Key(key)) = event::read() {
                if key.kind == KeyEventKind::Press {
                    match key.code {
                        KeyCode::Char('q') | KeyCode::Esc => break,
                        KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => break,
                        KeyCode::Char(' ') => paused = !paused,
                        KeyCode::Char('c') => opts.color = !opts.color,
                        KeyCode::Char('+') | KeyCode::Char('=') => offset += 0.25,
                        KeyCode::Char('-') => offset -= 0.25,
                        KeyCode::Left => pos = (pos - 5.0).max(0.0),
                        KeyCode::Right => pos = (pos + 5.0).min(total_dur),
                        _ => {}
                    }
                }
            }
        }

        let now = Instant::now();
        let dt = now.duration_since(last_tick).as_secs_f64();
        last_tick = now;
        if !paused {
            pos += dt;
            if pos > total_dur {
                pos = 0.0;
            }
        }

        let (cols, rows) = terminal::size().unwrap_or((80, 24));
        draw_karaoke_screen(
            &mut stdout,
            cols as usize,
            rows as usize,
            &title,
            !paused,
            pos + offset,
            Some(total_dur),
            &data,
            offset,
            &opts,
            ttf,
        )
        .map_err(|e| format!("output error: {e}"))?;
    }

    Ok(())
}

fn run_live_lyrics(mut opts: EchoTypeOptions, ttf: Option<&TrueTypeFont>) -> Result<(), String> {
    let conn = Connection::session()
        .map_err(|e| format!("failed to connect to session D-Bus (MPRIS): {e}"))?;

    let http_cfg = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(6)))
        .user_agent(concat!("tty-fx/", env!("CARGO_PKG_VERSION")))
        .http_status_as_error(false)
        .build();
    let agent: ureq::Agent = http_cfg.into();

    let _guard = crate::TerminalGuard::enter()?;
    let mut stdout = io::stdout().lock();
    let mut cache: HashMap<String, LyricsData> = HashMap::new();
    let mut current_key = String::new();
    let mut current_lyrics = LyricsData::Missing;
    let mut track: Option<TrackInfo> = None;
    let mut last_dbus_pos: Option<f64> = None;
    let mut last_poll = Instant::now() - Duration::from_secs(5);
    let mut last_tick = Instant::now();
    let mut offset = 0.0f64;

    loop {
        if event::poll(Duration::from_millis(33)).unwrap_or(false) {
            if let Ok(Event::Key(key)) = event::read() {
                if key.kind == KeyEventKind::Press {
                    match key.code {
                        KeyCode::Char('q') | KeyCode::Esc => break,
                        KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => break,
                        KeyCode::Char('c') => opts.color = !opts.color,
                        KeyCode::Char('+') | KeyCode::Char('=') => offset += 0.25,
                        KeyCode::Char('-') => offset -= 0.25,
                        _ => {}
                    }
                }
            }
        }

        let now = Instant::now();
        let dt = now.duration_since(last_tick).as_secs_f64();
        last_tick = now;

        if let Some(ref mut t) = track {
            if t.playing {
                t.position_secs += dt;
            }
        }

        if now.duration_since(last_poll) >= Duration::from_millis(600) {
            last_poll = now;
            if let Some(mut fresh) = query_mpris(&conn, opts.player.as_deref()) {
                let key = format!("{}|{}", fresh.artist, fresh.title);
                let track_changed = key != current_key && !fresh.title.is_empty();

                if !track_changed {
                    if let (Some(prev_track), Some(prev_raw)) = (&track, last_dbus_pos) {
                        let dbus_stalled = (fresh.position_secs - prev_raw).abs() < 0.001;
                        if fresh.playing && dbus_stalled {
                            fresh.position_secs = prev_track.position_secs;
                        } else if (fresh.position_secs - prev_track.position_secs).abs() < 0.35
                            && fresh.playing
                        {
                            fresh.position_secs =
                                prev_track.position_secs * 0.5 + fresh.position_secs * 0.5;
                        }
                    }
                }
                last_dbus_pos = Some(fresh.position_secs);

                if track_changed {
                    current_key = key.clone();
                    if let Some(cached) = cache.get(&key) {
                        current_lyrics = cached.clone();
                    } else {
                        let (cols, rows) = terminal::size().unwrap_or((80, 24));
                        let _ = draw_status_screen(
                            &mut stdout,
                            cols as usize,
                            rows as usize,
                            &format_track_header(&fresh.artist, &fresh.title),
                            "searching for lyrics...",
                            &opts,
                        );
                        let fetched = fetch_lrclib(&agent, &fresh);
                        cache.insert(key, fetched.clone());
                        current_lyrics = fetched;
                    }
                }
                track = Some(fresh);
            } else {
                track = None;
                last_dbus_pos = None;
            }
        }

        let (cols, rows) = terminal::size().unwrap_or((80, 24));
        if let Some(ref t) = track {
            let header = format_track_header(&t.artist, &t.title);
            draw_karaoke_screen(
                &mut stdout,
                cols as usize,
                rows as usize,
                &header,
                t.playing,
                t.position_secs + offset,
                t.duration_secs,
                &current_lyrics,
                offset,
                &opts,
                ttf,
            )
            .map_err(|e| format!("output error: {e}"))?;
        } else {
            draw_status_screen(
                &mut stdout,
                cols as usize,
                rows as usize,
                "tty-fx echotype",
                "no active player, start playing music",
                &opts,
            )
            .map_err(|e| format!("output error: {e}"))?;
        }
    }

    Ok(())
}

// Directly queries active media players over session D-Bus (MPRIS2) without playerctl.
fn query_mpris(conn: &Connection, filter: Option<&str>) -> Option<TrackInfo> {
    let dbus = Proxy::new(
        conn,
        "org.freedesktop.DBus",
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
    )
    .ok()?;

    let names: Vec<String> = dbus.call("ListNames", &()).ok()?;
    let mut candidates: Vec<String> = names
        .into_iter()
        .filter(|n| n.starts_with(MPRIS_PREFIX))
        .collect();

    if let Some(wanted) = filter {
        let wanted = wanted.to_ascii_lowercase();
        candidates.retain(|n| {
            n.trim_start_matches(MPRIS_PREFIX)
                .to_ascii_lowercase()
                .contains(&wanted)
        });
    }

    let mut fallback: Option<TrackInfo> = None;
    for bus_name in candidates {
        if let Some(info) = read_player_state(conn, &bus_name) {
            if info.playing {
                return Some(info);
            }
            if fallback.is_none() {
                fallback = Some(info);
            }
        }
    }
    fallback
}

fn read_player_state(conn: &Connection, bus_name: &str) -> Option<TrackInfo> {
    let proxy = Proxy::new(conn, bus_name, MPRIS_PATH, MPRIS_PLAYER_IFACE).ok()?;
    let status: String = proxy.get_property("PlaybackStatus").ok()?;
    let meta: HashMap<String, OwnedValue> = proxy.get_property("Metadata").ok()?;
    let pos_us: i64 = proxy
        .get_property::<i64>("Position")
        .or_else(|_| proxy.get_property::<u64>("Position").map(|v| v as i64))
        .unwrap_or(0);

    let title = extract_str(&meta, "xesam:title").unwrap_or_default();
    let artist = extract_artist(&meta).unwrap_or_default();
    let album = extract_str(&meta, "xesam:album").unwrap_or_default();
    let duration_secs = extract_micros(&meta, "mpris:length")
        .map(|us| us as f64 / 1_000_000.0)
        .filter(|&d| d > 0.0);

    if title.is_empty() && artist.is_empty() {
        return None;
    }

    Some(TrackInfo {
        artist,
        title,
        album,
        duration_secs,
        position_secs: (pos_us.max(0) as f64) / 1_000_000.0,
        playing: status.eq_ignore_ascii_case("Playing"),
    })
}

fn extract_str(meta: &HashMap<String, OwnedValue>, key: &str) -> Option<String> {
    let val = meta.get(key)?;
    match &**val {
        Value::Str(s) => Some(s.trim().to_string()),
        _ => None,
    }
}

fn extract_artist(meta: &HashMap<String, OwnedValue>) -> Option<String> {
    let val = meta.get("xesam:artist")?;
    match &**val {
        Value::Str(s) => Some(s.trim().to_string()),
        Value::Array(arr) => {
            let parts: Vec<String> = arr
                .iter()
                .filter_map(|v| match v {
                    Value::Str(s) => Some(s.trim().to_string()),
                    _ => None,
                })
                .filter(|s| !s.is_empty())
                .collect();
            if parts.is_empty() {
                None
            } else {
                Some(parts.join(", "))
            }
        }
        _ => None,
    }
}

fn extract_micros(meta: &HashMap<String, OwnedValue>, key: &str) -> Option<i64> {
    let val = meta.get(key)?;
    match &**val {
        Value::I64(n) => Some(*n),
        Value::U64(n) => Some(*n as i64),
        Value::I32(n) => Some(*n as i64),
        Value::U32(n) => Some(*n as i64),
        _ => None,
    }
}

// Prefer strictly synced LRC across queries, falling back to plain lyrics distributed over track duration.
fn fetch_lrclib(agent: &ureq::Agent, track: &TrackInfo) -> LyricsData {
    let mut plain_backup: Option<String> = None;

    if let Some(resp) = fetch_lrclib_exact(agent, track) {
        if let Some(ref synced) = resp.synced_lyrics {
            let parsed = parse_lrc(synced);
            if !parsed.is_empty() {
                return LyricsData::Synced(parsed);
            }
        }
        if plain_backup.is_none() {
            plain_backup = resp.plain_lyrics;
        }
    }

    let mut queries: Vec<(Option<String>, Option<String>, Option<String>)> = vec![
        (Some(track.title.clone()), Some(track.artist.clone()), None),
        (
            Some(clean_meta(&track.title)),
            Some(clean_meta(&track.artist)),
            None,
        ),
        (
            None,
            None,
            Some(format!(
                "{} {}",
                clean_meta(&track.artist),
                clean_meta(&track.title)
            )),
        ),
    ];
    if track.artist.trim().is_empty() {
        queries.push((None, None, Some(clean_meta(&track.title))));
    }

    for (t_name, a_name, q_str) in queries {
        if let Some(list) =
            fetch_lrclib_search(agent, t_name.as_deref(), a_name.as_deref(), q_str.as_deref())
        {
            if let Some(best_synced) = pick_best_synced(&list, track) {
                return LyricsData::Synced(best_synced);
            }
            if plain_backup.is_none() {
                plain_backup = pick_best_plain(&list, track);
            }
        }
    }

    if let Some(plain) = plain_backup {
        let est = estimate_timings(&plain, track.duration_secs.unwrap_or(200.0));
        if !est.is_empty() {
            return LyricsData::Estimated(est);
        }
    }

    LyricsData::Missing
}

fn fetch_lrclib_exact(agent: &ureq::Agent, track: &TrackInfo) -> Option<LrcLibResponse> {
    let mut req = agent
        .get("https://lrclib.net/api/get")
        .query("track_name", &track.title)
        .query("artist_name", &track.artist);

    if !track.album.is_empty() {
        req = req.query("album_name", &track.album);
    }
    let dur_str;
    if let Some(dur) = track.duration_secs {
        dur_str = (dur.round() as u64).to_string();
        req = req.query("duration", &dur_str);
    }

    let mut resp = req.call().ok()?;
    if resp.status() != 200 {
        return None;
    }
    resp.body_mut().read_json().ok()
}

fn fetch_lrclib_search(
    agent: &ureq::Agent,
    track_name: Option<&str>,
    artist_name: Option<&str>,
    q: Option<&str>,
) -> Option<Vec<LrcLibResponse>> {
    let mut req = agent.get("https://lrclib.net/api/search");
    if let Some(t) = track_name {
        if !t.is_empty() {
            req = req.query("track_name", t);
        }
    }
    if let Some(a) = artist_name {
        if !a.is_empty() {
            req = req.query("artist_name", a);
        }
    }
    if let Some(query) = q {
        if query.trim().is_empty() {
            return None;
        }
        req = req.query("q", query.trim());
    }

    let mut resp = req.call().ok()?;
    if resp.status() != 200 {
        return None;
    }
    resp.body_mut().read_json().ok()
}

fn pick_best_synced(list: &[LrcLibResponse], track: &TrackInfo) -> Option<Vec<LyricLine>> {
    let mut best: Option<(f64, Vec<LyricLine>)> = None;
    for item in list {
        if !matches_track(item, track) {
            continue;
        }
        let Some(ref synced) = item.synced_lyrics else {
            continue;
        };
        let parsed = parse_lrc(synced);
        if parsed.is_empty() {
            continue;
        }
        let diff = duration_diff(track.duration_secs, item.duration);
        if best.as_ref().map(|(b, _)| diff < *b).unwrap_or(true) {
            best = Some((diff, parsed));
        }
    }
    best.map(|(_, lines)| lines)
}

fn pick_best_plain(list: &[LrcLibResponse], track: &TrackInfo) -> Option<String> {
    let mut best: Option<(f64, String)> = None;
    for item in list {
        if !matches_track(item, track) {
            continue;
        }
        let Some(ref plain) = item.plain_lyrics else {
            continue;
        };
        if plain.trim().is_empty() {
            continue;
        }
        let diff = duration_diff(track.duration_secs, item.duration);
        if best.as_ref().map(|(b, _)| diff < *b).unwrap_or(true) {
            best = Some((diff, plain.clone()));
        }
    }
    best.map(|(_, plain)| plain)
}

fn duration_diff(target: Option<f64>, candidate: Option<f64>) -> f64 {
    match (target, candidate) {
        (Some(t), Some(d)) => (t - d).abs(),
        _ => 15.0,
    }
}

// Reject unrelated tracks with matching titles by checking artist, title, and duration.
fn matches_track(item: &LrcLibResponse, track: &TrackInfo) -> bool {
    if let (Some(t), Some(d)) = (track.duration_secs, item.duration) {
        if (t - d).abs() > 25.0 {
            return false;
        }
    }

    let want_title = normalize_meta(&track.title);
    let want_artist = normalize_meta(&track.artist);
    let got_title = item
        .track_name
        .as_deref()
        .map(normalize_meta)
        .unwrap_or_default();
    let got_artist = item
        .artist_name
        .as_deref()
        .map(normalize_meta)
        .unwrap_or_default();

    if !want_title.is_empty() && !got_title.is_empty() && !meta_matches(&want_title, &got_title) {
        return false;
    }

    if !want_artist.is_empty() {
        if got_artist.is_empty() {
            return false;
        }
        if !meta_matches(&want_artist, &got_artist) {
            return false;
        }
    }

    true
}

fn normalize_meta(s: &str) -> String {
    let cleaned = clean_meta(s).to_lowercase().replace('ё', "е");
    let mut out = String::with_capacity(cleaned.len());
    let mut prev_space = true;
    for ch in cleaned.chars() {
        if ch.is_alphanumeric() {
            out.push(ch);
            prev_space = false;
        } else if !prev_space {
            out.push(' ');
            prev_space = true;
        }
    }
    out.trim().to_string()
}

fn meta_matches(want: &str, got: &str) -> bool {
    if want == got || got.contains(want) || want.contains(got) {
        return true;
    }
    let want_tokens: Vec<&str> = want
        .split_whitespace()
        .filter(|w| w.chars().count() >= 2)
        .collect();
    let got_tokens: Vec<&str> = got
        .split_whitespace()
        .filter(|w| w.chars().count() >= 2)
        .collect();
    if want_tokens.is_empty() || got_tokens.is_empty() {
        return false;
    }
    let matched = want_tokens
        .iter()
        .filter(|wt| got_tokens.iter().any(|gt| gt == *wt))
        .count();
    matched * 2 >= want_tokens.len()
}

fn clean_meta(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut depth = 0usize;
    for ch in s.chars() {
        match ch {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = depth.saturating_sub(1),
            _ if depth == 0 => out.push(ch),
            _ => {}
        }
    }
    out.replace(" - Topic", "").trim().to_string()
}

fn estimate_timings(plain: &str, duration: f64) -> Vec<LyricLine> {
    let lines: Vec<String> = plain
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect();
    if lines.is_empty() {
        return Vec::new();
    }
    let start = (duration * 0.04).clamp(1.0, 8.0);
    let end = (duration * 0.94).max(start + 10.0);
    let span = end - start;
    let weights: Vec<f64> = lines
        .iter()
        .map(|l| (l.chars().count() as f64).max(8.0))
        .collect();
    let total_weight: f64 = weights.iter().sum();

    let mut acc = start;
    let mut out = Vec::with_capacity(lines.len());
    for (text, w) in lines.into_iter().zip(weights) {
        out.push(LyricLine {
            time_secs: acc,
            text,
            words: Vec::new(),
        });
        acc += span * (w / total_weight);
    }
    out
}

fn format_track_header(artist: &str, title: &str) -> String {
    if artist.is_empty() {
        title.to_string()
    } else if title.is_empty() {
        artist.to_string()
    } else {
        format!("{artist} - {title}")
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_karaoke_screen<W: Write>(
    writer: &mut W,
    cols: usize,
    rows: usize,
    header: &str,
    playing: bool,
    pos: f64,
    duration: Option<f64>,
    lyrics: &LyricsData,
    offset: f64,
    opts: &EchoTypeOptions,
    ttf: Option<&TrueTypeFont>,
) -> io::Result<()> {
    let mut buf = String::with_capacity(cols * rows * 8);
    buf.push_str("\x1b[?2026h\x1b[0m\x1b[2J");

    let mode = opts.color_mode.resolve(opts.color);
    let show_chrome = !opts.clean && rows >= 12 && !header.is_empty();

    if show_chrome {
        let state = if playing { ">" } else { "||" };
        let title_line = truncate_chars(&format!("{state} {header}"), cols.saturating_sub(4));
        write_centered_dim(&mut buf, 0, cols, &title_line, mode, opts.light_bg);
    }

    let area_top = if show_chrome { 2 } else { 0 };
    let area_bot = if show_chrome { rows.saturating_sub(2) } else { rows };
    let area_rows = area_bot.saturating_sub(area_top);

    match lyrics.lines() {
        Some(lines) => {
            if let Some(idx) = find_active_line(lines, pos) {
                let (text, progress) = resolve_karaoke_state(lines, idx, pos, duration);
                draw_big_karaoke(
                    &mut buf,
                    cols,
                    area_top,
                    area_rows,
                    text,
                    progress,
                    opts.palette.as_ref(),
                    mode,
                    opts.light_bg,
                    ttf,
                );
            } else {
                let intro_prog = lines
                    .first()
                    .map(|first| {
                        if first.time_secs > 0.5 {
                            (pos / first.time_secs).clamp(0.0, 1.0)
                        } else {
                            0.0
                        }
                    })
                    .unwrap_or(0.0);
                draw_big_karaoke(
                    &mut buf,
                    cols,
                    area_top,
                    area_rows,
                    "...",
                    intro_prog,
                    opts.palette.as_ref(),
                    mode,
                    opts.light_bg,
                    ttf,
                );
            }
        }
        None => {
            write_centered_dim(
                &mut buf,
                rows / 2,
                cols,
                "lyrics not found for this track",
                mode,
                opts.light_bg,
            );
        }
    }

    if show_chrome {
        let mut footer = format_time(pos.max(0.0));
        if let Some(dur) = duration {
            footer.push_str(" / ");
            footer.push_str(&format_time(dur));
        }
        if lyrics.is_estimated() {
            footer.push_str(" ~");
        }
        if offset.abs() >= 0.01 {
            footer.push_str(&format!("  ({offset:+.2}s)"));
        }
        write_centered_dim(
            &mut buf,
            rows.saturating_sub(1),
            cols,
            &footer,
            mode,
            opts.light_bg,
        );
    }

    buf.push_str("\x1b[0m\x1b[?2026l");
    writer.write_all(buf.as_bytes())?;
    writer.flush()
}

// Clamp sweep duration to song tempo, honoring punctuation pauses and word-level LRC tags.
fn resolve_karaoke_state<'a>(
    lines: &'a [LyricLine],
    idx: usize,
    pos: f64,
    duration: Option<f64>,
) -> (&'a str, f64) {
    let cur = &lines[idx];
    let elapsed = (pos - cur.time_secs).max(0.0);
    let next_time = lines
        .get(idx + 1)
        .map(|l| l.time_secs)
        .or(duration)
        .unwrap_or(cur.time_secs + 4.0);
    let gap = (next_time - cur.time_secs).max(0.5);

    if cur.text.is_empty() {
        return ("...", (elapsed / gap).clamp(0.0, 1.0));
    }

    if cur.words.len() >= 2 {
        let total_chars = cur.text.chars().count().max(1);
        let prog = enhanced_word_progress(&cur.words, total_chars, pos, next_time);
        return (cur.text.as_str(), prog);
    }

    let cps = estimate_song_cps(lines);
    let chars = cur.text.chars().count().max(1) as f64;
    let pauses = count_mid_pauses(&cur.text) as f64;
    let natural_dur = (chars / cps + pauses * 0.45).clamp(0.8, 6.0);

    // Treat a gap as an instrumental break only when noticeably longer than the line itself.
    let break_threshold = (natural_dur * 1.9).max(natural_dur + 3.2);
    let sing_dur = if gap > break_threshold {
        (natural_dur * 1.15).min(gap * 0.9)
    } else {
        (gap * 0.92).clamp(0.5, 7.5)
    };

    let break_start = sing_dur + 1.6;
    if gap >= break_start + 2.2 && elapsed >= break_start {
        let break_prog = ((elapsed - break_start) / (gap - break_start)).clamp(0.0, 1.0);
        return ("...", break_prog);
    }

    let linear = (elapsed / sing_dur).clamp(0.0, 1.0);
    (cur.text.as_str(), weighted_progress(&cur.text, linear))
}

fn enhanced_word_progress(
    words: &[(f64, usize)],
    total_chars: usize,
    pos: f64,
    next_time: f64,
) -> f64 {
    if pos <= words[0].0 {
        return 0.0;
    }
    for i in 0..words.len() {
        let (t0, c0) = words[i];
        let (t1, c1) = if i + 1 < words.len() {
            words[i + 1]
        } else {
            (next_time.max(t0 + 0.35), total_chars)
        };
        if pos < t1 || i + 1 == words.len() {
            let span = (t1 - t0).max(0.05);
            let frac = ((pos - t0) / span).clamp(0.0, 1.0);
            let ch = c0 as f64 + (c1.saturating_sub(c0) as f64) * frac;
            return (ch / total_chars as f64).clamp(0.0, 1.0);
        }
    }
    1.0
}

fn count_mid_pauses(text: &str) -> usize {
    let chars: Vec<char> = text.trim().chars().collect();
    let len = chars.len();
    let mut pauses = 0usize;
    for (i, &c) in chars.iter().enumerate() {
        if i + 2 >= len {
            break;
        }
        if matches!(c, ',' | ';' | ':' | '-' | '!' | '?' | '.') {
            pauses += 1;
        }
    }
    pauses
}

// Slow down the sweep on commas and pauses so the pacing follows natural speech.
fn weighted_progress(text: &str, linear_p: f64) -> f64 {
    let chars: Vec<char> = text.chars().collect();
    let n = chars.len();
    if n <= 1 || linear_p <= 0.0 {
        return 0.0;
    }
    if linear_p >= 1.0 {
        return 1.0;
    }

    let mut weights = Vec::with_capacity(n);
    let mut total_w = 0.0f64;
    for (i, &c) in chars.iter().enumerate() {
        let is_tail = i + 2 >= n;
        let w = match c {
            ' ' => 0.5,
            ',' | ';' | ':' | '-' if !is_tail => 3.5,
            '.' | '!' | '?' if !is_tail => 4.2,
            _ => 1.0,
        };
        weights.push(w);
        total_w += w;
    }

    let target = linear_p * total_w;
    let mut acc = 0.0f64;
    for (i, &w) in weights.iter().enumerate() {
        if acc + w >= target {
            let frac = ((target - acc) / w).clamp(0.0, 1.0);
            return ((i as f64 + frac) / n as f64).clamp(0.0, 1.0);
        }
        acc += w;
    }
    1.0
}

fn estimate_song_cps(lines: &[LyricLine]) -> f64 {
    let mut rates = Vec::new();
    for pair in lines.windows(2) {
        let text = pair[0].text.trim();
        if text.is_empty() {
            continue;
        }
        let dt = pair[1].time_secs - pair[0].time_secs;
        if (0.45..=6.5).contains(&dt) {
            let chars = text.chars().count();
            if chars >= 4 {
                rates.push(chars as f64 / dt);
            }
        }
    }
    if rates.is_empty() {
        return 14.0;
    }
    rates.sort_by(|a, b| a.total_cmp(b));
    rates[rates.len() / 2].clamp(8.0, 26.0)
}

// Render the active line with a TrueType font in 2x4 Braille, or fall back to the 5x7 pixel font.
#[allow(clippy::too_many_arguments)]
fn draw_big_karaoke(
    buf: &mut String,
    cols: usize,
    area_top: usize,
    area_rows: usize,
    text: &str,
    progress: f64,
    palette: Option<&Palette>,
    mode: ColorMode,
    light_bg: bool,
    ttf: Option<&TrueTypeFont>,
) {
    if let Some(font) = ttf {
        draw_ttf_karaoke(
            buf, cols, area_top, area_rows, text, progress, palette, mode, light_bg, font,
        );
        return;
    }

    let px_w = cols.saturating_sub(2);
    let px_h = area_rows * 2;
    if px_w < GLYPH_W || px_h < GLYPH_H {
        draw_small_fallback(
            buf, area_top, area_rows, cols, text, progress, palette, mode, light_bg,
        );
        return;
    }

    let chars: Vec<char> = text.chars().collect();
    let total_chars = chars.len().max(1);

    let fits_single_2x = line_pixel_width_len(total_chars, 2) <= px_w && GLYPH_H * 2 <= px_h;
    if fits_single_2x {
        render_wrapped_block(
            buf,
            cols,
            area_top,
            area_rows,
            &[text.to_string()],
            2,
            progress,
            palette,
            mode,
            light_bg,
        );
        return;
    }

    let max_chars_1x = (px_w + 1) / (GLYPH_W + 1);
    if max_chars_1x >= 4 {
        let wrapped = wrap_text(text, max_chars_1x);
        let gap_y = 2;
        let per_page = ((px_h + gap_y) / (GLYPH_H + gap_y)).max(1);
        if wrapped.len() <= per_page {
            render_wrapped_block(
                buf, cols, area_top, area_rows, &wrapped, 1, progress, palette, mode, light_bg,
            );
        } else {
            render_pixel_paged(
                buf, cols, area_top, area_rows, &wrapped, per_page, progress, palette, mode,
                light_bg,
            );
        }
        return;
    }

    draw_small_fallback(
        buf, area_top, area_rows, cols, text, progress, palette, mode, light_bg,
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_ttf_karaoke(
    buf: &mut String,
    cols: usize,
    area_top: usize,
    area_rows: usize,
    text: &str,
    progress: f64,
    palette: Option<&Palette>,
    mode: ColorMode,
    light_bg: bool,
    ttf: &TrueTypeFont,
) {
    let canvas_w = cols * 2;
    let canvas_h = area_rows * 4;
    let margin = if cols >= 24 { 4 } else { 2 };
    let max_dot_w = cols.saturating_sub(margin) * 2;
    if max_dot_w < 20 || canvas_h < 16 {
        draw_small_fallback(
            buf, area_top, area_rows, cols, text, progress, palette, mode, light_bg,
        );
        return;
    }

    let max_px = ((canvas_h as f32) * 0.80).round().clamp(14.0, 44.0) as usize;
    let mut split_fallback: Option<(Vec<RasterLine>, usize)> = None;

    let mut px = max_px;
    while px >= 14 {
        let px_f = px as f32;
        let (wrapped, had_split) = wrap_ttf_text(ttf, text, px_f, max_dot_w);
        let est_line_h = (px_f * 1.05).floor() as usize;
        if wrapped.len() * est_line_h <= canvas_h + 6 {
            let rasters: Vec<RasterLine> = wrapped
                .iter()
                .map(|line| ttf.rasterize_line(line, px_f))
                .collect();
            let gap_y = 2usize;
            let total_h = rasters.iter().map(|r| r.height).sum::<usize>()
                + rasters.len().saturating_sub(1) * gap_y;
            let fits_w = rasters.iter().all(|r| r.width <= canvas_w);

            if fits_w && total_h <= canvas_h {
                if !had_split {
                    render_ttf_lines(
                        buf, cols, area_top, area_rows, &rasters, gap_y, progress, palette, mode,
                        light_bg,
                    );
                    return;
                }
                if split_fallback.is_none() {
                    split_fallback = Some((rasters, gap_y));
                }
            }
        }
        if px <= 14 {
            break;
        }
        px = px.saturating_sub(2).max(14);
    }

    if let Some((rasters, gap_y)) = split_fallback {
        render_ttf_lines(
            buf, cols, area_top, area_rows, &rasters, gap_y, progress, palette, mode, light_bg,
        );
        return;
    }

    render_ttf_paged(
        buf, cols, area_top, area_rows, text, max_dot_w, progress, palette, mode, light_bg, ttf,
    );
}

fn wrap_ttf_text(ttf: &TrueTypeFont, text: &str, px: f32, max_w: usize) -> (Vec<String>, bool) {
    let mut lines = Vec::new();
    let mut current = String::new();
    let mut had_split = false;

    for word in text.split_whitespace() {
        if current.is_empty() {
            if ttf.measure_width(word, px) <= max_w {
                current.push_str(word);
            } else {
                had_split = true;
                for chunk in split_long_word_ttf(ttf, word, px, max_w) {
                    if !current.is_empty() {
                        lines.push(std::mem::take(&mut current));
                    }
                    current = chunk;
                }
            }
        } else {
            let candidate = format!("{current} {word}");
            if ttf.measure_width(&candidate, px) <= max_w {
                current = candidate;
            } else {
                lines.push(std::mem::take(&mut current));
                if ttf.measure_width(word, px) <= max_w {
                    current.push_str(word);
                } else {
                    had_split = true;
                    for chunk in split_long_word_ttf(ttf, word, px, max_w) {
                        if !current.is_empty() {
                            lines.push(std::mem::take(&mut current));
                        }
                        current = chunk;
                    }
                }
            }
        }
    }

    if !current.is_empty() || lines.is_empty() {
        lines.push(current);
    }
    (lines, had_split)
}

fn split_long_word_ttf(ttf: &TrueTypeFont, word: &str, px: f32, max_w: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for ch in word.chars() {
        let mut next = cur.clone();
        next.push(ch);
        if !cur.is_empty() && ttf.measure_width(&next, px) > max_w {
            out.push(std::mem::take(&mut cur));
        }
        cur.push(ch);
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn render_ttf_lines(
    buf: &mut String,
    cols: usize,
    area_top: usize,
    area_rows: usize,
    rasters: &[RasterLine],
    gap_y: usize,
    progress: f64,
    palette: Option<&Palette>,
    mode: ColorMode,
    light_bg: bool,
) {
    let canvas_w = cols * 2;
    let canvas_h = area_rows * 4;
    let total_h = rasters.iter().map(|r| r.height).sum::<usize>()
        + rasters.len().saturating_sub(1) * gap_y;
    let total_sweep: usize = rasters.iter().map(|r| r.width).sum::<usize>().max(1);
    let sweep_pos = (total_sweep as f64 * progress).round() as usize;

    let mut canvas = vec![0u8; canvas_w * canvas_h];
    let mut cur_y = canvas_h.saturating_sub(total_h) / 2;
    let mut swept_before = 0usize;

    for raster in rasters {
        let start_x = canvas_w.saturating_sub(raster.width) / 2;
        for ry in 0..raster.height {
            let py = cur_y + ry;
            if py >= canvas_h {
                continue;
            }
            for rx in 0..raster.width {
                if !raster.mask[ry * raster.width + rx] {
                    continue;
                }
                let px = start_x + rx;
                if px >= canvas_w {
                    continue;
                }
                canvas[py * canvas_w + px] = if swept_before + rx < sweep_pos { 2 } else { 1 };
            }
        }
        cur_y += raster.height + gap_y;
        swept_before += raster.width;
    }

    flush_braille_canvas(buf, &canvas, cols, area_top, area_rows, palette, mode, light_bg);
}

#[allow(clippy::too_many_arguments)]
fn render_ttf_paged(
    buf: &mut String,
    cols: usize,
    area_top: usize,
    area_rows: usize,
    text: &str,
    max_dot_w: usize,
    progress: f64,
    palette: Option<&Palette>,
    mode: ColorMode,
    light_bg: bool,
    ttf: &TrueTypeFont,
) {
    let canvas_h = area_rows * 4;
    let gap_y = 2usize;
    let page_px = ((canvas_h as f32) * 0.42).round().clamp(14.0, 22.0);
    let (wrapped, _) = wrap_ttf_text(ttf, text, page_px, max_dot_w);
    let rasters: Vec<RasterLine> = wrapped
        .iter()
        .map(|line| ttf.rasterize_line(line, page_px))
        .collect();
    if rasters.is_empty() {
        return;
    }

    // Split long lines into static pages without horizontal scrolling so Braille dots don't shimmer.
    let mut pages: Vec<(usize, usize)> = Vec::new();
    let mut start = 0usize;
    while start < rasters.len() {
        let mut end = start + 1;
        let mut h = rasters[start].height;
        while end < rasters.len() && h + gap_y + rasters[end].height <= canvas_h {
            h += gap_y + rasters[end].height;
            end += 1;
        }
        pages.push((start, end));
        start = end;
    }

    let total_w: usize = rasters.iter().map(|r| r.width).sum::<usize>().max(1);
    let target = total_w as f64 * progress.clamp(0.0, 1.0);
    let mut before = 0.0f64;
    let mut chosen = (0usize, rasters.len(), 0.0f64);

    for (idx, &(s, e)) in pages.iter().enumerate() {
        let page_w: usize = rasters[s..e].iter().map(|r| r.width).sum::<usize>().max(1);
        let pw = page_w as f64;
        if before + pw >= target || idx + 1 == pages.len() {
            let local_p = ((target - before) / pw).clamp(0.0, 1.0);
            chosen = (s, e, local_p);
            break;
        }
        before += pw;
    }

    let (s, e, local_p) = chosen;
    render_ttf_lines(
        buf,
        cols,
        area_top,
        area_rows,
        &rasters[s..e],
        gap_y,
        local_p,
        palette,
        mode,
        light_bg,
    );
}

#[allow(clippy::too_many_arguments)]
fn flush_braille_canvas(
    buf: &mut String,
    canvas: &[u8],
    cols: usize,
    area_top: usize,
    area_rows: usize,
    palette: Option<&Palette>,
    mode: ColorMode,
    light_bg: bool,
) {
    let sung_fg = resolve_active_fg(palette, mode, light_bg);
    let dim_fg = resolve_dim_fg(mode, light_bg);
    let canvas_w = cols * 2;

    use std::fmt::Write as _;
    for row in 0..area_rows {
        let py_base = row * 4;
        let mut col = 0usize;
        while col < cols {
            let (bits, _) = sample_braille_cell(canvas, canvas_w, col * 2, py_base);
            if bits == 0 {
                col += 1;
                continue;
            }
            let _ = write!(buf, "\x1b[{};{}H", area_top + row + 1, col + 1);
            let mut prev_style = 0u8;
            while col < cols {
                let (b, st) = sample_braille_cell(canvas, canvas_w, col * 2, py_base);
                if b == 0 {
                    break;
                }
                if st != prev_style {
                    buf.push_str("\x1b[0m");
                    if st == 2 {
                        buf.push_str(&sung_fg);
                    } else {
                        buf.push_str(dim_fg);
                    }
                    prev_style = st;
                }
                buf.push(char::from_u32(0x2800 + b as u32).unwrap_or(' '));
                col += 1;
            }
            buf.push_str("\x1b[0m");
        }
    }
}

#[inline]
fn sample_braille_cell(canvas: &[u8], canvas_w: usize, px_base: usize, py_base: usize) -> (u8, u8) {
    let mut bits = 0u8;
    let mut sung = 0u8;
    let mut dim = 0u8;
    for dx in 0..2 {
        let px = px_base + dx;
        for dy in 0..4 {
            let v = canvas[(py_base + dy) * canvas_w + px];
            if v != 0 {
                bits |= BRAILLE_BITS[dx][dy];
                if v == 2 {
                    sung += 1;
                } else {
                    dim += 1;
                }
            }
        }
    }
    let style = if sung >= dim { 2 } else { 1 };
    (bits, style)
}

#[allow(clippy::too_many_arguments)]
fn render_wrapped_block(
    buf: &mut String,
    cols: usize,
    area_top: usize,
    area_rows: usize,
    wrapped: &[String],
    scale: usize,
    progress: f64,
    palette: Option<&Palette>,
    mode: ColorMode,
    light_bg: bool,
) {
    let line_h = GLYPH_H * scale;
    let gap_y = scale * 2;
    let total_h = wrapped.len() * line_h + wrapped.len().saturating_sub(1) * gap_y;

    let row_widths: Vec<usize> = wrapped
        .iter()
        .map(|l| line_pixel_width_len(l.chars().count(), scale))
        .collect();
    let total_sweep: usize = row_widths.iter().sum::<usize>().max(1);
    let sweep_pos = (total_sweep as f64 * progress).round() as usize;

    let canvas_w = cols;
    let canvas_h = area_rows * 2;
    let mut canvas = vec![0u8; canvas_w * canvas_h];
    let start_y = canvas_h.saturating_sub(total_h) / 2;
    let mut swept_before = 0usize;

    for (row_idx, line) in wrapped.iter().enumerate() {
        let rw = row_widths[row_idx];
        let start_x = canvas_w.saturating_sub(rw) / 2;
        let base_y = start_y + row_idx * (line_h + gap_y);
        let mut cursor_x = 0usize;

        for ch in line.chars() {
            let bits = font::glyph(ch);
            for (gy, &row_bits) in bits.iter().enumerate() {
                for gx in 0..GLYPH_W {
                    if (row_bits >> (GLYPH_W - 1 - gx)) & 1 == 0 {
                        continue;
                    }
                    for sy in 0..scale {
                        let py = base_y + gy * scale + sy;
                        if py >= canvas_h {
                            continue;
                        }
                        for sx in 0..scale {
                            let local_x = cursor_x + gx * scale + sx;
                            let px = start_x + local_x;
                            if px >= canvas_w {
                                continue;
                            }
                            canvas[py * canvas_w + px] = if swept_before + local_x < sweep_pos { 2 } else { 1 };
                        }
                    }
                }
            }
            cursor_x += (GLYPH_W + 1) * scale;
        }
        swept_before += rw;
    }

    flush_karaoke_canvas(
        buf, &canvas, canvas_w, area_top, area_rows, palette, mode, light_bg,
    );
}

#[allow(clippy::too_many_arguments)]
fn render_pixel_paged(
    buf: &mut String,
    cols: usize,
    area_top: usize,
    area_rows: usize,
    wrapped: &[String],
    per_page: usize,
    progress: f64,
    palette: Option<&Palette>,
    mode: ColorMode,
    light_bg: bool,
) {
    let total_chars: usize = wrapped.iter().map(|l| l.chars().count()).sum::<usize>().max(1);
    let target = total_chars as f64 * progress.clamp(0.0, 1.0);
    let chunks: Vec<&[String]> = wrapped.chunks(per_page.max(1)).collect();
    let mut before = 0.0f64;

    for (idx, chunk) in chunks.iter().enumerate() {
        let cw: usize = chunk.iter().map(|l| l.chars().count()).sum::<usize>().max(1);
        let pw = cw as f64;
        if before + pw >= target || idx + 1 == chunks.len() {
            let local_p = ((target - before) / pw).clamp(0.0, 1.0);
            render_wrapped_block(
                buf, cols, area_top, area_rows, chunk, 1, local_p, palette, mode, light_bg,
            );
            return;
        }
        before += pw;
    }
}

#[allow(clippy::too_many_arguments)]
fn flush_karaoke_canvas(
    buf: &mut String,
    canvas: &[u8],
    canvas_w: usize,
    area_top: usize,
    area_rows: usize,
    palette: Option<&Palette>,
    mode: ColorMode,
    light_bg: bool,
) {
    let sung_fg = resolve_active_fg(palette, mode, light_bg);
    let sung_bg = resolve_active_bg(palette, mode, light_bg);
    let dim_fg = resolve_dim_fg(mode, light_bg);
    let dim_bg = resolve_dim_bg(mode, light_bg);

    use std::fmt::Write as _;
    for row in 0..area_rows {
        let py0 = row * 2;
        let py1 = py0 + 1;
        let mut x = 0usize;
        while x < canvas_w {
            let top = canvas[py0 * canvas_w + x];
            let bot = canvas[py1 * canvas_w + x];
            if top == 0 && bot == 0 {
                x += 1;
                continue;
            }
            let _ = write!(buf, "\x1b[{};{}H", area_top + row + 1, x + 1);
            let mut prev_state = (0u8, 0u8);
            while x < canvas_w {
                let t = canvas[py0 * canvas_w + x];
                let b = canvas[py1 * canvas_w + x];
                if t == 0 && b == 0 {
                    break;
                }
                let state = (t, b);
                if state != prev_state {
                    buf.push_str("\x1b[0m");
                    match state {
                        (2, 2) | (2, 0) | (0, 2) => buf.push_str(&sung_fg),
                        (1, 1) | (1, 0) | (0, 1) => buf.push_str(dim_fg),
                        (2, 1) => {
                            buf.push_str(&sung_fg);
                            buf.push_str(dim_bg);
                        }
                        (1, 2) => {
                            buf.push_str(dim_fg);
                            buf.push_str(&sung_bg);
                        }
                        _ => {}
                    }
                    prev_state = state;
                }
                let ch = match state {
                    (2, 2) | (1, 1) => '█',
                    (2, 0) | (1, 0) | (2, 1) | (1, 2) => '▀',
                    (0, 2) | (0, 1) => '▄',
                    _ => ' ',
                };
                buf.push(ch);
                x += 1;
            }
            buf.push_str("\x1b[0m");
        }
    }
}

fn line_pixel_width_len(chars_count: usize, scale: usize) -> usize {
    if chars_count == 0 {
        0
    } else {
        (chars_count * (GLYPH_W + 1) - 1) * scale
    }
}

fn resolve_active_fg(palette: Option<&Palette>, mode: ColorMode, light_bg: bool) -> String {
    if mode == ColorMode::Mono {
        return "\x1b[1m".to_string();
    }
    let Some(pal) = palette else {
        // Without a theme, use native bold terminal color so text works on both dark and light backgrounds.
        return "\x1b[1m".to_string();
    };
    let (r, g, b) = pal.sample_for_bg(0.90, light_bg);
    match mode {
        ColorMode::Truecolor | ColorMode::Auto => format!("\x1b[1;38;2;{r};{g};{b}m"),
        ColorMode::Ansi256 => format!("\x1b[1;38;5;{}m", rgb_to_ansi256(r, g, b)),
        ColorMode::Ansi16 => {
            let idx = rgb_to_ansi16(r, g, b);
            let code = if idx < 8 { 30 + idx } else { 90 + (idx - 8) };
            format!("\x1b[1;{code}m")
        }
        ColorMode::Mono => "\x1b[1m".to_string(),
    }
}

fn resolve_dim_fg(mode: ColorMode, light_bg: bool) -> &'static str {
    if !light_bg {
        return "\x1b[2m";
    }
    match mode {
        ColorMode::Truecolor | ColorMode::Auto => "\x1b[38;2;126;116;120m",
        ColorMode::Ansi256 => "\x1b[38;5;244m",
        ColorMode::Ansi16 => "\x1b[90m",
        ColorMode::Mono => "\x1b[2m",
    }
}

fn resolve_dim_bg(mode: ColorMode, light_bg: bool) -> &'static str {
    if light_bg {
        match mode {
            ColorMode::Truecolor | ColorMode::Auto => "\x1b[48;2;126;116;120m",
            ColorMode::Ansi256 => "\x1b[48;5;244m",
            ColorMode::Ansi16 | ColorMode::Mono => "\x1b[100m",
        }
    } else {
        match mode {
            ColorMode::Truecolor | ColorMode::Auto => "\x1b[48;2;96;96;104m",
            ColorMode::Ansi256 => "\x1b[48;5;242m",
            ColorMode::Ansi16 | ColorMode::Mono => "\x1b[100m",
        }
    }
}

fn resolve_active_bg(palette: Option<&Palette>, mode: ColorMode, light_bg: bool) -> String {
    let default_bg = if light_bg {
        match mode {
            ColorMode::Truecolor | ColorMode::Auto => "\x1b[48;2;36;30;34m",
            ColorMode::Ansi256 => "\x1b[48;5;235m",
            ColorMode::Ansi16 | ColorMode::Mono => "\x1b[40m",
        }
    } else {
        "\x1b[107m"
    };
    if mode == ColorMode::Mono {
        return default_bg.to_string();
    }
    let Some(pal) = palette else {
        return default_bg.to_string();
    };
    let (r, g, b) = pal.sample_for_bg(0.88, light_bg);
    match mode {
        ColorMode::Truecolor | ColorMode::Auto => format!("\x1b[48;2;{r};{g};{b}m"),
        ColorMode::Ansi256 => format!("\x1b[48;5;{}m", rgb_to_ansi256(r, g, b)),
        ColorMode::Ansi16 => {
            let idx = rgb_to_ansi16(r, g, b);
            let code = if idx < 8 { 40 + idx } else { 100 + (idx - 8) };
            format!("\x1b[{code}m")
        }
        ColorMode::Mono => default_bg.to_string(),
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_small_fallback(
    buf: &mut String,
    area_top: usize,
    area_rows: usize,
    cols: usize,
    text: &str,
    progress: f64,
    palette: Option<&Palette>,
    mode: ColorMode,
    light_bg: bool,
) {
    use std::fmt::Write as _;
    let max_w = cols.saturating_sub(4).max(8);
    let wrapped = wrap_text(text, max_w);
    let total_chars: usize = wrapped.iter().map(|l| l.chars().count()).sum();
    let total_lit = ((total_chars as f64 * progress).round() as usize).min(total_chars);
    let start_y = area_top + area_rows.saturating_sub(wrapped.len()) / 2;
    let active = resolve_active_fg(palette, mode, light_bg);
    let dim = resolve_dim_fg(mode, light_bg);

    let mut seen = 0usize;
    for (i, line) in wrapped.iter().enumerate() {
        let row = start_y + i;
        if row >= area_top + area_rows {
            break;
        }
        let chars: Vec<char> = line.chars().collect();
        let lit = total_lit.saturating_sub(seen).min(chars.len());
        let col = cols.saturating_sub(chars.len()) / 2;
        let _ = write!(buf, "\x1b[{};{}H\x1b[0m", row + 1, col + 1);
        if lit > 0 {
            buf.push_str(&active);
            for &c in &chars[..lit] {
                buf.push(c);
            }
            buf.push_str("\x1b[0m");
        }
        if lit < chars.len() {
            buf.push_str(dim);
            for &c in &chars[lit..] {
                buf.push(c);
            }
            buf.push_str("\x1b[0m");
        }
        seen += chars.len();
    }
}

fn draw_status_screen<W: Write>(
    writer: &mut W,
    cols: usize,
    rows: usize,
    header: &str,
    message: &str,
    opts: &EchoTypeOptions,
) -> io::Result<()> {
    let mut buf = String::with_capacity(512);
    buf.push_str("\x1b[?2026h\x1b[0m\x1b[2J");
    let mid = rows / 2;
    let mode = opts.color_mode.resolve(opts.color);
    write_centered_bold(
        &mut buf,
        mid.saturating_sub(1),
        cols,
        &truncate_chars(header, cols.saturating_sub(4)),
    );
    write_centered_dim(
        &mut buf,
        mid + 1,
        cols,
        &truncate_chars(message, cols.saturating_sub(4)),
        mode,
        opts.light_bg,
    );
    buf.push_str("\x1b[0m\x1b[?2026l");
    writer.write_all(buf.as_bytes())?;
    writer.flush()
}

fn write_centered_bold(buf: &mut String, row: usize, cols: usize, text: &str) {
    use std::fmt::Write as _;
    let len = text.chars().count();
    let col = cols.saturating_sub(len) / 2;
    let _ = write!(buf, "\x1b[{};{}H\x1b[0m\x1b[1m{text}\x1b[0m", row + 1, col + 1);
}

fn write_centered_dim(
    buf: &mut String,
    row: usize,
    cols: usize,
    text: &str,
    mode: ColorMode,
    light_bg: bool,
) {
    use std::fmt::Write as _;
    let len = text.chars().count();
    let col = cols.saturating_sub(len) / 2;
    let dim = resolve_dim_fg(mode, light_bg);
    let _ = write!(buf, "\x1b[{};{}H\x1b[0m{dim}{text}\x1b[0m", row + 1, col + 1);
}

fn wrap_text(text: &str, max_width: usize) -> Vec<String> {
    if max_width == 0 {
        return vec![String::new()];
    }
    let mut lines = Vec::new();
    let mut current = String::new();
    let mut current_len = 0usize;

    for word in text.split_whitespace() {
        let wlen = word.chars().count();
        if current_len == 0 {
            if wlen <= max_width {
                current.push_str(word);
                current_len = wlen;
            } else {
                for chunk in split_long_word(word, max_width) {
                    let clen = chunk.chars().count();
                    if current_len > 0 {
                        lines.push(std::mem::take(&mut current));
                    }
                    current = chunk;
                    current_len = clen;
                }
            }
        } else if current_len + 1 + wlen <= max_width {
            current.push(' ');
            current.push_str(word);
            current_len += 1 + wlen;
        } else {
            lines.push(std::mem::take(&mut current));
            current_len = 0;
            if wlen <= max_width {
                current.push_str(word);
                current_len = wlen;
            } else {
                for chunk in split_long_word(word, max_width) {
                    let clen = chunk.chars().count();
                    if current_len > 0 {
                        lines.push(std::mem::take(&mut current));
                    }
                    current = chunk;
                    current_len = clen;
                }
            }
        }
    }
    if !current.is_empty() || lines.is_empty() {
        lines.push(current);
    }
    lines
}

fn split_long_word(word: &str, max_width: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut count = 0;
    for ch in word.chars() {
        if count >= max_width {
            out.push(std::mem::take(&mut cur));
            count = 0;
        }
        cur.push(ch);
        count += 1;
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn find_active_line(lines: &[LyricLine], pos: f64) -> Option<usize> {
    let mut found = None;
    for (i, line) in lines.iter().enumerate() {
        if line.time_secs <= pos + 0.05 {
            found = Some(i);
        } else {
            break;
        }
    }
    found
}

fn truncate_chars(s: &str, max: usize) -> String {
    if max == 0 {
        return String::new();
    }
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i >= max {
            break;
        }
        out.push(ch);
    }
    out
}

fn format_time(secs: f64) -> String {
    let total = secs.max(0.0) as u64;
    format!("{:02}:{:02}", total / 60, total % 60)
}

pub fn parse_lrc(input: &str) -> Vec<LyricLine> {
    let mut result = Vec::new();
    for raw_line in input.lines() {
        let mut rest = raw_line.trim();
        let mut times = Vec::new();
        while rest.starts_with('[') {
            let Some(end) = rest.find(']') else {
                break;
            };
            let tag = &rest[1..end];
            if let Some(secs) = parse_lrc_timestamp(tag) {
                times.push(secs);
                rest = &rest[end + 1..];
            } else {
                break;
            }
        }
        let (text, words) = parse_enhanced_text(rest.trim());
        for time_secs in times {
            result.push(LyricLine {
                time_secs,
                text: text.clone(),
                words: words.clone(),
            });
        }
    }
    result.sort_by(|a, b| a.time_secs.total_cmp(&b.time_secs));
    result
}

fn parse_enhanced_text(raw: &str) -> (String, Vec<(f64, usize)>) {
    let mut clean = String::with_capacity(raw.len());
    let mut words = Vec::new();
    let mut rest = raw;

    while let Some(open) = rest.find('<') {
        clean.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        if let Some(close) = after.find('>') {
            let tag = &after[..close];
            if let Some(secs) = parse_lrc_timestamp(tag) {
                words.push((secs, clean.chars().count()));
                rest = &after[close + 1..];
                continue;
            }
        }
        clean.push('<');
        rest = after;
    }
    clean.push_str(rest);

    let trimmed = clean.trim();
    let lead = clean.len() - clean.trim_start().len();
    let lead_chars = clean[..lead].chars().count();
    let max_chars = trimmed.chars().count();
    for (_, offset) in &mut words {
        *offset = offset.saturating_sub(lead_chars).min(max_chars);
    }
    (trimmed.to_string(), words)
}

fn parse_lrc_timestamp(tag: &str) -> Option<f64> {
    let (min_s, sec_s) = tag.split_once(':')?;
    let mins: f64 = min_s.trim().parse().ok()?;
    let secs: f64 = sec_s.trim().parse().ok()?;
    Some(mins * 60.0 + secs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn echotype_light_bg_avoids_white_bg_and_bright_white_fg() {
        for mode in [
            ColorMode::Truecolor,
            ColorMode::Ansi256,
            ColorMode::Ansi16,
            ColorMode::Mono,
        ] {
            let bg = resolve_active_bg(None, mode, true);
            assert!(
                !bg.contains("107m"),
                "light_bg active_bg must not emit bright white 107m: {bg}"
            );
        }

        let mut header = String::new();
        write_centered_bold(&mut header, 0, 40, "tty-fx echotype");
        assert!(!header.contains("97m"));
        assert!(header.contains("\x1b[1m"));
    }

    #[test]
    fn echotype_pixel_fallback_uses_dark_ink_on_light_bg() {
        // 4 cols x 2 pixel rows (1 terminal row) with mixed (1, 2) and (2, 1) cells.
        let canvas = vec![2, 1, 2, 0, 1, 2, 2, 0];
        let mut buf = String::new();
        flush_karaoke_canvas(&mut buf, &canvas, 4, 0, 1, None, ColorMode::Truecolor, true);
        assert!(!buf.contains("107m"));
        assert!(buf.contains("\x1b[48;2;36;30;34m"));
        assert!(buf.contains("\x1b[38;2;126;116;120m"));
    }

    #[test]
    fn echotype_explicit_theme_stays_readable_on_light_bg() {
        let fire = Palette::from_theme("fire").expect("fire");
        let fg = resolve_active_fg(Some(&fire), ColorMode::Truecolor, true);
        assert!(!fg.contains("255;255;255"));
    }
}
