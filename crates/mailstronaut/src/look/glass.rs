//! How much shows through a window. COSMIC has a setting for this that its own applications follow,
//! so it is read from where these read it. Nothing shows through on other desktops.

use std::path::PathBuf;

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

/// What COSMIC is set to for windows in the light or in the dark.
pub(super) fn read(dark: bool) -> Option<Glass> {
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    if !desktop.split(':').any(|name| name == "COSMIC") {
        return None;
    }
    let mode = if dark { "Dark" } else { "Light" };
    let folders: Vec<_> = folders()
        .map(|folder| folder.join(format!("cosmic/com.system76.CosmicTheme.{mode}/v1")))
        .collect();
    glass(|key| {
        let mut files = folders.iter().map(|folder| folder.join(key));
        files.find_map(|file| std::fs::read_to_string(file).ok())
    })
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
}
