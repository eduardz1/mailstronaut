//! Lays out and draws the open message on a thread of its own, always for the latest request.

use std::{
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};

use mailstronaut_core::mime::{InlineRaster, Projection};
use mailstronaut_render::{Document, Frame, InlineImage, Link, RemoteImage, View};
use tokio::sync::{Semaphore, mpsc, watch};

mod strips;

pub use strips::Strip;

const DEMO_HTML: &str = "<style>body{font:17px sans-serif;margin:32px;color:#243044;background:#fff}h1{font-size:30px}td{padding:18px}@media(prefers-color-scheme:dark){body{background:#20242b;color:#edf1fa}}</style><h1>A little more space for your mail.</h1><p>This synthetic email is laid out by Blitz and painted by Vello CPU.</p><table style='width:100%;border-collapse:collapse'><tr><td style='background:#dce9ff;color:#173b73'>Native Wayland</td><td style='background:#e1f2e8;color:#164c34'>Rust throughout</td></tr></table><p>Tables, inline CSS and Unicode: Bonjour · Ciao · 世界.</p><p><img src='cid:demo-badge' width='96' height='32' alt='Local raster image'> Message-local PNG · no fetching.</p>";

pub enum Content {
    Demo,
    Mail(Arc<Projection>),
    /// A message with the images from the web that its reader asked for, by address.
    WithWebImages(Arc<Projection>, Vec<(String, Vec<u8>)>),
}

impl Content {
    /// The paragraphs of the message, in the order its page takes a translation of them.
    pub fn passages(&self) -> Option<Vec<mailstronaut_render::Passage>> {
        Some(self.prepare().ok()?.passages())
    }

    fn prepare(&self) -> Result<Document, mailstronaut_render::Error> {
        let (html, images) = match self {
            Self::Demo => (
                std::borrow::Cow::Borrowed(DEMO_HTML),
                vec![InlineRaster {
                    content_id: "demo-badge".into(),
                    bytes: include_bytes!("../../../assets/inline-fixture.png").to_vec(),
                }],
            ),
            Self::Mail(message) | Self::WithWebImages(message, _) => (
                message
                    .page()
                    .ok_or(mailstronaut_render::Error::ContentLimit)?
                    .into(),
                message.inline_rasters().unwrap_or_default(),
            ),
        };
        let borrowed: Vec<_> = images
            .iter()
            .map(|image| InlineImage {
                content_id: &image.content_id,
                bytes: &image.bytes,
            })
            .collect();
        let web = match self {
            Self::WithWebImages(_, images) => images.as_slice(),
            Self::Demo | Self::Mail(_) => &[],
        };
        let web: Vec<_> = web
            .iter()
            .map(|(url, bytes)| RemoteImage { url, bytes })
            .collect();
        Document::with_remote(&html, &borrowed, &web)
    }
}

#[derive(Clone)]
pub struct Request {
    pub serial: u64,
    pub epoch: u64,
    pub content: Arc<Content>,
    /// Texts to show in place of the first passages, or none to show the original.
    pub translation: Option<Arc<Vec<Vec<String>>>>,
    pub view: View,
    pub action: Action,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Action {
    Paint,
    Link {
        point: (f64, f64),
        clear_highlight: bool,
    },
    Select {
        anchor: (f64, f64),
        focus: (f64, f64),
    },
}

/// Where the pointer rests in the document of one opened message.
pub type Pointer = Option<(u64, (f64, f64))>;

/// The owner's ends of the worker's channels.
pub struct Worker {
    pub requests: watch::Sender<Option<Request>>,
    /// Kept apart from requests, so that moving the pointer never replaces one.
    pub pointer: watch::Sender<Pointer>,
    pub replies: mpsc::Receiver<Reply>,
    pub busy: Busy,
}

/// Since when the worker has been at one request. A message can be made to take minutes, and
/// nothing can stop a thread from outside.
#[derive(Clone, Default)]
pub struct Busy(Arc<Mutex<Option<Instant>>>);

impl Busy {
    pub fn longer_than(&self, limit: Duration) -> bool {
        let since = *self.0.lock().unwrap_or_else(PoisonError::into_inner);
        since.is_some_and(|since| since.elapsed() > limit)
    }

    fn set(&self, since: Option<Instant>) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = since;
    }
}

/// Workers that were given up on still use memory until they are done, so there can only be a few.
static PLACES: Semaphore = Semaphore::const_new(8);

pub enum Reply {
    /// What a click where the pointer rests would open.
    OverLink {
        epoch: u64,
        link: Option<Link>,
    },
    Link {
        serial: u64,
        epoch: u64,
        link: Option<Link>,
    },
    Painted {
        serial: u64,
        epoch: u64,
        view: View,
        selected_text: Option<String>,
        /// The page, with its pixels in strips.
        result: Result<(Frame, Vec<Strip>), ()>,
    },
    Retired,
}

pub fn start(runtime: &tokio::runtime::Handle) -> std::io::Result<Worker> {
    let (sender, requests) = watch::channel(None);
    let (pointer, position) = watch::channel(None);
    let (replies, receiver) = mpsc::channel(1);
    let runtime = runtime.clone();
    let busy = Busy::default();
    let own = busy.clone();
    let place = PLACES.try_acquire().map_err(std::io::Error::other)?;
    std::thread::Builder::new()
        .name("mailstronaut-html".into())
        .stack_size(mailstronaut_render::LAYOUT_STACK)
        .spawn(move || {
            run(&runtime, requests, position, &replies, &own);
            drop(place);
        })?;
    Ok(Worker {
        requests: sender,
        pointer,
        replies: receiver,
        busy,
    })
}

struct Active {
    epoch: u64,
    content: Arc<Content>,
    prepared: Result<Document, mailstronaut_render::Error>,
    translation: Option<Arc<Vec<Vec<String>>>>,
    /// What was painted last.
    strips: Vec<Strip>,
}

impl Active {
    fn new(request: &Request) -> Self {
        Self {
            epoch: request.epoch,
            content: request.content.clone(),
            prepared: request.content.prepare(),
            translation: None,
            strips: Vec::new(),
        }
    }

    /// Show this translation, or the original. Returns whether the page changed.
    fn speak(&mut self, translation: Option<&Arc<Vec<Vec<String>>>>) -> bool {
        let same = match (&self.translation, translation) {
            (None, None) => true,
            (Some(shown), Some(wanted)) => Arc::ptr_eq(shown, wanted),
            _ => false,
        };
        if !same {
            self.translation = translation.cloned();
            if let Ok(document) = &mut self.prepared {
                document.rewrite(translation.map_or(&[], |texts| texts.as_slice()));
            }
        }
        !same
    }

    /// Only what is on screen can be pointed at, in the layout it was painted with.
    fn over_link(&mut self, view: View, (epoch, (x, y)): (u64, (f64, f64))) -> Option<Reply> {
        let document = self.prepared.as_mut().ok()?;
        (epoch == self.epoch).then(|| Reply::OverLink {
            epoch,
            link: document.link_at(view, x, y),
        })
    }
}

/// Wait for work; true means a request, false that only the pointer moved.
async fn next(
    requests: &mut watch::Receiver<Option<Request>>,
    pointer: &mut watch::Receiver<Pointer>,
    busy: &Busy,
) -> Option<bool> {
    busy.set(None);
    let requested = tokio::select! {
        biased;
        changed = requests.changed() => changed.ok().map(|()| true),
        Ok(()) = pointer.changed() => Some(false),
    };
    busy.set(Some(Instant::now()));
    requested
}

fn run(
    runtime: &tokio::runtime::Handle,
    mut requests: watch::Receiver<Option<Request>>,
    mut pointer: watch::Receiver<Pointer>,
    replies: &mpsc::Sender<Reply>,
    busy: &Busy,
) {
    let mut active: Option<Active> = None;
    let mut painted: Option<View> = None;
    while let Some(requested) = runtime.block_on(next(&mut requests, &mut pointer, busy)) {
        if !requested {
            let position = *pointer.borrow_and_update();
            let shown = active.as_mut().zip(painted);
            let answer = shown.and_then(|(active, view)| active.over_link(view, position?));
            if answer.is_some_and(|answer| replies.blocking_send(answer).is_err()) {
                break;
            }
            continue;
        }
        let Some(request) = requests.borrow_and_update().clone() else {
            active = None;
            if replies.blocking_send(Reply::Retired).is_err() {
                break;
            }
            continue;
        };
        if active
            .as_ref()
            .is_none_or(|active| !Arc::ptr_eq(&active.content, &request.content))
        {
            active = Some(Active::new(&request));
            painted = None;
        }
        if let Some(active) = &mut active {
            active.epoch = request.epoch;
            if active.speak(request.translation.as_ref()) {
                painted = None;
            }
        }
        if let Action::Link {
            point: (x, y),
            clear_highlight,
        } = request.action
        {
            let link = active
                .as_mut()
                .and_then(|active| active.prepared.as_mut().ok()?.link_at(request.view, x, y));
            if matches!(requests.has_changed(), Ok(false))
                && replies
                    .blocking_send(Reply::Link {
                        serial: request.serial,
                        epoch: request.epoch,
                        link,
                    })
                    .is_err()
            {
                break;
            }
            // A click may have replaced a queued raster request; still produce that raster.
            if !clear_highlight && painted == Some(request.view) {
                continue;
            }
        }
        let mut selected_text = None;
        let result = active
            .as_mut()
            .map_or(Err(()), |active| match &mut active.prepared {
                Ok(document) => {
                    if let Action::Select { anchor, focus } = request.action {
                        selected_text = document.select_text(request.view, anchor, focus);
                    } else {
                        document.clear_selection();
                    }
                    #[cfg(test)]
                    crate::counts::add(crate::counts::Count::Page);
                    document
                        .paint(request.view)
                        .map(|mut frame| {
                            let strips =
                                strips::cut(&mut frame, request.view.scale, &active.strips);
                            active.strips.clone_from(&strips);
                            (frame, strips)
                        })
                        .map_err(|_| ())
                }
                Err(_) => Err(()),
            });
        painted = result.is_ok().then_some(request.view);
        // Every raster of the message still on screen is worth showing while scrolling;
        // one for a message the reader has left is not.
        let current = requests
            .borrow()
            .as_ref()
            .is_some_and(|latest| latest.epoch == request.epoch);
        if !current || requests.has_changed().is_err() {
            continue;
        }
        if replies
            .blocking_send(Reply::Painted {
                serial: request.serial,
                epoch: request.epoch,
                view: request.view,
                selected_text,
                result,
            })
            .is_err()
        {
            break;
        }
    }
}

#[cfg(test)]
mod tests;
