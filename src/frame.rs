#[derive(Clone)]
pub struct Frame {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u8>,
    pub content_rect: Option<(usize, usize, usize, usize)>,
}

impl Frame {
    pub fn new(width: usize, height: usize) -> Self {
        Self {
            width,
            height,
            pixels: vec![0; width * height * 3],
            content_rect: None,
        }
    }

    pub fn from_rgb(width: usize, height: usize, pixels: Vec<u8>) -> Self {
        Self {
            width,
            height,
            pixels,
            content_rect: None,
        }
    }

    pub fn resize(&mut self, width: usize, height: usize) {
        self.width = width;
        self.height = height;
        self.pixels.resize(width * height * 3, 0);
        self.content_rect = None;
    }

    pub fn clear(&mut self) {
        self.pixels.fill(0);
        self.content_rect = None;
    }

    #[inline]
    pub fn is_in_content(&self, x: usize, y: usize) -> bool {
        if x >= self.width || y >= self.height {
            return false;
        }
        match self.content_rect {
            Some((x0, y0, x1, y1)) => x >= x0 && x < x1 && y >= y0 && y < y1,
            None => true,
        }
    }

    #[inline]
    pub fn set(&mut self, x: usize, y: usize, r: u8, g: u8, b: u8) {
        if x < self.width && y < self.height {
            let idx = (y * self.width + x) * 3;
            self.pixels[idx] = r;
            self.pixels[idx + 1] = g;
            self.pixels[idx + 2] = b;
        }
    }

    #[inline]
    pub fn get(&self, x: usize, y: usize) -> (u8, u8, u8) {
        let idx = (y * self.width + x) * 3;
        (self.pixels[idx], self.pixels[idx + 1], self.pixels[idx + 2])
    }

    // Fits the source frame into the terminal grid while preserving cell aspect ratio.
    pub fn fit_into(&self, dst_w: usize, dst_h: usize, fill: bool, cell_aspect: f32) -> Frame {
        let mut out = Frame::new(dst_w, dst_h);
        if self.width == 0 || self.height == 0 || dst_w == 0 || dst_h == 0 {
            return out;
        }

        let src_w = self.width as f32;
        let src_h = self.height as f32;
        let eff_dst_w = dst_w as f32 * cell_aspect;
        let eff_dst_h = dst_h as f32;

        let scale = if fill {
            (eff_dst_w / src_w).max(eff_dst_h / src_h)
        } else {
            (eff_dst_w / src_w).min(eff_dst_h / src_h)
        };

        let draw_w = (src_w * scale / cell_aspect).round().max(1.0) as isize;
        let draw_h = (src_h * scale).round().max(1.0) as isize;
        let off_x = (dst_w as isize - draw_w) / 2;
        let off_y = (dst_h as isize - draw_h) / 2;

        for dy in 0..dst_h {
            let rel_y = dy as isize - off_y;
            if rel_y < 0 || rel_y >= draw_h {
                continue;
            }
            let sy0 = ((rel_y as f32 / draw_h as f32) * src_h).floor() as usize;
            let sy1 = (((rel_y + 1) as f32 / draw_h as f32) * src_h)
                .ceil()
                .max((sy0 + 1) as f32) as usize;
            let sy1 = sy1.min(self.height);

            for dx in 0..dst_w {
                let rel_x = dx as isize - off_x;
                if rel_x < 0 || rel_x >= draw_w {
                    continue;
                }
                let sx0 = ((rel_x as f32 / draw_w as f32) * src_w).floor() as usize;
                let sx1 = (((rel_x + 1) as f32 / draw_w as f32) * src_w)
                    .ceil()
                    .max((sx0 + 1) as f32) as usize;
                let sx1 = sx1.min(self.width);

                let (mut r_sum, mut g_sum, mut b_sum, mut count) = (0u32, 0u32, 0u32, 0u32);
                for sy in sy0..sy1 {
                    let row = sy * self.width;
                    for sx in sx0..sx1 {
                        let idx = (row + sx) * 3;
                        r_sum += self.pixels[idx] as u32;
                        g_sum += self.pixels[idx + 1] as u32;
                        b_sum += self.pixels[idx + 2] as u32;
                        count += 1;
                    }
                }
                if let Some(r) = r_sum.checked_div(count) {
                    out.set(
                        dx,
                        dy,
                        r as u8,
                        (g_sum / count) as u8,
                        (b_sum / count) as u8,
                    );
                }
            }
        }

        let x0 = off_x.clamp(0, dst_w as isize) as usize;
        let y0 = off_y.clamp(0, dst_h as isize) as usize;
        let x1 = (off_x + draw_w).clamp(0, dst_w as isize) as usize;
        let y1 = (off_y + draw_h).clamp(0, dst_h as isize) as usize;
        if x0 > 0 || y0 > 0 || x1 < dst_w || y1 < dst_h {
            out.content_rect = Some((x0, y0, x1, y1));
        }

        out
    }
}

#[inline]
pub fn rgb_luma(r: u8, g: u8, b: u8) -> f32 {
    (0.2126 * r as f32 + 0.7152 * g as f32 + 0.0722 * b as f32) / 255.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_into_sets_content_rect_for_pillarbox_and_letterbox() {
        let mut src = Frame::new(100, 100);
        for y in 0..100 {
            for x in 0..100 {
                src.set(x, y, 255, 255, 255);
            }
        }

        // Wide target -> pillarbox margins on left and right.
        let fitted = src.fit_into(80, 20, false, 1.0);
        assert_eq!(fitted.content_rect, Some((30, 0, 50, 20)));
        assert!(!fitted.is_in_content(0, 10));
        assert!(!fitted.is_in_content(29, 10));
        assert!(fitted.is_in_content(30, 10));
        assert!(fitted.is_in_content(49, 10));
        assert!(!fitted.is_in_content(50, 10));

        // Fill mode -> no letterbox margins.
        let filled = src.fit_into(80, 20, true, 1.0);
        assert_eq!(filled.content_rect, None);
        assert!(filled.is_in_content(0, 10));
        assert!(filled.is_in_content(79, 10));
    }
}
