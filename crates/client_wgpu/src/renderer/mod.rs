//! GPU rendering core: invisible depth-only occlusion pass + 2 instanced point/SDF pipelines.
//!
//! Passes:
//! 1. Invisible Depth-Only Occlusion Pass (`depth_write = true, color_writes = EMPTY`) per `AstroNode`.
//! 2. Instanced Point / Dot-Chain Pipeline (surface nodes, orbit dot chains, ecliptic grid, drop-lines).
//! 3. Instanced SDF Icon Pipeline (central `AstroNode` beacons, hover reticles, selection brackets).

mod buffer;
pub mod geometry;
mod pipelines;

use std::mem::size_of;

use bytemuck::{Pod, Zeroable};
use wgpu::util::DeviceExt;

use crate::renderer::buffer::DynamicBuffer;
use crate::renderer::geometry::{OccluderInstance, generate_unit_sphere};
use crate::renderer::pipelines::{
    create_camera_binding, create_dash_pipeline, create_depth_occluder_pipeline,
    create_icon_pipeline, create_point_pipeline,
};

/// Reverse-Z 32-bit floating-point depth format for solar-system scale precision.
pub const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// Dark charcoal/slate void clear color (strictly monotone telemetry aesthetic).
const CLEAR_VOID_COLOR: wgpu::Color = wgpu::Color {
    r: 0.043,
    g: 0.051,
    b: 0.063,
    a: 1.0,
};

/// SDF icon kind constants shared with `sdf_icons.wgsl`.
pub const ICON_KIND_STAR: u32 = 0;
pub const ICON_KIND_PLANET: u32 = 1;
pub const ICON_KIND_MOON: u32 = 2;
pub const ICON_KIND_HOVER: u32 = 3;
pub const ICON_KIND_SELECTED: u32 = 4;
pub const ICON_KIND_CHOKEPOINT: u32 = 5;
pub const ICON_KIND_STALLED_CARGO: u32 = 6;

/// SDF icon flag indicating the currently focused `AstroNode`.
pub const ICON_FLAG_FOCUSED: u32 = 1;

/// Camera & horizon-culling uniform block uploaded once per frame.
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct CameraUniform {
    pub view_proj: [[f32; 4]; 4],
    pub viewport_px: [f32; 2],
    #[allow(clippy::pub_underscore_fields)]
    pub _pad: [f32; 2],
}

/// Per-instance GPU attributes for the Instanced Point / Dot-Chain Pipeline.
///
/// For planetary `SurfaceNode` instances, `normal_world` enables exact perspective horizon culling
/// (`dot(normal_world, -pos_rte) >= 0.0`). Set `normal_world = [0.0, 0.0, 0.0]` for unculled
/// orbital trajectory dots, ecliptic dots, and vertical drop-line dots.
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct PointInstance {
    pub pos_rte: [f32; 3],
    pub size_px: f32,
    pub normal_world: [f32; 3],
    pub node_id: u32,
    pub color_rgba: [f32; 4],
}

/// Per-instance GPU attributes for the Instanced Vector Flow Dash Pipeline (`flow_dashes.wgsl`).
///
/// Anchored at `anchor_rte` with tangent tip at `anchor_rte + tip_offset_rte`.
/// Set `normal_world = [0.0, 0.0, 0.0]` for unculled AEQD Radar Mode dashes.
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct DashInstance {
    pub anchor_rte: [f32; 3],
    pub width_px: f32,
    pub tip_offset_rte: [f32; 3],
    pub min_length_px: f32,
    pub normal_world: [f32; 3],
    pub perp_offset_px: f32,
    pub color_rgba: [f32; 4],
}

/// Per-instance GPU attributes for the Instanced SDF Icon Pipeline (`AstroNode` beacons, brackets).
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct IconInstance {
    pub pos_rte: [f32; 3],
    pub size_px: f32,
    pub color_rgba: [f32; 4],
    pub kind: u32,
    pub flags: u32,
    #[allow(clippy::pub_underscore_fields)]
    pub _pad: [u32; 2],
}

/// Per-frame draw lists uploaded to the GPU by `SceneRenderer`.
#[derive(Debug, Default)]
pub struct FrameDrawLists {
    pub camera_uniform: CameraUniform,
    pub occluders: Vec<OccluderInstance>,
    pub points: Vec<PointInstance>,
    pub dashes: Vec<DashInstance>,
    pub icons: Vec<IconInstance>,
}

impl Default for CameraUniform {
    fn default() -> Self {
        Self::zeroed()
    }
}

/// Owns the 3D `wgpu` pipelines, depth buffer, and dynamic instance buffers.
#[derive(Debug)]
pub struct SceneRenderer {
    camera_buffer: wgpu::Buffer,
    camera_bind_group: wgpu::BindGroup,
    sphere_vertices: wgpu::Buffer,
    sphere_indices: wgpu::Buffer,
    sphere_index_count: u32,
    occluder_pipeline: wgpu::RenderPipeline,
    point_pipeline: wgpu::RenderPipeline,
    dash_pipeline: wgpu::RenderPipeline,
    icon_pipeline: wgpu::RenderPipeline,
    occluder_instances: DynamicBuffer,
    point_instances: DynamicBuffer,
    dash_instances: DynamicBuffer,
    icon_instances: DynamicBuffer,
    depth_view: wgpu::TextureView,
    depth_size: [u32; 2],
}

impl SceneRenderer {
    /// Initializes all 3 GPU passes, unit occlusion sphere mesh, and depth attachment.
    pub fn new(
        device: &wgpu::Device,
        color_format: wgpu::TextureFormat,
        width: u32,
        height: u32,
    ) -> Self {
        let (camera_buffer, camera_layout, camera_bind_group) = create_camera_binding(device);
        let sphere = generate_unit_sphere(24, 36);
        let sphere_vertices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("unit_sphere_vertex_buffer"),
            contents: bytemuck::cast_slice(&sphere.vertices),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let sphere_indices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("unit_sphere_index_buffer"),
            contents: bytemuck::cast_slice(&sphere.indices),
            usage: wgpu::BufferUsages::INDEX,
        });

        let occluder_pipeline =
            create_depth_occluder_pipeline(device, &camera_layout, color_format, DEPTH_FORMAT);
        let point_pipeline =
            create_point_pipeline(device, &camera_layout, color_format, DEPTH_FORMAT);
        let dash_pipeline =
            create_dash_pipeline(device, &camera_layout, color_format, DEPTH_FORMAT);
        let icon_pipeline =
            create_icon_pipeline(device, &camera_layout, color_format, DEPTH_FORMAT);

        let occluder_instances = DynamicBuffer::new(
            device,
            "occluder_instances",
            wgpu::BufferUsages::VERTEX,
            (size_of::<OccluderInstance>() * 32) as u64,
        );
        let point_instances = DynamicBuffer::new(
            device,
            "point_instances",
            wgpu::BufferUsages::VERTEX,
            (size_of::<PointInstance>() * 65_536) as u64,
        );
        let dash_instances = DynamicBuffer::new(
            device,
            "dash_instances",
            wgpu::BufferUsages::VERTEX,
            (size_of::<DashInstance>() * 16_384) as u64,
        );
        let icon_instances = DynamicBuffer::new(
            device,
            "icon_instances",
            wgpu::BufferUsages::VERTEX,
            (size_of::<IconInstance>() * 64) as u64,
        );

        let safe_w = width.max(1);
        let safe_h = height.max(1);
        let depth_view = create_depth_view(device, safe_w, safe_h);

        Self {
            camera_buffer,
            camera_bind_group,
            sphere_vertices,
            sphere_indices,
            sphere_index_count: sphere.indices.len() as u32,
            occluder_pipeline,
            point_pipeline,
            dash_pipeline,
            icon_pipeline,
            occluder_instances,
            point_instances,
            dash_instances,
            icon_instances,
            depth_view,
            depth_size: [safe_w, safe_h],
        }
    }

    /// Recreates the Reverse-Z depth texture when the swapchain size changes.
    pub fn resize(&mut self, device: &wgpu::Device, width: u32, height: u32) {
        let safe_w = width.max(1);
        let safe_h = height.max(1);
        if self.depth_size == [safe_w, safe_h] {
            return;
        }
        self.depth_view = create_depth_view(device, safe_w, safe_h);
        self.depth_size = [safe_w, safe_h];
    }

    /// Uploads frame draw lists and records Passes 1, 2, and 3 into `encoder`.
    pub fn render_scene(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target_view: &wgpu::TextureView,
        frame: &FrameDrawLists,
    ) {
        queue.write_buffer(
            &self.camera_buffer,
            0,
            bytemuck::bytes_of(&frame.camera_uniform),
        );

        let occluder_count = self
            .occluder_instances
            .write_slice(device, queue, &frame.occluders);
        let point_count = self
            .point_instances
            .write_slice(device, queue, &frame.points);
        let dash_count = self.dash_instances.write_slice(device, queue, &frame.dashes);
        let icon_count = self.icon_instances.write_slice(device, queue, &frame.icons);

        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("synthetic_overview_3d_pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(CLEAR_VOID_COLOR),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &self.depth_view,
                depth_ops: Some(wgpu::Operations {
                    // Reverse-Z clears to 0.0 (far infinity); closer fragments have larger z.
                    load: wgpu::LoadOp::Clear(0.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });

        // Pass 1: Invisible Depth-Only Occlusion Pass.
        if occluder_count > 0 {
            pass.set_pipeline(&self.occluder_pipeline);
            pass.set_bind_group(0, &self.camera_bind_group, &[]);
            pass.set_vertex_buffer(0, self.sphere_vertices.slice(..));
            pass.set_vertex_buffer(1, self.occluder_instances.slice_all());
            pass.set_index_buffer(self.sphere_indices.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..self.sphere_index_count, 0, 0..occluder_count);
        }

        // Pass 2: Instanced Point / Dot-Chain Pipeline.
        if point_count > 0 {
            pass.set_pipeline(&self.point_pipeline);
            pass.set_bind_group(0, &self.camera_bind_group, &[]);
            pass.set_vertex_buffer(0, self.point_instances.slice_all());
            pass.draw(0..6, 0..point_count);
        }

        // Pass 3: Instanced Vector Flow Dash Pipeline.
        if dash_count > 0 {
            pass.set_pipeline(&self.dash_pipeline);
            pass.set_bind_group(0, &self.camera_bind_group, &[]);
            pass.set_vertex_buffer(0, self.dash_instances.slice_all());
            pass.draw(0..6, 0..dash_count);
        }

        // Pass 4: Instanced SDF Icon Pipeline.
        if icon_count > 0 {
            pass.set_pipeline(&self.icon_pipeline);
            pass.set_bind_group(0, &self.camera_bind_group, &[]);
            pass.set_vertex_buffer(0, self.icon_instances.slice_all());
            pass.draw(0..6, 0..icon_count);
        }
    }
}

fn create_depth_view(device: &wgpu::Device, width: u32, height: u32) -> wgpu::TextureView {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("reverse_z_depth_texture"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: DEPTH_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    texture.create_view(&wgpu::TextureViewDescriptor::default())
}
