//! HU #48: the images of a message, sent to the fake `claude` and kept with their thread.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use serde_json::{Value, json};
use talo_core::agents::PromptContext;
use talo_core::agents::claude::ClaudeAdapter;
use talo_core::agents::opencode::OpenCodeAdapter;
use talo_core::database::Database;
use talo_core::services::agent::AgentService;
use talo_core::services::images::{Image, MAX_FILE, MAX_SIZE, read_file};
use talo_core::services::persistence;
use tempfile::{TempDir, tempdir};

const PNG: &[u8] = b"\x89PNG\r\n\x1a\none";
const GIF: &[u8] = b"GIF89atwo";

struct Setup {
    service: AgentService,
    bin: TempDir,
    data: TempDir,
    id: String,
}

fn service(bin: &TempDir, data: &TempDir) -> (Database, AgentService) {
    let db = Database::initialize(data.path()).unwrap();
    let program = bin.path().join("claude");
    let claude = ClaudeAdapter::with_program(data.path().join("scratch"), program.into());
    (db.clone(), AgentService::new(db, Arc::new(claude)))
}

async fn setup() -> Setup {
    let (bin, data) = (tempdir().unwrap(), tempdir().unwrap());
    let fake = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fake-claude.sh");
    let program = bin.path().join("claude");
    std::fs::copy(fake, &program).unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    let (db, service) = service(&bin, &data);
    let id = persistence::create_conversation(&db, None, "Chat".into()).unwrap().id;
    Setup {
        service,
        bin,
        data,
        id,
    }
}

fn image(name: &str, bytes: &[u8]) -> Image {
    Image::new(name, bytes.to_vec()).unwrap()
}

impl Setup {
    async fn send(&self, images: Vec<Image>) -> Result<(), String> {
        let context = PromptContext {
            images,
            ..PromptContext::default()
        };
        let text = "mira esto".to_owned();
        self.service
            .send_with_context(self.id.clone(), text, None, Some(context), |_| {})
            .await
            .map(|_| ())
            .map_err(|error| error.to_string())
    }

    /// The last prompt that the agent got.
    fn prompt(&self) -> Value {
        let prompts = std::fs::read_to_string(self.bin.path().join("prompts")).unwrap();
        serde_json::from_str(prompts.lines().last().unwrap()).unwrap()
    }

    fn folder(&self) -> PathBuf {
        self.data.path().join("attachments").join(&self.id)
    }
}

#[tokio::test]
async fn ca7_the_agent_gets_text_and_images_in_one_message_and_they_survive_a_restart() {
    let setup = setup().await;
    setup.send(vec![image("a.PNG", PNG), image("b.gif", GIF)]).await.unwrap();

    let source = |kind: &str, bytes: &[u8]| {
        json!({"type": "image", "source": {
            "type": "base64", "media_type": kind, "data": BASE64_STANDARD.encode(bytes)}})
    };
    assert_eq!(
        setup.prompt()["message"]["content"],
        json!([
            source("image/png", PNG),
            source("image/gif", GIF),
            {"type": "text", "text": "mira esto"}
        ])
    );

    let (_, again) = service(&setup.bin, &setup.data);
    let thread = again.thread(setup.id.clone()).await.unwrap();
    assert_eq!(thread.images.len(), 1);
    let files = &thread.images[&thread.messages[0].id];
    let read: Vec<_> = files.iter().map(|file| std::fs::read(file).unwrap()).collect();
    assert_eq!(read, [PNG, GIF]);
}

#[tokio::test]
async fn a_message_without_images_is_sent_as_before() {
    let setup = setup().await;
    setup.send(Vec::new()).await.unwrap();
    assert_eq!(setup.prompt()["message"]["content"], json!("mira esto"));
    assert!(!setup.data.path().join("attachments").exists());
}

#[tokio::test]
async fn the_images_go_with_their_thread() {
    let setup = setup().await;
    setup.send(vec![image("a.png", PNG)]).await.unwrap();
    assert!(setup.folder().exists());
    setup.service.delete_conversation(setup.id.clone()).await.unwrap();
    assert!(!setup.folder().exists());
}

#[tokio::test]
async fn ca6_eleven_images_are_not_sent_nor_saved() {
    let setup = setup().await;
    let error = setup.send(vec![image("a.png", PNG); 11]).await.unwrap_err();
    assert_eq!(error, "You can attach up to 10 images.");
    let thread = setup.service.thread(setup.id.clone()).await.unwrap();
    assert!(thread.messages.is_empty() && thread.images.is_empty());
    assert!(!setup.folder().exists());
}

#[tokio::test]
async fn images_that_cannot_be_saved_leave_no_message() {
    let setup = setup().await;
    std::fs::write(setup.data.path().join("attachments"), "in the way").unwrap();
    let error = setup.send(vec![image("a.png", PNG)]).await.unwrap_err();
    assert!(error.starts_with("Could not save the images: "), "{error}");
    let thread = setup.service.thread(setup.id.clone()).await.unwrap();
    assert!(thread.messages.is_empty());
}

#[test]
fn ca6_only_the_four_formats_up_to_5_mb() {
    let error = |name: &str, bytes: Vec<u8>| Image::new(name, bytes).unwrap_err().to_string();
    let only = "Only PNG, JPEG, GIF and WebP images can be attached.";
    assert_eq!(error("video.mp4", PNG.to_vec()), only);
    assert_eq!(error("no-extension", PNG.to_vec()), only);
    assert_eq!(error("a.png", GIF.to_vec()), only);

    let mut large = PNG.to_vec();
    large.resize(MAX_SIZE, 0);
    assert!(Image::new("grande.png", large.clone()).is_ok());
    large.push(0);
    assert_eq!(error("grande.png", large.clone()), "grande.png is larger than 5 MB.");

    let dir = tempdir().unwrap();
    let path = dir.path().join("grande.png");
    std::fs::write(&path, &large).unwrap();
    // Whoever reads it makes it smaller.
    assert_eq!(read_file(&path).unwrap(), ("grande.png".to_owned(), large.clone()));
    large.resize(MAX_FILE + 1, 0);
    std::fs::write(&path, large).unwrap();
    let read = read_file(&path).unwrap_err().to_string();
    assert_eq!(read, "grande.png is larger than 50 MB.");
    let gone = read_file(&dir.path().join("gone.png")).unwrap_err();
    assert_eq!(gone.to_string(), "Could not read gone.png.");
}

#[test]
fn ca8_the_service_says_which_agents_take_images() {
    let data = tempdir().unwrap();
    let db = Database::initialize(data.path()).unwrap();
    let claude = Arc::new(ClaudeAdapter::new(data.path().join("scratch")));
    let opencode = Arc::new(OpenCodeAdapter::new(data.path().to_path_buf()).unwrap());
    let service = AgentService::with_agents(db, claude, vec![opencode]);
    assert!(service.takes_images(None));
    assert!(!service.takes_images(Some("opencode")));
}
