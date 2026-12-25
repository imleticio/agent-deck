//! The issues and pull requests linked to a thread.

use rusqlite::{Connection, TransactionBehavior, params};

use super::{Database, sql_error, timestamp};
use crate::errors::{AppError, AppResult};
use crate::github::GitHubLink;

impl Database {
    /// The links of a thread, in the order they were added.
    pub fn links(&self, conversation_id: &str) -> AppResult<Vec<GitHubLink>> {
        links(&self.connect()?, conversation_id)
    }

    /// Links one more; fails with `duplicate` if it is there.
    pub fn add_link(&self, conversation_id: &str, link: &GitHubLink) -> AppResult<()> {
        let mut connection = self.connect()?;
        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(sql_error)?;
        if links(&transaction, conversation_id)?.iter().any(|there| there.is_same(link)) {
            return Err(AppError::new("duplicate", format!("{} is already linked.", link.name())));
        }
        transaction
            .execute(
                "INSERT INTO thread_links (conversation_id, url, created_at) VALUES (?1, ?2, ?3)",
                params![conversation_id, link.url(), timestamp()],
            )
            .map_err(sql_error)?;
        transaction.commit().map_err(sql_error)
    }

    pub fn remove_link(&self, conversation_id: &str, link: &GitHubLink) -> AppResult<()> {
        self.connect()?
            .execute(
                "DELETE FROM thread_links WHERE conversation_id = ?1 AND url = ?2",
                params![conversation_id, link.url()],
            )
            .map_err(sql_error)?;
        Ok(())
    }
}

fn links(connection: &Connection, conversation_id: &str) -> AppResult<Vec<GitHubLink>> {
    let mut statement = connection
        .prepare(
            "SELECT url FROM thread_links WHERE conversation_id = ?1 ORDER BY created_at, rowid",
        )
        .map_err(sql_error)?;
    let urls: Vec<String> = statement
        .query_map([conversation_id], |row| row.get(0))
        .map_err(sql_error)?
        .collect::<Result<_, _>>()
        .map_err(sql_error)?;
    Ok(urls.iter().filter_map(|url| GitHubLink::parse(url, None).ok()).collect())
}
