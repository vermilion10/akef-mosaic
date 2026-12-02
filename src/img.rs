#[derive(Clone)]
pub struct Rgba {
    pub w: usize,
    pub h: usize,
    pub data: Vec<u8>,
}

impl Rgba {
    pub fn new(w: usize, h: usize) -> Self {
        Self { w, h, data: vec![0; w * h * 4] }
    }

    pub fn crop(&self, x: usize, y: usize, w: usize, h: usize) -> Rgba {
        let mut out = Vec::with_capacity(w * h * 4);
        for row in y..y + h {
            let s = (row * self.w + x) * 4;
            out.extend_from_slice(&self.data[s..s + w * 4]);
        }
        Rgba { w, h, data: out }
    }

    pub fn to_gray(&self) -> Gray {
        let data = self
            .data
            .chunks_exact(4)
            .map(|p| 0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32)
            .collect();
        Gray { w: self.w, h: self.h, data }
    }

    pub fn downscale_to_width(&self, max_w: usize) -> Rgba {
        if self.w <= max_w {
            return self.clone();
        }
        let nw = max_w;
        let nh = (self.h * nw / self.w).max(1);
        let mut out = Rgba::new(nw, nh);
        for y in 0..nh {
            let sy = y * self.h / nh;
            for x in 0..nw {
                let sx = x * self.w / nw;
                let s = (sy * self.w + sx) * 4;
                let d = (y * nw + x) * 4;
                out.data[d..d + 4].copy_from_slice(&self.data[s..s + 4]);
            }
        }
        out
    }

    #[inline]
    pub fn px(&self, x: usize, y: usize) -> [u8; 4] {
        let i = (y * self.w + x) * 4;
        [self.data[i], self.data[i + 1], self.data[i + 2], self.data[i + 3]]
    }
}

#[derive(Clone)]
pub struct Gray {
    pub w: usize,
    pub h: usize,
    pub data: Vec<f32>,
}

impl Gray {
    pub fn crop(&self, x: usize, y: usize, w: usize, h: usize) -> Gray {
        let mut out = Vec::with_capacity(w * h);
        for row in y..y + h {
            let s = row * self.w + x;
            out.extend_from_slice(&self.data[s..s + w]);
        }
        Gray { w, h, data: out }
    }

    pub fn resize_area(&self, nw: usize, nh: usize) -> Gray {
        let mut tmp = vec![0f32; nw * self.h];
        let sx = self.w as f32 / nw as f32;
        for x in 0..nw {
            let (a, b) = span(x, sx, self.w);
            let inv = 1.0 / (b - a) as f32;
            for y in 0..self.h {
                let row = &self.data[y * self.w..(y + 1) * self.w];
                tmp[y * nw + x] = row[a..b].iter().sum::<f32>() * inv;
            }
        }
        let mut out = vec![0f32; nw * nh];
        let sy = self.h as f32 / nh as f32;
        for y in 0..nh {
            let (a, b) = span(y, sy, self.h);
            let inv = 1.0 / (b - a) as f32;
            for yy in a..b {
                let row = &tmp[yy * nw..(yy + 1) * nw];
                for x in 0..nw {
                    out[y * nw + x] += row[x];
                }
            }
            for v in &mut out[y * nw..(y + 1) * nw] {
                *v *= inv;
            }
        }
        Gray { w: nw, h: nh, data: out }
    }
}

impl Gray {
    pub fn rot(&self, r: u8) -> Gray {
        if r % 4 == 0 {
            return self.clone();
        }
        let (cw, ch) = if r % 2 == 1 { (self.h, self.w) } else { (self.w, self.h) };
        let mut data = vec![0f32; cw * ch];
        for v in 0..ch {
            for u in 0..cw {
                let (x, y) = unrot_point(u, v, r, self.w, self.h);
                data[v * cw + u] = self.data[y * self.w + x];
            }
        }
        Gray { w: cw, h: ch, data }
    }
}

#[inline]
pub fn rot_point(x: usize, y: usize, r: u8, w: usize, h: usize) -> (usize, usize) {
    match r % 4 {
        0 => (x, y),
        1 => (h - 1 - y, x),
        2 => (w - 1 - x, h - 1 - y),
        _ => (y, w - 1 - x),
    }
}

#[inline]
pub fn unrot_point(u: usize, v: usize, r: u8, w: usize, h: usize) -> (usize, usize) {
    match r % 4 {
        0 => (u, v),
        1 => (v, h - 1 - u),
        2 => (w - 1 - u, h - 1 - v),
        _ => (w - 1 - v, u),
    }
}

pub fn rot_vec(dx: i32, dy: i32, r: u8) -> (i32, i32) {
    match r % 4 {
        0 => (dx, dy),
        1 => (-dy, dx),
        2 => (-dx, -dy),
        _ => (dy, -dx),
    }
}

pub fn unrot_vec(dx: i32, dy: i32, r: u8) -> (i32, i32) {
    rot_vec(dx, dy, (4 - r % 4) % 4)
}

fn span(i: usize, scale: f32, len: usize) -> (usize, usize) {
    let a = ((i as f32 * scale) as usize).min(len - 1);
    let b = (((i + 1) as f32 * scale).ceil() as usize).clamp(a + 1, len);
    (a, b)
}
