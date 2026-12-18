//! Terminal config (S12–S15): Ghostty's config files are the base and
//! `~/.config/agent-deck/config.toml` `[terminal]` overrides single keys.
//! Kept apart from the GUI so HU #2 and the MVP can reuse it.
//!
//! Supported keys: `font-family`, `font-size`, `background`, `foreground`,
//! `cursor-color`, `cursor-text`, `selection-background`,
//! `selection-foreground` and `palette`. Any other key is ignored. Colors
//! are hex (`#RRGGBB`, `RRGGBB`, `#RGB`); X11 color names are not supported.

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

pub type Rgb = [u8; 3];

/// System monospace font and Ghostty's macOS default size (points).
pub const DEFAULT_FONT_FAMILY: &str = "Menlo";
pub const DEFAULT_FONT_SIZE: f32 = 13.0;
/// Ghostty's default colors (`Config.zig`).
pub const DEFAULT_BACKGROUND: Rgb = [0x28, 0x2c, 0x34];
pub const DEFAULT_FOREGROUND: Rgb = [0xff, 0xff, 0xff];

/// Where a value came from: a file (shown with `~` for the home) and line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    pub file: String,
    pub line: usize,
}

impl std::fmt::Display for Source {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:{}", self.file, self.line)
    }
}

/// An effective value and its source; `None` is the default.
#[derive(Clone, Debug, PartialEq)]
pub struct Setting<T> {
    pub value: T,
    pub source: Option<Source>,
}

impl<T> Setting<T> {
    fn default(value: T) -> Setting<T> {
        Setting { value, source: None }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    pub font_family: Setting<String>,
    /// Points, like Ghostty.
    pub font_size: Setting<f32>,
    pub background: Setting<Rgb>,
    pub foreground: Setting<Rgb>,
    pub cursor_color: Setting<Option<Rgb>>,
    pub cursor_text: Setting<Option<Rgb>>,
    pub selection_background: Setting<Option<Rgb>>,
    pub selection_foreground: Setting<Option<Rgb>>,
    /// 256 entries.
    pub palette: Vec<Setting<Rgb>>,
    /// `Valor inválido en <archivo>:<línea>: <clave> = <valor>` per bad value.
    pub warnings: Vec<String>,
}

impl Default for Config {
    fn default() -> Config {
        Config {
            font_family: Setting::default(DEFAULT_FONT_FAMILY.to_string()),
            font_size: Setting::default(DEFAULT_FONT_SIZE),
            background: Setting::default(DEFAULT_BACKGROUND),
            foreground: Setting::default(DEFAULT_FOREGROUND),
            cursor_color: Setting::default(None),
            cursor_text: Setting::default(None),
            selection_background: Setting::default(None),
            selection_foreground: Setting::default(None),
            palette: default_palette().into_iter().map(Setting::default).collect(),
            warnings: Vec::new(),
        }
    }
}

/// Ghostty's built-in 256-color palette, from libghostty-vt.
fn default_palette() -> Vec<Rgb> {
    ghostty_vt::style::Palette::default().0.iter().map(|c| [c.r, c.g, c.b]).collect()
}

/// The config files, in load order.
#[derive(Clone, Debug)]
pub struct Paths {
    home: PathBuf,
    pub ghostty: Vec<PathBuf>,
    pub agent_deck: PathBuf,
}

impl Paths {
    /// Ghostty's macOS order (`Config.loadDefaultFiles` in Ghostty's
    /// `src/config/Config.zig`, main branch / 1.3): the XDG dir
    /// (`$XDG_CONFIG_HOME`, else `~/.config`) `ghostty/config` then
    /// `ghostty/config.ghostty` — when both exist Ghostty warns and loads
    /// "them both in that order" —, then the same two names in
    /// `~/Library/Application Support/com.mitchellh.ghostty/`. Later files
    /// win. Ghostty 1.2.3 (installed here) only reads `config`; with no
    /// `config.ghostty` both behave the same.
    pub fn new(home: &Path, xdg_config_home: Option<&Path>) -> Paths {
        let xdg = match xdg_config_home {
            Some(dir) if !dir.as_os_str().is_empty() => dir.to_path_buf(),
            _ => home.join(".config"),
        };
        let app_support = home.join("Library/Application Support/com.mitchellh.ghostty");
        Paths {
            home: home.to_path_buf(),
            ghostty: vec![
                xdg.join("ghostty/config"),
                xdg.join("ghostty/config.ghostty"),
                app_support.join("config"),
                app_support.join("config.ghostty"),
            ],
            agent_deck: home.join(".config/agent-deck/config.toml"),
        }
    }

    /// From `$HOME` and `$XDG_CONFIG_HOME`.
    pub fn from_env() -> Paths {
        let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
        let xdg = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from);
        Paths::new(&home, xdg.as_deref())
    }

    fn display(&self, path: &Path) -> String {
        match path.strip_prefix(&self.home) {
            Ok(rest) if !self.home.as_os_str().is_empty() => format!("~/{}", rest.display()),
            _ => path.display().to_string(),
        }
    }
}

/// Loads the Ghostty files, then the agent-deck overrides. Missing files
/// are skipped silently.
pub fn load(paths: &Paths) -> Config {
    let mut loader = Loader {
        config: Config::default(),
        family_set: false,
    };
    for path in &paths.ghostty {
        let Ok(text) = fs::read_to_string(path) else { continue };
        let file = paths.display(path);
        for (i, line) in text.lines().enumerate() {
            if let Some((key, value)) = ghostty_line(line) {
                let source = Source { file: file.clone(), line: i + 1 };
                loader.apply(key, value, &display(key, value), source, false);
            }
        }
    }
    if let Ok(text) = fs::read_to_string(&paths.agent_deck) {
        let file = paths.display(&paths.agent_deck);
        for (line, key, raw, values) in toml_terminal(&text) {
            let source = Source { file: file.clone(), line };
            let shown = format!("{key} = {raw}");
            match values {
                Some(values) if key == "palette" || values.len() == 1 => {
                    for value in &values {
                        loader.apply(key, Some(value), &shown, source.clone(), true);
                    }
                }
                _ => loader.invalid(key, &shown, &source),
            }
        }
    }
    loader.config
}

fn display(key: &str, value: Option<&str>) -> String {
    match value {
        Some(value) => format!("{key} = {value}"),
        None => key.to_string(),
    }
}

/// One Ghostty config line as Ghostty's `LineIterator` (`src/cli/args.zig`)
/// reads it: trimmed (CR included), blank lines and `#` comments skipped,
/// split at the first `=`, key and value trimmed, one pair of surrounding
/// double quotes removed. No `=` means no value.
fn ghostty_line(line: &str) -> Option<(&str, Option<&str>)> {
    let line = line.trim_matches([' ', '\t', '\r']);
    if line.is_empty() || line.starts_with('#') {
        return None;
    }
    let Some((key, value)) = line.split_once('=') else {
        return Some((line, None));
    };
    let value = value.trim_matches([' ', '\t']);
    let value = match value.strip_prefix('"').and_then(|v| v.strip_suffix('"')) {
        Some(inner) => inner,
        None => value,
    };
    Some((key.trim_matches([' ', '\t']), Some(value)))
}

/// `(line, key, raw value, values)` of each `key = value` in the
/// `[terminal]` table. A TOML subset: `#` comments, basic or literal
/// strings, bare values such as numbers, and one-line arrays of strings
/// (for `palette`). `values` is `None` when the value cannot be read.
fn toml_terminal(text: &str) -> Vec<(usize, &str, &str, Option<Vec<String>>)> {
    let mut entries = Vec::new();
    let mut in_terminal = false;
    for (i, line) in text.lines().enumerate() {
        let line = strip_toml_comment(line).trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') {
            in_terminal = line == "[terminal]";
            continue;
        }
        let Some((key, raw)) = line.split_once('=').filter(|_| in_terminal) else { continue };
        let key = key.trim().trim_matches('"');
        let raw = raw.trim();
        let values = match raw.strip_prefix('[').and_then(|v| v.strip_suffix(']')) {
            Some(items) => items
                .split(',')
                .map(str::trim)
                .filter(|item| !item.is_empty())
                .map(toml_string)
                .collect(),
            None => Some(vec![toml_string(raw).unwrap_or_else(|| raw.to_string())]),
        };
        entries.push((i + 1, key, raw, values));
    }
    entries
}

fn toml_string(value: &str) -> Option<String> {
    ['"', '\'']
        .iter()
        .find_map(|q| value.strip_prefix(*q).and_then(|v| v.strip_suffix(*q)))
        .map(str::to_string)
}

/// The line up to a `#` outside a string.
fn strip_toml_comment(line: &str) -> &str {
    let mut quote = None;
    for (i, c) in line.char_indices() {
        match (quote, c) {
            (None, '"' | '\'') => quote = Some(c),
            (Some(q), _) if c == q => quote = None,
            (None, '#') => return &line[..i],
            _ => {}
        }
    }
    line
}

struct Loader {
    config: Config,
    /// Ghostty's `font-family` is a list: the first entry is the font and
    /// later ones are fallbacks, so a later file does not replace it; an
    /// empty value clears the list. agent-deck overrides replace it.
    family_set: bool,
}

impl Loader {
    /// Applies one value. `shown` is the `key = value` text for warnings.
    fn apply(&mut self, key: &str, value: Option<&str>, shown: &str, source: Source, replace: bool) {
        let c = &mut self.config;
        let Some(value) = value else {
            if is_supported(key) {
                self.invalid(key, shown, &source);
            }
            return;
        };
        let at = source.clone();
        let ok = match key {
            "font-family" => {
                if value.is_empty() {
                    c.font_family = Setting::default(DEFAULT_FONT_FAMILY.to_string());
                    self.family_set = false;
                } else if replace || !self.family_set {
                    c.font_family = Setting { value: value.to_string(), source: Some(source) };
                    self.family_set = true;
                }
                true
            }
            "font-size" => set(&mut c.font_size, value, DEFAULT_FONT_SIZE, source, |v| {
                v.parse::<f32>().ok().filter(|s| s.is_finite() && *s > 0.0)
            }),
            "background" => set(&mut c.background, value, DEFAULT_BACKGROUND, source, parse_color),
            "foreground" => set(&mut c.foreground, value, DEFAULT_FOREGROUND, source, parse_color),
            "cursor-color" => set(&mut c.cursor_color, value, None, source, |v| parse_color(v).map(Some)),
            "cursor-text" => set(&mut c.cursor_text, value, None, source, |v| parse_color(v).map(Some)),
            "selection-background" => {
                set(&mut c.selection_background, value, None, source, |v| parse_color(v).map(Some))
            }
            "selection-foreground" => {
                set(&mut c.selection_foreground, value, None, source, |v| parse_color(v).map(Some))
            }
            "palette" => self.palette(value, source),
            _ => true,
        };
        if !ok {
            self.invalid(key, shown, &at);
        }
    }

    /// `N=COLOR`, N in decimal or with a `0b`/`0o`/`0x` prefix (Ghostty's
    /// `Palette.parseCLI`). An empty value resets the whole palette. A bad
    /// color resets that entry to the default.
    fn palette(&mut self, value: &str, source: Source) -> bool {
        let palette = &mut self.config.palette;
        if value.is_empty() {
            *palette = default_palette().into_iter().map(Setting::default).collect();
            return true;
        }
        let Some((index, color)) = value.split_once('=') else { return false };
        let Some(index) = parse_index(index.trim_matches([' ', '\t'])) else { return false };
        match parse_color(color) {
            Some(rgb) => palette[index] = Setting { value: rgb, source: Some(source) },
            None => {
                palette[index] = Setting::default(default_palette()[index]);
                return false;
            }
        }
        true
    }

    /// Records the warning and resets the key to its default (S15).
    fn invalid(&mut self, key: &str, shown: &str, source: &Source) {
        let c = &mut self.config;
        match key {
            "font-family" => c.font_family = Setting::default(DEFAULT_FONT_FAMILY.to_string()),
            "font-size" => c.font_size = Setting::default(DEFAULT_FONT_SIZE),
            "background" => c.background = Setting::default(DEFAULT_BACKGROUND),
            "foreground" => c.foreground = Setting::default(DEFAULT_FOREGROUND),
            "cursor-color" => c.cursor_color = Setting::default(None),
            "cursor-text" => c.cursor_text = Setting::default(None),
            "selection-background" => c.selection_background = Setting::default(None),
            "selection-foreground" => c.selection_foreground = Setting::default(None),
            // A bad palette line names no entry we could reset.
            _ => {}
        }
        c.warnings.push(format!("Valor inválido en {source}: {shown}"));
    }
}

fn is_supported(key: &str) -> bool {
    matches!(
        key,
        "font-family"
            | "font-size"
            | "background"
            | "foreground"
            | "cursor-color"
            | "cursor-text"
            | "selection-background"
            | "selection-foreground"
            | "palette"
    )
}

/// Sets `setting` from `value`: an empty value is the default (as in
/// Ghostty), a value `parse` rejects returns `false`.
fn set<T>(setting: &mut Setting<T>, value: &str, default: T, source: Source, parse: impl Fn(&str) -> Option<T>) -> bool {
    let parsed = if value.is_empty() { Some(default) } else { parse(value) };
    match parsed {
        Some(value) => {
            *setting = Setting { value, source: Some(source) };
            true
        }
        None => false,
    }
}

/// Hex color as Ghostty's `Color.fromHex`: optional `#`, 6 or 3 digits.
fn parse_color(value: &str) -> Option<Rgb> {
    let hex = value.trim_matches([' ', '\t']);
    let hex = hex.strip_prefix('#').unwrap_or(hex);
    if !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let digit = |i: usize| u8::from_str_radix(&hex[i..i + 1], 16).ok();
    let mut rgb = [0u8; 3];
    for (i, channel) in rgb.iter_mut().enumerate() {
        *channel = match hex.len() {
            6 => digit(2 * i)? * 16 + digit(2 * i + 1)?,
            3 => digit(i)? * 17,
            _ => return None,
        };
    }
    Some(rgb)
}

fn parse_index(index: &str) -> Option<usize> {
    let (digits, radix) = match index.get(..2) {
        Some("0x") => (&index[2..], 16),
        Some("0o") => (&index[2..], 8),
        Some("0b") => (&index[2..], 2),
        _ => (index, 10),
    };
    u8::from_str_radix(digits, radix).ok().map(usize::from)
}

impl Config {
    /// The `--print-config` output: one `key = value   (file:line)` line
    /// per key, `(default)` when no file set it, and the 256 palette
    /// entries. Columns as in the issue's example.
    pub fn print(&self) -> String {
        let mut out = String::new();
        let mut line = |key: &str, value: String, source: &Option<Source>| {
            let source = source.as_ref().map_or("default".to_string(), Source::to_string);
            let _ = writeln!(out, "{key:<11} = {value:<27} ({source})");
        };
        let hex = |[r, g, b]: Rgb| format!("#{r:02x}{g:02x}{b:02x}");
        let opt = |c: Option<Rgb>| c.map_or("unset".to_string(), hex);
        line("font-family", self.font_family.value.clone(), &self.font_family.source);
        line("font-size", self.font_size.value.to_string(), &self.font_size.source);
        line("background", hex(self.background.value), &self.background.source);
        line("foreground", hex(self.foreground.value), &self.foreground.source);
        line("cursor-color", opt(self.cursor_color.value), &self.cursor_color.source);
        line("cursor-text", opt(self.cursor_text.value), &self.cursor_text.source);
        line("selection-background", opt(self.selection_background.value), &self.selection_background.source);
        line("selection-foreground", opt(self.selection_foreground.value), &self.selection_foreground.source);
        for (i, entry) in self.palette.iter().enumerate() {
            line("palette", format!("{i}={}", hex(entry.value)), &entry.source);
        }
        out
    }
}
