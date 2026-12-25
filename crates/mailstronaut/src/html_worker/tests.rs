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

fn pixels(page: &[Strip]) -> Vec<u8> {
    page[0].image.as_bytes(0).expect("pixels").to_vec()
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
        result: Ok((_, page)),
        ..
    } = reply(&mut receiver).await
    else {
        panic!("rendered A");
    };
    let red = |page: &[Strip]| {
        let pixels = pixels(page);
        pixels.as_chunks::<4>().0.contains(&[0, 0, 255, 255])
    };
    assert!(red(&page), "transfer-decoded local red raster, in BGRA");
    let b = source(false);
    let weak = Arc::downgrade(&b);
    sender.send_replace(Some(request(2, b)));
    let Reply::Painted {
        serial: 2,
        result: Ok((_, page)),
        ..
    } = reply(&mut receiver).await
    else {
        panic!("rendered B");
    };
    assert_eq!(&pixels(&page)[..4], &[255, 0, 0, 255], "the page is blue");
    assert!(!red(&page), "B cannot reuse A's same-named image");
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
    let thread = std::thread::spawn(move || {
        run(
            &runtime,
            input,
            watch::channel(None).1,
            &output,
            &Busy::default(),
        );
    });
    let Reply::Painted {
        serial: 100,
        view,
        result: Ok((frame, page)),
        ..
    } = reply(&mut receiver).await
    else {
        panic!("latest request only");
    };
    assert_eq!(view.scale, 2.0);
    assert_eq!(frame.width, 100);
    assert_eq!(pixels(&page).len(), 100 * 64 * 4);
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
        result: Ok((frame, _)),
        ..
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
    let there = Some("https://example.test/");
    for (point, expected) in [((10., 10.), there), ((10., 45.), None), ((20., 10.), there)] {
        worker.pointer.send_replace(Some((4, point)));
        let Reply::OverLink { epoch: 4, link } = reply(&mut worker.replies).await else {
            panic!("pointer answer");
        };
        assert_eq!(link.as_ref().map(Link::as_str), expected, "{point:?}");
    }
    // Nothing is said about a message that has been left.
    worker.pointer.send_replace(Some((3, (10., 10.))));
    worker.requests.send_replace(None);
    assert!(matches!(reply(&mut worker.replies).await, Reply::Retired));
}

#[tokio::test]
async fn a_page_that_is_scrolled_keeps_the_pictures_it_has() {
    let raw = b"Content-Type: text/html\r\n\r\n<style>body{margin:0}p{margin:0;height:100px}</style><p>1<p>2<p>3<p>4<p>5<p>6<p>7<p>8<p>9<p>10<p>11<p>12<p>13<p>14<p>15<p>16";
    let content = Arc::new(Content::Mail(Arc::new(
        mailstronaut_core::mime::project(raw).expect("synthetic mail"),
    )));
    let mut worker = start(&tokio::runtime::Handle::current()).expect("worker");
    let mut pages = Vec::new();
    for (serial, scroll_y) in [(1, 0.), (2, 300.4), (3, 9000.)] {
        let mut work = request(serial, content.clone());
        (work.view.height, work.view.window_height) = (1000, 300);
        work.view.scroll_y = scroll_y;
        worker.requests.send_replace(Some(work));
        let Reply::Painted {
            result: Ok((frame, page)),
            ..
        } = reply(&mut worker.replies).await
        else {
            panic!("a page");
        };
        assert_eq!((frame.height, frame.origin_y.fract()), (1000, 0.));
        let tops: Vec<_> = page.iter().map(|strip| strip.top).collect();
        pages.push((tops, page));
    }
    let [(first, one), (second, two), (last, _)] = pages.try_into().ok().expect("three pages");
    assert_eq!(first, [0, 256, 512, 768]);
    assert_eq!(second, [300, 512, 768, 1024, 1280]);
    assert_eq!(last, [600, 768, 1024, 1280, 1536], "the end of the page");
    assert!(Arc::ptr_eq(&one[2].image, &two[1].image));
}
