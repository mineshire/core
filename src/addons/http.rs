use std::sync::LazyLock;
use std::time::Duration;

use serde::de::DeserializeOwned;

static CLIENT: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .user_agent("mineshire/mineshire (Minecraft server launcher)")
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap_or_default()
});

fn host(url: &str) -> &str {
    url.split('/').nth(2).unwrap_or(url)
}

pub async fn get<T: DeserializeOwned>(url: &str, query: &[(&str, String)]) -> Result<T, String> {
    let response = CLIENT.get(url).query(query).send().await.map_err(|_| format!("Couldn’t reach {}. Check the internet connection and try again.", host(url)))?;
    if !response.status().is_success() {
        return Err(format!("{} answered {}.", host(url), response.status().as_u16()));
    }
    response.json::<T>().await.map_err(|_| format!("{} sent an answer Mineshire couldn’t read.", host(url)))
}

pub async fn get_text(url: &str) -> Result<String, String> {
    let response = CLIENT.get(url).send().await.map_err(|_| format!("Couldn’t reach {}. Check the internet connection and try again.", host(url)))?;
    if !response.status().is_success() {
        return Err(format!("{} answered {}.", host(url), response.status().as_u16()));
    }
    response.text().await.map_err(|_| format!("{} sent an answer Mineshire couldn’t read.", host(url)))
}
