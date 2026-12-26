//! Claude Code's `stream-json` lines as [`AgentEvent`]s.

use std::collections::{HashMap, HashSet};

use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use serde_json::{Value, json};

use crate::agents::{AgentEvent, AgentTask, Answer, Question, QuestionOption, Subagent};
use crate::errors::{AppError, AppResult};
use crate::services::images::Image;

/// The tool Claude asks the user with. Its answers go in its input.
const ASK_TOOL: &str = "AskUserQuestion";

/// The id of the request of [`settings`].
const SETTINGS: &str = "settings";

/// Shown when a turn ends without any text, since a completed message cannot be empty.
const NO_TEXT: &str = "_Finished without a text reply._";

/// One thing a line means.
#[derive(Debug)]
pub(super) enum Output {
    /// The session started, with this model.
    Started { model: Option<String> },
    /// An event of the reply; text carries the id of its block.
    Event {
        part: Option<String>,
        event: Box<AgentEvent>,
    },
    /// Claude asks something and waits for the answer.
    Request { id: String, request: Value },
    /// Claude does not wait for that answer any more.
    RequestCancelled { id: String },
    /// The answer to [`settings`]: whether the user told Claude Code to always ask about something.
    Settings { ask_rules: bool },
    /// The session to resume does not exist.
    SessionNotFound,
    /// The turn ended; the error, if it failed.
    Finished(Result<(), String>),
}

/// Reads the lines of one turn.
#[derive(Default)]
pub(super) struct Translator {
    /// The message being streamed.
    message: String,
    /// Messages whose text came in pieces, so their full copy is skipped.
    streamed: HashSet<String>,
    /// The last text block, and whether any text was sent.
    part: Option<String>,
    tools: HashMap<String, AgentEvent>,
    /// The session's tasks, and the calls that change them, by tool id, until they are answered.
    tasks: Vec<AgentTask>,
    task_calls: HashMap<String, Value>,
    /// The files that subagents are changing, by tool id.
    nested_edits: HashMap<String, String>,
    /// The subagents that a subagent started, by tool id, and the one with a row that they are in.
    nested_agents: HashMap<String, String>,
    /// What each subagent was started for, by its own id.
    subagents: HashMap<String, String>,
    /// The calls that ask the user, by tool id, until they are answered.
    questions: HashMap<String, Value>,
}

impl Translator {
    /// `tasks` are the ones the session has already.
    pub(super) fn new(tasks: Vec<AgentTask>) -> Self {
        Self {
            tasks,
            ..Self::default()
        }
    }

    pub(super) fn line(&mut self, line: &str) -> Vec<Output> {
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            return Vec::new();
        };
        let kind = value["type"].as_str();
        if let Some(subagent) = value["parent_tool_use_id"].as_str() {
            // What a subagent writes is not part of the reply.
            match kind {
                Some("stream_event") => return Vec::new(),
                Some("assistant" | "user") => return self.nested(subagent, &value["message"]),
                _ => {}
            }
        }
        match kind {
            Some("system") => self.system(&value),
            Some("stream_event") => self.stream(&value["event"]),
            Some("assistant") => self.assistant(&value["message"]),
            Some("user") => self.tool_results(&value["message"], &value["tool_use_result"]),
            Some("control_request") => vec![Output::Request {
                id: string(&value["request_id"]),
                request: value["request"].clone(),
            }],
            Some("control_cancel_request") => vec![Output::RequestCancelled {
                id: string(&value["request_id"]),
            }],
            Some("control_response") if value["response"]["request_id"] == SETTINGS => {
                // If they cannot be read, there may be one.
                let settings = &value["response"]["response"]["effective"];
                let ask_rules = match &settings["permissions"]["ask"] {
                    Value::Null => !settings.is_object(),
                    rules => rules.as_array().is_none_or(|rules| !rules.is_empty()),
                };
                vec![Output::Settings { ask_rules }]
            }
            Some("result") => self.result(&value),
            _ => Vec::new(),
        }
    }

    fn system(&mut self, value: &Value) -> Vec<Output> {
        match value["subtype"].as_str() {
            Some("init") => vec![Output::Started {
                model: value["model"].as_str().map(str::to_owned),
            }],
            Some("api_retry") => vec![event(AgentEvent::Status {
                text: "Claude is not answering; trying again…".into(),
            })],
            // Also one that a subagent starts.
            Some("task_started") => {
                self.subagents
                    .insert(string(&value["task_id"]), string(&value["description"]));
                Vec::new()
            }
            _ => Vec::new(),
        }
    }

    fn stream(&mut self, event: &Value) -> Vec<Output> {
        match event["type"].as_str() {
            Some("message_start") => {
                self.message = string(&event["message"]["id"]);
                Vec::new()
            }
            Some("content_block_delta") if event["delta"]["type"] == "text_delta" => {
                let text = string(&event["delta"]["text"]);
                self.streamed.insert(self.message.clone());
                let part = format!("{}:{}", self.message, event["index"]);
                self.text(part, text)
            }
            _ => Vec::new(),
        }
    }

    /// Text of block `part`; a new block starts a paragraph.
    fn text(&mut self, part: String, text: String) -> Vec<Output> {
        if text.is_empty() {
            return Vec::new();
        }
        let text = match &self.part {
            Some(last) if *last != part => format!("\n\n{text}"),
            _ => text,
        };
        self.part = Some(part.clone());
        vec![Output::Event {
            part: Some(part),
            event: Box::new(AgentEvent::Delta { text }),
        }]
    }

    fn assistant(&mut self, message: &Value) -> Vec<Output> {
        let id = string(&message["id"]);
        let mut outputs = Vec::new();
        for (index, block) in blocks(&message["content"]).enumerate() {
            match block["type"].as_str() {
                // Not streamed: Claude Code's own messages, such as a login error.
                Some("text") if !self.streamed.contains(&id) => {
                    outputs.extend(self.text(format!("{id}:{index}"), string(&block["text"])));
                }
                Some("tool_use") if changes_tasks(block) => {
                    self.task_calls.insert(string(&block["id"]), block.clone());
                }
                // Its answer has its own event.
                Some("tool_use") if block["name"] == ASK_TOOL => {
                    self.questions.insert(string(&block["id"]), block.clone());
                }
                Some("tool_use") => {
                    let tool = tool(block);
                    self.tools.insert(string(&block["id"]), tool.clone());
                    outputs.push(event(tool));
                }
                _ => {}
            }
        }
        outputs
    }

    /// `given` is what the tool itself gave, next to the text that Claude reads.
    fn tool_results(&mut self, message: &Value, given: &Value) -> Vec<Output> {
        blocks(&message["content"])
            .filter(|block| block["type"] == "tool_result")
            .filter_map(|block| self.tool_result(block, given))
            .map(event)
            .collect()
    }

    fn tool_result(&mut self, block: &Value, given: &Value) -> Option<AgentEvent> {
        let id = block["tool_use_id"].as_str()?;
        let failed = block["is_error"] == true;
        let mut tool = match self.task_calls.remove(id) {
            Some(call) if !failed => return self.change_tasks(&call, given),
            // It did nothing to the list, so it shows as any other tool.
            Some(call) => tool(&call),
            None => match self.questions.remove(id) {
                // Nobody answered it here: Claude Code refused it, or a hook did.
                Some(call) => tool(&call),
                None => self.tools.remove(id)?,
            },
        };
        if let AgentEvent::Tool {
            state,
            output,
            files,
            path,
            action,
            ..
        } = &mut tool
        {
            if !failed {
                *state = "completed".into();
            } else if state != "declined" {
                *state = "error".into();
            }
            // Claude Code writes instructions for Claude around a subagent's report.
            let report = Some(result_text(&given["content"]))
                .filter(|report| action == "subagent" && !report.is_empty());
            let text = report.unwrap_or_else(|| result_text(&block["content"]));
            *output = Some(text);
            if !failed && action == "edit" {
                files.extend(path.clone());
            }
        }
        Some(tool)
    }

    /// The list after `call`, a tool that [`changes_tasks`], gave `given`.
    fn change_tasks(&mut self, call: &Value, given: &Value) -> Option<AgentEvent> {
        let input = &call["input"];
        match call["name"].as_str()? {
            "TaskCreate" => {
                let id = given["task"]["id"].as_str()?;
                self.task(id).label = string(&given["task"]["subject"]);
            }
            "TaskUpdate" => {
                // One that does not exist is not an error.
                if given["success"] != true {
                    return None;
                }
                let id = given["taskId"].as_str()?;
                if input["status"] == "deleted" {
                    self.tasks.retain(|task| task.id != id);
                } else {
                    let task = self.task(id);
                    if let Some(subject) = input["subject"].as_str() {
                        task.label = subject.to_owned();
                    }
                    if let Some(state) = task_state(&input["status"]) {
                        task.state = state.to_owned();
                    }
                }
            }
            _ => {
                let task = |task: &Value| {
                    Some(AgentTask {
                        id: task["id"].as_str()?.to_owned(),
                        label: string(&task["subject"]),
                        state: task_state(&task["status"])?.to_owned(),
                    })
                };
                self.tasks = given["tasks"].as_array()?.iter().filter_map(task).collect();
            }
        }
        Some(AgentEvent::Tasks {
            tasks: self.tasks.clone(),
        })
    }

    /// Task `id`, new at the end if it is not known: made now, or before the app was opened.
    fn task(&mut self, id: &str) -> &mut AgentTask {
        let known = self.tasks.iter().position(|task| task.id == id);
        let index = known.unwrap_or_else(|| {
            self.tasks.push(AgentTask {
                id: id.to_owned(),
                label: format!("Task #{id}"),
                state: "pending".into(),
            });
            self.tasks.len() - 1
        });
        &mut self.tasks[index]
    }

    /// What `subagent` does is not told, only the files that it, or one of its own, changed, and how
    /// what the user approved ended.
    fn nested(&mut self, subagent: &str, message: &Value) -> Vec<Output> {
        let shown = self.nested_agents.get(subagent).cloned();
        let subagent = shown.as_deref().unwrap_or(subagent);
        let mut outputs = Vec::new();
        for block in blocks(&message["content"]) {
            match block["type"].as_str() {
                Some("tool_use") if action(block) == "subagent" => {
                    self.nested_agents
                        .insert(string(&block["id"]), subagent.to_owned());
                }
                Some("tool_use") if action(block) == "edit" => {
                    if let Some(path) = edited_path(&block["input"]) {
                        self.nested_edits
                            .insert(string(&block["id"]), path.to_owned());
                    }
                }
                Some("tool_result") => {
                    let id = block["tool_use_id"].as_str().unwrap_or_default();
                    let path = self.nested_edits.remove(id);
                    if let Some(path) = path.filter(|_| block["is_error"] != true)
                        && let Some(tool) = self.tools.get_mut(subagent)
                        && let AgentEvent::Tool { files, .. } = tool
                    {
                        files.push(path);
                        outputs.push(event(tool.clone()));
                    }
                    // It has its own row since it was approved.
                    if self.tools.contains_key(id) {
                        outputs.extend(self.tool_result(block, &Value::Null).map(event));
                    }
                }
                _ => {}
            }
        }
        outputs
    }

    /// What waits for the user in a `can_use_tool` request; `None` if it cannot be shown.
    pub(super) fn request(&self, id: &str, request: &Value) -> Option<AgentEvent> {
        // Only a subagent's request says who makes it.
        let agent = request["agent_id"].as_str().filter(|agent| !agent.is_empty());
        let subagent = agent.map(|agent| Subagent {
            description: self
                .subagents
                .get(agent)
                .filter(|description| !description.trim().is_empty())
                .cloned(),
        });
        if is_question(request) {
            return Some(AgentEvent::Question {
                id: id.to_owned(),
                questions: questions(&request["input"])?,
                subagent,
            });
        }
        Some(approval(id, request, subagent))
    }

    /// What `answer`, which Claude got, leaves in the turn.
    pub(super) fn answered(
        &mut self,
        id: &str,
        request: &Value,
        answer: &Answer,
    ) -> Vec<AgentEvent> {
        let tool_id = string(&request["tool_use_id"]);
        let choices = match answer {
            Answer::Approve => return vec![self.approved(tool_id, request)],
            Answer::Decline => return vec![self.declined(tool_id, request)],
            Answer::Choices(choices) => Some(choices),
            Answer::Skip => None,
        };
        self.questions.remove(&tool_id);
        questions(&request["input"])
            .into_iter()
            .flatten()
            .enumerate()
            .map(|(index, question)| AgentEvent::Answered {
                id: id.to_owned(),
                question: question.text,
                answer: choices.and_then(|choices| Some(joined(choices.get(index)?))),
            })
            .collect()
    }

    /// The tool of an approved request. One of a subagent has a row from now on: the user has to
    /// find what they approved.
    fn approved(&mut self, tool_id: String, request: &Value) -> AgentEvent {
        let nested = requested(&tool_id, request);
        let tool = self.tools.entry(tool_id).or_insert(nested);
        if let AgentEvent::Tool { approved, .. } = tool {
            *approved = true;
        }
        tool.clone()
    }

    /// The tool of a declined request. One of a subagent had no row until now.
    fn declined(&mut self, tool_id: String, request: &Value) -> AgentEvent {
        let mut nested = requested(&tool_id, request);
        let tool = self.tools.get_mut(&tool_id).unwrap_or(&mut nested);
        if let AgentEvent::Tool { state, .. } = tool {
            *state = "declined".into();
        }
        tool.clone()
    }

    fn result(&mut self, value: &Value) -> Vec<Output> {
        if value["startup_failure_reason"] == "resume_target_not_found" {
            return vec![Output::SessionNotFound];
        }
        let text = string(&value["result"]);
        if value["is_error"] == true || value["subtype"] != "success" {
            let errors: Vec<&str> = value["errors"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            let message = match (text.trim(), value["subtype"].as_str()) {
                ("", _) if !errors.is_empty() => errors.join("\n"),
                ("", Some(subtype)) => format!("Claude stopped: {subtype}"),
                ("", None) => "Claude stopped with an error".into(),
                (text, _) => text.to_owned(),
            };
            return vec![Output::Finished(Err(message))];
        }
        let mut outputs = Vec::new();
        if self.part.is_none() {
            let text = if text.trim().is_empty() {
                NO_TEXT.into()
            } else {
                text
            };
            outputs.extend(self.text("result".into(), text));
        }
        outputs.push(Output::Finished(Ok(())));
        outputs
    }
}

/// The questions of an [`ASK_TOOL`]; `None` if there is none or one says nothing.
fn questions(input: &Value) -> Option<Vec<Question>> {
    let question = |question: &Value| {
        Some(Question {
            text: question["question"]
                .as_str()
                .filter(|text| !text.trim().is_empty())?
                .to_owned(),
            options: blocks(&question["options"])
                .map(|option| QuestionOption {
                    label: string(&option["label"]),
                    description: string(&option["description"]),
                })
                .filter(|option| !option.label.trim().is_empty())
                .collect(),
            multiple: question["multiSelect"] == true,
        })
    };
    let questions: Option<Vec<_>> = blocks(&input["questions"]).map(question).collect();
    questions.filter(|questions| !questions.is_empty())
}

/// Several answers to one question, as Claude Code takes them.
fn joined(answers: &[String]) -> String {
    answers.join(", ")
}

/// The approval to show for a `can_use_tool` request, with all that would be done: what is not
/// shown would be approved unread.
fn approval(id: &str, request: &Value, subagent: Option<Subagent>) -> AgentEvent {
    let name = request["tool_name"].as_str().unwrap_or("tool");
    let input = &request["input"];
    let (title, detail) = match (name, input["command"].as_str(), edited_path(input)) {
        ("Bash" | "PowerShell", Some(command), _) => ("Run this command?".into(), command.into()),
        ("Write" | "Edit" | "MultiEdit" | "NotebookEdit", _, Some(path)) => {
            ("Edit this file?".into(), edit_detail(path, input))
        }
        _ => (
            format!("Allow {name}?"),
            serde_json::to_string_pretty(input).unwrap_or_default(),
        ),
    };
    AgentEvent::Approval {
        id: id.to_owned(),
        title,
        detail,
        subagent,
    }
}

/// The file and what would change in it: the new content, or the lines that go and come.
fn edit_detail(path: &str, input: &Value) -> String {
    let lines = |mark: &str, text: &str| {
        text.lines()
            .map(|line| format!("\n{mark} {line}"))
            .collect::<String>()
    };
    let change = match (
        input["content"].as_str(),
        input["old_string"].as_str(),
        input["new_string"].as_str(),
    ) {
        (Some(content), None, None) => format!("\n{content}"),
        (None, Some(old), Some(new)) => {
            let every = if input["replace_all"] == true {
                "\nEvery occurrence:"
            } else {
                ""
            };
            format!("{every}{}{}", lines("-", old), lines("+", new))
        }
        _ => {
            let mut rest = input.clone();
            if let Some(rest) = rest.as_object_mut() {
                rest.retain(|_, value| value.as_str() != Some(path));
            }
            format!(
                "\n{}",
                serde_json::to_string_pretty(&rest).unwrap_or_default()
            )
        }
    };
    format!("{path}\n{change}")
}

pub(super) fn initialize() -> Value {
    json!({"type": "control_request", "request_id": "initialize",
           "request": {"subtype": "initialize"}})
}

/// Asks for the settings Claude Code runs with; the answer is an [`Output::Settings`].
pub(super) fn settings() -> Value {
    json!({"type": "control_request", "request_id": SETTINGS,
           "request": {"subtype": "get_settings"}})
}

pub(super) fn interrupt() -> Value {
    json!({"type": "control_request", "request_id": "interrupt",
           "request": {"subtype": "interrupt"}})
}

pub(super) fn user(content: &str, images: &[Image]) -> Value {
    let content = if images.is_empty() {
        json!(content)
    } else {
        let image = |image: &Image| {
            json!({"type": "image", "source": {"type": "base64", "media_type": image.media_type(),
                   "data": BASE64_STANDARD.encode(image.bytes())}})
        };
        let blocks = images.iter().map(image);
        blocks.chain([json!({"type": "text", "text": content})]).collect()
    };
    json!({"type": "user", "message": {"role": "user", "content": content},
           "parent_tool_use_id": null})
}

/// Whether a `can_use_tool` request asks the user something, instead of for permission.
pub(super) fn is_question(request: &Value) -> bool {
    request["tool_name"] == ASK_TOOL
}

/// The answer to a `can_use_tool` request. An error if it is not one to what it asks: then nothing
/// may be said to Claude.
pub(super) fn answer(id: &str, request: &Value, answer: &Answer) -> AppResult<Value> {
    let invalid = || AppError::new("validation", "That is not an answer to what Claude asked");
    let mut input = request["input"].clone();
    match (is_question(request), answer) {
        (false, Answer::Approve) => {}
        (false, Answer::Decline) => return Ok(deny(id, "The user declined this action.")),
        (true, Answer::Skip) => return Ok(deny(id, "The user skipped this question.")),
        (true, Answer::Choices(choices)) => {
            let questions = questions(&input).ok_or_else(invalid)?;
            let answers_all = questions.len() == choices.len()
                && questions
                    .iter()
                    .zip(choices)
                    .all(|(question, choices)| question.accepts(choices));
            if !answers_all {
                return Err(invalid());
            }
            input["answers"] = questions
                .into_iter()
                .zip(choices)
                .map(|(question, choices)| (question.text, joined(choices).into()))
                .collect::<serde_json::Map<_, _>>()
                .into();
        }
        _ => return Err(invalid()),
    }
    Ok(allow(id, &input))
}

/// Lets a tool run with `input`.
pub(super) fn allow(id: &str, input: &Value) -> Value {
    decision(id, &json!({"behavior": "allow", "updatedInput": input}))
}

/// Keeps a tool from running; `message` is what Claude reads.
pub(super) fn deny(id: &str, message: &str) -> Value {
    decision(id, &json!({"behavior": "deny", "message": message}))
}

fn decision(id: &str, decision: &Value) -> Value {
    json!({"type": "control_response",
           "response": {"subtype": "success", "request_id": id, "response": decision}})
}

/// The answer to a request this app does not know.
pub(super) fn unsupported(id: &str) -> Value {
    json!({"type": "control_response",
           "response": {"subtype": "error", "request_id": id, "error": "Not supported"}})
}

fn event(event: AgentEvent) -> Output {
    let event = Box::new(event);
    Output::Event { part: None, event }
}

fn string(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

fn blocks(content: &Value) -> impl Iterator<Item = &Value> {
    content.as_array().into_iter().flatten()
}

fn edited_path(input: &Value) -> Option<&str> {
    ["file_path", "notebook_path"]
        .into_iter()
        .find_map(|key| input[key].as_str())
}

/// Whether a tool is one of Claude Code's own list of tasks.
fn changes_tasks(block: &Value) -> bool {
    matches!(
        block["name"].as_str(),
        Some("TaskCreate" | "TaskUpdate" | "TaskList")
    )
}

/// A task's state, in the words of [`AgentTask`].
fn task_state(status: &Value) -> Option<&'static str> {
    match status.as_str()? {
        "pending" => Some("pending"),
        "in_progress" => Some("active"),
        "completed" => Some("completed"),
        _ => None,
    }
}

fn action(block: &Value) -> &'static str {
    match block["name"].as_str().unwrap_or_default() {
        "Bash" | "PowerShell" => "command",
        "Write" | "Edit" | "MultiEdit" | "NotebookEdit" => "edit",
        "Read" => "read",
        // `Task` is its other name, in the list of tools of the session.
        "Agent" | "Task" => "subagent",
        _ => "tool",
    }
}

/// The tool that a `can_use_tool` request is for.
fn requested(id: &str, request: &Value) -> AgentEvent {
    tool(&json!({
        "id": id,
        "name": request["tool_name"],
        "input": request["input"],
    }))
}

fn tool(block: &Value) -> AgentEvent {
    let name = string(&block["name"]);
    let input = &block["input"];
    let command = input["command"].as_str().map(str::to_owned);
    let path = edited_path(input).map(str::to_owned);
    let action = action(block);
    let subject = command
        .as_deref()
        .and_then(|command| command.lines().next())
        .or(path.as_deref())
        .or(input["description"].as_str());
    AgentEvent::Tool {
        id: string(&block["id"]),
        title: match subject {
            Some(subject) if action == "subagent" => subject.to_owned(),
            Some(subject) => format!("{name} · {subject}"),
            None => name.clone(),
        },
        name,
        state: "running".into(),
        action: action.into(),
        path,
        command,
        output: None,
        exit_code: None,
        files: Vec::new(),
        approved: false,
    }
}

/// A tool result: plain text, or blocks of which the text ones count.
fn result_text(content: &Value) -> String {
    match content {
        Value::String(text) => text.clone(),
        _ => blocks(content)
            .filter_map(|block| block["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
    }
}
