use std::fs::File;
use std::io::{BufReader, Cursor, Read};
use std::path::Path;
use std::process::{Child, ChildStdout, Command, Stdio};
use std::time::Duration;

use image::AnimationDecoder;
use image::codecs::gif::GifDecoder;

use crate::frame::Frame;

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
    pub fn open(
        target: &str,
        target_w: usize,
        target_h: usize,
        fps: u32,
        fill: bool,
        cell_aspect: f32,
        looping: bool,
    ) -> Result<Self, String> {
        if is_url(target) {
            return open_url(target, target_w, target_h, fps, fill, cell_aspect, looping);
        }

        let path = Path::new(target);
        if !path.exists() {
            return Err(format!("файл не найден: {}", path.display()));
        }

        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();

        match ext.as_str() {
            "gif" => load_gif_file(path, looping),
            "png" | "jpg" | "jpeg" | "webp" | "bmp" => load_image_file(path),
            "mp4" | "webm" | "mkv" | "mov" | "avi" | "m4v" | "flv" | "ogv" | "ts" => {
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
                )?;
                Ok(Self::Video(stream))
            }
            _ => {
                if let Ok(img) = load_image_file(path) {
                    return Ok(img);
                }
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
                )?;
                Ok(Self::Video(stream))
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

fn open_url(
    url: &str,
    target_w: usize,
    target_h: usize,
    fps: u32,
    fill: bool,
    cell_aspect: f32,
    looping: bool,
) -> Result<Media, String> {
    let ext = url_extension(url);
    match ext.as_str() {
        "gif" => {
            let bytes = download_url(url)?;
            load_gif_reader(Cursor::new(bytes), url, looping)
        }
        "png" | "jpg" | "jpeg" | "webp" | "bmp" => {
            let bytes = download_url(url)?;
            let img = image::load_from_memory(&bytes)
                .map_err(|e| format!("не удалось декодировать картинку по ссылке: {e}"))?;
            let rgb = img.to_rgb8();
            Ok(Media::Image {
                source: Frame::from_rgb(rgb.width() as usize, rgb.height() as usize, rgb.into_raw()),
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
        .map_err(|e| format!("не удалось скачать {url}: {e}"))?;
    resp.body_mut()
        .with_config()
        .limit(64 * 1024 * 1024)
        .read_to_vec()
        .map_err(|e| format!("ошибка загрузки {url}: {e}"))
}

fn load_image_file(path: &Path) -> Result<Media, String> {
    let img = image::open(path)
        .map_err(|e| format!("не удалось открыть картинку {}: {e}", path.display()))?;
    let rgb = img.to_rgb8();
    let frame = Frame::from_rgb(rgb.width() as usize, rgb.height() as usize, rgb.into_raw());
    Ok(Media::Image {
        source: frame,
        cached: None,
    })
}

fn load_gif_file(path: &Path, looping: bool) -> Result<Media, String> {
    let file =
        File::open(path).map_err(|e| format!("не удалось открыть {}: {e}", path.display()))?;
    load_gif_reader(BufReader::new(file), &path.display().to_string(), looping)
}

fn load_gif_reader<R: std::io::BufRead + std::io::Seek>(
    reader: R,
    label: &str,
    looping: bool,
) -> Result<Media, String> {
    let decoder =
        GifDecoder::new(reader).map_err(|e| format!("ошибка декодирования GIF {label}: {e}"))?;
    let raw_frames = decoder
        .into_frames()
        .collect_frames()
        .map_err(|e| format!("ошибка чтения кадров GIF {label}: {e}"))?;

    let mut frames = Vec::with_capacity(raw_frames.len());
    for raw in raw_frames {
        let (num, den) = raw.delay().numer_denom_ms();
        let ms = if den == 0 { 100 } else { (num / den).max(20) };
        let rgba = raw.into_buffer();
        let w = rgba.width() as usize;
        let h = rgba.height() as usize;
        let mut rgb = Vec::with_capacity(w * h * 3);
        for px in rgba.pixels() {
            let a = px[3] as u16;
            rgb.push(((px[0] as u16 * a) / 255) as u8);
            rgb.push(((px[1] as u16 * a) / 255) as u8);
            rgb.push(((px[2] as u16 * a) / 255) as u8);
        }
        frames.push((Frame::from_rgb(w, h, rgb), Duration::from_millis(ms as u64)));
    }

    if frames.is_empty() {
        return Err(format!("в GIF нет кадров: {label}"));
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
    ) -> Result<Self, String> {
        let w = width.max(2);
        let h = height.max(2);
        let filter = build_ffmpeg_filter(w, h, fps, fill, cell_aspect);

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
                "для видео нужен ffmpeg (Arch: sudo pacman -S ffmpeg, Debian/Ubuntu: sudo apt install ffmpeg, Fedora: sudo dnf install ffmpeg)".to_string()
            } else {
                format!("не удалось запустить ffmpeg: {e}")
            }
        })?;

        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "не удалось открыть stdout ffmpeg".to_string())?;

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
        )?;
        *self = next;
        Ok(())
    }

    fn read_frame(&mut self) -> Result<Option<Frame>, String> {
        let byte_len = self.width * self.height * 3;
        let mut buf = vec![0u8; byte_len];
        let mut filled = 0;
        while filled < byte_len {
            match self.stdout.read(&mut buf[filled..]) {
                Ok(0) => {
                    // HTTP-потоки не всегда поддерживают -stream_loop в ffmpeg, поэтому при зацикливании перезапускаем с начала.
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
                        )?;
                        *self = next;
                        filled = 0;
                        continue;
                    }
                    if self.frames_read == 0 {
                        return Err(format!("не удалось открыть видео: {}", self.source));
                    }
                    return Ok(None);
                }
                Ok(n) => filled += n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(format!("ошибка чтения потока ffmpeg: {e}")),
            }
        }
        self.frames_read += 1;
        self.elapsed_secs += 1.0 / self.fps as f64;
        Ok(Some(Frame::from_rgb(self.width, self.height, buf)))
    }
}

impl Drop for VideoStream {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn build_ffmpeg_filter(w: usize, h: usize, fps: u32, fill: bool, cell_aspect: f32) -> String {
    let sar = if cell_aspect < 0.75 { "1/2" } else { "1/1" };
    if fill {
        format!(
            "fps={fps},scale=iw:ih*{sar},scale={w}:{h}:force_original_aspect_ratio=increase,crop={w}:{h},setsar=1"
        )
    } else {
        format!(
            "fps={fps},scale=iw:ih*{sar},scale={w}:{h}:force_original_aspect_ratio=decrease,pad={w}:{h}:(ow-iw)/2:(oh-ih)/2:black,setsar=1"
        )
    }
}
