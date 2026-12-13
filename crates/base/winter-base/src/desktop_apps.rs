//! The apps the desktop offers for a file, as a file manager's "Open With"
//! lists them, and starting one on it.
//!
//! On Linux and the BSDs this reads what the freedesktop.org specifications
//! keep on disk: the file's type from the shared MIME database's globs, the
//! installed apps from their `.desktop` entries, and the user's choices from
//! `mimeapps.list`. Nothing is asked of another program.

use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};

// ========================================================================
// Constants
// ========================================================================

/// The group of a `.desktop` file that describes the app.
const ENTRY_GROUP: &str = "[Desktop Entry]";

/// The groups of `mimeapps.list` that choose, add, and take away apps.
const DEFAULTS_GROUP: &str = "[Default Applications]";
const ADDED_GROUP: &str = "[Added Associations]";
const REMOVED_GROUP: &str = "[Removed Associations]";

/// What a file is when the globs know nothing of its name.
const TEXT_TYPE: &str = "text/plain";
const BINARY_TYPE: &str = "application/octet-stream";

/// Every `text/*` type is a kind of plain text, whether or not the MIME
/// database says so.
const TEXT_FAMILY: &str = "text/";

/// How much of a file is read to tell text from binary.
const SNIFF_BYTES: usize = 4096;

/// The weight a glob has when its line gives none.
const DEFAULT_GLOB_WEIGHT: u32 = 50;

/// Where an icon theme keeps its apps' scalable icons, under a data folder:
/// the fallback theme's, which every app installs into.
const SCALABLE_APP_ICONS: &str = "icons/hicolor/scalable/apps";

/// Where icons outside any theme are kept, under a data folder.
const PIXMAPS: &str = "pixmaps";

/// The extension of the icons this reads: drawn at any size, as Winter's own.
const SVG_EXTENSION: &str = "svg";

// ========================================================================
// Data Structures
// ========================================================================

/// An app the desktop can open a file with.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DesktopApp {
    /// Its command line, its field codes (`%f`, `%U`) not yet filled in.
    exec: Vec<String>,
    /// Its icon, an SVG file, where it has one.
    pub icon: Option<PathBuf>,
    /// Its desktop file id, such as `org.gnome.TextEditor.desktop`.
    pub id: String,
    /// Whether it runs in a terminal, as Vim does, rather than in a window
    /// of its own: [`DesktopApp::command_line`] is then run in one.
    pub in_terminal: bool,
    /// Whether the user, or the system, chose it for files of this type.
    pub is_default: bool,
    /// What it is called.
    pub name: String,
}

/// Where the desktop keeps what this module reads, most important first.
#[derive(Clone, Debug, Default)]
pub struct DesktopDirs {
    /// `$XDG_CONFIG_HOME`, then `$XDG_CONFIG_DIRS`.
    pub config: Vec<PathBuf>,
    /// `$XDG_DATA_HOME`, then `$XDG_DATA_DIRS`.
    pub data: Vec<PathBuf>,
}

/// An app's `.desktop` entry, as read.
#[derive(Debug)]
struct Entry {
    exec: Vec<String>,
    /// Its `Icon` value: a name to look up, or a file's path.
    icon: Option<String>,
    in_terminal: bool,
    mime_types: Vec<String>,
    name: String,
    /// Whether it is listed: an app, neither hidden nor kept off menus.
    listed: bool,
}

/// What `mimeapps.list` says of a file's types.
#[derive(Debug, Default)]
struct Choices {
    /// The apps added for a type, by type, in order.
    added: HashMap<String, Vec<String>>,
    /// The apps chosen for a type, by type, in order of preference.
    defaults: HashMap<String, Vec<String>>,
    /// The apps taken away from a type, by type.
    removed: HashMap<String, HashSet<String>>,
}

// ========================================================================
// DesktopApp
// ========================================================================

impl DesktopApp {
    /// The program and arguments that open the file at `path` in the app.
    pub fn command_line(&self, path: &Path) -> Vec<String> {
        command_line(&self.exec, &self.name, path)
    }

    /// Starts the app on the file at `path` in a window of its own, without
    /// waiting for it. An app [`in_terminal`](Self::in_terminal) needs a
    /// terminal to run [`command_line`](Self::command_line) in instead.
    pub fn open(&self, path: &Path) -> io::Result<()> {
        let argv = self.command_line(path);
        #[cfg(unix)]
        {
            crate::process::start_detached(&argv)
        }
        #[cfg(not(unix))]
        {
            // TODO(windows): apps are not listed there yet, so none is started.
            let _ = argv;
            Err(io::Error::from(io::ErrorKind::Unsupported))
        }
    }
}

// ========================================================================
// DesktopDirs
// ========================================================================

impl DesktopDirs {
    /// Where this user's desktop keeps them, as the XDG Base Directory
    /// specification says, with its defaults for what is unset.
    pub fn from_env() -> Self {
        let home = crate::paths::home_dir().unwrap_or_default();
        let one = |var: &str, fallback: PathBuf| {
            std::env::var_os(var)
                .map(PathBuf::from)
                .filter(|dir| dir.is_absolute())
                .unwrap_or(fallback)
        };
        let many = |var: &str, fallback: &str| {
            let value = std::env::var(var)
                .ok()
                .filter(|value| !value.is_empty())
                .unwrap_or_else(|| fallback.to_string());
            value
                .split(':')
                .map(PathBuf::from)
                .filter(|dir| dir.is_absolute())
                .collect::<Vec<_>>()
        };
        let mut config = vec![one("XDG_CONFIG_HOME", home.join(".config"))];
        config.extend(many("XDG_CONFIG_DIRS", "/etc/xdg"));
        let mut data = vec![one("XDG_DATA_HOME", home.join(".local/share"))];
        data.extend(many("XDG_DATA_DIRS", "/usr/local/share:/usr/share"));
        Self { config, data }
    }
}

// ========================================================================
// Functions
// ========================================================================

/// The apps the desktop offers for the file at `path`, the ones chosen for
/// its type first, then the rest by name. Empty where the desktop's apps
/// are not read yet: macOS and Windows.
pub fn apps_for(path: &Path) -> Vec<DesktopApp> {
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        apps_for_in(path, &DesktopDirs::from_env())
    }
    #[cfg(not(all(unix, not(target_os = "macos"))))]
    {
        // TODO(macos): ask Launch Services; TODO(windows): ask the shell's
        // association handlers. Both untested, so nothing is listed yet.
        let _ = path;
        Vec::new()
    }
}

/// [`apps_for`] with the desktop's files under `dirs`.
pub fn apps_for_in(path: &Path, dirs: &DesktopDirs) -> Vec<DesktopApp> {
    let aliases = read_aliases(dirs);
    let canonical = |name: &str| {
        aliases
            .get(name)
            .cloned()
            .unwrap_or_else(|| name.to_string())
    };
    let types = type_and_parents(&file_type(path, dirs), dirs);
    let choices = read_choices(dirs, &canonical);
    let entries = read_entries(dirs);
    let mut apps: Vec<DesktopApp> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut offer = |id: &str, is_default: bool, apps: &mut Vec<DesktopApp>| {
        let Some(entry) = entries.get(id).filter(|entry| entry.listed) else {
            return;
        };
        if !seen.insert(id.to_string()) {
            return;
        }
        apps.push(DesktopApp {
            exec: entry.exec.clone(),
            icon: entry.icon.as_deref().and_then(|icon| icon_file(icon, dirs)),
            id: id.to_string(),
            in_terminal: entry.in_terminal,
            is_default,
            name: entry.name.clone(),
        });
    };
    let removed = |kind: &str, id: &str| {
        choices
            .removed
            .get(kind)
            .is_some_and(|ids| ids.contains(id))
    };
    // The one chosen for the most exact type the user chose for.
    let chosen = types.iter().find_map(|kind| {
        choices
            .defaults
            .get(kind)?
            .iter()
            .find(|id| entries.get(*id).is_some_and(|entry| entry.listed) && !removed(kind, id))
    });
    if let Some(id) = chosen {
        offer(id, true, &mut apps);
    }
    let chosen_count = apps.len();
    for kind in &types {
        for id in choices.added.get(kind).into_iter().flatten() {
            if !removed(kind, id) {
                offer(id, false, &mut apps);
            }
        }
    }
    let declared: Vec<(&String, &Entry)> = entries
        .iter()
        .filter(|(id, entry)| {
            types.iter().any(|kind| {
                entry
                    .mime_types
                    .iter()
                    .any(|declared| canonical(declared) == *kind)
                    && !removed(kind, id)
            })
        })
        .collect();
    for (id, _) in declared {
        offer(id, false, &mut apps);
    }
    apps[chosen_count..].sort_by_key(|app| app.name.to_lowercase());
    apps
}

/// `exec` with its field codes filled in for the file at `path` by the app
/// `name`, as the Desktop Entry specification says: the file in place of
/// `%f`, `%F`, `%u`, or `%U`, or after the rest where there is none.
fn command_line(exec: &[String], name: &str, path: &Path) -> Vec<String> {
    let file = path.to_string_lossy().into_owned();
    let mut argv = Vec::with_capacity(exec.len() + 1);
    let mut placed = false;
    for word in exec {
        match word.as_str() {
            "%f" | "%F" | "%u" | "%U" => {
                argv.push(file.clone());
                placed = true;
            }
            // Codes asking for what an app launched by name has no use for.
            "%i" | "%k" | "%d" | "%D" | "%n" | "%N" | "%v" | "%m" => {}
            "%c" => argv.push(name.to_string()),
            _ => argv.push(word.replace("%%", "%")),
        }
    }
    if !placed {
        argv.push(file);
    }
    argv
}

/// The words of an `Exec` value, its quoted arguments whole and their
/// escapes undone.
fn exec_words(value: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut quoted = false;
    let mut in_word = false;
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        match (c, quoted) {
            ('"', _) => {
                quoted = !quoted;
                in_word = true;
            }
            ('\\', true) => {
                if let Some(next) = chars.next() {
                    word.push(next);
                }
            }
            (' ' | '\t', false) => {
                if in_word {
                    words.push(std::mem::take(&mut word));
                    in_word = false;
                }
            }
            _ => {
                word.push(c);
                in_word = true;
            }
        }
    }
    if in_word {
        words.push(word);
    }
    words
}

/// The type of the file at `path`: the heaviest glob its name matches, the
/// longest among equals, else plain text or binary by its first bytes.
fn file_type(path: &Path, dirs: &DesktopDirs) -> String {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut best: Option<(u32, usize, String)> = None;
    for dir in &dirs.data {
        let Ok(text) = std::fs::read_to_string(dir.join("mime/globs2")) else {
            continue;
        };
        for line in text.lines().filter(|line| !line.starts_with('#')) {
            let mut fields = line.split(':');
            let (Some(weight), Some(kind), Some(glob)) =
                (fields.next(), fields.next(), fields.next())
            else {
                continue;
            };
            let case_sensitive = fields.any(|flags| flags.split(',').any(|flag| flag == "cs"));
            let matched = match case_sensitive {
                true => glob_matches(glob, &name),
                false => glob_matches(&glob.to_lowercase(), &name.to_lowercase()),
            };
            if !matched {
                continue;
            }
            let weight = weight.parse().unwrap_or(DEFAULT_GLOB_WEIGHT);
            let better = best.as_ref().is_none_or(|(best_weight, best_len, _)| {
                (weight, glob.len()) > (*best_weight, *best_len)
            });
            if better {
                best = Some((weight, glob.len(), kind.to_string()));
            }
        }
    }
    if let Some((_, _, kind)) = best {
        return kind;
    }
    let mut head = vec![0; SNIFF_BYTES];
    let read = std::fs::File::open(path)
        .and_then(|mut file| io::Read::read(&mut file, &mut head))
        .unwrap_or(0);
    match head[..read].contains(&0) {
        true => BINARY_TYPE.to_string(),
        false => TEXT_TYPE.to_string(),
    }
}

/// Whether `name` matches `glob`, whose `*` stands for any run of
/// characters and `?` for any one.
fn glob_matches(glob: &str, name: &str) -> bool {
    let glob: Vec<char> = glob.chars().collect();
    let name: Vec<char> = name.chars().collect();
    let (mut g, mut n) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while n < name.len() {
        match glob.get(g) {
            Some('*') => {
                star = Some((g, n));
                g += 1;
            }
            Some(c) if *c == '?' || *c == name[n] => {
                g += 1;
                n += 1;
            }
            _ => match star {
                Some((star_g, star_n)) => {
                    g = star_g + 1;
                    n = star_n + 1;
                    star = Some((star_g, star_n + 1));
                }
                None => return false,
            },
        }
    }
    glob[g..].iter().all(|c| *c == '*')
}

/// `kind` and the types it is a kind of, nearest first, as the MIME
/// database's `subclasses` say, with plain text after any `text/*`.
fn type_and_parents(kind: &str, dirs: &DesktopDirs) -> Vec<String> {
    let mut parents: HashMap<String, Vec<String>> = HashMap::new();
    for dir in &dirs.data {
        let Ok(text) = std::fs::read_to_string(dir.join("mime/subclasses")) else {
            continue;
        };
        for line in text.lines() {
            if let Some((child, parent)) = line.split_once(' ') {
                parents
                    .entry(child.to_string())
                    .or_default()
                    .push(parent.to_string());
            }
        }
    }
    let mut types = vec![kind.to_string()];
    let mut at = 0;
    while at < types.len() {
        let current = types[at].clone();
        for parent in parents.get(&current).into_iter().flatten() {
            if !types.contains(parent) {
                types.push(parent.clone());
            }
        }
        at += 1;
    }
    if kind.starts_with(TEXT_FAMILY) && !types.iter().any(|kind| kind == TEXT_TYPE) {
        types.push(TEXT_TYPE.to_string());
    }
    types
}

/// The MIME database's aliases: each other name a type goes by, to its
/// own.
fn read_aliases(dirs: &DesktopDirs) -> HashMap<String, String> {
    let mut aliases = HashMap::new();
    for dir in dirs.data.iter().rev() {
        let Ok(text) = std::fs::read_to_string(dir.join("mime/aliases")) else {
            continue;
        };
        for line in text.lines() {
            if let Some((alias, kind)) = line.split_once(' ') {
                aliases.insert(alias.to_string(), kind.to_string());
            }
        }
    }
    aliases
}

/// Every app's entry, by its desktop file id, the one in the most
/// important folder kept where two share an id.
fn read_entries(dirs: &DesktopDirs) -> HashMap<String, Entry> {
    let mut entries = HashMap::new();
    for dir in &dirs.data {
        let applications = dir.join("applications");
        read_entries_under(&applications, &applications, &mut entries);
    }
    entries
}

/// The entries in `folder` and the folders in it, under `root`, added to
/// `entries` where their id is not there yet.
fn read_entries_under(root: &Path, folder: &Path, entries: &mut HashMap<String, Entry>) {
    let Ok(listing) = std::fs::read_dir(folder) else {
        return;
    };
    for item in listing.flatten() {
        let path = item.path();
        if path.is_dir() {
            read_entries_under(root, &path, entries);
            continue;
        }
        if path
            .extension()
            .is_none_or(|extension| extension != "desktop")
        {
            continue;
        }
        let Some(id) = path.strip_prefix(root).ok().map(|relative| {
            relative
                .to_string_lossy()
                .replace(std::path::MAIN_SEPARATOR, "-")
        }) else {
            continue;
        };
        if entries.contains_key(&id) {
            continue;
        }
        if let Some(entry) = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| parse_entry(&text))
        {
            entries.insert(id, entry);
        }
    }
}

/// The `[Desktop Entry]` group of a `.desktop` file's `text`; `None`
/// without a name or a command.
fn parse_entry(text: &str) -> Option<Entry> {
    let mut in_entry = false;
    let mut values: HashMap<&str, &str> = HashMap::new();
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            in_entry = line == ENTRY_GROUP;
            continue;
        }
        if !in_entry || line.starts_with('#') {
            continue;
        }
        if let Some((key, value)) = line.split_once('=') {
            values.entry(key.trim()).or_insert(value.trim());
        }
    }
    let yes = |key: &str| values.get(key).is_some_and(|value| *value == "true");
    let name = values.get("Name")?.to_string();
    let exec = exec_words(values.get("Exec")?);
    if exec.is_empty() {
        return None;
    }
    let is_app = values.get("Type").is_none_or(|kind| *kind == "Application");
    Some(Entry {
        exec,
        icon: values.get("Icon").map(|icon| icon.to_string()),
        in_terminal: yes("Terminal"),
        listed: is_app && !yes("Hidden") && !yes("NoDisplay"),
        mime_types: list(values.get("MimeType").copied().unwrap_or_default()),
        name,
    })
}

/// What every `mimeapps.list` says, the most important first, each type
/// named by `canonical`.
fn read_choices(dirs: &DesktopDirs, canonical: &impl Fn(&str) -> String) -> Choices {
    let lists = dirs
        .config
        .iter()
        .map(|dir| dir.join("mimeapps.list"))
        .chain(
            dirs.data
                .iter()
                .map(|dir| dir.join("applications/mimeapps.list")),
        );
    let mut choices = Choices::default();
    for file in lists {
        let Ok(text) = std::fs::read_to_string(file) else {
            continue;
        };
        let mut group = "";
        for line in text.lines().map(str::trim) {
            if line.starts_with('[') {
                group = line;
                continue;
            }
            let Some((kind, ids)) = line.split_once('=') else {
                continue;
            };
            let kind = canonical(kind.trim());
            let ids = list(ids);
            match group {
                DEFAULTS_GROUP => choices.defaults.entry(kind).or_default().extend(ids),
                ADDED_GROUP => choices.added.entry(kind).or_default().extend(ids),
                REMOVED_GROUP => choices.removed.entry(kind).or_default().extend(ids),
                _ => {}
            }
        }
    }
    choices
}

/// The SVG file an entry's `Icon` value names: the file itself when it is
/// a path, else the icon of that name the fallback theme or the pixmaps
/// keep. `None` for an icon drawn only as a bitmap.
fn icon_file(icon: &str, dirs: &DesktopDirs) -> Option<PathBuf> {
    let path = Path::new(icon);
    if path.is_absolute() {
        let is_svg = path
            .extension()
            .is_some_and(|extension| extension == SVG_EXTENSION);
        return (is_svg && path.is_file()).then(|| path.to_path_buf());
    }
    let file = format!("{icon}.{SVG_EXTENSION}");
    dirs.data
        .iter()
        .flat_map(|dir| [dir.join(SCALABLE_APP_ICONS), dir.join(PIXMAPS)])
        .map(|folder| folder.join(&file))
        .find(|path| path.is_file())
}

/// The items of a `;`-separated list.
fn list(value: &str) -> Vec<String> {
    value
        .split(';')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(str::to_string)
        .collect()
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    /// A desktop's folders under a fresh temporary folder named for `case`,
    /// its MIME database knowing `.rs` and `.png` files.
    fn desktop(case: &str) -> (PathBuf, DesktopDirs) {
        let root =
            std::env::temp_dir().join(format!("winter-desktop-apps-{case}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (config, data) = (root.join("config"), root.join("data"));
        std::fs::create_dir_all(data.join("applications/kde")).unwrap();
        std::fs::create_dir_all(data.join("mime")).unwrap();
        std::fs::create_dir_all(&config).unwrap();
        std::fs::write(
            data.join("mime/globs2"),
            "# comment\n50:text/rust:*.rs\n50:image/png:*.png\n",
        )
        .unwrap();
        std::fs::write(data.join("mime/aliases"), "text/x-rust text/rust\n").unwrap();
        let dirs = DesktopDirs {
            config: vec![config],
            data: vec![data],
        };
        (root, dirs)
    }

    /// Writes the app `id` called `name`, running `exec`, for `types`, with
    /// `extra` lines.
    fn app(dirs: &DesktopDirs, id: &str, name: &str, exec: &str, types: &str, extra: &str) {
        let path = dirs.data[0]
            .join("applications")
            .join(id.replacen('-', "/", 1));
        let path = match path.parent().is_some_and(Path::is_dir) {
            true => path,
            false => dirs.data[0].join("applications").join(id),
        };
        std::fs::write(
            path,
            format!("[Desktop Entry]\nType=Application\nName={name}\nExec={exec}\nMimeType={types}\n{extra}\n[Desktop Action new]\nName=Other\n"),
        )
        .unwrap();
    }

    fn names(apps: &[DesktopApp]) -> Vec<&str> {
        apps.iter().map(|app| app.name.as_str()).collect()
    }

    #[test]
    fn test_the_apps_for_a_file_s_type_are_listed_the_chosen_one_first() {
        let (root, dirs) = desktop("listed");
        app(
            &dirs,
            "zed.desktop",
            "Zed",
            "zed %F",
            "text/x-rust;",
            "Icon=zed",
        );
        app(
            &dirs,
            "kde-kate.desktop",
            "Kate",
            "kate -b %U",
            "text/plain;",
            "",
        );
        app(&dirs, "gimp.desktop", "GIMP", "gimp %U", "image/png;", "");
        let icons = dirs.data[0].join(SCALABLE_APP_ICONS);
        std::fs::create_dir_all(&icons).unwrap();
        std::fs::write(icons.join("zed.svg"), "<svg/>").unwrap();
        app(
            &dirs,
            "vim.desktop",
            "Vim",
            "vim %F",
            "text/plain;",
            "Terminal=true",
        );
        app(
            &dirs,
            "hidden.desktop",
            "Hidden",
            "hidden %f",
            "text/plain;",
            "NoDisplay=true",
        );
        std::fs::write(
            dirs.config[0].join("mimeapps.list"),
            "[Default Applications]\ntext/x-rust=kde-kate.desktop;\n",
        )
        .unwrap();
        let file = root.join("main.rs");
        std::fs::write(&file, "fn main() {}\n").unwrap();
        let apps = apps_for_in(&file, &dirs);
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(
            names(&apps),
            ["Kate", "Vim", "Zed"],
            "the chosen one, then the rest by name; plain text's apps offered for Rust, \
             a hidden one left out, the image editor not offered"
        );
        assert!(apps[0].is_default && !apps[1].is_default);
        assert_eq!(
            apps.iter().map(|app| app.in_terminal).collect::<Vec<_>>(),
            [false, true, false],
            "Vim runs in a terminal"
        );
        assert_eq!(
            apps.iter()
                .map(|app| app.icon.is_some())
                .collect::<Vec<_>>(),
            [false, false, true],
            "Zed's icon is found in the theme, the others name none"
        );
        assert_eq!(apps[0].id, "kde-kate.desktop", "named by its folder too");
    }

    #[test]
    fn test_an_app_taken_away_or_added_by_the_user_is_listed_so() {
        let (root, dirs) = desktop("added");
        app(&dirs, "zed.desktop", "Zed", "zed %F", "text/rust;", "");
        app(&dirs, "viewer.desktop", "Viewer", "viewer %f", "", "");
        std::fs::write(
            dirs.config[0].join("mimeapps.list"),
            "[Added Associations]\ntext/rust=viewer.desktop;\n[Removed Associations]\ntext/rust=zed.desktop;\n",
        )
        .unwrap();
        let apps = apps_for_in(&root.join("lib.rs"), &dirs);
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(names(&apps), ["Viewer"]);
    }

    #[test]
    fn test_a_file_no_glob_knows_is_text_or_binary_by_its_bytes() {
        let (root, dirs) = desktop("sniff");
        let (text, binary) = (root.join("NOTES"), root.join("blob"));
        std::fs::write(&text, "plain words\n").unwrap();
        std::fs::write(&binary, [0x7f, 0, 1, 2]).unwrap();
        let kinds = (file_type(&text, &dirs), file_type(&binary, &dirs));
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(kinds, (TEXT_TYPE.to_string(), BINARY_TYPE.to_string()));
    }

    #[test]
    fn test_a_command_line_takes_the_file_where_its_codes_say() {
        let file = Path::new("/tmp/a b.txt");
        let words = |exec: &str| command_line(&exec_words(exec), "Kate", file);
        assert_eq!(words("kate -b %U"), ["kate", "-b", "/tmp/a b.txt"]);
        assert_eq!(
            words("\"/opt/my app/run\" --name %c %i"),
            ["/opt/my app/run", "--name", "Kate", "/tmp/a b.txt"],
            "quoted words kept whole, the file after them with no code for it"
        );
        assert_eq!(
            words("tool --ratio 50%% %f"),
            ["tool", "--ratio", "50%", "/tmp/a b.txt"]
        );
    }

    #[test]
    fn test_a_glob_matches_by_its_stars_and_marks() {
        assert!(glob_matches("*.rs", "main.rs"));
        assert!(glob_matches("makefile", "makefile"));
        assert!(glob_matches("*.tar.?z", "a.tar.gz"));
        assert!(!glob_matches("*.rs", "main.rsx"));
        assert!(glob_matches("*", ""));
    }
}
