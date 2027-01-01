//! What the menu knows about new versions. The program itself supplies the part that downloads.
use std::sync::{Arc, Mutex};

#[derive(Clone, PartialEq, Debug)]
pub enum State {
    Idle,
    Checking,
    Newest,
    Available(String),
    /// Percent done.
    Loading(u32),
    /// Installed, and used from the next start on.
    Ready(String),
    Failed(String),
}
pub struct Updater {
    pub version: &'static str,
    /// A launcher keeps this copy up to date, so the game must not.
    pub managed: bool,
    pub state: Arc<Mutex<State>>,
    /// Starts looking in the background. With `true` it also installs what it finds.
    pub run: Box<dyn Fn(bool)>,
}
impl Updater {
    pub fn state(&self) -> State {
        self.state.lock().map_or(State::Idle, |s| s.clone())
    }
    pub fn busy(&self) -> bool {
        matches!(self.state(), State::Checking | State::Loading(_))
    }
}
