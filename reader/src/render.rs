//! Draws thumbnails with the graphics card, or on the processor if there is none.

use std::sync::OnceLock;

use bytemuck::{Pod, Zeroable};
use wgpu::util::DeviceExt;

use crate::scene::{bounds, cross, dot, joined, minus, Color, Point, Rgb, Shape};

const DEFAULT_COLOR: Rgb = [153, 168, 186];
const LINE_COLOR: Rgb = [41, 48, 61];
/// The front right, slightly above (Z is up)
const FROM: Point = [0.9, -1.25, 0.85];
/// Degrees
const VIEW_ANGLE: f64 = 24.0;
/// The cosine of 35 degrees: triangles that meet at a smaller angle look like one round surface
const SMOOTH: f64 = 0.819_152_044_288_991_8;
/// Pixels
const LINE_WIDTH: f32 = 1.2;
/// Lines that stand alone
const WIRE_WIDTH: f32 = 3.4;
/// Opacity of the lines that something covers
const PALE: u8 = 87;
const POINT_SIZE: f32 = 2.0;
/// Triangles. Above this, outlines take long and only add noise
const EDGE_LIMIT: usize = 1_500_000;
/// The picture is drawn this many times larger, on top of 4 samples per pixel
const FINER: u32 = 2;
/// Triangles sent to the graphics card at a time
const CHUNK: usize = 500_000;
/// Points looked at first, to find out how far away the camera must be
const SAMPLE: usize = 20_000;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Corner {
    at: [f32; 3],
    normal: [i16; 4],
    color: [u8; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Segment {
    a: [f32; 3],
    b: [f32; 3],
    color: [u8; 4],
    /// Where the surface at a point faces, or 0
    normal: [i8; 4],
}

/// The graphics card and what is drawn with it
struct Card {
    device: wgpu::Device,
    queue: wgpu::Queue,
    surfaces: wgpu::RenderPipeline,
    lines: wgpu::RenderPipeline,
    /// Lines in front of all surfaces, and lines behind one. They leave the depth as it is, so that both can be drawn
    front: wgpu::RenderPipeline,
    behind: wgpu::RenderPipeline,
}

/// Made once in each process
fn card() -> Result<&'static Card, String> {
    static CARD: OnceLock<Result<Card, String>> = OnceLock::new();
    CARD.get_or_init(|| pollster::block_on(open())).as_ref().map_err(Clone::clone)
}

async fn open() -> Result<Card, String> {
    let failed = |e: &dyn std::fmt::Display| format!("The graphics card cannot be used: {e}");
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        ..Default::default()
    }).await.map_err(|e| failed(&e))?;
    let (device, queue) = adapter.request_device(&wgpu::DeviceDescriptor::default()).await.map_err(|e| failed(&e))?;
    let module = device.create_shader_module(wgpu::include_wgsl!("render.wgsl"));
    // `push`: how far back, so that lines on a surface win. `wire`: for a wireframe, which side of the surfaces is drawn
    let pipeline = |vertex, fragment, stride, step_mode, attributes: &[wgpu::VertexAttribute], push: i32,
                    wire: Option<wgpu::CompareFunction>| {
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: None,
            layout: None,
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some(vertex),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout { array_stride: stride as u64, step_mode, attributes })],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: Some(wire.is_none()),
                depth_compare: Some(wire.unwrap_or(wgpu::CompareFunction::Less)),
                stencil: Default::default(),
                bias: wgpu::DepthBiasState { constant: push, slope_scale: push as f32, clamp: 0.0 },
            }),
            multisample: wgpu::MultisampleState { count: 4, ..Default::default() },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some(fragment),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    // Where lines overlap, the strongest counts. Together, pale ones would look like others
                    blend: wire.map(|_| {
                        let strongest = wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::One,
                            dst_factor: wgpu::BlendFactor::One,
                            operation: wgpu::BlendOperation::Max,
                        };
                        wgpu::BlendState { color: strongest, alpha: strongest }
                    }),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        })
    };
    let surfaces = pipeline("surface", "lit", size_of::<Corner>(), wgpu::VertexStepMode::Vertex,
        &wgpu::vertex_attr_array![0 => Float32x3, 1 => Snorm16x4, 2 => Unorm8x4], 1, None);
    let segments = |wire| pipeline("segment", "plain", size_of::<Segment>(), wgpu::VertexStepMode::Instance,
        &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Unorm8x4, 3 => Snorm8x4], 0, wire);
    let (lines, front, behind) =
        (segments(None), segments(Some(wgpu::CompareFunction::Less)), segments(Some(wgpu::CompareFunction::Greater)));
    Ok(Card { device, queue, surfaces, lines, front, behind })
}

/// Draw the parts from the front right, slightly above. Returns `side` x `side` pixels: red, green, blue, opacity.
///
/// `edges` are the real edges of an exact model. Without them, sharp corners are outlined, but not in a scan, whose rough
/// surface is full of them
pub fn render(parts: &[Shape], side: u32, edges: Option<&[[f64; 6]]>, scan: bool) -> Result<Vec<u8>, String> {
    draw(parts, side, edges, scan, false).map(|all| all.lines)
}

/// The same part in each style. Without any lines, only the first picture is there
#[derive(Default)]
pub struct Styles {
    /// The surfaces and their outlines
    pub lines: Vec<u8>,
    /// Only the surfaces
    pub plain: Vec<u8>,
    /// Only lines: the outlines, and where a round face turns away from the viewer
    pub wire: Vec<u8>,
    /// The same, and paler those that something covers
    pub hidden: Vec<u8>,
}

pub fn styles(parts: &[Shape], side: u32, edges: Option<&[[f64; 6]]>, scan: bool) -> Result<Styles, String> {
    draw(parts, side, edges, scan, true)
}

fn draw(parts: &[Shape], side: u32, edges: Option<&[[f64; 6]]>, scan: bool, all: bool) -> Result<Styles, String> {
    let (low, high) = bounds(parts);
    let center: Point = std::array::from_fn(|i| (low[i] + high[i]) / 2.0);
    let across = minus(&high, &low);
    let size = Some(dot(&across, &across).sqrt()).filter(|s| *s > 0.0).unwrap_or(1.0);
    let outlines = edges.is_none() && !scan
        && parts.iter().map(|p| p.triangles.len()).sum::<usize>() <= EDGE_LIMIT;

    let view = fit(parts, &center, size);
    let [back, eye] = [24, 28].map(|i| [view[i], view[i + 1], view[i + 2]]);
    // Half a line, at a distance of 1
    let aside = 0.6 * WIRE_WIDTH / side as f32 * (VIEW_ANGLE / 2.0).to_radians().tan() as f32;
    let mut canvas = Canvas::new(side, view)?;
    // Unit size, for precision; and no -0, so that equal points have equal bits
    let small = |p: &Point| -> [f32; 3] { std::array::from_fn(|i| ((p[i] - center[i]) / size) as f32 + 0.0) };
    let mut lines: Vec<Segment> = Vec::new(); // drawn last, when the picture without them is done
    let mut rims: Vec<Segment> = Vec::new();
    let line = |a, b| Segment { a, b, color: rgba(LINE_COLOR), normal: [0; 4] };
    for part in parts {
        let at: Vec<[f32; 3]> = part.points.iter().map(small).collect();
        let (color, default) = (&part.color, rgba(DEFAULT_COLOR));
        let color = usable(color);
        if part.triangles.is_empty() {
            let points: Vec<Segment> = at.iter().enumerate().map(|(i, &p)| Segment { a: p, b: p, color: match color {
                Color::One(c) => rgba(*c),
                Color::Points(all) => rgba(all[i]),
                _ => default,
            }, normal: match part.normals.get(i) {
                Some(n) if scan => {
                    let length = n.iter().map(|v| v * v).sum::<f32>().sqrt().max(1e-20);
                    let [x, y, z] = n.map(|v| (v / length * 127.0).round() as i8); // 0 for what is not a number
                    [x, y, z, 0]
                }
                _ => [0; 4],
            } }).collect();
            canvas.segments(&points, POINT_SIZE);
            continue;
        }
        let surface = Surface::new(&at, &part.triangles, outlines);
        for (n, some) in part.triangles.chunks(CHUNK).enumerate() {
            let corners: Vec<Corner> = some.iter().enumerate().flat_map(|(i, triangle)| {
                let i = n * CHUNK + i;
                let (at, normals) = (&at, &surface.normals);
                let ids = surface.ids[i];
                (0..3).map(move |k| Corner {
                    at: at[triangle[k] as usize],
                    normal: normals[ids[k] as usize],
                    color: match color {
                        Color::None => default,
                        Color::One(c) => rgba(*c),
                        Color::Points(all) => rgba(all[triangle[k] as usize]),
                        Color::Triangles(all) => rgba(all[i]),
                    },
                })
            }).collect();
            canvas.draw(&canvas.card.surfaces, bytemuck::cast_slice(&corners), LINE_WIDTH, 0..corners.len() as u32, 0..1);
        }
        lines.extend(surface.sharp.iter().map(|&[a, b]| line(at[a as usize], at[b as usize])));
        if all && (outlines || edges.is_some()) {
            rims.extend(surface.rims(&at, &part.triangles, eye, back, aside).map(|[a, b]| line(a, b)));
        }
    }
    lines.extend(edges.unwrap_or(&[]).iter().map(|e| {
        let [a, b] = [[e[0], e[1], e[2]], [e[3], e[4], e[5]]].map(|p| small(&p));
        line(a, b)
    }));
    let mut styles = Styles::default();
    let is_drawn = all && !(lines.is_empty() && rims.is_empty());
    if is_drawn {
        styles.plain = canvas.picture()?;
        canvas.wipe();
        rims.extend(&lines);
        let card = canvas.card;
        canvas.strips(&card.front, &rims, WIRE_WIDTH);
        styles.wire = canvas.picture()?;
        for rim in &mut rims {
            rim.color[3] = PALE;
        }
        canvas.strips(&card.behind, &rims, WIRE_WIDTH);
        styles.hidden = canvas.picture()?;
        canvas.back();
    }
    canvas.segments(&lines, LINE_WIDTH);
    // A ball has no edges, only a rim. Then nothing was drawn since the pictures of the wireframes
    styles.lines = if is_drawn && lines.is_empty() { styles.plain.clone() } else { canvas.picture()? };
    Ok(styles)
}

fn rgba([r, g, b]: Rgb) -> [u8; 4] {
    [r, g, b, 255]
}

/// Ignore a single grey, black or white: exporters write those as a default, and they hide detail
fn usable(color: &Color) -> &Color {
    let colored = |c: &Rgb| c.iter().max().unwrap_or(&0) - c.iter().min().unwrap_or(&0) >= 12;
    match color {
        Color::One(c) if !colored(c) => &Color::None,
        Color::Points(all) | Color::Triangles(all) => {
            let differ = (0..3).any(|i| {
                let range = all.iter().fold((255, 0), |(low, high), c| (c[i].min(low), c[i].max(high)));
                range.1 > range.0 && range.1 - range.0 > 8
            });
            if differ || all.first().is_some_and(colored) { color } else { &Color::None }
        }
        _ => color,
    }
}

struct Canvas {
    card: &'static Card,
    side: u32,
    view: [f32; 32],
    fresh: bool,
    pixels: wgpu::TextureView,
    /// Another one, for the wireframes. The two change places
    spare: wgpu::TextureView,
    is_wiped: bool,
    sharp: wgpu::Texture,
    depth: wgpu::TextureView,
}

impl Canvas {
    fn new(side: u32, view: [f32; 32]) -> Result<Self, String> {
        let card = card()?;
        let n = side * FINER;
        let make = |format, sample_count, more| card.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: n, height: n, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | more,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let none = wgpu::TextureUsages::empty();
        Ok(Self {
            card,
            side,
            view,
            fresh: true,
            pixels: make(wgpu::TextureFormat::Rgba8Unorm, 4, none).create_view(&Default::default()),
            spare: make(wgpu::TextureFormat::Rgba8Unorm, 4, none).create_view(&Default::default()),
            is_wiped: false,
            sharp: make(wgpu::TextureFormat::Rgba8Unorm, 1, wgpu::TextureUsages::COPY_SRC),
            depth: make(wgpu::TextureFormat::Depth32Float, 4, none).create_view(&Default::default()),
        })
    }

    fn segments(&mut self, lines: &[Segment], width: f32) {
        self.strips(&self.card.lines, lines, width);
    }

    fn strips(&mut self, pipeline: &wgpu::RenderPipeline, lines: &[Segment], width: f32) {
        for some in lines.chunks(CHUNK) {
            self.draw(pipeline, bytemuck::cast_slice(some), width, 0..6, 0..some.len() as u32);
        }
    }

    /// An empty picture, in which what was drawn still covers what is behind it
    fn wipe(&mut self) {
        std::mem::swap(&mut self.pixels, &mut self.spare);
        self.is_wiped = true;
    }

    /// Back to the picture before that
    fn back(&mut self) {
        std::mem::swap(&mut self.pixels, &mut self.spare);
        self.is_wiped = false;
    }

    fn draw(&mut self, pipeline: &wgpu::RenderPipeline, data: &[u8], width: f32, vertices: std::ops::Range<u32>,
            instances: std::ops::Range<u32>) {
        let device = &self.card.device;
        let buffer = |contents, usage| device.create_buffer_init(
            &wgpu::util::BufferInitDescriptor { label: None, contents, usage });
        let mut uniform = [0f32; 36];
        uniform[..32].copy_from_slice(&self.view);
        // The face on one side of a line may rise towards the viewer: the wider the line, the nearer it has to be
        let nearer = if width > POINT_SIZE { 1e-3 } else { 1e-4 };
        uniform[32..34].copy_from_slice(&[width / self.side as f32, nearer]);
        let (data, uniform) = (buffer(data, wgpu::BufferUsages::VERTEX),
            buffer(bytemuck::cast_slice(&uniform), wgpu::BufferUsages::UNIFORM));
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: uniform.as_entire_binding() }],
        });
        let fresh = std::mem::take(&mut self.fresh);
        let empty = fresh || std::mem::take(&mut self.is_wiped);
        let mut commands = device.create_command_encoder(&Default::default());
        {
            let mut pass = commands.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.pixels,
                    depth_slice: None,
                    resolve_target: Some(&self.sharp.create_view(&Default::default())),
                    ops: wgpu::Operations {
                        load: if empty { wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT) } else { wgpu::LoadOp::Load },
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.depth,
                    depth_ops: Some(wgpu::Operations {
                        load: if fresh { wgpu::LoadOp::Clear(1.0) } else { wgpu::LoadOp::Load },
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.set_vertex_buffer(0, data.slice(..));
            pass.draw(vertices, instances);
        }
        self.card.queue.submit([commands.finish()]);
    }

    fn picture(&self) -> Result<Vec<u8>, String> {
        let failed = |e: &dyn std::fmt::Display| format!("The graphics card could not draw this: {e}");
        let n = self.side * FINER;
        let row = (4 * n).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let device = &self.card.device;
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(row) * u64::from(n),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut commands = device.create_command_encoder(&Default::default());
        commands.copy_texture_to_buffer(self.sharp.as_image_copy(), wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: None },
        }, self.sharp.size());
        self.card.queue.submit([commands.finish()]);
        let (tell, told) = std::sync::mpsc::channel();
        buffer.map_async(wgpu::MapMode::Read, .., move |result| {
            let _ = tell.send(result);
        });
        device.poll(wgpu::PollType::wait_indefinitely()).map_err(|e| failed(&e))?;
        told.recv().map_err(|e| failed(&e))?.map_err(|e| failed(&e))?;
        let raw = buffer.get_mapped_range(..).map_err(|e| failed(&e))?;
        let mut out = Vec::with_capacity(4 * (self.side * self.side) as usize);
        for y in 0..self.side {
            for x in 0..self.side {
                let mut total = [0u32; 4];
                for (dy, dx) in (0..FINER).flat_map(|dy| (0..FINER).map(move |dx| (dy, dx))) {
                    let start = ((FINER * y + dy) * row + 4 * (FINER * x + dx)) as usize;
                    for (sum, v) in total.iter_mut().zip(&raw[start..start + 4]) {
                        *sum += u32::from(*v);
                    }
                }
                // At the rim, the colour is mixed with the black background. Undo that, or the rim would be dark
                let [color @ .., solid] = total.map(|v| v as f32);
                out.extend(color.map(|v| (v * 255.0 / solid.max(1.0)).min(255.0).round_ties_even() as u8));
                out.push((solid / (FINER * FINER) as f32).round_ties_even() as u8);
            }
        }
        Ok(out)
    }
}

/// The sharp and open edges of a shape
pub fn outlines(shape: &Shape) -> Vec<[f64; 6]> {
    let at: Vec<_> = shape.points.iter().map(|p| p.map(|v| v as f32)).collect();
    Surface::new(&at, &shape.triangles, true).sharp.iter().map(|&[a, b]| {
        let ([x, y, z], [u, v, w]) = (shape.points[a as usize], shape.points[b as usize]);
        [x, y, z, u, v, w]
    }).collect()
}

/// Which normal each corner of each triangle has, and which edges are sharp or open
struct Surface {
    ids: Vec<[u32; 3]>,
    normals: Vec<[i16; 4]>,
    sharp: Vec<[u32; 2]>,
}

impl Surface {
    /// Triangles that share an edge and meet at a small angle get common normals there
    fn new(at: &[[f32; 3]], triangles: &[[u32; 3]], outlines: bool) -> Self {
        // Join points at the same place, because STL files store each corner once for each triangle
        let same = joined(&at.iter().map(|p| p.map(f64::from)).collect::<Vec<_>>());
        let start = |corner: u32| same[triangles[corner as usize / 3][corner as usize % 3] as usize];
        let next = |corner: u32| if corner % 3 == 2 { corner - 2 } else { corner + 1 };
        let flat: Vec<Point> = triangles.iter().map(|t| {
            let [a, b, c] = t.map(|i| at[i as usize].map(f64::from));
            let normal = cross(&minus(&b, &a), &minus(&c, &a));
            let length = dot(&normal, &normal).sqrt().max(1e-30);
            normal.map(|v| v / length)
        }).collect();

        // The three edges of every triangle, sorted so that equal ones follow each other
        let count = 3 * triangles.len() as u32;
        let mut edges: Vec<(u64, u32)> = (0..count).map(|corner| {
            let (a, b) = (start(corner), start(next(corner)));
            (u64::from(a.min(b)) << 32 | u64::from(a.max(b)), corner)
        }).collect();
        edges.sort_unstable();

        // Corners that share a normal get the same number
        let mut group: Vec<u32> = (0..count).collect();
        let mut sharp = Vec::new();
        for same in edges.chunk_by(|a, b| a.0 == b.0) {
            let one = same[0].1;
            if let [_, (_, two)] = *same {
                if dot(&flat[one as usize / 3], &flat[two as usize / 3]) > SMOOTH {
                    // Neighbours normally run through their common edge in opposite directions
                    let turned = start(one) == start(next(two));
                    let (first, second) = if turned { (next(two), two) } else { (two, next(two)) };
                    join(&mut group, one, first);
                    join(&mut group, next(one), second);
                    continue;
                }
            }
            if outlines && same.len() <= 2 && start(one) != start(next(one)) {
                sharp.push([start(one), start(next(one))]);
            }
        }
        let mut total = vec![[0f64; 3]; count as usize];
        for corner in 0..count {
            let first = root(&mut group, corner);
            for (sum, v) in total[first as usize].iter_mut().zip(flat[corner as usize / 3]) {
                *sum += v;
            }
        }
        let normals = total.iter().map(|n| {
            let length = dot(n, n).sqrt().max(1e-30);
            let [x, y, z] = n.map(|v| (v / length * 32767.0) as i16);
            [x, y, z, 0]
        }).collect();
        let ids = (0..triangles.len() as u32).map(|t| [3 * t, 3 * t + 1, 3 * t + 2].map(|c| root(&mut group, c))).collect();
        Self { ids, normals, sharp }
    }
}

impl Surface {
    /// Where a round face turns away from the viewer, as lines across its triangles. The face next to such a line rises
    /// steeply and would hide half of it, so the line lies outside, by `aside` at a distance of 1
    fn rims<'a>(&'a self, at: &'a [[f32; 3]], triangles: &'a [[u32; 3]], eye: [f32; 3], back: [f32; 3], aside: f32)
            -> impl Iterator<Item = [[f32; 3]; 2]> + 'a {
        let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        let less = |a: [f32; 3], b: [f32; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
        triangles.iter().zip(&self.ids).filter_map(move |(triangle, ids)| {
            if ids[0] == ids[1] && ids[0] == ids[2] {
                return None;
            }
            let points = triangle.map(|i| at[i as usize]);
            let normals = ids.map(|i| {
                let [x, y, z, _] = self.normals[i as usize];
                [x, y, z].map(|v| f32::from(v) / 32767.0)
            });
            let facing: [f32; 3] = std::array::from_fn(|k| dot(normals[k], less(eye, points[k])));
            // The second half moves the point from the flat triangle out to the round face
            let turn = |a: usize, b: usize| {
                let t = facing[a] / (facing[a] - facing[b]);
                let q: [f32; 3] = std::array::from_fn(|i| points[a][i] + (points[b][i] - points[a][i]) * t);
                let [out, far] = [a, b].map(|k| dot(less(q, points[k]), normals[k]));
                std::array::from_fn(|i| q[i] - 0.5 * (out * normals[a][i] * (1.0 - t) + far * normals[b][i] * t))
            };
            let mut ends = [(0, 1), (1, 2), (2, 0)].into_iter()
                .filter(|&(a, b)| (facing[a] >= 0.0) != (facing[b] >= 0.0)).map(|(a, b)| turn(a, b));
            let out: [f32; 3] = std::array::from_fn(|i| normals[0][i] + normals[1][i] + normals[2][i]);
            let length = dot(out, out).sqrt().max(1e-9);
            let shift = |p: [f32; 3]| {
                let by = aside * dot(less(eye, p), back) / length;
                std::array::from_fn(|i| p[i] + by * out[i])
            };
            Some([shift(ends.next()?), shift(ends.next()?)])
        })
    }
}

fn root(group: &mut [u32], mut i: u32) -> u32 {
    while group[i as usize] != i {
        let above = group[group[i as usize] as usize];
        group[i as usize] = above;
        i = above;
    }
    i
}

fn join(group: &mut [u32], a: u32, b: u32) {
    let (a, b) = (root(group, a), root(group, b));
    group[a.max(b) as usize] = a.min(b);
}

/// How far aside the camera stands, and how far away
struct Place {
    x: f64,
    y: f64,
    away: f64,
}

impl Place {
    /// Where a point appears
    fn seen(&self, p: &Point) -> [f64; 2] {
        let depth = self.away - p[2];
        [(p[0] - self.x) / depth, (p[1] - self.y) / depth]
    }
}

/// The least and the greatest value, across and up
fn range(points: impl Iterator<Item = [f64; 2]>) -> [[f64; 2]; 2] {
    points.fold([[f64::INFINITY, f64::NEG_INFINITY]; 2],
        |r, p| std::array::from_fn(|i| [r[i][0].min(p[i]), r[i][1].max(p[i])]))
}

/// The camera, placed so that the shape fills the picture, as the numbers of `View` in the shader
fn fit(parts: &[Shape], center: &Point, size: f64) -> [f32; 32] {
    const FILL: f64 = 0.9;
    let unit = |v: Point| {
        let length = dot(&v, &v).sqrt();
        v.map(|x| x / length)
    };
    let back = unit(FROM);
    let right = unit(cross(&[0., 0., 1.], &back));
    let up = cross(&back, &right);
    let slope = (VIEW_ANGLE / 2.0).to_radians().tan();
    let turned = |p: &Point| {
        let p = minus(p, center).map(|v| v / size);
        [dot(&p, &right), dot(&p, &up), dot(&p, &back)]
    };
    let mut points: Vec<Point> =
        parts.iter().flat_map(|p| p.points.iter().step_by((p.points.len() / SAMPLE).max(1))).map(turned).collect();
    let mut place = Place { x: 0.0, y: 0.0, away: 1.0 };
    for _ in 0..5 {
        (place.x, place.y) = (0.0, 0.0);
        for _ in 0..6 { // distance and centring depend on each other
            let reach = slope * FILL;
            place.away = points.iter().fold(f64::NEG_INFINITY, |most, p| most
                .max((p[0] - place.x).abs() / reach + p[2])
                .max((p[1] - place.y).abs() / reach + p[2])
                .max(p[2] + 1e-3));
            let [wide, high] = range(points.iter().map(|p| place.seen(p)));
            place.x += (wide[0] + wide[1]) * place.away / 2.0;
            place.y += (high[0] + high[1]) * place.away / 2.0;
        }
        // The calculation uses only some of the points. Add outer ones that it missed, and do it again
        let known = range(points.iter().map(|p| place.seen(p)));
        let least = slope * FILL * 1e-3;
        let before = points.len();
        for part in parts {
            let mut outer: [Option<(f64, Point)>; 4] = [None; 4];
            for p in part.points.iter().map(turned) {
                let [x, y] = place.seen(&p);
                let beyond = [x - known[0][1], known[0][0] - x, y - known[1][1], known[1][0] - y];
                for (most, beyond) in outer.iter_mut().zip(beyond) {
                    if beyond > most.map_or(least, |m| m.0) {
                        *most = Some((beyond, p));
                    }
                }
            }
            points.extend(outer.into_iter().flatten().map(|(_, p)| p));
        }
        if points.len() == before {
            break;
        }
    }
    let (near, far) = ((place.away - 0.51).max(place.away * 1e-3), place.away + 0.51); // the diagonal is 1
    let eye: Point = std::array::from_fn(|i| right[i] * place.x + up[i] * place.y + back[i] * place.away);
    let mut out = [0f32; 32];
    for i in 0..4 { // a column of the matrix: first the turn, then the lens
        let axis = |v: &Point| if i < 3 { v[i] } else { -dot(v, &eye) };
        let z = axis(&back);
        let flat = if i == 3 { near * far / (near - far) } else { 0.0 };
        let column = [axis(&right) / slope, axis(&up) / slope, far / (near - far) * z + flat, -z];
        out[4 * i..4 * i + 4].copy_from_slice(&column.map(|v| v as f32));
    }
    for (i, v) in [right, up, back, eye].iter().enumerate() {
        out[16 + 4 * i..19 + 4 * i].copy_from_slice(&v.map(|v| v as f32));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::Shape;

    #[test]
    fn edges_are_drawn_only_where_they_can_be_seen() {
        let point = |i: usize| [[-1.5, 1.5][i & 1], [-1.0, 1.0][i >> 1 & 1], [-0.5, 0.5][i >> 2]];
        let sides = [[0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5], [0, 2, 3, 1], [4, 5, 7, 6]];
        let triangles = sides.iter().flat_map(|&[a, b, c, d]| [[a, b, c], [a, c, d]]).collect();
        let solid = [Shape { points: (0..8).map(point).collect(), triangles, ..Shape::default() }];
        let dark = |edges: Option<&[[f64; 6]]>| {
            let image = render(&solid, 300, edges, false).unwrap();
            image.as_chunks::<4>().0.iter().filter(|p| p[..3].iter().all(|v| *v < 100) && p[3] > 200).count()
        };
        let none = dark(Some(&[]));
        assert!(none < 5 && dark(None) > 500);
        for unseen in [[-1.4, 0.9, 0., 1.4, 0.9, 0.], [-1.4, 0., 0.485, 1.4, 0., 0.485]] { // inside, and under the top
            assert_eq!(dark(Some(&[unseen])), none);
        }
        assert!(dark(Some(&[[-1.4, -1., 0., 1.4, -1., 0.]])) > 100); // on the front
    }

    #[test]
    fn each_style_shows_what_it_should() {
        let solid = [Shape { points: vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
            triangles: vec![[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]], ..Shape::default() }];
        let all = styles(&solid, 200, None, false).unwrap();
        assert_eq!(all.lines, render(&solid, 200, None, false).unwrap());
        assert!(all.plain == render(&solid, 200, Some(&[]), false).unwrap() && all.plain != all.lines);
        let opacity = |picture: &[u8]| picture.as_chunks::<4>().0.iter().map(|p| u32::from(p[3])).collect::<Vec<_>>();
        let (solid, wire, hidden) = (opacity(&all.plain), opacity(&all.wire), opacity(&all.hidden));
        let drawn = |p: &[u32]| p.iter().filter(|v| **v > 40).count();
        assert!(drawn(&wire) > 300 && 3 * drawn(&wire) < drawn(&solid));
        assert!(drawn(&hidden) > drawn(&wire) + 100); // the edges at the back
        assert!(wire.iter().zip(&hidden).all(|(w, h)| h >= w && (h == w || *h <= w + u32::from(PALE) + 1)));
        assert!(all.wire.as_chunks::<4>().0.iter().all(|p| p[3] < 200 || p[..3].iter().zip(LINE_COLOR).all(|(a, b)| a.abs_diff(b) < 3)));
    }

    #[test]
    fn round_faces_have_a_rim_in_a_wireframe() {
        let n = 48;
        let points = (0..2 * n).map(|i| {
            let a = f64::from(i / 2) / f64::from(n) * std::f64::consts::TAU;
            [a.cos(), a.sin(), f64::from(i % 2) * 3.0]
        }).collect();
        let triangles = (0..n).flat_map(|i| {
            let [a, b, c, d] = [2 * i, 2 * i + 1, (2 * i + 2) % (2 * n), (2 * i + 3) % (2 * n)];
            [[a, c, b], [b, c, d]]
        }).collect();
        let tube = [Shape { points, triangles, ..Shape::default() }];
        let all = styles(&tube, 200, Some(&[]), false).unwrap(); // no edges at all
        let row = &all.wire.as_chunks::<4>().0[100 * 200..101 * 200];
        let runs = row.iter().map(|p| p[3] > 100).collect::<Vec<_>>().chunk_by(|a, b| a == b).filter(|r| r[0]).count();
        assert_eq!(runs, 2); // left and right
    }

    #[test]
    fn a_scan_has_only_one_picture() {
        let one = [Shape { points: vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]], triangles: vec![[0, 1, 2]], ..Shape::default() }];
        let all = styles(&one, 64, None, true).unwrap();
        assert!(!all.lines.is_empty() && all.plain.is_empty() && all.wire.is_empty() && all.hidden.is_empty());
    }

    #[test]
    fn points_of_a_scan_are_lit_like_a_surface() {
        let points: Vec<Point> = (0..3600).map(|i| [f64::from(i % 60), f64::from(i / 60), 0.0]).collect();
        let light = |normal| {
            let cloud = [Shape { normals: vec![normal; points.len()], points: points.clone(), ..Shape::default() }];
            let image = render(&cloud, 96, None, true).unwrap();
            let seen: Vec<f64> = image.as_chunks::<4>().0.iter().filter(|p| p[3] == 255).map(|p| f64::from(p[1])).collect();
            seen.iter().sum::<f64>() / seen.len() as f64
        };
        let (up, side, down) = (light([0., 0., 1.]), light([0., 1., 0.]), light([0., 0., -1.]));
        assert!((up - side).abs() > 10.0 && (up - down).abs() < 1.0, "{up} {side} {down}");
    }
}
