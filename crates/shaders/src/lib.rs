//! Translates the game's shader files to GLSL for Vulkan. The recompiler turns the result into SPIR-V, and the game
//! works out the same translation to know where each setting lives in a shader's uniform block.
/// Fixed-function state requested by a shader.
#[derive(Clone, Copy, Debug)]
pub struct Modes {
    pub unshaded: bool,
    pub cull: u8,
    pub blend: u8,
    pub depth_draw: u8,
    pub depth_test: bool,
    pub diffuse: i32,
    pub specular: i32,
    pub alpha: bool,
    pub scissor: bool,
    pub screen: bool,
    pub stencil: Option<(bool, bool, bool, i32)>,
    pub shadows: bool,
    /// Neither moves vertices nor discards pixels.
    pub fixed: bool,
}
impl Default for Modes {
    fn default() -> Self {
        Self {
            unshaded: false,
            cull: 0,
            blend: 0,
            depth_draw: 0,
            depth_test: true,
            // Lambert, which a shader gets unless it names another mode.
            diffuse: 1,
            specular: 0,
            alpha: false,
            scissor: false,
            screen: false,
            stencil: None,
            shadows: true,
            fixed: false,
        }
    }
}
fn strip(s: &str) -> String {
    let mut o = String::new();
    let b: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < b.len() {
        if b[i] == '/' && b.get(i + 1) == Some(&'/') {
            while i < b.len() && b[i] != '\n' {
                i += 1;
            }
        } else if b[i] == '/' && b.get(i + 1) == Some(&'*') {
            i += 2;
            while i + 1 < b.len() && !(b[i] == '*' && b[i + 1] == '/') {
                i += 1;
            }
            i += 2;
        } else {
            o.push(b[i]);
            i += 1;
        }
    }
    o
}
/// Cuts `void name() { ... }` out of the source and returns its body.
fn take(src: &mut String, n: &str) -> Option<String> {
    let r = fancy_regex::Regex::new(&format!(r"void\s+{n}\s*\(\s*\)\s*\{{")).unwrap();
    let m = r.find(src).ok()??;
    let (s, b) = (m.start(), m.end());
    let mut d = 1;
    let e = src[b..]
        .char_indices()
        .find(|(_, c)| {
            match c {
                '{' => d += 1,
                '}' => d -= 1,
                _ => {}
            }
            d == 0
        })?
        .0
        + b;
    let body = src[b..e].to_string();
    src.replace_range(s..=e, "");
    Some(body)
}
pub struct Decl {
    pub ty: String,
    pub name: String,
    pub hint: String,
    pub default: Option<String>,
    array: String,
}

pub struct Source {
    pub kind: String,
    body: String,
    vertex: String,
    fragment: String,
    pub uniforms: Vec<Decl>,
    varyings: Vec<(String, String)>,
    pub modes: Modes,
}
pub fn parse(code: &str) -> Source {
    let mut s = strip(code);
    let re = |p: &str| fancy_regex::Regex::new(p).unwrap();
    let mut kind = String::new();
    let mut modes = Modes::default();
    for st in s.split(';').map(str::trim) {
        if let Some(k) = st.strip_prefix("shader_type") {
            kind = k.trim().into();
        }
        if let Some(k) = st.strip_prefix("render_mode") {
            for m in k.split(',').map(str::trim) {
                match m {
                    "unshaded" => modes.unshaded = true,
                    "cull_disabled" => modes.cull = 2,
                    "cull_front" => modes.cull = 1,
                    "blend_add" => modes.blend = 1,
                    "blend_sub" => modes.blend = 2,
                    "blend_mul" => modes.blend = 3,
                    "depth_draw_always" => modes.depth_draw = 1,
                    "depth_draw_never" => modes.depth_draw = 2,
                    "depth_test_disabled" => modes.depth_test = false,
                    "diffuse_burley" => modes.diffuse = 0,
                    "diffuse_lambert" => modes.diffuse = 1,
                    "diffuse_lambert_wrap" => modes.diffuse = 2,
                    "diffuse_toon" => modes.diffuse = 3,
                    "specular_toon" => modes.specular = 1,
                    "specular_disabled" => modes.specular = 2,
                    "shadows_disabled" => modes.shadows = false,
                    _ => {}
                }
            }
        }
        if let Some(k) = st.strip_prefix("stencil_mode") {
            let p: Vec<&str> = k.split(',').map(str::trim).collect();
            modes.stencil = Some((
                p.contains(&"read"),
                p.contains(&"write"),
                p.contains(&"compare_not_equal"),
                p.last().and_then(|v| v.parse().ok()).unwrap_or(0),
            ));
        }
    }
    let mut uniforms = vec![];
    let u = re(
        r"(?:instance\s+)?uniform\s+(?:(?:lowp|mediump|highp)\s+)?(\w+)\s+(\w+)\s*(\[[^\]]*\])?\s*(?::([^=;]*))?(?:=([^;]*))?;",
    );
    for c in u.captures_iter(&s).flatten() {
        let g = |i: usize| c.get(i).map(|m| m.as_str().trim().to_string());
        uniforms.push(Decl {
            ty: g(1).unwrap(),
            name: g(2).unwrap(),
            array: g(3).unwrap_or_default(),
            hint: g(4).unwrap_or_default(),
            default: g(5),
        });
    }
    s = u.replace_all(&s, "").into_owned();
    let v = re(r"varying\s+((?:flat\s+|smooth\s+)?\w+)\s+(\w+)\s*;");
    let varyings = v.captures_iter(&s).flatten().map(|c| (c[1].to_string(), c[2].to_string())).collect();
    s = v.replace_all(&s, "").into_owned();
    s = re(r"(?:shader_type|render_mode|stencil_mode|group_uniforms)[^;]*;").replace_all(&s, "").into_owned();
    let vertex = take(&mut s, "vertex").unwrap_or_default();
    let fragment = take(&mut s, if kind == "sky" { "sky" } else { "fragment" }).unwrap_or_default();
    // Brace initializers become array constructors.
    s = re(r"(\w+)\s+(\w+)\s*\[(\d*)\]\s*=\s*\{([^}]*)\}").replace_all(&s, "$1 $2[$3] = $1[$3]($4)").into_owned();
    let fragment = re(r"(\w+)\s+(\w+)\s*\[(\d*)\]\s*=\s*\{([^}]*)\}")
        .replace_all(&fragment, "$1 $2[$3] = $1[$3]($4)")
        .into_owned();
    modes.alpha = re(r"\bALPHA\b\s*[*+\-/]?=").is_match(&fragment).unwrap_or(false);
    modes.scissor = fragment.contains("ALPHA_SCISSOR_THRESHOLD");
    modes.fixed = !modes.scissor
        && !re(r"\b(VERTEX|POSITION|MODELVIEW_MATRIX|MODELVIEW_NORMAL_MATRIX)\b\s*[.\w]*\s*[*+\-/]?=")
            .is_match(&vertex)
            .unwrap_or(false)
        && !fragment.contains("discard");
    modes.screen = uniforms.iter().any(|u| u.hint.contains("hint_screen_texture"));
    Source { kind, body: s, vertex, fragment, uniforms, varyings, modes }
}

/// Lights of each kind per object, the engine's default for this renderer.
pub const LIGHTS: usize = 8;
/// Textures a shader of each kind has before the ones it declares itself.
pub fn own_textures(kind: &str) -> usize {
    match kind {
        "canvas_item" => 2,
        "sky" | "depth" => 0,
        _ => 1,
    }
}

/// One setting in the uniform block.
#[derive(Clone, Debug)]
pub struct Field {
    pub name: String,
    pub ty: String,
    /// Numbers in one element, and bytes from one element to the next.
    pub comps: usize,
    pub stride: usize,
    pub offset: usize,
    pub count: usize,
}
#[derive(Clone, Debug, Default)]
pub struct Block {
    pub fields: Vec<Field>,
    pub size: usize,
}
impl Block {
    /// Places a setting by the std140 rules.
    fn add(&mut self, ty: &str, name: &str, count: usize) {
        let (comps, align) = match ty {
            "vec2" => (2, 8),
            "vec3" => (3, 16),
            "vec4" => (4, 16),
            "mat4" => (16, 16),
            _ => (1, 4),
        };
        let align = if count > 0 { 16 } else { align };
        let stride = if count > 0 { (comps * 4usize).next_multiple_of(16) } else { comps * 4 };
        let offset = self.size.next_multiple_of(align);
        self.size = offset + stride * count.max(1);
        self.fields.push(Field { name: name.into(), ty: ty.into(), comps, stride, offset, count });
    }
    /// `list` reads like GLSL: a type, then its names.
    fn list(&mut self, list: &str) {
        for d in list.split(';').map(str::trim).filter(|d| !d.is_empty()) {
            let (ty, names) = d.split_once(' ').unwrap();
            for n in names.split(',').map(str::trim) {
                let (n, count) =
                    n.split_once('[').map_or((n, 0), |(n, c)| (n, c.trim_end_matches(']').parse().unwrap_or(LIGHTS)));
                self.add(ty, n, count);
            }
        }
    }
    fn text(&self) -> String {
        let f: String = self
            .fields
            .iter()
            .map(|f| {
                let n = if f.count > 0 { format!("[{}]", f.count) } else { String::new() };
                format!("layout(offset={}) {} {}{n}; ", f.offset, f.ty, f.name)
            })
            .collect();
        format!("layout(std140, set=0, binding=0) uniform Settings {{ {f}}};\n")
    }
}
const EVERY: &str = "float TIME; vec2 u_view_size; float u_px";
const SPATIAL: &str = "mat4 u_facing, u_view, u_inv_view, u_proj, u_inv_proj, u_shadow[4]; \
    vec4 u_shadow_bias, u_shadow_split, u_sun_dir, u_sun_col, u_ambient, u_fog, u_fog_depth; \
    vec4 u_omni_pos[L], u_omni_col[L], u_spot_pos[L], u_spot_col[L], u_spot_dir[L], u_dir_dir[4], u_dir_col[4]; \
    vec2 u_omni_ext[L], u_spot_ext[L], u_shadow_fade; \
    float u_depth_bias, u_grow, u_vertex_rough, u_white, u_exposure, u_shadow_opacity; \
    int u_billboard, u_diffuse, u_specular, u_omni_n, u_spot_n, u_dir_n, u_tonemap, u_shadow_n; \
    bool u_keep_scale, u_vertex_lit, u_sun, u_unshaded, u_opaque, u_depth_only, u_two_sided, u_fog_on";
pub fn block(s: &Source) -> Block {
    let mut b = Block::default();
    match s.kind.as_str() {
        "blit" | "menu" => return b,
        "depth" => b.list("mat4 u_view, u_proj; float u_depth_bias"),
        "canvas_item" => b.list(&format!("{EVERY}; int u_masked")),
        "sky" => {
            b.list(&format!("{EVERY}; mat4 u_inv_view, u_inv_proj; int u_tonemap; float u_white, u_exposure, u_energy"))
        }
        _ => b.list(&format!("{EVERY}; {SPATIAL}")),
    }
    for u in s.uniforms.iter().filter(|u| !u.ty.starts_with("sampler")) {
        b.add(&u.ty, &u.name, u.array.trim_matches(['[', ']']).trim().parse().unwrap_or(0));
    }
    b.size = b.size.next_multiple_of(16);
    b
}

/// The numbers in a default such as `0.5`, `true` or `vec4(vec3(1.0), 0.5)`, filling up `n` places.
pub fn numbers(text: &str, n: usize) -> Option<Vec<f32>> {
    fn read(t: &str, out: &mut Vec<f32>) -> Option<()> {
        let t = t.trim();
        if let Some((head, rest)) = t.split_once('(') {
            let want = match head.trim() {
                "vec2" => 2,
                "vec3" => 3,
                "vec4" => 4,
                "float" | "int" | "bool" | "uint" => 1,
                _ => return None,
            };
            let (from, mut depth, mut start) = (out.len(), 0, 0);
            let rest = rest.strip_suffix(')')?;
            for (i, c) in rest.char_indices() {
                match c {
                    '(' => depth += 1,
                    ')' => depth -= 1,
                    ',' if depth == 0 => {
                        read(&rest[start..i], out)?;
                        start = i + 1;
                    }
                    _ => {}
                }
            }
            read(&rest[start..], out)?;
            if out.len() - from == 1 {
                out.resize(from + want, out[from]);
            }
            return Some(());
        }
        out.push(match t {
            "true" => 1.0,
            "false" => 0.0,
            _ => t.trim_end_matches(['f', 'u']).parse().ok()?,
        });
        Some(())
    }
    let mut v = vec![];
    read(text, &mut v)?;
    if v.len() == 1 {
        v.resize(n, v[0]);
    }
    (v.len() == n).then_some(v)
}

const COMMON: &str = "#version 450\n#define PI 3.14159265358979\n#define TAU 6.28318530717959\n#define E 2.71828182845905\n#define VIEWPORT_SIZE (u_view_size / u_px)\n#define SCREEN_PIXEL_SIZE (u_px / u_view_size)\n";
/// Set for every object.
const EACH: &str = "layout(push_constant) uniform Each { mat4 u_model; vec4 u_tint; bool u_inst, u_uneven; };\n";
/// The game's matrices put depth between -1 and 1. Vulkan keeps 0 to 1 unless the driver can be told otherwise, which
/// rounds exactly as the original does.
const DEPTH: &str = "if (HALVE) gl_Position.z = (gl_Position.z + gl_Position.w) * 0.5;";
const HALVE: &str = "layout(constant_id=0) const bool HALVE = true;\n";

fn textures(s: &Source) -> String {
    let first = own_textures(&s.kind);
    let l = s.uniforms.iter().filter(|u| u.ty.starts_with("sampler")).enumerate();
    l.map(|(i, u)| format!("layout(set=1, binding={}) uniform {} {};\n", first + i, u.ty, u.name)).collect()
}
/// What one stage hands to the next. `own` is the fixed part, written like GLSL.
fn links(s: &Source, own: &str, vert: bool) -> String {
    let way = if vert { "out" } else { "in" };
    let (mut o, mut at) = (String::new(), 0);
    let mut add = |ty: &str, n: &str| {
        let (q, t) = ty.split_once(' ').unwrap_or(("", ty));
        o += &format!("layout(location={at}) {q} {way} {t} {n};\n");
        at += if n.contains('[') { 4 } else { 1 };
    };
    for d in own.split(';').map(str::trim).filter(|d| !d.is_empty()) {
        let (ty, names) = d.split_once(' ').unwrap();
        names.split(',').for_each(|n| add(ty, n.trim()));
    }
    for (t, n) in &s.varyings {
        add(t, n);
    }
    o
}
/// Names the SPIR-V that belongs to a translation.
pub fn key(src: &(String, String)) -> u64 {
    let b = src.0.bytes().chain([0]).chain(src.1.bytes());
    b.fold(0xcbf29ce484222325, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3))
}
/// The vertex and fragment stage of a shader.
pub fn glsl(s: &Source, b: &Block) -> (String, String) {
    match s.kind.as_str() {
        "blit" => (BLIT.0.into(), BLIT.1.into()),
        "menu" => (MENU.0.into(), MENU.1.into()),
        "depth" => depth(b),
        "canvas_item" => canvas(s, b),
        "sky" => sky(s, b),
        _ => spatial(s, b),
    }
}
/// Shaders the program adds to the game's own.
pub const BUILT_IN: [&str; 5] = [STANDARD, PLAIN, "shader_type depth;", "shader_type blit;", "shader_type menu;"];

/// Draws a picture into a rectangle of the window.
const BLIT: (&str, &str) = (
    "#version 450
layout(push_constant) uniform Each { vec4 r, m; }; layout(location=0) out vec2 uv;
void main() { vec2 p = vec2(gl_VertexIndex & 1, gl_VertexIndex >> 1); uv = p; gl_Position = vec4(mix(r.xy, r.zw, p), 0.0, 1.0); }",
    "#version 450
layout(push_constant) uniform Each { vec4 r, m; }; layout(location=0) in vec2 uv; layout(location=0) out vec4 c; layout(set=1, binding=0) uniform sampler2D t;
void main() { c = vec4(texture(t, uv * m.xy + m.zw).rgb, 1.0); if (texture(t, uv * m.xy + m.zw).a < 0.5 && m.x == 1.0 && m.w < 0.0) discard; }",
);
const MENU: (&str, &str) = (
    "#version 450
layout(location=0) in vec2 p; layout(location=1) in vec2 t; layout(location=2) in vec4 c;
layout(push_constant) uniform Each { vec2 size; }; layout(location=0) out vec2 uv; layout(location=1) out vec4 col;
void main() { uv = t; col = c; gl_Position = vec4(p / size * 2.0 - 1.0, 0.0, 1.0); }",
    "#version 450
layout(location=0) in vec2 uv; layout(location=1) in vec4 col; layout(location=0) out vec4 o; layout(set=1, binding=0) uniform sampler2D t;
void main() { o = col * texture(t, uv); }",
);
/// Depth alone, for objects whose material neither moves vertices nor leaves pixels out.
fn depth(b: &Block) -> (String, String) {
    let v = format!(
        "#version 450
invariant gl_Position;
layout(location=0) in vec3 a_pos; layout(location=6) in mat4 i_xf;
{HALVE}{}{EACH}void main() {{
    mat4 MODEL_MATRIX = u_inst ? u_model * i_xf : u_model;
    mat4 MODELVIEW_MATRIX = u_view * MODEL_MATRIX;
    vec4 p = MODELVIEW_MATRIX * vec4(a_pos, 1.0);
    if (u_depth_bias != 0.0) {{ p.xyz += p.xyz * u_depth_bias / dot(p.xyz, p.xyz); }}
    gl_Position = u_proj * p;
    {DEPTH}
}}",
        b.text()
    );
    (v, "#version 450\nvoid main() {}".into())
}
const SURFACE: &str = "vec3 v_vertex, v_normal, v_tangent, v_binormal, v_opos, v_onrm; vec4 v_color, v_shadow[4]; vec2 v_uv, v_uv2; vec3 v_dl, v_sl, v_sun_dl, v_sun_sl";
const FLAT: &str = "vec2 v_uv; vec4 v_col";
fn spatial(s: &Source, b: &Block) -> (String, String) {
    let pos = s.vertex.contains("POSITION")
        && fancy_regex::Regex::new(r"\bPOSITION\b").unwrap().is_match(&s.vertex).unwrap_or(false);
    let v = format!("{COMMON}{HALVE}
invariant gl_Position;
layout(location=0) in vec3 a_pos; layout(location=1) in vec3 a_nrm; layout(location=2) in vec4 a_tan; layout(location=3) in vec4 a_col; layout(location=4) in vec2 a_uv; layout(location=5) in vec2 a_uv2;
layout(location=6) in mat4 i_xf; layout(location=10) in vec4 i_col; layout(location=11) in vec4 i_data;
{}{EACH}{}{}vec3 VERTEX, NORMAL, TANGENT, BINORMAL; vec4 COLOR, INSTANCE_CUSTOM, POSITION; vec2 UV, UV2; mat4 MODEL_MATRIX, MODELVIEW_MATRIX; mat3 MODELVIEW_NORMAL_MATRIX;
#define VIEW_MATRIX u_view
#define INV_VIEW_MATRIX u_inv_view
#define PROJECTION_MATRIX u_proj
#define INV_PROJECTION_MATRIX u_inv_proj
{}
void gd_vertex() {{{}}}
float falloff(float d, float inv, float k) {{ float n = d * inv; n *= n; n *= n; n = max(1.0 - n, 0.0); return n * n * pow(max(d, 0.0001), -k); }}
void lit(vec3 N, vec3 L, vec3 V, vec3 col) {{
    float r = u_vertex_rough, cl = max(min(dot(N, L), 1.0), 0.0);
    v_dl += col * (u_diffuse == 2 ? max(0.0, (cl + r) / ((1.0 + r) * (1.0 + r))) : cl) / PI;
    if (u_specular != 2) {{ float q = 1.2 - r, m = q * q * q * q * q * 2000.0; v_sl += col * pow(clamp(dot(N, normalize(V + L)), 0.0, 1.0), m) * (m + 2.0) / (8.0 * PI) * cl; }}
}}
void main() {{
    MODEL_MATRIX = u_inst ? u_model * i_xf : u_model;
    if (u_billboard != 0) {{
        mat4 face = mat4(u_facing[0], u_facing[1], u_facing[2], MODEL_MATRIX[3]);
        if (u_billboard == 2) {{ face[0] = vec4(normalize(cross(vec3(0.0, 1.0, 0.0), u_facing[2].xyz)), 0.0); face[1] = vec4(0.0, 1.0, 0.0, 0.0); face[2] = vec4(normalize(cross(u_facing[0].xyz, vec3(0.0, 1.0, 0.0))), 0.0); }}
        if (u_keep_scale) for (int i = 0; i < 3; i++) face[i] *= length(MODEL_MATRIX[i].xyz);
        MODELVIEW_MATRIX = VIEW_MATRIX * face;
    }}
    else MODELVIEW_MATRIX = VIEW_MATRIX * MODEL_MATRIX;
    MODELVIEW_NORMAL_MATRIX = u_billboard != 0 ? mat3(MODELVIEW_MATRIX) : mat3(u_view) * (u_uneven ? transpose(inverse(mat3(MODEL_MATRIX))) : mat3(MODEL_MATRIX));
    VERTEX = a_pos + a_nrm * u_grow; NORMAL = a_nrm; TANGENT = a_tan.xyz; BINORMAL = normalize(cross(a_nrm, a_tan.xyz) * a_tan.w); COLOR = a_col * u_tint; if (u_inst) COLOR *= i_col; INSTANCE_CUSTOM = i_data; UV = a_uv; UV2 = a_uv2;
    v_opos = a_pos; v_onrm = a_nrm;
    gd_vertex();
    vec4 p = MODELVIEW_MATRIX * vec4(VERTEX, 1.0);
    v_vertex = p.xyz; v_normal = normalize(MODELVIEW_NORMAL_MATRIX * NORMAL); v_tangent = normalize(MODELVIEW_NORMAL_MATRIX * TANGENT); v_binormal = normalize(MODELVIEW_NORMAL_MATRIX * BINORMAL); v_color = COLOR; v_uv = UV; v_uv2 = UV2;
    if (u_sun) {{
        vec3 sn = normalize(v_normal), sb = sn * (1.0 - max(0.0, dot(u_sun_dir.xyz, -sn)));
        for (int i = 0; i < 4; i++) v_shadow[i] = u_shadow[i] * vec4(v_vertex + sb * u_shadow_bias[i], 1.0);
    }}
    if (u_depth_bias != 0.0) {{ p.xyz += p.xyz * u_depth_bias / dot(p.xyz, p.xyz); }}
    v_dl = v_sl = v_sun_dl = v_sun_sl = vec3(0.0);
    if (u_vertex_lit) {{
        vec3 N = normalize(v_normal), V = -normalize(v_vertex);
        if (u_sun) {{ lit(N, u_sun_dir.xyz, V, u_sun_col.rgb); v_sun_dl = v_dl; v_sun_sl = v_sl; v_dl = v_sl = vec3(0.0); }}
        for (int i = 0; i < u_dir_n; i++) lit(N, u_dir_dir[i].xyz, V, u_dir_col[i].rgb);
        for (int i = 0; i < u_omni_n; i++) {{ vec3 r = u_omni_pos[i].xyz - v_vertex; float d = length(r); if (d * u_omni_pos[i].w >= 1.0) continue; lit(N, r / d, V, u_omni_col[i].rgb * falloff(d, u_omni_pos[i].w, u_omni_ext[i].x)); }}
        for (int i = 0; i < u_spot_n; i++) {{ vec3 r = u_spot_pos[i].xyz - v_vertex; float d = length(r); if (d * u_spot_pos[i].w >= 1.0) continue; vec3 L = r / d; float ca = u_spot_dir[i].w, sc = max(dot(-L, u_spot_dir[i].xyz), ca), rim = max(0.0001, (1.0 - sc) / (1.0 - ca)); lit(N, L, V, u_spot_col[i].rgb * falloff(d, u_spot_pos[i].w, u_spot_ext[i].x) * (1.0 - pow(rim, u_spot_ext[i].y))); }}
    }}
    gl_Position = {};
    {DEPTH}
}}", b.text(), textures(s), links(s, SURFACE, true), s.body, s.vertex, if pos { "POSITION" } else { "u_proj * p" });
    let f = format!("{COMMON}
layout(location=0) out vec4 o_color; layout(set=1, binding=0) uniform highp sampler2DShadow u_shadow_map;
{}{EACH}{}{}vec3 ALBEDO = vec3(1.0), EMISSION = vec3(0.0), NORMAL, TANGENT, BINORMAL, VERTEX, VIEW, NORMAL_MAP = vec3(0.5); vec4 COLOR; vec2 UV, UV2, SCREEN_UV; float ALPHA = 1.0, METALLIC = 0.0, ROUGHNESS = 1.0, SPECULAR = 0.5, ALPHA_SCISSOR_THRESHOLD = -1.0, NORMAL_MAP_DEPTH = 1.0, AO = 1.0; bool FRONT_FACING;
#define FRAGCOORD gl_FragCoord
#define MODEL_MATRIX u_model
#define VIEW_MATRIX u_view
#define INV_VIEW_MATRIX u_inv_view
#define PROJECTION_MATRIX u_proj
#define INV_PROJECTION_MATRIX u_inv_proj
{}
void gd_fragment() {{{}}}
vec3 to_lin(vec3 c) {{ return c * (c * (c * 0.305306011 + 0.682171111) + 0.012522878); }}
vec3 to_srgb(vec3 c) {{ return max(vec3(1.055) * pow(max(c, vec3(0.0)), vec3(0.416666667)) - vec3(0.055), vec3(0.0)); }}
vec3 filmic(vec3 c) {{ const float A = 0.88, B = 0.6, C = 0.1, D = 0.2, F = 0.3, G = 0.01; return ((c * (A * c + C * B) + D * G) / (c * (A * c + B) + D * F)) - G / F; }}
vec3 tone(vec3 c) {{ c = max(c, vec3(0.0)); if (u_tonemap == 2) return filmic(c) / filmic(vec3(u_white)); if (u_tonemap == 1) return c * (1.0 + c / (u_white * u_white)) / (1.0 + c); return c; }}
float sch(float u) {{ float m = 1.0 - u, n = m * m; return n * n * m; }}
vec3 dl = vec3(0.0), sl = vec3(0.0);
void lit(vec3 N, vec3 L, vec3 V, vec3 col, float att, vec3 f0, float spec) {{
    float r = ROUGHNESS, nl = min(dot(N, L), 1.0), cl = max(nl, 0.0), nv = max(dot(N, V), 1e-4); vec3 H = normalize(V + L); float nh = clamp(dot(N, H), 0.0, 1.0), lh = clamp(dot(L, H), 0.0, 1.0);
    if (METALLIC < 1.0) {{ float d;
        if (u_diffuse == 3) d = smoothstep(-r, max(r, 0.01), nl) / PI;
        else if (u_diffuse == 2) d = max(0.0, (nl + r) / ((1.0 + r) * (1.0 + r))) / PI;
        else if (u_diffuse == 0) {{ float fd = 2.0 * lh * lh * r - 0.5; d = (1.0 / PI) * (1.0 + fd * sch(nv)) * (1.0 + fd * sch(cl)) * cl; }}
        else d = cl / PI;
        dl += col * d * att; }}
    if (r > 0.0) {{
        if (u_specular == 1) {{ float m = (1.0 - r) * (1.0 - r); dl += col * smoothstep(m - r * 0.5, m + r * 0.5, dot(normalize(-reflect(L, N)), V)) * m * att * spec; }}
        else if (u_specular == 0) {{ float a = r * r, q = nh * a, k = a / (1.0 - nh * nh + q * q); float D = k * k / PI, G = 0.5 / mix(2.0 * cl * nv, cl + nv, a); float f90 = clamp(50.0 * f0.g, 0.0, 1.0); sl += cl * D * (f0 + (f90 - f0) * sch(lh)) * G * col * att * spec; }} }}
}}
float falloff(float d, float inv, float k) {{ float n = d * inv; n *= n; n *= n; n = max(1.0 - n, 0.0); return n * n * pow(max(d, 0.0001), -k); }}
void main() {{
    VERTEX = v_vertex; VIEW = -normalize(v_vertex); FRONT_FACING = gl_FrontFacing; NORMAL = v_normal; if (u_two_sided && !gl_FrontFacing) NORMAL = -NORMAL; TANGENT = v_tangent; BINORMAL = v_binormal; COLOR = v_color; UV = v_uv; UV2 = v_uv2; SCREEN_UV = gl_FragCoord.xy / u_view_size;
    gd_fragment();
    if (ALPHA_SCISSOR_THRESHOLD >= 0.0) {{ if (ALPHA < ALPHA_SCISSOR_THRESHOLD) discard; ALPHA = 1.0; }}
    if (u_opaque) ALPHA = 1.0;
    if (u_depth_only) {{ o_color = vec4(1.0); return; }}
    vec3 alb = to_lin(max(ALBEDO, vec3(0.0))), sun = vec3(0.0), c;
    if (u_unshaded) c = alb;
    else {{
        vec3 N = normalize(NORMAL);
        if (NORMAL_MAP != vec3(0.5)) {{ vec3 m; m.xy = NORMAL_MAP.xy * 2.0 - 1.0; m.z = sqrt(max(0.0, 1.0 - dot(m.xy, m.xy))); N = normalize(mix(NORMAL, TANGENT * m.x + BINORMAL * m.y + NORMAL * m.z, NORMAL_MAP_DEPTH)); }}
        // A tangent equal to the normal gives no direction at all. The original shows such faces unlit.
        bool lost = !(dot(N, N) > 0.5);
        vec3 f0 = mix(vec3(0.16 * SPECULAR * SPECULAR), alb, METALLIC);
        if (u_vertex_lit) {{ dl = v_dl; sl = v_sl * f0; }}
        else {{
            for (int i = 0; i < u_dir_n; i++) lit(N, u_dir_dir[i].xyz, VIEW, u_dir_col[i].rgb, 1.0, f0, u_dir_col[i].a);
            for (int i = 0; i < u_omni_n; i++) {{ vec3 r = u_omni_pos[i].xyz - VERTEX; float d = length(r); if (d * u_omni_pos[i].w >= 1.0) continue; lit(N, r / d, VIEW, u_omni_col[i].rgb, falloff(d, u_omni_pos[i].w, u_omni_ext[i].x), f0, u_omni_col[i].a); }}
            for (int i = 0; i < u_spot_n; i++) {{ vec3 r = u_spot_pos[i].xyz - VERTEX; float d = length(r); if (d * u_spot_pos[i].w >= 1.0) continue; vec3 L = r / d; float ca = u_spot_dir[i].w, sc = max(dot(-L, u_spot_dir[i].xyz), ca), rim = max(0.0001, (1.0 - sc) / (1.0 - ca)); lit(N, L, VIEW, u_spot_col[i].rgb, falloff(d, u_spot_pos[i].w, u_spot_ext[i].x) * (1.0 - pow(rim, u_spot_ext[i].y)), f0, u_spot_col[i].a); }}
        }}
        if (lost) {{ dl = vec3(0.0); sl = vec3(0.0); }}
        c = (dl * alb + u_ambient.rgb * alb * AO) * (1.0 - METALLIC) + sl + to_lin(EMISSION);
        dl = sl = vec3(0.0);
        if (u_sun) {{
            float z = -v_vertex.z, s = 1.0; vec4 q = v_shadow[0];
            if (u_shadow_n == 4) q = z < u_shadow_split.x ? v_shadow[0] : z < u_shadow_split.y ? v_shadow[1] : z < u_shadow_split.z ? v_shadow[2] : v_shadow[3];
            else if (u_shadow_n == 2 && z >= u_shadow_split.x) q = v_shadow[1];
            if (u_shadow_n == 1 || z < u_shadow_split.w) {{ float px = 1.0 / float(textureSize(u_shadow_map, 0).x); q /= q.w; s = textureLod(u_shadow_map, q.xyz, 0.0) + textureLod(u_shadow_map, q.xyz + vec3(px, 0.0, 0.0), 0.0) + textureLod(u_shadow_map, q.xyz - vec3(px, 0.0, 0.0), 0.0) + textureLod(u_shadow_map, q.xyz + vec3(0.0, px, 0.0), 0.0) + textureLod(u_shadow_map, q.xyz - vec3(0.0, px, 0.0), 0.0); s *= 1.0 / 5.0; }}
            s = mix(s, 1.0, smoothstep(u_shadow_fade.x, u_shadow_fade.y, v_vertex.z));
            if (u_vertex_lit) {{ dl = v_sun_dl * mix(1.0, s, u_shadow_opacity); sl = v_sun_sl * f0 * mix(1.0, s, u_shadow_opacity); }}
            else lit(N, u_sun_dir.xyz, VIEW, u_sun_col.rgb, mix(1.0, s, u_shadow_opacity), f0, u_sun_col.a);
            if (lost) {{ dl = vec3(0.0); sl = vec3(0.0); }}
            sun = (dl * alb * (1.0 - METALLIC) + sl) * u_exposure;
        }}
    }}
    if (u_fog_on) {{ float z = length(VERTEX), a = u_fog_depth.w > 0.5 ? pow(smoothstep(u_fog_depth.x, u_fog_depth.y, z), u_fog_depth.z) * u_fog.a : 1.0 - exp(min(0.0, -z * u_fog.a)); c = mix(c, u_fog.rgb, a); sun *= 1.0 - a; }}
    // The shadowed light joins after tone mapping, as in the engine.
    o_color = vec4(to_srgb(tone(c * u_exposure)) + (u_sun ? to_srgb(tone(sun)) : vec3(0.0)), ALPHA);
}}", b.text(), textures(s), links(s, SURFACE, false), s.body, s.fragment);
    (v, f)
}
fn canvas(s: &Source, b: &Block) -> (String, String) {
    let v = format!("{COMMON}layout(location=0) in vec2 a_pos; layout(location=1) in vec2 a_uv; layout(location=2) in vec4 a_col;\n{}{}{}vec2 VERTEX, UV; vec4 COLOR;\n{}\nvoid gd_vertex() {{{}}}\nvoid main() {{ VERTEX = a_pos; UV = a_uv; COLOR = a_col; gd_vertex(); v_uv = UV; v_col = COLOR; gl_Position = vec4(VERTEX / u_view_size * 2.0 - 1.0, 0.0, 1.0); }}", b.text(), textures(s), links(s, FLAT, true), s.body, s.vertex);
    let f = format!("{COMMON}layout(location=0) out vec4 o_color; layout(set=1, binding=0) uniform sampler2D u_tex; layout(set=1, binding=1) uniform sampler2D u_mask;\n{}{}{}vec2 UV, SCREEN_UV; vec4 COLOR;\n#define TEXTURE u_tex\n#define FRAGCOORD vec4(floor(gl_FragCoord.xy / u_px) + 0.5, gl_FragCoord.zw)\n#define TEXTURE_PIXEL_SIZE (1.0 / vec2(textureSize(u_tex, 0)))\n{}\nvoid gd_fragment() {{{}}}\nvoid main() {{ UV = v_uv; SCREEN_UV = gl_FragCoord.xy / u_view_size; COLOR = v_col * texture(u_tex, v_uv); gd_fragment(); if (u_masked == 1) COLOR.a *= texture(u_mask, SCREEN_UV).a; o_color = COLOR; }}", b.text(), textures(s), links(s, FLAT, false), s.body, s.fragment);
    (v, f)
}
fn sky(s: &Source, b: &Block) -> (String, String) {
    let v = format!("{COMMON}layout(location=0) out vec2 v_ndc; void main() {{ vec2 p = vec2((gl_VertexIndex << 1) & 2, gl_VertexIndex & 2); v_ndc = p * 2.0 - 1.0; gl_Position = vec4(v_ndc, 1.0, 1.0); }}");
    let f = format!("{COMMON}layout(location=0) in vec2 v_ndc; layout(location=0) out vec4 o_color;\n{}{}vec3 COLOR = vec3(0.0), EYEDIR; vec2 SKY_COORDS; const bool AT_CUBEMAP_PASS = false;\n{}\nvoid gd_fragment() {{{}}}
vec3 to_lin(vec3 c) {{ return c * (c * (c * 0.305306011 + 0.682171111) + 0.012522878); }}
vec3 to_srgb(vec3 c) {{ return max(vec3(1.055) * pow(max(c, vec3(0.0)), vec3(0.416666667)) - vec3(0.055), vec3(0.0)); }}
vec3 filmic(vec3 c) {{ const float A = 0.88, B = 0.6, C = 0.1, D = 0.2, F = 0.3, G = 0.01; return ((c * (A * c + C * B) + D * G) / (c * (A * c + B) + D * F)) - G / F; }}
void main() {{ vec4 p = u_inv_proj * vec4(v_ndc, 1.0, 1.0); EYEDIR = normalize(mat3(u_inv_view) * (p.xyz / p.w)); SKY_COORDS = vec2(atan(EYEDIR.x, -EYEDIR.z), acos(clamp(EYEDIR.y, -1.0, 1.0))); if (SKY_COORDS.x < 0.0) SKY_COORDS.x += TAU; SKY_COORDS /= vec2(TAU, PI); gd_fragment(); vec3 c = to_lin(COLOR * u_energy) * u_exposure; if (u_tonemap == 2) c = filmic(max(c, vec3(0.0))) / filmic(vec3(u_white)); o_color = vec4(to_srgb(c), 1.0); }}", b.text(), textures(s), s.body, s.fragment);
    (v, f)
}

/// The built-in material, written against the same interface as the game's own shaders.
pub const STANDARD: &str = "shader_type spatial;
uniform vec4 m_albedo; uniform sampler2D t_albedo; uniform sampler2D t_metal; uniform sampler2D t_rough; uniform sampler2D t_emit; uniform sampler2D t_normal;
uniform bool m_vcol; uniform float m_metal; uniform float m_rough; uniform float m_spec; uniform vec4 m_metal_ch; uniform vec4 m_rough_ch; uniform vec3 m_emit; uniform float m_emit_energy; uniform bool m_emit_on; uniform bool m_emit_mul; uniform bool m_normal_on; uniform float m_normal_scale;
uniform vec3 m_uv_scale; uniform vec3 m_uv_offset; uniform bool m_tri; uniform bool m_tri_world; uniform float m_tri_sharp; uniform float m_scissor;
vec4 tri(sampler2D t, vec3 p, vec3 w) { return texture(t, p.xy) * w.z + texture(t, p.xz) * w.y + texture(t, p.zy * vec2(-1.0, 1.0)) * w.x; }
void fragment() {
    vec2 uv = UV * m_uv_scale.xy + m_uv_offset.xy; vec3 p = vec3(0.0), w = vec3(0.0);
    if (m_tri) { vec3 n = m_tri_world ? normalize(mat3(MODEL_MATRIX) * v_onrm) : normalize(v_onrm); w = pow(abs(n), vec3(m_tri_sharp)); w /= dot(w, vec3(1.0)); p = ((m_tri_world ? (MODEL_MATRIX * vec4(v_opos, 1.0)).xyz : v_opos) * m_uv_scale + m_uv_offset) * vec3(1.0, -1.0, 1.0); }
    vec4 t = m_tri ? tri(t_albedo, p, w) : texture(t_albedo, uv);
    if (m_vcol) t *= COLOR;
    ALBEDO = m_albedo.rgb * t.rgb; ALPHA = m_albedo.a * t.a; ALPHA_SCISSOR_THRESHOLD = m_scissor;
    METALLIC = m_metal * dot(m_tri ? tri(t_metal, p, w) : texture(t_metal, uv), m_metal_ch); ROUGHNESS = m_rough * dot(m_tri ? tri(t_rough, p, w) : texture(t_rough, uv), m_rough_ch); SPECULAR = m_spec;
    if (m_emit_on) { vec3 e = texture(t_emit, uv).rgb; EMISSION = (m_emit_mul ? m_emit * e : m_emit + e) * m_emit_energy; }
    if (m_normal_on) { NORMAL_MAP = vec3(texture(t_normal, uv).xy, 1.0); NORMAL_MAP_DEPTH = m_normal_scale; }
}";
pub const PLAIN: &str = "shader_type canvas_item;\nvoid fragment() {}";

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn defaults_are_read() {
        assert_eq!(numbers("0.5", 1), Some(vec![0.5]));
        assert_eq!(numbers("vec3(0.02, 0.02, 0.025)", 3), Some(vec![0.02, 0.02, 0.025]));
        assert_eq!(numbers("vec4(vec3(1.0), 0.5)", 4), Some(vec![1.0, 1.0, 1.0, 0.5]));
        assert_eq!(numbers("vec2(0.5)", 2), Some(vec![0.5, 0.5]));
        assert_eq!(numbers("true", 1), Some(vec![1.0]));
        assert_eq!(numbers("sin(1.0)", 1), None);
    }
    #[test]
    fn settings_follow_std140() {
        let mut b = Block::default();
        b.list("float a; vec2 b; vec3 c; float d; vec2 e[3]; mat4 f");
        let at: Vec<_> = b.fields.iter().map(|f| f.offset).collect();
        assert_eq!(at, [0, 8, 16, 28, 32, 80]);
        assert_eq!(b.size, 144);
    }
}
