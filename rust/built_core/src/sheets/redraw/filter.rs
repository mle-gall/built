//! Conservative camera-plane rejection. Section crossings stay until all
//! cut contours have been joined, including contours enclosing the crop.
use glam::DVec3;

#[derive(Clone, Copy)]
pub struct Crop {
    pub basis: [[f64; 3]; 3],
    pub half: [f64; 2],
    pub plane: Option<[[f64; 3]; 2]>,
}

impl Crop {
    pub fn sees<const N: usize>(&self, points: &[[f64; 3]; N]) -> bool {
        let origin = DVec3::from_array(self.basis[0]);
        for i in 0..2 {
            let axis = DVec3::from_array(self.basis[i + 1]);
            let xy = points.map(|p| (DVec3::from_array(p) - origin).dot(axis));
            let lim = self.half[i] + 1e-8;
            if xy.iter().all(|v| *v < -lim) || xy.iter().all(|v| *v > lim) {
                return false;
            }
        }
        true
    }

    pub fn triangle(&self, points: &[[f64; 3]; 3]) -> bool {
        if self.sees(points) {
            return true;
        }
        let Some([at, n]) = self.plane else {
            return false;
        };
        let [at, n] = [at, n].map(DVec3::from_array);
        let side = points.map(|p| (DVec3::from_array(p) - at).dot(n) > 1e-9);
        side[1] != side[0] || side[2] != side[0]
    }
}
