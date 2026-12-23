//! Dictionaries as every Hunspell program on the system finds them: `hunspell` folders in the
//! data directories. On `NixOS` those come from `pkgs.hunspellDicts`.

use std::{
    collections::{HashMap, hash_map::Entry},
    env, fs,
    path::PathBuf,
    sync::LazyLock,
};

use spellbook::Dictionary;

/// A dictionary on this computer.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Installed {
    /// Its file name without the ending, such as `en_GB`.
    pub name: String,
    path: PathBuf,
}

impl Installed {
    /// The language it is for, without the region or variant.
    #[must_use]
    pub fn language(&self) -> &str {
        self.name.split(['_', '-']).next().unwrap_or(&self.name)
    }

    pub(crate) fn read(&self) -> Option<Dictionary> {
        let rules = fs::read(self.path.with_extension("aff")).ok()?;
        let words = fs::read(&self.path).ok()?;
        // The rules say how both files are written, in letters every encoding shares.
        let encoding = rules
            .split(|byte| *byte == b'\n')
            .find_map(|line| line.strip_prefix(b"SET "))
            .map_or(Some(encoding_rs::ISO_8859_15), |name| {
                encoding_rs::Encoding::for_label(name.trim_ascii())
            })?;
        Dictionary::new(&encoding.decode(&rules).0, &encoding.decode(&words).0).ok()
    }
}

/// The dictionaries on this computer, by name, as they were when this was first asked.
#[must_use]
pub fn installed() -> &'static [Installed] {
    static INSTALLED: LazyLock<Vec<Installed>> = LazyLock::new(|| {
        let directories: Vec<PathBuf> = data_directories()
            .into_iter()
            .map(|directory| directory.join("hunspell"))
            .collect();
        installed_in(&directories)
    });
    &INSTALLED
}

/// Where the programs on this computer keep shared data, the user's own folder first.
#[must_use]
pub fn data_directories() -> Vec<PathBuf> {
    let own = env::var_os("XDG_DATA_HOME")
        .filter(|home| !home.is_empty())
        .map(PathBuf::from)
        .or_else(|| env::home_dir().map(|home| home.join(".local/share")));
    let shared = env::var_os("XDG_DATA_DIRS")
        .filter(|directories| !directories.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    own.into_iter().chain(env::split_paths(&shared)).collect()
}

/// The dictionaries in `directories`, by name. The same one under many names counts
/// once, by its own: `en_BS` often leads to `en_GB`.
pub fn installed_in(directories: &[PathBuf]) -> Vec<Installed> {
    let mut found: HashMap<PathBuf, Installed> = HashMap::new();
    let mut names = Vec::new();
    for directory in directories {
        let Ok(entries) = fs::read_dir(directory) else {
            continue;
        };
        let mut paths: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
        paths.sort();
        for path in paths {
            let Some(name) = path.file_stem().and_then(|name| name.to_str()) else {
                continue;
            };
            if path.extension().is_none_or(|ending| ending != "dic")
                // Rules for hyphens are kept with the dictionaries, and have no words.
                || name.starts_with("hyph")
                || !path.with_extension("aff").is_file()
                || names.iter().any(|known| known == name)
            {
                continue;
            }
            let Ok(real) = fs::canonicalize(&path) else {
                continue;
            };
            names.push(name.to_owned());
            let own_name = real.file_stem().is_some_and(|own| own == name);
            let installed = Installed {
                name: name.to_owned(),
                path: path.clone(),
            };
            match found.entry(real) {
                Entry::Vacant(entry) => _ = entry.insert(installed),
                Entry::Occupied(mut entry) if own_name => _ = entry.insert(installed),
                Entry::Occupied(_) => {}
            }
        }
    }
    let mut found: Vec<Installed> = found.into_values().collect();
    found.sort_by(|a, b| a.name.cmp(&b.name));
    found
}
