//! Work package: Renderer and CLI. The views of 11.2: the four QA views and the scene's named ones.

use nalgebra::Vector3;
use orbit_core::scene::{NamedView, Scene};

use super::camera::{local, Camera, Projection, DEFAULT_PROJECTION};

/// The QA set, in the order it is exported.
pub const QA_VIEWS: [&str; 4] = ["front", "gable", "rear", "above"];

/// Where the eye of a QA view stands: yaw from +X (east) toward +Y (north), and pitch. The three standing views keep the
/// slightly turned and raised stance of the old screenshots, so that each shows two sides and the roof; `front` is seen
/// from the south, `gable` from the east and `rear` from the north. `above` looks straight down with north up.
fn stance(name: &str) -> Option<(f32, f32)> {
    match name {
        "front" => Some((-1.15, 0.40)),
        "gable" => Some((0.15, 0.35)),
        "rear" => Some((1.99, 0.40)),
        _ => None,
    }
}

/// Why there is no camera for a view.
#[derive(Clone, Debug, PartialEq)]
pub enum ViewError {
    Unknown(String),
    /// the `ortho_height` of the view
    Height(String, f64),
    /// its eye or its target is not a point
    Place(String),
}

impl std::fmt::Display for ViewError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unknown(name) => write!(f, "there is no view `{name}`"),
            Self::Height(name, h) => write!(f, "the view `{name}` cannot be {h} m high"),
            Self::Place(name) => write!(f, "the view `{name}` has no finite eye and target"),
        }
    }
}

impl std::error::Error for ViewError {}

/// The camera of a view by name: a QA view fitted to the bounds of the scene's items, or one of the scene's own. The
/// QA views come first, whatever the document calls its own: the screenshots stay comparable.
pub fn camera(scene: &Scene, name: &str, aspect: f32) -> Result<Camera, ViewError> {
    let mut camera = Camera::new(aspect);
    let forward = if name == "above" {
        camera.projection = Projection::Orthographic { height: 1.0 };
        -Vector3::z()
    } else if let Some((yaw, pitch)) = stance(name) {
        let (sy, cy) = yaw.sin_cos();
        let (sp, cp) = pitch.sin_cos();
        -Vector3::new(cp * cy, cp * sy, sp)
    } else {
        let view = scene.views.iter().find(|v| &*v.name == name);
        return named(scene, view.ok_or(ViewError::Unknown(name.into()))?, aspect);
    };
    camera.fit(scene.items.iter().map(|i| &i.bounds), scene.origin, forward);
    Ok(camera)
}

fn named(scene: &Scene, view: &NamedView, aspect: f32) -> Result<Camera, ViewError> {
    let name = || view.name.to_string();
    if ![view.eye, view.target]
        .iter()
        .all(|p| p.x.is_finite() && p.y.is_finite() && p.z.is_finite())
    {
        return Err(ViewError::Place(name()));
    }
    let mut camera = Camera::new(aspect);
    camera.eye = local(view.eye, scene.origin);
    camera.target = local(view.target, scene.origin);
    camera.projection = match view.ortho_height {
        // Not one that a camera's f32 rounds to nothing or to infinity either.
        Some(h) if h > 0.0 && (h as f32).is_normal() => {
            Projection::Orthographic { height: h as f32 }
        }
        Some(h) => return Err(ViewError::Height(name(), h)),
        None => DEFAULT_PROJECTION,
    };
    camera.fit_clip(&scene.bounds, scene.origin);
    Ok(camera)
}

/// The names `--view` accepts for this scene: the QA views, then its own.
pub fn names(scene: &Scene) -> Vec<String> {
    let own = scene.views.iter().map(|v| v.name.to_string());
    let mut all: Vec<String> = QA_VIEWS.iter().map(|v| v.to_string()).collect();
    all.extend(own.filter(|n| !QA_VIEWS.contains(&n.as_str())));
    all
}
