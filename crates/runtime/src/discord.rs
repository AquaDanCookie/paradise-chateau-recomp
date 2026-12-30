//! Shows the game in the player's Discord profile, over Discord's local connection.
use std::io::{Read, Write};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// The Discord application the profile entry belongs to. Discord shows its name as the game's name.
const APP: &str = "1587941553228218452";
const ICON: &str = "https://raw.githubusercontent.com/AquaDanCookie/paradise-chateau-recomp/main/assets/icon.png";
const HOME: &str = "https://github.com/AquaDanCookie/paradise-chateau-recomp";

#[cfg(unix)]
type Pipe = std::os::unix::net::UnixStream;
#[cfg(windows)]
type Pipe = std::fs::File;

pub struct Presence {
    to: Sender<Option<String>>,
    last: Option<String>,
}
impl Presence {
    pub fn new() -> Self {
        let (to, from) = channel();
        std::thread::spawn(move || serve(from));
        Self { to, last: None }
    }
    /// Sets the line under the game's name, or takes the entry away.
    pub fn show(&mut self, line: Option<String>) {
        if line != self.last {
            self.last.clone_from(&line);
            let _ = self.to.send(line);
        }
    }
}

fn serve(from: Receiver<Option<String>>) {
    let start = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let (mut want, mut shown): (Option<String>, Option<String>) = (None, None);
    let mut pipe: Option<Pipe> = None;
    let mut again = Instant::now();
    loop {
        // Discord allows five changes in twenty seconds, so changes in between are skipped.
        let pause = again.saturating_duration_since(Instant::now()).max(Duration::from_millis(50));
        match from.recv_timeout(if want == shown { Duration::from_secs(3600) } else { pause }) {
            Ok(w) => want = w,
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        if want == shown || Instant::now() < again {
            continue;
        }
        if want.is_none() {
            // Hanging up removes the entry.
            (pipe, shown) = (None, None);
            continue;
        }
        if pipe.is_none() {
            pipe = connect().and_then(|mut p| {
                send(&mut p, 0, &format!("{{\"v\":1,\"client_id\":{}}}", text(APP)))?;
                Some(p)
            });
        }
        let line = want.clone().unwrap();
        let sent = pipe.as_mut().and_then(|p| send(p, 1, &activity(&line, start))).is_some();
        if sent {
            shown.clone_from(&want);
        } else {
            (pipe, shown) = (None, None);
        }
        // Without Discord running there is no hurry.
        again = Instant::now() + Duration::from_secs(if sent { 4 } else { 20 });
    }
}
fn activity(line: &str, start: u64) -> String {
    format!(
        concat!(
            "{{\"cmd\":\"SET_ACTIVITY\",\"nonce\":\"{start}\",\"args\":{{\"pid\":{pid},\"activity\":{{",
            "\"details\":{line},\"timestamps\":{{\"start\":{start}}},",
            "\"assets\":{{\"large_image\":{icon},\"large_text\":\"Paradise Chateau\"}},",
            "\"buttons\":[{{\"label\":\"Get the game\",\"url\":{home}}}]}}}}}}"
        ),
        pid = std::process::id(),
        line = text(line),
        icon = text(ICON),
        home = text(HOME),
        start = start,
    )
}
fn text(s: &str) -> String {
    let mut o = String::from('"');
    for c in s.chars() {
        match c {
            '"' | '\\' => o.extend(['\\', c]),
            c if c < ' ' => o.push(' '),
            c => o.push(c),
        }
    }
    o + "\""
}
/// Sends one message and waits for the answer. None when Discord hung up or refused.
fn send(p: &mut Pipe, kind: u32, body: &str) -> Option<()> {
    let mut m = [kind.to_le_bytes(), (body.len() as u32).to_le_bytes()].concat();
    m.extend(body.as_bytes());
    p.write_all(&m).ok()?;
    let mut head = [0; 8];
    p.read_exact(&mut head).ok()?;
    let word = |i: usize| u32::from_le_bytes(head[i..i + 4].try_into().unwrap());
    let mut answer = vec![0; word(4).min(1 << 20) as usize];
    p.read_exact(&mut answer).ok()?;
    let answer = String::from_utf8_lossy(&answer);
    if word(0) != 1 || answer.contains("\"evt\":\"ERROR\"") {
        crate::err(&format!("Discord: {answer}"));
        return None;
    }
    Some(())
}
#[cfg(unix)]
fn connect() -> Option<Pipe> {
    let dirs = ["XDG_RUNTIME_DIR", "TMPDIR", "TMP", "TEMP"].iter().filter_map(std::env::var_os);
    let dirs: Vec<std::path::PathBuf> = dirs.map(Into::into).chain(["/tmp".into()]).collect();
    // Flatpak and Snap keep the socket in folders of their own.
    let subs = ["", "app/com.discordapp.Discord", ".flatpak/dev.vencord.Vesktop/xdg-run", "snap.discord"];
    for d in dirs.iter().flat_map(|d| subs.iter().map(move |s| d.join(s))) {
        for i in 0..10 {
            if let Ok(p) = Pipe::connect(d.join(format!("discord-ipc-{i}"))) {
                let _ = p.set_read_timeout(Some(Duration::from_secs(5)));
                return Some(p);
            }
        }
    }
    None
}
#[cfg(windows)]
fn connect() -> Option<Pipe> {
    (0..10).find_map(|i| {
        std::fs::OpenOptions::new().read(true).write(true).open(format!(r"\\.\pipe\discord-ipc-{i}")).ok()
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn text_is_escaped() {
        assert_eq!(super::text("a\"b\\c\nd"), "\"a\\\"b\\\\c d\"");
    }
}
