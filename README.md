# tty-fx

Single-binary Rust terminal tool for video, GIFs, images, procedural ASCII scenes, animated text effects, a digital clock, live synced karaoke lyrics, and a `cava`-style audio visualizer.

Without flags, `tty-fx` automatically detects light and dark terminal backgrounds (via OSC 11 and `COLORFGBG`), adapts color depth (truecolor, 256-color, 16-color ANSI, or monochrome when `NO_COLOR` is set), and picks the best renderer for each file (Braille with native ink for lineart, truecolor half-blocks for photos and video, with clean letterbox margins). Pass `--mono` for classic black-and-white ASCII.

## Demos

| Text effects (`text`) | Clock (`clock`) |
| :---: | :---: |
| ![tty-fx text waves demo](assets/text.gif) | ![tty-fx clock demo](assets/clock.gif) |

| Synced lyrics (`echotype`) | Built-in scenes (`donut`) |
| :---: | :---: |
| ![tty-fx echotype demo](assets/echotype.gif) | ![tty-fx donut demo](assets/scenes.gif) |

## Installation

### Cargo (crates.io)

```sh
cargo install tty-fx
```

Or install the prebuilt Linux `x86_64` binary with [`cargo-binstall`](https://github.com/cargo-bins/cargo-binstall):

```sh
cargo binstall tty-fx
```

### Prebuilt binary

Prebuilt Linux `x86_64` tarballs are available on the [Releases](https://github.com/nyavke-abs/tty-fx/releases) page. Extract the archive and place `tty-fx` in a directory on your `PATH` (for example, `~/.local/bin`).

### From source

Requires Rust (2024 edition) and `cmake`. The install script builds the release binary and installs the `man` page:

```sh
git clone https://github.com/nyavke-abs/tty-fx.git
cd tty-fx
./install.sh
```

Install into `~/.local` without `sudo`:

```sh
PREFIX="$HOME/.local" ./install.sh
```

### Arch Linux

`PKGBUILD` and `.SRCINFO` are included in the repository root. Build and install with `makepkg -si`.

After installation, read the manual with:

```sh
man tty-fx
```

## Modes

### Video, GIFs, and images

Accepts local files and direct HTTP/HTTPS URLs. Images (`png`, `jpg`, `webp`, `bmp`) and GIFs decode natively in Rust; video formats (`mp4`, `webm`, `mkv`, `mov`, `avi`) stream through system `ffmpeg`.

With zero flags, `tty-fx` profiles the media automatically: monochrome or light-background lineart renders in crisp Braille with native ink (auto-inverting light canvases when needed), while colorful photos, GIFs, and videos use truecolor half-blocks with clean letterbox margins. Explicit flags (`-m`, `--color`, `--mono`, `-i`, `--no-invert`, `--fill`) always override auto-detection.

```sh
tty-fx art.gif
tty-fx photo.png
tty-fx photo.png -m braille
tty-fx photo.png -m blocks --fill
tty-fx clip.mp4
tty-fx https://example.org/loop.gif -m blocks
tty-fx --mono clip.mp4
tty-fx --no-invert art.gif
tty-fx --fill --once video.webm
```

Set the character style with `-m` or press `m` while viewing: `ascii`, `dense`, `blocks` (half-blocks), or `braille` (2x4 Braille dots). You can also supply your own dark-to-bright ramp with `--chars " .:-=+*#%@"`.

### Procedural scenes

Nine built-in animations: `fire`, `plasma`, `waves`, `rain`, `snow`, `matrix`, `stars`, `donut`, `cube`. Running `tty-fx` with no arguments opens the default scene from your config (or `fire`).

```sh
tty-fx fire
tty-fx donut --mono
tty-fx plasma -g "#ff2200,#ffee00"
```

### Text effects (`text`)

Looping terminal text animations inspired by `ttfx` / TerminalTextEffects. Reads a string, a text file, or ASCII art from `stdin`. Pass `--once` to exit after one cycle.

Nine effects are built in: `decrypt`, `beams`, `rain`, `matrix`, `scatter`, `slide`, `waves`, `burn`, `type`. If you omit the effect name, it defaults to `decrypt`. Short text (1 to 3 lines) renders automatically with a large system TrueType font over 2x4 Braille, while multi-line ASCII art stays verbatim. Override with `--big` or `--raw`.

```sh
tty-fx text waves "nyavke"
tty-fx text beams "tty-fx" -t catppuccin
tty-fx text decrypt "Hello world" -g "#ff0080,#00ffff"
cat banner.txt | tty-fx text rain -t phosphor
```

### Synced karaoke lyrics (`echotype`)

Renders the active lyric line in large TrueType Braille with a smooth karaoke sweep. Long lines split into static pages instead of scrolling horizontally so Braille dots don't shimmer.

With no arguments, `echotype` talks directly to active Linux media players over session D-Bus (MPRIS2) and fetches synced lyrics from `lrclib.net` without `playerctl` or `curl`. Local `.lrc` files (including Enhanced LRC `<mm:ss.xx>` word tags), plain text, and `stdin` work offline.

```sh
tty-fx echotype
tty-fx echotype --player spotify -t nord
tty-fx echotype song.lrc --clean
echo "hello terminal" | tty-fx echotype --speed 20
```

### Clock (`clock`)

Large TrueType Braille digital clock with fixed-width digit slots (so the layout doesn't jitter as seconds tick) and a local date line underneath.

```sh
tty-fx clock
tty-fx clock -t nord
tty-fx clock --clean
```

### Audio visualizer (`audio`)

Real-time FFT spectrum analyzer in the style of `cava` (aliases `cava` and `viz`). Captures system output via native PipeWire (`pw-record`, follows sink changes automatically) or PulseAudio (`parec` + `pactl`). Runs a 2048-sample radix-2 FFT with auto-gain and gravity decay at 60 FPS by default.

Bars render in Braille dots by default to match `clock`, `text`, and `echotype`. Press `m` to cycle `dots`, `thin`, `mirror`, and solid `blocks`.

```sh
tty-fx audio
tty-fx cava -t ocean
tty-fx audio --source alsa_output.pci.analog-stereo.monitor
```

## Colors and themes

Without `-t` or `-g`, `tty-fx` detects light and dark terminal backgrounds (OSC 11 with `COLORFGBG` fallback) and adjusts contrast automatically across scenes, media, `text`, `clock`, `audio`, and `echotype`. Explicit themes also adapt to remain readable on light terminals.

Built-in themes (`-t`): `gruvbox`, `catppuccin`, `nord`, `amber`, `phosphor`, `fire`, `ocean`.

Custom gradients take a comma-separated hex list (`-g "#ff2200,#ffee00"`). Passing a single hex color (`-g "#ff5500"`) builds a monochrome tint ramp.

## CLI options

| Flag | Description |
| --- | --- |
| `-c`, `--color` | Force colored output |
| `--mono` | Classic monochrome mode |
| `--color-mode <MODE>` | Color depth: `auto`, `truecolor`, `256`, `16`, `mono` |
| `-m`, `--charset <STYLE>` | Style for media and scenes: `ascii`, `dense`, `blocks`, `braille` |
| `--chars <CHARS>` | Custom dark-to-bright character ramp (at least 2 characters) |
| `-t`, `--theme <THEME>` | Built-in gradient theme |
| `-g`, `--gradient <HEX,...>` | Custom comma-separated hex gradient |
| `-f`, `--fps <N>` | Frame rate from 1 to 120 (default 30, 60 in `audio`) |
| `-i`, `--invert` | Invert brightness |
| `--no-invert` | Disable automatic brightness inversion |
| `--fill` | Crop media to fill the whole terminal without black bars |
| `--once` | Play media or `text` once and exit |
| `--player <NAME>` | Target MPRIS player for `echotype` |
| `--speed <CPS>` | Typing speed for plain text in `echotype` (default 28) |
| `--clean` | Hide header, date, and timer in `echotype` and `clock` |
| `--big` | Force large TrueType rendering in `text` |
| `--raw` | Keep plain terminal characters in `text` |
| `--font <PATH>` | Custom TTF/OTF font for `echotype`, `clock`, and `text` |
| `--source <NAME>` | Audio source or PipeWire target for `audio` |
| `--list` | List scenes, themes, modes, and text effects |
| `--init-config` | Write a starter config file |

## Keybindings

Global:
- `q`, `Esc`, `Ctrl+C`: quit
- `Space`: pause or resume (scenes, media, `text`, `audio`, local `.lrc`)
- `c`: toggle color and monochrome

Mode-specific:
- Scenes and media: `m` (cycle charset), `i` (invert brightness), `Left`/`Right` and `1`..`9` (switch scenes)
- `text`: `Left`/`Right` and `1`..`9` (switch effects), `b` (toggle large TTF or raw text), `r` (restart animation)
- `echotype`: `+`/`-` (shift timing by 0.25s), `Left`/`Right` (seek 5s in local `.lrc`)
- `clock`: `s` (seconds), `d` (date), `f` (12h/24h format), `b` (colon blink)
- `audio`: `m` (style: `dots`, `thin`, `mirror`, `blocks`), `+`/`-` or `Up`/`Down` (gain)

## Configuration

Run `tty-fx --init-config` to create `~/.config/tty-fx/config.toml` (respects `XDG_CONFIG_HOME`). CLI flags override config values.

```toml
default = "fire"
color = true
color_mode = "auto" # auto, truecolor, 256, 16, mono
charset = "ascii"   # ascii, dense, blocks, braille
fps = 30
invert = false
fill = false

# theme = "amber"
# gradient = ["#282828", "#d79921", "#fbf1c7"]
# font = "/usr/share/fonts/TTF/OpenSans-Bold.ttf"
```

## Dependencies

Scenes, images, GIFs, `text`, `clock`, and `echotype` lyrics fetching run inside the single binary.

External binaries are only used for two optional features:
- `ffmpeg` for video playback (`mp4`, `webm`, `mkv`, `mov`, `avi`)
- `pw-record` (PipeWire) or `parec` with `pactl` (PulseAudio) for `audio`

Large text discovers system TrueType fonts via `fc-match` and common paths (Arch, Debian, Ubuntu, Fedora, macOS), falling back to a built-in 5x7 pixel font when none is found.

## Known limitations

- Live player sync in `echotype` (MPRIS2) and system audio capture in `audio` (PipeWire/PulseAudio) are Linux-only.
- Braille rendering in `clock`, `text`, `echotype`, and `audio` requires a terminal font with Braille glyphs (standard on desktop Linux and Nerd Fonts; bare Linux TTY consoles without a Braille font will show empty boxes).
- `lrclib.net` usually provides line-level timestamps rather than word-level ones, so long silent pauses between words without punctuation can cause the highlight sweep to run slightly ahead of vocals.

## License

MIT, see [LICENSE](LICENSE).
