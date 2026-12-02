#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Region {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

impl Region {
    pub const ENDFIELD: Region = Region { x0: 0.29, y0: 0.13, x1: 0.84, y1: 0.75 };

    pub fn pixels(&self, w: usize, h: usize) -> (usize, usize, usize, usize) {
        let x0 = ((self.x0 * w as f32).round() as usize).min(w.saturating_sub(16));
        let y0 = ((self.y0 * h as f32).round() as usize).min(h.saturating_sub(16));
        let x1 = ((self.x1 * w as f32).round() as usize).clamp(x0 + 16, w);
        let y1 = ((self.y1 * h as f32).round() as usize).clamp(y0 + 16, h);
        (x0, y0, x1 - x0, y1 - y0)
    }

    pub fn normalized(mut self) -> Self {
        if self.x0 > self.x1 {
            std::mem::swap(&mut self.x0, &mut self.x1);
        }
        if self.y0 > self.y1 {
            std::mem::swap(&mut self.y0, &mut self.y1);
        }
        self.x0 = self.x0.clamp(0.0, 0.95);
        self.y0 = self.y0.clamp(0.0, 0.95);
        self.x1 = self.x1.clamp(self.x0 + 0.05, 1.0);
        self.y1 = self.y1.clamp(self.y0 + 0.05, 1.0);
        self
    }
}

impl Default for Region {
    fn default() -> Self {
        Self::ENDFIELD
    }
}
