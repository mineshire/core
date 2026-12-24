mod addons;
mod backups;
mod config;
mod create;
mod files;
pub mod permissions;
mod players;
mod rpc;
mod servers;
mod tool;
mod worlds;

use serde_json::Value;

pub use rpc::handle;
use tool::Tool;

pub fn tools() -> Vec<&'static Tool> {
    [servers::TOOLS, files::TOOLS, backups::TOOLS, addons::TOOLS, create::TOOLS, worlds::TOOLS, players::TOOLS, config::TOOLS].into_iter().flatten().collect()
}

async fn run(name: &str, args: Value) -> Result<Value, String> {
    let tool = tools().into_iter().find(|t| t.name == name).ok_or_else(|| format!("There is no tool called “{name}”."))?;
    tool.permission.check()?;
    if let Some(command) = tool.api {
        return crate::api::call(command, args).await;
    }
    if let Some(done) = servers::call(name, &args).await {
        return done;
    }
    if let Some(done) = files::call(name, &args).await {
        return done;
    }
    if let Some(done) = addons::call(name, &args).await {
        return done;
    }
    if let Some(done) = create::call(name, &args).await {
        return done;
    }
    if let Some(done) = worlds::call(name, &args).await {
        return done;
    }
    if let Some(done) = players::call(name, &args).await {
        return done;
    }
    if let Some(done) = config::call(name, &args).await {
        return done;
    }
    Err(format!("The tool “{name}” has no handler."))
}

#[cfg(test)]
mod tests;
