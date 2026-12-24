use super::{reply, Args};
use crate::performance;
use serde_json::Value;

pub async fn call(command: &str, a: &Args) -> Option<Result<Value, String>> {
    let id = || a.get::<String>("id");
    Some(match command {
        "performance_list" => (|| reply(performance::list(&id()?)?))(),
        "performance_read" => match (id(), a.get::<String>("name")) {
            (Ok(id), Ok(name)) => match crate::rt::spawn_blocking(move || performance::read(&id, &name)).await {
                Ok(done) => done.and_then(reply),
                Err(e) => Err(e.to_string()),
            },
            (Err(e), _) | (_, Err(e)) => Err(e),
        },
        "performance_busy" => match id() {
            Ok(id) => match crate::rt::spawn_blocking(move || performance::busy(&id)).await {
                Ok(done) => done.and_then(reply),
                Err(e) => Err(e.to_string()),
            },
            Err(e) => Err(e),
        },
        "performance_keep" => (|| reply(performance::keep(&id()?)?))(),
        "performance_set_keep" => (|| reply(performance::set_keep(&id()?, a.get("days")?)?))(),
        _ => return None,
    })
}
