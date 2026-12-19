//! Shared `wgpu` device creation, `egui` context initialization, and 3D+HUD pass encoding
//! reused identically by `GpuSession` (live window) and `OffscreenSession` (headless probe).

use egui_wgpu::{Renderer as EguiRenderer, ScreenDescriptor};

use crate::hud::HudState;
use crate::renderer::{FrameDrawLists, SceneRenderer};

/// Requests a `wgpu` adapter, device, and queue for either windowed or headless use.
pub(crate) fn create_adapter_device_queue(
    instance: &wgpu::Instance,
    compatible_surface: Option<&wgpu::Surface<'_>>,
    force_fallback: bool,
) -> Result<(wgpu::Adapter, wgpu::Device, wgpu::Queue), String> {
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        compatible_surface,
        force_fallback_adapter: force_fallback,
        ..Default::default()
    }))
    .map_err(|e| format!("request_adapter failed: {e}"))?;

    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("synthetic_overview_device"),
        ..Default::default()
    }))
    .map_err(|e| format!("request_device failed: {e}"))?;

    Ok((adapter, device, queue))
}

/// Creates a styled monotone `egui::Context` shared between windowed and headless sessions.
pub(crate) fn init_egui_context() -> egui::Context {
    let egui_ctx = egui::Context::default();
    HudState::configure_style(&egui_ctx);
    egui_ctx
}

/// Records the 3D scene pass and `egui` HUD overlay pass into command buffers targeting `target_view`.
///
/// Returns `(command_buffers, textures_to_free)` so the caller submits first and frees textures after.
#[allow(clippy::too_many_arguments)]
pub(crate) fn encode_scene_and_egui_passes(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    scene_renderer: &mut SceneRenderer,
    egui_renderer: &mut EguiRenderer,
    egui_ctx: &egui::Context,
    target_view: &wgpu::TextureView,
    draw_lists: &FrameDrawLists,
    full_output: &mut egui::FullOutput,
    width: u32,
    height: u32,
) -> (Vec<wgpu::CommandBuffer>, Vec<egui::TextureId>) {
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("synthetic_overview_frame_encoder"),
    });

    scene_renderer.render_scene(device, queue, &mut encoder, target_view, draw_lists);

    let shapes = std::mem::take(&mut full_output.shapes);
    let paint_jobs = egui_ctx.tessellate(shapes, full_output.pixels_per_point);
    for (id, deltas) in std::mem::take(&mut full_output.textures_delta.set) {
        for delta in &deltas {
            egui_renderer.update_texture(device, queue, id, delta);
        }
    }

    let screen_desc = ScreenDescriptor {
        size_in_pixels: [width, height],
        pixels_per_point: full_output.pixels_per_point,
    };
    let mut cmds = egui_renderer.update_buffers(device, queue, &mut encoder, &paint_jobs, &screen_desc);

    {
        let mut egui_pass = encoder
            .begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("egui_hud_overlay_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            })
            .forget_lifetime();
        egui_renderer.render(&mut egui_pass, &paint_jobs, &screen_desc);
    }

    cmds.push(encoder.finish());
    let to_free: Vec<egui::TextureId> = std::mem::take(&mut full_output.textures_delta.free)
        .into_iter()
        .collect();
    full_output.textures_delta.clear();
    (cmds, to_free)
}
