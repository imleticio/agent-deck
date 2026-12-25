//! The programs of this computer that open a folder: editors, terminals and Finder.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use crate::errors::{AppError, AppResult};
use crate::search_path;

/// How long macOS may take to open one.
const LIMIT: Duration = Duration::from_secs(20);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Editor,
    Terminal,
    Files,
}

/// A program that is known.
#[derive(Debug, PartialEq, Eq)]
pub struct Editor {
    /// How the preferences name it.
    pub id: &'static str,
    pub name: &'static str,
    pub kind: Kind,
    /// The bundle id and the file name of each of its editions, the best one first.
    editions: &'static [(&'static str, &'static str)],
}

/// One that is installed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed {
    pub editor: &'static Editor,
    pub bundle: &'static str,
    pub path: PathBuf,
}

const fn editor(
    id: &'static str,
    name: &'static str,
    editions: &'static [(&'static str, &'static str)],
) -> Editor {
    Editor { id, name, kind: Kind::Editor, editions }
}

const fn terminal(
    id: &'static str,
    name: &'static str,
    editions: &'static [(&'static str, &'static str)],
) -> Editor {
    Editor { id, name, kind: Kind::Terminal, editions }
}

/// Those that are looked for, in the order they are offered.
pub static KNOWN: [Editor; 23] = [
    editor("vscode", "VS Code", &[("com.microsoft.VSCode", "Visual Studio Code")]),
    editor("cursor", "Cursor", &[("com.todesktop.230313mzl4w4u92", "Cursor")]),
    editor("windsurf", "Windsurf", &[("com.exafunction.windsurf", "Windsurf")]),
    editor("zed", "Zed", &[("dev.zed.Zed", "Zed")]),
    editor("antigravity", "Antigravity", &[("com.google.antigravity", "Antigravity")]),
    editor("xcode", "Xcode", &[("com.apple.dt.Xcode", "Xcode")]),
    editor(
        "idea",
        "IntelliJ IDEA",
        &[("com.jetbrains.intellij", "IntelliJ IDEA"), ("com.jetbrains.intellij.ce", "IntelliJ IDEA CE")],
    ),
    editor("webstorm", "WebStorm", &[("com.jetbrains.WebStorm", "WebStorm")]),
    editor(
        "pycharm",
        "PyCharm",
        &[("com.jetbrains.pycharm", "PyCharm"), ("com.jetbrains.pycharm.ce", "PyCharm CE")],
    ),
    editor("goland", "GoLand", &[("com.jetbrains.goland", "GoLand")]),
    editor("rustrover", "RustRover", &[("com.jetbrains.rustrover", "RustRover")]),
    editor("clion", "CLion", &[("com.jetbrains.CLion", "CLion")]),
    editor("phpstorm", "PhpStorm", &[("com.jetbrains.PhpStorm", "PhpStorm")]),
    editor("rubymine", "RubyMine", &[("com.jetbrains.rubymine", "RubyMine")]),
    editor("rider", "Rider", &[("com.jetbrains.rider", "Rider")]),
    editor(
        "sublime",
        "Sublime Text",
        &[("com.sublimetext.4", "Sublime Text"), ("com.sublimetext.3", "Sublime Text 3")],
    ),
    editor("nova", "Nova", &[("com.panic.Nova", "Nova")]),
    editor("android-studio", "Android Studio", &[("com.google.android.studio", "Android Studio")]),
    terminal("terminal", "Terminal", &[("com.apple.Terminal", "Terminal")]),
    terminal("iterm", "iTerm", &[("com.googlecode.iterm2", "iTerm")]),
    terminal("ghostty", "Ghostty", &[("com.mitchellh.ghostty", "Ghostty")]),
    terminal("warp", "Warp", &[("dev.warp.Warp-Stable", "Warp")]),
    Editor {
        id: "finder",
        name: "Finder",
        kind: Kind::Files,
        editions: &[("com.apple.finder", "Finder")],
    },
];

/// Where programs usually are.
pub fn folders() -> Vec<PathBuf> {
    let system = [
        "/Applications",
        "/System/Applications/Utilities",
        "/System/Library/CoreServices",
    ];
    let own = dirs::home_dir().map(|home| home.join("Applications"));
    system.into_iter().map(PathBuf::from).chain(own).collect()
}

/// The ones that are installed, each once: where `place` says that a bundle id is, or in one of
/// `folders`. It reads the disk.
pub fn installed(place: impl Fn(&str) -> Option<PathBuf>, folders: &[PathBuf]) -> Vec<Installed> {
    let find = |editor: &'static Editor| {
        let known = editor.editions.iter().find_map(|(bundle, _)| {
            let path = place(bundle).filter(|path| path.is_dir())?;
            Some(Installed { editor, bundle, path })
        });
        known.or_else(|| {
            editor.editions.iter().find_map(|(bundle, file)| {
                let mut paths = folders.iter().map(|folder| folder.join(format!("{file}.app")));
                let path = paths.find(|path| path.is_dir())?;
                Some(Installed { editor, bundle, path })
            })
        })
    };
    KNOWN.iter().filter_map(find).collect()
}

/// Opens `folder` in the program with this bundle id.
pub async fn open(bundle: &str, folder: &Path) -> AppResult<()> {
    let place = folder.to_owned();
    let there = tokio::task::spawn_blocking(move || place.is_absolute() && place.is_dir()).await;
    if !matches!(there, Ok(true)) {
        return Err(AppError::new("validation", "The repository folder is no longer available."));
    }
    let failed = |error: String| AppError::new("open", error);
    let mut command = search_path::command("open").await;
    command.args(["-b", bundle]).arg(folder).stdin(Stdio::null()).kill_on_drop(true);
    let output = tokio::time::timeout(LIMIT, command.output())
        .await
        .map_err(|_| failed(format!("macOS did not open it in {} s.", LIMIT.as_secs())))?
        .map_err(|error| failed(error.to_string()))?;
    if output.status.success() {
        return Ok(());
    }
    let error = String::from_utf8_lossy(&output.stderr).trim().to_owned();
    Err(failed(if error.is_empty() { "macOS could not open it.".into() } else { error }))
}
