//! Work package: Renderer and CLI. Implements the orbit camera, perspective and orthographic (11.2).
//!
//! A camera works in the coordinates of the scene's buffers: `f32`, relative to `Scene::origin`.

use nalgebra::{Matrix4, Point3, Vector3};
use orbit_core::num::{Aabb, V3};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Projection {
    /// the vertical angle of view, in radians
    Perspective { fov: f32 },
    /// the height of the view, in metres
    Orthographic { height: f32 },
}

pub const DEFAULT_PROJECTION: Projection = Projection::Perspective {
    fov: std::f32::consts::FRAC_PI_4,
};

/// The share of the picture a fitted scene leaves free on each side.
const MARGIN: f32 = 0.06;

#[derive(Clone, Debug, PartialEq)]
pub struct Camera {
    pub eye: Point3<f32>,
    pub target: Point3<f32>,
    pub projection: Projection,
    pub aspect: f32,
    pub near: f32,
    pub far: f32,
}

/// A world position as the scene's buffers hold it.
pub fn local(p: V3, origin: V3) -> Point3<f32> {
    let d = p - origin;
    Point3::new(d.x as f32, d.y as f32, d.z as f32)
}

fn corners(b: &Aabb, origin: V3) -> [Point3<f32>; 8] {
    std::array::from_fn(|i| {
        let pick = |bit: usize, a: f64, b: f64| if i & bit == 0 { a } else { b };
        let p = V3::new(
            pick(1, b.min.x, b.max.x),
            pick(2, b.min.y, b.max.y),
            pick(4, b.min.z, b.max.z),
        );
        local(p, origin)
    })
}

/// The box of half sizes `w` and `h` from `near` to `far` in front of the eye, with the depth going from `z0` at the near
/// side to `z1` at the far one.
#[rustfmt::skip]
fn orthographic(w: f32, h: f32, (near, z0): (f32, f32), (far, z1): (f32, f32)) -> Matrix4<f32> {
    let slope = (z1 - z0) / (far - near);
    Matrix4::new(
        1.0 / w, 0.0, 0.0, 0.0,
        0.0, 1.0 / h, 0.0, 0.0,
        0.0, 0.0, -slope, z0 - slope * near,
        0.0, 0.0, 0.0, 1.0,
    )
}

/// The view from `eye` along `forward` with Z up, or north up when it looks straight up or down.
fn look(eye: &Point3<f32>, forward: &Vector3<f32>) -> Matrix4<f32> {
    let steep = forward.normalize().z.abs() > 0.9999;
    let up = if steep { Vector3::y() } else { Vector3::z() };
    Matrix4::look_at_rh(eye, &(eye + forward), &up)
}

impl Camera {
    pub fn new(aspect: f32) -> Self {
        Self {
            eye: Point3::new(3.0, 3.0, 3.0),
            target: Point3::origin(),
            projection: DEFAULT_PROJECTION,
            aspect,
            near: 0.1,
            far: 1000.0,
        }
    }

    /// The unit direction of view.
    pub fn forward(&self) -> Vector3<f32> {
        (self.target - self.eye)
            .try_normalize(1e-9)
            .unwrap_or_else(|| -Vector3::z())
    }

    pub fn view_matrix(&self) -> Matrix4<f32> {
        look(&self.eye, &self.forward())
    }

    /// The depth is reversed: 1 at the near plane and 0 at the far one. In floating point that spreads its resolution
    /// evenly over the distances, so a thin plate far away still has two sides although the near plane is close.
    #[rustfmt::skip]
    pub fn projection_matrix(&self) -> Matrix4<f32> {
        let (near, far) = (self.near, self.far);
        match self.projection {
            Projection::Perspective { fov } => {
                let f = 1.0 / (fov / 2.0).tan();
                let a = near / (far - near);
                Matrix4::new(
                    f / self.aspect, 0.0, 0.0, 0.0,
                    0.0, f, 0.0, 0.0,
                    0.0, 0.0, a, a * far,
                    0.0, 0.0, -1.0, 0.0,
                )
            }
            Projection::Orthographic { height } => {
                let h = height / 2.0;
                orthographic(h * self.aspect, h, (near, 1.0), (far, 0.0))
            }
        }
    }

    /// What to add to the z of a clip position to move it toward the eye by `share` of its distance, or, in an
    /// orthographic view, of the distance from the near to the far plane.
    pub fn nudge(&self, share: f32) -> f32 {
        match self.projection {
            Projection::Perspective { .. } => share * self.near * self.far / (self.far - self.near),
            Projection::Orthographic { .. } => share,
        }
    }

    pub fn view_projection_matrix(&self) -> Matrix4<f32> {
        self.projection_matrix() * self.view_matrix()
    }

    /// Moves the near and far planes to the bounds: done for every frame (11.2).
    pub fn fit_clip(&mut self, bounds: &Aabb, origin: V3) {
        let forward = self.forward();
        let depths = corners(bounds, origin).map(|c| (c - self.eye).dot(&forward));
        let lo = depths.iter().copied().fold(f32::INFINITY, f32::min);
        let hi = depths.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        let pad = ((hi - lo) * 0.01).max(0.01);
        let (lo, hi) = (lo - pad, hi + pad);
        match self.projection {
            Projection::Perspective { .. } => {
                // Never at or behind the eye, and on a large site still near enough to stand in a room.
                self.far = hi.max(0.1);
                self.near = lo.max((self.far * 1e-4).min(0.05));
            }
            Projection::Orthographic { .. } => (self.near, self.far) = (lo, hi),
        }
    }

    /// Looks along `forward` from where all the boxes just fill the picture, but for a margin, in its middle. The
    /// target is the point of the axis at the depth of their common centre.
    pub fn fit<'a>(
        &mut self,
        boxes: impl IntoIterator<Item = &'a Aabb>,
        origin: V3,
        forward: Vector3<f32>,
    ) {
        let mut pts: Vec<Point3<f32>> = Vec::new();
        let mut bounds = Aabb::EMPTY;
        for b in boxes {
            pts.extend(corners(b, origin));
            bounds = bounds.union(b);
        }
        if pts.is_empty() {
            return;
        }
        let center = local((bounds.min + bounds.max) * 0.5, origin);
        // x to the right, y up, z toward the eye, from the centre
        let turn = look(&center, &forward);
        pts.iter_mut().for_each(|p| *p = turn.transform_point(p));
        let max =
            |f: &dyn Fn(&Point3<f32>) -> f32| pts.iter().map(f).fold(f32::NEG_INFINITY, f32::max);
        let fill = 1.0 - 2.0 * MARGIN;
        let aspect = self.aspect;
        // Along each axis of the picture the eye sees everything from where the two outermost sight lines meet, or, in
        // an orthographic view, from midway between the two sides.
        let axis = |tan: f32, f: fn(&Point3<f32>) -> f32| {
            let (hi, lo) = (max(&|p| f(p) + tan * p.z), max(&|p| tan * p.z - f(p)));
            ((hi - lo) / 2.0, (hi + lo) / 2.0)
        };
        let (x, y, distance) = match &mut self.projection {
            Projection::Perspective { fov } => {
                let tan = (*fov / 2.0).tan() * fill;
                let (x, across) = axis(tan * aspect, |p| p.x);
                let (y, up) = axis(tan, |p| p.y);
                (x, y, (across / (tan * aspect)).max(up / tan).max(0.01))
            }
            Projection::Orthographic { height } => {
                let (x, across) = axis(0.0, |p| p.x);
                let (y, up) = axis(0.0, |p| p.y);
                *height = (2.0 * up.max(across / aspect) / fill).max(0.01);
                (x, y, max(&|p| p.z) + 1.0)
            }
        };
        let right = turn.fixed_view::<1, 3>(0, 0).transpose();
        let up = turn.fixed_view::<1, 3>(1, 0).transpose();
        self.target = center + right * x + up * y;
        self.eye = self.target - forward.normalize() * distance;
        self.fit_clip(&bounds, origin);
    }

    /// Turns to the centre of the bounds without coming nearer: the pivot of the orbit.
    pub fn aim_at_center(&mut self, bounds: &Aabb, origin: V3) {
        let forward = self.forward();
        let distance = (self.target - self.eye).norm();
        self.target = local((bounds.min + bounds.max) * 0.5, origin);
        self.eye = self.target - forward * distance;
    }
}

/// The view-projection of the sun's shadow map over the bounds, and the size of its larger texel in metres.
pub fn light_view_projection(
    bounds: &Aabb,
    origin: V3,
    to_sun: &Vector3<f32>,
    map_size: u32,
) -> (Matrix4<f32>, f32) {
    let center = local((bounds.min + bounds.max) * 0.5, origin);
    let view = look(&center, &-to_sun);
    let pts = corners(bounds, origin).map(|c| view.transform_point(&c));
    let half = |f: fn(&Point3<f32>) -> f32| pts.iter().map(|p| f(p).abs()).fold(0.01, f32::max);
    let (x, y, z) = (
        half(|p| p.x) * 1.02,
        half(|p| p.y) * 1.02,
        half(|p| p.z) * 1.02,
    );
    let proj = orthographic(x, y, (-z, 0.0), (z, 1.0));
    let texel = 2.0 * x.max(y) / map_size.max(1) as f32;
    (proj * view, texel)
}

/// Turns mouse input into an orbit about the camera's target.
#[derive(Clone, Debug, PartialEq)]
pub struct CameraController {
    /// about Z, from +X toward +Y: where the eye stands, not where it looks
    pub yaw: f32,
    pub pitch: f32,
    pub distance: f32,
    pub is_dragging: bool,
    pub last_mouse: Option<(f64, f64)>,
    reach: (f32, f32),
}

impl CameraController {
    /// Continues from where the camera stands. `size` is the diagonal of the scene: it bounds the zoom.
    pub fn from_camera(camera: &Camera, size: f32) -> Self {
        let d = camera.eye - camera.target;
        let distance = d.norm().max(1e-3);
        Self {
            yaw: d.y.atan2(d.x),
            pitch: (d.z / distance).clamp(-1.0, 1.0).asin().clamp(-1.5, 1.5),
            distance,
            is_dragging: false,
            last_mouse: None,
            reach: (0.5, (size * 10.0).max(200.0)),
        }
    }

    pub fn on_mouse_press(&mut self) {
        self.is_dragging = true;
        self.last_mouse = None;
    }

    pub fn on_mouse_release(&mut self) {
        self.is_dragging = false;
        self.last_mouse = None;
    }

    pub fn on_mouse_move(&mut self, x: f64, y: f64) {
        if !self.is_dragging {
            return;
        }
        if let Some((lx, ly)) = self.last_mouse {
            let dx = (x - lx) as f32;
            let dy = (y - ly) as f32;
            self.yaw += dx * 0.005;
            self.pitch = (self.pitch - dy * 0.005).clamp(-1.5, 1.5);
        }
        self.last_mouse = Some((x, y));
    }

    pub fn on_scroll(&mut self, delta: f32) {
        let (min, max) = self.reach;
        // A fast flick reports a large delta; the distance must not pass through zero.
        let step = (delta * 0.08).clamp(-0.5, 0.5);
        self.distance = (self.distance * (1.0 - step)).clamp(min, max);
    }

    pub fn update_camera(&self, camera: &mut Camera) {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        camera.eye = camera.target + Vector3::new(cp * cy, cp * sy, sp) * self.distance;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOX: Aabb = Aabb {
        min: V3::new(0.0, 0.0, 0.0),
        max: V3::new(8.0, 6.0, 5.0),
    };

    /// Every corner of the box on the screen, as x, y in -1 to 1 and depth in 0 to 1.
    fn on_screen(c: &Camera, origin: V3) -> Vec<Point3<f32>> {
        let m = c.view_projection_matrix();
        corners(&BOX, origin)
            .iter()
            .map(|p| m.transform_point(p))
            .collect()
    }

    fn directions() -> [Vector3<f32>; 6] {
        [
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(-1.0, 0.3, -0.4),
            Vector3::new(0.4, -0.9, -0.4),
            Vector3::new(0.0, 0.0, -1.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 1.0, 0.5),
        ]
    }

    #[test]
    fn a_fitted_view_holds_the_box_and_fills_the_picture() {
        for origin in [V3::ZERO, V3::new(4.0, 3.0, 2.0)] {
            for projection in [DEFAULT_PROJECTION, Projection::Orthographic { height: 1.0 }] {
                for (dir, aspect) in directions().into_iter().flat_map(|d| [(d, 1.8), (d, 0.5)]) {
                    let mut c = Camera::new(aspect);
                    c.projection = projection;
                    c.fit([&BOX], origin, dir);
                    let pts = on_screen(&c, origin);
                    let reach = |f: fn(&Point3<f32>) -> f32| {
                        let lo = pts.iter().map(f).fold(f32::INFINITY, f32::min);
                        (lo, pts.iter().map(f).fold(f32::NEG_INFINITY, f32::max))
                    };
                    let ((x0, x1), (y0, y1)) = (reach(|p| p.x), reach(|p| p.y));
                    let edge = 1.0 - 2.0 * MARGIN;
                    let widest = (x1 - x0).max(y1 - y0) / 2.0;
                    assert!(
                        (widest - edge).abs() < 1e-3,
                        "{projection:?} {dir:?} {aspect}: {widest}"
                    );
                    for v in [x0, y0, -x1, -y1] {
                        assert!(v >= -edge - 1e-3, "{projection:?} {dir:?} {aspect}: {v}");
                    }
                    let (z0, z1) = reach(|p| p.z);
                    assert!(z0 >= 0.0 && z1 <= 1.0, "{z0} {z1}");
                }
            }
        }
    }

    #[test]
    fn depth_falls_away_from_the_eye() {
        let mut c = Camera::new(1.0);
        c.fit([&BOX], V3::ZERO, Vector3::y());
        let m = c.view_projection_matrix();
        let depth = |y| m.transform_point(&Point3::new(4.0, y, 2.0)).z;
        assert!(depth(0.0) > depth(3.0) && depth(3.0) > depth(6.0));
    }

    /// The near plane is at depth 1 and the far one at 0, in both projections.
    #[test]
    fn the_depth_range_is_the_clip_range_reversed() {
        for projection in [DEFAULT_PROJECTION, Projection::Orthographic { height: 3.0 }] {
            let mut c = Camera::new(1.5);
            c.projection = projection;
            (c.near, c.far) = (0.25, 40.0);
            let depth = |d: f32| {
                let p = c.projection_matrix() * nalgebra::Vector4::new(0.0, 0.0, -d, 1.0);
                p.z / p.w
            };
            assert!((depth(0.25) - 1.0).abs() < 1e-6 && depth(40.0).abs() < 1e-6);
        }
    }

    /// A nudge is the same share of the distance everywhere, and far below a millimetre: this is what a constant depth
    /// bias is not.
    #[test]
    fn a_nudge_moves_by_a_share_of_the_distance() {
        let mut c = Camera::new(1.0);
        (c.near, c.far) = (0.003, 30.0);
        let (near, far) = (f64::from(c.near), f64::from(c.far));
        for d in [0.01, 0.5, 23.0, 29.0] {
            let z = near * (far - d) / (far - near) + f64::from(c.nudge(1e-3));
            // the distance whose depth is z / d
            let depth = z / d;
            let moved = near * far / (depth * (far - near) + near);
            assert!((moved / d - 0.999).abs() < 1e-5, "{d}: {moved}");
        }
        c.projection = Projection::Orthographic { height: 5.0 };
        assert_eq!(c.nudge(1e-3), 1e-3);
    }

    #[test]
    fn a_camera_inside_a_large_site_still_sees_what_is_close() {
        let site = Aabb {
            min: V3::new(-8000.0, -8000.0, 0.0),
            max: V3::new(8000.0, 8000.0, 50.0),
        };
        let mut c = Camera::new(1.0);
        c.eye = Point3::new(0.0, 0.0, 1.6);
        c.target = Point3::new(0.0, 1.0, 1.6);
        c.fit_clip(&site, V3::ZERO);
        assert!(c.near <= 0.05, "{}", c.near);
    }

    #[test]
    fn right_is_east_when_looking_north_and_from_above() {
        for dir in [Vector3::y(), -Vector3::z()] {
            let mut c = Camera::new(1.0);
            c.fit([&BOX], V3::ZERO, dir);
            let m = c.view_projection_matrix();
            let at = |x, y, z| m.transform_point(&Point3::new(x, y, z));
            assert!(at(8.0, 3.0, 2.0).x > at(0.0, 3.0, 2.0).x);
            if dir.z == 0.0 {
                assert!(at(4.0, 3.0, 5.0).y > at(4.0, 3.0, 0.0).y, "up is up");
            } else {
                assert!(at(4.0, 6.0, 0.0).y > at(4.0, 0.0, 0.0).y, "north is up");
            }
        }
    }

    #[test]
    fn clip_planes_follow_the_bounds_for_every_frame() {
        let far = Aabb {
            min: V3::new(-8000.0, -8000.0, 0.0),
            max: V3::new(8000.0, 8000.0, 10.0),
        };
        let mut c = Camera::new(1.0);
        c.eye = Point3::new(0.0, -8000.0, 5.0);
        c.target = Point3::origin();
        c.fit_clip(&far, V3::ZERO);
        assert!(c.far > 16_000.0 && c.near > 0.0, "{} {}", c.near, c.far);
        // behind the eye there is nothing, but the planes stay usable
        c.fit_clip(&BOX, V3::new(0.0, 0.0, 0.0));
        c.eye = Point3::new(0.0, 100.0, 0.0);
        c.target = Point3::new(0.0, 200.0, 0.0);
        c.fit_clip(&BOX, V3::ZERO);
        assert!(0.0 < c.near && c.near < c.far, "{} {}", c.near, c.far);
    }

    #[test]
    fn the_shadow_map_covers_the_bounds() {
        let sun = Vector3::new(0.5f32, -0.8, 1.0).normalize();
        let (m, texel) = light_view_projection(&BOX, V3::ZERO, &sun, 1000);
        for p in corners(&BOX, V3::ZERO) {
            let q = m.transform_point(&p);
            assert!(
                q.x.abs() <= 1.0 && q.y.abs() <= 1.0 && (0.0..=1.0).contains(&q.z),
                "{q}"
            );
        }
        assert!(texel > 0.005 && texel < 0.02, "{texel}");
        // nearer the sun is nearer the light
        let c = Point3::new(4.0, 3.0, 2.0);
        assert!(m.transform_point(&(c + sun)).z < m.transform_point(&c).z);
    }

    fn controller() -> (Camera, CameraController) {
        let mut c = Camera::new(1.5);
        c.fit([&BOX], V3::ZERO, Vector3::new(-0.3, 0.8, -0.5));
        let ctrl = CameraController::from_camera(&c, 11.0);
        (c, ctrl)
    }

    #[test]
    fn the_controller_continues_from_the_camera() {
        let (c, ctrl) = controller();
        let mut moved = c.clone();
        ctrl.update_camera(&mut moved);
        assert!((moved.eye - c.eye).norm() < 1e-3);
        assert_eq!(moved.target, c.target);
    }

    #[test]
    fn a_drag_orbits_only_while_the_button_is_down() {
        let (mut c, mut ctrl) = controller();
        let (yaw, pitch, distance) = (ctrl.yaw, ctrl.pitch, ctrl.distance);
        ctrl.on_mouse_move(500.0, 500.0);
        assert_eq!((ctrl.yaw, ctrl.pitch), (yaw, pitch));
        ctrl.on_mouse_press();
        ctrl.on_mouse_move(10.0, 10.0); // the first position is where the drag starts
        assert_eq!((ctrl.yaw, ctrl.pitch), (yaw, pitch));
        ctrl.on_mouse_move(110.0, 30.0);
        assert!((ctrl.yaw - yaw - 0.5).abs() < 1e-5 && (ctrl.pitch - pitch + 0.1).abs() < 1e-5);
        ctrl.on_mouse_move(110.0, 1e6);
        assert_eq!(ctrl.pitch, -1.5);
        ctrl.on_mouse_release();
        ctrl.on_mouse_move(0.0, 0.0);
        assert_eq!(ctrl.pitch, -1.5);
        ctrl.update_camera(&mut c);
        assert!(
            ((c.eye - c.target).norm() - distance).abs() < 1e-2,
            "the distance is kept"
        );
    }

    #[test]
    fn the_zoom_is_bounded_and_never_turns_inside_out() {
        let (_, mut ctrl) = controller();
        let start = ctrl.distance;
        ctrl.on_scroll(1.0);
        assert!(ctrl.distance < start);
        ctrl.on_scroll(1e6);
        assert!(ctrl.distance > 0.0);
        (0..200).for_each(|_| ctrl.on_scroll(5.0));
        assert_eq!(ctrl.distance, 0.5);
        (0..200).for_each(|_| ctrl.on_scroll(-5.0));
        assert_eq!(ctrl.distance, 200.0);
    }
}
