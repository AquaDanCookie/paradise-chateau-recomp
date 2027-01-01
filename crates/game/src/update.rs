//! Looks for a newer release on GitHub and installs it over this copy.
use pc_runtime::update::{State, Updater};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const LATEST: &str = "https://api.github.com/repos/AquaDanCookie/paradise-chateau-recomp/releases/latest";
const PROGRAM: &str = if cfg!(windows) { "paradise-chateau.exe" } else { "paradise-chateau" };
const ENDING: &str = if cfg!(windows) { "-windows.zip" } else { "-linux.tar.gz" };
const LARGEST: u64 = 200 << 20;

struct Release {
    version: String,
    url: String,
    size: u64,
    sha256: String,
}

/// `exe` is this program's file as it was at the start, because replacing it later changes what the system reports.
pub fn updater(home: &Path, exe: PathBuf, managed: bool) -> Updater {
    let work = home.join("update");
    if !managed {
        let _ = std::fs::remove_dir_all(&work);
        // Windows cannot delete a running program, so the version before this one is removed now.
        let _ = std::fs::remove_file(old(&exe));
    }
    let state = Arc::new(Mutex::new(State::Idle));
    let shared = state.clone();
    Updater {
        version: env!("CARGO_PKG_VERSION"),
        managed,
        state,
        run: Box::new(move |install| {
            if managed {
                return;
            }
            let (state, work, exe) = (shared.clone(), work.clone(), exe.clone());
            {
                let Ok(mut s) = state.lock() else { return };
                if matches!(*s, State::Checking | State::Loading(_) | State::Ready(_)) {
                    return;
                }
                *s = State::Checking;
            }
            std::thread::spawn(move || {
                let set = |s: State| {
                    if let Ok(mut to) = state.lock() {
                        *to = s;
                    }
                };
                let end = find().and_then(|r| match r {
                    None => Ok(State::Newest),
                    Some(r) if !install => Ok(State::Available(r.version)),
                    Some(r) => {
                        let done = apply(&r, &work, &exe, &|p| set(State::Loading(p)));
                        let _ = std::fs::remove_dir_all(&work);
                        done.map(|_| State::Ready(r.version))
                    }
                });
                set(end.unwrap_or_else(|e| {
                    eprintln!("update: {e}");
                    State::Failed(e)
                }));
            });
        }),
    }
}
fn old(exe: &Path) -> PathBuf {
    exe.with_file_name(format!("{PROGRAM}.old"))
}
fn number(v: &str) -> Option<[u32; 3]> {
    let mut p = v.trim_start_matches('v').split('.').map(|n| n.parse().ok());
    let v = [p.next()??, p.next()??, p.next()??];
    p.next().is_none().then_some(v)
}
fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_recv_response(Some(Duration::from_secs(20)))
        .build()
        .into()
}
fn find() -> Result<Option<Release>, String> {
    let url = std::env::var("PC_UPDATE_URL").unwrap_or_else(|_| LATEST.into());
    let r = agent().get(&url).header("User-Agent", "paradise-chateau-recomp").call();
    let text = r
        .and_then(|r| r.into_body().read_to_string())
        .map_err(|e| format!("Could not reach GitHub to look for updates.\n{e}"))?;
    newer(&text, env!("CARGO_PKG_VERSION"))
}
fn newer(text: &str, now: &str) -> Result<Option<Release>, String> {
    let odd = || "GitHub's answer about the newest version was not understood.".to_string();
    let r: serde_json::Value = serde_json::from_str(text).map_err(|_| odd())?;
    let tag = r["tag_name"].as_str().ok_or_else(odd)?;
    if number(tag).ok_or_else(odd)? <= number(now).ok_or_else(odd)? {
        return Ok(None);
    }
    let a = r["assets"]
        .as_array()
        .and_then(|a| a.iter().find(|a| a["name"].as_str().is_some_and(|n| n.ends_with(ENDING))))
        .ok_or("The newest version has no file for this system yet.")?;
    let text = |k: &str| a[k].as_str().map(str::to_string);
    Ok(Some(Release {
        version: tag.trim_start_matches('v').into(),
        url: text("browser_download_url").ok_or_else(odd)?,
        size: a["size"].as_u64().filter(|s| *s < LARGEST).ok_or_else(odd)?,
        sha256: text("digest").and_then(|d| Some(d.strip_prefix("sha256:")?.to_string())).ok_or_else(odd)?,
    }))
}
/// Downloads, checks and unpacks the release, then swaps the files in.
fn apply(r: &Release, work: &Path, exe: &Path, progress: &dyn Fn(u32)) -> Result<(), String> {
    let e = |e: std::io::Error| format!("The update could not be installed.\n{e}");
    let dir = exe.parent().ok_or("The program's folder is unknown.")?;
    // Find out about a read-only folder before downloading anything.
    let probe = dir.join(".update-test");
    std::fs::write(&probe, b"")
        .and_then(|_| std::fs::remove_file(&probe))
        .map_err(|e| format!("The program's folder cannot be written to, so the update was not installed.\n{e}"))?;
    progress(0);
    let lost = |e: &dyn std::fmt::Display| format!("The download stopped.\n{e}");
    let body = agent().get(&r.url).header("User-Agent", "paradise-chateau-recomp").call().map_err(|e| lost(&e))?;
    let mut from = body.into_body().into_reader().take(r.size + 1);
    let (mut data, mut buf) = (Vec::with_capacity(r.size as usize), vec![0; 1 << 16]);
    loop {
        match from.read(&mut buf).map_err(|e| lost(&e))? {
            0 => break,
            n => data.extend_from_slice(&buf[..n]),
        }
        progress((data.len() as u64 * 100 / r.size.max(1)).min(100) as u32);
    }
    let sum: String = Sha256::digest(&data).iter().map(|b| format!("{b:02x}")).collect();
    if sum != r.sha256 {
        return Err("The downloaded update is damaged, so it was not installed.".into());
    }
    let _ = std::fs::remove_dir_all(work);
    std::fs::create_dir_all(work).map_err(e)?;
    let files = unpack(&data, work).map_err(e)?;
    if !files.iter().any(|f| f == PROGRAM) {
        return Err("The update holds no program, so it was not installed.".into());
    }
    // The program goes last: until then the old version stays complete.
    for f in files.iter().filter(|f| *f != PROGRAM) {
        put(&work.join(f), &dir.join(f)).map_err(e)?;
    }
    if cfg!(windows) {
        let away = old(exe);
        let _ = std::fs::remove_file(&away);
        std::fs::rename(exe, &away).map_err(e)?;
        return put(&work.join(PROGRAM), exe).map_err(|x| {
            let _ = std::fs::rename(&away, exe);
            e(x)
        });
    }
    put(&work.join(PROGRAM), exe).map_err(e)
}
/// Copies next to the target first, so the target is replaced in one step.
fn put(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut part = to.as_os_str().to_owned();
    part.push(".new");
    std::fs::copy(from, &part)?;
    std::fs::rename(&part, to).inspect_err(|_| {
        let _ = std::fs::remove_file(&part);
    })
}
/// Releases are one folder of plain files. Only their names are used, so nothing can land elsewhere.
#[cfg(not(windows))]
fn unpack(data: &[u8], to: &Path) -> std::io::Result<Vec<String>> {
    let mut names = vec![];
    for f in tar::Archive::new(flate2::read::GzDecoder::new(data)).entries()? {
        let mut f = f?;
        if !f.header().entry_type().is_file() {
            continue;
        }
        let Some(n) = f.path()?.file_name().and_then(|n| n.to_str()).map(str::to_string) else { continue };
        f.unpack(to.join(&n))?;
        names.push(n);
    }
    Ok(names)
}
#[cfg(windows)]
fn unpack(data: &[u8], to: &Path) -> std::io::Result<Vec<String>> {
    let mut names = vec![];
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(data))?;
    for i in 0..z.len() {
        let mut f = z.by_index(i)?;
        if !f.is_file() {
            continue;
        }
        let n = f.name().rsplit(['/', '\\']).next().unwrap_or_default().to_string();
        std::io::copy(&mut f, &mut std::fs::File::create(to.join(&n))?)?;
        names.push(n);
    }
    Ok(names)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn answer(tag: &str) -> String {
        format!(
            r#"{{"tag_name":"{tag}","assets":[{{"name":"x{ENDING}","size":5,"digest":"sha256:ab","browser_download_url":"u"}}]}}"#
        )
    }
    #[test]
    fn only_newer_versions_count() {
        assert_eq!(newer(&answer("v1.10.0"), "1.9.3").unwrap().unwrap().version, "1.10.0");
        assert!(newer(&answer("v1.9.3"), "1.9.3").unwrap().is_none());
        assert!(newer(&answer("v1.2.0"), "1.9.3").unwrap().is_none());
        assert!(newer(&answer("nightly"), "1.9.3").is_err());
        assert!(newer("<html>", "1.9.3").is_err());
    }
}
