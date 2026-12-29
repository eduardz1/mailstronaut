//! Whether windows can be of glass. The compositor blurs what is behind them, for which there are
//! Wayland protocols. Without blur the words behind a window would be mixed with its own.

use wayland_client::{
    Connection, Dispatch, QueueHandle,
    globals::{GlobalListContents, registry_queue_init},
    protocol::wl_registry::{Event, WlRegistry},
};

/// The protocols for blurring that GPUI speaks.
const BLURRING: [&str; 2] = [
    "ext_background_effect_manager_v1",
    "org_kde_kwin_blur_manager",
];

/// Whether the compositor can blur what is behind a window.
pub(super) fn blurs() -> bool {
    struct Asked;
    impl Dispatch<WlRegistry, GlobalListContents> for Asked {
        fn event(
            _: &mut Self,
            _: &WlRegistry,
            _: Event,
            _: &GlobalListContents,
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }
    let Ok(connection) = Connection::connect_to_env() else {
        return false;
    };
    registry_queue_init::<Asked>(&connection).is_ok_and(|(globals, _)| {
        globals.contents().with_list(|offered| {
            let mut offered = offered.iter();
            offered.any(|global| BLURRING.contains(&global.interface.as_str()))
        })
    })
}
