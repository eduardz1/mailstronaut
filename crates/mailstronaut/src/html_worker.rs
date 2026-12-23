//! One retained passive document on its own thread; latest request, bounded replies.

use std::sync::Arc;

use mailstronaut_core::mime::{InlineRaster, Projection};
use mailstronaut_render::{Document, Frame, InlineImage, Link, RemoteImage, View};
use tokio::sync::{mpsc, watch};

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
}

pub enum Reply {
    /// Whether the pointer is over something that a click would open.
    OverLink {
        epoch: u64,
        over: bool,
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
        result: Result<Frame, ()>,
    },
    Retired,
}

pub fn start(runtime: &tokio::runtime::Handle) -> std::io::Result<Worker> {
    let (sender, requests) = watch::channel(None);
    let (pointer, position) = watch::channel(None);
    let (replies, receiver) = mpsc::channel(1);
    let runtime = runtime.clone();
    std::thread::Builder::new()
        .name("mailstronaut-html".into())
        .stack_size(mailstronaut_render::LAYOUT_STACK)
        .spawn(move || run(&runtime, requests, position, &replies))?;
    Ok(Worker {
        requests: sender,
        pointer,
        replies: receiver,
    })
}

struct Active {
    epoch: u64,
    content: Arc<Content>,
    prepared: Result<Document, mailstronaut_render::Error>,
    translation: Option<Arc<Vec<Vec<String>>>>,
}

impl Active {
    fn new(request: &Request) -> Self {
        Self {
            epoch: request.epoch,
            content: request.content.clone(),
            prepared: request.content.prepare(),
            translation: None,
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
            over: document.link_at(view, x, y).is_some(),
        })
    }
}

/// Wait for work; true means a request, false that only the pointer moved.
async fn next(
    requests: &mut watch::Receiver<Option<Request>>,
    pointer: &mut watch::Receiver<Pointer>,
) -> Option<bool> {
    tokio::select! {
        biased;
        changed = requests.changed() => changed.ok().map(|()| true),
        Ok(()) = pointer.changed() => Some(false),
    }
}

fn run(
    runtime: &tokio::runtime::Handle,
    mut requests: watch::Receiver<Option<Request>>,
    mut pointer: watch::Receiver<Pointer>,
    replies: &mpsc::Sender<Reply>,
) {
    let mut active: Option<Active> = None;
    let mut painted: Option<View> = None;
    while let Some(requested) = runtime.block_on(next(&mut requests, &mut pointer)) {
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
                    document
                        .paint(request.view)
                        .map(|mut frame| {
                            // GPUI uses BGRA. Convert on the owner thread, never in a UI callback.
                            for pixel in frame.pixels.as_chunks_mut::<4>().0 {
                                pixel.swap(0, 2);
                            }
                            frame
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
mod tests {
    use super::*;
    use image::ImageEncoder as _;
    use std::time::Duration;

    fn source(image: bool) -> Arc<Content> {
        let mut raw = b"MIME-Version: 1.0\r\nContent-Type: multipart/related; boundary=x\r\n\r\n--x\r\nContent-Type: text/html\r\n\r\n<style>body{margin:0;background:blue}</style><img src='cid:shared' width='8' height='8'>\r\n".to_vec();
        if image {
            let mut png = Vec::new();
            image::codecs::png::PngEncoder::new(&mut png)
                .write_image(
                    &[255, 0, 0, 255].repeat(64),
                    8,
                    8,
                    image::ExtendedColorType::Rgba8,
                )
                .expect("synthetic PNG");
            raw.extend_from_slice(b"--x\r\nContent-Type: image/png\r\nContent-ID: <shared>\r\nContent-Transfer-Encoding: binary\r\n\r\n");
            raw.extend_from_slice(&png);
            raw.extend_from_slice(b"\r\n");
        }
        raw.extend_from_slice(b"--x--\r\n");
        Arc::new(Content::Mail(Arc::new(
            mailstronaut_core::mime::project(&raw).expect("synthetic MIME"),
        )))
    }

    fn request(serial: u64, content: Arc<Content>) -> Request {
        Request {
            serial,
            epoch: serial,
            content,
            translation: None,
            view: View {
                width: 64,
                height: 64,
                window_height: 64,
                scale: 1.0,
                dark: false,
                paper: [255; 3],
                quote: true,
                scroll_x: 0.0,
                scroll_y: 0.0,
            },
            action: Action::Paint,
        }
    }

    async fn reply(receiver: &mut mpsc::Receiver<Reply>) -> Reply {
        tokio::time::timeout(Duration::from_secs(5), receiver.recv())
            .await
            .expect("bounded render")
            .expect("live worker")
    }

    #[tokio::test]
    async fn switching_mime_sources_retires_images_and_hidden_source_data() {
        let Worker {
            requests: sender,
            replies: mut receiver,
            ..
        } = start(&tokio::runtime::Handle::current()).expect("worker");
        let a = source(true);
        sender.send_replace(Some(request(1, a)));
        let Reply::Painted {
            serial: 1,
            result: Ok(frame),
            ..
        } = reply(&mut receiver).await
        else {
            panic!("rendered A");
        };
        let red = |frame: &Frame| {
            let pixels = frame.pixels.as_chunks::<4>().0;
            pixels.contains(&[0, 0, 255, 255])
        };
        assert!(red(&frame), "transfer-decoded local red raster, in BGRA");
        let b = source(false);
        let weak = Arc::downgrade(&b);
        sender.send_replace(Some(request(2, b)));
        let Reply::Painted {
            serial: 2,
            result: Ok(frame),
            ..
        } = reply(&mut receiver).await
        else {
            panic!("rendered B");
        };
        assert_eq!(&frame.pixels[..4], &[255, 0, 0, 255], "the page is blue");
        assert!(!red(&frame), "B cannot reuse A's same-named image");
        sender.send_replace(None);
        assert!(matches!(reply(&mut receiver).await, Reply::Retired));
        assert!(
            weak.upgrade().is_none(),
            "hidden worker releases the immutable original source"
        );
        drop(sender);
        assert!(
            tokio::time::timeout(Duration::from_secs(5), receiver.recv())
                .await
                .expect("worker shutdown")
                .is_none()
        );
    }

    #[tokio::test]
    async fn queued_geometry_coalesces_before_rendering_and_output_remains_bounded() {
        let (sender, input) = watch::channel(None);
        let (output, mut receiver) = mpsc::channel(1);
        let content = source(false);
        for serial in 1..=100 {
            let mut work = request(serial, content.clone());
            work.view.width = 100;
            work.view.scale = 2.0;
            sender.send_replace(Some(work));
        }
        let runtime = tokio::runtime::Handle::current();
        let thread =
            std::thread::spawn(move || run(&runtime, input, watch::channel(None).1, &output));
        let Reply::Painted {
            serial: 100,
            view,
            result: Ok(frame),
            ..
        } = reply(&mut receiver).await
        else {
            panic!("latest request only");
        };
        assert_eq!(view.scale, 2.0);
        assert_eq!(frame.width, 100);
        assert_eq!(frame.pixels.len(), 100 * 64 * 4);
        assert!(
            receiver.try_recv().is_err(),
            "superseded requests create no backlog"
        );
        drop(sender);
        assert!(
            tokio::time::timeout(Duration::from_secs(5), receiver.recv())
                .await
                .expect("closed worker")
                .is_none()
        );
        thread.join().expect("owner thread terminated");
    }

    #[tokio::test]
    async fn drag_selection_never_activates_a_link_or_reads_text_from_a_retired_source() {
        let raw = b"Content-Type: text/html\r\n\r\n<style>body,p{margin:0}p{font:14px monospace;line-height:20px}</style><p><a href='https://example.test/'>First</a></p><p>Last</p>";
        let selected = Arc::new(Content::Mail(Arc::new(
            mailstronaut_core::mime::project(raw).expect("synthetic linked mail"),
        )));
        let Worker {
            requests: sender,
            replies: mut receiver,
            ..
        } = start(&tokio::runtime::Handle::current()).expect("worker");
        let mut work = request(1, selected);
        sender.send_replace(Some(work.clone()));
        assert!(matches!(
            reply(&mut receiver).await,
            Reply::Painted { result: Ok(_), .. }
        ));
        work.action = Action::Select {
            anchor: (0.1, 9.),
            focus: (63., 29.),
        };
        sender.send_replace(Some(work.clone()));
        let Reply::Painted {
            selected_text,
            result: Ok(_),
            ..
        } = reply(&mut receiver).await
        else {
            panic!("drag must only produce a highlighted frame");
        };
        assert_eq!(selected_text.as_deref(), Some("First Last"));
        work.content = source(false);
        work.epoch += 1;
        sender.send_replace(Some(work));
        assert!(matches!(
            reply(&mut receiver).await,
            Reply::Painted {
                epoch: 2,
                selected_text: None,
                result: Ok(_),
                ..
            }
        ));
    }

    #[tokio::test]
    async fn a_link_always_belongs_to_the_message_and_layout_it_was_asked_for() {
        fn linked(target: &str) -> Arc<Content> {
            let raw = format!(
                "Content-Type: text/html\r\n\r\n<style>body{{margin:0;}}a{{display:block;width:100px;height:40px}}</style><a href='https://{target}.example.test/'>Open</a>"
            );
            Arc::new(Content::Mail(Arc::new(
                mailstronaut_core::mime::project(raw.as_bytes()).expect("synthetic source"),
            )))
        }
        let Worker {
            requests: sender,
            replies: mut receiver,
            ..
        } = start(&tokio::runtime::Handle::current()).expect("worker");
        let a = linked("a");
        sender.send_replace(Some(request(1, a.clone())));
        let Reply::Painted {
            result: Ok(frame), ..
        } = reply(&mut receiver).await
        else {
            panic!("A frame");
        };
        let mut hit = request(1, a);
        hit.action = Action::Link {
            point: (10., 10.),
            clear_highlight: false,
        };
        sender.send_replace(Some(hit));
        let Reply::Link {
            link: Some(link), ..
        } = reply(&mut receiver).await
        else {
            panic!("explicit A link hit");
        };
        assert_eq!(link, frame.links[0]);
        let b = linked("b");
        for (serial, width) in [(2, 64), (3, 100)] {
            // Neither the previous message nor a previous size can answer for this one.
            let mut hit = request(serial, b.clone());
            hit.view.width = width;
            hit.action = Action::Link {
                point: (10., 10.),
                clear_highlight: false,
            };
            sender.send_replace(Some(hit));
            let Reply::Link {
                link: Some(link), ..
            } = reply(&mut receiver).await
            else {
                panic!("explicit B link hit");
            };
            assert_eq!(link.as_str(), "https://b.example.test/");
            assert!(matches!(
                reply(&mut receiver).await,
                Reply::Painted { result: Ok(_), .. }
            ));
        }
        sender.send_replace(None);
        assert!(matches!(reply(&mut receiver).await, Reply::Retired));
    }

    #[tokio::test]
    async fn the_pointer_is_over_a_link_only_in_the_message_on_screen() {
        let raw = b"Content-Type: text/html\r\n\r\n<style>body{margin:0}a,p{display:block;margin:0;width:60px;height:30px}</style><a href='https://example.test/'>Open</a><p>Text</p>";
        let content = Arc::new(Content::Mail(Arc::new(
            mailstronaut_core::mime::project(raw).expect("synthetic linked mail"),
        )));
        let mut worker = start(&tokio::runtime::Handle::current()).expect("worker");
        worker.requests.send_replace(Some(request(4, content)));
        assert!(matches!(
            reply(&mut worker.replies).await,
            Reply::Painted { result: Ok(_), .. }
        ));
        for (point, expected) in [((10., 10.), true), ((10., 45.), false), ((20., 10.), true)] {
            worker.pointer.send_replace(Some((4, point)));
            let Reply::OverLink { epoch: 4, over } = reply(&mut worker.replies).await else {
                panic!("pointer answer");
            };
            assert_eq!(over, expected, "{point:?}");
        }
        // Nothing is said about a message that has been left.
        worker.pointer.send_replace(Some((3, (10., 10.))));
        worker.requests.send_replace(None);
        assert!(matches!(reply(&mut worker.replies).await, Reply::Retired));
    }
}
