//! Translates the game's compiled scripts into a Rust module tree and its shaders into SPIR-V.
//!
//! Usage: pc-recompiler <index.pck> <output directory>
mod api;
mod ast;
mod gen;
mod parser;
mod spirv;
mod world;

use sha2::{Digest, Sha256};
use std::path::Path;

fn run() -> Result<(), String> {
    let mut a = std::env::args().skip(1);
    let (Some(pck), Some(out)) = (a.next(), a.next()) else {
        return Err("usage: pc-recompiler <index.pck> <output directory>".into());
    };
    let data = std::fs::read(&pck).map_err(|e| format!("{pck}: {e}"))?;
    let (size, hash) = (data.len(), Sha256::digest(&data).iter().map(|b| format!("{b:02x}")).collect::<String>());
    let pack = pc_format::Pack::parse(data)?;
    let version = pc_format::project::settings(&pack)
        .into_iter()
        .find(|s| s.0 == "application/config/version")
        .map(|s| s.1.as_str().to_string())
        .unwrap_or_default();
    let world = world::World::load(&pack)?;
    let mut files = gen::generate(&world);
    // The program only accepts the exact pack its code came from.
    let m = files.iter_mut().find(|f| f.0 == "mod.rs").ok_or("no module root")?;
    m.1 += &format!("\npub const PACK_VERSION: &str = {version:?};\npub const PACK_SIZE: u64 = {size};\npub const PACK_SHA256: &str = {hash:?};\n");
    let (shaders, table) = spirv::build(&pack)?;
    m.1 += &table;
    std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    for (name, text) in &files {
        let p = Path::new(&out).join(name);
        if std::fs::read_to_string(&p).ok().as_deref() != Some(text) {
            std::fs::write(&p, text).map_err(|e| format!("{}: {e}", p.display()))?;
        }
    }
    for e in std::fs::read_dir(&out).map_err(|e| e.to_string())?.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.ends_with(".spv") && !shaders.iter().any(|s| s.0 == name) {
            let _ = std::fs::remove_file(e.path());
        }
    }
    for (name, code) in &shaders {
        let p = Path::new(&out).join(name);
        if std::fs::read(&p).ok().as_ref() != Some(code) {
            std::fs::write(&p, code).map_err(|e| format!("{}: {e}", p.display()))?;
        }
    }
    println!("{} shaders -> SPIR-V", shaders.len() / 2);
    println!(
        "{} script classes -> {} lines of Rust in {out}",
        world.classes.len(),
        files.iter().map(|f| f.1.lines().count()).sum::<usize>()
    );
    Ok(())
}

fn main() {
    if let Err(e) = run() {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}
