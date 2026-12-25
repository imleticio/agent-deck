//! The chat background preference (HU #20), after Talo's `use-chat-background.ts`: the image,
//! where it shows and its two opacities, and the window's look (HU #26), kept in
//! `<data_dir>/preferences.json`.

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::Value;
use talo_core::agents::{AgentModelChoice, PermissionLevel};

/// Highest opacity of either slider (Talo's `MAX_CHAT_BACKGROUND_OPACITY`).
pub const MAX_OPACITY: u8 = 70;

/// The sidebar's width in a new installation, and the least it can have.
pub const SIDEBAR_WIDTH: u16 = 256;
pub const SIDEBAR_MIN: u16 = 208;

/// The side panel's width in a new installation, and the least it can have.
pub const PANEL_WIDTH: u16 = 540;
pub const PANEL_MIN: u16 = 360;

/// The preference file in the data dir.
pub const FILE: &str = "preferences.json";

/// Settings' message when the saved image no longer exists.
pub const MISSING: &str = "The saved background image could not be found.";

/// Settings' message when the preference changed but could not be written.
pub const NOT_SAVED: &str = "The change could not be saved: it is lost when the app closes.";

/// Settings' message for an image that cannot be read or saved.
pub fn load_error(error: impl fmt::Display) -> String {
    format!("Could not load the background image: {error}")
}

/// Where the background shows: only in empty chats, or in every chat (the default).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Scope {
    #[default]
    All,
    Empty,
}

impl Scope {
    /// Both, in the order of Talo's `Show in chat` select.
    pub const ALL: [Scope; 2] = [Scope::All, Scope::Empty];

    fn key(self) -> &'static str {
        match self {
            Scope::All => "all",
            Scope::Empty => "empty",
        }
    }
}

/// The option's label in Talo's `Show in chat` select.
impl fmt::Display for Scope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Scope::All => "Before and during threads",
            Scope::Empty => "Only before messages",
        })
    }
}

/// The preferences as stored: `{"imagePath", "scope", "emptyOpacity", "sessionOpacity", "haze",
/// "translucentWindow", "sidebarWidth", "sidebarVisible"}`, `"lastModels"` if there is one, and
/// `"permissionLevel"`, `"byProject"`, `"panelWidth"`, `"detailsVisible"` and `"editor"` if they
/// are not the ones at first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preference {
    /// The image copied into `<data_dir>/backgrounds/`; `None`: no background.
    pub image_path: Option<String>,
    pub scope: Scope,
    /// Opacity in an empty chat, 0 to [`MAX_OPACITY`].
    pub empty_opacity: u8,
    /// Opacity in a chat with messages, 0 to [`MAX_OPACITY`].
    pub session_opacity: u8,
    /// `Haze background`: the image is drawn. Off by default, also with an image saved before
    /// this option existed.
    pub haze: bool,
    /// `Translucent window`: the macOS glass from the next start ([`crate::glass::backdrop`]).
    pub translucent: bool,
    /// The sidebar's last valid width ([`SIDEBAR_WIDTH`] at first), kept while it is hidden.
    pub sidebar_width: u16,
    pub sidebar_visible: bool,
    /// The model chosen last for a thread of each agent, by its id, with its effort: the next thread
    /// starts with it. None: the agent's own (HU #33).
    pub last_models: BTreeMap<String, AgentModelChoice>,
    /// `Default permission level`: what the agents of the threads started later may do without
    /// asking (HU #34).
    pub permission: PermissionLevel,
    /// `By project`: the threads are listed by project and worktree, and not by section (HU #7).
    pub by_project: bool,
    /// The side panel's last width ([`PANEL_WIDTH`] at first).
    pub panel_width: u16,
    /// The card with the details of the thread is shown over the chat.
    pub details_visible: bool,
    /// The editor that a folder was last opened in, by its id; `None`: the first one that is found.
    pub editor: Option<String>,
}

impl Default for Preference {
    fn default() -> Self {
        Self {
            image_path: None,
            scope: Scope::All,
            empty_opacity: 24,
            session_opacity: 14,
            haze: false,
            translucent: false,
            sidebar_width: SIDEBAR_WIDTH,
            sidebar_visible: true,
            last_models: BTreeMap::new(),
            permission: PermissionLevel::default(),
            by_project: true,
            panel_width: PANEL_WIDTH,
            details_visible: false,
            editor: None,
        }
    }
}

/// An opacity as Talo's `opacity()` keeps it: rounded and clamped to 0..=[`MAX_OPACITY`].
pub fn clamp_opacity(value: f64) -> u8 {
    value.clamp(0.0, f64::from(MAX_OPACITY)).round() as u8
}

/// The percentage shown next to a slider (Talo's `intensity()`).
pub fn intensity(opacity: u8) -> u8 {
    (f64::from(opacity) / f64::from(MAX_OPACITY) * 100.0).round() as u8
}

/// How the app writes the preference: [`save`], or another writer in tests.
pub type Writer = fn(&Path, &Preference) -> io::Result<()>;

/// `<data_dir>/preferences.json`.
pub fn path(data_dir: &Path) -> PathBuf {
    data_dir.join(FILE)
}

/// The preference in `data_dir`, read like Talo's `readPreference`: a missing or invalid file
/// gives the defaults; each field that is missing or of the wrong type gives its default, and
/// an out-of-range opacity is clamped. Only the permission level is not like that: what cannot be
/// read could have been the strictest one, so it counts as it.
pub fn load(data_dir: &Path) -> Preference {
    let defaults = Preference::default();
    let bytes = match fs::read(path(data_dir)) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return defaults,
        read => read.unwrap_or_default(),
    };
    let Ok(Value::Object(stored)) = serde_json::from_slice(&bytes) else {
        return Preference {
            permission: PermissionLevel::AskFirst,
            ..defaults
        };
    };
    let opacity = |key: &str, fallback| {
        stored
            .get(key)
            .and_then(Value::as_f64)
            .map_or(fallback, clamp_opacity)
    };
    let flag = |key: &str| stored.get(key).and_then(Value::as_bool).unwrap_or(false);
    Preference {
        image_path: stored
            .get("imagePath")
            .and_then(Value::as_str)
            .map(str::to_owned),
        scope: match stored.get("scope").and_then(Value::as_str) {
            Some("empty") => Scope::Empty,
            _ => Scope::All,
        },
        empty_opacity: opacity("emptyOpacity", defaults.empty_opacity),
        session_opacity: opacity("sessionOpacity", defaults.session_opacity),
        haze: flag("haze"),
        translucent: flag("translucentWindow"),
        sidebar_width: stored
            .get("sidebarWidth")
            .and_then(Value::as_f64)
            // The cast saturates.
            .map_or(defaults.sidebar_width, |width| {
                (width.round() as u16).max(SIDEBAR_MIN)
            }),
        sidebar_visible: stored
            .get("sidebarVisible")
            .and_then(Value::as_bool)
            .unwrap_or(defaults.sidebar_visible),
        last_models: stored
            .get("lastModels")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .filter_map(|(agent, model)| {
                let model = serde_json::from_value(model.clone()).ok()?;
                Some((agent.clone(), model))
            })
            .collect(),
        permission: stored.get("permissionLevel").map_or(defaults.permission, |level| {
            PermissionLevel::from_key(level.as_str().unwrap_or_default())
        }),
        by_project: stored
            .get("byProject")
            .and_then(Value::as_bool)
            .unwrap_or(defaults.by_project),
        panel_width: stored
            .get("panelWidth")
            .and_then(Value::as_f64)
            // As the sidebar's.
            .map_or(defaults.panel_width, |width| (width.round() as u16).max(PANEL_MIN)),
        details_visible: flag("detailsVisible"),
        editor: stored.get("editor").and_then(Value::as_str).map(str::to_owned),
    }
}

/// Writes `preference` to `data_dir` atomically: a temporary file in the same folder, then a
/// rename over `preferences.json`, so a reader never sees half a file. One line, keys in
/// [`Preference`]'s order.
pub fn save(data_dir: &Path, preference: &Preference) -> io::Result<()> {
    let mut json = format!(
        r#"{{"imagePath":{},"scope":"{}","emptyOpacity":{},"sessionOpacity":{},"haze":{},"translucentWindow":{},"sidebarWidth":{},"sidebarVisible":{}"#,
        Value::from(preference.image_path.clone()),
        preference.scope.key(),
        preference.empty_opacity,
        preference.session_opacity,
        preference.haze,
        preference.translucent,
        preference.sidebar_width,
        preference.sidebar_visible,
    );
    if !preference.last_models.is_empty() {
        let models = serde_json::to_string(&preference.last_models)?;
        json.push_str(&format!(r#","lastModels":{models}"#));
    }
    if preference.permission != PermissionLevel::default() {
        let level = preference.permission.key();
        json.push_str(&format!(r#","permissionLevel":"{level}""#));
    }
    if !preference.by_project {
        json.push_str(r#","byProject":false"#);
    }
    if preference.panel_width != PANEL_WIDTH {
        json.push_str(&format!(r#","panelWidth":{}"#, preference.panel_width));
    }
    if preference.details_visible {
        json.push_str(r#","detailsVisible":true"#);
    }
    if let Some(editor) = &preference.editor {
        json.push_str(&format!(r#","editor":{}"#, Value::from(editor.as_str())));
    }
    json.push('}');
    let temporary = data_dir.join(format!("{FILE}.tmp"));
    fs::write(&temporary, json)?;
    fs::rename(&temporary, path(data_dir))
}

/// Decodes the image at `path` (any format Talo accepts), to tell an unreadable file before it is
/// saved. Blocking: run it off the UI thread.
pub fn check_image(path: &Path) -> Result<(), String> {
    image::ImageReader::open(path)
        .map_err(|error| error.to_string())?
        .with_guessed_format()
        .map_err(|error| error.to_string())?
        .decode()
        .map(|_| ())
        .map_err(|error| error.to_string())
}
