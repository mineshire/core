use std::time::Duration;

const TRIES: u32 = 6;

pub async fn post(address: &str, body: String) -> Result<(), String> {
    let url = reqwest::Url::parse(address.trim()).map_err(|_| "That address isn’t valid. It should start with https://.".to_string())?;
    if url.scheme() != "https" {
        return Err("A webhook address has to start with https://.".into());
    }
    let host = url.host_str().unwrap_or("the service").to_string();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .connect_timeout(Duration::from_secs(5))
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(concat!("Mineshire/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|_| "The message couldn’t be prepared.".to_string())?;
    let mut tries = 1;
    let response = loop {
        let request = client.post(url.clone()).header(reqwest::header::CONTENT_TYPE, "application/json").body(body.clone());
        match request.send().await {
            Ok(response) => break response,
            Err(e) if e.is_connect() && tries < TRIES => {
                tries += 1;
                tokio::time::sleep(Duration::from_millis(400)).await;
            }
            Err(e) if e.is_connect() => {
                return Err(format!("Couldn’t connect to {host} after {TRIES} tries. Check your connection, or whether a network filter blocks it."));
            }
            Err(_) => return Err(format!("Couldn’t reach {host}. Check your connection.")),
        }
    };
    let status = response.status();
    if status.is_success() {
        Ok(())
    } else {
        Err(format!("{host} refused the message ({}). Check that the address is still valid.", status.as_u16()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn refuses_addresses_that_are_not_https() {
        assert!(post("not an address", "{}".into()).await.is_err());
        assert!(post("http://example.com/hook", "{}".into()).await.is_err());
        assert!(post("ftp://example.com/hook", "{}".into()).await.is_err());
    }

    #[tokio::test]
    async fn tries_again_while_the_connection_is_cut() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("https://{}/hook", listener.local_addr().unwrap());
        let (seen, count) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                drop(stream);
                let _ = seen.send(());
            }
        });
        let error = post(&address, "{}".into()).await.unwrap_err();
        assert!(error.contains("after 6 tries"), "{error}");
        assert!(!error.contains("/hook"));
        assert_eq!(count.try_iter().count(), 6);
    }
}
