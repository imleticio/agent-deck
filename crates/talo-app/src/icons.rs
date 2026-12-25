//! The app's icons (HU #15 CA5): the same ones Talo draws, as SVGs embedded in the binary with
//! `include_bytes!` (no downloads at run time) and drawn with iced's `svg` widget, tinted with
//! the color of their context.
//!
//! Lucide's come from `lucide-static` 1.48.0 (Talo's `lucide-react` version), ISC license in
//! `assets/icons/LICENSE`. The branch is Talo's own `BranchIcon` and the OpenCode mark is
//! Talo's `OpenCodeMark`; Claude's is from Simple Icons (see `assets/icons/README.md`).

use std::sync::LazyLock;

use iced::widget::svg;
use iced::{Color, Element};

/// One icon of the app, named after what it shows (Talo's lucide-react name in each comment).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    /// `PanelLeftClose`: hides the sidebar.
    PanelClose,
    /// `PanelLeftOpen`: shows it.
    PanelOpen,
    /// `MessageSquare`: `New thread` and a chat without an agent.
    Chat,
    /// `FolderClosed`: a project row.
    Folder,
    /// Talo's `BranchIcon`.
    Branch,
    /// `Settings2`.
    Settings,
    /// `ArrowUp`: send.
    ArrowUp,
    /// `Square`, filled: stop.
    Stop,
    /// Talo's `OpenCodeMark`: a chat linked to an OpenCode session.
    OpenCode,
    /// `Copy`: copies a message or a code block.
    Copy,
    /// `Check`: it was copied.
    Check,
    /// `ArrowDown`: to the end of the messages.
    ArrowDown,
    /// `CircleAlert`: a thread that waits for an approval.
    Approval,
    /// `CircleQuestionMark`: a thread that waits for an answer.
    Question,
    /// `CircleX`: a result not seen that failed.
    Failed,
    /// `LoaderCircle`: a thread that replies.
    Working,
    /// `CircleCheck`: a result not seen.
    Done,
    /// `ChevronDown`: a section or row that is open.
    ChevronDown,
    /// `ChevronRight`: a folded one.
    ChevronRight,
    /// `Terminal`: the agent runs a command.
    Command,
    /// `FileText`: it reads a file.
    Read,
    /// `Pencil`: it changes one.
    Change,
    /// `Wrench`: it uses another tool.
    Tool,
    /// `Bot`: a subagent.
    Subagent,
    /// `ListChecks`: its tasks.
    Tasks,
    /// Claude's mark, from Simple Icons: its models.
    Claude,
    /// `Pin`: a pinned thread, by project.
    Pin,
    /// `Plus`: a new thread in a project.
    Plus,
    /// `Image`: attach images.
    Image,
}

impl Icon {
    /// Every icon, in declaration order (`Icon::ALL[icon as usize] == icon`).
    pub const ALL: [Icon; 29] = [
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
        Icon::Pin,
        Icon::Plus,
        Icon::Image,
    ];
}

/// How Talo draws a Lucide icon: its `strokeWidth`, or filled (`fill-current`).
enum Look {
    /// Drawn as the file is.
    AsIs,
    /// Lucide's `stroke-width="2"` replaced by Talo's.
    Stroke(&'static str),
    /// `fill="none"` replaced by `currentColor`.
    Filled,
}

fn file(icon: Icon) -> (&'static [u8], Look) {
    macro_rules! asset {
        ($name:literal) => {
            include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/icons/", $name))
        };
    }
    // Talo's sidebar draws Lucide at `strokeWidth={1.8}`; the send arrow keeps Lucide's 2.
    let sidebar = Look::Stroke("1.8");
    match icon {
        Icon::PanelClose => (asset!("panel-left-close.svg"), sidebar),
        Icon::PanelOpen => (asset!("panel-left-open.svg"), sidebar),
        Icon::Chat => (asset!("message-square.svg"), sidebar),
        Icon::Folder => (asset!("folder-closed.svg"), sidebar),
        Icon::Branch => (asset!("branch.svg"), Look::AsIs),
        Icon::Settings => (asset!("settings-2.svg"), sidebar),
        Icon::ArrowUp => (asset!("arrow-up.svg"), Look::AsIs),
        Icon::Stop => (asset!("square.svg"), Look::Filled),
        Icon::OpenCode => (asset!("opencode-mark.svg"), Look::AsIs),
        Icon::Copy => (asset!("copy.svg"), Look::AsIs),
        Icon::Check => (asset!("check.svg"), Look::AsIs),
        Icon::ArrowDown => (asset!("arrow-down.svg"), Look::AsIs),
        Icon::Approval => (asset!("circle-alert.svg"), Look::AsIs),
        Icon::Question => (asset!("circle-question-mark.svg"), Look::AsIs),
        Icon::Failed => (asset!("circle-x.svg"), Look::AsIs),
        Icon::Working => (asset!("loader-circle.svg"), Look::AsIs),
        Icon::Done => (asset!("circle-check.svg"), Look::AsIs),
        Icon::ChevronDown => (asset!("chevron-down.svg"), Look::AsIs),
        Icon::ChevronRight => (asset!("chevron-right.svg"), Look::AsIs),
        Icon::Command => (asset!("terminal.svg"), Look::AsIs),
        Icon::Read => (asset!("file-text.svg"), Look::AsIs),
        Icon::Change => (asset!("pencil.svg"), Look::AsIs),
        Icon::Tool => (asset!("wrench.svg"), Look::AsIs),
        Icon::Subagent => (asset!("bot.svg"), Look::AsIs),
        Icon::Tasks => (asset!("list-checks.svg"), Look::AsIs),
        Icon::Claude => (asset!("claude-mark.svg"), Look::AsIs),
        Icon::Pin => (asset!("pin.svg"), Look::AsIs),
        Icon::Plus => (asset!("plus.svg"), Look::AsIs),
        Icon::Image => (asset!("image.svg"), Look::AsIs),
    }
}

/// The SVG drawn for `icon`: its embedded file with Talo's stroke or fill applied.
pub fn svg_source(icon: Icon) -> Vec<u8> {
    let (bytes, look) = file(icon);
    let source = String::from_utf8_lossy(bytes);
    match look {
        Look::AsIs => source.into_owned(),
        Look::Stroke(width) => {
            source.replace(r#"stroke-width="2""#, &format!(r#"stroke-width="{width}""#))
        }
        Look::Filled => source.replace(r#"fill="none""#, r#"fill="currentColor""#),
    }
    .into_bytes()
}

/// One handle per icon, built once: a handle hashes its bytes, so it is not rebuilt per frame.
static HANDLES: LazyLock<Vec<svg::Handle>> = LazyLock::new(|| {
    Icon::ALL
        .into_iter()
        .map(|icon| svg::Handle::from_memory(svg_source(icon)))
        .collect()
});

/// The drawing of `kind`.
pub(crate) fn handle(kind: Icon) -> svg::Handle {
    HANDLES[kind as usize].clone()
}

/// `kind`, `size` points square, in `color` (iced tints the whole drawing, as `currentColor`).
pub(crate) fn icon<'a, Message: 'a>(kind: Icon, size: f32, color: Color) -> Element<'a, Message> {
    svg(handle(kind))
        .width(size)
        .height(size)
        .style(move |_, _| svg::Style { color: Some(color) })
        .into()
}
