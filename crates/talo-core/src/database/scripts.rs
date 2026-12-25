//! The commands that a project offers, and the branch of the threads of a folder.

use rusqlite::{Row, params};
use uuid::Uuid;

use super::{Database, not_found, sql_error, timestamp};
use crate::errors::{AppError, AppResult};

/// A command of a project, with its name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectScript {
    pub id: String,
    pub name: String,
    pub command: String,
}

/// Both without the spaces around them.
fn checked<'a>(name: &'a str, command: &'a str) -> AppResult<(&'a str, &'a str)> {
    let (name, command) = (name.trim(), command.trim());
    match (name.is_empty(), command.is_empty()) {
        (true, _) => Err(AppError::new("validation", "A script needs a name")),
        (_, true) => Err(AppError::new("validation", "A script needs a command")),
        _ => Ok((name, command)),
    }
}

impl Database {
    /// In the order they were added.
    pub fn list_scripts(&self, project_id: &str) -> AppResult<Vec<ProjectScript>> {
        let connection = self.connect()?;
        let mut statement = connection
            .prepare(
                "SELECT id, name, command FROM project_scripts WHERE project_id = ?1 \
                 ORDER BY created_at, rowid",
            )
            .map_err(sql_error)?;
        statement
            .query_map([project_id], script_row)
            .map_err(sql_error)?
            .collect::<Result<_, _>>()
            .map_err(sql_error)
    }

    pub fn add_script(&self, project_id: &str, name: &str, command: &str) -> AppResult<()> {
        let (name, command) = checked(name, command)?;
        self.connect()?
            .execute(
                "INSERT INTO project_scripts (id, project_id, name, command, created_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![Uuid::new_v4().to_string(), project_id, name, command, timestamp()],
            )
            .map_err(sql_error)?;
        Ok(())
    }

    pub fn change_script(&self, id: &str, name: &str, command: &str) -> AppResult<()> {
        let (name, command) = checked(name, command)?;
        let changed = self
            .connect()?
            .execute(
                "UPDATE project_scripts SET name = ?2, command = ?3 WHERE id = ?1",
                params![id, name, command],
            )
            .map_err(sql_error)?;
        if changed == 0 {
            return Err(not_found("Script"));
        }
        Ok(())
    }

    /// One that is gone already is no error.
    pub fn delete_script(&self, id: &str) -> AppResult<()> {
        self.connect()?
            .execute("DELETE FROM project_scripts WHERE id = ?1", [id])
            .map_err(sql_error)?;
        Ok(())
    }

    /// `folder` is on `branch` now: so are its threads. It does not count as activity.
    pub fn move_to_branch(&self, folder: &str, branch: &str) -> AppResult<()> {
        self.connect()?
            .execute(
                "UPDATE conversations SET branch = ?2 WHERE repository_path = ?1 AND branch IS NOT ?2",
                [folder, branch],
            )
            .map_err(sql_error)?;
        Ok(())
    }
}

fn script_row(row: &Row<'_>) -> rusqlite::Result<ProjectScript> {
    Ok(ProjectScript { id: row.get(0)?, name: row.get(1)?, command: row.get(2)? })
}
