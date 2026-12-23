//! How long a run may stay silent is up to each agent: OpenCode fails, Claude waits (HU #25).

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use futures_util::stream;
use talo_core::agents::claude::ClaudeAdapter;
use talo_core::agents::opencode::OpenCodeAdapter;
use talo_core::agents::{
    AgentAdapter, AgentInfo, AgentModel, AgentModelChoice, AgentSkill, EventStream,
    PromptAttachments, RunLimits,
};
use talo_core::database::Database;
use talo_core::errors::AppResult;
use talo_core::models::MessageStatus;
use talo_core::services::agent::AgentService;
use talo_core::services::persistence;
use tempfile::tempdir;

/// Takes the message and never says anything again.
struct Silent(Option<RunLimits>);

#[async_trait]
impl AgentAdapter for Silent {
    fn provider(&self) -> &'static str {
        "silent"
    }
    fn name(&self) -> &'static str {
        "Silent"
    }
    fn limits(&self) -> Option<RunLimits> {
        self.0
    }
    async fn info(&self) -> AppResult<AgentInfo> {
        unimplemented!()
    }
    async fn ensure_available(&self) -> AppResult<()> {
        Ok(())
    }
    async fn models(&self) -> AppResult<Vec<AgentModel>> {
        Ok(Vec::new())
    }
    async fn skills(&self, _: Option<&str>) -> AppResult<Vec<AgentSkill>> {
        Ok(Vec::new())
    }
    async fn files(&self, _: &str, _: &str) -> AppResult<Vec<String>> {
        Ok(Vec::new())
    }
    async fn create_session(&self, _: &str) -> AppResult<String> {
        Ok("session".into())
    }
    async fn get_session(&self, id: &str) -> AppResult<String> {
        Ok(id.into())
    }
    async fn send_message(&self, _: &str, _: &str, _: Option<&AgentModelChoice>) -> AppResult<()> {
        Ok(())
    }
    async fn send_with_attachments(
        &self,
        _: &str,
        _: &str,
        _: Option<&AgentModelChoice>,
        _: &PromptAttachments,
    ) -> AppResult<()> {
        Ok(())
    }
    async fn cancel(&self, _: &str) -> AppResult<()> {
        Ok(())
    }
    async fn events(&self) -> AppResult<EventStream> {
        Ok(Box::pin(stream::pending()))
    }
    async fn shutdown(&self) -> AppResult<()> {
        Ok(())
    }
}

#[tokio::test]
async fn a_silent_agent_fails_at_its_own_limit() {
    let short = Duration::from_millis(50);
    let long = Duration::from_secs(60);
    for (limits, reason) in [
        (
            RunLimits {
                silence: short,
                total: long,
            },
            "Silent stopped sending events",
        ),
        (
            RunLimits {
                silence: long,
                total: short,
            },
            "Silent run timed out",
        ),
    ] {
        let data = tempdir().unwrap();
        let db = Database::initialize(data.path()).unwrap();
        let service = AgentService::new(db.clone(), Arc::new(Silent(Some(limits))));
        let chat = persistence::create_conversation(&db, None, "Chat".into()).unwrap();
        service.create_session(chat.id.clone()).await.unwrap();

        let error = service
            .send(chat.id.clone(), "hello".into(), None, |_| {})
            .await
            .unwrap_err();

        assert_eq!((error.kind, error.message.as_str()), ("timeout", reason));
        let last = db.list_messages(&chat.id).unwrap().pop().unwrap();
        assert_eq!(last.status, MessageStatus::Failed);
    }
}

#[tokio::test]
async fn only_opencode_has_limits() {
    let opencode = OpenCodeAdapter::with_endpoint("scratch".into(), "http://127.0.0.1:1".into())
        .unwrap()
        .limits()
        .unwrap();
    assert_eq!(opencode.silence, Duration::from_secs(120));
    assert_eq!(opencode.total, Duration::from_secs(600));
    assert!(ClaudeAdapter::new("scratch".into()).limits().is_none());
}
