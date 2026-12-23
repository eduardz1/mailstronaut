use gpui::Bounds;

use super::*;

fn visible(width: f32, height: f32, scale: f32, x: f32, y: f32) -> Visible {
    Visible {
        shown: Shown {
            bounds: Bounds::new(point(px(500.), px(200.)), gpui::size(px(width), px(height))),
            offset: point(px(x), px(y)),
        },
        window: px(height),
        scale,
        dark: true,
        paper: [10; 3],
        quote: false,
    }
}

#[test]
fn a_raster_surrounds_the_window_and_stays_within_physical_bounds() {
    let view = visible(600., 400., 2.0, -30., -900.)
        .tile()
        .expect("valid native geometry");
    assert_eq!(
        (view.width, view.window_height, view.height),
        (1200, 800, 2400)
    );
    assert_eq!((view.scroll_x, view.scroll_y), (30.0, 500.0));
    assert!(view.dark);
    // Overscroll above the start cannot request a negative position.
    let top = visible(600., 400., 1.0, 4., 9.).tile().expect("clamped");
    assert_eq!((top.scroll_x, top.scroll_y), (0.0, 0.0));
    let large = visible(2000., 1300., 2.0, 0., 0.)
        .tile()
        .expect("large window");
    assert!(u64::from(large.width) * u64::from(large.height) <= mailstronaut_render::MAX_PIXELS);
    assert!(large.height >= large.window_height);
    for invalid in [
        visible(600., 400., f32::NAN, 0., 0.),
        visible(600., 400., 0.49, 0., 0.),
        visible(600., 400., 8.01, 0., 0.),
        visible(0., 400., 1.0, 0., 0.),
        visible(f32::NAN, 400., 1.0, 0., 0.),
        visible(600., f32::INFINITY, 1.0, 0., 0.),
        visible(4097., 1., 1.0, 0., 0.),
        visible(1., 4097., 1.0, 0., 0.),
        visible(600., 400., 1.0, f32::NAN, 0.),
        visible(600., 400., 1.0, 0., f32::NEG_INFINITY),
    ] {
        assert!(invalid.tile().is_none());
    }
}

#[test]
fn a_page_partly_scrolled_away_asks_for_the_part_in_the_window() {
    // 3,000 pixels of page in a 400-pixel window, scrolled so that 100 of them show.
    let page = Bounds::new(point(px(20.), px(300.)), gpui::size(px(600.), px(3000.)));
    let window = Bounds::new(point(px(0.), px(0.)), gpui::size(px(700.), px(400.)));
    let shown = Shown::new(page, px(0.), window);
    assert_eq!(shown.bounds.size, gpui::size(px(600.), px(100.)));
    assert_eq!(shown.offset, point(px(0.), px(0.)));
    let up = Bounds::new(point(px(20.), px(-900.)), page.size);
    let shown = Shown::new(up, px(-30.), window);
    assert_eq!(shown.bounds.size, gpui::size(px(600.), px(400.)));
    assert_eq!(shown.offset, point(px(-30.), px(-900.)));
    let visible = Visible {
        shown,
        window: px(400.),
        ..visible(1., 1., 1.0, 0., 0.)
    };
    let view = visible.tile().expect("tile");
    assert_eq!((view.window_height, view.height), (400, 1200));
    assert!((view.scroll_y - 500.0).abs() < 0.01);
}

#[test]
fn small_scrolls_reuse_the_raster_and_document_ends_never_ask_for_more() {
    let extent = (600.0, 5000.0);
    let tile = visible(600., 400., 1.0, 0., -1000.).tile().expect("tile");
    assert_eq!((tile.scroll_y, tile.height), (600.0, 1200));
    for (scroll, reused) in [
        (-1000., true),
        (-1150., true),
        (-820., true),
        (-1300., false),
        (-700., false),
    ] {
        assert_eq!(
            visible(600., 400., 1.0, 0., scroll).surrounded_by(&tile, extent),
            reused,
            "{scroll}"
        );
    }
    let end = visible(600., 400., 1.0, 0., -4600.);
    assert!(end.surrounded_by(&end.tile().expect("end"), extent));
    let short = visible(600., 400., 1.0, 0., 0.);
    assert!(short.surrounded_by(&short.tile().expect("short"), (600.0, 90.0)));
}

#[test]
fn a_raster_moves_with_the_scroll_position_on_whole_pixels() {
    let tile = Tile {
        view: visible(600., 400., 2.0, 0., -900.).tile().expect("tile"),
        origin: (0.0, 500.0),
        image: Arc::new(RenderImage::new(Vec::<image::Frame>::new())),
        has_quote: false,
    };
    let place = visible(600., 400., 2.0, 0., -900.3).place(&tile);
    assert_eq!(place.origin, point(px(500.), px(-200.5)));
    assert_eq!(place.size, gpui::size(px(600.), px(1200.)));
}
