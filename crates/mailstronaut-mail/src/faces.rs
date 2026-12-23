//! Pictures that people chose for their address, from the public directory at Libravatar.
//!
//! Libravatar is told a code made from the address, never the address itself, and asks Gravatar
//! for those it does not know. Whoever runs it can still tell which known addresses are looked
//! up from this network, so nothing happens here unless the user wants it.

use reqwest::{Client, StatusCode};
use sha2::{Digest as _, Sha256};

use crate::web_images;

/// Enough for the largest picture in the window on a dense screen.
const SIDE: u32 = 96;
const BYTES: usize = 256 * 1024;

/// The directory could not be asked, or gave no usable answer.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Unavailable;

/// What the directory knows an address by.
#[must_use]
pub fn key(address: &str) -> String {
    hex::encode(Sha256::digest(address.trim().to_lowercase()))
}

/// Looks pictures up.
#[derive(Clone)]
pub struct Directory(Client);

impl Directory {
    /// # Errors
    /// If this computer has no usable TLS.
    pub fn new() -> Result<Self, Unavailable> {
        let client = web_images::public_client().map_err(|_| Unavailable)?;
        Ok(Self(client))
    }

    /// The encoded picture for a [`key`], or `None` if the person has not chosen one.
    ///
    /// # Errors
    /// If the answer may be different another time.
    pub async fn picture(&self, key: &str) -> Result<Option<Vec<u8>>, Unavailable> {
        let address = format!("https://seccdn.libravatar.org/avatar/{key}?s={SIDE}&d=404");
        let answer = self.0.get(address).send().await.map_err(|_| Unavailable)?;
        match answer.status() {
            StatusCode::NOT_FOUND => Ok(None),
            status if status.is_success() => web_images::body(answer, BYTES)
                .await
                .map(Some)
                .ok_or(Unavailable),
            _ => Err(Unavailable),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_is_known_by_the_same_code_however_it_is_written() {
        assert_eq!(
            key(" Reader@Example.test "),
            "2cecb651356e138bd83a5215c4d7c5a3ebfb923a0c316de1b218797417911c5e"
        );
        assert_eq!(key("reader@example.test"), key("READER@EXAMPLE.TEST"));
    }

    #[tokio::test]
    #[ignore = "asks the public directory"]
    async fn the_directory_has_the_picture_of_a_public_address() {
        let directory = Directory::new().expect("client");
        let picture = directory.picture(&key("support@github.com")).await;
        assert!(matches!(picture, Ok(Some(picture)) if picture.len() > 100));
        let nobody = directory.picture(&key("nobody@example.test")).await;
        assert_eq!(nobody, Ok(None));
    }
}
