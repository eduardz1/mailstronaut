//! Originals on disk: one file for each message or attachment, named by the hash of its content.

use std::{
    fs,
    io::{self, Read as _, Write as _},
    os::unix::fs::PermissionsExt as _,
    path::Path,
};

use sha2::{Digest as _, Sha256};

use super::Error;

/// Open a regular original without following links or trusting its name.
fn open_blob(blobs: &Path, hash: &str) -> Result<fs::File, Error> {
    if hash.len() != 64
        || !hash
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err(Error::CorruptBlob);
    }
    let file = fs::File::from(
        rustix::fs::open(
            blobs.join(hash),
            rustix::fs::OFlags::RDONLY
                | rustix::fs::OFlags::NOFOLLOW
                | rustix::fs::OFlags::NONBLOCK
                | rustix::fs::OFlags::CLOEXEC,
            rustix::fs::Mode::empty(),
        )
        .map_err(|_| Error::CorruptBlob)?,
    );
    if file.metadata()?.is_file() {
        Ok(file)
    } else {
        Err(Error::CorruptBlob)
    }
}

/// The start of an original, which holds its headers. Its hash is not checked.
pub(super) fn blob_start(blobs: &Path, hash: &str) -> Result<Vec<u8>, Error> {
    let mut start = Vec::new();
    open_blob(blobs, hash)?
        .take(64 * 1024)
        .read_to_end(&mut start)?;
    Ok(start)
}

/// Read and verify a bounded original.
pub(super) fn read_blob(blobs: &Path, hash: &str) -> Result<Vec<u8>, Error> {
    let file = open_blob(blobs, hash)?;
    let mut original = Vec::new();
    file.take((crate::mime::MAX_INPUT_BYTES as u64) + 1)
        .read_to_end(&mut original)?;
    if original.len() > crate::mime::MAX_INPUT_BYTES
        || hex::encode(Sha256::digest(&original)) != hash
    {
        return Err(Error::CorruptBlob);
    }
    Ok(original)
}

/// Persist and validate a content-addressed original while holding the SQLite writer lock.
pub(super) fn write_blob(blobs: &Path, bytes: &[u8]) -> Result<String, Error> {
    let hash = hex::encode(Sha256::digest(bytes));
    let destination = blobs.join(&hash);
    match fs::symlink_metadata(&destination) {
        Ok(metadata) => {
            if !metadata.file_type().is_file()
                || usize::try_from(metadata.len()).ok() != Some(bytes.len())
            {
                return Err(Error::CorruptBlob);
            }
            let mut file = fs::File::open(&destination)?;
            let mut buffer: [u8; 8192] = [0; 8192];
            for chunk in bytes.chunks(buffer.len()) {
                file.read_exact(&mut buffer[..chunk.len()])?;
                if &buffer[..chunk.len()] != chunk {
                    return Err(Error::CorruptBlob);
                }
            }
            return Ok(hash);
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    let mut temporary = tempfile::NamedTempFile::new_in(blobs)?;
    temporary
        .as_file()
        .set_permissions(fs::Permissions::from_mode(0o600))?;
    temporary.write_all(bytes)?;
    temporary.as_file().sync_all()?;
    temporary
        .persist_noclobber(&destination)
        .map_err(|error| error.error)?;
    fs::File::open(blobs)?.sync_all()?;
    Ok(hash)
}
