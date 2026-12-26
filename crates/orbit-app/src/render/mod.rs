//! Work package: Renderer and CLI. The wgpu renderer of 11.2. It draws a `Scene` (11.1) and nothing else.

pub mod camera;
pub mod fixtures;
pub mod gpu_scene;
pub mod headless;
pub mod lock;
pub mod passes;
pub mod pipeline;
pub mod views;

#[cfg(test)]
mod tests;
