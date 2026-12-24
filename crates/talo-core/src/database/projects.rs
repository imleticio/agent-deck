//! The folder of a project, and the threads it takes (HU #38).

use std::path::{Path, PathBuf};

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use uuid::Uuid;

use super::{Database, not_found, project_row, sql_error, timestamp};
use crate::errors::{AppError, AppResult};
use crate::models::{Project, ProjectFolder};
use crate::worktrees::resolved;

impl Database {
    /// The project whose folder is one of `folders`, which have no links.
    pub fn project_in(&self, folders: &[PathBuf]) -> AppResult<Option<Project>> {
        let projects = self.list_projects()?;
        Ok(projects.into_iter().find(|project| {
            let root = project.root_path.as_deref();
            root.is_some_and(|root| folders.contains(&resolved(Path::new(root))))
        }))
    }

    /// Gives the first of `folders`, the checkouts of a repository without links, to `project`, or to
    /// a new one with the folder's name. The threads without a project whose folder is one of them
    /// are its own from then on.
    pub fn take_folder(
        &self,
        project: Option<&str>,
        folders: &[PathBuf],
    ) -> AppResult<ProjectFolder> {
        let root = folders.first().and_then(|root| root.to_str());
        let root = root.ok_or_else(|| AppError::new("validation", "Invalid folder"))?;
        if let Some(existing) = self.project_in(folders)? {
            return Ok(ProjectFolder::Existing(existing));
        }
        let mut connection = self.connect()?;
        // The disk is looked at before the lock.
        let theirs = folders_without_project(&connection)?
            .into_iter()
            .filter(|folder| folders.contains(&resolved(Path::new(folder))));
        let theirs: Vec<String> = theirs.collect();
        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(sql_error)?;
        // Added meanwhile.
        let existing = transaction
            .query_row("SELECT * FROM projects WHERE root_path = ?1", [root], project_row)
            .optional()
            .map_err(sql_error)?;
        if let Some(existing) = existing {
            return Ok(ProjectFolder::Existing(existing));
        }
        let now = timestamp();
        let id = match project {
            Some(id) => {
                let changed = transaction
                    .execute(
                        "UPDATE projects SET root_path = ?2, updated_at = ?3 \
                         WHERE id = ?1 AND root_path IS NULL",
                        params![id, root, now],
                    )
                    .map_err(sql_error)?;
                if changed == 0 {
                    return Err(not_found("Project without a folder"));
                }
                id.to_owned()
            }
            None => {
                let id = Uuid::new_v4().to_string();
                let name = folders[0].file_name().and_then(|name| name.to_str());
                transaction
                    .execute(
                        "INSERT INTO projects (id, name, created_at, updated_at, root_path) \
                         VALUES (?1, ?2, ?3, ?3, ?4)",
                        params![id, name.unwrap_or(root), now, root],
                    )
                    .map_err(sql_error)?;
                id
            }
        };
        for folder in &theirs {
            transaction
                .execute(
                    "UPDATE conversations SET project_id = ?1 \
                     WHERE project_id IS NULL AND repository_path = ?2",
                    params![id, folder],
                )
                .map_err(sql_error)?;
        }
        let project = transaction
            .query_row("SELECT * FROM projects WHERE id = ?1", [&id], project_row)
            .map_err(sql_error)?;
        transaction.commit().map_err(sql_error)?;
        Ok(ProjectFolder::Added(project))
    }
}

/// The folders, as stored, of the threads that have one and no project.
fn folders_without_project(connection: &Connection) -> AppResult<Vec<String>> {
    let mut statement = connection
        .prepare(
            "SELECT DISTINCT repository_path FROM conversations \
             WHERE project_id IS NULL AND repository_path IS NOT NULL",
        )
        .map_err(sql_error)?;
    statement
        .query_map([], |row| row.get(0))
        .map_err(sql_error)?
        .collect::<Result<_, _>>()
        .map_err(sql_error)
}
