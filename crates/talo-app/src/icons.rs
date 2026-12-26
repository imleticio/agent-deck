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
    /// GitHub's mark, from Simple Icons: a repository that is there.
    GitHub,
    /// `Pin`: a pinned thread, by project.
    Pin,
    /// `Plus`: a new thread in a project.
    Plus,
    /// `Image`: attach images.
    Image,
    /// `SquareMenu`: the card with the details of a thread.
    Details,
    /// `PanelBottom`: the terminal under the chat.
    PanelBottom,
    /// `PanelRight`: the side panel.
    PanelRight,
    /// `Maximize2`: the side panel over the chat.
    Maximize,
    /// `Minimize2`: and back.
    Minimize,
    /// `Globe`: a browser.
    Globe,
    /// `SquareTerminal`: a terminal of the side panel.
    Shell,
    /// `Files`: the files of the folder.
    Files,
    /// `FileDiff`: what changed in it.
    Diff,
    /// `GitPullRequestArrow`: a pull request.
    PullRequest,
    /// `GitMerge`: a merged one.
    Merged,
    /// `CircleDot`: an issue.
    Issue,
    /// `Link`: the linked items.
    Link,
    /// `MessagesSquare`: the side chat.
    SideChat,
    /// `Laptop`: this computer.
    Laptop,
    /// `X`: closes a tab.
    Close,
    /// `RefreshCw`: reads or loads again.
    Reload,
    /// `ArrowLeft`: back.
    ArrowLeft,
    /// `ArrowRight`: forward.
    ArrowRight,
    /// `ExternalLink`: opens it out of the app.
    External,
    /// `FolderOpen`: an open folder.
    FolderOpen,
    /// `File`: a file.
    File,
    /// `Play`: runs a script.
    Play,
    /// `Search`: a search field.
    Search,
    /// `Minus`: zooms out, or nothing in it.
    Minus,
    /// `Trash2`: deletes something small.
    Trash,
    /// `SquarePen`: edits something small.
    Edit,
    /// `Ellipsis`: what else can be done.
    More,
    /// `Columns2`: a terminal at the right of another.
    SplitRight,
}

impl Icon {
    /// Every icon, in declaration order (`Icon::ALL[icon as usize] == icon`).
    pub const ALL: [Icon; 59] = [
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
        Icon::GitHub => (asset!("github-mark.svg"), Look::AsIs),
        Icon::Pin => (asset!("pin.svg"), Look::AsIs),
        Icon::Plus => (asset!("plus.svg"), Look::AsIs),
        Icon::Image => (asset!("image.svg"), Look::AsIs),
        Icon::Details => (asset!("square-menu.svg"), sidebar),
        Icon::PanelBottom => (asset!("panel-bottom.svg"), sidebar),
        Icon::PanelRight => (asset!("panel-right.svg"), sidebar),
        Icon::Maximize => (asset!("maximize-2.svg"), sidebar),
        Icon::Minimize => (asset!("minimize-2.svg"), sidebar),
        Icon::Globe => (asset!("globe.svg"), sidebar),
        Icon::Shell => (asset!("square-terminal.svg"), sidebar),
        Icon::Files => (asset!("files.svg"), sidebar),
        Icon::Diff => (asset!("file-diff.svg"), sidebar),
        Icon::PullRequest => (asset!("git-pull-request-arrow.svg"), sidebar),
        Icon::Merged => (asset!("git-merge.svg"), sidebar),
        Icon::Issue => (asset!("circle-dot.svg"), sidebar),
        Icon::Link => (asset!("link.svg"), sidebar),
        Icon::SideChat => (asset!("messages-square.svg"), sidebar),
        Icon::Laptop => (asset!("laptop.svg"), sidebar),
        Icon::Close => (asset!("x.svg"), sidebar),
        Icon::Reload => (asset!("refresh-cw.svg"), sidebar),
        Icon::ArrowLeft => (asset!("arrow-left.svg"), sidebar),
        Icon::ArrowRight => (asset!("arrow-right.svg"), sidebar),
        Icon::External => (asset!("external-link.svg"), sidebar),
        Icon::FolderOpen => (asset!("folder-open.svg"), sidebar),
        Icon::File => (asset!("file.svg"), sidebar),
        Icon::Play => (asset!("play.svg"), sidebar),
        Icon::Search => (asset!("search.svg"), sidebar),
        Icon::Minus => (asset!("minus.svg"), sidebar),
        Icon::Trash => (asset!("trash-2.svg"), sidebar),
        Icon::Edit => (asset!("square-pen.svg"), sidebar),
        Icon::More => (asset!("ellipsis.svg"), Look::AsIs),
        Icon::SplitRight => (asset!("columns-2.svg"), sidebar),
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
