//! HU #37 CA1 and CA2: `scripts/bundle-macos.sh`, on a copy of what it reads and with a `cargo` that
//! does not build: it gives this debug binary, or fails.
#![cfg(target_os = "macos")]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use tempfile::{TempDir, tempdir};

const APP: &str = "target/release/agent-deck.app";

/// What `cargo build` does: it says where the program is, among other things, and that is another
/// folder if a target is chosen, by this variable or by the user's configuration.
const BUILDS: &str = r#"
    to="$PWD/target/${CARGO_BUILD_TARGET:+$CARGO_BUILD_TARGET/}release"
    mkdir -p "$to" && cp "$BUILT" "$to/agent-deck" || exit 1
    echo '{"reason":"compiler-artifact","target":{"name":"talo_app"},"executable":null}'
    echo '{"reason":"compiler-artifact","target":{"name":"agent-deck"},"executable":"'"$to"'/agent-deck","fresh":false}'
    echo '{"reason":"build-finished","success":true}'
"#;

struct Repository {
    folder: TempDir,
    bin: TempDir,
}

fn program(path: &Path, script: &str) {
    fs::write(path, format!("#!/bin/sh\n{script}\n")).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

impl Repository {
    fn new(build: &str) -> Self {
        let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        // A space, as a folder of the user may have.
        let folder = tempfile::Builder::new()
            .prefix("my repo")
            .tempdir()
            .unwrap();
        for file in [
            "scripts/bundle-macos.sh",
            "crates/talo-app/macos/Info.plist",
            "crates/talo-app/macos/icon.icns",
            "LICENSE",
            "THIRD_PARTY_NOTICES",
        ] {
            let to = folder.path().join(file);
            fs::create_dir_all(to.parent().unwrap()).unwrap();
            fs::copy(from.join(file), to).unwrap();
        }
        let repository = Self {
            folder,
            bin: tempdir().unwrap(),
        };
        repository.cargo(build);
        repository
    }

    fn cargo(&self, build: &str) {
        let id = "echo 'path+file:///my repo/crates/talo-app#7.8.9'";
        program(
            &self.bin.path().join("cargo"),
            &format!("case \"$1\" in build) {build};; pkgid) {id};; *) exit 9;; esac"),
        );
    }

    /// Runs it from another folder.
    fn bundle(&self) -> Output {
        self.script().output().unwrap()
    }

    fn script(&self) -> Command {
        let path = format!("{}:/usr/bin:/bin", self.bin.path().display());
        let mut script = Command::new(self.folder.path().join("scripts/bundle-macos.sh"));
        script
            .current_dir("/")
            .env("PATH", path)
            .env("BUILT", env!("CARGO_BIN_EXE_agent-deck"))
            .env_remove("CARGO_BUILD_TARGET");
        script
    }

    fn app(&self) -> PathBuf {
        self.folder.path().join(APP)
    }

    /// What is in `target/release`, hidden or not.
    fn release(&self) -> Vec<String> {
        let Ok(files) = fs::read_dir(self.folder.path().join("target/release")) else {
            return Vec::new();
        };
        let mut names: Vec<String> = files
            .map(|file| file.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }
}

fn plist(app: &Path, key: &str) -> String {
    let output = Command::new("/usr/bin/plutil")
        .args(["-extract", key, "raw"])
        .arg(app.join("Contents/Info.plist"))
        .output()
        .unwrap();
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

fn signed(app: &Path) -> bool {
    let verify = Command::new("/usr/bin/codesign")
        .args(["--verify", "--strict", "--deep"])
        .arg(app)
        .status();
    verify.unwrap().success()
}

#[test]
fn ca1_ca2_the_bundle_is_whole_signed_and_named() {
    let repository = Repository::new(BUILDS);
    let output = repository.bundle();
    assert!(output.status.success(), "{output:?}");
    let printed = String::from_utf8(output.stdout).unwrap();
    assert_eq!(printed.lines().last(), Some(APP));
    assert_eq!(repository.release(), ["agent-deck", "agent-deck.app"]);

    // As `cp -R` to /Applications, without the repository.
    let applications = tempdir().unwrap();
    let app = applications.path().join("agent-deck.app");
    let copied = Command::new("/bin/cp")
        .arg("-R")
        .args([&repository.app(), &app])
        .status();
    assert!(copied.unwrap().success());
    drop(repository);

    for (key, value) in [
        ("CFBundleIdentifier", "app.agent-deck.desktop"),
        ("CFBundleName", "agent-deck"),
        ("CFBundleDisplayName", "agent-deck"),
        ("CFBundleExecutable", "agent-deck"),
        ("CFBundleIconFile", "icon"),
        ("CFBundlePackageType", "APPL"),
        ("CFBundleShortVersionString", "7.8.9"),
        ("CFBundleVersion", "7.8.9"),
    ] {
        assert_eq!(plist(&app, key), value, "{key}");
    }
    assert!(!plist(&app, "LSMinimumSystemVersion").is_empty());
    let icon = fs::read(app.join("Contents/Resources/icon.icns")).unwrap();
    assert!(icon.starts_with(b"icns"));
    assert!(app.join("Contents/Resources/LICENSE").exists());
    assert!(app.join("Contents/Resources/THIRD_PARTY_NOTICES").exists());
    assert!(signed(&app));

    // It runs from there: with this variable it says why it does not open, and touches nothing.
    let home = tempdir().unwrap();
    let run = Command::new(app.join("Contents/MacOS/agent-deck"))
        .env_clear()
        .env("HOME", home.path())
        .env("TALO_DATA_DIR", home.path().join("old"))
        .output()
        .unwrap();
    assert_eq!(run.status.code(), Some(2));
    assert_eq!(fs::read_dir(home.path()).unwrap().count(), 0);
}

#[test]
fn ca1_a_failed_build_leaves_no_bundle() {
    let repository = Repository::new("echo 'error: it does not compile' >&2; exit 101");
    let output = repository.bundle();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("it does not compile"));
    assert!(!String::from_utf8_lossy(&output.stdout).contains(APP));
    assert_eq!(repository.release(), [""; 0]);
}

/// After the build too: without its icon the bundle is not whole.
#[test]
fn ca1_a_failure_while_it_is_put_together_leaves_no_bundle() {
    let repository = Repository::new(BUILDS);
    fs::remove_file(
        repository
            .folder
            .path()
            .join("crates/talo-app/macos/icon.icns"),
    )
    .unwrap();
    assert!(!repository.bundle().status.success());
    assert_eq!(repository.release(), ["agent-deck"]);
    // Nor a program that is not one.
    let repository = Repository::new(&format!("{BUILDS} echo no > target/release/agent-deck"));
    assert!(!repository.bundle().status.success());
    assert_eq!(repository.release(), ["agent-deck"]);
}

/// With a target chosen, `target/release` has the program of another day, if any.
#[test]
fn ca1_the_program_is_the_one_just_built() {
    let repository = Repository::new(BUILDS);
    let bundle = || {
        let mut script = repository.script();
        script.env("CARGO_BUILD_TARGET", "some-mac");
        let output = script.output().unwrap();
        assert!(output.status.success(), "{output:?}");
        // With a data folder in the environment it would open.
        let home = tempdir().unwrap();
        let run = Command::new(repository.app().join("Contents/MacOS/agent-deck"))
            .env_clear()
            .env("HOME", home.path())
            .env("TALO_DATA_DIR", "/no/such/folder")
            .output();
        assert_eq!(run.unwrap().status.code(), Some(2), "it is another one");
    };
    // A Mac program too: nothing else would tell it is not the one.
    let old = repository.folder.path().join("target/release/agent-deck");
    fs::create_dir_all(old.parent().unwrap()).unwrap();
    fs::copy("/usr/bin/true", &old).unwrap();
    bundle();
    fs::remove_file(old).unwrap();
    bundle();
    assert_eq!(repository.release(), ["agent-deck.app"]);
}

/// Neither one nor several are guessed.
#[test]
fn ca1_without_one_program_built_there_is_no_bundle() {
    for build in [
        "true",
        &format!("{BUILDS} CARGO_BUILD_TARGET=other; {BUILDS}"),
    ] {
        let repository = Repository::new(build);
        let output = repository.bundle();
        assert!(!output.status.success());
        assert!(!repository.app().exists());
        let error = String::from_utf8(output.stderr).unwrap();
        assert!(error.contains("bundle-macos.sh: "), "{error}");
    }
}

#[test]
fn ca1_a_new_bundle_replaces_the_previous_one_only_when_it_is_whole() {
    let repository = Repository::new(BUILDS);
    assert!(repository.bundle().status.success());
    let mark = repository.app().join("previous");
    fs::write(&mark, "").unwrap();

    repository.cargo("exit 101");
    assert!(!repository.bundle().status.success());
    assert!(mark.exists(), "the previous one is still there");

    repository.cargo(BUILDS);
    assert!(repository.bundle().status.success());
    assert!(!mark.exists(), "it is not mixed with the new one");
    assert!(signed(&repository.app()));
    assert_eq!(repository.release(), ["agent-deck", "agent-deck.app"]);
}
