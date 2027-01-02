//! The Vulkan side: device, memory, uploads, pipelines and the window's images. It needs Vulkan 1.0 and nothing else.
//!
//! Drawing goes through one command buffer per frame. Uploads are collected in a second one that runs before it, so a
//! texture may be created while a picture is being drawn.
use super::shader::Program;
use ash::{ext, khr, vk};
use gpu_allocator::vulkan::{Allocation, AllocationCreateDesc, AllocationScheme, Allocator, AllocatorCreateDesc};
use gpu_allocator::{AllocationSizes, MemoryLocation};
use rustc_hash::FxHashMap;
use std::cell::{Cell, RefCell};
use winit::raw_window_handle::{RawDisplayHandle, RawWindowHandle};

/// Frames the processor may be ahead of the graphics card.
const AHEAD: usize = 2;
/// The most one shader's settings may take.
const SETTINGS: u64 = 8192;
const CHUNK: u64 = 8 << 20;
const STREAMS: usize = 6;
/// Bytes per vertex of position, normal, tangent, colour and both texture coordinates.
const STRIDES: [u32; STREAMS] = [12, 12, 16, 16, 8, 8];
const INSTANCE: u32 = 96;
/// Bytes every shader can be handed per draw.
const EACH: u32 = 88;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Texture(pub u32);
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Buffer(u32);
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Mesh(u32);
/// Bits: linear filter, mipmaps, repeat. 8 compares against the shadow map.
pub type Sampler = u8;
pub const COMPARE: Sampler = 8;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Kind {
    /// An opaque picture, with ten bits per colour.
    Opaque,
    Clear,
    Shadow,
    Window,
}
pub struct Target {
    pub color: Texture,
    depth: Texture,
    fb: vk::Framebuffer,
    pub w: i32,
    pub h: i32,
    kind: Kind,
}
impl Target {
    pub fn opaque(&self) -> bool {
        self.kind == Kind::Opaque
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Input {
    None,
    Mesh,
    /// Position, texture coordinate and a float colour.
    Flat,
    /// The same with the colour in four bytes.
    Menu,
}
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Blend {
    Off,
    Mix,
    Add,
    Multiply,
}
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Cull {
    Off,
    Front,
    Back,
}
/// Everything fixed about a draw besides its shader.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct State {
    pub input: Input,
    pub lines: bool,
    pub strip: bool,
    pub cull: Cull,
    pub blend: Blend,
    /// Keeps what is nearer. With `or_equal`, also what is exactly as near.
    pub depth: bool,
    pub or_equal: bool,
    pub write: bool,
    pub color: bool,
    /// Passes only where the mark differs, and leaves the mark behind.
    pub stencil: Option<(bool, bool)>,
}
impl State {
    /// Blended, without depth.
    pub const FLAT: State = State {
        input: Input::Flat,
        lines: false,
        strip: false,
        cull: Cull::Off,
        blend: Blend::Mix,
        depth: false,
        or_equal: false,
        write: false,
        color: true,
        stencil: None,
    };
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Format {
    Rgba8,
    Dxt1,
    Dxt5,
    Rg,
    /// One channel, read as white with that much alpha.
    Alpha,
}
impl Format {
    fn vk(self) -> vk::Format {
        match self {
            Format::Rgba8 => vk::Format::R8G8B8A8_UNORM,
            Format::Dxt1 => vk::Format::BC1_RGBA_UNORM_BLOCK,
            Format::Dxt5 => vk::Format::BC3_UNORM_BLOCK,
            Format::Rg => vk::Format::BC5_UNORM_BLOCK,
            Format::Alpha => vk::Format::R8_UNORM,
        }
    }
}

struct Image {
    image: vk::Image,
    view: vk::ImageView,
    memory: Allocation,
    w: u32,
    h: u32,
}
struct Memory {
    buffer: vk::Buffer,
    memory: Allocation,
}
struct MeshData {
    data: Memory,
    at: [u64; STREAMS],
    index: u64,
}
enum Trash {
    Image(Image),
    Memory(Memory),
    Frame(vk::Framebuffer),
}
/// A piece of memory the processor writes and the card reads, used again every other frame.
struct Chunk {
    data: Memory,
    size: u64,
    settings: vk::DescriptorSet,
}
#[derive(Clone, Copy)]
pub struct Slice {
    buffer: vk::Buffer,
    at: u64,
    settings: vk::DescriptorSet,
}
struct Slot {
    pool: vk::CommandPool,
    draw: vk::CommandBuffer,
    upload: vk::CommandBuffer,
    done: vk::Fence,
    acquired: vk::Semaphore,
    chunks: RefCell<Vec<Chunk>>,
    at: Cell<u64>,
    trash: RefCell<Vec<Trash>>,
    sets: vk::DescriptorPool,
    known: RefCell<FxHashMap<Vec<(Texture, Sampler)>, vk::DescriptorSet>>,
}
/// What the command buffer being recorded has bound.
struct Bound {
    open: bool,
    /// Goes up with every frame, so that settings written in an older one count as gone.
    frame: u64,
    pass: Option<(Kind, u32, u32)>,
    pipe: vk::Pipeline,
    settings: (vk::DescriptorSet, u32),
    textures: vk::DescriptorSet,
    wanted: (vk::DescriptorSet, usize),
    vertices: [(vk::Buffer, u64); STREAMS + 1],
    index: (vk::Buffer, u64, vk::IndexType),
    scissor: vk::Rect2D,
    mark: u32,
}
struct Swap {
    chain: vk::SwapchainKHR,
    views: Vec<(vk::Image, vk::ImageView, vk::Framebuffer, vk::Semaphore)>,
    extent: vk::Extent2D,
    asked: (u32, u32),
    wait: bool,
    readable: bool,
    /// The image being drawn, until it is shown.
    now: Option<u32>,
    stale: bool,
}
/// Pipeline layouts, by number of textures.
struct Layout {
    pipe: vk::PipelineLayout,
    textures: vk::DescriptorSetLayout,
}
struct Passes {
    /// For each kind, starting empty and going on with what is there.
    all: [[vk::RenderPass; 2]; 4],
}

pub struct Gpu {
    _entry: ash::Entry,
    _instance: ash::Instance,
    surface_fn: khr::surface::Instance,
    surface: Cell<vk::SurfaceKHR>,
    phys: vk::PhysicalDevice,
    dev: ash::Device,
    queue: vk::Queue,
    swap_fn: khr::swapchain::Device,
    memory: RefCell<Allocator>,
    align: u64,
    /// The driver takes depth from -1 to 1, as OpenGL does.
    full_depth: bool,
    depth_format: vk::Format,
    window_format: vk::SurfaceFormatKHR,
    passes: Passes,
    settings_layout: vk::DescriptorSetLayout,
    settings_pool: vk::DescriptorPool,
    layouts: RefCell<Vec<Option<Layout>>>,
    pipes: RefCell<FxHashMap<(u32, Kind, State), vk::Pipeline>>,
    samplers: [vk::Sampler; 9],
    images: RefCell<FxHashMap<u32, Image>>,
    buffers: RefCell<FxHashMap<u32, Memory>>,
    meshes: RefCell<FxHashMap<u32, MeshData>>,
    next: Cell<u32>,
    slots: [Slot; AHEAD],
    slot: Cell<usize>,
    bound: RefCell<Bound>,
    swap: RefCell<Option<Swap>>,
    /// Stands in for the per-instance data of draws without any.
    zeros: Cell<Option<Buffer>>,
}

type Res<T> = Result<T, String>;
/// What to do when the card runs out of memory or stops: nothing but saying so.
trait Must<T> {
    fn must(self, what: &str) -> T;
}
impl<T, E: std::fmt::Display> Must<T> for Result<T, E> {
    fn must(self, what: &str) -> T {
        self.unwrap_or_else(|e| panic!("Vulkan: {what}: {e}"))
    }
}
fn text(what: &'static str) -> impl Fn(vk::Result) -> String {
    move |e| format!("Vulkan: {what}: {e}")
}
fn color_range() -> vk::ImageSubresourceRange {
    vk::ImageSubresourceRange::default()
        .aspect_mask(vk::ImageAspectFlags::COLOR)
        .level_count(vk::REMAINING_MIP_LEVELS)
        .layer_count(1)
}
fn layers(level: u32) -> vk::ImageSubresourceLayers {
    vk::ImageSubresourceLayers::default().aspect_mask(vk::ImageAspectFlags::COLOR).mip_level(level).layer_count(1)
}

impl Gpu {
    pub fn new(display: RawDisplayHandle, window: RawWindowHandle) -> Res<Self> {
        const NEED: &str = "This needs a graphics driver with Vulkan support";
        // SAFETY: every call passes handles created just before from the same instance or device, and the create
        // structures outlive their calls. The window outlives the surface, which `close` destroys.
        unsafe {
            let entry = ash::Entry::load().map_err(|e| format!("{NEED}: {e}"))?;
            let newer = matches!(entry.try_enumerate_instance_version(), Ok(Some(v)) if v >= vk::API_VERSION_1_1);
            let version = if newer { vk::API_VERSION_1_1 } else { vk::API_VERSION_1_0 };
            let app = vk::ApplicationInfo::default().application_name(c"Paradise Chateau").api_version(version);
            let ext = ash_window::enumerate_required_extensions(display).map_err(text("window extensions"))?;
            let info = vk::InstanceCreateInfo::default().application_info(&app).enabled_extension_names(ext);
            let instance = entry.create_instance(&info, None).map_err(|e| format!("{NEED}: {e}"))?;
            let surface =
                ash_window::create_surface(&entry, &instance, display, window, None).map_err(text("window"))?;
            let surface_fn = khr::surface::Instance::new(&entry, &instance);

            let all = instance.enumerate_physical_devices().map_err(text("graphics cards"))?;
            let fits = |p: vk::PhysicalDevice| -> Option<u32> {
                let ext = instance.enumerate_device_extension_properties(p).ok()?;
                if !ext.iter().any(|e| e.extension_name_as_c_str() == Ok(khr::swapchain::NAME))
                    || instance.get_physical_device_features(p).texture_compression_bc == 0
                {
                    return None;
                }
                let q = instance.get_physical_device_queue_family_properties(p);
                (0..q.len() as u32).find(|i| {
                    q[*i as usize].queue_flags.contains(vk::QueueFlags::GRAPHICS)
                        && surface_fn.get_physical_device_surface_support(p, *i, surface).unwrap_or(false)
                })
            };
            let rank = |p: vk::PhysicalDevice| match instance.get_physical_device_properties(p).device_type {
                vk::PhysicalDeviceType::DISCRETE_GPU => 0,
                vk::PhysicalDeviceType::INTEGRATED_GPU => 1,
                vk::PhysicalDeviceType::VIRTUAL_GPU => 2,
                _ => 3,
            };
            let (phys, family) =
                all.into_iter().filter_map(|p| Some((p, fits(p)?))).min_by_key(|p| rank(p.0)).ok_or(NEED)?;
            let props = instance.get_physical_device_properties(phys);
            if crate::verbose() {
                eprintln!("graphics card {:?}", props.device_name_as_c_str().unwrap_or_default());
            }
            let queues = [vk::DeviceQueueCreateInfo::default().queue_family_index(family).queue_priorities(&[1.0])];
            let features = vk::PhysicalDeviceFeatures::default().texture_compression_bc(true);
            let mut names = vec![khr::swapchain::NAME.as_ptr()];
            let own = instance.enumerate_device_extension_properties(phys).map_err(text("graphics card"))?;
            let full_depth = newer
                && props.api_version >= vk::API_VERSION_1_1
                && own.iter().any(|e| e.extension_name_as_c_str() == Ok(ext::depth_clip_control::NAME));
            let mut clip = vk::PhysicalDeviceDepthClipControlFeaturesEXT::default().depth_clip_control(true);
            let mut info = vk::DeviceCreateInfo::default();
            if full_depth {
                names.push(ext::depth_clip_control::NAME.as_ptr());
                info = info.push_next(&mut clip);
            }
            let info = info.queue_create_infos(&queues).enabled_features(&features).enabled_extension_names(&names);
            let dev = instance.create_device(phys, &info, None).map_err(text("graphics card"))?;
            let queue = dev.get_device_queue(family, 0);
            let memory = Allocator::new(&AllocatorCreateDesc {
                instance: instance.clone(),
                device: dev.clone(),
                physical_device: phys,
                debug_settings: Default::default(),
                buffer_device_address: false,
                // Everything the game keeps on the card fits in a few of these.
                allocation_sizes: AllocationSizes::new(32 << 20, 16 << 20),
            })
            .map_err(|e| e.to_string())?;

            let depth_format = [vk::Format::D24_UNORM_S8_UINT, vk::Format::D32_SFLOAT_S8_UINT]
                .into_iter()
                .find(|f| {
                    let p = instance.get_physical_device_format_properties(phys, *f);
                    p.optimal_tiling_features.contains(vk::FormatFeatureFlags::DEPTH_STENCIL_ATTACHMENT)
                })
                .ok_or("Vulkan: no depth format")?;
            let formats =
                surface_fn.get_physical_device_surface_formats(phys, surface).map_err(text("window formats"))?;
            let plain = |f: &&vk::SurfaceFormatKHR| {
                matches!(f.format, vk::Format::B8G8R8A8_UNORM | vk::Format::R8G8B8A8_UNORM)
                    && f.color_space == vk::ColorSpaceKHR::SRGB_NONLINEAR
            };
            let window_format =
                *formats.iter().find(plain).or(formats.first()).ok_or("Vulkan: the window has no format")?;
            let passes = Passes {
                all: [Kind::Opaque, Kind::Clear, Kind::Shadow, Kind::Window]
                    .into_iter()
                    .map(|k| {
                        Ok([
                            render_pass(&dev, k, true, window_format.format, depth_format)?,
                            render_pass(&dev, k, false, window_format.format, depth_format)?,
                        ])
                    })
                    .collect::<Res<Vec<_>>>()?
                    .try_into()
                    .unwrap(),
            };

            let bind = [vk::DescriptorSetLayoutBinding::default()
                .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC)
                .descriptor_count(1)
                .stage_flags(vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT)];
            let info = vk::DescriptorSetLayoutCreateInfo::default().bindings(&bind);
            let settings_layout = dev.create_descriptor_set_layout(&info, None).map_err(text("layout"))?;
            let size =
                [vk::DescriptorPoolSize { ty: vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC, descriptor_count: 256 }];
            let info = vk::DescriptorPoolCreateInfo::default()
                .flags(vk::DescriptorPoolCreateFlags::FREE_DESCRIPTOR_SET)
                .max_sets(256)
                .pool_sizes(&size);
            let settings_pool = dev.create_descriptor_pool(&info, None).map_err(text("pool"))?;
            let samplers = (0..9).map(|i| sampler(&dev, i)).collect::<Res<Vec<_>>>()?.try_into().unwrap();
            let slots = (0..AHEAD).map(|_| slot(&dev, family)).collect::<Res<Vec<_>>>()?;
            let g = Self {
                surface: Cell::new(surface),
                full_depth,
                align: props.limits.min_uniform_buffer_offset_alignment.max(16),
                swap_fn: khr::swapchain::Device::new(&instance, &dev),
                _entry: entry,
                _instance: instance,
                surface_fn,
                phys,
                queue,
                memory: RefCell::new(memory),
                depth_format,
                window_format,
                passes,
                settings_layout,
                settings_pool,
                layouts: Default::default(),
                pipes: Default::default(),
                samplers,
                images: Default::default(),
                buffers: Default::default(),
                meshes: Default::default(),
                next: Cell::new(1),
                slots: slots.try_into().unwrap_or_else(|_| unreachable!()),
                slot: Cell::new(0),
                bound: RefCell::new(Bound::new()),
                swap: Default::default(),
                zeros: Cell::new(None),
                dev,
            };
            g.zeros.set(Some(g.buffer(&[0; INSTANCE as usize])));
            Ok(g)
        }
    }
    fn id(&self) -> u32 {
        self.next.replace(self.next.get() + 1)
    }

    // Frames

    /// Starts recording, once the card is done with what this slot held before.
    fn open(&self) -> &Slot {
        let s = &self.slots[self.slot.get()];
        let mut b = self.bound.borrow_mut();
        if b.open {
            return s;
        }
        // SAFETY: after the fence nothing uses the slot's commands, memory or discarded objects.
        unsafe {
            self.dev.wait_for_fences(&[s.done], true, u64::MAX).must("waiting");
            for t in s.trash.borrow_mut().drain(..) {
                self.destroy(t);
            }
            let mut c = s.chunks.borrow_mut();
            let first = 1.min(c.len());
            for c in c.drain(first..) {
                let _ = self.dev.free_descriptor_sets(self.settings_pool, &[c.settings]);
                self.destroy(Trash::Memory(c.data));
            }
            s.at.set(0);
            if s.known.borrow().len() > 1500 {
                s.known.borrow_mut().clear();
                self.dev.reset_descriptor_pool(s.sets, Default::default()).must("pool");
            }
            self.dev.reset_command_pool(s.pool, Default::default()).must("commands");
            let info = vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT);
            for c in [s.upload, s.draw] {
                self.dev.begin_command_buffer(c, &info).must("commands");
            }
        }
        *b = Bound { open: true, frame: b.frame + 1, ..Bound::new() };
        s
    }
    /// Sends everything recorded so far to the card.
    fn submit(&self, wait: Option<vk::Semaphore>, tell: Option<vk::Semaphore>) {
        let s = self.open();
        self.end();
        // SAFETY: both buffers are being recorded, and the slot is not used again before its fence.
        unsafe {
            let all = vk::MemoryBarrier::default().src_access_mask(vk::AccessFlags::TRANSFER_WRITE).dst_access_mask(
                vk::AccessFlags::VERTEX_ATTRIBUTE_READ | vk::AccessFlags::INDEX_READ | vk::AccessFlags::SHADER_READ,
            );
            self.dev.cmd_pipeline_barrier(
                s.upload,
                vk::PipelineStageFlags::TRANSFER,
                vk::PipelineStageFlags::VERTEX_INPUT | vk::PipelineStageFlags::FRAGMENT_SHADER,
                Default::default(),
                &[all],
                &[],
                &[],
            );
            let cmds = [s.upload, s.draw];
            for c in cmds {
                self.dev.end_command_buffer(c).must("commands");
            }
            let (wait, tell): (Vec<_>, Vec<_>) = (wait.into_iter().collect(), tell.into_iter().collect());
            let stage = [vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT];
            let info = vk::SubmitInfo::default()
                .command_buffers(&cmds)
                .wait_semaphores(&wait)
                .wait_dst_stage_mask(&stage[..wait.len()])
                .signal_semaphores(&tell);
            self.dev.reset_fences(&[s.done]).must("waiting");
            self.dev.queue_submit(self.queue, &[info], s.done).must("drawing");
        }
        self.bound.borrow_mut().open = false;
        self.slot.set((self.slot.get() + 1) % AHEAD);
    }

    // Memory

    fn discard(&self, t: Trash) {
        self.open().trash.borrow_mut().push(t);
    }
    /// Only for what the card no longer uses.
    unsafe fn destroy(&self, t: Trash) {
        let mut m = self.memory.borrow_mut();
        match t {
            Trash::Image(i) => {
                self.dev.destroy_image_view(i.view, None);
                self.dev.destroy_image(i.image, None);
                let _ = m.free(i.memory);
            }
            Trash::Memory(b) => {
                self.dev.destroy_buffer(b.buffer, None);
                let _ = m.free(b.memory);
            }
            Trash::Frame(f) => self.dev.destroy_framebuffer(f, None),
        }
    }
    fn allocate(&self, size: u64, usage: vk::BufferUsageFlags, location: MemoryLocation) -> Memory {
        // SAFETY: the buffer is bound once, to memory made for its requirements.
        unsafe {
            let info = vk::BufferCreateInfo::default().size(size.max(4)).usage(usage);
            let buffer = self.dev.create_buffer(&info, None).must("buffer");
            let memory = self
                .memory
                .borrow_mut()
                .allocate(&AllocationCreateDesc {
                    name: "buffer",
                    requirements: self.dev.get_buffer_memory_requirements(buffer),
                    location,
                    linear: true,
                    allocation_scheme: AllocationScheme::GpuAllocatorManaged,
                })
                .must("memory");
            self.dev.bind_buffer_memory(buffer, memory.memory(), memory.offset()).must("memory");
            Memory { buffer, memory }
        }
    }
    /// Copies bytes to where this frame's commands can read them.
    pub fn stream(&self, parts: &[&[u8]]) -> Slice {
        self.room(parts.iter().map(|p| p.len() as u64).sum(), 16, |to| {
            let mut at = 0;
            for p in parts {
                to[at..at + p.len()].copy_from_slice(p);
                at += p.len();
            }
        })
    }
    fn room(&self, size: u64, align: u64, fill: impl FnOnce(&mut [u8])) -> Slice {
        let s = self.open();
        let mut c = s.chunks.borrow_mut();
        let mut at = s.at.get().next_multiple_of(align);
        // The tail stays free so that a block of settings can be read from anywhere in the chunk.
        if c.last().is_none_or(|c| at + size + SETTINGS > c.size) {
            let total = (size + SETTINGS).max(CHUNK);
            let usage = vk::BufferUsageFlags::VERTEX_BUFFER
                | vk::BufferUsageFlags::INDEX_BUFFER
                | vk::BufferUsageFlags::UNIFORM_BUFFER
                | vk::BufferUsageFlags::TRANSFER_SRC;
            let data = self.allocate(total, usage, MemoryLocation::CpuToGpu);
            // SAFETY: the set is written before any command uses it.
            let settings = unsafe {
                let l = [self.settings_layout];
                let info = vk::DescriptorSetAllocateInfo::default().descriptor_pool(self.settings_pool).set_layouts(&l);
                let set = self.dev.allocate_descriptor_sets(&info).must("settings")[0];
                let b = [vk::DescriptorBufferInfo { buffer: data.buffer, offset: 0, range: SETTINGS }];
                let w = vk::WriteDescriptorSet::default()
                    .dst_set(set)
                    .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC)
                    .buffer_info(&b);
                self.dev.update_descriptor_sets(&[w], &[]);
                set
            };
            c.push(Chunk { data, size: total, settings });
            at = 0;
        }
        let c = c.last_mut().unwrap();
        let to = c.data.memory.mapped_slice_mut().expect("Vulkan: memory cannot be written");
        fill(&mut to[at as usize..(at + size) as usize]);
        s.at.set(at + size);
        Slice { buffer: c.data.buffer, at, settings: c.settings }
    }
    fn upload(&self, parts: &[&[u8]]) -> Memory {
        let size = parts.iter().map(|p| p.len() as u64).sum::<u64>();
        let usage = vk::BufferUsageFlags::VERTEX_BUFFER
            | vk::BufferUsageFlags::INDEX_BUFFER
            | vk::BufferUsageFlags::TRANSFER_DST;
        let m = self.allocate(size, usage, MemoryLocation::GpuOnly);
        if size > 0 {
            let from = self.stream(parts);
            let c = [vk::BufferCopy { src_offset: from.at, dst_offset: 0, size }];
            // SAFETY: both buffers hold `size` bytes at their offsets.
            unsafe { self.dev.cmd_copy_buffer(self.open().upload, from.buffer, m.buffer, &c) };
        }
        m
    }
    pub fn buffer(&self, data: &[u8]) -> Buffer {
        let (m, id) = (self.upload(&[data]), self.id());
        self.buffers.borrow_mut().insert(id, m);
        Buffer(id)
    }
    pub fn drop_buffer(&self, b: Buffer) {
        if let Some(m) = self.buffers.borrow_mut().remove(&b.0) {
            self.discard(Trash::Memory(m));
        }
    }
    /// A mesh from its separate vertex streams and its indices.
    pub fn mesh(&self, streams: [&[u8]; STREAMS], index: &[u8]) -> Mesh {
        let [a, b, c, d, e, f] = streams;
        let mut at = [0; STREAMS];
        for i in 1..STREAMS {
            at[i] = at[i - 1] + streams[i - 1].len() as u64;
        }
        let end = at[STREAMS - 1] + f.len() as u64;
        let (data, id) = (self.upload(&[a, b, c, d, e, f, index]), self.id());
        self.meshes.borrow_mut().insert(id, MeshData { data, at, index: end });
        Mesh(id)
    }
    pub fn drop_mesh(&self, m: Mesh) {
        if let Some(m) = self.meshes.borrow_mut().remove(&m.0) {
            self.discard(Trash::Memory(m.data));
        }
    }

    // Textures

    fn image(&self, format: vk::Format, w: u32, h: u32, levels: u32, usage: vk::ImageUsageFlags) -> Image {
        let depth = usage.contains(vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT);
        // SAFETY: the image is bound once, to memory made for its requirements, before its view is created.
        unsafe {
            let info = vk::ImageCreateInfo::default()
                .image_type(vk::ImageType::TYPE_2D)
                .format(format)
                .extent(vk::Extent3D { width: w, height: h, depth: 1 })
                .mip_levels(levels)
                .array_layers(1)
                .samples(vk::SampleCountFlags::TYPE_1)
                .usage(usage);
            let image = self.dev.create_image(&info, None).must("picture");
            let own =
                usage.intersects(vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT | vk::ImageUsageFlags::COLOR_ATTACHMENT);
            let memory = self
                .memory
                .borrow_mut()
                .allocate(&AllocationCreateDesc {
                    name: "picture",
                    requirements: self.dev.get_image_memory_requirements(image),
                    location: MemoryLocation::GpuOnly,
                    linear: false,
                    allocation_scheme: if own {
                        AllocationScheme::DedicatedImage(image)
                    } else {
                        AllocationScheme::GpuAllocatorManaged
                    },
                })
                .must("memory");
            self.dev.bind_image_memory(image, memory.memory(), memory.offset()).must("memory");
            let mut range = color_range();
            if depth {
                range.aspect_mask = vk::ImageAspectFlags::DEPTH;
                if format != vk::Format::D16_UNORM {
                    range.aspect_mask |= vk::ImageAspectFlags::STENCIL;
                }
            }
            let one = vk::ComponentSwizzle::ONE;
            let info = vk::ImageViewCreateInfo::default()
                .image(image)
                .view_type(vk::ImageViewType::TYPE_2D)
                .format(format)
                .components(if format == vk::Format::R8_UNORM {
                    vk::ComponentMapping { r: one, g: one, b: one, a: vk::ComponentSwizzle::R }
                } else {
                    Default::default()
                })
                .subresource_range(range);
            let view = self.dev.create_image_view(&info, None).must("picture");
            Image { image, view, memory, w, h }
        }
    }
    fn keep(&self, i: Image) -> Texture {
        let id = self.id();
        self.images.borrow_mut().insert(id, i);
        Texture(id)
    }
    /// A texture from its mipmaps, largest first. A level without bytes stays empty.
    pub fn texture(&self, format: Format, w: u32, h: u32, levels: &[&[u8]]) -> Texture {
        let (w, h) = (w.max(1), h.max(1));
        let n = (levels.len() as u32).clamp(1, 32 - w.max(h).leading_zeros());
        let i = self.image(format.vk(), w, h, n, vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::TRANSFER_DST);
        let cmd = self.open().upload;
        self.turn(cmd, i.image, vk::ImageLayout::UNDEFINED, vk::ImageLayout::TRANSFER_DST_OPTIMAL);
        for (n, l) in levels.iter().enumerate().take(n as usize).filter(|l| !l.1.is_empty()) {
            self.fill(cmd, &i, n as u32, l);
        }
        self.turn(cmd, i.image, vk::ImageLayout::TRANSFER_DST_OPTIMAL, vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL);
        self.keep(i)
    }
    fn fill(&self, cmd: vk::CommandBuffer, i: &Image, level: u32, px: &[u8]) {
        let from = self.stream(&[px]);
        let c = vk::BufferImageCopy::default()
            .buffer_offset(from.at)
            .image_subresource(layers(level))
            .image_extent(vk::Extent3D { width: (i.w >> level).max(1), height: (i.h >> level).max(1), depth: 1 });
        // SAFETY: the picture is ready to be written, and `px` holds the whole level.
        unsafe {
            let to = vk::ImageLayout::TRANSFER_DST_OPTIMAL;
            self.dev.cmd_copy_buffer_to_image(cmd, from.buffer, i.image, to, &[c]);
        }
    }
    /// Replaces a texture's pixels.
    pub fn update(&self, t: Texture, px: &[u8]) {
        let cmd = self.open().upload;
        let m = self.images.borrow();
        let i = &m[&t.0];
        let (read, write) = (vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL, vk::ImageLayout::TRANSFER_DST_OPTIMAL);
        self.turn(cmd, i.image, read, write);
        self.fill(cmd, i, 0, px);
        self.turn(cmd, i.image, write, read);
    }
    pub fn drop_texture(&self, t: Texture) {
        if let Some(i) = self.images.borrow_mut().remove(&t.0) {
            self.discard(Trash::Image(i));
        }
    }
    /// Changes what a colour picture is ready for.
    fn turn(&self, cmd: vk::CommandBuffer, image: vk::Image, from: vk::ImageLayout, to: vk::ImageLayout) {
        self.turn_part(cmd, image, from, to, vk::ImageAspectFlags::COLOR);
    }
    fn turn_part(
        &self,
        cmd: vk::CommandBuffer,
        image: vk::Image,
        from: vk::ImageLayout,
        to: vk::ImageLayout,
        part: vk::ImageAspectFlags,
    ) {
        use vk::{AccessFlags as A, ImageLayout as L, PipelineStageFlags as P};
        let of = |l: L| match l {
            L::TRANSFER_DST_OPTIMAL => (A::TRANSFER_WRITE, P::TRANSFER),
            L::TRANSFER_SRC_OPTIMAL => (A::TRANSFER_READ, P::TRANSFER),
            L::SHADER_READ_ONLY_OPTIMAL => (A::SHADER_READ, P::FRAGMENT_SHADER),
            L::PRESENT_SRC_KHR => (A::empty(), P::COLOR_ATTACHMENT_OUTPUT),
            _ => (A::empty(), P::TOP_OF_PIPE),
        };
        let b = vk::ImageMemoryBarrier::default()
            .src_access_mask(of(from).0 & !(A::SHADER_READ | A::TRANSFER_READ))
            .dst_access_mask(of(to).0)
            .old_layout(from)
            .new_layout(to)
            .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .image(image)
            .subresource_range(color_range().aspect_mask(part));
        // SAFETY: the picture is in the layout `from`, which every caller knows from its last use.
        unsafe { self.dev.cmd_pipeline_barrier(cmd, of(from).1, of(to).1, Default::default(), &[], &[], &[b]) };
    }

    // Targets

    fn color_format(opaque: bool) -> vk::Format {
        if opaque {
            vk::Format::A2B10G10R10_UNORM_PACK32
        } else {
            vk::Format::R8G8B8A8_UNORM
        }
    }
    /// Opaque targets keep 10 bits per colour, as the engine's do. The posterize filter shows the difference.
    pub fn target(&self, w: i32, h: i32, opaque: bool) -> Target {
        use vk::ImageUsageFlags as U;
        let (uw, uh) = (w as u32, h as u32);
        let c = U::COLOR_ATTACHMENT | U::SAMPLED | U::TRANSFER_SRC;
        let color = self.image(Self::color_format(opaque), uw, uh, 1, c);
        let depth = self.image(self.depth_format, uw, uh, 1, U::DEPTH_STENCIL_ATTACHMENT);
        let kind = if opaque { Kind::Opaque } else { Kind::Clear };
        let fb = self.frame_for(kind, &[color.view, depth.view], uw, uh);
        Target { color: self.keep(color), depth: self.keep(depth), fb, w, h, kind }
    }
    /// A depth map to draw into and then read. Its colour is the map itself.
    pub fn shadow_target(&self, size: i32) -> Target {
        use vk::ImageUsageFlags as U;
        let s = size as u32;
        let i = self.image(vk::Format::D16_UNORM, s, s, 1, U::DEPTH_STENCIL_ATTACHMENT | U::SAMPLED);
        let fb = self.frame_for(Kind::Shadow, &[i.view], s, s);
        // Shaders name the map even when there is no shadow to read.
        self.turn_part(
            self.open().upload,
            i.image,
            vk::ImageLayout::UNDEFINED,
            vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
            vk::ImageAspectFlags::DEPTH,
        );
        let t = self.keep(i);
        Target { color: t, depth: t, fb, w: size, h: size, kind: Kind::Shadow }
    }
    fn frame_for(&self, kind: Kind, views: &[vk::ImageView], w: u32, h: u32) -> vk::Framebuffer {
        let pass = self.passes.all[kind as usize][0];
        let info =
            vk::FramebufferCreateInfo::default().render_pass(pass).attachments(views).width(w).height(h).layers(1);
        // SAFETY: the views match the attachments of the pass.
        unsafe { self.dev.create_framebuffer(&info, None).must("target") }
    }
    pub fn drop_target(&self, t: Target) {
        self.discard(Trash::Frame(t.fb));
        self.drop_texture(t.color);
        self.drop_texture(t.depth);
    }
    /// Draws go to this target from here on. With a colour it starts out filled with it, and with no depth.
    pub fn begin(&self, t: &Target, clear: Option<[f32; 4]>) {
        self.pass(t.fb, t.kind, t.w as u32, t.h as u32, clear);
    }
    fn pass(&self, fb: vk::Framebuffer, kind: Kind, w: u32, h: u32, clear: Option<[f32; 4]>) {
        let s = self.open();
        self.end();
        let none = vk::ClearValue { depth_stencil: vk::ClearDepthStencilValue { depth: 0.0, stencil: 0 } };
        let fill = vk::ClearValue { color: vk::ClearColorValue { float32: clear.unwrap_or_default() } };
        let values = if kind == Kind::Shadow { vec![none] } else { vec![fill, none] };
        let info = vk::RenderPassBeginInfo::default()
            .render_pass(self.passes.all[kind as usize][clear.is_none() as usize])
            .framebuffer(fb)
            .render_area(vk::Extent2D { width: w, height: h }.into())
            .clear_values(&values);
        // SAFETY: no pass is running, and the framebuffer is at least this large.
        unsafe { self.dev.cmd_begin_render_pass(s.draw, &info, vk::SubpassContents::INLINE) };
        self.bound.borrow_mut().pass = Some((kind, w, h));
        self.viewport(0, 0, w as i32, h as i32);
        self.scissor(None);
    }
    pub fn end(&self) {
        if self.bound.borrow_mut().pass.take().is_some() {
            // SAFETY: a pass is running.
            unsafe { self.dev.cmd_end_render_pass(self.open().draw) };
        }
    }
    pub fn viewport(&self, x: i32, y: i32, w: i32, h: i32) {
        let v = vk::Viewport {
            x: x as f32,
            y: y as f32,
            width: w.max(1) as f32,
            height: h.max(1) as f32,
            min_depth: 0.0,
            max_depth: 1.0,
        };
        // SAFETY: recording.
        unsafe { self.dev.cmd_set_viewport(self.open().draw, 0, &[v]) };
    }
    /// Limits drawing to x, y, width and height, or not at all.
    pub fn scissor(&self, r: Option<[i32; 4]>) {
        let draw = self.open().draw;
        let mut b = self.bound.borrow_mut();
        let Some((_, w, h)) = b.pass else { return };
        let (w, h) = (w as i32, h as i32);
        let [x, y, rw, rh] = r.unwrap_or([0, 0, w, h]);
        let (x0, y0) = (x.clamp(0, w), y.clamp(0, h));
        let (x1, y1) = ((x + rw).clamp(x0, w), (y + rh).clamp(y0, h));
        let r = vk::Rect2D {
            offset: vk::Offset2D { x: x0, y: y0 },
            extent: vk::Extent2D { width: (x1 - x0) as u32, height: (y1 - y0) as u32 },
        };
        if b.scissor != r {
            b.scissor = r;
            // SAFETY: recording.
            unsafe { self.dev.cmd_set_scissor(draw, 0, &[r]) };
        }
    }
    /// Fills a part of the current target, or all of it.
    pub fn fill_color(&self, c: [f32; 4], r: Option<[i32; 4]>) {
        let Some((_, w, h)) = self.bound.borrow().pass else { return };
        let [x, y, rw, rh] = r.unwrap_or([0, 0, w as i32, h as i32]);
        if rw <= 0 || rh <= 0 {
            return;
        }
        let a = vk::ClearAttachment {
            aspect_mask: vk::ImageAspectFlags::COLOR,
            color_attachment: 0,
            clear_value: vk::ClearValue { color: vk::ClearColorValue { float32: c } },
        };
        let r = vk::ClearRect {
            rect: vk::Rect2D {
                offset: vk::Offset2D { x, y },
                extent: vk::Extent2D { width: rw as u32, height: rh as u32 },
            },
            base_array_layer: 0,
            layer_count: 1,
        };
        // SAFETY: a pass is running and the caller's rectangle lies inside its target.
        unsafe { self.dev.cmd_clear_attachments(self.open().draw, &[a], &[r]) };
    }
    /// A texture that `copy` can fill from a target of this size.
    pub fn copy_space(&self, w: i32, h: i32, opaque: bool) -> Texture {
        let usage = vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::TRANSFER_DST;
        self.keep(self.image(Self::color_format(opaque), w as u32, h as u32, 1, usage))
    }
    /// Copies what is drawn so far, then goes on drawing to the same target.
    pub fn copy(&self, t: &Target, to: Texture) {
        let s = self.open();
        self.end();
        {
            use vk::ImageLayout as L;
            let m = self.images.borrow();
            let (a, b) = (m[&t.color.0].image, m[&to.0].image);
            self.turn(s.draw, a, L::SHADER_READ_ONLY_OPTIMAL, L::TRANSFER_SRC_OPTIMAL);
            self.turn(s.draw, b, L::UNDEFINED, L::TRANSFER_DST_OPTIMAL);
            let c = vk::ImageCopy::default()
                .src_subresource(layers(0))
                .dst_subresource(layers(0))
                .extent(vk::Extent3D { width: t.w as u32, height: t.h as u32, depth: 1 });
            // SAFETY: both pictures have the same size and format.
            unsafe {
                let (from, to) = (L::TRANSFER_SRC_OPTIMAL, L::TRANSFER_DST_OPTIMAL);
                self.dev.cmd_copy_image(s.draw, a, from, b, to, &[c]);
            }
            self.turn(s.draw, b, L::TRANSFER_DST_OPTIMAL, L::SHADER_READ_ONLY_OPTIMAL);
            self.turn(s.draw, a, L::TRANSFER_SRC_OPTIMAL, L::SHADER_READ_ONLY_OPTIMAL);
        }
        self.begin(t, None);
    }
    /// A target's pixels as RGBA, top row first. Waits for the card.
    pub fn read(&self, t: &Target) -> Vec<u8> {
        self.end();
        let image = self.images.borrow()[&t.color.0].image;
        let px = self.fetch(image, vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL, t.w as u32, t.h as u32, || {
            self.submit(None, None)
        });
        if !t.opaque() {
            return px;
        }
        let words = px.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]));
        words
            .flat_map(|v| {
                let c = |k: u32| (((v >> k) & 1023) as f32 * 255.0 / 1023.0).round() as u8;
                [c(0), c(10), c(20), (v >> 30) as u8 * 85]
            })
            .collect()
    }
    fn fetch(&self, image: vk::Image, now: vk::ImageLayout, w: u32, h: u32, send: impl FnOnce()) -> Vec<u8> {
        let size = w as u64 * h as u64 * 4;
        let mut m = self.allocate(size, vk::BufferUsageFlags::TRANSFER_DST, MemoryLocation::GpuToCpu);
        let s = self.open();
        let from = vk::ImageLayout::TRANSFER_SRC_OPTIMAL;
        self.turn(s.draw, image, now, from);
        let c = vk::BufferImageCopy::default().image_subresource(layers(0)).image_extent(vk::Extent3D {
            width: w,
            height: h,
            depth: 1,
        });
        // SAFETY: the buffer holds the whole picture, and is read only after the card is done.
        unsafe {
            self.dev.cmd_copy_image_to_buffer(s.draw, image, from, m.buffer, &[c]);
            self.turn(s.draw, image, from, now);
            let b = vk::BufferMemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                .dst_access_mask(vk::AccessFlags::HOST_READ)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .buffer(m.buffer)
                .size(vk::WHOLE_SIZE);
            let (a, z) = (vk::PipelineStageFlags::TRANSFER, vk::PipelineStageFlags::HOST);
            self.dev.cmd_pipeline_barrier(s.draw, a, z, Default::default(), &[], &[b], &[]);
            send();
            self.dev.wait_for_fences(&[s.done], true, u64::MAX).must("waiting");
        }
        let px = m.memory.mapped_slice_mut().map_or(vec![], |p| p[..size as usize].to_vec());
        // SAFETY: the card is done with it.
        unsafe { self.destroy(Trash::Memory(m)) };
        px
    }

    // Drawing

    fn layout(&self, textures: usize) -> (vk::PipelineLayout, vk::DescriptorSetLayout) {
        let mut l = self.layouts.borrow_mut();
        if l.len() <= textures {
            l.resize_with(textures + 1, || None);
        }
        let l = l[textures].get_or_insert_with(|| {
            let b: Vec<_> = (0..textures as u32)
                .map(|i| {
                    vk::DescriptorSetLayoutBinding::default()
                        .binding(i)
                        .descriptor_type(vk::DescriptorType::COMBINED_IMAGE_SAMPLER)
                        .descriptor_count(1)
                        .stage_flags(vk::ShaderStageFlags::FRAGMENT)
                })
                .collect();
            let info = vk::DescriptorSetLayoutCreateInfo::default().bindings(&b);
            // SAFETY: plain creation, the layouts live as long as the device.
            unsafe {
                let textures = self.dev.create_descriptor_set_layout(&info, None).must("layout");
                let sets = [self.settings_layout, textures];
                let each = [vk::PushConstantRange {
                    stage_flags: vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT,
                    offset: 0,
                    size: EACH,
                }];
                let info = vk::PipelineLayoutCreateInfo::default().set_layouts(&sets).push_constant_ranges(&each);
                Layout { pipe: self.dev.create_pipeline_layout(&info, None).must("layout"), textures }
            }
        });
        (l.pipe, l.textures)
    }
    pub fn module(&self, code: &[u8]) -> Res<vk::ShaderModule> {
        let words = ash::util::read_spv(&mut std::io::Cursor::new(code)).map_err(|e| e.to_string())?;
        // SAFETY: the code was compiled for Vulkan 1.0 by the recompiler.
        unsafe { self.dev.create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&words), None) }
            .map_err(text("shader"))
    }
    fn pipeline(&self, p: &Program, kind: Kind, s: State) -> vk::Pipeline {
        if let Some(p) = self.pipes.borrow().get(&(p.id, kind, s)) {
            return *p;
        }
        let halve = (!self.full_depth as u32).to_le_bytes();
        let map = [vk::SpecializationMapEntry { constant_id: 0, offset: 0, size: 4 }];
        let special = vk::SpecializationInfo::default().map_entries(&map).data(&halve);
        let stages =
            [(vk::ShaderStageFlags::VERTEX, p.vert), (vk::ShaderStageFlags::FRAGMENT, p.frag)].map(|(k, m)| {
                let i = vk::PipelineShaderStageCreateInfo::default().stage(k).module(m).name(c"main");
                if k == vk::ShaderStageFlags::VERTEX {
                    i.specialization_info(&special)
                } else {
                    i
                }
            });
        let (mut binds, mut attrs) = (vec![], vec![]);
        let per = |binding, stride, rate| vk::VertexInputBindingDescription { binding, stride, input_rate: rate };
        let at = |location, binding, format, offset| vk::VertexInputAttributeDescription {
            location,
            binding,
            format,
            offset,
        };
        use vk::Format as F;
        let (f2, f3, f4) = (F::R32G32_SFLOAT, F::R32G32B32_SFLOAT, F::R32G32B32A32_SFLOAT);
        let (vertex, instance) = (vk::VertexInputRate::VERTEX, vk::VertexInputRate::INSTANCE);
        match s.input {
            Input::None => {}
            Input::Mesh => {
                for (i, (f, n)) in [f3, f3, f4, f4, f2, f2].into_iter().zip(STRIDES).enumerate() {
                    binds.push(per(i as u32, n, vertex));
                    attrs.push(at(i as u32, i as u32, f, 0));
                }
                binds.push(per(STREAMS as u32, INSTANCE, instance));
                attrs.extend((0..6).map(|i| at(6 + i, STREAMS as u32, f4, i * 16)));
            }
            Input::Flat => {
                binds.push(per(0, 32, vertex));
                attrs.extend([at(0, 0, f2, 0), at(1, 0, f2, 8), at(2, 0, f4, 16)]);
            }
            Input::Menu => {
                binds.push(per(0, 20, vertex));
                attrs.extend([at(0, 0, f2, 0), at(1, 0, f2, 8), at(2, 0, F::R8G8B8A8_UNORM, 16)]);
            }
        }
        let input = vk::PipelineVertexInputStateCreateInfo::default()
            .vertex_binding_descriptions(&binds)
            .vertex_attribute_descriptions(&attrs);
        let shape = vk::PipelineInputAssemblyStateCreateInfo::default().topology(match (s.lines, s.strip) {
            (true, _) => vk::PrimitiveTopology::LINE_LIST,
            (_, true) => vk::PrimitiveTopology::TRIANGLE_STRIP,
            _ => vk::PrimitiveTopology::TRIANGLE_LIST,
        });
        let mut clip = vk::PipelineViewportDepthClipControlCreateInfoEXT::default().negative_one_to_one(true);
        let mut view = vk::PipelineViewportStateCreateInfo::default().viewport_count(1).scissor_count(1);
        if self.full_depth {
            view = view.push_next(&mut clip);
        }
        let raster = vk::PipelineRasterizationStateCreateInfo::default()
            .line_width(1.0)
            .cull_mode(match s.cull {
                Cull::Off => vk::CullModeFlags::NONE,
                Cull::Front => vk::CullModeFlags::FRONT,
                Cull::Back => vk::CullModeFlags::BACK,
            })
            .front_face(vk::FrontFace::CLOCKWISE);
        let single =
            vk::PipelineMultisampleStateCreateInfo::default().rasterization_samples(vk::SampleCountFlags::TYPE_1);
        let mark = s.stencil.map_or(Default::default(), |(differs, leave)| vk::StencilOpState {
            pass_op: if leave { vk::StencilOp::REPLACE } else { vk::StencilOp::KEEP },
            compare_op: if differs { vk::CompareOp::NOT_EQUAL } else { vk::CompareOp::ALWAYS },
            compare_mask: 0xFF,
            write_mask: 0xFF,
            ..Default::default()
        });
        let depth = vk::PipelineDepthStencilStateCreateInfo::default()
            .depth_test_enable(s.depth)
            .depth_write_enable(s.write)
            .depth_compare_op(if s.or_equal { vk::CompareOp::GREATER_OR_EQUAL } else { vk::CompareOp::GREATER })
            .stencil_test_enable(s.stencil.is_some())
            .front(mark)
            .back(mark);
        use vk::BlendFactor as B;
        let (from, to, from_a, to_a) = match s.blend {
            Blend::Off => (B::ONE, B::ZERO, B::ONE, B::ZERO),
            Blend::Mix => (B::SRC_ALPHA, B::ONE_MINUS_SRC_ALPHA, B::ONE, B::ONE_MINUS_SRC_ALPHA),
            Blend::Add => (B::SRC_ALPHA, B::ONE, B::SRC_ALPHA, B::ONE),
            Blend::Multiply => (B::DST_COLOR, B::ZERO, B::DST_COLOR, B::ZERO),
        };
        let blend = [vk::PipelineColorBlendAttachmentState {
            blend_enable: (s.blend != Blend::Off) as u32,
            src_color_blend_factor: from,
            dst_color_blend_factor: to,
            src_alpha_blend_factor: from_a,
            dst_alpha_blend_factor: to_a,
            color_write_mask: if s.color { vk::ColorComponentFlags::RGBA } else { Default::default() },
            ..Default::default()
        }];
        let blend = vk::PipelineColorBlendStateCreateInfo::default().attachments(if kind == Kind::Shadow {
            &[]
        } else {
            &blend
        });
        let dynamic = [vk::DynamicState::VIEWPORT, vk::DynamicState::SCISSOR, vk::DynamicState::STENCIL_REFERENCE];
        let dynamic = vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&dynamic);
        let info = vk::GraphicsPipelineCreateInfo::default()
            .stages(&stages)
            .vertex_input_state(&input)
            .input_assembly_state(&shape)
            .viewport_state(&view)
            .rasterization_state(&raster)
            .multisample_state(&single)
            .depth_stencil_state(&depth)
            .color_blend_state(&blend)
            .dynamic_state(&dynamic)
            .layout(self.layout(p.textures).0)
            .render_pass(self.passes.all[kind as usize][0]);
        // SAFETY: the modules, layout and pass live as long as the device.
        let pipe = unsafe { self.dev.create_graphics_pipelines(vk::PipelineCache::null(), &[info], None) }
            .map_err(|e| e.1)
            .must("pipeline")[0];
        self.pipes.borrow_mut().insert((p.id, kind, s), pipe);
        pipe
    }
    /// The textures for the next draws, in the order the shader numbers them.
    pub fn textures(&self, list: &[(Texture, Sampler)]) {
        let s = self.open();
        let set = s.known.borrow().get(list).copied();
        let set = set.unwrap_or_else(|| {
            let m = self.images.borrow();
            let l = [self.layout(list.len()).1];
            let info = vk::DescriptorSetAllocateInfo::default().descriptor_pool(s.sets).set_layouts(&l);
            let i: Vec<_> = list
                .iter()
                .map(|(t, k)| {
                    [vk::DescriptorImageInfo {
                        sampler: self.samplers[*k as usize],
                        image_view: m[&t.0].view,
                        image_layout: vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
                    }]
                })
                .collect();
            // SAFETY: the set is new, so no command uses it yet.
            let set = unsafe {
                let set = self.dev.allocate_descriptor_sets(&info).must("textures")[0];
                let w: Vec<_> = i
                    .iter()
                    .enumerate()
                    .map(|(n, i)| {
                        vk::WriteDescriptorSet::default()
                            .dst_set(set)
                            .dst_binding(n as u32)
                            .descriptor_type(vk::DescriptorType::COMBINED_IMAGE_SAMPLER)
                            .image_info(i)
                    })
                    .collect();
                self.dev.update_descriptor_sets(&w, &[]);
                set
            };
            s.known.borrow_mut().insert(list.to_vec(), set);
            set
        });
        self.bound.borrow_mut().wanted = (set, list.len());
    }
    /// Binds everything the next draw needs. False outside a pass.
    fn ready(&self, p: &Program, state: State, mark: u32, each: &[u8]) -> bool {
        let Some((kind, ..)) = self.bound.borrow().pass else { return false };
        let pipe = self.pipeline(p, kind, state);
        let layout = self.layout(p.textures).0;
        let frame = self.bound.borrow().frame;
        let settings = (p.size > 0).then(|| {
            let (at, old) = p.sent.get();
            match at {
                Some(s) if old == frame && !p.dirty.get() => s,
                _ => {
                    let d = p.data.borrow();
                    let s = self.room(d.len() as u64, self.align, |to| to.copy_from_slice(&d));
                    p.sent.set((Some(s), frame));
                    p.dirty.set(false);
                    s
                }
            }
        });
        let cmd = self.open().draw;
        let mut b = self.bound.borrow_mut();
        let graphics = vk::PipelineBindPoint::GRAPHICS;
        // SAFETY: recording inside a pass, with layouts that match the pipeline's.
        unsafe {
            if b.pipe != pipe {
                b.pipe = pipe;
                self.dev.cmd_bind_pipeline(cmd, graphics, pipe);
            }
            if let Some(s) = settings {
                let now = (s.settings, s.at as u32);
                if b.settings != now {
                    b.settings = now;
                    self.dev.cmd_bind_descriptor_sets(cmd, graphics, layout, 0, &[now.0], &[now.1]);
                }
            }
            if p.textures > 0 && b.textures != b.wanted.0 {
                debug_assert_eq!(b.wanted.1, p.textures);
                b.textures = b.wanted.0;
                self.dev.cmd_bind_descriptor_sets(cmd, graphics, layout, 1, &[b.textures], &[]);
            }
            if state.stencil.is_some() && b.mark != mark {
                b.mark = mark;
                self.dev.cmd_set_stencil_reference(cmd, vk::StencilFaceFlags::FRONT_AND_BACK, mark);
            }
            if !each.is_empty() {
                let stages = vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT;
                self.dev.cmd_push_constants(cmd, layout, stages, 0, each);
            }
        }
        true
    }
    fn vertices(&self, l: &[(vk::Buffer, u64)]) {
        let cmd = self.open().draw;
        let mut b = self.bound.borrow_mut();
        if b.vertices[..l.len()] != *l {
            b.vertices[..l.len()].copy_from_slice(l);
            let (v, at): (Vec<_>, Vec<_>) = l.iter().copied().unzip();
            // SAFETY: recording.
            unsafe { self.dev.cmd_bind_vertex_buffers(cmd, 0, &v, &at) };
        }
    }
    fn indices(&self, i: (vk::Buffer, u64, vk::IndexType)) {
        let cmd = self.open().draw;
        let mut b = self.bound.borrow_mut();
        if b.index != i {
            b.index = i;
            // SAFETY: recording.
            unsafe { self.dev.cmd_bind_index_buffer(cmd, i.0, i.1, i.2) };
        }
    }
    /// Draws `count` vertices that the shader makes up itself.
    pub fn draw(&self, p: &Program, s: State, each: &[u8], count: u32) {
        if self.ready(p, s, 0, each) {
            // SAFETY: everything is bound.
            unsafe { self.dev.cmd_draw(self.open().draw, count, 1, 0, 0) };
        }
    }
    /// Draws part of a mesh, `many` times with per-instance data if there is some.
    pub fn draw_mesh(
        &self,
        (p, s, mark, each): (&Program, State, u32, &[u8]),
        m: Mesh,
        (first, count): (u32, u32),
        many: Option<(Buffer, u32)>,
    ) {
        if !self.ready(p, s, mark, each) {
            return;
        }
        let (all, bufs) = (self.meshes.borrow(), self.buffers.borrow());
        let Some(d) = all.get(&m.0) else { return };
        let (own, n) = many.unwrap_or((self.zeros.get().unwrap(), 1));
        let b = d.data.buffer;
        let a = d.at;
        self.vertices(&[(b, a[0]), (b, a[1]), (b, a[2]), (b, a[3]), (b, a[4]), (b, a[5]), (bufs[&own.0].buffer, 0)]);
        self.indices((b, d.index, vk::IndexType::UINT32));
        // SAFETY: the mesh holds the indices it was made with.
        unsafe { self.dev.cmd_draw_indexed(self.open().draw, count, n, first, 0, 0) };
    }
    /// Draws a strip of four out of vertices written as separate streams, `n` of each.
    pub fn draw_quad(&self, (p, s, mark, each): (&Program, State, u32, &[u8]), v: Slice, n: u32, first: u32) {
        if !self.ready(p, s, mark, each) {
            return;
        }
        let zeros = self.buffers.borrow()[&self.zeros.get().unwrap().0].buffer;
        let mut l = [(v.buffer, v.at); STREAMS + 1];
        for i in 1..STREAMS {
            l[i].1 = l[i - 1].1 + STRIDES[i - 1] as u64 * n as u64;
        }
        l[STREAMS] = (zeros, 0);
        self.vertices(&l);
        // SAFETY: everything is bound.
        unsafe { self.dev.cmd_draw(self.open().draw, 4, 1, first, 0) };
    }
    /// Draws triangles out of streamed vertices and indices.
    pub fn draw_stream(
        &self,
        (p, s, each): (&Program, State, &[u8]),
        v: Slice,
        (i, small): (Slice, bool),
        (first, count, base): (u32, u32, i32),
    ) {
        if !self.ready(p, s, 0, each) {
            return;
        }
        self.vertices(&[(v.buffer, v.at)]);
        self.indices((i.buffer, i.at, if small { vk::IndexType::UINT16 } else { vk::IndexType::UINT32 }));
        // SAFETY: everything is bound.
        unsafe { self.dev.cmd_draw_indexed(self.open().draw, count, 1, first, base, 0) };
    }

    // Window

    fn swapchain(&self, w: u32, h: u32, wait: bool, old: Option<Swap>) -> Res<Option<Swap>> {
        let (f, p, s) = (&self.surface_fn, self.phys, self.surface.get());
        // SAFETY: the device is idle before the old images go, and the surface is alive until `close`.
        unsafe {
            let _ = self.dev.device_wait_idle();
            let caps = f.get_physical_device_surface_capabilities(p, s).map_err(text("window"))?;
            let extent = if caps.current_extent.width != u32::MAX {
                caps.current_extent
            } else {
                vk::Extent2D {
                    width: w.clamp(caps.min_image_extent.width, caps.max_image_extent.width),
                    height: h.clamp(caps.min_image_extent.height, caps.max_image_extent.height),
                }
            };
            let chain = old.as_ref().map_or(vk::SwapchainKHR::null(), |o| o.chain);
            let new = if extent.width == 0 || extent.height == 0 {
                Ok(None)
            } else {
                let modes = f.get_physical_device_surface_present_modes(p, s).map_err(text("window"))?;
                let mode = if wait {
                    vk::PresentModeKHR::FIFO
                } else {
                    [vk::PresentModeKHR::MAILBOX, vk::PresentModeKHR::IMMEDIATE]
                        .into_iter()
                        .find(|m| modes.contains(m))
                        .unwrap_or(vk::PresentModeKHR::FIFO)
                };
                let most = if caps.max_image_count == 0 { u32::MAX } else { caps.max_image_count };
                let readable = caps.supported_usage_flags.contains(vk::ImageUsageFlags::TRANSFER_SRC);
                let mut usage = vk::ImageUsageFlags::COLOR_ATTACHMENT;
                if readable {
                    usage |= vk::ImageUsageFlags::TRANSFER_SRC;
                }
                let alpha = [
                    vk::CompositeAlphaFlagsKHR::OPAQUE,
                    vk::CompositeAlphaFlagsKHR::INHERIT,
                    vk::CompositeAlphaFlagsKHR::PRE_MULTIPLIED,
                    vk::CompositeAlphaFlagsKHR::POST_MULTIPLIED,
                ];
                let info = vk::SwapchainCreateInfoKHR::default()
                    .surface(s)
                    .min_image_count((caps.min_image_count + 1).max(3).min(most))
                    .image_format(self.window_format.format)
                    .image_color_space(self.window_format.color_space)
                    .image_extent(extent)
                    .image_array_layers(1)
                    .image_usage(usage)
                    .pre_transform(caps.current_transform)
                    .composite_alpha(
                        alpha.into_iter().find(|a| caps.supported_composite_alpha.contains(*a)).unwrap_or(alpha[0]),
                    )
                    .present_mode(mode)
                    .clipped(true)
                    .old_swapchain(chain);
                let chain = self.swap_fn.create_swapchain(&info, None).map_err(text("window images"))?;
                let images = self.swap_fn.get_swapchain_images(chain).map_err(text("window images"))?;
                let views = images
                    .into_iter()
                    .map(|i| {
                        let info = vk::ImageViewCreateInfo::default()
                            .image(i)
                            .view_type(vk::ImageViewType::TYPE_2D)
                            .format(self.window_format.format)
                            .subresource_range(color_range());
                        let v = self.dev.create_image_view(&info, None).map_err(text("window images"))?;
                        let b = self.frame_for(Kind::Window, &[v], extent.width, extent.height);
                        let s = self.dev.create_semaphore(&Default::default(), None).map_err(text("semaphore"))?;
                        Ok((i, v, b, s))
                    })
                    .collect::<Res<Vec<_>>>()?;
                Ok(Some(Swap { chain, views, extent, asked: (w, h), wait, readable, now: None, stale: false }))
            };
            if let Some(o) = old {
                self.drop_swap(o);
            }
            new
        }
    }
    unsafe fn drop_swap(&self, o: Swap) {
        for (_, v, f, s) in o.views {
            self.dev.destroy_framebuffer(f, None);
            self.dev.destroy_image_view(v, None);
            self.dev.destroy_semaphore(s, None);
        }
        self.swap_fn.destroy_swapchain(o.chain, None);
    }
    /// Draws go to the window from here on. False when it cannot be drawn to, as while it is minimized.
    pub fn begin_window(&self, w: i32, h: i32, wait: bool) -> bool {
        let s = self.open();
        let (w, h) = (w.max(1) as u32, h.max(1) as u32);
        let mut swap = self.swap.borrow_mut();
        for _ in 0..3 {
            if swap.as_ref().is_none_or(|s| s.stale || s.asked != (w, h) || s.wait != wait) {
                let old = swap.take();
                *swap = self.swapchain(w, h, wait, old).unwrap_or_else(|e| {
                    crate::err(&e);
                    None
                });
            }
            let Some(c) = swap.as_mut() else { return false };
            // SAFETY: the slot's semaphore is free, since its last frame is done.
            match unsafe { self.swap_fn.acquire_next_image(c.chain, u64::MAX, s.acquired, vk::Fence::null()) } {
                Ok((i, late)) => {
                    c.now = Some(i);
                    c.stale = late;
                    let (fb, e) = (c.views[i as usize].2, c.extent);
                    drop(swap);
                    self.pass(fb, Kind::Window, e.width, e.height, Some([0.0, 0.0, 0.0, 1.0]));
                    self.viewport(0, 0, w as i32, h as i32);
                    return true;
                }
                Err(vk::Result::ERROR_OUT_OF_DATE_KHR) => c.stale = true,
                Err(e) => {
                    crate::err(&format!("Vulkan: window: {e}"));
                    return false;
                }
            }
        }
        false
    }
    /// Shows what was drawn to the window. `look` also returns its pixels, as RGBA.
    pub fn finish(&self, look: bool) -> Option<(usize, usize, Vec<u8>)> {
        let s = self.open();
        self.end();
        let mut swap = self.swap.borrow_mut();
        let Some((c, i)) = swap.as_mut().and_then(|c| c.now.take().map(|i| (c, i))) else {
            self.submit(None, None);
            return None;
        };
        let (image, _, _, drawn) = c.views[i as usize];
        let send = || self.submit(Some(s.acquired), Some(drawn));
        let mut px = None;
        if look && c.readable {
            let (w, h) = (c.extent.width, c.extent.height);
            let mut p = self.fetch(image, vk::ImageLayout::PRESENT_SRC_KHR, w, h, send);
            if self.window_format.format == vk::Format::B8G8R8A8_UNORM {
                p.chunks_exact_mut(4).for_each(|c| c.swap(0, 2));
            }
            px = Some((w as usize, h as usize, p));
        } else {
            send();
        }
        let (wait, chains, at) = ([drawn], [c.chain], [i]);
        let info = vk::PresentInfoKHR::default().wait_semaphores(&wait).swapchains(&chains).image_indices(&at);
        // SAFETY: the image was acquired, and the submit above signals the semaphore.
        match unsafe { self.swap_fn.queue_present(self.queue, &info) } {
            Ok(late) => c.stale |= late,
            Err(vk::Result::ERROR_OUT_OF_DATE_KHR) => c.stale = true,
            Err(e) => crate::err(&format!("Vulkan: showing the picture: {e}")),
        }
        px
    }
    /// Lets go of the window, which has to outlive its surface.
    pub fn close(&self) {
        let (swap, surface) = (self.swap.borrow_mut().take(), self.surface.replace(vk::SurfaceKHR::null()));
        if surface != vk::SurfaceKHR::null() {
            // SAFETY: the device is idle, and nothing draws to the window after this.
            unsafe {
                let _ = self.dev.device_wait_idle();
                if let Some(s) = swap {
                    self.drop_swap(s);
                }
                self.surface_fn.destroy_surface(surface, None);
            }
        }
    }
}
impl Bound {
    fn new() -> Self {
        Self {
            open: false,
            frame: 0,
            pass: None,
            pipe: vk::Pipeline::null(),
            settings: Default::default(),
            textures: vk::DescriptorSet::null(),
            wanted: (vk::DescriptorSet::null(), 0),
            vertices: [(vk::Buffer::null(), 0); STREAMS + 1],
            index: (vk::Buffer::null(), 0, vk::IndexType::UINT32),
            scissor: Default::default(),
            mark: u32::MAX,
        }
    }
}

fn render_pass(
    dev: &ash::Device,
    kind: Kind,
    clear: bool,
    window: vk::Format,
    depth: vk::Format,
) -> Res<vk::RenderPass> {
    use vk::{AccessFlags as A, ImageLayout as L, PipelineStageFlags as P};
    let load = if clear { vk::AttachmentLoadOp::CLEAR } else { vk::AttachmentLoadOp::LOAD };
    let part = |format, last, before| vk::AttachmentDescription {
        format,
        samples: vk::SampleCountFlags::TYPE_1,
        load_op: load,
        store_op: vk::AttachmentStoreOp::STORE,
        stencil_load_op: load,
        stencil_store_op: vk::AttachmentStoreOp::STORE,
        initial_layout: if clear { L::UNDEFINED } else { before },
        final_layout: last,
        ..Default::default()
    };
    let attached = L::DEPTH_STENCIL_ATTACHMENT_OPTIMAL;
    let read = L::SHADER_READ_ONLY_OPTIMAL;
    let all = match kind {
        Kind::Shadow => vec![part(vk::Format::D16_UNORM, read, read)],
        Kind::Window => vec![part(window, L::PRESENT_SRC_KHR, L::PRESENT_SRC_KHR)],
        k => vec![part(Gpu::color_format(k == Kind::Opaque), read, read), part(depth, attached, attached)],
    };
    let color = [vk::AttachmentReference { attachment: 0, layout: L::COLOR_ATTACHMENT_OPTIMAL }];
    let deep = vk::AttachmentReference { attachment: all.len() as u32 - 1, layout: attached };
    let mut sub = vk::SubpassDescription::default().pipeline_bind_point(vk::PipelineBindPoint::GRAPHICS);
    if kind != Kind::Shadow {
        sub = sub.color_attachments(&color);
    }
    if kind != Kind::Window {
        sub = sub.depth_stencil_attachment(&deep);
    }
    let sub = [sub];
    let tests = P::EARLY_FRAGMENT_TESTS | P::LATE_FRAGMENT_TESTS;
    let writes = A::COLOR_ATTACHMENT_WRITE | A::DEPTH_STENCIL_ATTACHMENT_WRITE;
    let drawn = P::COLOR_ATTACHMENT_OUTPUT | tests;
    let waits = [
        vk::SubpassDependency {
            src_subpass: vk::SUBPASS_EXTERNAL,
            dst_subpass: 0,
            src_stage_mask: drawn | P::FRAGMENT_SHADER,
            dst_stage_mask: drawn,
            src_access_mask: writes,
            dst_access_mask: writes | A::COLOR_ATTACHMENT_READ | A::DEPTH_STENCIL_ATTACHMENT_READ,
            ..Default::default()
        },
        vk::SubpassDependency {
            src_subpass: 0,
            dst_subpass: vk::SUBPASS_EXTERNAL,
            src_stage_mask: drawn,
            dst_stage_mask: P::FRAGMENT_SHADER | P::TRANSFER,
            src_access_mask: writes,
            dst_access_mask: A::SHADER_READ | A::TRANSFER_READ,
            ..Default::default()
        },
    ];
    let info = vk::RenderPassCreateInfo::default().attachments(&all).subpasses(&sub).dependencies(&waits);
    // SAFETY: plain creation.
    unsafe { dev.create_render_pass(&info, None) }.map_err(text("pass"))
}
fn sampler(dev: &ash::Device, i: u8) -> Res<vk::Sampler> {
    let compare = i == COMPARE;
    let (linear, mips, repeat) = (i & 1 != 0 || compare, i & 2 != 0, i & 4 != 0);
    let f = if linear { vk::Filter::LINEAR } else { vk::Filter::NEAREST };
    let a = if repeat { vk::SamplerAddressMode::REPEAT } else { vk::SamplerAddressMode::CLAMP_TO_EDGE };
    let info = vk::SamplerCreateInfo::default()
        .mag_filter(f)
        .min_filter(f)
        .mipmap_mode(if mips { vk::SamplerMipmapMode::LINEAR } else { vk::SamplerMipmapMode::NEAREST })
        .address_mode_u(a)
        .address_mode_v(a)
        .address_mode_w(a)
        .max_lod(if mips { vk::LOD_CLAMP_NONE } else { 0.0 })
        .compare_enable(compare)
        .compare_op(vk::CompareOp::GREATER);
    // SAFETY: plain creation.
    unsafe { dev.create_sampler(&info, None) }.map_err(text("sampler"))
}
fn slot(dev: &ash::Device, family: u32) -> Res<Slot> {
    // SAFETY: plain creation.
    unsafe {
        let info = vk::CommandPoolCreateInfo::default()
            .flags(vk::CommandPoolCreateFlags::TRANSIENT)
            .queue_family_index(family);
        let pool = dev.create_command_pool(&info, None).map_err(text("commands"))?;
        let info = vk::CommandBufferAllocateInfo::default().command_pool(pool).command_buffer_count(2);
        let c = dev.allocate_command_buffers(&info).map_err(text("commands"))?;
        let size = [vk::DescriptorPoolSize { ty: vk::DescriptorType::COMBINED_IMAGE_SAMPLER, descriptor_count: 32768 }];
        let info = vk::DescriptorPoolCreateInfo::default().max_sets(4096).pool_sizes(&size);
        let ready = vk::FenceCreateInfo::default().flags(vk::FenceCreateFlags::SIGNALED);
        Ok(Slot {
            pool,
            draw: c[0],
            upload: c[1],
            done: dev.create_fence(&ready, None).map_err(text("fence"))?,
            acquired: dev.create_semaphore(&Default::default(), None).map_err(text("semaphore"))?,
            chunks: Default::default(),
            at: Cell::new(0),
            trash: Default::default(),
            sets: dev.create_descriptor_pool(&info, None).map_err(text("pool"))?,
            known: Default::default(),
        })
    }
}
