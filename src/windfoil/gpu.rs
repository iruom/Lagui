//! Shared Windfoil definition and layout for glyphs and vector outlines.
//! Text and mixed batches reuse a cached footprint-specialized pipeline.
use super::BandedCurve;
use crate::{
    Rect,
    gpu::{
        Damage,
        instances::{self, CapacityError, InstanceBuffer},
    },
};
use std::{
    ops::Range,
    sync::{Arc, OnceLock},
    vec::Vec,
};
use wgpu::util::DeviceExt;

/// Bytes per instance: origin/scale, outline bounds, clip, band rows, band size, color.
pub(crate) const STRIDE: usize = 80;

/// Default coverage gamma: edges blend as an sRGB compositor would over a
/// contrasting background, matching design tools and native text weight.
pub const PERCEPTUAL_COVERAGE_GAMMA: f32 = 2.2;

/// Shared Windfoil shader definition and layout for one render-target format.
///
/// Create it once per device/format and pass it to every text and vector
/// renderer. The first text renderer creates a shared footprint specialization;
/// adding subsequent fonts or atlases does not recompile either variant.
#[derive(Clone)]
pub struct Pipeline {
    pub(crate) layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
    shader: wgpu::ShaderModule,
    shared: crate::gpu::Shared,
    device: wgpu::Device,
    format: wgpu::TextureFormat,
    bidirectional: bool,
    footprint: bool,
    text: Arc<OnceLock<Pipeline>>,
    affine_variant: Arc<OnceLock<Pipeline>>,
    affine_layout: Option<wgpu::BindGroupLayout>,
    projective_variant: Arc<OnceLock<Pipeline>>,
}

impl Pipeline {
    pub(crate) fn new_text(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        Self::create(
            device,
            format,
            &crate::gpu::Shared::new(device),
            true,
            true,
            Self::shader(device),
            0,
        )
    }
    pub fn shared(&self) -> &crate::gpu::Shared {
        &self.shared
    }
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        Self::with_shared(device, format, &crate::gpu::Shared::new(device))
    }
    pub fn with_shared(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        shared: &crate::gpu::Shared,
    ) -> Self {
        Self::with_band_direction(device, format, shared, true)
    }
    /// Compare directional integration on the same source data and device.
    pub fn with_band_direction(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        shared: &crate::gpu::Shared,
        bidirectional: bool,
    ) -> Self {
        Self::create(
            device,
            format,
            shared,
            bidirectional,
            false,
            Self::shader(device),
            0,
        )
    }

    /// One device/format specialization shared across fonts and merged batches.
    pub(crate) fn for_text(&self) -> Self {
        if self.footprint {
            return self.clone();
        }
        self.text
            .get_or_init(|| {
                Self::create(
                    &self.device,
                    self.format,
                    &self.shared,
                    self.bidirectional,
                    true,
                    self.shader.clone(),
                    0,
                )
            })
            .clone()
    }

    fn shader(device: &wgpu::Device) -> wgpu::ShaderModule {
        device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Windfoil analytic coverage"),
            source: wgpu::ShaderSource::Wgsl(
                std::format!(
                    "{}{}",
                    include_str!("../../native/transforms.wgsl"),
                    include_str!("../../native/windfoil.wgsl")
                )
                .into(),
            ),
        })
    }

    /// Build the optional affine specialization before an interactive gesture.
    /// Clones of this Pipeline share the same lazily prepared specialization.
    pub fn prewarm_affine(&self) {
        let _ = self.affine();
    }
    fn affine(&self) -> &Self {
        if self.affine_layout.is_some() {
            return self;
        }
        self.affine_variant.get_or_init(|| {
            let shader = self
                .device
                .create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some("Windfoil affine analytic coverage"),
                    source: wgpu::ShaderSource::Wgsl(
                        std::format!(
                            "{}{}{}",
                            include_str!("../../native/transforms.wgsl"),
                            include_str!("../../native/windfoil.wgsl"),
                            include_str!("../../native/windfoil_affine.wgsl")
                        )
                        .into(),
                    ),
                });
            Self::create(
                &self.device,
                self.format,
                &self.shared,
                self.bidirectional,
                self.footprint,
                shader,
                1,
            )
        })
    }

    /// Precompile the optional homogeneous plane projection pipeline.
    pub fn prewarm_projective(&self) {
        let _ = self.projective();
    }
    fn projective(&self) -> &Self {
        self.projective_variant.get_or_init(|| {
            let shader = self
                .device
                .create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some("Windfoil projective coverage"),
                    source: wgpu::ShaderSource::Wgsl(
                        std::format!(
                            "{}{}{}",
                            include_str!("../../native/transforms.wgsl"),
                            include_str!("../../native/windfoil.wgsl"),
                            include_str!("../../native/windfoil_projective.wgsl")
                        )
                        .into(),
                    ),
                });
            Self::create(
                &self.device,
                self.format,
                &self.shared,
                self.bidirectional,
                self.footprint,
                shader,
                2,
            )
        })
    }

    fn create(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        shared: &crate::gpu::Shared,
        bidirectional: bool,
        footprint: bool,
        shader: wgpu::ShaderModule,
        mode: u8,
    ) -> Self {
        let entries: [wgpu::BindGroupLayoutEntry; 3] =
            core::array::from_fn(|i| wgpu::BindGroupLayoutEntry {
                binding: i as u32,
                visibility: if i == 0 {
                    wgpu::ShaderStages::VERTEX_FRAGMENT
                } else {
                    wgpu::ShaderStages::FRAGMENT
                },
                ty: wgpu::BindingType::Buffer {
                    ty: if i == 0 {
                        wgpu::BufferBindingType::Uniform
                    } else {
                        wgpu::BufferBindingType::Storage { read_only: true }
                    },
                    has_dynamic_offset: false,
                    min_binding_size: wgpu::BufferSize::new([16, 32, 28][i]),
                },
                count: None,
            });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Windfoil layout"),
            entries: &entries,
        });
        let affine_layout = (mode != 0).then(|| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("Windfoil affine placement"),
                entries: &[wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new(if mode == 2 { 144 } else { 32 }),
                    },
                    count: None,
                }],
            })
        });
        let mut layouts = std::vec![Some(&layout), Some(&shared.transforms)];
        if let Some(layout) = &affine_layout {
            layouts.push(Some(layout));
        }
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("Windfoil pipeline layout"),
            bind_group_layouts: &layouts,
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Windfoil pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some(if mode == 2 {
                    "vertex_projective"
                } else if mode == 1 {
                    "vertex_affine"
                } else {
                    "vertex_main"
                }),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: STRIDE as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![
                        0 => Float32x4, 1 => Float32x4, 2 => Float32x4,
                        3 => Uint32x2, 4 => Float32x2, 5 => Float16x4, 6 => Uint32, 7 => Float32
                    ],
                })],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some(if mode == 2 {
                    "fragment_projective"
                } else if mode == 1 {
                    "fragment_affine"
                } else {
                    "fragment_main"
                }),
                compilation_options: wgpu::PipelineCompilationOptions {
                    constants: &[
                        ("bidirectional", if bidirectional { 1. } else { 0. }),
                        ("reuse_footprint", if footprint { 1. } else { 0. }),
                    ],
                    ..Default::default()
                },
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        Self {
            layout,
            pipeline,
            shader,
            shared: shared.clone(),
            device: device.clone(),
            format,
            bidirectional,
            footprint,
            text: Arc::new(OnceLock::new()),
            affine_variant: Arc::new(OnceLock::new()),
            projective_variant: Arc::new(OnceLock::new()),
            affine_layout,
        }
    }
}

/// One outline instance in logical pixels. `bounds` and band data address the
/// uploaded outline; `origin + local * scale` maps outline units to the screen.
pub(crate) struct Placement {
    pub origin: [f32; 2],
    pub scale: [f32; 2],
    pub bounds: [f32; 4],
    pub band_start: u32,
    pub bands: u32,
    pub band_h: f32,
    pub inv_h: f32,
    pub color: [f32; 4],
    pub clip: Rect,
    pub transform: crate::gpu::TransformId,
    pub baseline: Option<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CoreError {
    Capacity,
    InvalidGeometry,
}

impl From<CapacityError> for CoreError {
    fn from(_: CapacityError) -> Self {
        Self::Capacity
    }
}

/// Retained instance storage plus one uploaded outline source.
struct PlacementState<const N: usize> {
    buffer: wgpu::Buffer,
    binding: wgpu::BindGroup,
    bytes: [u8; N],
    enabled: bool,
}
pub(crate) struct Analytic {
    pipeline: Pipeline,
    viewport: wgpu::Buffer,
    binding: wgpu::BindGroup,
    instances: InstanceBuffer,
    /// (source id, curve count, row count) of the uploaded outline buffers.
    uploaded: (u64, usize, usize),
    atlas_pending_bytes: u64,
    upload_stats: crate::gpu::stats::UploadStats,
    coverage_gamma: f32,
    transform_binding: wgpu::BindGroup,
    transformed: bool,
    affine: Option<PlacementState<32>>,
    affine_dirty: bool,
    projective: Option<PlacementState<144>>,
}

fn storage(device: &wgpu::Device, label: &str, bytes: &[u8]) -> wgpu::Buffer {
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some(label),
        contents: bytes,
        usage: wgpu::BufferUsages::STORAGE,
    })
}

fn bind(
    device: &wgpu::Device,
    pipeline: &Pipeline,
    viewport: &wgpu::Buffer,
    curves: &wgpu::Buffer,
    rows: &wgpu::Buffer,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("Windfoil outline data"),
        layout: &pipeline.layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: viewport.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: curves.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: rows.as_entire_binding(),
            },
        ],
    })
}

impl Analytic {
    pub fn new(
        device: &wgpu::Device,
        pipeline: &Pipeline,
        label: &'static str,
        capacity: usize,
    ) -> Result<Self, CapacityError> {
        if capacity == 0 {
            return Err(CapacityError);
        }
        let instances = InstanceBuffer::new(device, label, STRIDE, capacity)?;
        let viewport = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Windfoil viewport"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let curves = storage(device, "empty Windfoil curves", &[0; 32]);
        let rows = storage(device, "empty Windfoil rows", &[0; 28]);
        let binding = bind(device, pipeline, &viewport, &curves, &rows);
        Ok(Self {
            pipeline: pipeline.clone(),
            transform_binding: pipeline.shared.identity.clone(),
            transformed: false,
            affine: None,
            affine_dirty: false,
            projective: None,
            viewport,
            binding,
            instances,
            uploaded: (0, 0, 0),
            atlas_pending_bytes: 0,
            upload_stats: Default::default(),
            coverage_gamma: PERCEPTUAL_COVERAGE_GAMMA,
        })
    }

    pub fn reserve(&mut self, required: usize) -> Result<(), CapacityError> {
        self.instances.reserve(required)
    }

    /// Takes effect on the next prepare. Values at or below 1 keep linear coverage.
    pub fn set_coverage_gamma(&mut self, gamma: f32) {
        self.coverage_gamma = if gamma.is_finite() { gamma.max(1.) } else { 1. };
    }

    pub fn capacity(&self) -> usize {
        self.instances.capacity()
    }

    pub fn uploaded(&self) -> (u64, usize, usize) {
        self.uploaded
    }

    /// Replaces the immutable outline buffers when the source revision changed.
    /// Submitted frames retain their previous buffers through wgpu lifetimes.
    pub fn sync(
        &mut self,
        device: &wgpu::Device,
        id: u64,
        curves: &[BandedCurve],
        rows: &[[u32; 5]],
    ) -> Result<(), CapacityError> {
        let revision = (id, curves.len(), rows.len());
        if revision == self.uploaded {
            return Ok(());
        }
        let limit = device
            .limits()
            .max_buffer_size
            .min(device.limits().max_storage_buffer_binding_size);
        if curves.len().max(1) as u64 > limit / 32 || rows.len().max(1) as u64 > limit / 20 {
            return Err(CapacityError);
        }
        let mut curve_bytes = Vec::with_capacity(curves.len().max(1) * 32);
        for curve in curves {
            for point in &curve.points {
                instances::push_f32(&mut curve_bytes, point);
            }
            instances::push_u32(&mut curve_bytes, &[curve.first_row, 0]);
        }
        curve_bytes.resize(curve_bytes.len().max(32), 0);
        // Keep the right-hand run contiguous; left-hand runs use indices.
        // Every row has a left run so a footprint can keep one ray direction.
        let mut packed_rows = Vec::with_capacity(rows.len() * 7);
        let mut indices = Vec::new();
        for row in rows {
            let start = row[0] as usize;
            let count = row[1] as usize;
            let left_start = rows
                .len()
                .checked_mul(7)
                .and_then(|v| v.checked_add(indices.len()))
                .and_then(|v| u32::try_from(v).ok())
                .ok_or(CapacityError)?;
            let mut order: Vec<usize> = (start..start + count).collect();
            order.sort_by(|&a, &b| {
                let a = curves[a].points;
                let b = curves[b].points;
                a[0][0].min(a[2][0]).total_cmp(&b[0][0].min(b[2][0]))
            });
            let split = if count > 4 {
                let mut centers: Vec<f32> = curves[start..start + count]
                    .iter()
                    .map(|q| (q.points[0][0] + q.points[2][0]) * 0.5)
                    .collect();
                centers.sort_by(f32::total_cmp);
                centers[count / 2]
            } else {
                f32::NEG_INFINITY
            };
            indices.extend(order.into_iter().map(|v| v as u32));
            packed_rows.extend_from_slice(row);
            packed_rows.extend_from_slice(&[left_start, split.to_bits()]);
        }
        packed_rows.extend(indices);
        if packed_rows.len().max(7) as u64 > limit / 4 {
            return Err(CapacityError);
        }
        let mut row_bytes = Vec::with_capacity(packed_rows.len().max(7) * 4);
        instances::push_u32(&mut row_bytes, &packed_rows);
        row_bytes.resize(row_bytes.len().max(28), 0);
        let curves = storage(device, "Windfoil curves", &curve_bytes);
        let rows = storage(device, "Windfoil rows", &row_bytes);
        self.binding = bind(device, &self.pipeline, &self.viewport, &curves, &rows);
        self.uploaded = revision;
        self.atlas_pending_bytes += (curve_bytes.len() + row_bytes.len()) as u64;
        self.instances.abandon();
        Ok(())
    }

    pub fn begin(&mut self) {
        self.instances.begin();
    }

    pub fn push(&mut self, placement: &Placement) -> Result<(), CoreError> {
        let p = placement;
        let floats = [
            p.origin[0],
            p.origin[1],
            p.scale[0],
            p.scale[1],
            p.bounds[0],
            p.bounds[1],
            p.bounds[2],
            p.bounds[3],
            p.clip.x,
            p.clip.y,
            p.clip.width,
            p.clip.height,
        ];
        if floats
            .iter()
            .chain(&p.color)
            .chain(&[p.band_h, p.inv_h])
            .any(|v| !v.is_finite())
            || p.scale[0] == 0.
            || p.scale[1] == 0.
        {
            return Err(CoreError::InvalidGeometry);
        }
        if self.instances.staged_len() >= self.instances.capacity() {
            return Err(CoreError::Capacity);
        }
        let bytes = self.instances.staged();
        instances::push_f32(bytes, &floats);
        instances::push_u32(
            bytes,
            &[
                p.band_start,
                p.bands | if p.baseline.is_some() { 0x8000_0000 } else { 0 },
            ],
        );
        instances::push_f32(bytes, &[p.band_h, p.inv_h]);
        instances::push_f16x4(bytes, p.color);
        instances::push_u32(bytes, &[p.transform.0]);
        instances::push_f32(bytes, &[p.baseline.unwrap_or(0.)]);
        Ok(())
    }

    pub fn binding(&self) -> &wgpu::BindGroup {
        &self.binding
    }

    pub fn encoded(&self) -> &[u8] {
        self.instances.encoded()
    }
    pub fn append_encoded(&mut self, bytes: &[u8], band_offset: u32) -> Result<(), CoreError> {
        for instance in bytes.chunks_exact(STRIDE) {
            let start = self.instances.staged().len();
            self.instances.staged().extend_from_slice(instance);
            let offset = u32::from_le_bytes(instance[48..52].try_into().unwrap())
                .checked_add(band_offset)
                .ok_or(CoreError::Capacity)?;
            self.instances.staged()[start + 48..start + 52].copy_from_slice(&offset.to_le_bytes());
        }
        Ok(())
    }

    pub fn abandon(&mut self) {
        self.instances.abandon();
    }

    pub fn commit_transformed(
        &mut self,
        queue: &wgpu::Queue,
        viewport: [f32; 2],
        scale_factor: f32,
        transforms: Option<&crate::gpu::Transforms>,
    ) {
        if self.transformed != transforms.is_some()
            || transforms.is_some_and(|t| t.previous(crate::gpu::TransformId::IDENTITY).is_none())
        {
            // Preserve staged instances while invalidating only residency.
            self.instances.invalidate();
        }
        self.transformed = transforms.is_some();
        self.transform_binding = transforms.map_or_else(
            || self.pipeline.shared.identity.clone(),
            |t| t.binding.clone(),
        );
        let mut uniforms = [0; 16];
        uniforms[..4].copy_from_slice(&viewport[0].to_le_bytes());
        uniforms[4..8].copy_from_slice(&viewport[1].to_le_bytes());
        uniforms[8..12].copy_from_slice(&scale_factor.to_le_bytes());
        uniforms[12..16].copy_from_slice(&self.coverage_gamma.to_le_bytes());
        let margin = 1. / scale_factor;
        self.instances
            .commit_bounds(queue, &self.viewport, uniforms, |bytes, old| {
                let id =
                    crate::gpu::TransformId(u32::from_le_bytes(bytes[72..76].try_into().unwrap()));
                let t = transforms
                    .and_then(|t| if old { t.previous(id) } else { t.get(id) })
                    .unwrap_or_default();
                damage_transformed(
                    bytes,
                    margin,
                    t,
                    scale_factor,
                    transforms.map(|t| {
                        t.clip(
                            id,
                            Rect::new(
                                instances::read_f32(bytes, 8),
                                instances::read_f32(bytes, 9),
                                instances::read_f32(bytes, 10),
                                instances::read_f32(bytes, 11),
                            ),
                            old,
                        )
                    }),
                )
            });
        self.upload_stats = self.instances.stats();
        self.upload_stats.bytes += self.atlas_pending_bytes;
        self.atlas_pending_bytes = 0;
    }

    pub fn upload_stats(&self) -> crate::gpu::stats::UploadStats {
        self.upload_stats
    }

    pub fn set_affine(
        &mut self,
        queue: &wgpu::Queue,
        placement: Option<(crate::gpu::TransformId, [f32; 6])>,
    ) -> Result<u64, CoreError> {
        let Some((target, matrix)) = placement else {
            self.affine_dirty = self.affine.as_mut().is_some_and(|state| {
                let old = state.enabled;
                state.enabled = false;
                old
            });
            return Ok(0);
        };
        if matrix.iter().any(|v| !v.is_finite()) {
            return Err(CoreError::InvalidGeometry);
        }
        let mut bytes = [0u8; 32];
        for (i, value) in matrix.iter().enumerate() {
            bytes[i * 4..i * 4 + 4].copy_from_slice(&value.to_le_bytes());
        }
        bytes[24..28].copy_from_slice(&target.0.to_le_bytes());
        bytes[28..32].copy_from_slice(&1u32.to_le_bytes());
        if self.affine.is_none() {
            let pipeline = self.pipeline.affine();
            let buffer = pipeline.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("retained affine placement"),
                size: 32,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let binding = pipeline
                .device
                .create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("retained affine placement"),
                    layout: pipeline.affine_layout.as_ref().unwrap(),
                    entries: &[wgpu::BindGroupEntry {
                        binding: 0,
                        resource: buffer.as_entire_binding(),
                    }],
                });
            self.affine = Some(PlacementState {
                buffer,
                binding,
                bytes: [0; 32],
                enabled: false,
            });
        }
        let state = self.affine.as_mut().unwrap();
        self.affine_dirty = !state.enabled || state.bytes != bytes;
        state.enabled = true;
        if state.bytes == bytes {
            return Ok(0);
        }
        queue.write_buffer(&state.buffer, 0, &bytes);
        state.bytes = bytes;
        Ok(32)
    }

    pub fn set_projective(
        &mut self,
        queue: &wgpu::Queue,
        placement: Option<(
            [[f32; 3]; 4],
            Option<(crate::gpu::TransformId, [[f32; 3]; 4])>,
        )>,
    ) -> Result<u64, CoreError> {
        let Some((camera, selected)) = placement else {
            if let Some(state) = &mut self.projective {
                self.affine_dirty |= state.enabled;
                state.enabled = false;
            }
            return Ok(0);
        };
        let chosen = selected.map_or(camera, |(_, m)| m);
        let mut bytes = [0u8; 144];
        bytes[..4].copy_from_slice(&selected.map_or(0, |(id, _)| id.0).to_le_bytes());
        bytes[4..8].copy_from_slice(&u32::from(selected.is_some()).to_le_bytes());
        for (index, row) in [camera, chosen].iter().flatten().enumerate() {
            for (col, value) in row.iter().enumerate() {
                if !value.is_finite() {
                    return Err(CoreError::InvalidGeometry);
                }
                let start = 16 + index * 16 + col * 4;
                bytes[start..start + 4].copy_from_slice(&value.to_le_bytes());
            }
        }
        if self.projective.is_none() {
            let pipeline = self.pipeline.projective();
            let buffer = pipeline.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("retained projective placement"),
                size: 144,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let binding = pipeline
                .device
                .create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("retained projective placement"),
                    layout: pipeline.affine_layout.as_ref().unwrap(),
                    entries: &[wgpu::BindGroupEntry {
                        binding: 0,
                        resource: buffer.as_entire_binding(),
                    }],
                });
            self.projective = Some(PlacementState {
                buffer,
                binding,
                bytes: [0; 144],
                enabled: false,
            });
        }
        let state = self.projective.as_mut().unwrap();
        self.affine_dirty |= !state.enabled || state.bytes != bytes;
        state.enabled = true;
        if state.bytes == bytes {
            return Ok(0);
        }
        queue.write_buffer(&state.buffer, 0, &bytes);
        state.bytes = bytes;
        Ok(144)
    }

    pub fn damage(&self) -> Damage {
        if self.affine_dirty
            || self.affine.as_ref().is_some_and(|a| a.enabled)
            || self.projective.as_ref().is_some_and(|a| a.enabled)
        {
            return Damage::Full;
        }
        self.instances.damage()
    }

    pub fn count(&self) -> u32 {
        self.instances.count()
    }

    pub fn draw_range(&self, pass: &mut wgpu::RenderPass<'_>, range: Range<u32>) {
        let count = self.instances.count();
        let start = range.start.min(count);
        let end = range.end.min(count);
        if start >= end {
            return;
        }
        let affine = self.affine.as_ref().filter(|state| state.enabled);
        let projective = self.projective.as_ref().filter(|state| state.enabled);
        let pipeline = if projective.is_some() {
            self.pipeline.projective()
        } else if affine.is_some() {
            self.pipeline.affine()
        } else {
            &self.pipeline
        };
        pass.set_pipeline(&pipeline.pipeline);
        pass.set_bind_group(0, &self.binding, &[]);
        pass.set_bind_group(1, &self.transform_binding, &[]);
        if let Some(state) = projective {
            pass.set_bind_group(2, &state.binding, &[]);
        } else if let Some(state) = affine {
            pass.set_bind_group(2, &state.binding, &[]);
        }
        pass.set_vertex_buffer(0, self.instances.buffer().slice(..));
        pass.draw(0..6, start..end);
    }
}

/// Logical region one encoded instance can touch. Mirrors `vertex_main`.
fn damage_transformed(
    bytes: &[u8],
    margin: f32,
    t: crate::gpu::Transform2D,
    dpi: f32,
    clip: Option<Option<Rect>>,
) -> Option<Rect> {
    let f = |index| instances::read_f32(bytes, index);
    let origin = t.point([f(0), f(1)]);
    let snap = if u32::from_le_bytes(bytes[52..56].try_into().unwrap()) & 0x8000_0000 != 0 {
        let baseline = f(19) * t.scale + t.offset[1];
        (baseline * dpi).round() / dpi - baseline
    } else {
        0.
    };
    let x = [
        origin[0] + f(4) * f(2) * t.scale,
        origin[0] + f(6) * f(2) * t.scale,
    ];
    let y = [
        origin[1] + snap + f(5) * f(3) * t.scale,
        origin[1] + snap + f(7) * f(3) * t.scale,
    ];
    let left = x[0].min(x[1]) - margin;
    let top = y[0].min(y[1]) - margin;
    Rect::new(
        left,
        top,
        (x[1] - x[0]).abs() + 2. * margin,
        (y[1] - y[0]).abs() + 2. * margin,
    )
    .intersection(match clip {
        Some(r) => r?,
        None => Rect::new(f(8), f(9), f(10), f(11)),
    })
}
