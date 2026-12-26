//! Work package: Renderer and CLI. Implements the interactive window and its controls (11.2).

use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{anyhow, Context, Result};
use orbit_core::scene::Scene;
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalSize};
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, NamedKey};
use winit::window::{Window, WindowId};

use crate::render::camera::{Camera, CameraController};
use crate::render::gpu_scene::{DrawList, GpuScene};
use crate::render::passes::{FrameSettings, Renderer, Targets};
use crate::render::pipeline::features;
use crate::render::views;

const POLL: Duration = Duration::from_millis(250);

/// What a poll of the file found.
pub enum Update {
    None,
    /// the new model, to swap in
    Scene(Box<Scene>),
    /// another viewer has taken the file
    Close,
}

pub struct Options {
    pub title: String,
    pub settings: FrameSettings,
    /// close after this many frames, for a trial run without a hand on the mouse
    pub frames: Option<u32>,
}

/// Opens the window and returns when it is closed. `poll` is asked every 250 ms.
pub fn run(scene: Scene, options: Options, poll: impl FnMut() -> Update) -> Result<()> {
    let event_loop = EventLoop::new().context("cannot start the event loop")?;
    let mut app = App {
        scene,
        options,
        poll,
        next_poll: Instant::now() + POLL,
        view: None,
        error: None,
    };
    event_loop.run_app(&mut app)?;
    match app.error {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

struct App<P> {
    scene: Scene,
    options: Options,
    poll: P,
    next_poll: Instant,
    view: Option<View>,
    error: Option<anyhow::Error>,
}

/// Everything that needs the window to exist.
struct View {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    renderer: Renderer,
    targets: Targets,
    uploaded: GpuScene,
    list: DrawList,
    camera: Camera,
    controller: CameraController,
}

/// What a key press asks of the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    None,
    Redraw,
    Close,
}

/// `E` cycles the view modes, once however long it is held; `[` and `]` make the edges thinner and thicker; `Escape`
/// closes.
fn on_key(settings: &mut FrameSettings, key: Key<&str>, repeat: bool) -> Action {
    match key {
        Key::Character("e" | "E") if !repeat => {
            settings.mode = settings.mode.next();
            log::info!("View mode: {}", settings.mode.label());
        }
        Key::Character("[") => settings.edge_width = (settings.edge_width - 0.5).max(0.5),
        Key::Character("]") => settings.edge_width = (settings.edge_width + 0.5).min(8.0),
        Key::Named(NamedKey::Escape) => return Action::Close,
        _ => return Action::None,
    }
    Action::Redraw
}

fn diagonal(scene: &Scene) -> f32 {
    scene.bounds.size().length() as f32
}

impl View {
    fn new(event_loop: &ActiveEventLoop, title: &str, scene: &Scene) -> Result<View> {
        let attributes = Window::default_attributes()
            .with_title(title)
            .with_inner_size(LogicalSize::new(1280, 720));
        let window = Arc::new(event_loop.create_window(attributes)?);
        let size = window.inner_size();
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor::default());
        let surface = instance.create_surface(window.clone())?;
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            compatible_surface: Some(&surface),
            ..Default::default()
        }))
        .ok_or(crate::render::headless::NoAdapter)?;
        let descriptor = wgpu::DeviceDescriptor {
            label: Some("orbit window"),
            required_features: features(&adapter),
            // The default limits, but a window as large as the adapter can show.
            required_limits: wgpu::Limits::default().using_resolution(adapter.limits()),
            ..Default::default()
        };
        let (device, queue) = pollster::block_on(adapter.request_device(&descriptor, None))?;
        let caps = surface.get_capabilities(&adapter);
        let srgb = caps.formats.iter().find(|f| f.is_srgb());
        let format = *srgb
            .or(caps.formats.first())
            .ok_or_else(|| anyhow!("the window has no picture format"))?;
        let mut config = surface
            .get_default_config(&adapter, size.width.max(1), size.height.max(1))
            .ok_or_else(|| anyhow!("the GPU cannot draw into the window"))?;
        config.format = format;
        config.present_mode = wgpu::PresentMode::Fifo;
        surface.configure(&device, &config);

        let renderer = Renderer::new(&device, format);
        let targets = Targets::new(&device, format, config.width, config.height);
        let uploaded = renderer.upload(&device, scene);
        let aspect = config.width as f32 / config.height as f32;
        let mut camera =
            views::camera(scene, "front", aspect).unwrap_or_else(|_| Camera::new(aspect));
        camera.aim_at_center(&scene.bounds, scene.origin);
        Ok(View {
            controller: CameraController::from_camera(&camera, diagonal(scene)),
            list: DrawList::all(scene),
            window,
            surface,
            device,
            queue,
            config,
            renderer,
            targets,
            uploaded,
            camera,
        })
    }

    fn resize(&mut self, size: PhysicalSize<u32>) {
        if size.width == 0 || size.height == 0 {
            return;
        }
        (self.config.width, self.config.height) = (size.width, size.height);
        self.surface.configure(&self.device, &self.config);
        self.targets = Targets::new(&self.device, self.config.format, size.width, size.height);
        self.camera.aspect = size.width as f32 / size.height as f32;
    }

    /// Swaps in another scene. The camera stays where it is in the world, although the origin may have moved.
    fn replace(&mut self, scene: &Scene) {
        let moved = crate::render::camera::local(self.uploaded.origin, scene.origin).coords;
        self.camera.target += moved;
        self.uploaded = self.renderer.upload(&self.device, scene);
        self.list = DrawList::all(scene);
    }

    fn draw(&mut self, settings: &FrameSettings) -> Result<(), wgpu::SurfaceError> {
        self.controller.update_camera(&mut self.camera);
        let output = self.surface.get_current_texture()?;
        let picture = output.texture.create_view(&Default::default());
        let mut encoder = self.device.create_command_encoder(&Default::default());
        self.renderer.draw(
            &self.queue,
            &mut encoder,
            &self.targets,
            &picture,
            &self.uploaded,
            &self.list,
            &self.camera,
            settings,
        );
        self.queue.submit([encoder.finish()]);
        self.window.pre_present_notify();
        output.present();
        Ok(())
    }
}

impl<P: FnMut() -> Update> ApplicationHandler for App<P> {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.view.is_some() {
            return;
        }
        match View::new(event_loop, &self.options.title, &self.scene) {
            Ok(view) => {
                view.window.request_redraw();
                self.view = Some(view);
            }
            Err(e) => {
                self.error = Some(e);
                event_loop.exit();
            }
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let now = Instant::now();
        if now >= self.next_poll {
            self.next_poll = now + POLL;
            match (self.poll)() {
                Update::None => {}
                Update::Close => event_loop.exit(),
                Update::Scene(scene) => {
                    self.scene = *scene;
                    if let Some(view) = &mut self.view {
                        view.replace(&self.scene);
                        view.window.request_redraw();
                    }
                }
            }
        }
        event_loop.set_control_flow(ControlFlow::WaitUntil(self.next_poll));
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        let Some(view) = self.view.as_mut() else {
            return;
        };
        let settings = &mut self.options.settings;
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => {
                view.resize(size);
                view.window.request_redraw();
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => match state {
                ElementState::Pressed => view.controller.on_mouse_press(),
                ElementState::Released => view.controller.on_mouse_release(),
            },
            WindowEvent::CursorMoved { position, .. } => {
                view.controller.on_mouse_move(position.x, position.y);
                if view.controller.is_dragging {
                    view.window.request_redraw();
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                view.controller.on_scroll(match delta {
                    MouseScrollDelta::LineDelta(_, y) => y,
                    MouseScrollDelta::PixelDelta(pos) => pos.y as f32 / 50.0,
                });
                view.window.request_redraw();
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                match on_key(settings, event.logical_key.as_ref(), event.repeat) {
                    Action::None => {}
                    Action::Redraw => view.window.request_redraw(),
                    Action::Close => event_loop.exit(),
                }
            }
            WindowEvent::RedrawRequested => {
                match view.draw(settings) {
                    Ok(()) => {}
                    Err(wgpu::SurfaceError::Lost | wgpu::SurfaceError::Outdated) => {
                        view.resize(view.window.inner_size());
                        view.window.request_redraw();
                    }
                    Err(wgpu::SurfaceError::OutOfMemory) => {
                        self.error = Some(anyhow!("out of GPU memory"));
                        event_loop.exit();
                    }
                    Err(e) => log::warn!("the frame was skipped: {e}"),
                }
                if let Some(left) = &mut self.options.frames {
                    *left = left.saturating_sub(1);
                    if *left == 0 {
                        event_loop.exit();
                    } else {
                        view.window.request_redraw();
                    }
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::passes::ViewMode;

    #[test]
    fn keys_do_what_11_2_says() {
        let mut s = FrameSettings::default();
        let e = || Key::Character("e");
        let mut modes = Vec::new();
        for key in [e(), Key::Character("E"), e()] {
            assert_eq!(on_key(&mut s, key, false), Action::Redraw);
            modes.push(s.mode);
        }
        assert_eq!(
            modes,
            [ViewMode::SolidEdges, ViewMode::Wireframe, ViewMode::Solid]
        );
        // held down it does not flicker through the modes
        assert_eq!(on_key(&mut s, e(), true), Action::None);
        assert_eq!(s, FrameSettings::default());
        assert_eq!(
            on_key(&mut s, Key::Named(NamedKey::Escape), false),
            Action::Close
        );
        for key in [Key::Character("x"), Key::Named(NamedKey::Enter)] {
            assert_eq!(on_key(&mut s, key, false), Action::None);
        }
        assert_eq!(s, FrameSettings::default());
    }

    #[test]
    fn the_edge_width_stays_between_its_limits() {
        let mut s = FrameSettings::default();
        assert_eq!(on_key(&mut s, Key::Character("]"), true), Action::Redraw);
        assert_eq!(s.edge_width, 2.0);
        (0..99).for_each(|_| _ = on_key(&mut s, Key::Character("]"), true));
        assert_eq!(s.edge_width, 8.0);
        (0..99).for_each(|_| _ = on_key(&mut s, Key::Character("["), true));
        assert_eq!(s.edge_width, 0.5);
    }
}
