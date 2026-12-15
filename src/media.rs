use std::fs::File;
use std::io::{BufReader, Cursor, Read};
use std::path::Path;
use std::process::{Child, ChildStdout, Command, Stdio};
use std::time::Duration;

use image::AnimationDecoder;
use image::codecs::gif::GifDecoder;

use crate::auto::{MediaProfile, TermTheme, profile_frames};
use crate::frame::{Frame, rgb_luma};

pub enum Media {
    Image {
        source: Frame,
        cached: Option<(usize, usize, bool, Frame)>,
    },
    Gif {
        frames: Vec<(Frame, Duration)>,
        index: usize,
        accum: Duration,
        looping: bool,
        finished: bool,
    },
    Video(VideoStream),
}

pub fn is_url(target: &str) -> bool {
    target.starts_with("http://") || target.starts_with("https://")
}

impl Media {
    #[allow(clippy::too_many_arguments)]
    pub fn open(
        target: &str,
        target_w: usize,
        target_h: usize,
        fps: u32,
        fill: bool,
        cell_aspect: f32,
        looping: bool,
        term_theme: TermTheme,
    ) -> Result<Self, String> {
        if is_url(target) {
            return open_url(
                target,
                target_w,
                target_h,
                fps,
                fill,
                cell_aspect,
                looping,
                term_theme,
            );
        }

        let path = Path::new(target);
        if !path.exists() {
            return Err(format!("file not found: {}", path.display()));
        }

        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();

        match ext.as_str() {
            "gif" => load_gif_file(path, looping, term_theme),
            "png" | "jpg" | "jpeg" | "webp" | "bmp" => load_image_file(path, term_theme),
            "mp4" | "webm" | "mkv" | "mov" | "avi" | "m4v" | "flv" | "ogv" | "ts" => {
                let src_dims = probe_video_dimensions(target);
                let stream = VideoStream::spawn(
                    target,
                    false,
                    target_w,
                    target_h,
                    fps,
                    fill,
                    cell_aspect,
                    looping,
                    0.0,
                    src_dims,
                )?;
                Ok(Self::Video(stream))
            }
            _ => {
                if let Ok(img) = load_image_file(path, term_theme) {
                    return Ok(img);
                }
                let src_dims = probe_video_dimensions(target);
                let stream = VideoStream::spawn(
                    target,
                    false,
                    target_w,
                    target_h,
                    fps,
                    fill,
                    cell_aspect,
                    looping,
                    0.0,
                    src_dims,
                )?;
                Ok(Self::Video(stream))
            }
        }
    }

    pub fn profile(&mut self) -> Result<MediaProfile, String> {
        match self {
            Self::Image { source, .. } => Ok(profile_frames(&[source])),
            Self::Gif { frames, .. } => {
                let n = frames.len();
                let mut samples: Vec<&Frame> = Vec::with_capacity(3);
                if n > 0 {
                    samples.push(&frames[0].0);
                }
                if n >= 3 {
                    samples.push(&frames[n / 3].0);
                    samples.push(&frames[(2 * n) / 3].0);
                } else if n == 2 {
                    samples.push(&frames[1].0);
                }
                Ok(profile_frames(&samples))
            }
            Self::Video(stream) => {
                if let Some(first) = stream.peek_first_frame()? {
                    Ok(profile_frames(&[first]))
                } else {
                    Ok(profile_frames(&[]))
                }
            }
        }
    }

    pub fn next_frame(
        &mut self,
        dt: Duration,
        target_w: usize,
        target_h: usize,
        fill: bool,
        cell_aspect: f32,
    ) -> Result<Option<Frame>, String> {
        match self {
            Self::Image { source, cached } => {
                let needs_rebuild = match cached {
                    Some((w, h, f, _)) => *w != target_w || *h != target_h || *f != fill,
                    None => true,
                };
                if needs_rebuild {
                    let fitted = source.fit_into(target_w, target_h, fill, cell_aspect);
                    *cached = Some((target_w, target_h, fill, fitted));
                }
                Ok(cached.as_ref().map(|(_, _, _, frame)| frame.clone()))
            }
            Self::Gif {
                frames,
                index,
                accum,
                looping,
                finished,
            } => {
                if *finished || frames.is_empty() {
                    return Ok(None);
                }
                *accum += dt;
                let delay = frames[*index].1;
                if *accum >= delay {
                    *accum = accum.saturating_sub(delay);
                    if *index + 1 < frames.len() {
                        *index += 1;
                    } else if *looping {
                        *index = 0;
                    } else {
                        *finished = true;
                        return Ok(None);
                    }
                }
                Ok(Some(frames[*index].0.fit_into(
                    target_w,
                    target_h,
                    fill,
                    cell_aspect,
                )))
            }
            Self::Video(stream) => {
                stream.ensure_geometry(target_w, target_h, fill, cell_aspect)?;
                stream.read_frame()
            }
        }
    }

    pub fn is_static(&self) -> bool {
        matches!(self, Self::Image { .. })
    }
}

#[allow(clippy::too_many_arguments)]
fn open_url(
    url: &str,
    target_w: usize,
    target_h: usize,
    fps: u32,
    fill: bool,
    cell_aspect: f32,
    looping: bool,
    term_theme: TermTheme,
) -> Result<Media, String> {
    let ext = url_extension(url);
    match ext.as_str() {
        "gif" => {
            let bytes = download_url(url)?;
            load_gif_reader(Cursor::new(bytes), url, looping, term_theme)
        }
        "png" | "jpg" | "jpeg" | "webp" | "bmp" => {
            let bytes = download_url(url)?;
            let img = image::load_from_memory(&bytes)
                .map_err(|e| format!("failed to decode image from URL: {e}"))?;
            let rgba = img.to_rgba8();
            let matte = choose_alpha_matte(&rgba, term_theme);
            Ok(Media::Image {
                source: composite_rgba(&rgba, matte),
                cached: None,
            })
        }
        _ => {
            let stream = VideoStream::spawn(
                url,
                true,
                target_w,
                target_h,
                fps,
                fill,
                cell_aspect,
                looping,
                0.0,
                None,
            )?;
            Ok(Media::Video(stream))
        }
    }
}

fn url_extension(url: &str) -> String {
    let clean = url.split(['?', '#']).next().unwrap_or(url);
    Path::new(clean)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}

fn download_url(url: &str) -> Result<Vec<u8>, String> {
    let cfg = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(20)))
        .user_agent("Mozilla/5.0")
        .build();
    let agent: ureq::Agent = cfg.into();
    let mut resp = agent
        .get(url)
        .call()
        .map_err(|e| format!("failed to download {url}: {e}"))?;
    resp.body_mut()
        .with_config()
        .limit(64 * 1024 * 1024)
        .read_to_vec()
        .map_err(|e| format!("download error for {url}: {e}"))
}

fn choose_alpha_matte(rgba: &image::RgbaImage, term_theme: TermTheme) -> (u8, u8, u8) {
    let w = rgba.width() as usize;
    let h = rgba.height() as usize;
    if w == 0 || h == 0 {
        return if term_theme.is_light() {
            (255, 255, 255)
        } else {
            (0, 0, 0)
        };
    }

    let step_x = (w / 96).max(1);
    let step_y = (h / 96).max(1);
    let mut transparent = 0u64;
    let mut opaque = 0u64;
    let mut opaque_luma_sum = 0.0f64;
    let mut opaque_chroma_sum = 0.0f64;

    let mut y = 0;
    while y < h {
        let mut x = 0;
        while x < w {
            let px = rgba.get_pixel(x as u32, y as u32);
            let a = px[3];
            if a < 250 {
                transparent += 1;
            }
            if a >= 128 {
                let (r, g, b) = (px[0], px[1], px[2]);
                opaque += 1;
                opaque_luma_sum += rgb_luma(r, g, b) as f64;
                let chroma = (r.max(g).max(b) - r.min(g).min(b)) as f64 / 255.0;
                opaque_chroma_sum += chroma;
            }
            x += step_x;
        }
        y += step_y;
    }

    if transparent == 0 {
        return (0, 0, 0);
    }
    if opaque == 0 {
        return if term_theme.is_light() {
            (255, 255, 255)
        } else {
            (0, 0, 0)
        };
    }

    let mean_luma = (opaque_luma_sum / opaque as f64) as f32;
    let mean_chroma = (opaque_chroma_sum / opaque as f64) as f32;

    // Dark monochrome lineart on transparent -> matte white so dark ink never vanishes.
    if mean_luma < 0.42 && mean_chroma < 0.12 {
        return (255, 255, 255);
    }
    // Bright monochrome lineart on transparent -> matte black so white ink never vanishes.
    if mean_luma > 0.65 && mean_chroma < 0.12 {
        return (0, 0, 0);
    }

    if term_theme.is_light() || mean_luma > 0.60 {
        (255, 255, 255)
    } else {
        (0, 0, 0)
    }
}

fn composite_rgba(rgba: &image::RgbaImage, bg: (u8, u8, u8)) -> Frame {
    let w = rgba.width() as usize;
    let h = rgba.height() as usize;
    let mut rgb = Vec::with_capacity(w * h * 3);
    for px in rgba.pixels() {
        let a = px[3] as u16;
        if a == 255 {
            rgb.push(px[0]);
            rgb.push(px[1]);
            rgb.push(px[2]);
        } else if a == 0 {
            rgb.push(bg.0);
            rgb.push(bg.1);
            rgb.push(bg.2);
        } else {
            let inv = 255 - a;
            rgb.push(((px[0] as u16 * a + bg.0 as u16 * inv + 127) / 255) as u8);
            rgb.push(((px[1] as u16 * a + bg.1 as u16 * inv + 127) / 255) as u8);
            rgb.push(((px[2] as u16 * a + bg.2 as u16 * inv + 127) / 255) as u8);
        }
    }
    Frame::from_rgb(w, h, rgb)
}

fn load_image_file(path: &Path, term_theme: TermTheme) -> Result<Media, String> {
    let img = image::open(path)
        .map_err(|e| format!("failed to open image {}: {e}", path.display()))?;
    let rgba = img.to_rgba8();
    let matte = choose_alpha_matte(&rgba, term_theme);
    let frame = composite_rgba(&rgba, matte);
    Ok(Media::Image {
        source: frame,
        cached: None,
    })
}

fn load_gif_file(path: &Path, looping: bool, term_theme: TermTheme) -> Result<Media, String> {
    let file =
        File::open(path).map_err(|e| format!("failed to open {}: {e}", path.display()))?;
    load_gif_reader(
        BufReader::new(file),
        &path.display().to_string(),
        looping,
        term_theme,
    )
}

fn load_gif_reader<R: std::io::BufRead + std::io::Seek>(
    reader: R,
    label: &str,
    looping: bool,
    term_theme: TermTheme,
) -> Result<Media, String> {
    let decoder =
        GifDecoder::new(reader).map_err(|e| format!("failed to decode GIF {label}: {e}"))?;
    let raw_frames = decoder
        .into_frames()
        .collect_frames()
        .map_err(|e| format!("failed to read GIF frames {label}: {e}"))?;

    let mut frames = Vec::with_capacity(raw_frames.len());
    let mut matte: Option<(u8, u8, u8)> = None;
    for raw in raw_frames {
        let (num, den) = raw.delay().numer_denom_ms();
        let ms = num.checked_div(den).unwrap_or(100).max(20);
        let rgba = raw.into_buffer();
        let bg = *matte.get_or_insert_with(|| choose_alpha_matte(&rgba, term_theme));
        frames.push((composite_rgba(&rgba, bg), Duration::from_millis(ms as u64)));
    }

    if frames.is_empty() {
        return Err(format!("GIF contains no frames: {label}"));
    }

    Ok(Media::Gif {
        frames,
        index: 0,
        accum: Duration::ZERO,
        looping,
        finished: false,
    })
}

pub struct VideoStream {
    source: String,
    remote: bool,
    width: usize,
    height: usize,
    fps: u32,
    fill: bool,
    cell_aspect: f32,
    looping: bool,
    elapsed_secs: f64,
    frames_read: u64,
    src_dims: Option<(usize, usize)>,
    content_rect: Option<(usize, usize, usize, usize)>,
    pending_frame: Option<Frame>,
    child: Child,
    stdout: ChildStdout,
}

impl VideoStream {
    #[allow(clippy::too_many_arguments)]
    fn spawn(
        source: &str,
        remote: bool,
        width: usize,
        height: usize,
        fps: u32,
        fill: bool,
        cell_aspect: f32,
        looping: bool,
        start_secs: f64,
        src_dims: Option<(usize, usize)>,
    ) -> Result<Self, String> {
        let w = width.max(2);
        let h = height.max(2);
        let (filter, content_rect) = build_ffmpeg_filter(w, h, fps, fill, cell_aspect, src_dims);

        let mut cmd = Command::new("ffmpeg");
        cmd.arg("-loglevel").arg("error");
        if remote {
            cmd.args([
                "-user_agent",
                "Mozilla/5.0",
                "-reconnect",
                "1",
                "-reconnect_streamed",
                "1",
                "-reconnect_delay_max",
                "2",
            ]);
        } else if looping {
            cmd.arg("-stream_loop").arg("-1");
        }
        if start_secs > 0.1 {
            cmd.arg("-ss").arg(format!("{start_secs:.2}"));
        }
        cmd.arg("-i")
            .arg(source)
            .arg("-an")
            .arg("-sn")
            .arg("-vf")
            .arg(&filter)
            .arg("-pix_fmt")
            .arg("rgb24")
            .arg("-f")
            .arg("rawvideo")
            .arg("pipe:1")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());

        let mut child = cmd.spawn().map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                "ffmpeg is required for video (Arch: sudo pacman -S ffmpeg, Debian/Ubuntu: sudo apt install ffmpeg, Fedora: sudo dnf install ffmpeg)".to_string()
            } else {
                format!("failed to start ffmpeg: {e}")
            }
        })?;

        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "failed to open ffmpeg stdout".to_string())?;

        Ok(Self {
            source: source.to_string(),
            remote,
            width: w,
            height: h,
            fps: fps.max(1),
            fill,
            cell_aspect,
            looping,
            elapsed_secs: start_secs,
            frames_read: 0,
            src_dims,
            content_rect,
            pending_frame: None,
            child,
            stdout,
        })
    }

    fn ensure_geometry(
        &mut self,
        width: usize,
        height: usize,
        fill: bool,
        cell_aspect: f32,
    ) -> Result<(), String> {
        let w = width.max(2);
        let h = height.max(2);
        if self.width == w
            && self.height == h
            && self.fill == fill
            && (self.cell_aspect - cell_aspect).abs() < 0.01
        {
            return Ok(());
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
        let next = Self::spawn(
            &self.source,
            self.remote,
            w,
            h,
            self.fps,
            fill,
            cell_aspect,
            self.looping,
            self.elapsed_secs,
            self.src_dims,
        )?;
        *self = next;
        Ok(())
    }

    fn peek_first_frame(&mut self) -> Result<Option<&Frame>, String> {
        if self.pending_frame.is_none()
            && let Some(frame) = self.read_raw_frame()?
        {
            self.pending_frame = Some(frame);
        }
        Ok(self.pending_frame.as_ref())
    }

    fn read_frame(&mut self) -> Result<Option<Frame>, String> {
        if let Some(frame) = self.pending_frame.take() {
            self.frames_read += 1;
            self.elapsed_secs += 1.0 / self.fps as f64;
            return Ok(Some(frame));
        }
        let frame = self.read_raw_frame()?;
        if frame.is_some() {
            self.frames_read += 1;
            self.elapsed_secs += 1.0 / self.fps as f64;
        }
        Ok(frame)
    }

    fn read_raw_frame(&mut self) -> Result<Option<Frame>, String> {
        let byte_len = self.width * self.height * 3;
        let mut buf = vec![0u8; byte_len];
        let mut filled = 0;
        while filled < byte_len {
            match self.stdout.read(&mut buf[filled..]) {
                Ok(0) => {
                    // HTTP streams do not always support -stream_loop in ffmpeg, so restart on loop.
                    if self.remote && self.looping && self.frames_read > 0 {
                        let _ = self.child.kill();
                        let _ = self.child.wait();
                        let next = Self::spawn(
                            &self.source,
                            true,
                            self.width,
                            self.height,
                            self.fps,
                            self.fill,
                            self.cell_aspect,
                            self.looping,
                            0.0,
                            self.src_dims,
                        )?;
                        *self = next;
                        filled = 0;
                        continue;
                    }
                    if self.frames_read == 0 && self.pending_frame.is_none() {
                        return Err(format!("failed to open video: {}", self.source));
                    }
                    return Ok(None);
                }
                Ok(n) => filled += n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(format!("error reading ffmpeg stream: {e}")),
            }
        }
        let mut frame = Frame::from_rgb(self.width, self.height, buf);
        frame.content_rect = self.content_rect;
        Ok(Some(frame))
    }
}

impl Drop for VideoStream {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn probe_video_dimensions(path: &str) -> Option<(usize, usize)> {
    let output = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=width,height",
            "-of",
            "csv=p=0:s=x",
            path,
        ])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8(output.stdout).ok()?;
    let line = text.lines().next()?.trim();
    let (w_str, h_str) = line.split_once('x')?;
    let w: usize = w_str.trim().parse().ok()?;
    let h: usize = h_str.trim().parse().ok()?;
    if w > 0 && h > 0 { Some((w, h)) } else { None }
}

fn build_ffmpeg_filter(
    w: usize,
    h: usize,
    fps: u32,
    fill: bool,
    cell_aspect: f32,
    src_dims: Option<(usize, usize)>,
) -> (String, Option<(usize, usize, usize, usize)>) {
    let sar = if cell_aspect < 0.75 { "1/2" } else { "1/1" };
    if fill {
        (
            format!(
                "fps={fps},scale=iw:ih*{sar},scale={w}:{h}:force_original_aspect_ratio=increase,crop={w}:{h},setsar=1"
            ),
            None,
        )
    } else if let Some((sw, sh)) = src_dims {
        let eff_h = if cell_aspect < 0.75 {
            sh as f32 * 0.5
        } else {
            sh as f32
        };
        let scale = (w as f32 / sw as f32).min(h as f32 / eff_h);
        let draw_w = ((sw as f32 * scale).round() as usize).clamp(1, w);
        let draw_h = ((eff_h * scale).round() as usize).clamp(1, h);
        let x0 = (w - draw_w) / 2;
        let y0 = (h - draw_h) / 2;
        let rect = if x0 > 0 || y0 > 0 || x0 + draw_w < w || y0 + draw_h < h {
            Some((x0, y0, x0 + draw_w, y0 + draw_h))
        } else {
            None
        };
        (
            format!("fps={fps},scale={draw_w}:{draw_h},pad={w}:{h}:{x0}:{y0}:black,setsar=1"),
            rect,
        )
    } else {
        (
            format!(
                "fps={fps},scale=iw:ih*{sar},scale={w}:{h}:force_original_aspect_ratio=decrease,pad={w}:{h}:(ow-iw)/2:(oh-ih)/2:black,setsar=1"
            ),
            None,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, RgbaImage};

    #[test]
    fn transparent_dark_lineart_composites_onto_white() {
        let mut rgba = RgbaImage::from_pixel(32, 32, Rgba([0, 0, 0, 0]));
        for x in 4..28 {
            rgba.put_pixel(x, 16, Rgba([15, 15, 15, 255]));
        }
        // Even on a dark terminal, dark ink on transparent should composite onto white so it stays visible.
        let matte = choose_alpha_matte(&rgba, TermTheme::Dark);
        assert_eq!(matte, (255, 255, 255));
        let frame = composite_rgba(&rgba, matte);
        assert_eq!(frame.get(0, 0), (255, 255, 255));
        assert_eq!(frame.get(16, 16), (15, 15, 15));
    }

    #[test]
    fn transparent_color_sticker_on_light_terminal_composites_onto_white() {
        let mut rgba = RgbaImage::from_pixel(32, 32, Rgba([0, 0, 0, 0]));
        for y in 8..24 {
            for x in 8..24 {
                rgba.put_pixel(x, y, Rgba([220, 70, 90, 255]));
            }
        }
        let matte_light = choose_alpha_matte(&rgba, TermTheme::Light);
        assert_eq!(matte_light, (255, 255, 255));
        let frame = composite_rgba(&rgba, matte_light);
        assert_eq!(frame.get(0, 0), (255, 255, 255));
        assert_eq!(frame.get(16, 16), (220, 70, 90));
    }
}
