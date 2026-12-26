//! Custom cell renderer on iced's wgpu device.
//!
//! Each frame the grid is drawn into an offscreen texture (background,
//! cursor quads, then glyphs), and that texture is presented by a blit
//! pass into iced's frame. The blit is where HU #2 plugs in post-processing
//! shaders.
//!
//! iced keeps one [`TermPipeline`] per renderer, shared by every terminal
//! widget, so the per-terminal GPU state (offscreen texture, glyph atlas,
//! row cache, quads) lives in an `Instance` per session.
//!
//! Glyphs: cryoglyph, iced's glyphon fork on iced's wgpu (cosmic-text shaping
//! and a wgpu glyph atlas). Each row is split into segments: runs of ASCII
//! cells share one cosmic-text buffer (`monospace_width` = cell width, one
//! span per style), and every other cell (accents, CJK, emoji) gets its own
//! buffer placed at its cell, so fallback fonts (PingFang, Apple Color Emoji)
//! with other advances cannot shift the grid. Rows are only reshaped when
//! their `GridRow::version` changes.
//!
//! Per-cell style (S4): fg color and bold/italic go in the glyph attrs;
//! backgrounds and underlines are quads. The block cursor is an opaque quad
//! in `cursor-color` with its cell's text in `cursor-text` (S12).

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

use cryoglyph::{
    Attrs, Buffer, Cache, Color, ColorMode, Family, FontSystem, Metrics, Resolution, Shaping,
    Style, SwashCache, TextArea, TextAtlas, TextBounds, TextRenderer, Viewport as GlyphViewport,
    Weight,
};
use iced::Rectangle;
use iced::wgpu;
use iced::widget::shader::{self, Viewport};

use crate::config::{DEFAULT_FONT_FAMILY, DEFAULT_FONT_SIZE};
use crate::term::{Grid, GridCell, GridRow};

pub const LINE_HEIGHT: f32 = 1.2;

/// The configured font: a family and a size in points.
#[derive(Clone, Debug)]
struct Face {
    family: Arc<str>,
    size: f32,
}

impl Face {
    /// Points to physical pixels: macOS has 1 pt = 1 logical px, so
    /// `size × scale`, rounded to the nearest whole pixel like Ghostty
    /// (13.5 pt at 2x = 27 px).
    fn metrics(&self, scale: f32) -> Metrics {
        let px = (self.size * scale).round().max(1.0);
        Metrics::new(px, (px * LINE_HEIGHT).round())
    }

    fn attrs(&self) -> Attrs<'_> {
        Attrs::new().family(Family::Name(&self.family))
    }

    fn cell_attrs(&self, cell: &GridCell) -> Attrs<'_> {
        let [r, g, b] = cell.fg;
        let mut a = self.attrs().color(Color::rgb(r, g, b));
        if cell.bold {
            a = a.weight(Weight::BOLD);
        }
        if cell.italic {
            a = a.style(Style::Italic);
        }
        a
    }
}

/// Cell size in pixels at a given scale.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CellSize {
    pub width: f32,
    pub height: f32,
    /// Baseline offset from the top of the cell.
    pub baseline: f32,
}

/// The font system, shared by the app (to size the window) and the
/// renderer (to shape and rasterize).
#[derive(Clone)]
pub struct Fonts {
    system: Arc<Mutex<FontSystem>>,
    face: Face,
}

impl std::fmt::Debug for Fonts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Fonts")
    }
}

impl Fonts {
    /// The system fonts with `family` at `size` points (S12).
    pub fn new(family: &str, size: f32) -> Fonts {
        // One for every terminal of the process: it has the list of all the installed fonts.
        static SYSTEM: LazyLock<Arc<Mutex<FontSystem>>> =
            LazyLock::new(|| Arc::new(Mutex::new(FontSystem::new())));
        let system = SYSTEM.clone();
        let family = resolve_family(&system.lock().unwrap(), family).into();
        Fonts {
            system,
            face: Face { family, size },
        }
    }

    /// The default font (S15).
    pub fn load() -> Fonts {
        Fonts::new(DEFAULT_FONT_FAMILY, DEFAULT_FONT_SIZE)
    }

    /// The font family in use.
    pub fn family(&self) -> &str {
        &self.face.family
    }

    /// Cell size at `scale`: the advance of `M` and the line height.
    pub fn cell(&self, scale: f32) -> CellSize {
        let mut fs = self.system.lock().unwrap();
        measure(&mut fs, &self.face, scale)
    }
}

/// The font family for a Ghostty `font-family`: a family name, or a full
/// face name such as "JetBrainsMono NFM Regular", matched against the
/// PostScript name ignoring spaces, dashes and case. A font that is not
/// installed falls back to the default family, as Ghostty falls back to
/// its default font.
fn resolve_family(fs: &FontSystem, name: &str) -> String {
    let db = fs.db();
    let family = db
        .faces()
        .flat_map(|face| face.families.iter())
        .find(|(family, _)| family.eq_ignore_ascii_case(name));
    if let Some((family, _)) = family {
        return family.clone();
    }
    let key = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect::<String>();
    let want = key(name);
    db.faces()
        .find(|face| key(&face.post_script_name) == want)
        .and_then(|face| face.families.first())
        .map(|(family, _)| family.clone())
        .unwrap_or_else(|| DEFAULT_FONT_FAMILY.to_string())
}

fn measure(fs: &mut FontSystem, face: &Face, scale: f32) -> CellSize {
    let m = face.metrics(scale);
    let mut buffer = Buffer::new(fs, m);
    buffer.set_text(fs, "M", &face.attrs(), Shaping::Advanced, None);
    buffer.shape_until_scroll(fs, false);
    let run = buffer.layout_runs().next();
    let width = run
        .as_ref()
        .and_then(|run| run.glyphs.first())
        .map(|g| g.w)
        .unwrap_or(m.font_size * 0.6);
    let baseline = run.map(|run| run.line_y).unwrap_or(m.font_size);
    CellSize {
        width,
        height: m.line_height,
        baseline,
    }
}

/// One frame of one terminal for iced's wgpu renderer.
#[derive(Debug)]
pub struct TermPrimitive {
    /// The session it belongs to: the key of its [`Instance`].
    pub(crate) id: u64,
    pub(crate) grid: Arc<Grid>,
    pub(crate) fonts: Fonts,
    /// `prepare` stores the display's scale factor here (`f32` bits) so
    /// the widget can size the grid in physical pixels.
    pub(crate) scale: Arc<AtomicU32>,
    /// Unfocused terminals draw a hollow cursor, like Ghostty.
    pub(crate) focused: bool,
}

/// One rectangle in offscreen pixels: x, y, w, h and a linear RGBA color.
#[repr(C)]
#[derive(Clone, Copy)]
struct Rect([f32; 4], [f32; 4]);

struct Offscreen {
    size: (u32, u32),
    view: wgpu::TextureView,
    bind_group: wgpu::BindGroup,
}

struct RowCache {
    version: u64,
    /// Column of the cursor when it was on this row: its cell is shaped
    /// in the cursor text color.
    cursor: Option<u16>,
    segments: Vec<Segment>,
}

/// Glyphs of one or more cells, drawn starting at pixel `left` of the row.
struct Segment {
    left: f32,
    buffer: Buffer,
}

/// Splits a row into segments and shapes them (see the module docs).
fn shape_row(fs: &mut FontSystem, face: &Face, row: &GridRow, cell: CellSize, scale: f32) -> Vec<Segment> {
    let new_buffer = |fs: &mut FontSystem| {
        let mut buffer = Buffer::new(fs, face.metrics(scale));
        buffer.set_monospace_width(fs, Some(cell.width));
        buffer
    };
    let mut segments = Vec::new();
    let mut x = 0;
    while x < row.cells.len() {
        let c = &row.cells[x];
        if c.text.is_empty() {
            // Spacer: the wide char before it already covers this cell.
            x += 1;
        } else if c.text.is_ascii() {
            let start = x;
            while x < row.cells.len() && row.cells[x].text.is_ascii() && !row.cells[x].text.is_empty() {
                x += 1;
            }
            // Skip runs of plain blanks: nothing to draw.
            let run = &row.cells[start..x];
            if run.iter().all(|c| c.text == " ") {
                continue;
            }
            let mut buffer = new_buffer(fs);
            let spans = run.iter().map(|c| (c.text.as_str(), face.cell_attrs(c)));
            buffer.set_rich_text(fs, spans, &face.attrs(), Shaping::Advanced, None);
            buffer.shape_until_scroll(fs, false);
            segments.push(Segment {
                left: start as f32 * cell.width,
                buffer,
            });
        } else {
            let cells = if c.wide { 2.0 } else { 1.0 };
            let mut buffer = new_buffer(fs);
            buffer.set_text(fs, &c.text, &face.cell_attrs(c), Shaping::Advanced, None);
            buffer.shape_until_scroll(fs, false);
            // Center a glyph narrower than its cells (CJK in PingFang).
            let w = buffer.layout_runs().map(|r| r.line_w).fold(0.0, f32::max);
            let pad = ((cells * cell.width - w) / 2.0).max(0.0);
            segments.push(Segment {
                left: x as f32 * cell.width + pad,
                buffer,
            });
            x += 1;
        }
    }
    segments
}

/// What every terminal shares: the shaders and pipelines.
pub struct TermPipeline {
    format: wgpu::TextureFormat,
    cache: Cache,
    rect_layout: wgpu::BindGroupLayout,
    rect_pipeline: wgpu::RenderPipeline,
    blit_pipeline: wgpu::RenderPipeline,
    blit_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    instances: HashMap<u64, Instance>,
}

/// The GPU state of one terminal.
struct Instance {
    // Glyphs.
    atlas: TextAtlas,
    glyph_viewport: GlyphViewport,
    text: TextRenderer,
    swash: SwashCache,
    rows: Vec<RowCache>,
    scale: f32,
    cell: CellSize,
    // Background / cursor quads.
    rect_globals: wgpu::Buffer,
    rect_bind_group: wgpu::BindGroup,
    rect_buffer: wgpu::Buffer,
    rect_capacity: usize,
    rect_count: u32,
    // Offscreen texture, presented by the shared blit pipeline.
    offscreen: Option<Offscreen>,
    /// Prepared since the last `trim`; unused instances are dropped there.
    used: bool,
}

const RECT_SHADER: &str = r#"
struct Globals { size: vec2<f32>, pad: vec2<f32> };
@group(0) @binding(0) var<uniform> globals: Globals;
struct Out { @builtin(position) pos: vec4<f32>, @location(0) color: vec4<f32> };
@vertex
fn vs(@builtin(vertex_index) vi: u32, @location(0) rect: vec4<f32>, @location(1) color: vec4<f32>) -> Out {
    let corner = vec2<f32>(f32(vi & 1u), f32((vi >> 1u) & 1u));
    let p = rect.xy + corner * rect.zw;
    var o: Out;
    o.pos = vec4<f32>(p.x / globals.size.x * 2.0 - 1.0, 1.0 - p.y / globals.size.y * 2.0, 0.0, 1.0);
    o.color = color;
    return o;
}
@fragment
fn fs(i: Out) -> @location(0) vec4<f32> { return i.color; }
"#;

/// Presents the offscreen texture. HU #2 replaces this fragment shader.
const BLIT_SHADER: &str = r#"
@group(0) @binding(0) var tex: texture_2d<f32>;
@group(0) @binding(1) var samp: sampler;
struct Out { @builtin(position) pos: vec4<f32>, @location(0) uv: vec2<f32> };
@vertex
fn vs(@builtin(vertex_index) vi: u32) -> Out {
    let uv = vec2<f32>(f32((vi << 1u) & 2u), f32(vi & 2u));
    var o: Out;
    o.pos = vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);
    o.uv = uv;
    return o;
}
@fragment
fn fs(i: Out) -> @location(0) vec4<f32> { return textureSample(tex, samp, i.uv); }
"#;

impl shader::Pipeline for TermPipeline {
    fn new(device: &wgpu::Device, _queue: &wgpu::Queue, format: wgpu::TextureFormat) -> Self {
        let cache = Cache::new(device);

        let target = [Some(wgpu::ColorTargetState {
            format,
            blend: Some(wgpu::BlendState::ALPHA_BLENDING),
            write_mask: wgpu::ColorWrites::ALL,
        })];

        // Quads.
        let rect_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("term rects"),
            source: wgpu::ShaderSource::Wgsl(RECT_SHADER.into()),
        });
        let rect_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("term rects"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let rect_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("term rects"),
            layout: Some(&device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("term rects"),
                bind_group_layouts: &[&rect_layout],
                push_constant_ranges: &[],
            })),
            vertex: wgpu::VertexState {
                module: &rect_module,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<Rect>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4],
                }],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &rect_module,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &target,
            }),
            multiview: None,
            cache: None,
        });

        // Blit.
        let blit_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("term blit"),
            source: wgpu::ShaderSource::Wgsl(BLIT_SHADER.into()),
        });
        let blit_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("term blit"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let blit_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("term blit"),
            layout: Some(&device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("term blit"),
                bind_group_layouts: &[&blit_layout],
                push_constant_ranges: &[],
            })),
            vertex: wgpu::VertexState {
                module: &blit_module,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &blit_module,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview: None,
            cache: None,
        });
        // The texture matches the widget's physical size, so sampling is 1:1.
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("term blit"),
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });

        TermPipeline {
            format,
            cache,
            rect_layout,
            rect_pipeline,
            blit_pipeline,
            blit_layout,
            sampler,
            instances: HashMap::new(),
        }
    }

    /// Runs after every frame: drops the GPU state of terminals that were
    /// not drawn in it (closed sessions), and trims the glyph atlases.
    fn trim(&mut self) {
        self.instances.retain(|_, instance| std::mem::take(&mut instance.used));
        for instance in self.instances.values_mut() {
            instance.atlas.trim();
        }
    }
}

impl Instance {
    fn new(p: &TermPipeline, device: &wgpu::Device, queue: &wgpu::Queue) -> Instance {
        // The offscreen texture uses iced's surface format; pick the glyph
        // blending that matches it.
        let mode = if p.format.is_srgb() {
            ColorMode::Accurate
        } else {
            ColorMode::Web
        };
        let mut atlas = TextAtlas::with_color_mode(device, queue, &p.cache, p.format, mode);
        let text = TextRenderer::new(&mut atlas, device, wgpu::MultisampleState::default(), None);
        let glyph_viewport = GlyphViewport::new(device, &p.cache);
        let rect_globals = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("term rect globals"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let rect_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("term rects"),
            layout: &p.rect_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: rect_globals.as_entire_binding(),
            }],
        });
        let rect_capacity = 64;
        Instance {
            atlas,
            glyph_viewport,
            text,
            swash: SwashCache::new(),
            rows: Vec::new(),
            scale: 0.0,
            cell: CellSize {
                width: 0.0,
                height: 0.0,
                baseline: 0.0,
            },
            rect_globals,
            rect_bind_group,
            rect_buffer: rect_buffer(device, rect_capacity),
            rect_capacity,
            rect_count: 0,
            offscreen: None,
            used: false,
        }
    }
}

fn rect_buffer(device: &wgpu::Device, capacity: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("term rects"),
        size: (capacity * std::mem::size_of::<Rect>()) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

impl TermPipeline {
    fn ensure_offscreen(&mut self, id: u64, device: &wgpu::Device, size: (u32, u32)) {
        let Some(instance) = self.instances.get_mut(&id) else {
            return;
        };
        if instance.offscreen.as_ref().is_some_and(|o| o.size == size) {
            return;
        }
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("term offscreen"),
            size: wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("term blit"),
            layout: &self.blit_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        });
        instance.offscreen = Some(Offscreen {
            size,
            view,
            bind_group,
        });
    }
}

/// A color for the quads: linear when the target format is sRGB.
fn color(format: wgpu::TextureFormat, [r, g, b]: [u8; 3]) -> [f32; 4] {
    let c = |v: u8| {
        let v = v as f32 / 255.0;
        if format.is_srgb() {
            srgb_to_linear(v)
        } else {
            v
        }
    };
    [c(r), c(g), c(b), 1.0]
}

fn srgb_to_linear(v: f32) -> f32 {
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

impl shader::Primitive for TermPrimitive {
    type Pipeline = TermPipeline;

    fn prepare(
        &self,
        p: &mut TermPipeline,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        bounds: &Rectangle,
        viewport: &Viewport,
    ) {
        let scale = viewport.scale_factor();
        self.scale.store(scale.to_bits(), Ordering::Relaxed);
        let size = (
            ((bounds.width * scale).round() as u32).max(1),
            ((bounds.height * scale).round() as u32).max(1),
        );
        if !p.instances.contains_key(&self.id) {
            let instance = Instance::new(p, device, queue);
            p.instances.insert(self.id, instance);
        }
        p.ensure_offscreen(self.id, device, size);
        let format = p.format;
        let rect_pipeline = &p.rect_pipeline;
        let p = p.instances.get_mut(&self.id).expect("terminal instance");
        p.used = true;
        let color = |rgb| color(format, rgb);

        let mut fs = self.fonts.system.lock().unwrap();
        let fs = &mut *fs;
        if p.scale != scale {
            p.scale = scale;
            p.cell = measure(fs, &self.fonts.face, scale);
            p.rows.clear();
        }
        let cell = p.cell;
        let grid = &self.grid;

        // Reshape only the rows whose version or cursor column changed.
        p.rows.truncate(grid.rows.len());
        for (y, row) in grid.rows.iter().enumerate() {
            if y == p.rows.len() {
                // No grid row has this version, so the first pass shapes it.
                p.rows.push(RowCache {
                    version: u64::MAX,
                    cursor: None,
                    segments: Vec::new(),
                });
            }
            // Only the block cursor recolors the text under it.
            let cursor = grid
                .cursor
                .filter(|&(_, cy)| self.focused && cy as usize == y)
                .map(|(x, _)| x);
            let cache = &mut p.rows[y];
            if cache.version != row.version || cache.cursor != cursor {
                let face = &self.fonts.face;
                cache.segments = match cursor.filter(|&x| (x as usize) < row.cells.len()) {
                    Some(x) => {
                        // The text under the block cursor: `cursor-text`,
                        // else the cell's background.
                        let mut row = row.clone();
                        let c = &mut row.cells[x as usize];
                        c.fg = grid.cursor_text.unwrap_or(c.bg.unwrap_or(grid.bg));
                        shape_row(fs, face, &row, cell, scale)
                    }
                    None => shape_row(fs, face, row, cell, scale),
                };
                cache.version = row.version;
                cache.cursor = cursor;
            }
        }

        let [r, g, b] = grid.fg;
        let fg = Color::rgb(r, g, b);
        let segments = p.rows.iter().enumerate().flat_map(|(y, row)| {
            row.segments.iter().map(move |seg| (y, seg))
        });
        let areas = segments.map(|(y, seg)| TextArea {
            buffer: &seg.buffer,
            left: seg.left,
            top: y as f32 * cell.height,
            scale: 1.0,
            bounds: TextBounds {
                left: 0,
                top: 0,
                right: size.0 as i32,
                bottom: size.1 as i32,
            },
            default_color: fg,
        });
        p.glyph_viewport.update(
            queue,
            Resolution {
                width: size.0,
                height: size.1,
            },
        );
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("term offscreen"),
        });
        if let Err(err) = p.text.prepare(
            device,
            queue,
            &mut encoder,
            fs,
            &mut p.atlas,
            &p.glyph_viewport,
            areas,
            &mut p.swash,
        ) {
            eprintln!("glyph prepare: {err}");
        }

        // Quads: cell backgrounds, then the cursor, then underlines.
        let mut rects = Vec::new();
        let thickness = scale.round().max(1.0);
        for (y, row) in grid.rows.iter().enumerate() {
            let top = y as f32 * cell.height;
            for (x, c) in row.cells.iter().enumerate() {
                if let Some(bg) = c.bg {
                    let left = x as f32 * cell.width;
                    rects.push(Rect([left, top, cell.width, cell.height], color(bg)));
                }
            }
        }
        if let Some((x, y)) = grid.cursor {
            let (left, top) = (x as f32 * cell.width, y as f32 * cell.height);
            let c = color(grid.cursor_color.unwrap_or(grid.fg));
            if self.focused {
                rects.push(Rect([left, top, cell.width, cell.height], c));
            } else {
                // Hollow box: its four edges.
                let (w, h, t) = (cell.width, cell.height, thickness);
                rects.push(Rect([left, top, w, t], c));
                rects.push(Rect([left, top + h - t, w, t], c));
                rects.push(Rect([left, top, t, h], c));
                rects.push(Rect([left + w - t, top, t, h], c));
            }
        }
        for (y, row) in grid.rows.iter().enumerate() {
            let top = y as f32 * cell.height + cell.baseline + thickness;
            for (x, c) in row.cells.iter().enumerate() {
                if c.underline && !c.text.is_empty() {
                    let width = if c.wide { 2.0 } else { 1.0 } * cell.width;
                    let left = x as f32 * cell.width;
                    rects.push(Rect([left, top, width, thickness], color(c.fg)));
                }
            }
        }
        if rects.len() > p.rect_capacity {
            p.rect_capacity = rects.len().next_power_of_two();
            p.rect_buffer = rect_buffer(device, p.rect_capacity);
        }
        let bytes: Vec<u8> = rects
            .iter()
            .flat_map(|Rect(a, b)| a.iter().chain(b.iter()).flat_map(|f| f.to_ne_bytes()))
            .collect();
        queue.write_buffer(&p.rect_buffer, 0, &bytes);
        let globals: Vec<u8> = [size.0 as f32, size.1 as f32, 0.0, 0.0]
            .iter()
            .flat_map(|f| f.to_ne_bytes())
            .collect();
        queue.write_buffer(&p.rect_globals, 0, &globals);
        p.rect_count = rects.len() as u32;

        // Draw the grid into the offscreen texture.
        let bg = color(grid.bg);
        let offscreen = p.offscreen.as_ref().expect("offscreen texture");
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("term offscreen"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &offscreen.view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: bg[0] as f64,
                            g: bg[1] as f64,
                            b: bg[2] as f64,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            if p.rect_count > 0 {
                pass.set_pipeline(rect_pipeline);
                pass.set_bind_group(0, &p.rect_bind_group, &[]);
                pass.set_vertex_buffer(0, p.rect_buffer.slice(..));
                pass.draw(0..4, 0..p.rect_count);
            }
            if let Err(err) = p.text.render(&p.atlas, &p.glyph_viewport, &mut pass) {
                eprintln!("glyph render: {err}");
            }
        }
        queue.submit([encoder.finish()]);
    }

    fn draw(&self, p: &TermPipeline, pass: &mut wgpu::RenderPass<'_>) -> bool {
        let Some(offscreen) = p.instances.get(&self.id).and_then(|i| i.offscreen.as_ref()) else {
            return true;
        };
        pass.set_pipeline(&p.blit_pipeline);
        pass.set_bind_group(0, &offscreen.bind_group, &[]);
        pass.draw(0..3, 0..1);
        true
    }
}
