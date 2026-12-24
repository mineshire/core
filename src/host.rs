use serde::Serialize;

#[derive(Clone, Copy, Default)]
pub struct Host;

impl Host {
    pub fn emit<S: Serialize>(&self, event: &str, payload: S) -> Result<(), String> {
        crate::events::emit(event, &payload);
        Ok(())
    }
}
