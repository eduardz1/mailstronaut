//! The pictures of the people in the list and the logos of companies, if the user wants them
//! looked up.
//!
//! Each address and each company is asked for once and the answer kept next to the mail for a month, so that the
//! directory does not learn when mail arrives or is read. Until there is a picture, and for all
//! who have none, their initials stand there.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError},
    time::Duration,
};

use gpui::component::{Sizable as _, StyledExt as _, avatar::Avatar};
use gpui::{App, IntoElement, ParentElement as _, Pixels, RenderImage, Styled as _, div};
use image::RgbaImage;
use mailstronaut_mail::{
    faces::{Directory, Unavailable, key},
    logos::{self, Logos},
};
use resvg::{tiny_skia, usvg};
use tokio::{
    runtime::Handle,
    sync::{OnceCell, Semaphore, watch},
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
    logos: OnceLock<Option<Logos>>,
    turns: Semaphore,
    /// Nothing while the user does not want pictures.
    asking: Mutex<Option<Known>>,
    arrived: watch::Sender<u64>,
}

type Picture = Option<Arc<RenderImage>>;

#[derive(Default)]
struct Known {
    /// Everybody asked about so far; without a picture until one arrives.
    people: HashMap<String, Picture>,
    /// Many addresses of one company wait for the same logo.
    companies: HashMap<String, Arc<OnceCell<Picture>>>,
}

enum Question<'a> {
    Person(&'a str),
    Company(&'a str),
}

#[derive(Clone)]
pub struct Faces(Arc<Inner>);

impl Faces {
    /// Keeps the answers in `root`. Asks for nothing until told to.
    pub fn new(runtime: Handle, root: Option<PathBuf>) -> Self {
        Self(Arc::new(Inner {
            runtime,
            root,
            directory: OnceLock::new(),
            logos: OnceLock::new(),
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
            self.asking().get_or_insert_with(Known::default);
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

    fn picture(&self, address: &str) -> Picture {
        if let Some(known) = self.asking().as_ref()?.people.get(address) {
            return known.clone();
        }
        self.learn(address, None);
        let (faces, address) = (self.clone(), address.to_owned());
        self.0.runtime.spawn(async move {
            let mut picture = faces.find(Question::Person(&address)).await;
            if picture.is_none() {
                picture = faces.company(&address).await;
            }
            if picture.is_some() {
                faces.learn(&address, picture);
                faces.0.arrived.send_modify(|count| *count += 1);
            }
        });
        None
    }

    fn learn(&self, address: &str, picture: Picture) {
        if let Some(known) = &mut *self.asking() {
            known.people.insert(address.to_owned(), picture);
        }
    }

    /// The logo of the company that an address belongs to.
    async fn company(&self, address: &str) -> Picture {
        let domain = logos::domain(address)?;
        let logo = self
            .asking()
            .as_mut()
            .map(|known| known.companies.entry(domain.clone()).or_default().clone())?;
        logo.get_or_init(|| self.find(Question::Company(&domain)))
            .await
            .clone()
    }

    /// The kept answer, or a new one if that is old.
    async fn find(&self, question: Question<'_>) -> Picture {
        let root = self.0.root.as_ref()?;
        let (Question::Person(name) | Question::Company(name)) = question;
        let file = root.join(key(name));
        let kept = tokio::fs::read(&file).await.ok();
        let age = async {
            let written = tokio::fs::metadata(&file).await.ok()?.modified().ok()?;
            written.elapsed().ok()
        }
        .await;
        let picture = if kept.is_some() && age.is_some_and(|age| age < KEPT) {
            kept
        } else if let Ok(answer) = self.ask(question).await {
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

    async fn ask(&self, question: Question<'_>) -> Result<Option<Vec<u8>>, Unavailable> {
        let _turn = self.0.turns.acquire().await.map_err(|_| Unavailable)?;
        match question {
            Question::Person(address) => {
                let directory = self.0.directory.get_or_init(|| Directory::new().ok());
                let directory = directory.as_ref().ok_or(Unavailable)?;
                directory.picture(&key(address)).await
            }
            Question::Company(domain) => {
                let logos = self.0.logos.get_or_init(|| Logos::new().ok());
                logos.as_ref().ok_or(Unavailable)?.logo(domain).await
            }
        }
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
pub fn avatar(
    faces: Option<&Faces>,
    name: &str,
    address: Option<&str>,
    size: Pixels,
    cx: &App,
) -> impl IntoElement + use<> {
    let name = crate::mailbox::face(name);
    let picture = faces
        .zip(address)
        .and_then(|(faces, address)| faces.picture(address));
    let place = div().flex_none().size(size);
    if let Some(picture) = picture {
        return place.child(Avatar::new().name(name).with_size(size).src(picture));
    }
    // Kit draws initials too, but in colours of its own.
    let (behind, ink) = crate::look::face(&name, cx);
    place
        .relative()
        .rounded_full()
        .bg(behind)
        .shadow(vec![crate::look::lying(cx)])
        .children(
            crate::look::sunlit().map(|light| div().absolute().inset_0().rounded_full().bg(light)),
        )
        .flex()
        .items_center()
        .justify_center()
        .text_size(size * 0.38)
        .line_height(size)
        .font_medium()
        .text_color(ink)
        .child(initials(&name))
}

/// The first letters of the first two words, or of the only one.
fn initials(name: &str) -> String {
    let words = name.split(' ').filter_map(|word| word.chars().next());
    let mut letters: String = words.take(2).collect();
    if letters.chars().count() < 2 {
        letters = name.chars().take(2).collect();
    }
    letters.to_uppercase()
}

/// A picture as GPUI wants it: small, and blue first.
fn decode(bytes: &[u8]) -> Picture {
    let mut pixels = if bytes.starts_with(b"<") || bytes.starts_with(b"\xef\xbb\xbf<") {
        draw(std::str::from_utf8(bytes).ok()?)?
    } else {
        read(bytes)?
    };
    for pixel in pixels.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Some(Arc::new(RenderImage::new([image::Frame::new(pixels)])))
}

fn read(bytes: &[u8]) -> Option<RgbaImage> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MOST);
    limits.max_image_height = Some(MOST);
    limits.max_alloc = Some(u64::from(MOST) * u64::from(MOST) * 4);
    reader.limits(limits);
    let picture = reader.decode().ok()?;
    let picture = if picture.width().max(picture.height()) > SHOWN {
        picture.thumbnail(SHOWN, SHOWN)
    } else {
        picture
    };
    Some(picture.into_rgba8())
}

/// Draw a logo on white. It comes from a stranger, so it may not name any file, and not repeat
/// its parts so often that drawing it would never end.
fn draw(logo: &str) -> Option<RgbaImage> {
    const REPEATED: usize = 16;
    if logo.contains("<!ENTITY") || logo.matches("<use").count() > REPEATED {
        return None;
    }
    let options = usvg::Options {
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _| None),
            resolve_string: Box::new(|_, _| None),
        },
        ..usvg::Options::default()
    };
    let logo = usvg::Tree::from_str(logo, &options)
        .ok()
        .filter(|logo| logo.root().has_children())?;
    let mut canvas = tiny_skia::Pixmap::new(SHOWN, SHOWN)?;
    canvas.fill(tiny_skia::Color::WHITE);
    let side = f32::from(u16::try_from(SHOWN).ok()?);
    let (width, height) = (logo.size().width(), logo.size().height());
    let scale = side / width.max(height);
    let place = tiny_skia::Transform::from_scale(scale, scale).post_translate(
        width.mul_add(-scale, side) / 2.,
        height.mul_add(-scale, side) / 2.,
    );
    resvg::render(&logo, place, &mut canvas.as_mut());
    RgbaImage::from_raw(SHOWN, SHOWN, canvas.take())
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
    fn a_logo_is_drawn_whole_on_white_and_reads_no_file() {
        let logo = |inside: &str| {
            format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="0 0 20 10">{inside}</svg>"#
            )
        };
        let red = logo(r##"<rect width="20" height="10" fill="#ff000a"/>"##);
        let picture = decode(red.as_bytes()).expect("logo");
        let pixels = picture.as_bytes(0).expect("pixels");
        assert_eq!(picture.size(0).width.0, 96);
        assert_eq!(pixels[..4], [255; 4], "beside the logo");
        let middle = (48 * 96 + 48) * 4;
        assert_eq!(pixels[middle..middle + 4], [10, 0, 255, 255]);

        let root = tempfile::tempdir().expect("private folder");
        let file = root.path().join("private.png");
        std::fs::write(&file, png()).expect("file");
        let peeking = logo(&format!(
            r#"<image width="20" height="10" xlink:href="{}"/>"#,
            file.display()
        ));
        assert!(decode(peeking.as_bytes()).is_none());
        assert!(decode(logo(&"<use xlink:href='#a'/>".repeat(17)).as_bytes()).is_none());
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
        for nothing in ["bob@example.test", "example.test"] {
            std::fs::write(kept.join(key(nothing)), b"").expect("kept");
        }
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
