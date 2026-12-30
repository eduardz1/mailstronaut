//! The one request by which RFC 8058 ends a subscription, when the reader asks for it.

use reqwest::{Client, Url, redirect::Policy};

use crate::web_images::{public, public_options};

/// Ask this address to send no more. It learns the network address of the reader, and what the
/// sender wrote into the address itself.
///
/// Returns whether it agreed. An address that sends the request elsewhere did not.
pub async fn ask(address: &str) -> bool {
    let client = public_options().redirect(Policy::none()).build();
    match client.ok().zip(public(address)) {
        Some((client, address)) => post(&client, address).await,
        None => false,
    }
}

async fn post(client: &Client, address: Url) -> bool {
    let request = client
        .post(address)
        .header("Content-Type", "application/x-www-form-urlencoded")
        .body("List-Unsubscribe=One-Click");
    let answer = request.send().await;
    answer.is_ok_and(|answer| answer.status().is_success())
}

#[cfg(test)]
mod tests {
    use tokio::{
        io::{AsyncReadExt as _, AsyncWriteExt as _},
        net::TcpListener,
    };

    use super::*;

    #[tokio::test]
    async fn one_request_says_only_what_the_standard_asks_for() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("a port");
        let port = listener.local_addr().expect("address").port();
        let server = tokio::spawn(async move {
            let mut asked = Vec::new();
            for status in ["200 OK", "302 Found\r\nLocation: /more", "403 Forbidden"] {
                let (mut line, _) = listener.accept().await.expect("a request");
                let mut request = String::new();
                while !request.ends_with("One-Click") {
                    let mut words = [0; 1024];
                    let count = line.read(&mut words).await.expect("its words");
                    assert!(count > 0, "{request}");
                    request.push_str(&String::from_utf8_lossy(&words[..count]));
                }
                let reply =
                    format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                line.write_all(reply.as_bytes()).await.expect("an answer");
                asked.push(request.to_lowercase());
            }
            asked
        });
        let client = Client::builder()
            .redirect(Policy::none())
            .build()
            .expect("client");
        let address = Url::parse(&format!("http://127.0.0.1:{port}/out?u=1")).expect("address");
        for agreed in [true, false, false] {
            assert_eq!(post(&client, address.clone()).await, agreed);
        }
        for request in server.await.expect("server") {
            assert!(request.starts_with("post /out?u=1 http/1.1"), "{request}");
            assert!(
                request.ends_with("\r\n\r\nlist-unsubscribe=one-click"),
                "{request}"
            );
            for told in ["cookie", "referer", "mailstronaut"] {
                assert!(!request.contains(told), "{request}");
            }
        }
    }

    #[tokio::test]
    async fn a_computer_in_the_local_network_is_never_asked() {
        assert!(!ask("https://127.0.0.1/out").await);
        assert!(!ask("https://router.local/out").await);
        assert!(!ask("https://localhost/out").await);
    }
}
