//! HU #15 S5 (CA5): the icons are SVGs embedded in the binary, one per icon of the app.

use talo_app::icons::{self, Icon};

/// Every variant, by an exhaustive match: adding a variant breaks this until it is listed here,
/// and the test below checks that `Icon::ALL` lists the same ones, in order.
fn every_variant() -> Vec<Icon> {
    let listed = [
        Icon::PanelClose,
        Icon::PanelOpen,
        Icon::Chat,
        Icon::Folder,
        Icon::Branch,
        Icon::Settings,
        Icon::ArrowUp,
        Icon::Stop,
        Icon::OpenCode,
        Icon::Copy,
        Icon::Check,
        Icon::ArrowDown,
        Icon::Approval,
        Icon::Question,
        Icon::Failed,
        Icon::Working,
        Icon::Done,
        Icon::ChevronDown,
        Icon::ChevronRight,
        Icon::Command,
        Icon::Read,
        Icon::Change,
        Icon::Tool,
        Icon::Subagent,
        Icon::Tasks,
        Icon::Claude,
        Icon::GitHub,
        Icon::Pin,
        Icon::Plus,
        Icon::Image,
        Icon::Details,
        Icon::PanelBottom,
        Icon::PanelRight,
        Icon::Maximize,
        Icon::Minimize,
        Icon::Globe,
        Icon::Shell,
        Icon::Files,
        Icon::Diff,
        Icon::PullRequest,
        Icon::Merged,
        Icon::Issue,
        Icon::Link,
        Icon::SideChat,
        Icon::Laptop,
        Icon::Close,
        Icon::Reload,
        Icon::ArrowLeft,
        Icon::ArrowRight,
        Icon::External,
        Icon::FolderOpen,
        Icon::File,
        Icon::Play,
        Icon::Search,
        Icon::Minus,
        Icon::Trash,
        Icon::Edit,
        Icon::More,
        Icon::SplitRight,
    ];
    for icon in listed {
        match icon {
            Icon::PanelClose
            | Icon::PanelOpen
            | Icon::Chat
            | Icon::Folder
            | Icon::Branch
            | Icon::Settings
            | Icon::ArrowUp
            | Icon::Stop
            | Icon::OpenCode
            | Icon::Copy
            | Icon::Check
            | Icon::ArrowDown
            | Icon::Approval
            | Icon::Question
            | Icon::Failed
            | Icon::Working
            | Icon::Done
            | Icon::ChevronDown
            | Icon::ChevronRight
            | Icon::Command
            | Icon::Read
            | Icon::Change
            | Icon::Tool
            | Icon::Subagent
            | Icon::Tasks
            | Icon::Claude
            | Icon::GitHub
            | Icon::Pin
            | Icon::Plus
            | Icon::Image
            | Icon::Details
            | Icon::PanelBottom
            | Icon::PanelRight
            | Icon::Maximize
            | Icon::Minimize
            | Icon::Globe
            | Icon::Shell
            | Icon::Files
            | Icon::Diff
            | Icon::PullRequest
            | Icon::Merged
            | Icon::Issue
            | Icon::Link
            | Icon::SideChat
            | Icon::Laptop
            | Icon::Close
            | Icon::Reload
            | Icon::ArrowLeft
            | Icon::ArrowRight
            | Icon::External
            | Icon::FolderOpen
            | Icon::File
            | Icon::Play
            | Icon::Search
            | Icon::Minus
            | Icon::Trash
            | Icon::Edit
            | Icon::More
            | Icon::SplitRight => {}
        }
    }
    listed.to_vec()
}

#[test]
fn s5_the_icon_list_covers_every_variant_in_order() {
    assert_eq!(Icon::ALL.to_vec(), every_variant());
    for (index, icon) in Icon::ALL.into_iter().enumerate() {
        assert_eq!(icon as usize, index);
    }
}

#[test]
fn s5_every_icon_is_an_embedded_svg_that_decodes() {
    for icon in Icon::ALL {
        let bytes = icons::svg_source(icon);
        assert!(!bytes.is_empty(), "{icon:?}");
        let tree = resvg::usvg::Tree::from_data(&bytes, &resvg::usvg::Options::default())
            .unwrap_or_else(|error| panic!("{icon:?} is not a valid SVG: {error}"));
        assert!(
            tree.size().width() > 0.0 && tree.root().has_children(),
            "{icon:?}"
        );
    }
}

#[test]
fn s5_icons_are_drawn_as_talo_does() {
    let source = |icon| String::from_utf8(icons::svg_source(icon)).unwrap();
    // Lucide at Talo's `strokeWidth={1.8}` in the sidebar, the default 2 for the send arrow.
    assert!(source(Icon::Chat).contains("lucide-message-square"));
    assert!(source(Icon::Chat).contains(r#"stroke-width="1.8""#));
    assert!(source(Icon::ArrowUp).contains(r#"stroke-width="2""#));
    // The stop square is filled (`fill-current`).
    assert!(source(Icon::Stop).contains("lucide-square"));
    assert!(source(Icon::Stop).contains(r#"fill="currentColor""#));
    // Talo's own branch icon, not Lucide's.
    assert!(source(Icon::Branch).contains("M6 8v9m0-3c0-4 12-2 12-6"));
}
