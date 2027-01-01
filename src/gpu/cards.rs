//! Draws the cards of a program: flat pictures cut out by their alpha. They
//! go on a layer of their own first, and the tracer stops its rays there.
use super::*;
use crate::{slime::Card, texture::Image};

pub const CARDS: &str = include_str!("cards.wgsl");

/// Colour, and the distance from the eye.
const LAYER: wgpu::TextureFormat = wgpu::TextureFormat::Rgba32Float;

/// The side of every image on the GPU, in pixels, and of its smallest copy.
/// Below that so few pixels are left that no alpha cuts them well.
const SIDE: u32 = 512;
const SMALLEST: u32 = 8;

/// The bytes that a card takes on the GPU.
pub const CARD_SIZE: usize = std::mem::size_of::<[[f32; 4]; 3]>();

/// What a card shows: its colours as they are lit, or its shape.
#[derive(Clone, Copy, PartialEq)]
pub enum Shows {
    Colour,
    Shape,
}

/// The cards of a program on the GPU.
pub struct Cards {
    pipeline: wgpu::RenderPipeline,
    bindings: wgpu::BindGroup,
    count: u32,
    images: wgpu::TextureView,
    /// What `images` was made from, a layer for each.
    layers: Vec<Arc<Image>>,
    drawn: Option<Layer>,
}

/// A picture of the cards, for the tracer.
struct Layer {
    size: [u32; 2],
    colour: wgpu::TextureView,
    depth: wgpu::TextureView,
    bindings: wgpu::BindGroup,
}

impl Cards {
    /// None for a program without cards. What is the same as in `last`, the
    /// cards of the program before, stays on the GPU.
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        program: &Program,
        frame: &wgpu::Buffer,
        sky: &sky::Sky,
        shows: Shows,
        last: Option<&Self>,
    ) -> Option<Self> {
        if program.cards.is_empty() {
            return None;
        }
        let pipeline = match last {
            Some(last) => last.pipeline.clone(),
            None => pipeline(device, shows),
        };
        let row = |v: [f32; 3], w: f32| [v[0], v[1], v[2], w];
        let cards = program.cards.iter();
        let data: Vec<[[f32; 4]; 3]> = cards
            .map(|c| {
                [
                    row(c.at, c.image as f32),
                    row(c.across, 0.0),
                    row(c.up, 0.0),
                ]
            })
            .collect();
        let data = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Cards"),
            contents: bytemuck::cast_slice(&data),
            usage: wgpu::BufferUsages::STORAGE,
        });
        let layers = program.card_images.clone();
        let images = match last.filter(|last| same(&last.layers, &layers)) {
            Some(last) => last.images.clone(),
            None => upload(device, queue, &layers),
        };
        let smoothly = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("Card images"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::FilterMode::Linear,
            anisotropy_clamp: 4,
            ..Default::default()
        });
        let mut entries = vec![
            wgpu::BindGroupEntry {
                binding: 1,
                resource: frame.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 10,
                resource: data.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 11,
                resource: wgpu::BindingResource::TextureView(&images),
            },
            wgpu::BindGroupEntry {
                binding: 12,
                resource: wgpu::BindingResource::Sampler(&smoothly),
            },
        ];
        // The shape is not lit.
        if shows == Shows::Colour {
            entries.extend(sky.soft_entries());
        }
        let bindings = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Cards"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &entries,
        });
        Some(Self {
            pipeline,
            bindings,
            count: program.cards.len() as u32,
            images,
            layers,
            drawn: None,
        })
    }

    /// Draws the cards as the frame data on the GPU says, for a picture of
    /// this size that `tracer` will make.
    pub fn draw(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        tracer: &wgpu::RenderPipeline,
        size: [u32; 2],
    ) {
        let kept = self.drawn.take().filter(|layer| layer.size == size);
        let layer = kept.unwrap_or_else(|| Layer::new(device, tracer, size));
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Cards"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &layer.colour,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &layer.depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.bindings, &[]);
            pass.draw(0..6, 0..self.count);
        }
        queue.submit([encoder.finish()]);
        self.drawn = Some(layer);
    }

    /// What `draw` drew last, as group 1 of the tracer.
    pub fn layer(&self) -> Option<&wgpu::BindGroup> {
        self.drawn.as_ref().map(|layer| &layer.bindings)
    }
}

impl Layer {
    fn new(device: &wgpu::Device, tracer: &wgpu::RenderPipeline, size: [u32; 2]) -> Self {
        let target = |label, format, usage| {
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: size[0],
                    height: size[1],
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | usage,
                view_formats: &[],
            });
            texture.create_view(&Default::default())
        };
        let read = wgpu::TextureUsages::TEXTURE_BINDING;
        let colour = target("Card layer", LAYER, read);
        let depth = target("Card depth", DEPTH, wgpu::TextureUsages::empty());
        let bindings = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Card layer"),
            layout: &tracer.get_bind_group_layout(1),
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&colour),
            }],
        });
        Self {
            size,
            colour,
            depth,
            bindings,
        }
    }
}

fn pipeline(device: &wgpu::Device, shows: Shows) -> wgpu::RenderPipeline {
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("Cards"),
        source: wgpu::ShaderSource::Wgsl(format!("{}\n{CARDS}", shader(Extras::default())).into()),
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("Cards"),
        layout: None,
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("vs_card"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some(match shows {
                Shows::Colour => "fs_card",
                Shows::Shape => "fs_shape",
            }),
            compilation_options: Default::default(),
            targets: &[Some(LAYER.into())],
        }),
        // Both sides show.
        primitive: Default::default(),
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH,
            depth_write_enabled: true,
            depth_compare: wgpu::CompareFunction::Less,
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: Default::default(),
        multiview: None,
        cache: None,
    })
}

/// The cards of a program for the render mode, whose rays look them up in a tree of boxes.
pub struct Traced {
    tree: wgpu::Buffer,
    images: wgpu::TextureView,
    smoothly: wgpu::Sampler,
}

impl Traced {
    /// None for a program without cards.
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, program: &Program) -> Option<Self> {
        if program.cards.is_empty() {
            return None;
        }
        Some(Self {
            tree: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("Tree of cards"),
                contents: bytemuck::cast_slice(&tree(&program.cards)),
                usage: wgpu::BufferUsages::STORAGE,
            }),
            images: upload(device, queue, &program.card_images),
            smoothly: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("Card images"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                mipmap_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
        })
    }

    pub fn entries(&self) -> [wgpu::BindGroupEntry<'_>; 3] {
        [
            (11, self.tree.as_entire_binding()),
            (12, wgpu::BindingResource::TextureView(&self.images)),
            (13, wgpu::BindingResource::Sampler(&self.smoothly)),
        ]
        .map(|(binding, resource)| wgpu::BindGroupEntry { binding, resource })
    }
}

/// The most cards in one box that has no smaller ones in it.
const TOGETHER: usize = 4;

/// Boxes around the cards, in rows of four numbers: how many boxes there are and the row of
/// the first card, then two rows for each box, and then three for each card.
///
/// A box is its lowest corner, and how many cards it has in the upper 8 bits and the first of
/// them in the rest, or 0 if it has boxes in it. Then its highest corner, and the box that a
/// ray goes on to that misses it. One that does not goes on to the next in the list.
pub fn tree(cards: &[Card]) -> Vec<[u32; 4]> {
    let mut order: Vec<u32> = (0..cards.len() as u32).collect();
    let mut boxes = Vec::new();
    grow(cards, &mut order, 0, &mut boxes);
    let mut rows = Vec::with_capacity(1 + boxes.len() + 3 * cards.len());
    rows.push([boxes.len() as u32 / 2, 1 + boxes.len() as u32, 0, 0]);
    rows.extend(boxes);
    for i in order {
        let card = &cards[i as usize];
        rows.push(row(card.at, card.image));
        rows.push(row(card.across, 0));
        rows.push(row(card.up, 0));
    }
    rows
}

fn row(v: [f32; 3], last: u32) -> [u32; 4] {
    [v[0].to_bits(), v[1].to_bits(), v[2].to_bits(), last]
}

/// Adds the box around the cards that `order` names, the first of which is number `first`,
/// and all the boxes in it.
fn grow(cards: &[Card], order: &mut [u32], first: usize, boxes: &mut Vec<[u32; 4]>) {
    let (mut low, mut high) = ([f32::MAX; 3], [f32::MIN; 3]);
    let (mut from, mut to) = (low, high);
    let middle = |i: u32, axis: usize| {
        let card = &cards[i as usize];
        card.at[axis] + 0.5 * card.up[axis]
    };
    for &i in order.iter() {
        let card = &cards[i as usize];
        for axis in 0..3 {
            let (at, up, side) = (card.at[axis], card.up[axis], card.across[axis].abs());
            // A little more, so that a flat card does not slip through by rounding.
            let more = 1e-6 * (at.abs() + up.abs() + side);
            low[axis] = low[axis].min(at + up.min(0.0) - side - more);
            high[axis] = high[axis].max(at + up.max(0.0) + side + more);
            from[axis] = from[axis].min(middle(i, axis));
            to[axis] = to[axis].max(middle(i, axis));
        }
    }
    let own = boxes.len();
    let few = order.len() <= TOGETHER;
    let content = if few { (order.len() << 24 | first) as u32 } else { 0 };
    boxes.extend([row(low, content), row(high, 0)]);
    if !few {
        let wide = |axis: &usize| to[*axis] - from[*axis];
        let axis = (0..3).max_by(|a, b| wide(a).total_cmp(&wide(b))).unwrap_or(0);
        let half = 0.5 * (from[axis] + to[axis]);
        let mut cut = 0;
        for i in 0..order.len() {
            if middle(order[i], axis) < half {
                order.swap(cut, i);
                cut += 1;
            }
        }
        // Cards that lie in one place are parted anyhow.
        if cut == 0 || cut == order.len() {
            cut = order.len() / 2;
        }
        let (left, right) = order.split_at_mut(cut);
        grow(cards, left, first, boxes);
        grow(cards, right, first + cut, boxes);
    }
    boxes[own + 1][3] = boxes.len() as u32 / 2;
}

/// Sends the images to the GPU as the layers of one texture, each with its
/// smaller copies.
fn upload(device: &wgpu::Device, queue: &wgpu::Queue, layers: &[Arc<Image>]) -> wgpu::TextureView {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("Card images"),
        size: wgpu::Extent3d {
            width: SIDE,
            height: SIDE,
            depth_or_array_layers: layers.len() as u32,
        },
        mip_level_count: (SIDE / SMALLEST).ilog2() + 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    for (layer, image) in layers.iter().enumerate() {
        for (level, pixels) in copies(image).iter().enumerate() {
            let side = SIDE >> level;
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &texture,
                    mip_level: level as u32,
                    origin: wgpu::Origin3d {
                        x: 0,
                        y: 0,
                        z: layer as u32,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                pixels,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(side * 4),
                    rows_per_image: None,
                },
                wgpu::Extent3d {
                    width: side,
                    height: side,
                    depth_or_array_layers: 1,
                },
            );
        }
    }
    texture.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::D2Array),
        ..Default::default()
    })
}

/// The image at SIDE, and at half of that each time down to SMALLEST.
///
/// Averaging alpha makes a leaf thinner in each smaller copy, until nothing
/// of it is above the cut. So the alpha of each copy is raised until as much
/// of it is left as of the largest. And the colour of what is cut away comes
/// from what is near it, or it would show as a rim.
fn copies(image: &Image) -> Vec<Vec<u8>> {
    let (width, height) = (image.width as usize, image.height as usize);
    let side = SIDE as usize;
    let covered = |at: usize, length: usize| {
        let from = at * length / side;
        from..((at + 1) * length / side).max(from + 1)
    };
    // Colours weighed by their alpha.
    let mut levels: Vec<Vec<[f32; 4]>> = vec![Vec::with_capacity(side * side)];
    for y in 0..side {
        for x in 0..side {
            let (mut sum, mut count) = ([0.0f32; 4], 0.0);
            for row in covered(y, height) {
                for column in covered(x, width) {
                    let at = (row * width + column) * 4;
                    let [r, g, b, a] = [0, 1, 2, 3].map(|i| image.rgba[at + i] as f32 / 255.0);
                    for (sum, x) in sum.iter_mut().zip([r * a, g * a, b * a, a]) {
                        *sum += x;
                    }
                    count += 1.0;
                }
            }
            levels[0].push(sum.map(|x| x / count));
        }
    }
    let mut side = side;
    while side > SMALLEST as usize {
        let last = &levels[levels.len() - 1];
        let half = side / 2;
        let mean = |at: usize| {
            let from = at / half * 2 * side + at % half * 2;
            let four = [from, from + 1, from + side, from + side + 1];
            [0, 1, 2, 3].map(|i| four.iter().map(|at| last[*at][i]).sum::<f32>() / 4.0)
        };
        let next = (0..half * half).map(mean).collect();
        levels.push(next);
        side = half;
    }
    let left = levels[0].iter().filter(|p| p[3] >= 0.5).count() as f32 / levels[0].len() as f32;

    // From the smallest up, so that what has no colour can take it from
    // the copy below.
    let mut colours: Vec<[f32; 3]> = Vec::new();
    let mut out = Vec::new();
    for (k, level) in levels.iter().enumerate().rev() {
        let side = SIDE as usize >> k;
        let own = level.iter().enumerate().map(|(at, [r, g, b, a])| {
            if *a > 0.004 {
                [r / a, g / a, b / a]
            } else if colours.is_empty() {
                [0.0; 3]
            } else {
                colours[at / side / 2 * (side / 2) + at % side / 2]
            }
        });
        colours = own.collect();
        let raise = if k == 0 { 1.0 } else { raise(level, left) };
        let pixels = colours.iter().zip(level).flat_map(|([r, g, b], p)| {
            [*r, *g, *b, p[3] * raise].map(|x| (x.min(1.0) * 255.0).round() as u8)
        });
        out.push(pixels.collect());
    }
    out.reverse();
    out
}

/// What to multiply the alpha by so that this share of it is above the cut.
fn raise(level: &[[f32; 4]], share: f32) -> f32 {
    let mut alphas: Vec<f32> = level.iter().map(|p| p[3]).collect();
    alphas.sort_unstable_by(|a, b| b.total_cmp(a));
    let kept = (share * alphas.len() as f32).round() as usize;
    match kept.checked_sub(1).map(|last| alphas[last]) {
        Some(least) if least > 0.0 => 0.502 / least,
        _ => 1.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_smaller_copy_keeps_as_much_of_a_leaf() {
        // Needles one pixel wide with three between them, on black.
        let pixel = |i: u32| {
            if i.is_multiple_of(4) {
                [40, 200, 40, 255]
            } else {
                [0; 4]
            }
        };
        let image = Image {
            width: SIDE,
            height: SIDE,
            rgba: (0..SIDE * SIDE).flat_map(pixel).collect(),
        };
        let copies = copies(&image);
        assert_eq!(copies.len(), 7);
        for (level, pixels) in copies.iter().enumerate() {
            let pixels = pixels.as_chunks::<4>().0;
            assert_eq!(pixels.len() as u32, (SIDE >> level).pow(2));
            let kept = pixels.iter().filter(|p| p[3] >= 128).count();
            assert!(kept * 5 >= pixels.len(), "{level}: {kept}");
            // No black gets into the colour, not even where it is cut away.
            assert!(pixels.iter().all(|p| p[1] >= 198), "{level}");
        }
    }
}
