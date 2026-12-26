//! The pull request of the thread's branch: its state, checks, reviews, description and comments; without
//! one, a form that opens it, which asks before anything is published. Its texts are somebody else's:
//! they load nothing, and their links open in the browser.

use std::cell::Cell;
use std::collections::HashMap;
use std::time::{Duration, Instant, SystemTime};

use iced::widget::text_editor::{self, Content};
use iced::widget::{
    Column, button, column, container, markdown, operation, pick_list, row, scrollable, space, stack,
    text, text_input,
};
use iced::{Center, Color, Element, Fill, Padding, Pixels, Task};
use talo_core::errors::AppError;
use talo_core::github::{
    self, BranchPullRequest, Check, CheckState, Decision, ItemState, NewPullRequest, Proposal,
    PullRequestDetails, ReviewState,
};
use talo_core::worktrees::pause;

use super::{At, Kind, TabId};
use crate::field_keys::field_keys;
use crate::icons::{Icon, icon};
use crate::theme::Palette;
use crate::{App, Message, medium, motion, off_thread, paste_dialog, ring, semibold, styles};

pub const NO_REPOSITORY: &str = "This thread has no repository";
/// Opens the form's pull request, once it is confirmed.
pub const CREATE: &str = "Create pull request";
pub const CREATING: &str = "Creating…";
/// Answers the question before publishing.
pub const CONFIRM: &str = "Create";
pub const CANCEL: &str = "Cancel";
pub const RETRY: &str = "Retry";
pub const OPEN_ON_GITHUB: &str = "Open on GitHub";
/// In the place of a text that would take too much to draw.
pub const NOT_SHOWN: &str = "Too complex to show here";

/// The scroll of the view.
const PAGE: &str = "pull-request";

/// How far a row goes over the margin of the text.
const INSET: u16 = 8;

/// It is read again, without being asked to, this long after the last time.
pub(super) const FEW: Duration = Duration::from_secs(3);
/// A wait shorter than this is not seen.
pub(super) const MOMENT: Duration = Duration::from_millis(400);
/// How often it is read while its checks run.
const WATCH: Duration = Duration::from_secs(20);

/// The comments that are shown, the last ones; the rest are on GitHub.
const COMMENTS: usize = 30;
/// Each one inside another is drawn by a call inside another: without an end, that ends the app.
const DEEPEST: usize = 50;
/// How many parts of the texts of a page are drawn, and how many cells of the tables of one text.
const MAX_PARTS: usize = 5_000;
const MAX_CELLS: usize = 2_000;

#[derive(Debug, Clone)]
pub enum Event {
    /// What the `request`th read of a tab found.
    Read {
        tab: TabId,
        request: u64,
        result: Result<Page, AppError>,
    },
    /// That read takes more than a moment.
    Slow { tab: TabId, request: u64 },
    /// It was too soon to read it when it was asked for.
    Again(TabId),
    /// `Refresh` or `Retry`.
    Refresh(TabId),
    /// Its checks run: it is time to look at them.
    Watch,
    /// Unfolds the checks that passed, or folds them.
    Passed(TabId),
    Scrolled(TabId, f32),
    /// It is scrolled where it was.
    Placed(TabId),
    Title(TabId, String),
    Body(TabId, text_editor::Action),
    Base(TabId, String),
    Draft(TabId),
    /// `Create pull request`: asks.
    Ask(TabId),
    Cancel(TabId),
    /// The answer: it is published.
    Create(TabId),
    Created {
        tab: TabId,
        request: u64,
        result: Result<u64, AppError>,
    },
}

/// What a read found, ready to be drawn.
#[derive(Debug, Clone)]
pub enum Page {
    Found(Box<Pull>),
    Missing(Proposal),
    DefaultBranch(String),
}

/// A text of somebody else; `None`: it would take too much to draw.
type Foreign = Option<Vec<markdown::Item>>;

#[derive(Debug, Clone)]
pub struct Pull {
    details: PullRequestDetails,
    body: Foreign,
    /// Of the last [`COMMENTS`], as those of `comments`.
    reviews: Vec<Foreign>,
    comments: Vec<Foreign>,
}

/// Words that unfold under something, and stay in it while they fold.
#[derive(Debug, Default)]
pub(super) struct Said {
    pub(super) text: String,
    pub(super) shown: bool,
}

impl Said {
    pub(super) fn say(&mut self, text: String) {
        *self = Self { text, shown: true };
    }

    pub(super) fn hush(&mut self) {
        self.shown = false;
    }
}

/// A pull request being written, for one branch.
struct Form {
    title: String,
    body: Content,
    base: String,
    draft: bool,
    /// Something was written: what is read again does not change it.
    touched: bool,
    /// Origin turned out to lack commits that this folder believed there.
    push: bool,
    error: Said,
}

impl Form {
    fn new(proposal: &Proposal) -> Self {
        Self {
            title: proposal.title.clone(),
            body: Content::with_text(&proposal.body),
            base: proposal.base.clone(),
            draft: false,
            touched: false,
            push: false,
            error: Said::default(),
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Showing {
    /// Not read yet, or there cannot be one.
    #[default]
    Nothing,
    Pull,
    Form,
    DefaultBranch,
}

#[derive(Default)]
struct Tab {
    folder: String,
    /// The number of the last read or creation: what answers another one is late.
    request: u64,
    reading: bool,
    slow: bool,
    /// When the last read ended.
    last: Option<Instant>,
    /// It will be read again in a while.
    again: bool,
    showing: Showing,
    pull: Option<Box<Pull>>,
    proposal: Option<Proposal>,
    default_branch: String,
    /// Why the last read failed.
    error: Option<AppError>,
    /// The same, over what is still shown.
    stale: Said,
    passed_open: bool,
    /// How far it is scrolled, and whether it is on its way there.
    place: f32,
    placing: bool,
    /// By branch.
    forms: HashMap<String, Form>,
    asking: bool,
    creating: bool,
}

impl Tab {
    fn form(&mut self) -> Option<&mut Form> {
        let branch = &self.proposal.as_ref()?.branch;
        self.forms.get_mut(branch)
    }

    /// `form` was changed by hand.
    fn write(&mut self, change: impl FnOnce(&mut Form)) {
        if self.creating {
            return;
        }
        if let Some(form) = self.form() {
            change(form);
            form.touched = true;
            form.error.hush();
        }
    }

    /// What the question to publish is about.
    fn agreed(&self) -> Option<(String, String, bool, String, String, String)> {
        let proposal = self.proposal.as_ref()?;
        let form = self.forms.get(&proposal.branch)?;
        let place = (proposal.repository.clone(), proposal.branch.clone(), proposal.pushed);
        Some((place.0, place.1, place.2, form.base.clone(), form.title.clone(), form.body.text()))
    }

    fn found(&mut self, page: Page) {
        let agreed = self.agreed();
        self.error = None;
        self.stale.hush();
        match page {
            Page::Found(pull) => {
                self.pull = Some(pull);
                self.showing = Showing::Pull;
            }
            Page::Missing(proposal) => {
                let form = self.forms.get_mut(&proposal.branch);
                match form {
                    Some(form) if form.touched => {
                        if !proposal.bases.contains(&form.base) {
                            form.base.clone_from(&proposal.base);
                        }
                    }
                    _ => {
                        self.forms.insert(proposal.branch.clone(), Form::new(&proposal));
                    }
                }
                self.proposal = Some(proposal);
                self.showing = Showing::Form;
            }
            Page::DefaultBranch(branch) => {
                self.default_branch = branch;
                self.showing = Showing::DefaultBranch;
            }
        }
        // Another one was not agreed to.
        if self.showing != Showing::Form || self.agreed() != agreed {
            self.asking = false;
        }
    }

    fn failed(&mut self, error: AppError) {
        // What there was is of a branch or a repository that is not there any more.
        let gone = [
            github::NO_FOLDER, github::NO_REPOSITORY, github::NO_ORIGIN, github::NOT_GITHUB, github::DETACHED,
        ];
        if gone.contains(&error.kind) {
            self.showing = Showing::Nothing;
            self.asking = false;
        }
        if self.showing != Showing::Nothing {
            let (title, reason) = problem(&error);
            self.stale.say(format!("{title}. {reason}"));
        }
        self.error = Some(error);
    }
}

#[derive(Default)]
pub(crate) struct PullRequests(HashMap<TabId, Tab>);

impl App {
    pub(crate) fn pull_request_event(&mut self, event: Event) -> Task<Message> {
        let shown = self.side_tab().filter(|(_, kind)| *kind == Kind::PullRequest).map(|(tab, _)| tab);
        let watched = self.watches_checks();
        let tabs = &mut self.side.pull_request.0;
        match event {
            Event::Read { tab, request, result } => {
                let Some(state) = tabs.get_mut(&tab).filter(|state| state.request == request) else {
                    return Task::none();
                };
                state.reading = false;
                state.creating = false;
                state.slow = false;
                state.last = Some(Instant::now());
                match result {
                    Ok(page) => state.found(page),
                    Err(error) => state.failed(error),
                }
            }
            Event::Slow { tab, request } => {
                if let Some(state) = tabs.get_mut(&tab).filter(|state| state.request == request) {
                    state.slow = state.reading;
                }
            }
            Event::Again(tab) => {
                if let Some(state) = tabs.get_mut(&tab) {
                    state.again = false;
                    if shown == Some(tab) {
                        return self.read_pull_request_soon(tab);
                    }
                }
            }
            Event::Refresh(tab) => {
                let free = |state: &Tab| !state.reading && !state.creating;
                if tabs.get(&tab).is_some_and(free) {
                    return self.read_pull_request(tab, None);
                }
            }
            Event::Watch => {
                if let Some(tab) = shown.filter(|_| watched) {
                    return self.pull_request_event(Event::Refresh(tab));
                }
            }
            Event::Passed(tab) => {
                if let Some(state) = tabs.get_mut(&tab) {
                    state.passed_open = !state.passed_open;
                }
            }
            Event::Scrolled(tab, y) => {
                if let Some(state) = tabs.get_mut(&tab).filter(|state| !state.placing) {
                    state.place = y;
                }
            }
            Event::Placed(tab) => {
                if let Some(state) = tabs.get_mut(&tab) {
                    state.placing = false;
                }
            }
            Event::Title(tab, title) => {
                if let Some(state) = tabs.get_mut(&tab) {
                    state.write(|form| form.title = title);
                }
            }
            Event::Body(tab, action) => {
                if let Some(state) = tabs.get_mut(&tab) {
                    if action.is_edit() {
                        state.write(|form| form.body.perform(action));
                    } else if let Some(form) = state.form() {
                        form.body.perform(action);
                    }
                }
            }
            Event::Base(tab, base) => {
                if let Some(state) = tabs.get_mut(&tab) {
                    state.write(|form| form.base = base);
                }
            }
            Event::Draft(tab) => {
                if let Some(state) = tabs.get_mut(&tab) {
                    state.write(|form| form.draft = !form.draft);
                }
            }
            Event::Ask(tab) => {
                let Some(state) = tabs.get_mut(&tab) else { return Task::none() };
                let creating = state.creating;
                if let Some(form) = state.form().filter(|form| !creating && !form.title.trim().is_empty()) {
                    form.error.hush();
                    state.asking = true;
                    return self.release_keyboard();
                }
            }
            Event::Cancel(tab) => {
                if let Some(state) = tabs.get_mut(&tab) {
                    state.asking = false;
                }
            }
            Event::Create(tab) => return self.create_pull_request(tab),
            Event::Created { tab, request, result } => {
                let Some(state) = tabs.get_mut(&tab).filter(|state| state.request == request) else {
                    return Task::none();
                };
                match result {
                    // It is still being created until it is there.
                    Ok(number) => return self.read_pull_request(tab, Some(number)),
                    Err(error) => {
                        state.creating = false;
                        if let Some(form) = state.form() {
                            form.push |= error.kind == github::PUSH_NEEDED;
                            form.error.say(error.message);
                        }
                        // It may be pushed already, or be there by somebody else's hand.
                        return self.read_pull_request(tab, None);
                    }
                }
            }
        }
        Task::none()
    }

    /// Reads it unless it was just read; then, in a while.
    pub(super) fn pull_request_shown(&mut self, at: &At) -> Task<Message> {
        let (Some(folder), Some(_)) = (&at.folder, &at.thread) else {
            return Task::none();
        };
        let tab = at.tab;
        let state = self.side.pull_request.0.entry(tab).or_default();
        state.folder.clone_from(folder);
        state.placing = true;
        // The view of another thread may have been scrolled there.
        let place = operation::scroll_to(PAGE, scrollable::AbsoluteOffset { x: 0.0, y: state.place })
            .chain(Task::done(Message::PullRequest(Event::Placed(tab))));
        Task::batch([place, self.read_pull_request_soon(tab)])
    }

    fn read_pull_request_soon(&mut self, tab: TabId) -> Task<Message> {
        let Some(state) = self.side.pull_request.0.get_mut(&tab) else {
            return Task::none();
        };
        let busy = state.reading || state.creating;
        let rest = match state.last {
            _ if busy => FEW,
            Some(last) => FEW.saturating_sub(last.elapsed()),
            None => Duration::ZERO,
        };
        if rest.is_zero() {
            return self.read_pull_request(tab, None);
        }
        if std::mem::replace(&mut state.again, true) {
            return Task::none();
        }
        Task::perform(pause(rest), move |()| Message::PullRequest(Event::Again(tab)))
    }

    /// Reads the one of the branch, or `number`.
    fn read_pull_request(&mut self, tab: TabId, number: Option<u64>) -> Task<Message> {
        let Some(state) = self.side.pull_request.0.get_mut(&tab) else {
            return Task::none();
        };
        state.request += 1;
        state.reading = true;
        let request = state.request;
        Task::batch([
            Task::perform(load(state.folder.clone(), number), move |result| {
                Message::PullRequest(Event::Read { tab, request, result })
            }),
            Task::perform(pause(MOMENT), move |()| {
                Message::PullRequest(Event::Slow { tab, request })
            }),
        ])
    }

    fn create_pull_request(&mut self, tab: TabId) -> Task<Message> {
        let Some(state) = self.side.pull_request.0.get_mut(&tab) else {
            return Task::none();
        };
        if !std::mem::take(&mut state.asking) || state.creating {
            return Task::none();
        }
        let folder = state.folder.clone();
        let Some(proposal) = state.proposal.clone() else { return Task::none() };
        let Some(form) = state.form() else { return Task::none() };
        // From now on it is what was agreed.
        form.touched = true;
        let new = NewPullRequest {
            folder,
            repository: proposal.repository,
            branch: proposal.branch,
            base: form.base.clone(),
            title: form.title.trim().to_owned(),
            body: form.body.text(),
            draft: form.draft,
            push: form.push || !proposal.pushed,
        };
        state.creating = true;
        // A read on its way does not know of it.
        state.reading = false;
        state.request += 1;
        let request = state.request;
        Task::perform(github::create_pull_request(new), move |result| {
            Message::PullRequest(Event::Created { tab, request, result })
        })
    }

    pub(super) fn pull_request_closed(&mut self, tab: TabId) {
        self.side.pull_request.0.remove(&tab);
    }

    /// `#12` and its title.
    pub(super) fn pull_request_title(&self, tab: TabId) -> Option<String> {
        let state = self.side.pull_request.0.get(&tab)?;
        let pull = state.pull.as_ref().filter(|_| state.showing == Showing::Pull)?;
        Some(format!("#{} {}", pull.details.number, pull.details.title))
    }

    /// The question before publishing is on screen: Esc cancels it.
    pub(crate) fn asks_to_publish(&self) -> bool {
        let state = self.side_tab().and_then(|(tab, _)| self.side.pull_request.0.get(&tab));
        state.is_some_and(|state| state.asking)
    }

    pub(crate) fn cancel_publishing(&mut self) {
        let state = self.side_tab().and_then(|(tab, _)| self.side.pull_request.0.get_mut(&tab));
        if let Some(state) = state {
            state.asking = false;
        }
    }

    /// Checks of the pull request that is seen are running, so it is read again every so often.
    pub fn watches_checks(&self) -> bool {
        let state = self.side_tab().and_then(|(tab, _)| self.side.pull_request.0.get(&tab));
        let pull = state.filter(|state| state.showing == Showing::Pull);
        let checks = pull.and_then(|state| state.pull.as_ref()).map(|pull| &pull.details.checks);
        self.attention.is_focused()
            && checks.is_some_and(|checks| checks.iter().any(|check| check.state == CheckState::Running))
    }

    /// The next look at the checks, while [`watches_checks`](Self::watches_checks).
    pub(crate) fn checks_watch(&self) -> Option<iced::Subscription<Message>> {
        let every = || iced::time::every(WATCH).map(|_| Message::PullRequest(Event::Watch));
        self.watches_checks().then(every)
    }

    pub(super) fn pull_request_view(&self, at: &At) -> Element<'_, Message> {
        if at.folder.is_none() || at.thread.is_none() {
            return self.nothing_view(Icon::PullRequest, NO_REPOSITORY.into(), String::new(), None);
        }
        let Some(state) = self.side.pull_request.0.get(&at.tab) else {
            return space().into();
        };
        let tab = at.tab;
        let refresh = Message::PullRequest(Event::Refresh(tab));
        let empty = match (state.showing, &state.error) {
            (Showing::Nothing, Some(error)) => {
                let (title, reason) = problem(error);
                Some(self.nothing_view(Icon::PullRequest, title.into(), reason, Some(refresh.clone())))
            }
            (Showing::Nothing, None) => Some(self.waiting_view(state.slow)),
            (Showing::DefaultBranch, _) => {
                let title = format!("{} is the default branch", state.default_branch);
                let reason = "Check out another one to open a pull request.".to_owned();
                Some(self.nothing_view(Icon::PullRequest, title, reason, Some(refresh.clone())))
            }
            (Showing::Pull | Showing::Form, _) => None,
        };
        let retry = quiet_button(self.palette, RETRY, Some(refresh));
        let stale = row![self.said_view(&state.stale.text), retry].spacing(8).align_y(Center);
        let stale = container(stale).padding(Padding::from([0, INSET]).bottom(12));
        let pull = state.pull.as_ref().map(|pull| self.pull_view(tab, state, pull));
        let form = state.proposal.as_ref().and_then(|proposal| {
            Some(self.form_view(tab, state, proposal, state.forms.get(&proposal.branch)?))
        });
        // All of it is always there, so each one unfolds as it comes and folds as it goes.
        let page = column![
            motion::unfold(stale, state.stale.shown && empty.is_none(), self.moves()),
            motion::unfold(form, state.showing == Showing::Form, self.moves()),
            motion::unfold(pull, state.showing == Showing::Pull, self.moves()),
        ];
        let page = scrollable(container(page).width(Fill).padding(Padding::from([14, 18 - INSET]).bottom(24)))
            .id(PAGE)
            .on_scroll(move |view| {
                Message::PullRequest(Event::Scrolled(tab, view.absolute_offset().y))
            })
            .style(styles::scrollbar(self.palette))
            .height(Fill);
        let dialog = state.asking.then(|| self.publish_view(tab, state)).flatten();
        paste_dialog::over(stack![page].push(empty).into(), dialog)
    }

    /// Nothing to show, and why: in the middle, with `Retry` if it may change.
    pub(super) fn nothing_view<'a>(
        &self,
        kind: Icon,
        title: String,
        reason: String,
        retry: Option<Message>,
    ) -> Element<'a, Message> {
        let p = self.palette;
        let reason = (!reason.is_empty())
            .then(|| text(reason).size(13).color(p.muted_foreground).align_x(Center));
        let retry = retry.map(|retry| {
            let retry = button(text(RETRY).size(12)).padding([5, 12]).style(styles::outline(p)).on_press(retry);
            container(retry).padding(Padding::ZERO.top(6))
        });
        let words = column![
            icon(kind, 20.0, p.muted_foreground),
            text(title).size(14).font(medium()).align_x(Center),
            reason,
            retry
        ]
        .spacing(8)
        .align_x(Center)
        .max_width(320);
        container(words).center(Fill).padding(18).style(styles::tinted(p.foreground)).into()
    }

    /// Dots in the middle, once it takes a while.
    pub(super) fn waiting_view<'a>(&self, slow: bool) -> Element<'a, Message> {
        let dots = slow.then(|| motion::dots(self.palette.muted_foreground, 16.0, self.moves()));
        container(dots).center(Fill).into()
    }

    /// Why something did not work.
    pub(super) fn said_view<'a>(&self, words: &'a str) -> Element<'a, Message> {
        let p = self.palette;
        let mark = container(icon(Icon::Approval, 13.0, p.destructive)).padding(Padding::ZERO.top(2));
        row![mark, text(words).size(12).color(p.destructive).width(Fill)].spacing(7).into()
    }

    fn pull_view<'a>(&'a self, tab: TabId, state: &'a Tab, pull: &'a Pull) -> Element<'a, Message> {
        let p = self.palette;
        let pr = &pull.details;
        let (kind, color, label) = look(p, pr.state, true);
        let glyph: Element<'_, Message> = if state.reading && state.slow {
            ring::spinner(13.0, p.muted_foreground, self.moves())
        } else {
            icon(Icon::Reload, 13.0, p.muted_foreground)
        };
        let refresh = button(glyph).padding(6).style(styles::quiet(p))
            .on_press(Message::PullRequest(Event::Refresh(tab)));
        let refresh = container(refresh).id("pull-request-refresh");
        let open = row![text(OPEN_ON_GITHUB).size(12), icon(Icon::External, 12.0, p.muted_foreground)]
            .spacing(6)
            .align_y(Center);
        let open = button(open).padding([4, 8]).style(styles::quiet(p))
            .on_press(Message::Link(pr.url.clone()));
        let bar = row![
            icon(kind, 15.0, color),
            text(label).size(13).font(medium()).color(color),
            space::horizontal(),
            open,
            refresh
        ]
        .spacing(6)
        .align_y(Center);
        let branches = row![
            icon(Icon::Branch, 12.0, p.muted_foreground),
            text(format!("{} ← {}", pr.base, pr.head)).size(12).color(p.muted_foreground).width(Fill)
        ]
        .spacing(6)
        .align_y(Center);
        let files = if pr.files == 1 { "1 file".into() } else { format!("{} files", pr.files) };
        let size = row![
            text(format!("#{} by {}", pr.number, pr.author)).size(12).color(p.muted_foreground),
            text(format!("+{}", pr.additions)).size(12).color(p.done),
            text(format!("−{}", pr.deletions)).size(12).color(p.failed),
            text(files).size(12).color(p.muted_foreground),
        ]
        .spacing(8);
        let conflicts = (pr.conflicts && matches!(pr.state, ItemState::Open | ItemState::Draft)).then(|| {
            row![
                icon(Icon::Approval, 13.0, p.approval),
                text(format!("Conflicts with {}", pr.base)).size(12).color(p.approval)
            ]
            .spacing(6)
            .align_y(Center)
        });
        let title = text(&pr.title).size(17).font(semibold()).width(Fill);
        let head = column![bar, title, branches, size.wrap(), conflicts].spacing(7);

        let mut page = column![inset(head)].spacing(22);
        page = page.extend(self.checks_view(tab, state, &pr.checks));
        page = page.extend(self.reviews_view(pull).map(inset));
        let body = if pull.body.as_ref().is_some_and(Vec::is_empty) {
            text("No description.").size(13).color(p.muted_foreground).into()
        } else {
            self.foreign_view(0, &pull.body, &pr.url)
        };
        page = page.push(inset(column![self.section("Description", ""), body].spacing(8)));
        page.extend(self.comments_view(pull).map(inset)).into()
    }

    /// The name of a part, and what it amounts to.
    fn section<'a>(&self, name: &'a str, sum: &'a str) -> Element<'a, Message> {
        let p = self.palette;
        row![
            text(name).size(13).font(medium()),
            text(sum).size(12).color(p.muted_foreground)
        ]
        .spacing(8)
        .align_y(Center)
        .into()
    }

    /// Those that failed, those that run, and the rest folded.
    fn checks_view<'a>(
        &'a self,
        tab: TabId,
        state: &'a Tab,
        checks: &'a [Check],
    ) -> Option<Element<'a, Message>> {
        if checks.is_empty() {
            return None;
        }
        let p = self.palette;
        let of = |wanted: CheckState| checks.iter().filter(move |check| check.state == wanted);
        let mut lines = Column::new();
        for check in of(CheckState::Failed).chain(of(CheckState::Running)) {
            lines = lines.push(self.check_view(check));
        }
        let (passed, skipped) = (of(CheckState::Passed).count(), of(CheckState::Skipped).count());
        if passed + skipped > 0 {
            let chevron = if state.passed_open { Icon::ChevronDown } else { Icon::ChevronRight };
            let (glyph, color) = check_look(p, if passed > 0 { CheckState::Passed } else { CheckState::Skipped });
            let line = row![
                icon(glyph, 14.0, color),
                text(sum(passed, skipped)).size(13).color(p.foreground),
                icon(chevron, 12.0, p.muted_foreground)
            ]
            .spacing(9)
            .align_y(Center);
            let line = button(line).width(Fill).padding([5, INSET]).style(styles::quiet(p))
                .on_press(Message::PullRequest(Event::Passed(tab)));
            let rest = of(CheckState::Passed).chain(of(CheckState::Skipped));
            let rest = Column::with_children(rest.map(|check| self.check_view(check)));
            let rest = container(rest).padding(Padding::ZERO.left(14));
            lines = lines.push(line).push(motion::unfold(rest, state.passed_open, self.moves()));
        }
        Some(column![inset(self.section("Checks", "")), lines.width(Fill)].spacing(4).into())
    }

    fn check_view<'a>(&self, check: &'a Check) -> Element<'a, Message> {
        let p = self.palette;
        let (glyph, color) = check_look(p, check.state);
        let mark: Element<'_, Message> = if check.state == CheckState::Running {
            ring::spinner(14.0, color, self.moves())
        } else {
            icon(glyph, 14.0, color)
        };
        let name = text(&check.name).size(13).color(p.foreground).wrapping(text::Wrapping::None);
        let workflow = check.workflow.as_deref().map(|workflow| {
            text(workflow).size(12).color(p.muted_foreground).wrapping(text::Wrapping::None)
        });
        let line = row![
            mark,
            container(row![name, workflow].spacing(8).align_y(Center)).width(Fill).clip(true)
        ]
        .spacing(9)
        .align_y(Center);
        button(line)
            .width(Fill)
            .padding([5, INSET])
            .style(styles::quiet(p))
            .on_press_maybe(check.url.clone().map(Message::Link))
            .into()
    }

    fn reviews_view<'a>(&'a self, pull: &'a Pull) -> Option<Element<'a, Message>> {
        let p = self.palette;
        let pr = &pull.details;
        let sum = match pr.decision {
            Some(Decision::Approved) => "Approved",
            Some(Decision::ChangesRequested) => "Changes requested",
            Some(Decision::Required) => "Review required",
            None => "",
        };
        if pr.reviews.is_empty() && sum.is_empty() {
            return None;
        }
        let mut lines = column![self.section("Reviews", sum)].spacing(10);
        let before = pr.reviews.len() - pull.reviews.len();
        lines = lines.extend(self.earlier(before, "review", &pr.url));
        for (place, (review, items)) in pr.reviews[before..].iter().zip(&pull.reviews).enumerate() {
            let (glyph, color, did) = match review.state {
                ReviewState::Approved => (Icon::Done, p.done, "approved"),
                ReviewState::ChangesRequested => (Icon::Failed, p.failed, "requested changes"),
                ReviewState::Commented => (Icon::Chat, p.muted_foreground, "commented"),
                ReviewState::Dismissed => (Icon::Minus, p.muted_foreground, "was dismissed"),
            };
            let said = self.byline(Some((glyph, color)), &review.author, did, review.at);
            let words = items.as_ref().is_none_or(|items| !items.is_empty()).then(|| {
                container(self.foreign_view(1 + place, items, &pr.url)).padding(Padding::ZERO.left(23))
            });
            lines = lines.push(column![said, words].spacing(6));
        }
        Some(lines.into())
    }

    fn comments_view<'a>(&'a self, pull: &'a Pull) -> Option<Element<'a, Message>> {
        let pr = &pull.details;
        if pr.comments.is_empty() {
            return None;
        }
        let before = pr.comments.len() - pull.comments.len();
        let mut lines = column![self.section("Comments", "")].spacing(16);
        lines = lines.extend(self.earlier(before, "comment", &pr.url));
        for (place, (comment, items)) in pr.comments[before..].iter().zip(&pull.comments).enumerate() {
            let said = self.byline(None, &comment.author, "", comment.at);
            let words = self.foreign_view(1 + pr.reviews.len() + place, items, &pr.url);
            lines = lines.push(column![said, words].spacing(6));
        }
        Some(lines.into())
    }

    /// How many of `what` are only there, if any.
    fn earlier<'a>(&self, before: usize, what: &str, url: &str) -> Option<Element<'a, Message>> {
        let plural = if before == 1 { "" } else { "s" };
        (before > 0).then(|| {
            let words = format!("{before} earlier {what}{plural} on GitHub");
            quiet_button(self.palette, words, Some(Message::Link(url.to_owned())))
        })
    }

    /// Who, what they did and how long ago.
    fn byline<'a>(
        &self,
        mark: Option<(Icon, Color)>,
        author: &'a str,
        did: &'a str,
        at: Option<SystemTime>,
    ) -> Element<'a, Message> {
        let p = self.palette;
        let dim = |words: String| text(words).size(12).color(p.muted_foreground);
        row![
            mark.map(|(glyph, color)| icon(glyph, 14.0, color)),
            text(author).size(13).font(medium()),
            (!did.is_empty()).then(|| dim(did.to_owned())),
            at.map(|at| dim(age(self.now, at)))
        ]
        .spacing(8)
        .align_y(Center)
        .into()
    }

    /// The `place`th text of somebody else, as a reply is drawn but smaller. Its images are only named.
    fn foreign_view<'a>(&'a self, place: usize, items: &'a Foreign, url: &str) -> Element<'a, Message> {
        let Some(items) = items else {
            let p = self.palette;
            let words = row![
                text(NOT_SHOWN).size(12).color(p.muted_foreground),
                text(OPEN_ON_GITHUB).size(12),
                icon(Icon::External, 12.0, p.muted_foreground)
            ];
            let open = button(words.spacing(6).align_y(Center)).padding([4, 8]).style(styles::quiet(p))
                .on_press(Message::Link(url.to_owned()));
            return container(open).id("pull-request-not-shown").into();
        };
        let mut settings = crate::markdown_settings(self.palette);
        settings.text_size = Pixels(13.0);
        settings.code_size = Pixels(12.0);
        settings.h1_size = Pixels(17.0);
        settings.h2_size = Pixels(15.0);
        settings.h3_size = Pixels(14.0);
        for size in [&mut settings.h4_size, &mut settings.h5_size, &mut settings.h6_size] {
            *size = Pixels(13.0);
        }
        settings.spacing = Pixels(10.0);
        let prose = crate::Prose {
            words: crate::words::Count::new(None),
            palette: self.palette,
            // None of the messages of the thread.
            message: usize::MAX,
            item: place,
            copied: self.reading.copied(),
            blocks: Cell::new(0),
        };
        container(markdown::view_with(items, settings, &prose)).id("pull-request-text").width(Fill).into()
    }

    fn form_view<'a>(
        &'a self,
        tab: TabId,
        state: &'a Tab,
        proposal: &'a Proposal,
        form: &'a Form,
    ) -> Element<'a, Message> {
        let p = self.palette;
        let free = !state.creating;
        let name = |name| text(name).size(12).color(p.muted_foreground);
        let head = column![
            text(format!("No pull request for {}", proposal.branch)).size(15).font(medium()).width(Fill),
            text(format!("Open one on {}.", proposal.repository)).size(13).color(p.muted_foreground)
        ]
        .spacing(4);
        let mut title = text_input("Title", &form.title)
            .id("pull-request-title")
            .size(13)
            .padding([7, 10])
            .style(styles::answer_field(p));
        let mut body = iced::widget::text_editor(&form.body)
            .id("pull-request-body")
            .placeholder("What it changes and why")
            .size(13)
            .padding([8, 10])
            .min_height(150)
            .max_height(320)
            .style(styles::text_area(p));
        if free {
            title = title.on_input(move |title| Message::PullRequest(Event::Title(tab, title)));
            body = body.on_action(move |action| Message::PullRequest(Event::Body(tab, action)));
        }
        let base = pick_list(&proposal.bases[..], Some(&form.base), move |base| {
            Message::PullRequest(Event::Base(tab, base))
        })
        .text_size(12)
        .padding([7, 10])
        .menu_height(iced::Length::Fixed(240.0_f32.min(proposal.bases.len() as f32 * 32.0)))
        .style(styles::select(p))
        .menu_style(styles::select_menu(p));
        let check = form.draft.then(|| icon(Icon::Check, 10.0, p.primary_foreground));
        let mark = container(check).center(15).style(styles::mark(p, form.draft, false));
        let draft = button(row![mark, text("Draft").size(13)].spacing(8).align_y(Center))
            .padding([6, 8])
            .style(styles::quiet(p))
            .on_press_maybe(free.then_some(Message::PullRequest(Event::Draft(tab))));
        let options = column![
            name("Base branch"),
            row![base, container(draft).id("pull-request-draft")].spacing(8).align_y(Center).wrap()
        ];
        let label = text(if free { CREATE } else { CREATING }).size(13).font(medium());
        let label = row![
            (!free).then(|| ring::spinner(13.0, p.primary_foreground, self.moves())),
            label
        ]
        .spacing(8)
        .align_y(Center);
        let ready = free && !form.title.trim().is_empty();
        let create = button(label).padding([7, 14]).style(styles::primary(p))
            .on_press_maybe(ready.then_some(Message::PullRequest(Event::Ask(tab))));
        let error = container(self.said_view(&form.error.text)).padding(Padding::ZERO.top(10));
        let error = motion::unfold(error, form.error.shown, self.moves());
        inset(column![
            head,
            column![name("Title"), field_keys(title)].spacing(6),
            column![name("Description"), field_keys(body)].spacing(6),
            options.spacing(6),
            column![create, error],
        ]
        .spacing(16))
    }

    /// What will be published, before it is.
    fn publish_view<'a>(&'a self, tab: TabId, state: &'a Tab) -> Option<Element<'a, Message>> {
        let p = self.palette;
        let proposal = state.proposal.as_ref()?;
        let form = state.forms.get(&proposal.branch)?;
        let kind = if form.draft { "a draft pull request" } else { "a pull request" };
        let open = format!("open {kind} on {} into {}?", proposal.repository, form.base);
        let body = if form.push || !proposal.pushed {
            format!("Push {} to origin and {open}", proposal.branch)
        } else {
            format!("O{}", &open[1..])
        };
        let choice = |label, event| {
            button(text(label).size(13)).padding([6, 14]).on_press(Message::PullRequest(event))
        };
        let buttons = row![
            space::horizontal(),
            choice(CANCEL, Event::Cancel(tab)).style(styles::outline(p)),
            choice(CONFIRM, Event::Create(tab)).style(styles::primary(p)),
        ]
        .spacing(8);
        Some(paste_dialog::card(p, "Publish to GitHub".to_owned(), body, buttons.into()))
    }
}

/// `content` at the margin of the text: what is washed when the mouse is on it goes over it.
fn inset<'a>(content: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    container(content).padding([0, INSET]).width(Fill).into()
}

/// A small button with only its words.
pub(super) fn quiet_button<'a>(
    p: &'static Palette,
    words: impl text::IntoFragment<'a>,
    on_press: Option<Message>,
) -> Element<'a, Message> {
    button(text(words).size(12)).padding([4, 8]).style(styles::quiet(p)).on_press_maybe(on_press).into()
}

/// The icon, the color and the name of a state; `pull`: of a pull request.
pub(super) fn look(p: &Palette, state: ItemState, pull: bool) -> (Icon, Color, &'static str) {
    match state {
        ItemState::Open if pull => (Icon::PullRequest, p.done, "Open"),
        ItemState::Open => (Icon::Issue, p.done, "Open"),
        ItemState::Draft => (Icon::PullRequest, p.muted_foreground, "Draft"),
        ItemState::Merged => (Icon::Merged, p.question, "Merged"),
        ItemState::Closed => (Icon::PullRequest, p.failed, "Closed"),
        ItemState::Completed => (Icon::Done, p.question, "Completed"),
        ItemState::NotPlanned => (Icon::Failed, p.muted_foreground, "Not planned"),
    }
}

fn check_look(p: &Palette, state: CheckState) -> (Icon, Color) {
    match state {
        CheckState::Failed => (Icon::Failed, p.failed),
        CheckState::Running => (Icon::Working, p.approval),
        CheckState::Passed => (Icon::Done, p.done),
        CheckState::Skipped => (Icon::Minus, p.muted_foreground),
    }
}

/// `12 checks passed, 1 skipped`.
fn sum(passed: usize, skipped: usize) -> String {
    let checks = |count: usize| if count == 1 { "1 check".into() } else { format!("{count} checks") };
    match (passed, skipped) {
        (0, skipped) => format!("{} skipped", checks(skipped)),
        (passed, 0) => format!("{} passed", checks(passed)),
        (passed, skipped) => format!("{} passed, {skipped} skipped", checks(passed)),
    }
}

/// How long before `now` it was, as `3 h ago`.
fn age(now: SystemTime, at: SystemTime) -> String {
    let minutes = now.duration_since(at).unwrap_or_default().as_secs() / 60;
    let (hours, days) = (minutes / 60, minutes / 60 / 24);
    match (minutes, hours, days) {
        (0, ..) => "just now".to_owned(),
        (_, 0, _) => format!("{minutes} min ago"),
        (.., 0) => format!("{hours} h ago"),
        (.., ..30) => format!("{days} d ago"),
        (.., ..365) => format!("{} mo ago", days / 30),
        _ => format!("{} y ago", days / 365),
    }
}

/// What is wrong, and what to do about it.
fn problem(error: &AppError) -> (&'static str, String) {
    let (title, reason) = match error.kind {
        github::NO_FOLDER => ("The repository folder is no longer available.", ""),
        github::NO_REPOSITORY => (NO_REPOSITORY, ""),
        github::NO_ORIGIN => ("No origin remote", "Add a GitHub repository as origin to see its pull requests."),
        github::NOT_GITHUB => ("Not a GitHub repository", "The origin remote is not on github.com."),
        github::DETACHED => ("No branch is checked out", "Check out a branch to see its pull request."),
        github::NOT_INSTALLED => (
            "GitHub CLI is not available",
            "Install gh, run gh auth login in a terminal and try again.",
        ),
        github::AUTHENTICATION => ("Not signed in to GitHub", "Run gh auth login in a terminal and try again."),
        github::OFFLINE => ("No connection with GitHub", "Check the network and try again."),
        github::TIMEOUT => ("GitHub takes too long", "Try again in a while."),
        _ => return ("Could not read the pull request", error.message.clone()),
    };
    (title, reason.to_owned())
}

async fn load(folder: String, number: Option<u64>) -> Result<Page, AppError> {
    Ok(match github::branch_pull_request(folder, number).await? {
        BranchPullRequest::Missing(proposal) => Page::Missing(proposal),
        BranchPullRequest::DefaultBranch(branch) => Page::DefaultBranch(branch),
        // A long text takes a while to be parsed.
        BranchPullRequest::Found(details) => off_thread(move || Page::Found(Box::new(parse(*details))))
            .await
            .ok_or_else(|| AppError::new("github", "Its texts could not be read."))?,
    })
}

/// How many parts `text` has to draw; `None`: more than `most`, or too many cells, or one inside another
/// too many times. A few characters are enough for that.
fn parts(text: &str, most: usize) -> Option<usize> {
    use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
    // Those of iced.
    let options = Options::ENABLE_YAML_STYLE_METADATA_BLOCKS
        | Options::ENABLE_PLUSES_DELIMITED_METADATA_BLOCKS
        | Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS;
    let (mut parts, mut cells, mut depth) = (0, 0, 0_usize);
    for event in Parser::new_ext(text, options) {
        match event {
            Event::Start(Tag::BlockQuote(_) | Tag::List(_)) => depth += 1,
            Event::End(TagEnd::BlockQuote(_) | TagEnd::List(_)) => depth = depth.saturating_sub(1),
            Event::Start(Tag::TableCell) => cells += 1,
            _ => {}
        }
        parts += usize::from(!matches!(event, Event::End(_)));
        if parts > most || cells > MAX_CELLS || depth > DEEPEST {
            return None;
        }
    }
    Some(parts)
}

fn parse(details: PullRequestDetails) -> Pull {
    let mut room = MAX_PARTS;
    let mut parse = |text: &str| {
        let parts = parts(text, room)?;
        room -= parts;
        Some(markdown::parse(text).collect())
    };
    let before = details.comments.len().saturating_sub(COMMENTS);
    let first = details.reviews.len().saturating_sub(COMMENTS);
    Pull {
        body: parse(&details.body),
        reviews: details.reviews[first..].iter().map(|review| parse(&review.text)).collect(),
        comments: details.comments[before..].iter().map(|comment| parse(&comment.text)).collect(),
        details,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s8_ages_and_sums_are_short() {
        let now = SystemTime::now();
        let ago = |seconds| age(now, now - Duration::from_secs(seconds));
        assert_eq!([ago(5), ago(300), ago(7200)], ["just now", "5 min ago", "2 h ago"]);
        assert_eq!([ago(86400 * 3), ago(86400 * 70), ago(86400 * 800)], ["3 d ago", "2 mo ago", "2 y ago"]);
        assert_eq!(age(now, now + Duration::from_secs(60)), "just now", "the clocks differ");
        assert_eq!([sum(1, 0), sum(12, 2), sum(0, 1)], [
            "1 check passed", "12 checks passed, 2 skipped", "1 check skipped",
        ]);
    }
}
