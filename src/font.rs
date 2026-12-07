use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use fontdue::{Font, FontSettings};

// Резервный пиксельный шрифт 5x7 на случай, если в системе нет ни одного .ttf/.otf.
pub const GLYPH_W: usize = 5;
pub const GLYPH_H: usize = 7;

// Битовые смещения точек Брайля в Unicode (U+2800..U+28FF): левая колонка, затем правая.
pub const BRAILLE_BITS: [[u8; 4]; 2] = [[0x01, 0x02, 0x04, 0x40], [0x08, 0x10, 0x20, 0x80]];

const FALLBACK_FONTS: &[&str] = &[
    "/usr/share/fonts/TTF/OpenSans-Bold.ttf",
    "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
    "/usr/share/fonts/dejavu-sans-fonts/DejaVuSans-Bold.ttf",
    "/usr/share/fonts/noto/NotoSans-Bold.ttf",
    "/usr/share/fonts/truetype/noto/NotoSans-Bold.ttf",
    "/usr/share/fonts/google-noto/NotoSans-Bold.ttf",
    "/usr/share/fonts/TTF/LiberationSans-Bold.ttf",
    "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf",
    "/usr/share/fonts/liberation-sans/LiberationSans-Bold.ttf",
    "/usr/share/fonts/TTF/Roboto-Bold.ttf",
    "/usr/share/fonts/truetype/ubuntu/Ubuntu-B.ttf",
    "/usr/share/fonts/Adwaita/AdwaitaSans-Regular.ttf",
    "/System/Library/Fonts/Supplemental/Arial Bold.ttf",
];

pub struct TrueTypeFont {
    inner: Font,
}

pub struct RasterLine {
    pub width: usize,
    pub height: usize,
    pub mask: Vec<bool>,
}

impl TrueTypeFont {
    pub fn load(custom_path: Option<&str>) -> Option<Self> {
        if let Some(path) = custom_path {
            if let Some(font) = try_load_file(Path::new(path), false) {
                return Some(font);
            }
        }

        // Сначала ищем шрифт с кириллицей, затем допускаем латинский (для часов и англоязычных систем).
        for require_cyrillic in [true, false] {
            for pattern in ["sans-serif:bold", "sans-serif"] {
                if let Some(path) = query_fc_match(pattern) {
                    if let Some(font) = try_load_file(&path, require_cyrillic) {
                        return Some(font);
                    }
                }
            }

            for path in FALLBACK_FONTS {
                if let Some(font) = try_load_file(Path::new(path), require_cyrillic) {
                    return Some(font);
                }
            }
        }
        None
    }

    // Измеряет ширину строки в субпикселях Брайля (2 точки по X на колонку терминала).
    pub fn measure_width(&self, text: &str, px: f32) -> usize {
        let mut x = 0.0f32;
        let mut prev: Option<char> = None;
        for ch in text.chars() {
            if let Some(p) = prev {
                if let Some(kern) = self.inner.horizontal_kern(p, ch, px) {
                    x += kern;
                }
            }
            x += self.inner.metrics(ch, px).advance_width;
            prev = Some(ch);
        }
        x.ceil().max(0.0) as usize
    }

    // Растеризует строку в полном 1:1 разрешении под сетку Брайля 2x4 (субпиксели почти квадратные).
    pub fn rasterize_line(&self, text: &str, px: f32) -> RasterLine {
        let line_metrics = self.inner.horizontal_line_metrics(px);
        let font_ascent = line_metrics.map(|m| m.ascent).unwrap_or(px * 0.85);
        let font_descent = line_metrics.map(|m| -m.descent).unwrap_or(px * 0.25);

        let ref_top = ['Й', 'Ё', 'A', 'H']
            .into_iter()
            .map(|c| {
                let m = self.inner.metrics(c, px);
                (m.ymin + m.height as i32) as f32
            })
            .fold(px * 0.80, f32::max);
        let ref_bot = ['у', 'д', 'щ', 'g', 'y']
            .into_iter()
            .map(|c| (-self.inner.metrics(c, px).ymin) as f32)
            .fold(px * 0.20, f32::max);

        let ascent = ref_top.min(font_ascent).ceil() as i32;
        let descent = ref_bot.min(font_descent).ceil() as i32;

        let mut glyphs = Vec::new();
        let mut cursor_x = 0.0f32;
        let mut prev: Option<char> = None;
        let mut min_x = 0i32;
        let mut max_x = 0i32;
        let mut top_extra = 0i32;
        let mut bot_extra = 0i32;

        for ch in text.chars() {
            if let Some(p) = prev {
                if let Some(kern) = self.inner.horizontal_kern(p, ch, px) {
                    cursor_x += kern;
                }
            }
            let (metrics, bitmap) = self.inner.rasterize(ch, px);
            let gx = cursor_x.round() as i32 + metrics.xmin;
            let gy = ascent - metrics.height as i32 - metrics.ymin;
            if metrics.width > 0 && metrics.height > 0 {
                min_x = min_x.min(gx);
                max_x = max_x.max(gx + metrics.width as i32);
                if gy < 0 {
                    top_extra = top_extra.max(-gy);
                }
                let below = (gy + metrics.height as i32) - (ascent + descent);
                if below > 0 {
                    bot_extra = bot_extra.max(below);
                }
            }
            glyphs.push((gx, gy, metrics.width, metrics.height, bitmap));
            cursor_x += metrics.advance_width;
            prev = Some(ch);
        }

        let raw_w = ((max_x - min_x).max(cursor_x.ceil() as i32).max(1)) as usize;
        let raw_h = ((ascent + descent + top_extra + bot_extra).max(4)) as usize;
        let mut alpha = vec![0u8; raw_w * raw_h];

        for (gx, gy, gw, gh, bitmap) in glyphs {
            for y in 0..gh {
                let dy = gy + top_extra + y as i32;
                if dy < 0 || dy >= raw_h as i32 {
                    continue;
                }
                for x in 0..gw {
                    let dx = gx - min_x + x as i32;
                    if dx < 0 || dx >= raw_w as i32 {
                        continue;
                    }
                    let idx = dy as usize * raw_w + dx as usize;
                    alpha[idx] = alpha[idx].max(bitmap[y * gw + x]);
                }
            }
        }

        let mask = alpha.into_iter().map(|a| a >= 132).collect();

        RasterLine {
            width: raw_w,
            height: raw_h,
            mask,
        }
    }
}

fn query_fc_match(pattern: &str) -> Option<PathBuf> {
    let out = Command::new("fc-match")
        .args(["-f", "%{file}", pattern])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if path.is_empty() {
        None
    } else {
        Some(PathBuf::from(path))
    }
}

fn try_load_file(path: &Path, require_cyrillic: bool) -> Option<TrueTypeFont> {
    let bytes = fs::read(path).ok()?;
    let inner = Font::from_bytes(bytes, FontSettings::default()).ok()?;
    if inner.lookup_glyph_index('A') == 0 {
        return None;
    }
    if require_cyrillic && inner.lookup_glyph_index('Я') == 0 {
        return None;
    }
    Some(TrueTypeFont { inner })
}

pub fn glyph(ch: char) -> [u8; GLYPH_H] {
    let up = ch.to_uppercase().next().unwrap_or(ch);
    match up {
        ' ' => [0, 0, 0, 0, 0, 0, 0],
        'A' | 'А' => [0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'B' | 'В' => [0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E],
        'C' | 'С' => [0x0E, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0E],
        'D' => [0x1C, 0x12, 0x11, 0x11, 0x11, 0x12, 0x1C],
        'E' | 'Е' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x1F],
        'F' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x10],
        'G' => [0x0E, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0F],
        'H' | 'Н' => [0x11, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'I' | 'І' => [0x0E, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E],
        'J' => [0x07, 0x02, 0x02, 0x02, 0x02, 0x12, 0x0C],
        'K' | 'К' => [0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11],
        'L' => [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1F],
        'M' | 'М' => [0x11, 0x1B, 0x15, 0x15, 0x11, 0x11, 0x11],
        'N' => [0x11, 0x19, 0x15, 0x13, 0x11, 0x11, 0x11],
        'O' | 'О' => [0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'P' | 'Р' => [0x1E, 0x11, 0x11, 0x1E, 0x10, 0x10, 0x10],
        'Q' => [0x0E, 0x11, 0x11, 0x11, 0x15, 0x12, 0x0D],
        'R' => [0x1E, 0x11, 0x11, 0x1E, 0x14, 0x12, 0x11],
        'S' => [0x0F, 0x10, 0x10, 0x0E, 0x01, 0x01, 0x1E],
        'T' | 'Т' => [0x1F, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
        'U' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'V' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x0A, 0x04],
        'W' => [0x11, 0x11, 0x11, 0x15, 0x15, 0x1B, 0x11],
        'X' | 'Х' => [0x11, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0x11],
        'Y' => [0x11, 0x11, 0x0A, 0x04, 0x04, 0x04, 0x04],
        'Z' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x10, 0x1F],
        'Б' => [0x1F, 0x10, 0x10, 0x1E, 0x11, 0x11, 0x1E],
        'Г' | 'Ґ' => [0x1F, 0x10, 0x10, 0x10, 0x10, 0x10, 0x10],
        'Д' => [0x06, 0x0A, 0x0A, 0x0A, 0x0A, 0x1F, 0x11],
        'Ё' => [0x0A, 0x00, 0x1F, 0x10, 0x1E, 0x10, 0x1F],
        'Ж' => [0x15, 0x15, 0x0E, 0x04, 0x0E, 0x15, 0x15],
        'З' => [0x0E, 0x11, 0x01, 0x06, 0x01, 0x11, 0x0E],
        'И' => [0x11, 0x11, 0x13, 0x15, 0x19, 0x11, 0x11],
        'Й' => [0x0A, 0x04, 0x11, 0x13, 0x15, 0x19, 0x11],
        'Л' => [0x07, 0x09, 0x09, 0x09, 0x09, 0x09, 0x11],
        'П' => [0x1F, 0x11, 0x11, 0x11, 0x11, 0x11, 0x11],
        'У' => [0x11, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x1C],
        'Ф' => [0x04, 0x0E, 0x15, 0x15, 0x0E, 0x04, 0x04],
        'Ц' => [0x12, 0x12, 0x12, 0x12, 0x12, 0x1F, 0x01],
        'Ч' => [0x11, 0x11, 0x11, 0x0F, 0x01, 0x01, 0x01],
        'Ш' => [0x15, 0x15, 0x15, 0x15, 0x15, 0x15, 0x1F],
        'Щ' => [0x15, 0x15, 0x15, 0x15, 0x15, 0x1F, 0x01],
        'Ъ' => [0x18, 0x08, 0x08, 0x0E, 0x09, 0x09, 0x0E],
        'Ы' => [0x11, 0x11, 0x11, 0x1D, 0x15, 0x15, 0x1D],
        'Ь' => [0x10, 0x10, 0x10, 0x1E, 0x11, 0x11, 0x1E],
        'Э' | 'Є' => [0x0E, 0x11, 0x01, 0x07, 0x01, 0x11, 0x0E],
        'Ю' => [0x13, 0x15, 0x15, 0x1D, 0x15, 0x15, 0x13],
        'Я' => [0x0F, 0x11, 0x11, 0x0F, 0x05, 0x09, 0x11],
        'Ї' => [0x0A, 0x00, 0x0E, 0x04, 0x04, 0x04, 0x0E],
        '0' => [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E],
        '1' => [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E],
        '2' => [0x0E, 0x11, 0x01, 0x06, 0x08, 0x10, 0x1F],
        '3' => [0x1E, 0x01, 0x01, 0x0E, 0x01, 0x01, 0x1E],
        '4' => [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02],
        '5' => [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E],
        '6' => [0x0E, 0x10, 0x10, 0x1E, 0x11, 0x11, 0x0E],
        '7' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
        '8' => [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E],
        '9' => [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x01, 0x0E],
        '.' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x0C, 0x0C],
        ',' => [0x00, 0x00, 0x00, 0x00, 0x04, 0x04, 0x08],
        '!' => [0x04, 0x04, 0x04, 0x04, 0x04, 0x00, 0x04],
        '?' => [0x0E, 0x11, 0x01, 0x06, 0x04, 0x00, 0x04],
        '-' | '\u{2014}' | '\u{2013}' => [0x00, 0x00, 0x00, 0x1F, 0x00, 0x00, 0x00],
        '\'' | '`' | '’' => [0x04, 0x04, 0x08, 0x00, 0x00, 0x00, 0x00],
        '"' | '«' | '»' => [0x0A, 0x0A, 0x00, 0x00, 0x00, 0x00, 0x00],
        ':' => [0x00, 0x04, 0x04, 0x00, 0x04, 0x04, 0x00],
        ';' => [0x00, 0x04, 0x04, 0x00, 0x04, 0x04, 0x08],
        '(' => [0x02, 0x04, 0x08, 0x08, 0x08, 0x04, 0x02],
        ')' => [0x08, 0x04, 0x02, 0x02, 0x02, 0x04, 0x08],
        '/' => [0x01, 0x02, 0x02, 0x04, 0x08, 0x08, 0x10],
        '*' => [0x00, 0x15, 0x0E, 0x1F, 0x0E, 0x15, 0x00],
        '+' => [0x00, 0x04, 0x04, 0x1F, 0x04, 0x04, 0x00],
        '&' => [0x0C, 0x12, 0x14, 0x08, 0x15, 0x12, 0x0D],
        '#' => [0x0A, 0x0A, 0x1F, 0x0A, 0x1F, 0x0A, 0x0A],
        '%' => [0x19, 0x1A, 0x02, 0x04, 0x08, 0x0B, 0x13],
        '…' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x15],
        _ => [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
    }
}
