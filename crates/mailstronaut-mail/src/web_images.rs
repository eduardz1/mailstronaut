//! Images of one message from the web, when its reader asks for them and never before.
//!
//! The sender's server learns that somebody loads them, and from which network address. It
//! gets nothing else: no cookies, no referring page and no name of this application.

use std::{
    net::{IpAddr, SocketAddr},
    sync::Arc,
    time::Duration,
};

use futures_util::{StreamExt as _, stream};
use reqwest::{
    Client, ClientBuilder, Response, Url,
    dns::{Addrs, Name, Resolve, Resolving},
    redirect::Policy,
};
use tokio::time::Instant;

const MOST_IMAGES: usize = 256;
const IMAGE_BYTES: usize = 8 * 1024 * 1024;
const TOTAL_BYTES: usize = 64 * 1024 * 1024;
const AT_ONCE: usize = 8;
const FOR_ONE: Duration = Duration::from_secs(15);
const FOR_ALL: Duration = Duration::from_secs(30);

/// Load images over HTTPS, and return those that arrived with their original addresses.
///
/// An address that asks for plain HTTP is tried over HTTPS. One in the local network is
/// refused, also when a public name or a redirect leads there: mail must not reach a router
/// or a service on this computer. What is missing after half a minute stays missing.
pub async fn load(urls: &[String]) -> Vec<(String, Vec<u8>)> {
    let Ok(client) = public_client() else {
        return Vec::new();
    };
    let urls: Vec<_> = urls.iter().take(MOST_IMAGES).cloned().collect();
    let mut downloads = stream::iter(urls)
        .map(|address| {
            let client = client.clone();
            async move {
                let image = download(&client, public(&address)?, IMAGE_BYTES).await?;
                Some((address, image))
            }
        })
        .buffer_unordered(AT_ONCE);
    let deadline = Instant::now() + FOR_ALL;
    let mut images = Vec::new();
    let mut total = 0;
    while let Ok(Some(image)) = tokio::time::timeout_at(deadline, downloads.next()).await {
        let Some(image) = image else { continue };
        total += image.1.len();
        if total > TOTAL_BYTES {
            break;
        }
        images.push(image);
    }
    images
}

/// Only reaches the public internet, and only over HTTPS.
pub(crate) fn public_client() -> reqwest::Result<Client> {
    public_options().build()
}

pub(crate) fn public_options() -> ClientBuilder {
    options().https_only(true).dns_resolver(Arc::new(Public))
}

fn options() -> ClientBuilder {
    Client::builder()
        // Some image servers refuse a request without any.
        .user_agent("Mozilla/5.0")
        .referer(false)
        .timeout(FOR_ONE)
        .redirect(Policy::custom(|attempt| {
            if attempt.previous().len() > 5 || public(attempt.url().as_str()).is_none() {
                attempt.stop()
            } else {
                attempt.follow()
            }
        }))
}

async fn download(client: &Client, url: Url, limit: usize) -> Option<Vec<u8>> {
    let response = client.get(url).send().await.ok()?;
    if !response.status().is_success() {
        return None;
    }
    body(response, limit).await
}

/// The bytes of a reply, unless there are more than `limit` of them.
pub(crate) async fn body(mut response: Response, limit: usize) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        if bytes.len() + chunk.len() > limit {
            return None;
        }
        bytes.extend_from_slice(&chunk);
    }
    Some(bytes)
}

/// The HTTPS address of a named host on the default port, without credentials.
pub(crate) fn public(address: &str) -> Option<Url> {
    let mut url = Url::parse(address.trim()).ok()?;
    if url.scheme() == "http" {
        url.set_scheme("https").ok()?;
    }
    let host = url.domain()?.trim_end_matches('.');
    let named = host.contains('.')
        && ![".localhost", ".local", ".internal", ".lan", ".home.arpa"]
            .iter()
            .any(|suffix| host.ends_with(suffix));
    let plain = url.scheme() == "https"
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none();
    (named && plain).then_some(url)
}

/// The website that `load` would ask for an image, if it would ask any.
#[must_use]
pub fn website(address: &str) -> Option<String> {
    let url = public(address)?;
    Some(url.domain()?.trim_end_matches('.').to_owned())
}

/// Looks names up as usual, and leaves out every address that is not on the public internet.
struct Public;
impl Resolve for Public {
    fn resolve(&self, name: Name) -> Resolving {
        Box::pin(async move {
            let found: Vec<SocketAddr> = tokio::net::lookup_host((name.as_str(), 0))
                .await?
                .filter(|address| is_public(address.ip()))
                .collect();
            if found.is_empty() {
                return Err("no public address".into());
            }
            let addresses: Addrs = Box::new(found.into_iter());
            Ok(addresses)
        })
    }
}

fn is_public(address: IpAddr) -> bool {
    match address.to_canonical() {
        IpAddr::V4(address) => {
            let [first, second, ..] = address.octets();
            !(address.is_private()
                || address.is_loopback()
                || address.is_link_local()
                || address.is_multicast()
                || address.is_broadcast()
                || address.is_documentation()
                || first == 0
                || first >= 240
                || (first == 100 && (64..128).contains(&second)))
        }
        // Everything handed out for the public internet so far is in 2000::/3.
        IpAddr::V6(address) => address.segments()[0] & 0xe000 == 0x2000,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::{
        io::{AsyncReadExt as _, AsyncWriteExt as _},
        net::TcpListener,
    };

    #[test]
    fn only_named_public_hosts_are_asked_and_always_over_https() {
        assert_eq!(
            public("http://news.example.com/a.png?b=1").map(String::from),
            Some("https://news.example.com/a.png?b=1".into())
        );
        assert_eq!(
            website("http://News.Example.com./a.png").as_deref(),
            Some("news.example.com")
        );
        assert_eq!(website("https://127.0.0.1/a.png"), None);
        for refused in [
            "https://127.0.0.1/a.png",
            "https://[::1]/a.png",
            "https://192.168.1.1/a.png",
            "https://2130706433/a.png",
            "https://localhost/a.png",
            "https://router/a.png",
            "https://printer.local/a.png",
            "https://printer.local./a.png",
            "https://news.example.com:8443/a.png",
            "https://name:secret@news.example.com/a.png",
            "file:///etc/passwd",
            "ftp://news.example.com/a.png",
            "not an address",
        ] {
            assert_eq!(public(refused), None, "{refused}");
        }
        for (address, expected) in [
            ("1.1.1.1", true),
            ("2606:4700:4700::1111", true),
            ("10.1.2.3", false),
            ("100.64.0.1", false),
            ("169.254.169.254", false),
            ("::ffff:192.168.1.1", false),
            ("fd00::1", false),
            ("fe80::1", false),
        ] {
            let address = address.parse().expect("address");
            assert_eq!(is_public(address), expected, "{address}");
        }
    }

    #[tokio::test]
    async fn a_request_says_nothing_about_the_reader_and_a_reply_is_bounded() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("server");
        let address = listener.local_addr().expect("address");
        let server = tokio::spawn(async move {
            let mut requests = Vec::new();
            for reply in [
                "HTTP/1.1 200 OK\r\nSet-Cookie: reader=1\r\nContent-Length: 4\r\nConnection: close\r\n\r\nfour",
                "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\nfar more than was asked for",
                "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1/admin\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                "HTTP/1.1 404 Not Found\r\nContent-Length: 4\r\nConnection: close\r\n\r\nnone",
            ] {
                let (mut stream, _) = listener.accept().await.expect("connection");
                let mut request = vec![0; 4096];
                let length = stream.read(&mut request).await.expect("request");
                requests.push(String::from_utf8_lossy(&request[..length]).to_lowercase());
                stream.write_all(reply.as_bytes()).await.expect("reply");
            }
            requests
        });
        // Plain HTTP to this computer is only possible here, below the checks of `load`.
        let client = options().build().expect("client");
        let url = Url::parse(&format!("http://{address}/image")).expect("address");
        let mut replies = Vec::new();
        for _ in 0..4 {
            replies.push(download(&client, url.clone(), 8).await);
        }
        assert_eq!(replies, [Some(b"four".to_vec()), None, None, None]);
        for request in server.await.expect("server") {
            for told in ["cookie", "referer", "mailstronaut", "authorization"] {
                assert!(!request.contains(told), "{request}");
            }
        }
    }
}
