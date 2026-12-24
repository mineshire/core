use serde::Serialize;
use std::sync::OnceLock;

pub trait Emitter: Send + Sync + 'static {
    fn emit(&self, event: &str, payload: serde_json::Value);
}

static SINK: OnceLock<Box<dyn Emitter>> = OnceLock::new();

pub fn init(sink: impl Emitter) {
    let _ = SINK.set(Box::new(sink));
}

pub fn emit<S: Serialize>(event: &str, payload: &S) {
    if let (Some(sink), Ok(value)) = (SINK.get(), serde_json::to_value(payload)) {
        sink.emit(event, value);
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ServerEvent {
    Ready,
    Stopped,
    Crashed { restarting: bool },
}

pub trait Announcer: Send + Sync + 'static {
    fn announce(&self, event: ServerEvent, id: &str, name: &str);
}

static ANNOUNCER: OnceLock<Box<dyn Announcer>> = OnceLock::new();

pub fn init_announcer(announcer: impl Announcer) {
    let _ = ANNOUNCER.set(Box::new(announcer));
}

pub fn announce(event: ServerEvent, id: &str, name: &str) {
    if let Some(announcer) = ANNOUNCER.get() {
        announcer.announce(event, id, name);
    }
}
