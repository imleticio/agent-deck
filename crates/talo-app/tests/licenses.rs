//! HU #26 CA8: the repository's license and the notices of what it reuses.

use std::fs;
use std::path::Path;

fn root(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(name);
    fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

#[test]
fn ca8_the_repository_is_mit() {
    let license = root("LICENSE");
    assert!(license.starts_with("MIT License"));
    assert!(license.contains("agent-deck contributors"));
    assert!(license.contains("THE SOFTWARE IS PROVIDED \"AS IS\""));
}

#[test]
fn ca8_third_party_notices_has_t3_code_lucide_and_the_disclaimer() {
    let notices = root("THIRD_PARTY_NOTICES");
    assert!(notices.contains("agent-deck is not affiliated with T3 Code."));
    // T3 Code's whole MIT notice: ours, with its own copyright line.
    let mit = root("LICENSE");
    let terms = &mit[mit.find("Permission is hereby granted").unwrap()..];
    assert!(notices.contains(&format!("Copyright (c) 2026 T3 Tools Inc.\n\n{terms}")));
    // Lucide's, as shipped with the icons.
    let lucide =
        fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/icons/LICENSE"))
            .unwrap();
    assert!(notices.contains(lucide.trim()));
    // Those of the icons of the files.
    for theme in ["pierre", "material"] {
        let path = format!("assets/file-icons/LICENSE-{theme}");
        let license = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(path)).unwrap();
        assert!(notices.contains(license.trim()), "{theme}");
    }
}
