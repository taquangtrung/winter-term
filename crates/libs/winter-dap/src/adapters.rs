//! The debug adapters known: which languages each debugs, where it is
//! found, and what installs one. An adapter an editor already has (VS
//! Code's extensions, Neovim's Mason) is used where it is.

use std::path::{Path, PathBuf};

use winter_base::paths;

use crate::client::PORT_BLANK;

// ========================================================================
// Constants
// ========================================================================

/// The palette command that installs an adapter, as an error names it.
pub const INSTALL_COMMAND_TITLE: &str = "Debug: Install a Debugger";

/// The folder of Winter's data the adapters it installs are in.
const OWN_DIR: &str = "debuggers";

/// Where the editors made from VS Code keep their extensions, under home.
const EXTENSION_DIRS: [&str; 5] = [
    ".vscode/extensions",
    ".vscode-server/extensions",
    ".vscode-oss/extensions",
    ".vscode-insiders/extensions",
    ".cursor/extensions",
];

/// Where Neovim's Mason keeps its packages, under home.
const MASON_DIR: &str = ".local/share/nvim/mason/packages";

/// The stand-in for Winter's own folder of adapters in an install script.
const DIR_BLANK: &str = "{dir}";

/// Every adapter, the preferred of a language's first.
const ADAPTERS: [Adapter; 6] = [
    Adapter {
        id: "codelldb",
        install: Some(
            "case \"$(uname -s)-$(uname -m)\" in\n\
             Linux-x86_64) p=linux-x64;; Linux-aarch64) p=linux-arm64;;\n\
             Darwin-arm64) p=darwin-arm64;; Darwin-x86_64) p=darwin-x64;;\n\
             *) echo 'CodeLLDB is not built for this machine'; exit 1;; esac\n\
             mkdir -p '{dir}/codelldb' && cd '{dir}/codelldb' &&\n\
             curl -fL -o codelldb.zip \"https://github.com/vadimcn/codelldb/releases/latest/download/codelldb-$p.vsix\" &&\n\
             unzip -qo codelldb.zip && rm codelldb.zip && chmod +x extension/adapter/codelldb",
        ),
        languages: &[Language::Native],
        title: "CodeLLDB",
    },
    Adapter {
        id: "lldb-dap",
        install: None,
        languages: &[Language::Native],
        title: "LLDB",
    },
    Adapter {
        id: "gdb",
        install: None,
        languages: &[Language::Native],
        title: "GDB",
    },
    Adapter {
        id: "debugpy",
        install: Some(
            "python3 -m venv '{dir}/debugpy' && '{dir}/debugpy/bin/pip' install --upgrade debugpy",
        ),
        languages: &[Language::Python],
        title: "debugpy",
    },
    Adapter {
        id: "delve",
        install: Some(
            "mkdir -p '{dir}/delve' && GOBIN='{dir}/delve' go install github.com/go-delve/delve/cmd/dlv@latest",
        ),
        languages: &[Language::Go],
        title: "Delve",
    },
    Adapter {
        id: "js-debug",
        install: Some(
            "mkdir -p '{dir}' && cd '{dir}' &&\n\
             url=$(curl -fsSL https://api.github.com/repos/microsoft/vscode-js-debug/releases/latest | grep -o 'https://[^\"]*js-debug-dap-[^\"]*\\.tar\\.gz' | head -1) &&\n\
             curl -fL -o js-debug.tar.gz \"$url\" && tar -xzf js-debug.tar.gz && rm js-debug.tar.gz",
        ),
        languages: &[Language::JavaScript],
        title: "js-debug",
    },
];

// ========================================================================
// Data Structures
// ========================================================================

/// A debug adapter Winter knows how to start.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Adapter {
    /// What a project's list and the wire call it.
    pub id: &'static str,
    /// The shell script that installs it, where Winter can; its blank is
    /// for the folder Winter keeps adapters in.
    install: Option<&'static str>,
    /// What it debugs.
    pub languages: &'static [Language],
    /// What people call it.
    pub title: &'static str,
}

/// What a program is written in, as far as debugging it goes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Language {
    /// Go.
    Go,
    /// JavaScript and TypeScript, under Node.
    JavaScript,
    /// Compiled to a native program with debug info: Rust, C, C++, Zig.
    Native,
    /// Python.
    Python,
}

// ========================================================================
// Adapter Implementations
// ========================================================================

impl Adapter {
    /// The command that starts it, where it is installed.
    pub fn command(&self) -> Option<Vec<String>> {
        let home = paths::home_dir().unwrap_or_default();
        let own = own_dir().unwrap_or_default();
        self.command_in(&home, &own, &on_path)
    }

    /// The command that starts it, looked for on the search path through
    /// `on_path`, in Winter's folder `own`, and in other editors' under
    /// `home`.
    fn command_in(
        &self,
        home: &Path,
        own: &Path,
        on_path: &impl Fn(&str) -> Option<PathBuf>,
    ) -> Option<Vec<String>> {
        let mason = home.join(MASON_DIR);
        let first = |paths: Vec<PathBuf>| paths.into_iter().find(|path| path.is_file());
        let argv = |program: PathBuf, args: &[&str]| {
            let mut argv = vec![program.to_string_lossy().into_owned()];
            argv.extend(args.iter().map(|arg| arg.to_string()));
            argv
        };
        match self.id {
            "codelldb" => {
                let mut places = vec![own.join("codelldb/extension/adapter/codelldb")];
                places.extend(extension(home, "vadimcn.vscode-lldb-", "adapter/codelldb"));
                places.push(mason.join("codelldb/extension/adapter/codelldb"));
                first(places)
                    .or_else(|| on_path("codelldb"))
                    .map(|program| argv(program, &[]))
            }
            "lldb-dap" => [
                "lldb-dap",
                "lldb-dap-21",
                "lldb-dap-20",
                "lldb-dap-19",
                "lldb-dap-18",
            ]
            .iter()
            .find_map(|name| on_path(name))
            .map(|program| argv(program, &[])),
            // Rust's wrapper of it knows how Rust's own types read.
            "gdb" => {
                on_path("gdb")?;
                let program = on_path("rust-gdb").or_else(|| on_path("gdb"))?;
                Some(argv(program, &["-q", "-i", "dap"]))
            }
            "debugpy" => {
                let own = own.join("debugpy/bin/python");
                if own.is_file() {
                    return Some(argv(own, &["-m", "debugpy.adapter"]));
                }
                let mason = mason.join("debugpy/venv/bin/python");
                if mason.is_file() {
                    return Some(argv(mason, &["-m", "debugpy.adapter"]));
                }
                let bundled = "bundled/libs/debugpy/adapter";
                let adapter = extension(home, "ms-python.debugpy-", bundled)
                    .into_iter()
                    .find(|path| path.is_dir())?;
                let python = on_path("python3").or_else(|| on_path("python"))?;
                Some(argv(python, &[&adapter.to_string_lossy()]))
            }
            "delve" => first(vec![
                own.join("delve/dlv"),
                home.join("go/bin/dlv"),
                mason.join("delve/dlv"),
            ])
            .or_else(|| on_path("dlv"))
            .map(|program| {
                argv(
                    program,
                    &["dap", &format!("--listen=127.0.0.1:{PORT_BLANK}")],
                )
            }),
            "js-debug" => {
                let server = first(vec![
                    own.join("js-debug/src/dapDebugServer.js"),
                    mason.join("js-debug-adapter/js-debug/src/dapDebugServer.js"),
                ])?;
                let node = on_path("node")?;
                let node = node.to_string_lossy();
                let server = server.to_string_lossy();
                // It would outlive a window that ended without ending it:
                // the shell ends it once the window's end of its input is
                // closed, however that comes about.
                let watched = "\"$@\" & cat > /dev/null; kill $!";
                let args = ["-c", watched, "sh", &node, &server, PORT_BLANK, "127.0.0.1"];
                Some(argv(PathBuf::from("sh"), &args))
            }
            _ => None,
        }
    }

    /// `hits`, a count a breakpoint stops from or a comparison with one
    /// (`%3`), as this adapter takes it. A bare number is the `n`th stop
    /// alone to some, and how many to pass over to GDB.
    pub fn hit_condition(&self, hits: &str) -> Result<String, String> {
        let hits = hits.trim();
        let count = hits.strip_prefix(">=").unwrap_or(hits).trim();
        match (count.parse::<u64>(), self.id) {
            (Ok(count), "gdb") => Ok(count.saturating_sub(1).to_string()),
            (Ok(count), "codelldb" | "lldb-dap") => Ok(count.to_string()),
            (Ok(count), _) => Ok(format!(">={count}")),
            (Err(_), "gdb" | "lldb-dap") => {
                Err(format!("{} takes a number as a hit count", self.title))
            }
            (Err(_), _) => Ok(hits.to_string()),
        }
    }

    /// The shell script that installs it into Winter's own folder.
    pub fn install_script(&self) -> Option<String> {
        let dir = own_dir()?;
        Some(self.install?.replace(DIR_BLANK, &dir.to_string_lossy()))
    }

    /// Whether it debugs `language`.
    pub fn debugs(&self, language: Language) -> bool {
        self.languages.contains(&language)
    }
}

// ========================================================================
// Language Implementations
// ========================================================================

impl Language {
    /// The language of the file `path`, where it is one that is debugged.
    pub fn of(path: &Path) -> Option<Self> {
        match path.extension()?.to_str()? {
            "go" => Some(Self::Go),
            "js" | "mjs" | "cjs" | "ts" | "mts" | "cts" | "jsx" | "tsx" => Some(Self::JavaScript),
            "rs" | "c" | "h" | "cc" | "cpp" | "cxx" | "hh" | "hpp" | "hxx" | "zig" | "s" | "S" => {
                Some(Self::Native)
            }
            "py" | "pyw" => Some(Self::Python),
            _ => None,
        }
    }

    /// What people call it.
    pub fn title(self) -> &'static str {
        match self {
            Self::Go => "Go",
            Self::JavaScript => "JavaScript",
            Self::Native => "Rust, C, C++",
            Self::Python => "Python",
        }
    }
}

// ========================================================================
// Functions
// ========================================================================

/// Every adapter known.
pub fn all() -> &'static [Adapter] {
    &ADAPTERS
}

/// The adapter called `id`.
pub fn named(id: &str) -> Option<&'static Adapter> {
    ADAPTERS.iter().find(|adapter| adapter.id == id)
}

/// The adapter to debug `language` with, and the command that starts it:
/// the first installed. An error says what to do about there being none.
pub fn choose(language: Language) -> Result<(&'static Adapter, Vec<String>), String> {
    let able = || ADAPTERS.iter().filter(|adapter| adapter.debugs(language));
    able()
        .find_map(|adapter| Some((adapter, adapter.command()?)))
        .ok_or_else(|| {
            let titles: Vec<&str> = able().map(|adapter| adapter.title).collect();
            format!(
                "no debugger for {} is installed (looked for {}); {INSTALL_COMMAND_TITLE} installs one",
                language.title(),
                titles.join(", ")
            )
        })
}

/// The folder Winter installs adapters into.
fn own_dir() -> Option<PathBuf> {
    paths::data_dir().map(|dir| dir.join(OWN_DIR))
}

/// `file` in each version of the extension whose folder starts with
/// `prefix`, the newest first.
fn extension(home: &Path, prefix: &str, file: &str) -> Vec<PathBuf> {
    let mut found: Vec<(Vec<u32>, PathBuf)> = EXTENSION_DIRS
        .iter()
        .filter_map(|dir| std::fs::read_dir(home.join(dir)).ok())
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let version = name.strip_prefix(prefix)?;
            Some((version_numbers(version), entry.path().join(file)))
        })
        .collect();
    found.sort_by(|one, other| other.0.cmp(&one.0));
    found.into_iter().map(|(_, path)| path).collect()
}

/// The numbers `version` starts with.
fn version_numbers(version: &str) -> Vec<u32> {
    version
        .split(['.', '-'])
        .map_while(|part| part.parse().ok())
        .collect()
}

/// The program `name` on the search path.
fn on_path(name: &str) -> Option<PathBuf> {
    let paths = std::env::var_os("PATH")?;
    std::env::split_paths(&paths)
        .map(|dir| dir.join(name))
        .find(|path| path.is_file())
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    fn test_a_hit_count_means_from_then_on_to_every_adapter() {
        let taken = |id: &str, hits: &str| named(id).expect("known").hit_condition(hits);
        assert_eq!(taken("gdb", "3").as_deref(), Ok("2"), "passed over");
        assert_eq!(taken("codelldb", ">= 3").as_deref(), Ok("3"));
        assert_eq!(taken("debugpy", " 3 ").as_deref(), Ok(">=3"));
        assert_eq!(taken("delve", "%3").as_deref(), Ok("%3"));
        assert!(taken("gdb", "%3").is_err());
    }

    #[test]
    fn test_another_editor_s_newest_copy_is_used_and_winter_s_own_before_it() {
        let dir = std::env::temp_dir().join(format!("winter-adapters-{}", std::process::id()));
        let (home, own) = (dir.join("home"), dir.join("own"));
        let put = |path: PathBuf| {
            fs::create_dir_all(path.parent().expect("a folder")).expect("made");
            fs::write(&path, "").expect("written");
            path.to_string_lossy().into_owned()
        };
        let codelldb = named("codelldb").expect("known");
        let found = || codelldb.command_in(&home, &own, &|_| None);
        assert_eq!(found(), None);
        let extensions = home.join(".vscode/extensions");
        put(extensions.join("vadimcn.vscode-lldb-1.9.2/adapter/codelldb"));
        let newest = put(extensions.join("vadimcn.vscode-lldb-1.11.4/adapter/codelldb"));
        assert_eq!(found(), Some(vec![newest]), "1.11 is after 1.9");
        let ours = put(own.join("codelldb/extension/adapter/codelldb"));
        assert_eq!(found(), Some(vec![ours]));
        let _ = fs::remove_dir_all(dir);
    }
}
