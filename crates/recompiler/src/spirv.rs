//! Compiles the game's shaders, and the program's own, to SPIR-V.
use glslang::{Compiler, CompilerOptions, Shader, ShaderInput, ShaderSource, ShaderStage};
use pc_format::Pack;

fn compile(text: &str, stage: ShaderStage) -> Result<Vec<u8>, String> {
    let c = Compiler::acquire().ok_or("the shader compiler does not start")?;
    let src = ShaderSource::from(text);
    let input = ShaderInput::new(&src, stage, &CompilerOptions::default(), None::<&[(&str, Option<&str>)]>, None);
    let shader = Shader::new(c, input.map_err(|e| e.to_string())?).parse().map_err(|e| e.to_string())?;
    let words = shader.compile().map_err(|e| e.to_string())?;
    Ok(words.iter().flat_map(|w| w.to_le_bytes()).collect())
}

/// Every compiled stage as a file, and the table that finds them.
pub fn build(pack: &Pack) -> Result<(Vec<(String, Vec<u8>)>, String), String> {
    let mut all: Vec<(String, String)> =
        pc_shaders::BUILT_IN.iter().map(|s| ("built in".into(), s.to_string())).collect();
    for path in pack.names().filter(|p| p.ends_with(".gdshader")) {
        let code = pack.get(path).ok_or_else(|| format!("{path} is missing"))?;
        all.push((path.to_string(), String::from_utf8_lossy(code).into_owned()));
    }
    // Scenes can carry shaders of their own.
    for path in pack.names().filter(|n| n.ends_with(".scn") || n.ends_with(".res")) {
        let Some(Ok(r)) = pack.get(path).map(pc_format::rsrc::parse) else { continue };
        for i in r.internal.iter().filter(|i| i.class == "Shader") {
            let code =
                i.props.iter().find(|p| p.0 == "code").ok_or_else(|| format!("{path}: a shader without code"))?;
            all.push((format!("{path}::{}", i.id), code.1.as_str().to_string()));
        }
    }
    let (mut files, mut table) = (vec![], String::new());
    for (path, code) in &all {
        let s = pc_shaders::parse(code);
        for u in s.uniforms.iter().filter(|u| !u.ty.starts_with("sampler")) {
            let n = match u.ty.as_str() {
                "float" | "int" | "bool" | "uint" => 1,
                "vec2" => 2,
                "vec3" => 3,
                "vec4" => 4,
                t => return Err(format!("{path}: uniform type {t} is not supported")),
            };
            if u.default.as_ref().is_some_and(|d| pc_shaders::numbers(d, n).is_none()) {
                return Err(format!("{path}: cannot read the default of {}", u.name));
            }
        }
        let src = pc_shaders::glsl(&s, &pc_shaders::block(&s));
        let key = pc_shaders::key(&src);
        for (text, stage, end) in [(&src.0, ShaderStage::Vertex, "vert"), (&src.1, ShaderStage::Fragment, "frag")] {
            let b = compile(text, stage).map_err(|e| format!("{path} ({end}): {e}"))?;
            files.push((format!("{key:016x}.{end}.spv"), b));
        }
        table += &format!(
            "    // {path}\n    (0x{key:016x}, include_bytes!(\"{key:016x}.vert.spv\"), include_bytes!(\"{key:016x}.frag.spv\")),\n"
        );
    }
    Ok((files, format!("pub static SHADERS: &[(u64, &[u8], &[u8])] = &[\n{table}];\n")))
}
