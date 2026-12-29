//! How much shows through a window. The compositor blurs what is behind it, for which there is a
//! common Wayland protocol. No protocol says how opaque a window should be: a desktop with a setting
//! of its own, as COSMIC has, is asked for that, and elsewhere it is always the same.

use std::path::{Path, PathBuf};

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

/// Where the desktop has no setting.
const USUAL: Glass = Glass {
    opacity: 0.8,
    maximized: false,
};

/// By how strongly COSMIC blurs what is behind, which is what it saves. These are the values of
/// its toolkit for as long as nobody has chosen others.
const OPACITY: [(&str, f32); 14] = [
    ("extremelylow", 0.9),
    ("extremelylow2", 0.876_92),
    ("verylow", 0.853_85),
    ("verylow2", 0.830_76),
    ("low", 0.807_69),
    ("low2", 0.784_61),
    ("medium", 0.761_54),
    ("medium2", 0.738_46),
    ("high", 0.715_38),
    ("high2", 0.692_31),
    ("veryhigh", 0.660_23),
    ("veryhigh2", 0.646_15),
    ("extremelyhigh", 0.623_08),
    ("extremelyhigh2", 0.6),
];

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Glass {
    opacity: f32,
    /// Whether it stays when the window fills the screen.
    maximized: bool,
}

impl Glass {
    pub(super) fn opacity(self, maximized: bool) -> Option<f32> {
        (self.maximized || !maximized).then_some(self.opacity)
    }
}

/// What is set for windows in the light or in the dark. Without blur the words behind a window
/// would be mixed with its own, so then nothing shows through.
pub(super) fn read(dark: bool) -> Option<Glass> {
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    if desktop.split(':').any(|name| name == "COSMIC") {
        return cosmic(dark, &folders().collect::<Vec<_>>());
    }
    blurs().then_some(USUAL)
}

/// Whether the compositor can blur what is behind a window.
fn blurs() -> bool {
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

/// COSMIC keeps settings of an older kind beside the ones it uses, which are the newest.
fn cosmic(dark: bool, folders: &[PathBuf]) -> Option<Glass> {
    let mode = if dark { "Dark" } else { "Light" };
    let theme = format!("cosmic/com.system76.CosmicTheme.{mode}");
    let folders: Vec<_> = folders.iter().map(|folder| folder.join(&theme)).collect();
    let newest = folders.iter().filter_map(|folder| newest(folder)).max()?;
    glass(|key| {
        let place = format!("v{newest}/{key}");
        let mut files = folders.iter().map(|folder| folder.join(&place));
        files.find_map(|file| std::fs::read_to_string(file).ok())
    })
}

/// The highest number of the folders `v1`, `v2` and so on.
fn newest(folder: &Path) -> Option<u32> {
    let inside = std::fs::read_dir(folder).ok()?.flatten();
    let kinds =
        inside.filter_map(|kind| kind.file_name().to_str()?.strip_prefix('v')?.parse().ok());
    kinds.max()
}

/// Of the user and then of the system.
fn folders() -> impl Iterator<Item = PathBuf> {
    let set = |name| std::env::var_os(name).filter(|value| !value.is_empty());
    let home = || Some(PathBuf::from(set("HOME")?).join(".config"));
    // In Flatpak the usual variable names a folder of the application's own.
    let own = if set("FLATPAK_ID").is_some() {
        set("HOST_XDG_CONFIG_HOME")
    } else {
        set("XDG_CONFIG_HOME")
    };
    let own = own.map(PathBuf::from).or_else(home);
    let shared = set("XDG_DATA_DIRS").unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    let shared: Vec<_> = std::env::split_paths(&shared).collect();
    own.into_iter().chain(shared)
}

/// Each setting is a file with one value in RON.
fn glass(setting: impl Fn(&str) -> Option<String>) -> Option<Glass> {
    let on = |key| setting(key).is_some_and(|value| value.trim() == "true");
    if !on("frosted_windows") {
        return None;
    }
    let blur = setting("frosted").map_or_else(|| "medium".into(), |blur| plain(&blur));
    let chosen = setting("alpha_map").and_then(|map| {
        let mut pairs = map
            .split(['(', ')', ','])
            .filter_map(|pair| pair.split_once(':'));
        let (_, opacity) = pairs.find(|(name, _)| plain(name) == blur)?;
        opacity.trim().parse().ok()
    });
    let usual = || OPACITY.iter().find(|(name, _)| *name == blur);
    let opacity: f32 = chosen.or_else(|| Some(usual()?.1))?;
    Some(Glass {
        opacity: opacity.clamp(0., 1.),
        maximized: on("frosted_maximized_apps"),
    })
}

/// A name without what tells the kinds of names apart.
fn plain(name: &str) -> String {
    name.trim().replace('_', "").to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(settings: &'static [(&str, &str)]) -> Option<Glass> {
        glass(|key| {
            let found = settings.iter().find(|(name, _)| *name == key);
            found.map(|(_, value)| (*value).to_owned())
        })
    }

    #[test]
    fn windows_are_as_transparent_as_those_of_cosmic() {
        assert_eq!(set(&[]), None, "it is off unless switched on");
        assert_eq!(
            set(&[("frosted_windows", "false"), ("frosted", "High")]),
            None
        );
        let usual = set(&[("frosted_windows", "true")]).expect("glass");
        assert_eq!(usual.opacity(false), Some(0.761_54));
        assert_eq!(usual.opacity(true), None);
        let own = set(&[
            ("frosted_windows", "true"),
            ("frosted", "VeryHigh2"),
            (
                "alpha_map",
                "(\n    very_high: 0.5,\n    very_high_2: 0.42,\n    extremely_high: 0.3,\n)",
            ),
            ("frosted_maximized_apps", "true"),
        ]);
        assert_eq!(own.expect("glass").opacity(true), Some(0.42));
    }

    #[test]
    fn the_newest_settings_count() {
        let folder = || tempfile::tempdir().expect("a folder");
        let (user, system) = (folder(), folder());
        let set = |folder: &tempfile::TempDir, kind: &str, key: &str, value: &str| {
            let theme = folder.path().join("cosmic/com.system76.CosmicTheme.Dark");
            std::fs::create_dir_all(theme.join(kind)).expect("a folder");
            std::fs::write(theme.join(kind).join(key), value).expect("a setting");
        };
        let folders = [user.path().to_owned(), system.path().to_owned()];
        assert_eq!(cosmic(true, &folders), None);
        set(&user, "v1", "frosted_windows", "true");
        assert!(cosmic(true, &folders).is_some());
        set(&system, "v2", "frosted_windows", "false");
        assert_eq!(
            cosmic(true, &folders),
            None,
            "the older ones are out of use"
        );
        set(&user, "v2", "frosted_windows", "true");
        set(&system, "v2", "alpha_map", "(medium: 0.5)");
        let glass = cosmic(true, &folders).expect("glass");
        assert_eq!(glass.opacity(false), Some(0.5));
    }
}
