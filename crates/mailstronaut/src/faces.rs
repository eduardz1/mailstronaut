//! The pictures of the people in the list, if the user wants them looked up.
//!
//! Each address is asked for once and the answer kept next to the mail for a month, so that the
//! directory does not learn when mail arrives or is read. Until there is a picture, and for all
//! who have none, their initials stand there.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError},
    time::Duration,
};

use gpui::RenderImage;
use gpui::component::avatar::Avatar;
use mailstronaut_mail::faces::{Directory, Unavailable, key};
use tokio::{
    runtime::Handle,
    sync::{Semaphore, watch},
};

/// How long an answer is good for.
const KEPT: Duration = Duration::from_hours(30 * 24);
const AT_ONCE: usize = 4;
/// The largest side of a picture worth decoding, and the one it is kept in memory at.
const MOST: u32 = 2048;
const SHOWN: u32 = 96;

struct Inner {
    runtime: Handle,
    /// Without a place for the answers nothing is asked.
    root: Option<PathBuf>,
    /// Made for the first question.
    directory: OnceLock<Option<Directory>>,
    turns: Semaphore,
    /// Nothing while the user does not want pictures.
    asking: Mutex<Option<Known>>,
    arrived: watch::Sender<u64>,
}

/// Everybody asked about so far; without a picture until one arrives.
type Known = HashMap<String, Option<Arc<RenderImage>>>;

#[derive(Clone)]
pub struct Faces(Arc<Inner>);

impl Faces {
    /// Keeps the answers in `root`. Asks for nothing until told to.
    pub fn new(runtime: Handle, root: Option<PathBuf>) -> Self {
        Self(Arc::new(Inner {
            runtime,
            root,
            directory: OnceLock::new(),
            turns: Semaphore::new(AT_ONCE),
            asking: Mutex::new(None),
            arrived: watch::Sender::new(0),
        }))
    }

    fn asking(&self) -> MutexGuard<'_, Option<Known>> {
        self.0.asking.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Start or stop looking pictures up. What was kept goes when they are not wanted.
    pub fn configure(&self, wanted: bool) {
        let Some(root) = self.0.root.clone() else {
            return;
        };
        if wanted {
            self.asking().get_or_insert_with(HashMap::new);
        } else {
            *self.asking() = None;
            self.0.runtime.spawn_blocking(move || {
                // There is usually nothing to remove.
                _ = std::fs::remove_dir_all(root);
            });
        }
    }

    /// Changes whenever a picture has arrived.
    pub fn arrivals(&self) -> watch::Receiver<u64> {
        self.0.arrived.subscribe()
    }

    fn picture(&self, address: &str) -> Option<Arc<RenderImage>> {
        if let Some(known) = self.asking().as_ref()?.get(address) {
            return known.clone();
        }
        self.learn(address, None);
        let (faces, address) = (self.clone(), address.to_owned());
        self.0.runtime.spawn(async move {
            if let Some(picture) = faces.find(&key(&address)).await {
                faces.learn(&address, Some(picture));
                faces.0.arrived.send_modify(|count| *count += 1);
            }
        });
        None
    }

    fn learn(&self, address: &str, picture: Option<Arc<RenderImage>>) {
        if let Some(known) = &mut *self.asking() {
            known.insert(address.to_owned(), picture);
        }
    }

    /// The kept answer, or a new one if that is old.
    async fn find(&self, key: &str) -> Option<Arc<RenderImage>> {
        let root = self.0.root.as_ref()?;
        let file = root.join(key);
        let kept = tokio::fs::read(&file).await.ok();
        let age = async {
            let written = tokio::fs::metadata(&file).await.ok()?.modified().ok()?;
            written.elapsed().ok()
        }
        .await;
        let picture = if kept.is_some() && age.is_some_and(|age| age < KEPT) {
            kept
        } else if let Ok(answer) = self.ask(key).await {
            // An empty file says that there is no picture.
            let answer = answer.unwrap_or_default();
            _ = self.keep(root, &file, &answer).await;
            Some(answer)
        } else {
            kept
        }?;
        tokio::task::spawn_blocking(move || decode(&picture))
            .await
            .ok()?
    }

    async fn ask(&self, key: &str) -> Result<Option<Vec<u8>>, Unavailable> {
        let _turn = self.0.turns.acquire().await.map_err(|_| Unavailable)?;
        let directory = self.0.directory.get_or_init(|| Directory::new().ok());
        directory.as_ref().ok_or(Unavailable)?.picture(key).await
    }

    async fn keep(&self, root: &Path, file: &Path, answer: &[u8]) -> std::io::Result<()> {
        // Not after the user has changed their mind.
        if self.asking().is_none() {
            return Ok(());
        }
        tokio::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(root)
            .await?;
        let part = file.with_extension("part");
        tokio::fs::write(&part, answer).await?;
        tokio::fs::rename(part, file).await
    }
}

/// Somebody's picture, or their initials while there is none.
pub fn avatar(faces: Option<&Faces>, name: &str, address: Option<&str>) -> Avatar {
    let avatar = Avatar::new().name(crate::mailbox::face(name));
    match faces
        .zip(address)
        .and_then(|(faces, address)| faces.picture(address))
    {
        Some(picture) => avatar.src(picture),
        None => avatar,
    }
}

/// A picture as GPUI wants it: small, and blue first.
fn decode(bytes: &[u8]) -> Option<Arc<RenderImage>> {
    if bytes.is_empty() {
        return None;
    }
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MOST);
    limits.max_image_height = Some(MOST);
    limits.max_alloc = Some(u64::from(MOST) * u64::from(MOST) * 4);
    reader.limits(limits);
    let picture = reader.decode().ok()?;
    let mut pixels = if picture.width().max(picture.height()) > SHOWN {
        picture.thumbnail(SHOWN, SHOWN)
    } else {
        picture
    }
    .into_rgba8();
    for pixel in pixels.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Some(Arc::new(RenderImage::new([image::Frame::new(pixels)])))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn faces(root: &Path) -> (tokio::runtime::Runtime, Faces) {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let faces = Faces::new(runtime.handle().clone(), Some(root.join("faces")));
        (runtime, faces)
    }

    fn png() -> Vec<u8> {
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(200, 100, image::Rgba([255, 0, 10, 255]))
            .write_to(&mut bytes, image::ImageFormat::Png)
            .expect("encoded");
        bytes.into_inner()
    }

    #[test]
    fn a_picture_is_made_small_and_anything_else_is_refused() {
        let picture = decode(&png()).expect("picture");
        assert_eq!(picture.size(0).width.0, 96);
        assert_eq!(picture.as_bytes(0).expect("pixels")[..4], [10, 0, 255, 255]);
        for refused in [&b""[..], b"<svg/>", b"\x89PNG\r\n\x1a\nnothing"] {
            assert!(decode(refused).is_none());
        }
    }

    #[test]
    fn nobody_is_asked_about_and_nothing_is_kept_unless_pictures_are_wanted() {
        let root = tempfile::tempdir().expect("private folder");
        let (runtime, faces) = faces(root.path());
        assert!(faces.picture("ada@example.test").is_none());
        assert!(faces.asking().is_none());

        // A kept answer is used without asking again.
        let kept = root.path().join("faces");
        std::fs::create_dir(&kept).expect("folder");
        std::fs::write(kept.join(key("ada@example.test")), png()).expect("kept");
        std::fs::write(kept.join(key("bob@example.test")), b"").expect("kept");
        faces.configure(true);
        let mut arrivals = faces.arrivals();
        assert!(faces.picture("ada@example.test").is_none(), "not yet");
        assert!(faces.picture("bob@example.test").is_none());
        runtime
            .block_on(async {
                tokio::time::timeout(Duration::from_secs(10), arrivals.changed()).await
            })
            .expect("in time")
            .expect("arrived");
        assert!(faces.picture("ada@example.test").is_some());
        assert!(faces.picture("bob@example.test").is_none());

        faces.configure(false);
        assert!(faces.picture("ada@example.test").is_none());
        // The folder is removed in the background.
        runtime.block_on(async {
            for _ in 0..1000 {
                if !kept.exists() {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            panic!("the kept pictures are still there");
        });
    }
}
