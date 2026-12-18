//! S12–S15: Ghostty config as the base, agent-deck overrides,
//! `--print-config`, missing and invalid config. Every test uses a fresh
//! temp home; the real home is never read.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{OnceLock, mpsc};
use std::time::{Duration, Instant};

use ghostty_vt::style::Palette;
use talo_terminal::config::{self, Config, Paths, Rgb, Source};
use talo_terminal::pty::PtyEvent;
use talo_terminal::render::Fonts;
use talo_terminal::session::Session;

const XDG: &str = ".config/ghostty/config";
const XDG_NEW: &str = ".config/ghostty/config.ghostty";
const APP: &str = "Library/Application Support/com.mitchellh.ghostty/config";
const APP_NEW: &str = "Library/Application Support/com.mitchellh.ghostty/config.ghostty";
const AGENT_DECK: &str = ".config/agent-deck/config.toml";

/// A temp home, removed on drop.
struct Home(PathBuf);

impl Home {
    fn new() -> Home {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "terminal-render-config-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        fs::create_dir_all(&dir).unwrap();
        Home(dir)
    }

    fn write(&self, rel: &str, text: &str) -> &Home {
        let path = self.0.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
        self
    }

    fn load(&self) -> Config {
        config::load(&Paths::new(&self.0, None))
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn src(file: &str, line: usize) -> Option<Source> {
    Some(Source { file: format!("~/{file}"), line })
}

fn default_palette() -> Vec<Rgb> {
    Palette::default().0.iter().map(|c| [c.r, c.g, c.b]).collect()
}

#[test]
fn s12_parses_quotes_comments_blank_lines_whitespace_and_palette() {
    let home = Home::new();
    home.write(
        XDG,
        "# a comment\n\
         \x20  # an indented comment\n\
         \n\
         font-family = \"JetBrainsMono NFM Regular\"\n\
         font-size=14.5\n\
         \x20 background   =   #090909  \n\
         foreground = BDBDBD\r\n\
         palette = 0=#323437\n\
         palette =  1 = #FF5454\n\
         palette = 0x02=#345\n\
         cursor-color = #9e9e9e\n\
         cursor-text = 080808\n\
         selection-background = #191919\n\
         selection-foreground = #e4e4e7\n",
    );
    let c = home.load();
    assert_eq!(c.warnings, Vec::<String>::new());
    assert_eq!(c.font_family.value, "JetBrainsMono NFM Regular");
    assert_eq!(c.font_family.source, src(XDG, 4));
    assert_eq!((c.font_size.value, c.font_size.source), (14.5, src(XDG, 5)));
    assert_eq!((c.background.value, c.background.source), ([0x09, 0x09, 0x09], src(XDG, 6)));
    assert_eq!((c.foreground.value, c.foreground.source), ([0xbd, 0xbd, 0xbd], src(XDG, 7)));
    assert_eq!(c.palette[0].value, [0x32, 0x34, 0x37]);
    assert_eq!(c.palette[0].source, src(XDG, 8));
    assert_eq!(c.palette[1].value, [0xff, 0x54, 0x54]);
    assert_eq!(c.palette[2].value, [0x33, 0x44, 0x55], "hex index, short hex color");
    assert_eq!(c.palette[2].source, src(XDG, 10));
    assert_eq!(c.palette[3].value, default_palette()[3]);
    assert_eq!(c.palette[3].source, None);
    assert_eq!(c.cursor_color.value, Some([0x9e, 0x9e, 0x9e]));
    assert_eq!(c.cursor_text.value, Some([0x08, 0x08, 0x08]));
    assert_eq!(c.selection_background.value, Some([0x19, 0x19, 0x19]));
    assert_eq!(c.selection_foreground.value, Some([0xe4, 0xe4, 0xe7]));
    assert_eq!(c.selection_foreground.source, src(XDG, 14));
}

#[test]
fn s12_last_file_that_defines_a_key_wins_in_ghostty_macos_order() {
    let home = Home::new();
    home.write(XDG, "font-family = \"JetBrainsMono NFM Regular\"\nfont-size = 20\ncursor-color = #111111\n")
        .write(XDG_NEW, "cursor-color = #222222\nbackground = #010101\n")
        .write(APP, "background = #090909\nforeground = #bdbdbd\nfont-size = 14\n")
        .write(APP_NEW, "foreground = #0a0a0a\n");
    let c = home.load();
    assert_eq!(c.warnings, Vec::<String>::new());
    assert_eq!((c.font_family.value.as_str(), c.font_family.source), ("JetBrainsMono NFM Regular", src(XDG, 1)));
    assert_eq!((c.font_size.value, c.font_size.source), (14.0, src(APP, 3)));
    // `config.ghostty` is read after `config` in the same directory.
    assert_eq!((c.cursor_color.value, c.cursor_color.source), (Some([0x22; 3]), src(XDG_NEW, 1)));
    assert_eq!((c.background.value, c.background.source), ([0x09; 3], src(APP, 1)));
    assert_eq!((c.foreground.value, c.foreground.source), ([0x0a; 3], src(APP_NEW, 1)));
}

#[test]
fn s12_font_family_keeps_the_first_family_like_ghostty_and_empty_resets_it() {
    // Ghostty's font-family is a list: later definitions are fallbacks,
    // the first one is the font; `font-family =` clears the list.
    let home = Home::new();
    home.write(XDG, "font-family = First\nfont-family = Fallback\n")
        .write(APP, "font-family = Later\n");
    let c = home.load();
    assert_eq!((c.font_family.value.as_str(), c.font_family.source), ("First", src(XDG, 1)));

    let home = Home::new();
    home.write(XDG, "font-family = First\nfont-size = 20\n")
        .write(APP, "font-family =\nfont-family = Second\nfont-size =\n");
    let c = home.load();
    assert_eq!((c.font_family.value.as_str(), c.font_family.source), ("Second", src(APP, 2)));
    assert_eq!(c.font_size.value, config::DEFAULT_FONT_SIZE, "an empty value resets to the default");
}

#[test]
fn s12_honors_xdg_config_home() {
    let home = Home::new();
    home.write(XDG, "font-size = 20\n").write("xdg/ghostty/config", "font-size = 15\n");
    let c = config::load(&Paths::new(&home.0, Some(&home.0.join("xdg"))));
    assert_eq!((c.font_size.value, c.font_size.source), (15.0, src("xdg/ghostty/config", 1)));
}

#[test]
fn s13_agent_deck_terminal_section_overrides_ghostty_per_key() {
    let home = Home::new();
    home.write(XDG, "font-family = \"JetBrainsMono NFM Regular\"\nfont-size = 14\n")
        .write(APP, "background = #090909\n")
        .write(
            AGENT_DECK,
            "# agent-deck\n\
             font-size = 99\n\
             [terminal]\n\
             font-size = 16 # points\n\
             background = \"#101010\"\n\
             palette = [\"1=#ff0000\", \"2=#00ff00\"]\n\
             [other]\n\
             foreground = \"#000000\"\n",
        );
    let c = home.load();
    assert_eq!(c.warnings, Vec::<String>::new());
    assert_eq!((c.font_size.value, c.font_size.source), (16.0, src(AGENT_DECK, 4)));
    assert_eq!((c.background.value, c.background.source), ([0x10; 3], src(AGENT_DECK, 5)));
    assert_eq!((c.palette[1].value, c.palette[2].value), ([0xff, 0, 0], [0, 0xff, 0]));
    assert_eq!(c.palette[2].source, src(AGENT_DECK, 6));
    // The rest still comes from Ghostty or the defaults.
    assert_eq!((c.font_family.value.as_str(), c.font_family.source), ("JetBrainsMono NFM Regular", src(XDG, 1)));
    assert_eq!((c.foreground.value, c.foreground.source), (config::DEFAULT_FOREGROUND, None));
}

#[test]
fn s13_agent_deck_font_family_replaces_ghosttys() {
    let home = Home::new();
    home.write(XDG, "font-family = First\n")
        .write(AGENT_DECK, "[terminal]\nfont-family = \"Menlo\"\n");
    let c = home.load();
    assert_eq!((c.font_family.value.as_str(), c.font_family.source), ("Menlo", src(AGENT_DECK, 2)));
}

#[test]
fn s15_no_config_files_gives_the_defaults_without_warnings() {
    let home = Home::new();
    let c = home.load();
    assert_eq!(c, Config::default());
    assert_eq!(c.warnings, Vec::<String>::new());
    assert_eq!((c.font_family.value.as_str(), c.font_family.source.clone()), ("Menlo", None));
    assert_eq!((c.font_size.value, c.font_size.source.clone()), (13.0, None));
    assert_eq!(c.background.value, [0x28, 0x2c, 0x34]);
    assert_eq!(c.foreground.value, [0xff, 0xff, 0xff]);
    assert_eq!((c.cursor_color.value, c.cursor_text.value), (None, None));
    assert_eq!((c.selection_background.value, c.selection_foreground.value), (None, None));
    let palette: Vec<Rgb> = c.palette.iter().map(|s| s.value).collect();
    assert_eq!(palette, default_palette());
    assert!(c.palette.iter().all(|s| s.source.is_none()));
}

#[test]
fn s15_invalid_value_warns_exactly_and_uses_the_default_for_that_key() {
    let home = Home::new();
    home.write(XDG, "font-size = 20\nfont-size = abc\nbackground = #zzz\nforeground = #bdbdbd\npalette = 300=#000000\npalette = 4=nope\n")
        .write(AGENT_DECK, "[terminal]\ncursor-color = 12\n");
    let c = home.load();
    assert_eq!(
        c.warnings,
        vec![
            "Valor inválido en ~/.config/ghostty/config:2: font-size = abc",
            "Valor inválido en ~/.config/ghostty/config:3: background = #zzz",
            "Valor inválido en ~/.config/ghostty/config:5: palette = 300=#000000",
            "Valor inválido en ~/.config/ghostty/config:6: palette = 4=nope",
            "Valor inválido en ~/.config/agent-deck/config.toml:2: cursor-color = 12",
        ]
    );
    assert_eq!((c.font_size.value, c.font_size.source), (13.0, None));
    assert_eq!((c.background.value, c.background.source), (config::DEFAULT_BACKGROUND, None));
    assert_eq!((c.cursor_color.value, c.cursor_color.source), (None, None));
    assert_eq!((c.palette[4].value, c.palette[4].source.clone()), (default_palette()[4], None));
    // Valid keys around them still apply.
    assert_eq!((c.foreground.value, c.foreground.source), ([0xbd; 3], src(XDG, 4)));
}

#[test]
fn s15_unsupported_keys_are_ignored_silently() {
    let home = Home::new();
    home.write(
        XDG,
        "theme = \"light:Horizon Bright,dark:Broadcast\"\nwindow-padding-x = 18\ncustom-shader = /x.glsl\nnot-a-key\nfont-size = 14\n",
    );
    let c = home.load();
    assert_eq!(c.warnings, Vec::<String>::new());
    assert_eq!((c.font_size.value, c.font_size.source), (14.0, src(XDG, 5)));
}

/// The `--print-config` text for `c`, built line by line from the format
/// in the issue's example.
fn expected_print(lines: &[(&str, &str, &str)], c: &Config) -> String {
    let mut out: String = lines
        .iter()
        .map(|(k, v, s)| format!("{k:<11} = {v:<27} ({s})\n"))
        .collect();
    for (i, p) in c.palette.iter().enumerate() {
        let [r, g, b] = p.value;
        let s = p.source.as_ref().map_or("default".to_string(), |s| s.to_string());
        out += &format!("{:<11} = {:<27} ({s})\n", "palette", format!("{i}=#{r:02x}{g:02x}{b:02x}"));
    }
    out
}

const ISSUE_XDG: &str = "theme = \"light:Horizon Bright,dark:Broadcast\"\n\nfont-family = \"JetBrainsMono NFM Regular\"\nfont-size = 20\n";

fn issue_app_support() -> String {
    let mut s = String::from("background = #090909\nforeground = #bdbdbd\ncursor-color = #9e9e9e\npalette = 0=#323437\n");
    s += &"\n".repeat(19);
    s += "font-size = 14\n";
    s
}

#[test]
fn s14_print_config_shows_effective_values_and_their_file_and_line() {
    let home = Home::new();
    home.write(XDG, ISSUE_XDG).write(APP, &issue_app_support());
    let c = home.load();
    let app = "~/Library/Application Support/com.mitchellh.ghostty/config";
    let printed = c.print();
    // The three lines of the issue's example, verbatim.
    assert!(printed.starts_with(
        "font-family = JetBrainsMono NFM Regular   (~/.config/ghostty/config:3)\n\
         font-size   = 14                          (~/Library/Application Support/com.mitchellh.ghostty/config:24)\n\
         background  = #090909                     (~/Library/Application Support/com.mitchellh.ghostty/config:1)\n"
    ), "{printed}");
    let expected = expected_print(
        &[
            ("font-family", "JetBrainsMono NFM Regular", "~/.config/ghostty/config:3"),
            ("font-size", "14", &format!("{app}:24")),
            ("background", "#090909", &format!("{app}:1")),
            ("foreground", "#bdbdbd", &format!("{app}:2")),
            ("cursor-color", "#9e9e9e", &format!("{app}:3")),
            ("cursor-text", "unset", "default"),
            ("selection-background", "unset", "default"),
            ("selection-foreground", "unset", "default"),
        ],
        &c,
    );
    assert_eq!(printed, expected);
    assert!(printed.contains(&format!("palette     = 0=#323437                   ({app}:4)\n")));
}

#[test]
fn s14_print_config_of_the_defaults() {
    let c = Config::default();
    let expected = expected_print(
        &[
            ("font-family", "Menlo", "default"),
            ("font-size", "13", "default"),
            ("background", "#282c34", "default"),
            ("foreground", "#ffffff", "default"),
            ("cursor-color", "unset", "default"),
            ("cursor-text", "unset", "default"),
            ("selection-background", "unset", "default"),
            ("selection-foreground", "unset", "default"),
        ],
        &c,
    );
    assert_eq!(c.print(), expected);
}

/// The `standalone` example binary. Cargo gives tests the path of `[[bin]]`
/// targets only (`CARGO_BIN_EXE_*`), not of examples, so build it once per
/// test run with the same cargo and profile as this test and take the path
/// cargo reports for it.
fn standalone() -> &'static Path {
    static EXE: OnceLock<PathBuf> = OnceLock::new();
    EXE.get_or_init(|| {
        // target/<profile dir>/deps/<this test>
        let me = std::env::current_exe().unwrap();
        let profile = match me.parent().and_then(Path::parent).and_then(Path::file_name) {
            Some(dir) if dir == "debug" => "dev".to_string(),
            Some(dir) => dir.to_string_lossy().into_owned(),
            None => "dev".to_string(),
        };
        let out = Command::new(env!("CARGO"))
            .args(["build", "--quiet", "-p", "talo-terminal", "--example", "standalone"])
            .args(["--profile", &profile, "--message-format=json"])
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .output()
            .unwrap();
        let stdout = String::from_utf8(out.stdout).unwrap();
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "building the standalone example failed:\n{stdout}\n{stderr}");
        // The compiler-artifact message of the example carries its path.
        let exe = stdout
            .lines()
            .filter(|l| l.contains("\"reason\":\"compiler-artifact\"") && l.contains("\"name\":\"standalone\""))
            .find_map(|l| l.split("\"executable\":\"").nth(1)?.split('"').next())
            .expect("cargo reports the standalone executable");
        PathBuf::from(exe)
    })
}

#[test]
fn s14_binary_print_config_prints_and_exits_without_a_window() {
    let home = Home::new();
    home.write(XDG, ISSUE_XDG).write(APP, &issue_app_support());
    let exe = standalone();
    let started = Instant::now();
    let out = Command::new(exe)
        .arg("--print-config")
        .env("HOME", &home.0)
        .env_remove("XDG_CONFIG_HOME")
        .output()
        .unwrap();
    assert!(started.elapsed() < Duration::from_secs(5), "it must exit, not open a window");
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(String::from_utf8(out.stderr).unwrap(), "");
    assert_eq!(String::from_utf8(out.stdout).unwrap(), home.load().print());
}

#[test]
fn s15_binary_warns_on_stderr_and_prints_the_default() {
    let home = Home::new();
    home.write(XDG, "\nfont-size = abc\n");
    let out = Command::new(standalone())
        .arg("--print-config")
        .env("HOME", &home.0)
        .env_remove("XDG_CONFIG_HOME")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        String::from_utf8(out.stderr).unwrap(),
        "Valor inválido en ~/.config/ghostty/config:2: font-size = abc\n"
    );
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(stdout.contains("font-size   = 13                          (default)\n"), "{stdout}");
}

#[test]
fn s15_font_size_points_become_the_nearest_physical_pixel_size() {
    // Ghostty: 13.5 pt at 2 px/pt = 27 px.
    let fonts = Fonts::new("Menlo", 13.5);
    assert_eq!(fonts.cell(2.0).height, (27.0f32 * 1.2).round());
    assert_eq!(fonts.cell(1.0).height, (14.0f32 * 1.2).round(), "13.5 px rounds to 14 px");
    assert_eq!(Fonts::new("Menlo", 16.0).cell(1.0).height, (16.0f32 * 1.2).round());
}

#[test]
fn s12_font_family_accepts_a_full_face_name() {
    // Ghostty accepts "Family Style" names such as "JetBrainsMono NFM Regular".
    assert_eq!(Fonts::new("Menlo Regular", 13.0).family(), "Menlo");
    assert_eq!(Fonts::new("Menlo", 13.0).family(), "Menlo");
}

#[test]
fn s15_a_font_family_that_is_not_installed_falls_back_to_the_default() {
    // Like Ghostty, which falls back to its default font.
    assert_eq!(Fonts::new("No Such Font Family 12345", 13.0).family(), config::DEFAULT_FONT_FAMILY);
}

const SH: &str = "/usr/bin/env";
const SH_ARGS: &[&str] = &["PS1=$ ", "BASH_SILENCE_DEPRECATION_WARNING=1", "/bin/sh"];

#[test]
fn s12_session_uses_the_config_colors() {
    let home = Home::new();
    home.write(
        XDG,
        "background = #090909\nforeground = #bdbdbd\ncursor-color = #9e9e9e\ncursor-text = #080808\npalette = 1=#ff5454\n",
    );
    let c = home.load();
    let (tx, rx) = mpsc::channel();
    let mut s = Session::start_with_config(SH, SH_ARGS, 80, 24, &c, move |e| {
        let _ = tx.send(e);
    });
    let end = Instant::now() + Duration::from_secs(5);
    let pump = |s: &mut Session, done: &dyn Fn(&Session) -> bool| {
        while !done(s) {
            match rx.recv_timeout(end.saturating_duration_since(Instant::now())) {
                Ok(PtyEvent::Output(bytes)) => s.on_output(&bytes),
                _ => break,
            }
        }
    };
    pump(&mut s, &|s| s.grid().row_text(0) == "$");
    s.input(b"printf '\\033[31mR\\033[0m\\n'\r");
    pump(&mut s, &|s| s.grid().row_text(1) == "R");
    let g = s.grid();
    assert_eq!(g.row_text(1), "R");
    assert_eq!(g.rows[1].cells[0].fg, [0xff, 0x54, 0x54], "palette 1 from the config");
    assert_eq!((g.fg, g.bg), ([0xbd; 3], [0x09; 3]));
    assert_eq!(g.cursor_color, Some([0x9e; 3]));
    assert_eq!(g.cursor_text, Some([0x08; 3]));
}
