use std::f32::consts::TAU;

use rand::Rng;

use crate::frame::Frame;

pub const SCENE_NAMES: &[&str] = &[
    "fire", "plasma", "waves", "rain", "snow", "matrix", "stars", "donut", "cube",
];

pub enum Scene {
    Fire(FireScene),
    Plasma(f32),
    Waves(f32),
    Rain(RainScene),
    Snow(SnowScene),
    Matrix(MatrixScene),
    Stars(StarsScene),
    Donut { a: f32, b: f32 },
    Cube { ax: f32, ay: f32, az: f32 },
}

impl Scene {
    pub fn from_name(name: &str) -> Option<Self> {
        match name.to_ascii_lowercase().as_str() {
            "fire" => Some(Self::Fire(FireScene::default())),
            "plasma" => Some(Self::Plasma(0.0)),
            "waves" => Some(Self::Waves(0.0)),
            "rain" => Some(Self::Rain(RainScene::default())),
            "snow" => Some(Self::Snow(SnowScene::default())),
            "matrix" => Some(Self::Matrix(MatrixScene::default())),
            "stars" => Some(Self::Stars(StarsScene::default())),
            "donut" => Some(Self::Donut { a: 0.0, b: 0.0 }),
            "cube" => Some(Self::Cube {
                ax: 0.4,
                ay: 0.6,
                az: 0.0,
            }),
            _ => None,
        }
    }

    pub fn name(&self) -> &'static str {
        match self {
            Self::Fire(_) => "fire",
            Self::Plasma(_) => "plasma",
            Self::Waves(_) => "waves",
            Self::Rain(_) => "rain",
            Self::Snow(_) => "snow",
            Self::Matrix(_) => "matrix",
            Self::Stars(_) => "stars",
            Self::Donut { .. } => "donut",
            Self::Cube { .. } => "cube",
        }
    }

    pub fn step(&mut self, frame: &mut Frame, dt: f32, cell_aspect: f32) {
        match self {
            Self::Fire(s) => s.step(frame),
            Self::Plasma(t) => {
                *t += dt * 1.4;
                render_plasma(frame, *t, cell_aspect);
            }
            Self::Waves(t) => {
                *t += dt * 1.8;
                render_waves(frame, *t);
            }
            Self::Rain(s) => s.step(frame, dt),
            Self::Snow(s) => s.step(frame, dt),
            Self::Matrix(s) => s.step(frame, dt),
            Self::Stars(s) => s.step(frame, dt, cell_aspect),
            Self::Donut { a, b } => {
                *a += dt * 1.3;
                *b += dt * 0.7;
                render_donut(frame, *a, *b, cell_aspect);
            }
            Self::Cube { ax, ay, az } => {
                *ax += dt * 0.9;
                *ay += dt * 1.25;
                *az += dt * 0.45;
                render_cube(frame, *ax, *ay, *az, cell_aspect);
            }
        }
    }
}

// Классический алгоритм PSX DOOM: нижняя строка держит максимум тепла, тепло поднимается вверх со случайным остыванием.
#[derive(Default)]
pub struct FireScene {
    w: usize,
    h: usize,
    heat: Vec<u8>,
}

impl FireScene {
    fn step(&mut self, frame: &mut Frame) {
        let (w, h) = (frame.width, frame.height);
        if w == 0 || h == 0 {
            return;
        }
        if self.w != w || self.h != h {
            self.w = w;
            self.h = h;
            self.heat = vec![0; w * h];
            for x in 0..w {
                self.heat[(h - 1) * w + x] = 255;
            }
        }

        let mut rng = rand::thread_rng();
        let cool_max = ((280 / h.max(8)).clamp(4, 24)) as u8;
        for y in 1..h {
            for x in 0..w {
                let src = self.heat[y * w + x];
                let decay = rng.gen_range(0..=cool_max);
                let drift: isize = rng.gen_range(-1..=1);
                let nx = (x as isize + drift).clamp(0, w as isize - 1) as usize;
                self.heat[(y - 1) * w + nx] = src.saturating_sub(decay);
            }
        }

        // Лёгкая пульсация источника огня снизу, чтобы языки пламени не выглядели плоскими.
        for x in 0..w {
            self.heat[(h - 1) * w + x] = rng.gen_range(215..=255);
        }

        for y in 0..h {
            for x in 0..w {
                let (r, g, b) = fire_color(self.heat[y * w + x]);
                frame.set(x, y, r, g, b);
            }
        }
    }
}

fn fire_color(v: u8) -> (u8, u8, u8) {
    let t = v as f32 / 255.0;
    if t < 0.25 {
        let k = t / 0.25;
        ((140.0 * k) as u8, (12.0 * k) as u8, 0)
    } else if t < 0.55 {
        let k = (t - 0.25) / 0.30;
        ((140.0 + 115.0 * k) as u8, (12.0 + 98.0 * k) as u8, 0)
    } else if t < 0.82 {
        let k = (t - 0.55) / 0.27;
        (255, (110.0 + 130.0 * k) as u8, (60.0 * k) as u8)
    } else {
        let k = (t - 0.82) / 0.18;
        (255, (240.0 + 15.0 * k) as u8, (60.0 + 195.0 * k) as u8)
    }
}

fn render_plasma(frame: &mut Frame, t: f32, cell_aspect: f32) {
    let (w, h) = (frame.width, frame.height);
    if w == 0 || h == 0 {
        return;
    }
    let wf = w as f32;
    let hf = h as f32;
    for y in 0..h {
        let ny = (y as f32 / hf - 0.5) * 6.0;
        for x in 0..w {
            let nx = (x as f32 / wf - 0.5) * 6.0 * (wf * cell_aspect / hf).max(0.5);
            let v1 = (nx * 1.4 + t).sin();
            let v2 = (ny * 1.7 - t * 0.8).sin();
            let v3 = ((nx + ny) * 1.1 + t * 0.6).sin();
            let dist = ((nx * nx + ny * ny).sqrt() * 2.2 - t * 1.3).sin();
            let v = (v1 + v2 + v3 + dist) * 0.25;

            let r = ((v * std::f32::consts::PI + t * 0.5).sin() * 0.5 + 0.5) * 255.0;
            let g = ((v * std::f32::consts::PI + 2.094).sin() * 0.5 + 0.5) * 255.0;
            let b = ((v * std::f32::consts::PI + 4.188).sin() * 0.5 + 0.5) * 255.0;
            frame.set(x, y, r as u8, g as u8, b as u8);
        }
    }
}

fn render_waves(frame: &mut Frame, t: f32) {
    let (w, h) = (frame.width, frame.height);
    if w == 0 || h == 0 {
        return;
    }
    frame.clear();
    let layers = 5;
    for layer in 0..layers {
        let depth = (layer + 1) as f32 / layers as f32;
        let base_y = h as f32 * (0.28 + depth * 0.58);
        let amp = h as f32 * (0.04 + 0.05 * (1.0 - depth));
        let freq = 0.05 + layer as f32 * 0.025;
        let speed = t * (0.8 + layer as f32 * 0.35);

        for x in 0..w {
            let xf = x as f32;
            let crest = base_y
                + (xf * freq + speed).sin() * amp
                + (xf * freq * 1.9 - speed * 0.6).cos() * (amp * 0.4);
            let top = crest.round().max(0.0) as usize;
            for y in top..h {
                let dist = (y - top) as f32;
                if dist < 1.5 {
                    let bright = (180.0 + 75.0 * depth) as u8;
                    frame.set(x, y, bright, bright, 255);
                } else {
                    let fade = (1.0 - dist / (h as f32 * 0.45)).clamp(0.12, 1.0);
                    let r = (12.0 * depth * fade) as u8;
                    let g = (110.0 * depth * fade) as u8;
                    let b = (210.0 * depth * fade) as u8;
                    frame.set(x, y, r, g, b);
                }
            }
        }
    }
}

struct DropParticle {
    x: f32,
    y: f32,
    speed: f32,
    len: usize,
    depth: f32,
}

#[derive(Default)]
pub struct RainScene {
    w: usize,
    h: usize,
    drops: Vec<DropParticle>,
}

impl RainScene {
    fn step(&mut self, frame: &mut Frame, dt: f32) {
        let (w, h) = (frame.width, frame.height);
        if w == 0 || h == 0 {
            return;
        }
        let mut rng = rand::thread_rng();
        if self.w != w || self.h != h {
            self.w = w;
            self.h = h;
            let count = (w * h / 32).clamp(24, 400);
            self.drops = (0..count)
                .map(|_| {
                    let depth = rng.gen_range(0.35..1.0);
                    DropParticle {
                        x: rng.gen_range(0.0..w as f32),
                        y: rng.gen_range(0.0..h as f32),
                        speed: (18.0 + 38.0 * depth) * (h as f32 / 30.0).max(0.6),
                        len: (2.0 + 4.0 * depth) as usize,
                        depth,
                    }
                })
                .collect();
        }

        frame.clear();
        for d in &mut self.drops {
            d.y += d.speed * dt;
            d.x += d.speed * 0.08 * dt;
            if d.y as usize >= h + d.len {
                d.y = -(rng.gen_range(0.0..6.0));
                d.x = rng.gen_range(0.0..w as f32);
            }
            if d.x >= w as f32 {
                d.x -= w as f32;
            }
            for step in 0..d.len {
                let py = d.y as isize - step as isize;
                let px = (d.x - step as f32 * 0.08) as isize;
                if py >= 0 && py < h as isize && px >= 0 && px < w as isize {
                    let fade = 1.0 - step as f32 / d.len as f32;
                    let c = (fade * d.depth * 255.0) as u8;
                    frame.set(px as usize, py as usize, c / 2, (c as u16 * 3 / 4) as u8, c);
                }
            }
        }
    }
}

struct Flake {
    x: f32,
    y: f32,
    speed: f32,
    phase: f32,
    depth: f32,
}

#[derive(Default)]
pub struct SnowScene {
    w: usize,
    h: usize,
    time: f32,
    flakes: Vec<Flake>,
}

impl SnowScene {
    fn step(&mut self, frame: &mut Frame, dt: f32) {
        let (w, h) = (frame.width, frame.height);
        if w == 0 || h == 0 {
            return;
        }
        self.time += dt;
        let mut rng = rand::thread_rng();
        if self.w != w || self.h != h {
            self.w = w;
            self.h = h;
            let count = (w * h / 22).clamp(30, 500);
            self.flakes = (0..count)
                .map(|_| {
                    let depth = rng.gen_range(0.3..1.0);
                    Flake {
                        x: rng.gen_range(0.0..w as f32),
                        y: rng.gen_range(0.0..h as f32),
                        speed: (4.0 + 10.0 * depth) * (h as f32 / 30.0).max(0.6),
                        phase: rng.gen_range(0.0..TAU),
                        depth,
                    }
                })
                .collect();
        }

        frame.clear();
        for f in &mut self.flakes {
            f.y += f.speed * dt;
            f.x += (self.time * 1.4 + f.phase).sin() * 2.5 * f.depth * dt;
            if f.y >= h as f32 {
                f.y = 0.0;
                f.x = rng.gen_range(0.0..w as f32);
            }
            if f.x < 0.0 {
                f.x += w as f32;
            } else if f.x >= w as f32 {
                f.x -= w as f32;
            }
            let lum = (110.0 + 145.0 * f.depth) as u8;
            frame.set(f.x as usize, f.y as usize, lum, lum, 255);
        }
    }
}

struct MatrixCol {
    y: f32,
    speed: f32,
    len: usize,
}

#[derive(Default)]
pub struct MatrixScene {
    w: usize,
    h: usize,
    cols: Vec<MatrixCol>,
}

impl MatrixScene {
    fn step(&mut self, frame: &mut Frame, dt: f32) {
        let (w, h) = (frame.width, frame.height);
        if w == 0 || h == 0 {
            return;
        }
        let mut rng = rand::thread_rng();
        if self.w != w || self.h != h {
            self.w = w;
            self.h = h;
            self.cols = (0..w)
                .map(|_| MatrixCol {
                    y: rng.gen_range(-(h as f32)..h as f32),
                    speed: rng.gen_range(8.0..24.0) * (h as f32 / 28.0).max(0.7),
                    len: rng.gen_range((h / 5).max(4)..(h * 3 / 4).max(6)),
                })
                .collect();
        }

        frame.clear();
        for (x, col) in self.cols.iter_mut().enumerate() {
            col.y += col.speed * dt;
            if col.y - col.len as f32 > h as f32 {
                col.y = -(rng.gen_range(0.0..(h as f32 * 0.5).max(4.0)));
                col.speed = rng.gen_range(8.0..24.0) * (h as f32 / 28.0).max(0.7);
            }
            let head = col.y.floor() as isize;
            for step in 0..col.len {
                let y = head - step as isize;
                if y < 0 || y >= h as isize {
                    continue;
                }
                if step == 0 {
                    frame.set(x, y as usize, 220, 255, 220);
                } else {
                    let fade = 1.0 - step as f32 / col.len as f32;
                    let g = (fade * fade * 235.0) as u8;
                    frame.set(x, y as usize, g / 8, g, g / 6);
                }
            }
        }
    }
}

struct Star {
    x: f32,
    y: f32,
    z: f32,
}

#[derive(Default)]
pub struct StarsScene {
    stars: Vec<Star>,
}

impl StarsScene {
    fn step(&mut self, frame: &mut Frame, dt: f32, cell_aspect: f32) {
        let (w, h) = (frame.width, frame.height);
        if w == 0 || h == 0 {
            return;
        }
        let mut rng = rand::thread_rng();
        let target = (w * h / 18).clamp(80, 600);
        if self.stars.len() != target {
            self.stars = (0..target)
                .map(|_| Star {
                    x: rng.gen_range(-1.0..1.0),
                    y: rng.gen_range(-1.0..1.0),
                    z: rng.gen_range(0.08..1.0),
                })
                .collect();
        }

        frame.clear();
        let cx = w as f32 * 0.5;
        let cy = h as f32 * 0.5;
        let scale_y = h as f32 * 0.6;
        let scale_x = scale_y / cell_aspect;

        for s in &mut self.stars {
            s.z -= dt * 0.55;
            if s.z <= 0.03 {
                s.x = rng.gen_range(-1.0..1.0);
                s.y = rng.gen_range(-1.0..1.0);
                s.z = 1.0;
            }
            let px = (cx + (s.x / s.z) * scale_x) as isize;
            let py = (cy + (s.y / s.z) * scale_y) as isize;
            if px < 0 || px >= w as isize || py < 0 || py >= h as isize {
                s.x = rng.gen_range(-1.0..1.0);
                s.y = rng.gen_range(-1.0..1.0);
                s.z = 1.0;
                continue;
            }
            let bright = ((1.0 - s.z).clamp(0.0, 1.0) * 255.0) as u8;
            frame.set(px as usize, py as usize, bright, bright, 255.min(bright.saturating_add(30)));
        }
    }
}

// Классическая проекция вращающегося тора (donut.c) с z-буфером и ламбертовым светом.
fn render_donut(frame: &mut Frame, a: f32, b: f32, cell_aspect: f32) {
    let (w, h) = (frame.width, frame.height);
    if w == 0 || h == 0 {
        return;
    }
    frame.clear();
    let mut zbuf = vec![0.0f32; w * h];

    let (sin_a, cos_a) = a.sin_cos();
    let (sin_b, cos_b) = b.sin_cos();
    let scale = (h as f32).min(w as f32 * cell_aspect) * 0.72;
    let cx = w as f32 * 0.5;
    let cy = h as f32 * 0.5;

    let mut theta = 0.0f32;
    while theta < TAU {
        let (sin_t, cos_t) = theta.sin_cos();
        let circle_x = 2.0 + cos_t;
        let circle_y = sin_t;

        let mut phi = 0.0f32;
        while phi < TAU {
            let (sin_p, cos_p) = phi.sin_cos();
            let h_val = circle_x * (cos_b * cos_p + sin_a * sin_b * sin_p) - circle_y * cos_a * sin_b;
            let y_val = circle_x * (sin_b * cos_p - sin_a * cos_b * sin_p) + circle_y * cos_a * cos_b;
            let z_val = 5.0 + cos_a * circle_x * sin_p + circle_y * sin_a;
            let ooz = 1.0 / z_val;

            let xp = (cx + (scale / cell_aspect) * ooz * h_val) as isize;
            let yp = (cy - scale * ooz * y_val) as isize;

            let lum = cos_p * cos_t * sin_b - cos_a * cos_t * sin_p - sin_a * sin_t
                + cos_b * (cos_a * sin_t - cos_t * sin_a * sin_p);

            if lum > 0.0 && xp >= 0 && xp < w as isize && yp >= 0 && yp < h as isize {
                let idx = yp as usize * w + xp as usize;
                if ooz > zbuf[idx] {
                    zbuf[idx] = ooz;
                    let k = (lum / 1.42).clamp(0.05, 1.0);
                    let r = (255.0 * k) as u8;
                    let g = (195.0 * k) as u8;
                    let b_col = (120.0 * k) as u8;
                    frame.set(xp as usize, yp as usize, r, g, b_col);
                }
            }
            phi += 0.025;
        }
        theta += 0.06;
    }
}

fn render_cube(frame: &mut Frame, ax: f32, ay: f32, az: f32, cell_aspect: f32) {
    let (w, h) = (frame.width, frame.height);
    if w == 0 || h == 0 {
        return;
    }
    frame.clear();

    let verts: [(f32, f32, f32); 8] = [
        (-1.0, -1.0, -1.0),
        (1.0, -1.0, -1.0),
        (1.0, 1.0, -1.0),
        (-1.0, 1.0, -1.0),
        (-1.0, -1.0, 1.0),
        (1.0, -1.0, 1.0),
        (1.0, 1.0, 1.0),
        (-1.0, 1.0, 1.0),
    ];
    let edges: [(usize, usize); 12] = [
        (0, 1),
        (1, 2),
        (2, 3),
        (3, 0),
        (4, 5),
        (5, 6),
        (6, 7),
        (7, 4),
        (0, 4),
        (1, 5),
        (2, 6),
        (3, 7),
    ];

    let (sx, cx) = ax.sin_cos();
    let (sy, cy) = ay.sin_cos();
    let (sz, cz) = az.sin_cos();
    let scale = (h as f32).min(w as f32 * cell_aspect) * 1.15;
    let mid_x = w as f32 * 0.5;
    let mid_y = h as f32 * 0.5;

    let mut proj = [(0isize, 0isize, 0.0f32); 8];
    for (i, &(x, y, z)) in verts.iter().enumerate() {
        let y1 = y * cx - z * sx;
        let z1 = y * sx + z * cx;
        let x2 = x * cy + z1 * sy;
        let z2 = -x * sy + z1 * cy;
        let x3 = x2 * cz - y1 * sz;
        let y3 = x2 * sz + y1 * cz;

        let depth = z2 + 4.2;
        let px = (mid_x + (x3 / depth) * (scale / cell_aspect)).round() as isize;
        let py = (mid_y - (y3 / depth) * scale).round() as isize;
        proj[i] = (px, py, depth);
    }

    for &(a, b) in &edges {
        let (x0, y0, d0) = proj[a];
        let (x1, y1, d1) = proj[b];
        draw_line(frame, x0, y0, d0, x1, y1, d1);
    }
}

fn draw_line(
    frame: &mut Frame,
    mut x0: isize,
    mut y0: isize,
    d0: f32,
    x1: isize,
    y1: isize,
    d1: f32,
) {
    let dx = (x1 - x0).abs();
    let dy = -(y1 - y0).abs();
    let sx = if x0 < x1 { 1 } else { -1 };
    let sy = if y0 < y1 { 1 } else { -1 };
    let mut err = dx + dy;
    let total = (dx.max(-dy)).max(1) as f32;
    let mut step = 0.0f32;

    loop {
        if x0 >= 0 && x0 < frame.width as isize && y0 >= 0 && y0 < frame.height as isize {
            let t = (step / total).clamp(0.0, 1.0);
            let depth = d0 + (d1 - d0) * t;
            let k = ((5.6 - depth) / 3.0).clamp(0.3, 1.0);
            let r = (120.0 * k) as u8;
            let g = (230.0 * k) as u8;
            let b = (255.0 * k) as u8;
            frame.set(x0 as usize, y0 as usize, r, g, b);
        }
        if x0 == x1 && y0 == y1 {
            break;
        }
        let e2 = 2 * err;
        if e2 >= dy {
            err += dy;
            x0 += sx;
        }
        if e2 <= dx {
            err += dx;
            y0 += sy;
        }
        step += 1.0;
    }
}
