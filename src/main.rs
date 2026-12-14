mod audio;
mod clock;
mod config;
mod echotype;
mod font;
mod frame;
mod media;
mod palette;
mod render;
mod scenes;
mod textfx;

use std::env;
use std::io::{self, Write};
use std::panic;
use std::path::Path;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use clap::Parser;
use crossterm::cursor;
use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use crossterm::execute;
use crossterm::terminal::{self, EnterAlternateScreen, LeaveAlternateScreen};

use crate::audio::AudioOptions;
use crate::clock::ClockOptions;
use crate::echotype::EchoTypeOptions;
use crate::frame::Frame;
use crate::media::Media;
use crate::palette::{Palette, THEME_NAMES};
use crate::render::{Charset, ColorMode, Renderer};
use crate::scenes::{SCENE_NAMES, Scene};
use crate::textfx::{EFFECT_NAMES, TextFxOptions};

#[derive(Parser)]
#[command(
    name = "tty-fx",
    version,
    about = "Terminal ASCII player for video, GIFs, images, scenes, clock, audio, text effects, and karaoke lyrics"
)]
struct Cli {
    /// File, URL (mp4, gif, png), scene (fire, donut...), audio, clock, echotype, or text
    target: Vec<String>,

    /// Force color output (adapts to terminal by default)
    #[arg(short, long)]
    color: bool,

    /// Classic monochrome ASCII
    #[arg(long)]
    mono: bool,

    /// Terminal color depth: auto, truecolor, 256, 16, mono
    #[arg(long, value_name = "MODE")]
    color_mode: Option<String>,

    /// Character style: ascii, dense, blocks, braille
    #[arg(short = 'm', long, value_name = "STYLE")]
    charset: Option<String>,

    /// Custom dark-to-bright character ramp
    #[arg(long, value_name = "CHARS")]
    chars: Option<String>,

    /// Built-in palette: gruvbox, catppuccin, nord, amber, phosphor, fire, ocean
    #[arg(short, long, value_name = "THEME")]
    theme: Option<String>,

    /// Custom comma-separated hex gradient (#ff2200,#ffee00)
    #[arg(short, long, value_name = "HEX,...")]
    gradient: Option<String>,

    /// Frame rate
    #[arg(short, long)]
    fps: Option<u32>,

    /// Invert brightness
    #[arg(short, long)]
    invert: bool,

    /// Fill the whole terminal without black bars
    #[arg(long)]
    fill: bool,

    /// Play media or text once and exit
    #[arg(long)]
    once: bool,

    /// Target MPRIS player for echotype (e.g. spotify or firefox)
    #[arg(long, value_name = "NAME")]
    player: Option<String>,

    /// Typing speed for echotype (characters per second)
    #[arg(long, default_value_t = 28.0)]
    speed: f32,

    /// Hide header, date, and timer in echotype and clock
    #[arg(long)]
    clean: bool,

    /// Force large TrueType rendering in text mode
    #[arg(long)]
    big: bool,

    /// Keep plain terminal characters in text mode
    #[arg(long)]
    raw: bool,

    /// Path to TTF/OTF font for echotype, clock, and text (system font by default)
    #[arg(long, value_name = "PATH")]
    font: Option<String>,

    /// Audio source for audio mode (system output by default)
    #[arg(long, value_name = "NAME")]
    source: Option<String>,

    /// List built-in scenes, effects, and themes
    #[arg(long)]
    list: bool,

    /// Create starter config at ~/.config/tty-fx/config.toml
    #[arg(long)]
    init_config: bool,
}

pub struct TerminalGuard;

impl TerminalGuard {
    pub fn enter() -> Result<Self, String> {
        terminal::enable_raw_mode().map_err(|e| format!("failed to enable raw mode: {e}"))?;
        let mut stdout = io::stdout();
        if let Err(e) = execute!(stdout, EnterAlternateScreen, cursor::Hide) {
            let _ = terminal::disable_raw_mode();
            return Err(format!("failed to switch terminal screen: {e}"));
        }
        Ok(Self)
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let mut stdout = io::stdout();
        let _ = write!(stdout, "\x1b[0m\x1b[?2026l");
        let _ = execute!(stdout, cursor::Show, LeaveAlternateScreen);
        let _ = terminal::disable_raw_mode();
    }
}

fn install_panic_hook() {
    let prev = panic::take_hook();
    panic::set_hook(Box::new(move |info| {
        let mut stdout = io::stdout();
        let _ = write!(stdout, "\x1b[0m\x1b[?2026l");
        let _ = execute!(stdout, cursor::Show, LeaveAlternateScreen);
        let _ = terminal::disable_raw_mode();
        prev(info);
    }));
}

fn main() -> ExitCode {
    install_panic_hook();
    if let Err(msg) = run() {
        eprintln!("tty-fx: {msg}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

fn run() -> Result<(), String> {
    let cli = Cli::parse();

    if cli.list {
        println!("Scenes:  {}", SCENE_NAMES.join(", "));
        println!("Themes:  {}", THEME_NAMES.join(", "));
        println!("Styles:  ascii, dense, blocks, braille");
        println!("Text:    {} (tty-fx text [effect] \"text\")", EFFECT_NAMES.join(", "));
        println!("Modes:   audio (visualizer), clock (digital clock), echotype (synced lyrics)");
        return Ok(());
    }

    if cli.init_config {
        let path = config::write_default_config()?;
        println!("Config created: {}", path.display());
        return Ok(());
    }

    let cfg = config::load_config()?;

    let palette = resolve_palette(&cli, &cfg)?;
    let explicit_color = cli.color || cli.theme.is_some() || cli.gradient.is_some();
    let no_color_env = env::var_os("NO_COLOR").is_some();

    let mut color_enabled = if cli.mono {
        false
    } else if explicit_color {
        true
    } else if no_color_env {
        false
    } else {
        cfg.color.unwrap_or(true)
    };

    let color_mode_cfg = match cli.color_mode.as_deref().or(cfg.color_mode.as_deref()) {
        Some(s) => ColorMode::parse(s)?,
        None => ColorMode::Auto,
    };

    let mut charset = if let Some(custom) = cli.chars.or(cfg.chars) {
        let chars: Vec<char> = custom.chars().collect();
        if chars.len() < 2 {
            return Err("--chars requires at least 2 characters".to_string());
        }
        Charset::Custom(chars)
    } else if let Some(style) = cli.charset.or(cfg.charset) {
        Charset::parse(&style)?
    } else {
        Charset::Ascii
    };

    let fps = cli.fps.or(cfg.fps).unwrap_or(30).clamp(1, 120);
    let mut invert = cli.invert || cfg.invert.unwrap_or(false);
    let fill = cli.fill || cfg.fill.unwrap_or(false);
    let looping = !cli.once;

    let first = cli
        .target
        .first()
        .cloned()
        .or(cfg.default)
        .unwrap_or_else(|| "fire".to_string());

    if first.eq_ignore_ascii_case("audio")
        || first.eq_ignore_ascii_case("cava")
        || first.eq_ignore_ascii_case("viz")
    {
        let audio_fps = cli.fps.or(cfg.fps).unwrap_or(60).clamp(1, 120);
        return audio::run(AudioOptions {
            source: cli.source,
            color: color_enabled,
            color_mode: color_mode_cfg,
            palette,
            fps: audio_fps,
        });
    }

    if first.eq_ignore_ascii_case("clock") {
        return clock::run(ClockOptions {
            color: color_enabled,
            color_mode: color_mode_cfg,
            palette,
            clean: cli.clean,
            font: cli.font.or(cfg.font),
        });
    }

    if first.eq_ignore_ascii_case("text") {
        let big = if cli.raw {
            Some(false)
        } else if cli.big {
            Some(true)
        } else {
            None
        };
        return textfx::run(TextFxOptions {
            args: cli.target[1..].to_vec(),
            color: color_enabled,
            color_mode: color_mode_cfg,
            palette,
            fps,
            looping,
            big,
            font: cli.font.or(cfg.font),
        });
    }

    if first.eq_ignore_ascii_case("echotype") {
        let rest = if cli.target.len() > 1 {
            Some(cli.target[1..].join(" "))
        } else {
            None
        };
        return echotype::run(EchoTypeOptions {
            input: rest,
            player: cli.player,
            speed_cps: cli.speed,
            color: color_enabled,
            color_mode: color_mode_cfg,
            palette,
            clean: cli.clean,
            font: cli.font.or(cfg.font),
        });
    }

    let (cols0, rows0) = terminal::size().unwrap_or((80, 24));
    let (pw0, ph0) = charset.pixel_size(cols0 as usize, rows0 as usize);

    enum Source {
        Scene(Scene),
        Media(Media),
    }

    let mut source = if media::is_url(&first) || Path::new(&first).exists() {
        let media = Media::open(
            &first,
            pw0,
            ph0,
            fps,
            fill,
            charset.cell_aspect(),
            looping,
        )?;
        Source::Media(media)
    } else if let Some(scene) = Scene::from_name(&first) {
        Source::Scene(scene)
    } else {
        return Err(format!(
            "file not found and unknown scene '{first}'. Run 'tty-fx --list' to see available options"
        ));
    };

    let _guard = TerminalGuard::enter()?;
    let mut stdout = io::stdout().lock();
    let mut renderer = Renderer::new(cols0 as usize, rows0 as usize);
    let mut scene_frame = Frame::new(pw0, ph0);
    let mut paused = false;
    let mut static_drawn = false;

    let frame_time = Duration::from_secs_f64(1.0 / fps as f64);
    let mut last_tick = Instant::now();

    loop {
        let loop_start = Instant::now();
        let (cols, rows) = terminal::size().unwrap_or((80, 24));
        let (cols, rows) = (cols as usize, rows as usize);
        let (pw, ph) = charset.pixel_size(cols, rows);

        if pw != scene_frame.width || ph != scene_frame.height {
            scene_frame.resize(pw, ph);
            renderer.resize(cols, rows);
            static_drawn = false;
        }

        let mut quit = false;
        while event::poll(Duration::ZERO).unwrap_or(false) {
            match event::read() {
                Ok(Event::Resize(nc, nr)) => {
                    renderer.resize(nc as usize, nr as usize);
                    static_drawn = false;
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
                    KeyCode::Char('c') => {
                        color_enabled = !color_enabled;
                        renderer.invalidate();
                        static_drawn = false;
                    }
                    KeyCode::Char('m') => {
                        charset = charset.next();
                        renderer.invalidate();
                        static_drawn = false;
                    }
                    KeyCode::Char('i') => {
                        invert = !invert;
                        renderer.invalidate();
                        static_drawn = false;
                    }
                    KeyCode::Right => {
                        if let Source::Scene(ref mut s) = source {
                            *s = switch_scene(s.name(), 1);
                            renderer.invalidate();
                        }
                    }
                    KeyCode::Left => {
                        if let Source::Scene(ref mut s) = source {
                            *s = switch_scene(s.name(), -1);
                            renderer.invalidate();
                        }
                    }
                    KeyCode::Char(d @ '1'..='9') => {
                        if let Source::Scene(ref mut s) = source {
                            let idx = (d as u8 - b'1') as usize;
                            if let Some(&name) = SCENE_NAMES.get(idx) {
                                if let Some(next) = Scene::from_name(name) {
                                    *s = next;
                                    renderer.invalidate();
                                }
                            }
                        }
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
        let dt = now.duration_since(last_tick);
        last_tick = now;

        let resolved_color = color_mode_cfg.resolve(color_enabled);
        let (pw, ph) = charset.pixel_size(cols, rows);
        if pw != scene_frame.width || ph != scene_frame.height {
            scene_frame.resize(pw, ph);
        }

        match source {
            Source::Scene(ref mut scene) => {
                if !paused {
                    let dt_secs = dt.as_secs_f32().clamp(0.001, 0.1);
                    scene.step(&mut scene_frame, dt_secs, charset.cell_aspect());
                }
                renderer
                    .draw(
                        &mut stdout,
                        &scene_frame,
                        &charset,
                        resolved_color,
                        palette.as_ref(),
                        invert,
                    )
                    .map_err(|e| format!("output error: {e}"))?;
            }
            Source::Media(ref mut media) => {
                let is_static = media.is_static();
                if !paused && (!is_static || !static_drawn) {
                    match media.next_frame(dt, pw, ph, fill, charset.cell_aspect())? {
                        Some(frame) => {
                            renderer
                                .draw(
                                    &mut stdout,
                                    &frame,
                                    &charset,
                                    resolved_color,
                                    palette.as_ref(),
                                    invert,
                                )
                                .map_err(|e| format!("output error: {e}"))?;
                            if is_static {
                                static_drawn = true;
                            }
                        }
                        None => break,
                    }
                }
            }
        }

        let spent = loop_start.elapsed();
        if spent < frame_time {
            let sleep_for = frame_time - spent;
            let _ = event::poll(sleep_for);
        }
    }

    Ok(())
}

fn resolve_palette(cli: &Cli, cfg: &config::FileConfig) -> Result<Option<Palette>, String> {
    if let Some(ref raw) = cli.gradient {
        let items: Vec<String> = raw.split(',').map(|s| s.trim().to_string()).collect();
        return Ok(Some(Palette::from_hex_list(&items)?));
    }
    if let Some(ref name) = cli.theme {
        return Palette::from_theme(name)
            .map(Some)
            .ok_or_else(|| format!("unknown theme '{name}', available: {}", THEME_NAMES.join(", ")));
    }
    if let Some(ref items) = cfg.gradient {
        return Ok(Some(Palette::from_hex_list(items)?));
    }
    if let Some(ref name) = cfg.theme {
        return Palette::from_theme(name)
            .map(Some)
            .ok_or_else(|| format!("unknown theme in config '{name}'"));
    }
    Ok(None)
}

fn switch_scene(current: &str, delta: isize) -> Scene {
    let idx = SCENE_NAMES.iter().position(|&n| n == current).unwrap_or(0) as isize;
    let next = (idx + delta).rem_euclid(SCENE_NAMES.len() as isize) as usize;
    Scene::from_name(SCENE_NAMES[next]).expect("scene exists")
}
