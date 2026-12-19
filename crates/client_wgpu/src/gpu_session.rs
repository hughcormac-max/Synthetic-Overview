use std::fmt;
use std::sync::Arc;

use egui_wgpu::{Renderer as EguiRenderer, RendererOptions};
use egui_winit::State as EguiWinitState;
use winit::dpi::PhysicalSize;
use winit::window::Window;

use crate::gpu_common::{
    create_adapter_device_queue, encode_scene_and_egui_passes, init_egui_context,
};
use crate::hud::{HudActions, HudState};
use crate::radar_hud::RadarHudView;
use crate::renderer::{FrameDrawLists, SceneRenderer};
use crate::scene::SceneState;

/// Owns the live `winit` window, `wgpu` device/surface, 3D `SceneRenderer`, and `egui-wgpu` overlay.
pub struct GpuSession {
    pub window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    surface_config: wgpu::SurfaceConfiguration,
    scene_renderer: SceneRenderer,
    pub egui_ctx: egui::Context,
    pub egui_state: EguiWinitState,
    egui_renderer: EguiRenderer,
}

impl fmt::Debug for GpuSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GpuSession")
            .field("width", &self.surface_config.width)
            .field("height", &self.surface_config.height)
            .field("format", &self.surface_config.format)
            .finish_non_exhaustive()
    }
}

impl GpuSession {
    /// Initializes `wgpu` surface, adapter, device, 3-pass `SceneRenderer`, and `egui-wgpu`.
    pub fn new(window: Arc<Window>) -> Result<Self, String> {
        let size = window.inner_size();
        let width = size.width.max(1);
        let height = size.height.max(1);

        let instance = wgpu::Instance::default();
        let surface = instance
            .create_surface(Arc::clone(&window))
            .map_err(|e| format!("create_surface failed: {e}"))?;

        let (adapter, device, queue) =
            create_adapter_device_queue(&instance, Some(&surface), false)?;

        let caps = surface.get_capabilities(&adapter);
        let format = select_surface_format(&caps.formats)?;
        let present_mode = if caps.present_modes.contains(&wgpu::PresentMode::Fifo) {
            wgpu::PresentMode::Fifo
        } else {
            caps.present_modes[0]
        };

        let surface_config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width,
            height,
            present_mode,
            alpha_mode: caps.alpha_modes[0],
            view_formats: Vec::new(),
            desired_maximum_frame_latency: 2,
            color_space: wgpu::SurfaceColorSpace::Auto,
        };
        surface.configure(&device, &surface_config);

        let scene_renderer = SceneRenderer::new(&device, format, width, height);
        let egui_ctx = init_egui_context();
        let egui_state = EguiWinitState::new(
            egui_ctx.clone(),
            egui::ViewportId::ROOT,
            &window,
            Some(window.scale_factor() as f32),
            None,
            Some(device.limits().max_texture_dimension_2d as usize),
        );
        let egui_renderer = EguiRenderer::new(&device, format, RendererOptions::default());

        Ok(Self {
            window,
            surface,
            device,
            queue,
            surface_config,
            scene_renderer,
            egui_ctx,
            egui_state,
            egui_renderer,
        })
    }

    /// Returns the current swapchain viewport size in physical pixels.
    pub fn viewport_px(&self) -> glam::Vec2 {
        glam::Vec2::new(
            self.surface_config.width as f32,
            self.surface_config.height as f32,
        )
    }

    /// Reconfigures the swapchain and Reverse-Z depth texture on window resize.
    pub fn resize(&mut self, new_size: PhysicalSize<u32>) {
        if new_size.width == 0 || new_size.height == 0 {
            return;
        }
        self.surface_config.width = new_size.width;
        self.surface_config.height = new_size.height;
        self.surface.configure(&self.device, &self.surface_config);
        self.scene_renderer
            .resize(&self.device, new_size.width, new_size.height);
    }

    /// Renders the 3D scene, optional Radar Mode reticle, and monotone `egui` HUD overlay.
    pub fn render_frame_with_radar(
        &mut self,
        draw_lists: &FrameDrawLists,
        hud: &mut HudState,
        scene: &SceneState,
        camera_dist_km: f64,
        radar: Option<&RadarHudView<'_>>,
    ) -> HudActions {
        let mut actions = HudActions::default();
        let (surface_texture, needs_reconfigure) = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(tex) => (tex, false),
            wgpu::CurrentSurfaceTexture::Suboptimal(tex) => (tex, true),
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                self.surface.configure(&self.device, &self.surface_config);
                return actions;
            }
            wgpu::CurrentSurfaceTexture::Timeout
            | wgpu::CurrentSurfaceTexture::Occluded
            | wgpu::CurrentSurfaceTexture::Validation => {
                return actions;
            }
        };

        let raw_input = self.egui_state.take_egui_input(&self.window);
        let clock = scene.clock();
        let mut full_output = self.egui_ctx.run_ui(raw_input, |ui| {
            actions = hud.draw_with_radar(ui, clock, camera_dist_km, scene, radar);
        });
        self.egui_state
            .handle_platform_output(&self.window, std::mem::take(&mut full_output.platform_output));

        let target_view = surface_texture
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());

        let (cmds, to_free) = encode_scene_and_egui_passes(
            &self.device,
            &self.queue,
            &mut self.scene_renderer,
            &mut self.egui_renderer,
            &self.egui_ctx,
            &target_view,
            draw_lists,
            &mut full_output,
            self.surface_config.width,
            self.surface_config.height,
        );

        self.queue.submit(cmds);
        self.queue.present(surface_texture);

        for id in to_free {
            self.egui_renderer.free_texture(&id);
        }
        if needs_reconfigure {
            self.surface.configure(&self.device, &self.surface_config);
        }

        actions
    }
}

fn select_surface_format(formats: &[wgpu::TextureFormat]) -> Result<wgpu::TextureFormat, String> {
    formats
        .iter()
        .copied()
        .find(|f| {
            !f.is_srgb()
                && matches!(
                    f,
                    wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Rgba8Unorm
                )
        })
        .or_else(|| formats.iter().copied().find(|f| !f.is_srgb()))
        .or_else(|| formats.first().copied())
        .ok_or_else(|| "surface reported no supported texture formats".to_string())
}
