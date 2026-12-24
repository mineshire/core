use std::collections::HashMap;
use std::io::Cursor;

use super::model::{Element, Face, Layer, Look};
use super::packs::{split, Assets};

const SIZE: usize = 64;
const MAX_SIDE: u32 = 512;
const COS30: f32 = 0.866_025_4;

#[derive(Clone)]
pub struct Image {
    pub w: usize,
    pub h: usize,
    pub px: Vec<u8>,
}

impl Image {
    fn blank(w: usize, h: usize) -> Image {
        Image { w, h, px: vec![0; w * h * 4] }
    }

    fn at(&self, x: usize, y: usize) -> [u8; 4] {
        let i = (y * self.w + x) * 4;
        [self.px[i], self.px[i + 1], self.px[i + 2], self.px[i + 3]]
    }

    fn over(&mut self, x: usize, y: usize, c: [u8; 4]) {
        let i = (y * self.w + x) * 4;
        let a = c[3] as f32 / 255.0;
        let under = self.px[i + 3] as f32 / 255.0;
        let out = a + under * (1.0 - a);
        if out <= 0.0 {
            return;
        }
        for k in 0..3 {
            let mixed = (c[k] as f32 * a + self.px[i + k] as f32 * under * (1.0 - a)) / out;
            self.px[i + k] = mixed.round() as u8;
        }
        self.px[i + 3] = (out * 255.0).round() as u8;
    }
}

pub fn decode(bytes: &[u8]) -> Option<Image> {
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().ok()?;
    let (w, h) = (reader.info().width, reader.info().height);
    if w == 0 || w > MAX_SIDE || h > MAX_SIDE * 64 {
        return None;
    }
    let mut buf = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    let (w, h) = (info.width as usize, info.height as usize);
    let channels = match info.color_type {
        png::ColorType::Grayscale => 1,
        png::ColorType::GrayscaleAlpha => 2,
        png::ColorType::Rgb => 3,
        png::ColorType::Rgba => 4,
        png::ColorType::Indexed => return None,
    };
    let frame = if h > w && h % w == 0 { w } else { h };
    let mut px = Vec::with_capacity(w * frame * 4);
    for p in buf.chunks_exact(channels).take(w * frame) {
        px.extend_from_slice(&match channels {
            1 => [p[0], p[0], p[0], 255],
            2 => [p[0], p[0], p[0], p[1]],
            3 => [p[0], p[1], p[2], 255],
            _ => [p[0], p[1], p[2], p[3]],
        });
    }
    Some(Image { w, h: frame, px })
}

pub fn encode(image: &Image) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, image.w as u32, image.h as u32);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header().ok()?.write_image_data(&image.px).ok()?;
    Some(out)
}

fn tinted(c: [u8; 4], tint: Option<u32>, shade: f32) -> [u8; 4] {
    let t = tint.unwrap_or(0xff_ffff);
    let ch = |v: u8, s: u32| (v as f32 * ((t >> s) & 0xff) as f32 / 255.0 * shade).round().clamp(0.0, 255.0) as u8;
    [ch(c[0], 16), ch(c[1], 8), ch(c[2], 0), c[3]]
}

struct Textures<'a> {
    assets: &'a Assets,
    seen: HashMap<String, Option<Image>>,
}

impl Textures<'_> {
    fn get(&mut self, name: &str) -> Option<&Image> {
        if !self.seen.contains_key(name) {
            let (ns, path) = split(name);
            let image = self.assets.read(ns, &format!("textures/{path}.png")).and_then(|b| decode(&b));
            self.seen.insert(name.to_string(), image);
        }
        self.seen.get(name)?.as_ref()
    }
}

fn flat(textures: &mut Textures, layers: &[Layer]) -> Option<Image> {
    let side = layers.iter().filter_map(|l| textures.get(&l.texture).map(|i| i.w)).max()?;
    let mut out = Image::blank(side, side);
    for layer in layers {
        let Some(image) = textures.get(&layer.texture) else { continue };
        for y in 0..side {
            for x in 0..side {
                let c = image.at(x * image.w / side, (y * image.h / side).min(image.h - 1));
                if c[3] > 0 {
                    out.over(x, y, tinted(c, layer.tint, 1.0));
                }
            }
        }
    }
    Some(out)
}

type P3 = [f32; 3];

fn project(p: P3, k: f32) -> (f32, f32) {
    let ox = (SIZE as f32 - 32.0 * COS30 * k) / 2.0;
    let oy = (SIZE as f32 - 32.0 * k) / 2.0 + 24.0 * k;
    (ox + (p[0] + p[2]) * COS30 * k, oy + ((p[0] - p[2]) * 0.5 - p[1]) * k)
}

struct Quad<'a> {
    face: &'a Face,
    origin: P3,
    a: P3,
    b: P3,
    uv: [f32; 4],
    shade: f32,
}

fn paint(out: &mut Image, depth: &mut [f32], image: &Image, q: &Quad, k: f32) {
    let o = project(q.origin, k);
    let pa = project(q.a, k);
    let pb = project(q.b, k);
    let (ax, ay, bx, by) = (pa.0 - o.0, pa.1 - o.1, pb.0 - o.0, pb.1 - o.1);
    let det = ax * by - ay * bx;
    if det.abs() < 1e-4 {
        return;
    }
    let xs = [o.0, pa.0, pb.0, pa.0 + bx];
    let ys = [o.1, pa.1, pb.1, pa.1 + by];
    let lo = |v: &[f32; 4]| v.iter().cloned().fold(f32::MAX, f32::min).floor().max(0.0) as usize;
    let hi = |v: &[f32; 4]| (v.iter().cloned().fold(f32::MIN, f32::max).ceil() as usize).min(SIZE);
    for py in lo(&ys)..hi(&ys) {
        for px in lo(&xs)..hi(&xs) {
            let (dx, dy) = (px as f32 + 0.5 - o.0, py as f32 + 0.5 - o.1);
            let s = (dx * by - dy * bx) / det;
            let t = (ax * dy - ay * dx) / det;
            if !(0.0..=1.0).contains(&s) || !(0.0..=1.0).contains(&t) {
                continue;
            }
            let u = (q.uv[0] + s * (q.uv[2] - q.uv[0])) / 16.0;
            let v = (q.uv[1] + t * (q.uv[3] - q.uv[1])) / 16.0;
            let tx = ((u * image.w as f32) as usize).min(image.w - 1);
            let ty = ((v * image.h as f32) as usize).min(image.h - 1);
            let c = image.at(tx, ty);
            if c[3] == 0 {
                continue;
            }
            let at = |i: usize| q.origin[i] + s * (q.a[i] - q.origin[i]) + t * (q.b[i] - q.origin[i]);
            let d = at(0) - at(2) + at(1);
            let slot = py * SIZE + px;
            if d + 1e-3 < depth[slot] {
                continue;
            }
            depth[slot] = d;
            out.over(px, py, tinted(c, q.face.tint, q.shade));
        }
    }
}

fn quads(e: &Element) -> Vec<Quad<'_>> {
    let ([fx, fy, fz], [tx, ty, tz]) = (e.from, e.to);
    let mut out = Vec::new();
    if let Some(face) = &e.up {
        out.push(Quad { face, origin: [fx, ty, fz], a: [tx, ty, fz], b: [fx, ty, tz], uv: face.uv.unwrap_or([fx, fz, tx, tz]), shade: 1.0 });
    }
    if let Some(face) = &e.north {
        let uv = face.uv.unwrap_or([16.0 - tx, 16.0 - ty, 16.0 - fx, 16.0 - fy]);
        out.push(Quad { face, origin: [tx, ty, fz], a: [fx, ty, fz], b: [tx, fy, fz], uv, shade: 0.8 });
    }
    if let Some(face) = &e.east {
        let uv = face.uv.unwrap_or([16.0 - tz, 16.0 - ty, 16.0 - fz, 16.0 - fy]);
        out.push(Quad { face, origin: [tx, ty, tz], a: [tx, ty, fz], b: [tx, fy, tz], uv, shade: 0.6 });
    }
    out
}

fn block(textures: &mut Textures, elements: &[Element]) -> Option<Image> {
    let k = (SIZE as f32 - 4.0) / 32.0;
    let mut out = Image::blank(SIZE, SIZE);
    let mut depth = vec![f32::MIN; SIZE * SIZE];
    let mut painted = false;
    for element in elements {
        for quad in quads(element) {
            if let Some(image) = textures.get(&quad.face.texture) {
                paint(&mut out, &mut depth, image, &quad, k);
                painted = true;
            }
        }
    }
    painted.then_some(out)
}

pub fn render(assets: &Assets, look: &Look) -> Option<Image> {
    let mut textures = Textures { assets, seen: HashMap::new() };
    match look {
        Look::Flat(layers) => flat(&mut textures, layers),
        Look::Block(elements) => block(&mut textures, elements),
    }
}
