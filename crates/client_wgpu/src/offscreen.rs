//! Headless offscreen `wgpu` + `egui-wgpu` renderer for automated screenshot capture and testing.

use std::fmt;
use std::sync::{Arc, Mutex, mpsc};

use egui_wgpu::{Renderer as EguiRenderer, RendererOptions};
use glam::Vec2;

use crate::gpu_common::{
    create_adapter_device_queue, encode_scene_and_egui_passes, init_egui_context,
};
use crate::hud::{HudActions, HudState};
use crate::radar_hud::RadarHudView;
use crate::renderer::{FrameDrawLists, SceneRenderer};
use crate::scene::SceneState;

/// Configuration for a headless `OffscreenSession`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OffscreenConfig {
    pub width: u32,
    pub height: u32,
    pub pixels_per_point: f32,
    pub format: wgpu::TextureFormat,
    pub software_adapter: bool,
}

impl Default for OffscreenConfig {
    fn default() -> Self {
        Self {
            width: 1440,
            height: 900,
            pixels_per_point: 1.0,
            format: wgpu::TextureFormat::Rgba8Unorm,
            software_adapter: false,
        }
    }
}

/// Hardware/software adapter metadata recorded for diagnostic sidecars.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdapterTelemetry {
    pub name: String,
    pub backend: String,
    pub device_type: String,
}

/// Per-frame GPU draw-list instance counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DrawCounts {
    pub occluders: usize,
    pub points: usize,
    pub dashes: usize,
    pub icons: usize,
}

/// Output produced by rendering one headless frame and reading back RGBA8 pixels.
#[derive(Debug, Clone)]
pub struct OffscreenFrameOutput {
    pub rgba: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub actions: HudActions,
    pub egui_wants_pointer: bool,
    pub egui_wants_keyboard: bool,
    pub egui_shape_count: usize,
    pub wgpu_errors: Vec<String>,
    pub draw_counts: DrawCounts,
}

/// Windowless `wgpu` + `egui-wgpu` session sharing the exact live 3D+HUD render passes.
pub struct OffscreenSession {
    config: OffscreenConfig,
    adapter_info: AdapterTelemetry,
    device: wgpu::Device,
    queue: wgpu::Queue,
    target_texture: wgpu::Texture,
    target_view: wgpu::TextureView,
    staging_buffer: wgpu::Buffer,
    padded_bytes_per_row: u32,
    scene_renderer: SceneRenderer,
    pub egui_ctx: egui::Context,
    egui_renderer: EguiRenderer,
    uncaptured_errors: Arc<Mutex<Vec<String>>>,
}

impl fmt::Debug for OffscreenSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OffscreenSession")
            .field("width", &self.config.width)
            .field("height", &self.config.height)
            .field("pixels_per_point", &self.config.pixels_per_point)
            .field("format", &self.config.format)
            .field("adapter", &self.adapter_info)
            .finish_non_exhaustive()
    }
}

impl OffscreenSession {
    /// Initializes a windowless `wgpu` device, offscreen RGBA/BGRA target, and `egui-wgpu` renderer.
    pub fn new(config: OffscreenConfig) -> Result<Self, String> {
        let config = validate_config(config)?;
        let instance = wgpu::Instance::default();

        let (adapter, device, queue) = if config.software_adapter {
            create_adapter_device_queue(&instance, None, true)?
        } else {
            create_adapter_device_queue(&instance, None, false)
                .or_else(|_| create_adapter_device_queue(&instance, None, true))?
        };

        let raw_info = adapter.get_info();
        let adapter_info = AdapterTelemetry {
            name: raw_info.name,
            backend: format!("{:?}", raw_info.backend),
            device_type: format!("{:?}", raw_info.device_type),
        };

        let uncaptured_errors = Arc::new(Mutex::new(Vec::new()));
        let err_sink = Arc::clone(&uncaptured_errors);
        device.on_uncaptured_error(Arc::new(move |err| {
            if let Ok(mut list) = err_sink.lock() {
                list.push(err.to_string());
            }
        }));

        let init_scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let (target_texture, target_view, staging_buffer, padded_bytes_per_row) =
            create_offscreen_targets(&device, config.width, config.height, config.format);
        let scene_renderer = SceneRenderer::new(&device, config.format, config.width, config.height);
        let egui_ctx = init_egui_context();
        egui_ctx.set_zoom_factor(1.0);
        let egui_renderer = EguiRenderer::new(&device, config.format, RendererOptions::default());

        let init_err = pollster::block_on(init_scope.pop());
        if let Some(err) = init_err {
            return Err(format!("wgpu validation error during offscreen init: {err}"));
        }

        let mut session = Self {
            config,
            adapter_info,
            device,
            queue,
            target_texture,
            target_view,
            staging_buffer,
            padded_bytes_per_row,
            scene_renderer,
            egui_ctx,
            egui_renderer,
            uncaptured_errors,
        };
        let leaked = session.drain_uncaptured_errors();
        if !leaked.is_empty() {
            return Err(format!("uncaptured wgpu error during init: {}", leaked.join("; ")));
        }
        Ok(session)
    }

    pub fn adapter_info(&self) -> &AdapterTelemetry {
        &self.adapter_info
    }

    pub fn config(&self) -> &OffscreenConfig {
        &self.config
    }

    pub fn viewport_px(&self) -> Vec2 {
        Vec2::new(self.config.width as f32, self.config.height as f32)
    }

    pub fn egui_wants_pointer(&self) -> bool {
        self.egui_ctx.egui_wants_pointer_input()
    }

    pub fn egui_wants_keyboard(&self) -> bool {
        self.egui_ctx.egui_wants_keyboard_input()
    }

    /// Reallocates offscreen render target, depth buffer, and staging buffer if dimensions change.
    pub fn resize_if_needed(
        &mut self,
        width: u32,
        height: u32,
        pixels_per_point: f32,
    ) -> Result<(), String> {
        let next = validate_config(OffscreenConfig {
            width,
            height,
            pixels_per_point,
            ..self.config
        })?;
        self.config.pixels_per_point = next.pixels_per_point;
        self.egui_ctx.set_zoom_factor(1.0);
        if self.config.width == next.width && self.config.height == next.height {
            return Ok(());
        }
        let (target_texture, target_view, staging_buffer, padded_bytes_per_row) =
            create_offscreen_targets(&self.device, next.width, next.height, self.config.format);
        self.target_texture = target_texture;
        self.target_view = target_view;
        self.staging_buffer = staging_buffer;
        self.padded_bytes_per_row = padded_bytes_per_row;
        self.scene_renderer
            .resize(&self.device, next.width, next.height);
        self.config.width = next.width;
        self.config.height = next.height;
        Ok(())
    }

    /// Renders one frame with raw `egui::Event` input and reads back RGBA8 pixels synchronously.
    #[allow(clippy::too_many_arguments)]
    pub fn render_frame(
        &mut self,
        draw_lists: &FrameDrawLists,
        hud: &mut HudState,
        scene: &SceneState,
        camera_dist_km: f64,
        radar: Option<&RadarHudView<'_>>,
        events: Vec<egui::Event>,
        time_sec: f64,
        readback_pixels: bool,
    ) -> Result<OffscreenFrameOutput, String> {
        let validation_scope = self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let raw_input = build_raw_input(
            self.config.width,
            self.config.height,
            self.config.pixels_per_point,
            self.device.limits().max_texture_dimension_2d as usize,
            time_sec,
            events,
        );

        let mut actions = HudActions::default();
        let clock = scene.clock();
        let mut full_output = self.egui_ctx.run_ui(raw_input, |ui| {
            actions = hud.draw_with_radar(ui, clock, camera_dist_km, scene, radar);
        });
        let egui_shape_count = full_output.shapes.len();

        let (mut cmds, to_free) = encode_scene_and_egui_passes(
            &self.device,
            &self.queue,
            &mut self.scene_renderer,
            &mut self.egui_renderer,
            &self.egui_ctx,
            &self.target_view,
            draw_lists,
            &mut full_output,
            self.config.width,
            self.config.height,
        );

        if readback_pixels {
            let mut copy_encoder =
                self.device
                    .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                        label: Some("offscreen_readback_encoder"),
                    });
            copy_encoder.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo {
                    texture: &self.target_texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::TexelCopyBufferInfo {
                    buffer: &self.staging_buffer,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(self.padded_bytes_per_row),
                        rows_per_image: Some(self.config.height),
                    },
                },
                wgpu::Extent3d {
                    width: self.config.width,
                    height: self.config.height,
                    depth_or_array_layers: 1,
                },
            );
            cmds.push(copy_encoder.finish());
        }

        let submission = self.queue.submit(cmds);
        let rgba = if readback_pixels {
            self.read_staging_rgba(submission)?
        } else {
            let _ = self.device.poll(wgpu::PollType::Wait {
                submission_index: Some(submission),
                timeout: None,
            });
            Vec::new()
        };

        for id in to_free {
            self.egui_renderer.free_texture(&id);
        }

        let mut wgpu_errors = self.drain_uncaptured_errors();
        if let Some(err) = pollster::block_on(validation_scope.pop()) {
            wgpu_errors.push(err.to_string());
        }

        Ok(OffscreenFrameOutput {
            rgba,
            width: self.config.width,
            height: self.config.height,
            actions,
            egui_wants_pointer: self.egui_ctx.egui_wants_pointer_input(),
            egui_wants_keyboard: self.egui_ctx.egui_wants_keyboard_input(),
            egui_shape_count,
            wgpu_errors,
            draw_counts: DrawCounts {
                occluders: draw_lists.occluders.len(),
                points: draw_lists.points.len(),
                dashes: draw_lists.dashes.len(),
                icons: draw_lists.icons.len(),
            },
        })
    }

    fn read_staging_rgba(&self, submission: wgpu::SubmissionIndex) -> Result<Vec<u8>, String> {
        let slice = self.staging_buffer.slice(..);
        let (tx, rx) = mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        self.device
            .poll(wgpu::PollType::Wait {
                submission_index: Some(submission),
                timeout: None,
            })
            .map_err(|e| format!("device.poll failed during readback: {e}"))?;
        let map_res = rx
            .recv()
            .map_err(|e| format!("readback map channel closed: {e}"))?;
        map_res.map_err(|e| format!("staging buffer map_async failed: {e}"))?;

        let mapped = slice
            .get_mapped_range()
            .map_err(|e| format!("staging buffer get_mapped_range failed: {e}"))?;
        let unpadded = (self.config.width as usize) * 4;
        let padded = self.padded_bytes_per_row as usize;
        let height = self.config.height as usize;
        let is_bgra = self.config.format == wgpu::TextureFormat::Bgra8Unorm;

        let mut rgba = Vec::with_capacity(unpadded * height);
        for row in 0..height {
            let src = &mapped[row * padded..row * padded + unpadded];
            if is_bgra {
                for px in src.chunks_exact(4) {
                    rgba.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
                }
            } else {
                rgba.extend_from_slice(src);
            }
        }
        drop(mapped);
        self.staging_buffer.unmap();
        Ok(rgba)
    }

    fn drain_uncaptured_errors(&mut self) -> Vec<String> {
        self.uncaptured_errors
            .lock()
            .map(|mut list| std::mem::take(&mut *list))
            .unwrap_or_default()
    }
}

fn validate_config(config: OffscreenConfig) -> Result<OffscreenConfig, String> {
    if config.width == 0 || config.height == 0 {
        return Err(format!(
            "offscreen dimensions must be > 0 (got {}x{})",
            config.width, config.height
        ));
    }
    if !config.pixels_per_point.is_finite() || config.pixels_per_point <= 0.0 {
        return Err(format!(
            "offscreen pixels_per_point must be finite and > 0 (got {})",
            config.pixels_per_point
        ));
    }
    if !matches!(
        config.format,
        wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Bgra8Unorm
    ) {
        return Err(format!(
            "unsupported offscreen format {:?} (expected Rgba8Unorm or Bgra8Unorm)",
            config.format
        ));
    }
    Ok(config)
}

fn create_offscreen_targets(
    device: &wgpu::Device,
    width: u32,
    height: u32,
    format: wgpu::TextureFormat,
) -> (wgpu::Texture, wgpu::TextureView, wgpu::Buffer, u32) {
    let target_texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("offscreen_color_target"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let target_view = target_texture.create_view(&wgpu::TextureViewDescriptor::default());

    let unpadded = width * 4;
    let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let padded_bytes_per_row = unpadded.div_ceil(align) * align;
    let staging_buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("offscreen_readback_staging"),
        size: u64::from(padded_bytes_per_row) * u64::from(height),
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });

    (target_texture, target_view, staging_buffer, padded_bytes_per_row)
}

fn build_raw_input(
    width_px: u32,
    height_px: u32,
    pixels_per_point: f32,
    max_texture_side: usize,
    time_sec: f64,
    events: Vec<egui::Event>,
) -> egui::RawInput {
    let size_pts = egui::Vec2::new(
        width_px as f32 / pixels_per_point,
        height_px as f32 / pixels_per_point,
    );
    let mut raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size_pts)),
        max_texture_side: Some(max_texture_side),
        time: Some(time_sec),
        events,
        ..Default::default()
    };
    raw.viewports.insert(
        egui::ViewportId::ROOT,
        egui::ViewportInfo {
            native_pixels_per_point: Some(pixels_per_point),
            ..Default::default()
        },
    );
    raw
}
