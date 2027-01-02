//! Shaders ready to draw with: compiled stages, and the settings they read.
use super::gpu::{Gpu, Slice};
use ash::vk;
pub use pc_shaders::{Modes, LIGHTS, PLAIN, STANDARD};
use rustc_hash::FxHashMap;
use std::cell::{Cell, RefCell};

#[derive(Clone, Debug)]
pub enum Val {
    F(Vec<f32>),
    I(i32),
}
/// A setting the shader file declares, which materials may change.
pub struct Uniform {
    pub default: Val,
}
pub struct Sampler {
    pub name: String,
    pub linear: bool,
    pub mips: bool,
    pub repeat: bool,
    pub special: u8,
}
pub struct Program {
    pub id: u32,
    pub vert: vk::ShaderModule,
    pub frag: vk::ShaderModule,
    /// How many textures it reads, its own among them.
    pub textures: usize,
    pub uniforms: FxHashMap<String, Uniform>,
    pub samplers: Vec<Sampler>,
    pub modes: Modes,
    /// The run of draws and the material whose settings the program holds.
    pub pass: Cell<u64>,
    pub mat: Cell<u64>,
    pub lit: RefCell<Option<std::rc::Rc<Vec<u64>>>>,
    fields: FxHashMap<String, pc_shaders::Field>,
    /// The settings as the card reads them, and where the last copy for it went.
    pub data: RefCell<Vec<u8>>,
    pub size: usize,
    pub dirty: Cell<bool>,
    pub sent: Cell<(Option<Slice>, u64)>,
}
impl Program {
    /// Changes a setting made of numbers. Names the shader does not have are ignored.
    pub fn f(&self, n: &str, v: &[f32]) {
        let Some(f) = self.fields.get(n) else { return };
        let mut d = self.data.borrow_mut();
        for (k, c) in v.chunks(f.comps).take(f.count.max(1)).enumerate() {
            let at = f.offset + k * f.stride;
            self.put(&mut d, at, super::bytes(c));
        }
    }
    /// Changes a whole number or a switch.
    pub fn i(&self, n: &str, v: i32) {
        if let Some(f) = self.fields.get(n) {
            self.put(&mut self.data.borrow_mut(), f.offset, &v.to_le_bytes());
        }
    }
    fn put(&self, d: &mut [u8], at: usize, b: &[u8]) {
        let to = &mut d[at..at + b.len()];
        if to != b {
            to.copy_from_slice(b);
            self.dirty.set(true);
        }
    }
    pub fn has(&self, n: &str) -> bool {
        self.fields.contains_key(n)
    }
}

/// Shader stages by the key of their source, as the recompiler wrote them.
pub type Compiled = &'static [(u64, &'static [u8], &'static [u8])];

pub fn build(gpu: &Gpu, code: &str, all: Compiled, id: u32) -> Result<Program, String> {
    let s = pc_shaders::parse(code);
    let block = pc_shaders::block(&s);
    let key = pc_shaders::key(&pc_shaders::glsl(&s, &block));
    let c = all.iter().find(|c| c.0 == key).ok_or("it was not compiled with the game")?;
    let (mut uniforms, mut samplers) = (FxHashMap::default(), vec![]);
    for u in &s.uniforms {
        if u.ty.starts_with("sampler") {
            let h = |k: &str| u.hint.contains(k);
            samplers.push(Sampler {
                name: u.name.clone(),
                linear: !h("filter_nearest"),
                mips: h("mipmap") || !h("filter_"),
                repeat: !h("repeat_disable"),
                special: if h("hint_screen_texture") {
                    1
                } else if h("hint_depth_texture") {
                    2
                } else {
                    0
                },
            });
            continue;
        }
        let n = block.fields.iter().find(|f| f.name == u.name).map_or(1, |f| f.comps);
        let v = u.default.as_ref().and_then(|d| pc_shaders::numbers(d, n)).unwrap_or(vec![0.0; n]);
        let default = if matches!(u.ty.as_str(), "int" | "bool" | "uint") { Val::I(v[0] as i32) } else { Val::F(v) };
        uniforms.insert(u.name.clone(), Uniform { default });
    }
    let p = Program {
        id,
        vert: gpu.module(c.1)?,
        frag: gpu.module(c.2)?,
        textures: pc_shaders::own_textures(&s.kind) + samplers.len(),
        uniforms,
        samplers,
        modes: s.modes,
        pass: Default::default(),
        mat: Default::default(),
        lit: Default::default(),
        size: block.size,
        data: RefCell::new(vec![0; block.size]),
        fields: block.fields.into_iter().map(|f| (f.name.clone(), f)).collect(),
        dirty: Cell::new(true),
        sent: Default::default(),
    };
    p.f("u_px", &[1.0]);
    Ok(p)
}
