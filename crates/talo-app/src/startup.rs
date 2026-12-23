//! How the app starts (HU #29): which folders it uses, one process per data folder, and the first
//! copy of Talo's data, before any data is opened. The folder is locked before it is touched.

use std::ffi::OsString;
use std::fmt;
use std::path::{Path, PathBuf};

use iced::Task;
use talo_core::data_dir::{self, FolderLock};

use crate::failed_copy::FailedCopy;
use crate::instance::{self, Instance};
use crate::{App, off_thread};

/// What the app prints when only `TALO_DATA_DIR` is set. It does not open then: whoever set it
/// means other data than the real one.
pub const TALO_DATA_DIR_UNUSED: &str = "TALO_DATA_DIR is no longer used. Use AGENT_DECK_DATA_DIR.";

/// The folders of a start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Folders {
    /// agent-deck's data; `None`: the system has no user data directory.
    pub own: Option<PathBuf>,
    /// Talo's, to copy from the first time; `None`: never copy.
    pub talo: Option<PathBuf>,
}

impl Folders {
    /// The folders for the values of `AGENT_DECK_DATA_DIR` and `TALO_DATA_DIR`. A chosen folder
    /// never gets Talo's data.
    pub fn from_env(
        agent_deck: Option<OsString>,
        talo: Option<OsString>,
    ) -> Result<Self, &'static str> {
        if agent_deck.is_none() && talo.is_some() {
            return Err(TALO_DATA_DIR_UNUSED);
        }
        Ok(Self {
            talo: match agent_deck {
                Some(_) => None,
                None => data_dir::talo_data_dir(),
            },
            own: crate::data_dir(agent_deck),
        })
    }
}

/// Whether `program` is the one inside an app bundle (HU #37): opened from Finder, it does not get
/// the `PATH` of a terminal.
pub fn is_bundled(program: &Path) -> bool {
    let mut folders = program.ancestors().skip(1);
    let mut next = || folders.next().and_then(Path::file_name);
    next().is_some_and(|name| name == "MacOS")
        && next().is_some_and(|name| name == "Contents")
        && next().is_some_and(|name| Path::new(name).extension().is_some_and(|it| it == "app"))
}

#[derive(Debug)]
pub enum Start {
    Open(Startup),
    /// Another process has the data folder; it was asked to bring its window to the front.
    AlreadyRunning,
}

/// What the app opens with ([`App::from_startup`]). It holds the data folder's lock.
#[derive(Debug)]
pub struct Startup {
    data_dir: Option<PathBuf>,
    /// `None`: there is no data folder, or it cannot be used.
    pub instance: Option<Instance>,
    problem: Option<Problem>,
}

#[derive(Debug)]
enum Problem {
    /// The data folder cannot be used: the error shown.
    Data(String),
    Copy(FailedCopy),
}

impl Startup {
    pub fn data_dir(&self) -> Option<&Path> {
        self.data_dir.as_deref()
    }
}

/// Takes agent-deck's folder and, the first time, copies Talo's data into it. Blocking.
pub fn start(folders: Folders) -> Start {
    let mut startup = Startup {
        data_dir: folders.own,
        instance: None,
        problem: None,
    };
    let Some(own) = &startup.data_dir else {
        return Start::Open(startup);
    };
    match Instance::claim(own) {
        Ok(Some(instance)) => {
            if let Some(talo) = folders.talo
                && let Err(error) = data_dir::copy_from_talo(&talo, instance.lock())
            {
                startup.problem = Some(Problem::Copy(FailedCopy {
                    talo,
                    lock: instance.lock().clone(),
                    error: error.to_string(),
                    copying: false,
                }));
            }
            startup.instance = Some(instance);
        }
        Ok(None) => return Start::AlreadyRunning,
        Err(error) => startup.problem = Some(Problem::Data(data_error(own, error))),
    }
    Start::Open(startup)
}

/// The error shown when the data in `directory` cannot be opened.
pub fn data_error(directory: &Path, error: impl fmt::Display) -> String {
    format!(
        "Could not open agent-deck's data in {}: {error}",
        directory.display()
    )
}

#[derive(Debug, Clone)]
pub enum Message {
    /// Another process was started on this data folder.
    BringToFront,
    /// `Retry` on the failed copy's screen.
    RetryCopy,
    /// The copy tried again ended.
    Copied(Result<(), String>),
    /// `Start empty` on the failed copy's screen: go on without Talo's data. The database it
    /// creates keeps the next starts from copying.
    StartEmpty,
}

impl App {
    /// The app on what [`start`] found: its data, or why there is none. `check_agent` as in
    /// [`App::new`] (`true`) and [`App::without_agent_check`].
    pub fn from_startup(startup: &Startup, check_agent: bool) -> (Self, Task<crate::Message>) {
        let (app, task) = match &startup.problem {
            None => Self::start(startup.data_dir.clone(), check_agent),
            Some(problem) => {
                let mut app = Self::closed();
                app.check_agent = check_agent;
                match problem {
                    Problem::Data(error) => app.error = Some(error.clone()),
                    Problem::Copy(failed) => app.failed_copy = Some(failed.clone()),
                }
                (app, Task::none())
            }
        };
        let Some(instance) = &startup.instance else {
            return (app, task);
        };
        let requests = Task::run(instance.requests(), |()| {
            crate::Message::Startup(Message::BringToFront)
        });
        (app, Task::batch([task, requests]))
    }

    pub(crate) fn handle_startup(&mut self, message: Message) -> Task<crate::Message> {
        match message {
            // A window that is not open yet opens in front.
            Message::BringToFront => self
                .window_id
                .map_or_else(Task::none, instance::bring_to_front),
            Message::RetryCopy => {
                let Some(failed) = self.failed_copy.as_mut().filter(|failed| !failed.copying)
                else {
                    return Task::none();
                };
                failed.copying = true;
                let (talo, lock) = (failed.talo.clone(), failed.lock.clone());
                Task::perform(off_thread(move || copy(&talo, &lock)), |result| {
                    let result = result.unwrap_or_else(|| Err("the copy stopped".into()));
                    crate::Message::Startup(Message::Copied(result))
                })
            }
            Message::Copied(Err(error)) => {
                if let Some(failed) = &mut self.failed_copy {
                    failed.error = error;
                    failed.copying = false;
                }
                Task::none()
            }
            Message::Copied(Ok(())) => self.leave_failed_copy(),
            Message::StartEmpty => {
                if self
                    .failed_copy
                    .as_ref()
                    .is_some_and(|failed| failed.copying)
                {
                    return Task::none();
                }
                self.leave_failed_copy()
            }
        }
    }

    /// Opens the data folder, with what was copied or empty, in place of the failed copy's screen.
    fn leave_failed_copy(&mut self) -> Task<crate::Message> {
        let Some(failed) = self.failed_copy.take() else {
            return Task::none();
        };
        self.open_data(failed.lock.directory().to_owned(), self.check_agent)
    }
}

fn copy(talo: &Path, lock: &FolderLock) -> Result<(), String> {
    data_dir::copy_from_talo(talo, lock)
        .map(|_| ())
        .map_err(|error| error.to_string())
}
