//! What an agent asks (HU #25, #31): the card over the message field that approves or declines an
//! action, or answers questions. Which requests wait comes from the turn that talo-core tells
//! ([`TurnSnapshot::requests`](talo_core::services::turns::TurnSnapshot)); here they are drawn and
//! answered, each one at most once.

use std::collections::BTreeSet;
use std::time::Instant;

use iced::widget::scrollable::AbsoluteOffset;
use iced::widget::{button, column, container, operation, row, scrollable, space, text, text_input};
use iced::{Center, Element, Fill, Task, font};
use talo_core::agents::{AgentEvent, Answer, Question, Subagent};
use talo_core::services::thread_state::first_line;

use crate::field_keys::field_keys;
use crate::icons::{Icon, icon};
use crate::{ANSWER_PAUSE, App, Chat, Message, medium, styles};

/// What the card of a request says once its agent stopped.
pub const EXPIRED: &str = "This request expired because the agent stopped.";

/// The answer that I write.
pub const OTHER: &str = "Other";

/// The height of the action to approve, and of the questions; then they scroll.
const ACTION_HEIGHT: f32 = 160.0;
const QUESTIONS_HEIGHT: f32 = 320.0;
/// The least they take in a small window, and what the rest of the window needs, so that the
/// buttons of the card are in sight.
const LEAST_HEIGHT: f32 = 96.0;
const REST_HEIGHT: f32 = 360.0;

/// The scroll of the questions, and how far it goes to show the field of [`OTHER`].
const QUESTIONS: &str = "questions";
const FIELD_HEIGHT: f32 = 48.0;

/// Something the agent waits to be allowed to do (HU #25).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Approval {
    pub id: String,
    pub title: String,
    /// The command, file or input, whole.
    pub detail: String,
    /// Who asks, if it is not the agent itself.
    pub subagent: Option<Subagent>,
}

/// Something done in the card of a question.
#[derive(Debug, Clone)]
pub struct Event {
    pub conversation_id: String,
    pub request_id: String,
    pub action: Action,
}

#[derive(Debug, Clone)]
pub enum Action {
    /// A click on an answer of question `question`: marks it, or removes its mark if the question
    /// takes several.
    Choose { question: usize, choice: Choice },
    /// The text of `Other` in question `question`.
    Write { question: usize, text: String },
    /// `Send answer`.
    Send,
    /// `Skip`.
    Skip,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    /// By its place in the question.
    Option(usize),
    Other,
}

/// What is marked and written in a question, not sent yet.
#[derive(Debug, Clone, Default)]
pub(crate) struct Draft {
    options: BTreeSet<usize>,
    other: bool,
    /// Kept while `Other` is not marked.
    text: String,
}

impl Draft {
    fn choose(&mut self, choice: Choice, multiple: bool) {
        let marked = match choice {
            Choice::Option(option) => self.options.contains(&option),
            Choice::Other => self.other,
        };
        if !multiple {
            self.options.clear();
            self.other = false;
        }
        let mark = !multiple || !marked;
        match choice {
            Choice::Other => self.other = mark,
            Choice::Option(option) if mark => {
                self.options.insert(option);
            }
            Choice::Option(option) => {
                self.options.remove(&option);
            }
        }
    }

    /// The labels marked, in the order of `question`, and the text as written, unless it is blank.
    fn answer(&self, question: &Question) -> Vec<String> {
        let marked = question.options.iter().enumerate();
        marked
            .filter(|(index, _)| self.options.contains(index))
            .map(|(_, option)| option.label.clone())
            .chain((self.other && !self.text.trim().is_empty()).then(|| self.text.clone()))
            .collect()
    }
}

/// The answer to all the `questions`; `None` while one has none.
fn answers(questions: &[Question], drafts: &[Draft]) -> Option<Answer> {
    let answers = questions.iter().enumerate().map(|(index, question)| {
        let answer = drafts.get(index)?.answer(question);
        question.accepts(&answer).then_some(answer)
    });
    answers.collect::<Option<_>>().map(Answer::Choices)
}

/// `From subagent: Review the tests`.
fn from_line(subagent: &Subagent) -> String {
    match &subagent.description {
        Some(description) => format!("From subagent: {description}"),
        None => "From a subagent".into(),
    }
}

/// The ids of the scroll of the questions, and of the field of `Other` in question `question`. A side
/// conversation has its own: both cards may be on screen.
fn questions_id(side: bool) -> String {
    if side { format!("side-{QUESTIONS}") } else { QUESTIONS.to_owned() }
}

fn other_id(question: usize, side: bool) -> String {
    let start = if side { "side-" } else { "" };
    format!("{start}other-{question}")
}

impl Chat {
    fn asked(&self, request_id: &str) -> Option<&[Question]> {
        self.waiting().find_map(|event| match event {
            AgentEvent::Question { id, questions, .. } if id == request_id => Some(&questions[..]),
            _ => None,
        })
    }
}

impl App {
    /// What the agent of a conversation waits to be allowed to do, oldest first.
    pub fn approvals(&self, conversation_id: &str) -> Vec<Approval> {
        self.waiting(conversation_id)
            .filter_map(|event| match event.clone() {
                AgentEvent::Approval {
                    id,
                    title,
                    detail,
                    subagent,
                } => Some(Approval {
                    id,
                    title,
                    detail,
                    subagent,
                }),
                _ => None,
            })
            .collect()
    }

    /// The [`AgentEvent::Question`]s that the agent of a conversation waits to be answered, oldest
    /// first.
    pub fn questions(&self, conversation_id: &str) -> Vec<&AgentEvent> {
        self.waiting(conversation_id)
            .filter(|event| matches!(event, AgentEvent::Question { .. }))
            .collect()
    }

    /// The first line of the oldest one.
    pub(crate) fn question_line(&self, conversation_id: &str) -> Option<&str> {
        self.waiting(conversation_id).find_map(|event| match event {
            AgentEvent::Question { questions, .. } => first_line(&questions.first()?.text),
            _ => None,
        })
    }

    fn waiting(&self, conversation_id: &str) -> impl Iterator<Item = &AgentEvent> {
        self.chats()
            .find(|chat| chat.conversation.id == conversation_id)
            .into_iter()
            .flat_map(Chat::waiting)
    }

    /// An answer was just given, so a click may be the second one of a double click; or the request
    /// just took the place of another one, that the click may be meant for.
    fn paused(&self, conversation_id: &str) -> bool {
        let answered = self
            .answered
            .is_some_and(|answered| answered.elapsed() < ANSWER_PAUSE);
        let mut chats = self.chats();
        answered
            || chats.any(|chat| chat.conversation.id == conversation_id && chat.just_replaced())
    }

    /// Sends `answer` to the request it is for, if that still waits.
    pub(crate) fn respond(
        &mut self,
        conversation_id: String,
        request_id: String,
        answer: Answer,
    ) -> Task<Message> {
        if self.paused(&conversation_id) {
            return Task::none();
        }
        let Some(core) = self.core.clone() else {
            return Task::none();
        };
        if !self
            .chat_mut(&conversation_id)
            .is_some_and(|chat| chat.answer(&request_id))
        {
            return Task::none();
        }
        self.answered = Some(Instant::now());
        Task::perform(
            async move {
                let result = core
                    .agents()
                    .respond(conversation_id.clone(), request_id.clone(), answer)
                    .await;
                let error = result.err().map(|error| error.to_string());
                (conversation_id, request_id, error)
            },
            |(conversation_id, request_id, error)| Message::Responded {
                conversation_id,
                request_id,
                error,
            },
        )
    }

    pub(crate) fn question_event(&mut self, event: Event) -> Task<Message> {
        let Event {
            conversation_id,
            request_id,
            action,
        } = event;
        let paused = self.paused(&conversation_id);
        let side = self.is_side(&conversation_id);
        let Some(chat) = self.chat_mut(&conversation_id) else {
            return Task::none();
        };
        let Some(questions) = chat.asked(&request_id) else {
            return Task::none();
        };
        match action {
            Action::Choose { question, choice } => {
                let Some(asked) = questions.get(question).filter(|_| !paused) else {
                    return Task::none();
                };
                let multiple = asked.multiple;
                let draft = chat.draft_mut(&request_id, question);
                draft.choose(choice, multiple);
                if choice == Choice::Other && draft.other {
                    // It opens under `Other`, that may be the last thing in sight.
                    let y = FIELD_HEIGHT;
                    return Task::batch([
                        operation::scroll_by(questions_id(side), AbsoluteOffset { x: 0.0, y }),
                        operation::focus(other_id(question, side)),
                    ]);
                }
            }
            Action::Write { question, text } => {
                if question < questions.len() {
                    chat.draft_mut(&request_id, question).text = text;
                }
            }
            Action::Send => {
                if let Some(answer) = answers(questions, chat.drafts(&request_id)) {
                    return self.respond(conversation_id, request_id, answer);
                }
            }
            Action::Skip => return self.respond(conversation_id, request_id, Answer::Skip),
        }
        Task::none()
    }

    /// The oldest thing the agent of `chat` waits for, `1 of n` when more wait behind it. When the
    /// agent failed with it open, without buttons and with [`EXPIRED`], until the next message.
    pub(crate) fn request_view<'a>(&'a self, chat: &'a Chat) -> Option<Element<'a, Message>> {
        let waiting: Vec<_> = chat.waiting().collect();
        let expired: Vec<_> = chat.expired().collect();
        let (requests, live) = if waiting.is_empty() {
            (expired, false)
        } else {
            (waiting, true)
        };
        let p = self.palette;
        let (subagent, title, body, color) = match requests.first()? {
            AgentEvent::Approval {
                title,
                detail,
                subagent,
                ..
            } => (subagent, title.as_str(), self.action_view(detail), p.approval),
            AgentEvent::Question {
                id,
                questions,
                subagent,
            } => {
                let title = if let [_] = &questions[..] {
                    "Question"
                } else {
                    "Questions"
                };
                let body = self.questions_view(chat, id, questions, live);
                (subagent, title, body, p.question)
            }
            _ => return None,
        };
        let mut head = row![text(title).size(14).font(medium()), space::horizontal()]
            .spacing(8)
            .align_y(Center);
        if requests.len() > 1 {
            let count = text(format!("1 of {}", requests.len())).size(12);
            head = head.push(count.color(p.muted_foreground));
        }
        let mut content = column![head].spacing(12);
        if let Some(subagent) = subagent {
            let from = text(from_line(subagent)).size(12);
            content = content.push(from.color(p.muted_foreground));
        }
        let foot = if live {
            self.answers_view(chat, requests[0])
        } else {
            text(EXPIRED).size(12).color(p.muted_foreground).into()
        };
        Some(
            container(content.push(body).push(foot))
                .id("request")
                .padding(12)
                .width(Fill)
                .style(styles::request(p, color))
                .into(),
        )
    }

    /// `Decline` and `Approve`, or `Skip` and `Send answer`.
    fn answers_view<'a>(&'a self, chat: &'a Chat, request: &'a AgentEvent) -> Element<'a, Message> {
        let p = self.palette;
        let conversation_id = &chat.conversation.id;
        let choice = |label| button(text(label).size(13)).padding([6, 12]);
        let (no, yes) = match request {
            AgentEvent::Question { id, questions, .. } => {
                let act = |action| question_message(conversation_id, id, action);
                let ready = answers(questions, chat.drafts(id)).is_some();
                (
                    choice("Skip").on_press(act(Action::Skip)),
                    choice("Send answer").on_press_maybe(ready.then(|| act(Action::Send))),
                )
            }
            _ => {
                let answer = |allow| Message::Respond {
                    conversation_id: conversation_id.clone(),
                    request_id: request.request_id().unwrap_or_default().to_owned(),
                    allow,
                };
                (
                    choice("Decline").on_press(answer(false)),
                    choice("Approve").on_press(answer(true)),
                )
            }
        };
        row![
            space::horizontal(),
            no.style(styles::outline(p)),
            yes.style(styles::primary(p)),
        ]
        .spacing(8)
        .into()
    }

    /// `height`, or less in a small window.
    fn request_height(&self, height: f32) -> f32 {
        let room = self.window_size.height - REST_HEIGHT;
        height.min(room.max(LEAST_HEIGHT))
    }

    /// What would be done, whole.
    fn action_view<'a>(&self, detail: &'a str) -> Element<'a, Message> {
        let p = self.palette;
        let detail = text(detail)
            .size(13)
            .font(font::Font::MONOSPACE)
            .wrapping(text::Wrapping::WordOrGlyph);
        let detail = scrollable(container(detail).padding([8, 12]).width(Fill));
        container(detail.style(styles::scrollbar(p)))
            .max_height(self.request_height(ACTION_HEIGHT))
            .width(Fill)
            .style(styles::code_block(p))
            .into()
    }

    /// Each question with its options and [`OTHER`]. Without `live` they only show what was marked.
    fn questions_view<'a>(
        &self,
        chat: &'a Chat,
        id: &'a str,
        questions: &'a [Question],
        live: bool,
    ) -> Element<'a, Message> {
        let drafts = chat.drafts(id);
        let side = self.is_side(&chat.conversation.id);
        let views = questions.iter().enumerate().map(|(index, question)| {
            let draft = drafts.get(index);
            let act = |action| live.then(|| question_message(&chat.conversation.id, id, action));
            let option = |choice, marked, label, description| {
                let question = index;
                self.option_view(label, description, marked, !questions[index].multiple)
                    .on_press_maybe(act(Action::Choose { question, choice }))
                    .into()
            };
            let mut view = column![text(&question.text).size(14)].spacing(6);
            view = view.extend(question.options.iter().enumerate().map(|(at, each)| {
                let marked = draft.is_some_and(|draft| draft.options.contains(&at));
                option(Choice::Option(at), marked, &each.label, &each.description)
            }));
            let other = draft.is_some_and(|draft| draft.other);
            view = view.push(option(Choice::Other, other, OTHER, ""));
            if let Some(draft) = draft.filter(|draft| draft.other) {
                let mut field = text_input("Type your answer", &draft.text)
                    .id(other_id(index, side))
                    .size(13)
                    .padding([8, 12])
                    .style(styles::answer_field(self.palette));
                if live {
                    let conversation_id = &chat.conversation.id;
                    field = field.on_input(move |text| {
                        let question = index;
                        question_message(conversation_id, id, Action::Write { question, text })
                    });
                }
                view = view.push(field_keys(field));
            }
            view.into()
        });
        // At the right, room for the scrollbar.
        let views = container(column(views).spacing(16)).padding(iced::Padding::ZERO.right(12));
        let views = scrollable(views).id(questions_id(side)).width(Fill);
        container(views.style(styles::scrollbar(self.palette)))
            .max_height(self.request_height(QUESTIONS_HEIGHT))
            .into()
    }

    /// An answer to choose: round if only one can be.
    fn option_view<'a>(
        &self,
        label: &'a str,
        description: &'a str,
        marked: bool,
        round: bool,
    ) -> button::Button<'a, Message> {
        let p = self.palette;
        let tick: Element<'a, Message> = if marked {
            icon(Icon::Check, 10.0, p.primary_foreground)
        } else {
            space().into()
        };
        let mark = container(tick)
            .center(16)
            .style(styles::mark(p, marked, round));
        let mut words = column![text(label).size(13)].spacing(2).width(Fill);
        if !description.trim().is_empty() {
            words = words.push(text(description).size(12).color(p.muted_foreground));
        }
        button(row![mark, words].spacing(8))
            .padding([6, 10])
            .width(Fill)
            .style(styles::option(p, marked))
    }
}

fn question_message(conversation_id: &str, request_id: &str, action: Action) -> Message {
    Message::Question(Event {
        conversation_id: conversation_id.to_owned(),
        request_id: request_id.to_owned(),
        action,
    })
}
