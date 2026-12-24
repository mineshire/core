use std::time::Duration;

const MAX_ANSWER_CHARS: usize = 64 * 1024;

pub async fn post_log(address: &str, text: String, as_json: bool, source: Option<String>) -> Result<String, String> {
    let url = reqwest::Url::parse(address.trim()).map_err(|_| "That address isn’t valid. It should look like https://example.com/upload.".to_string())?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err("The address has to start with https:// (or http://).".into());
    }
    let host = url.host_str().unwrap_or("the service").to_string();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(45))
        .user_agent(concat!("Mineshire/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| e.to_string())?;
    let request = client.post(url);
    let request = if as_json {
        let mut body = serde_json::json!({ "content": text });
        if let Some(source) = source {
            body["source"] = serde_json::Value::String(source);
        }
        request.json(&body)
    } else {
        request.header(reqwest::header::CONTENT_TYPE, "text/plain; charset=utf-8").body(text)
    };
    let response = request
        .send()
        .await
        .map_err(|e| format!("Couldn’t reach {host}: {e}"))?;
    let status = response.status();
    let text = response.text().await.map_err(|e| e.to_string())?;
    if !status.is_success() {
        return Err(format!("{host} answered {}", status.as_u16()));
    }
    Ok(text.chars().take(MAX_ANSWER_CHARS).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn refuses_addresses_that_are_not_web_addresses() {
        assert!(post_log("not an address", String::new(), true, None).await.is_err());
        assert!(post_log("ftp://example.com/upload", String::new(), false, None).await.is_err());
    }
}
