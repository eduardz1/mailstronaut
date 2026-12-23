//! Large files from the web, when the user asks for them.

use std::{path::Path, time::Duration};

use sha2::{Digest as _, Sha256};
use tokio::io::AsyncWriteExt as _;

use crate::web_images;

/// A file that is slower than this altogether is not worth waiting for.
const AT_MOST: Duration = Duration::from_hours(6);
/// Nothing at all for this long means that the connection is lost.
const SILENCE: Duration = Duration::from_secs(30);

/// Why there is no file.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    /// The file did not arrive, or not all of it.
    Connection,
    /// It is not the file that was expected.
    Different,
    /// It could not be written.
    Disk,
}

impl std::fmt::Display for Error {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::Connection => "The download was interrupted. Check the connection and try again.",
            Self::Different => "The download is not what was expected, so it was not kept.",
            Self::Disk => "The download could not be saved. Is the disk full?",
        })
    }
}

impl std::error::Error for Error {}

/// Fetch a file whose SHA-256 is known to `path`, and tell `arrived` about every piece of it.
///
/// # Errors
/// If the file did not arrive as expected. What is at `path` is then of no use.
pub async fn fetch(
    address: &str,
    sha256: &[u8],
    path: &Path,
    arrived: impl Fn(usize) + Send,
) -> Result<(), Error> {
    let client = web_images::public_client().map_err(|_| Error::Connection)?;
    let request = client.get(address).timeout(AT_MOST).send();
    let mut answer = tokio::time::timeout(SILENCE, request)
        .await
        .map_err(|_| Error::Connection)?
        .and_then(reqwest::Response::error_for_status)
        .map_err(|_| Error::Connection)?;
    let mut file = tokio::fs::File::create(path)
        .await
        .map_err(|_| Error::Disk)?;
    let mut digest = Sha256::new();
    while let Some(piece) = tokio::time::timeout(SILENCE, answer.chunk())
        .await
        .map_err(|_| Error::Connection)?
        .map_err(|_| Error::Connection)?
    {
        digest.update(&piece);
        file.write_all(&piece).await.map_err(|_| Error::Disk)?;
        arrived(piece.len());
    }
    file.sync_all().await.map_err(|_| Error::Disk)?;
    if digest.finalize().as_slice() == sha256 {
        Ok(())
    } else {
        Err(Error::Different)
    }
}
