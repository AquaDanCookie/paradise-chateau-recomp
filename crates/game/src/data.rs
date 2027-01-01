//! Finds the game data, downloading it from the official website on the first start.
use pc_runtime::app::Files;
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

const SITE: &str = "https://paradisechateau.com/";
/// The Wayback Machine's copy closest to this build's release date, as the original bytes (`id_`).
const ARCHIVE: &str = "https://web.archive.org/web/20261230id_/https://paradisechateau.com/";
/// Artwork the website draws around the game. The game runs without it.
const EXTRAS: [&str; 2] = ["border-tile.png", "border-frame.png"];

/// Started by RecompLauncher, which installs updates and hands over the game data itself.
pub fn launched() -> bool {
    std::env::var_os("RECOMPLAUNCHER").is_some_and(|v| v == "1")
}
/// The user's data folder for this game, holding saves and downloaded files.
pub fn home() -> PathBuf {
    let var = |n: &str| std::env::var_os(n).filter(|v| !v.is_empty()).map(PathBuf::from);
    if let Some(d) = var("RECOMPLAUNCHER_DATA") {
        return d;
    }
    if cfg!(windows) {
        return var("APPDATA").unwrap_or_else(|| ".".into()).join("Paradise Chateau");
    }
    var("XDG_DATA_HOME")
        .or_else(|| var("HOME").map(|h| h.join(".local/share")))
        .unwrap_or_else(|| ".".into())
        .join("paradise-chateau")
}

/// Why the game cannot start, with an exit code that recomplauncher.json explains to the player.
pub const MISSING: (i32, &str) =
    (20, "The game data was not found. Choose the game's index.pck again in RecompLauncher.");
pub const WRONG: (i32, &str) =
    (21, "This index.pck is from another version of the game. This build needs the one from version 0.3.5.");

/// The file named with `--game`, or the index.pck inside a folder named there.
fn given() -> Option<PathBuf> {
    let mut args = std::env::args_os().skip(1);
    while let Some(a) = args.next() {
        let p = match a.to_str().and_then(|a| a.strip_prefix("--game=")) {
            Some(p) => PathBuf::from(p),
            None if a == "--game" => args.next()?.into(),
            None => continue,
        };
        return Some(if p.is_dir() { p.join("index.pck") } else { p });
    }
    None
}
/// Folders searched for the data: beside the program first, so an unpacked copy is portable.
fn places(home: &Path) -> Vec<PathBuf> {
    let mut v = vec![];
    if let Some(d) = std::env::current_exe().ok().and_then(|e| Some(e.parent()?.to_path_buf())) {
        v.push(d.join("data"));
        v.push(d);
    }
    v.push(home.join("data"));
    v
}
fn matches(data: &[u8]) -> bool {
    data.len() as u64 == crate::generated::PACK_SIZE && hex(&Sha256::digest(data)) == crate::generated::PACK_SHA256
}
fn hex(b: &[u8]) -> String {
    b.iter().map(|b| format!("{b:02x}")).collect()
}

fn fetch(url: &str, size: u64, progress: Option<&AtomicU32>) -> Result<Vec<u8>, String> {
    let r = ureq::get(url)
        .header("User-Agent", "paradise-chateau-recomp")
        .call()
        .map_err(|e| format!("Could not download {url}\n{e}"))?;
    let mut r = r.into_body().into_reader();
    let mut out = Vec::with_capacity(size as usize);
    let mut buf = vec![0; 1 << 16];
    loop {
        let n = r.read(&mut buf).map_err(|e| format!("The download of {url} stopped\n{e}"))?;
        if n == 0 {
            return Ok(out);
        }
        out.extend_from_slice(&buf[..n]);
        if out.len() as u64 > size {
            return Err(changed());
        }
        if let Some(p) = progress {
            p.store((out.len() as u64 * 1000 / size.max(1)).clamp(1, 1000) as u32, Ordering::Relaxed);
        }
    }
}
/// Gets the pack from the website, or from the archive once the website has a different version or none.
fn fetch_pack(sources: &[String], progress: &AtomicU32) -> Result<Vec<u8>, String> {
    let mut first = None;
    for url in sources {
        let got = fetch(url, crate::generated::PACK_SIZE, Some(progress));
        match got.and_then(|b| if matches(&b) { Ok(b) } else { Err(changed()) }) {
            Ok(b) => return Ok(b),
            Err(e) => {
                eprintln!("{url}: {e}");
                first.get_or_insert(e);
            }
        }
    }
    Err(first.unwrap_or_else(changed))
}
fn changed() -> String {
    "The website no longer has the version of the game this build was made for, and no archived copy could be downloaded.\nLook for a newer release of this program, or put the original index.pck in a folder named \"data\" next to it.".into()
}

/// Writes through a temporary file, so an interrupted start never leaves half a file behind.
fn store(path: &Path, data: &[u8]) -> Result<(), String> {
    let e = |e: std::io::Error| format!("Could not write {}\n{e}", path.display());
    std::fs::create_dir_all(path.parent().unwrap()).map_err(e)?;
    let part = path.with_extension("part");
    std::fs::File::create(&part)
        .and_then(|mut f| {
            f.write_all(data)?;
            f.sync_all()
        })
        .map_err(e)?;
    std::fs::rename(&part, path).map_err(e)
}

pub fn load(home: &Path, progress: &AtomicU32) -> Result<Files, String> {
    let given = given();
    let mut dirs = places(home);
    if let Some(d) = given.as_ref().and_then(|g| g.parent()) {
        dirs.insert(0, d.to_path_buf());
    }
    let find = |n: &str| dirs.iter().find_map(|d| std::fs::read(d.join(n)).ok());
    let mut pack = None;
    let mut seen = false;
    for f in given.into_iter().chain(dirs.iter().map(|d| d.join("index.pck"))) {
        let Ok(b) = std::fs::read(&f) else { continue };
        seen = true;
        if matches(&b) {
            pack = Some(b);
            break;
        }
        eprintln!("{}: not the game data this build was made from, skipped", f.display());
    }
    let own = dirs.last().unwrap();
    let pack = match pack {
        Some(p) => p,
        // The launcher's rules leave downloading the game to the player.
        None if launched() => return Err(if seen { WRONG.1 } else { MISSING.1 }.into()),
        None => {
            let file = format!("index.pck?v={}", crate::generated::PACK_VERSION);
            let mut sources = vec![format!("{SITE}{file}"), format!("{ARCHIVE}{file}"), format!("{ARCHIVE}index.pck")];
            if let Ok(u) = std::env::var("PC_DATA_URL") {
                sources.insert(0, u);
            }
            let b = fetch_pack(&sources, progress)?;
            store(&own.join("index.pck"), &b)?;
            for n in EXTRAS {
                if find(n).is_none() {
                    let got = [SITE, ARCHIVE].iter().find_map(|u| fetch(&format!("{u}{n}"), 1 << 24, None).ok());
                    if let Some(b) = got {
                        let _ = store(&own.join(n), &b);
                    }
                }
            }
            b
        }
    };
    Ok(Files {
        pack: pc_format::Pack::parse(pack)?,
        border: find(EXTRAS[0]).zip(find(EXTRAS[1])),
        icon: Some(include_bytes!("../../../assets/icon.png").to_vec()),
    })
}
