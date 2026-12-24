/// A damped spring: what makes the drop feel liquid.
#[derive(Clone, Copy, Debug)]
pub struct Spring {
    pub x: f32,
    pub v: f32,
    pub goal: f32,
}

impl Spring {
    pub fn at(x: f32) -> Self {
        Spring { x, v: 0.0, goal: x }
    }
    /// stiffness ~ speed; damping 1.0 = no bounce
    pub fn step(&mut self, dt: f32, stiffness: f32, damping: f32) {
        let c = 2.0 * stiffness.sqrt() * damping;
        let mut left = dt.min(0.05);
        while left > 0.0 {
            let h = left.min(0.004);
            self.v += ((self.goal - self.x) * stiffness - self.v * c) * h;
            self.x += self.v * h;
            left -= h;
        }
    }
    pub fn snap(&mut self) {
        self.x = self.goal;
        self.v = 0.0;
    }
    pub fn moving(&self, eps: f32) -> bool {
        (self.goal - self.x).abs() > eps || self.v.abs() > eps * 12.0
    }
}
