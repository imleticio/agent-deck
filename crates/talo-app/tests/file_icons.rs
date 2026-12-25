//! The icons of the files by their kind (S16).

use std::collections::HashSet;

use resvg::{tiny_skia, usvg};
use talo_app::file_icons::{all, of};

#[test]
fn s16_each_kind_of_file_has_its_icon() {
    for (name, icon) in [
        ("main.rs", "pierre-lang-rust-color"),
        ("Shot.PNG", "pierre-image-duo"),
        ("README.md", "pierre-lang-markdown"),
        ("seed.sql", "pierre-server-duo"),
        ("Gemfile", "pierre-lang-ruby"),
        ("Main.java", "material-java"),
        ("a.hs", "material-haskell"),
        ("a.ex", "pierre-lang-elixir"),
        ("a.dart", "material-dart"),
        ("a.f90", "material-fortran"),
        ("Cargo.toml", "material-toml"),
        ("a.b.toml", "material-toml"),
    ] {
        let found = of(name, true);
        assert!(found.starts_with(icon), "{name}: {found}");
    }
    let other = of("", true);
    assert!(other.starts_with("pierre-file"), "{other}");
    assert_eq!([of("unknown.qqq", true), of("noend", true), of("a.", true)], [other; 3]);
    assert_ne!(of("main.rs", true), of("main.rs", false), "another on light");

    // Those of the languages that people write, none as any other file.
    let ends = "ada asm awk bash bat c cc clj cljs cob cpp cr cs css cxx d dart elm erl ex exs f90 fish \
        fs go gradle graphql groovy h hcl hpp hs html hx ini ipynb java jl js json jsx kt kts less lisp \
        lua m md mjs ml mli mm nim nix pas php pl prisma proto ps1 py r rb rkt rs sass scala scss sh \
        sol sql svelte swift tex tf toml ts tsx v vb vim vue wasm xml yaml yml zig zsh";
    let without: Vec<_> =
        ends.split_whitespace().filter(|end| of(&format!("a.{end}"), true) == other).collect();
    assert!(without.is_empty(), "{without:?}");
}

/// iced draws them with this same resvg, in the thread of the window.
#[test]
fn s16_every_icon_is_drawn() {
    let icons: HashSet<_> = all().map(|(name, _)| name).collect();
    assert!(icons.len() > 700);
    for (name, source) in all() {
        let tree = usvg::Tree::from_str(source, &usvg::Options::default());
        let tree = tree.unwrap_or_else(|error| panic!("{name}: {error}"));
        let mut picture = tiny_skia::Pixmap::new(32, 32).unwrap();
        let size = tree.size();
        let fits = tiny_skia::Transform::from_scale(32.0 / size.width(), 32.0 / size.height());
        resvg::render(&tree, fits, &mut picture.as_mut());
        let inked = picture.pixels().iter().filter(|it| it.alpha() > 0).count();
        assert!(inked > 20, "{name}: {inked}");
    }
}
