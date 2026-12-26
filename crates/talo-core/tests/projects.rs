//! HU #38: projects are folders of git repositories, through `Core`, with real repositories.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use rusqlite::Connection;
use talo_core::Core;
use talo_core::models::{NewConversation, Project, ProjectFolder};
use talo_core::worktrees::{Head, NOT_A_REPOSITORY, worktrees, worktrees_within};
use tempfile::{TempDir, tempdir};

fn git(folder: &Path, args: &[&str]) {
    let output = Command::new("git")
        .args(["-c", "user.name=Talo", "-c", "user.email=talo@example.com"])
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "protocol.file.allow=always",
        ])
        .args(args)
        .current_dir(folder)
        .output()
        .unwrap();
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "git {args:?}: {error}");
}

/// A repository on `main`, with one commit, in the new folder `path`.
fn repository(path: &Path) {
    fs::create_dir_all(path).unwrap();
    git(path, &["init", "-q", "-b", "main"]);
    git(path, &["commit", "-q", "--allow-empty", "-m", "first"]);
}

/// The folder of the issue's example, without links, and an app's data in it.
struct Place {
    _dir: TempDir,
    root: PathBuf,
    core: Core,
}

fn place() -> Place {
    let dir = tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    repository(&root.join("dev/api"));
    let docs = root.join("dev/api.worktrees/docs");
    let docs = docs.to_str().unwrap();
    git(
        &root.join("dev/api"),
        &["worktree", "add", "-q", docs, "-b", "docs"],
    );
    fs::create_dir(root.join("dev/api/src")).unwrap();
    let core = Core::initialize(root.join("data")).unwrap();
    Place {
        _dir: dir,
        root,
        core,
    }
}

impl Place {
    async fn add(&self, folder: &str) -> ProjectFolder {
        self.core.add_project(self.root.join(folder)).await.unwrap()
    }

    /// A thread with its folder as it is stored, whatever is there.
    fn thread(&self, project: Option<&str>, title: &str, folder: Option<&Path>) -> String {
        let folder = folder.map(|folder| folder.to_str().unwrap());
        let db = self.core.database();
        let thread = db.create_conversation_with_repository(project, title, folder, None);
        thread.unwrap().id
    }

    async fn titles(&self, project: Option<&str>) -> Vec<String> {
        let threads = self.core.list_conversations(None).await.unwrap();
        let theirs = threads
            .into_iter()
            .filter(|it| it.project_id.as_deref() == project);
        theirs.map(|thread| thread.title).collect()
    }
}

fn added(folder: ProjectFolder) -> Project {
    match folder {
        ProjectFolder::Added(project) => project,
        ProjectFolder::Existing(project) => panic!("it was there: {project:?}"),
    }
}

fn existing(folder: ProjectFolder) -> Project {
    match folder {
        ProjectFolder::Existing(project) => project,
        ProjectFolder::Added(project) => panic!("it was added: {project:?}"),
    }
}

#[tokio::test]
async fn ca1_the_project_is_the_main_checkout_whatever_folder_of_it_is_chosen() {
    for chosen in ["dev/api", "dev/api/src", "dev/api.worktrees/docs"] {
        let place = place();
        let project = added(place.add(chosen).await);
        assert_eq!(project.name, "api", "{chosen}");
        let root = place.root.join("dev/api");
        assert_eq!(project.root_path.as_deref(), root.to_str(), "{chosen}");
        // After a restart too.
        let core = Core::initialize(place.root.join("data")).unwrap();
        let listed = core.list_projects().await.unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(
            (&listed[0].id, &listed[0].root_path),
            (&project.id, &project.root_path)
        );
    }
}

#[tokio::test]
async fn ca1_a_submodule_is_its_own_project_and_a_bare_repository_uses_a_checkout() {
    let place = place();
    repository(&place.root.join("dev/lib"));
    let lib = place.root.join("dev/lib");
    let api = place.root.join("dev/api");
    git(
        &api,
        &["submodule", "add", "-q", lib.to_str().unwrap(), "lib"],
    );
    let project = added(place.add("dev/api/lib").await);
    assert_eq!(project.root_path.as_deref(), api.join("lib").to_str());

    git(
        &place.root,
        &[
            "clone",
            "-q",
            "--bare",
            api.to_str().unwrap(),
            "dev/web.git",
        ],
    );
    let bare = place.root.join("dev/web.git");
    let main = place.root.join("dev/web");
    git(
        &bare,
        &["worktree", "add", "-q", main.to_str().unwrap(), "main"],
    );
    assert_eq!(
        added(place.add("dev/web").await).root_path.as_deref(),
        main.to_str()
    );
}

/// Git says where the data of a submodule is, and not its main checkout.
#[tokio::test]
async fn ca1_a_submodule_added_by_another_worktree_is_its_main_checkout() {
    let place = place();
    repository(&place.root.join("dev/lib"));
    let lib = place.root.join("dev/lib");
    let api = place.root.join("dev/api");
    git(
        &api,
        &["submodule", "add", "-q", lib.to_str().unwrap(), "lib"],
    );
    let fix = place.root.join("dev/lib-fix");
    git(
        &api.join("lib"),
        &["worktree", "add", "-q", fix.to_str().unwrap(), "-b", "fix"],
    );

    let project = added(place.add("dev/lib-fix").await);
    assert_eq!(project.root_path.as_deref(), api.join("lib").to_str());
    assert_eq!(existing(place.add("dev/api/lib").await).id, project.id);

    let paths = async || -> Vec<_> {
        let listed = talo_core::worktrees::worktrees(&fix).await.unwrap();
        let there = listed.into_iter().filter(|worktree| worktree.exists);
        there.map(|worktree| worktree.path).collect()
    };
    assert_eq!(paths().await, [api.join("lib"), fix.clone()]);
    // It writes that elsewhere after this.
    git(&api.join("lib"), &["sparse-checkout", "set", "src"]);
    assert_eq!(paths().await, [api.join("lib"), fix.clone()]);
    // Without that checkout, the other one is what there is.
    fs::remove_dir_all(api.join("lib")).unwrap();
    assert_eq!(paths().await, vec![fix.clone()]);
}

#[tokio::test]
async fn ca2_only_a_repository_and_only_once() {
    let place = place();
    fs::create_dir(place.root.join("Downloads")).unwrap();
    let refused = place.core.add_project(place.root.join("Downloads")).await;
    assert_eq!(refused.unwrap_err().kind, NOT_A_REPOSITORY);
    assert!(place.core.list_projects().await.unwrap().is_empty());

    let project = added(place.add("dev/api").await);
    std::os::unix::fs::symlink(place.root.join("dev"), place.root.join("link")).unwrap();
    for again in [
        "dev/api",
        "dev/api/src",
        "dev/api.worktrees/docs",
        "link/api",
    ] {
        assert_eq!(existing(place.add(again).await).id, project.id, "{again}");
    }
    assert_eq!(place.core.list_projects().await.unwrap().len(), 1);
}

#[tokio::test]
async fn ca3_it_takes_the_threads_of_its_checkouts_by_their_folder_alone() {
    let place = place();
    let root = &place.root;
    let old = place.core.create_project("old".into(), None).await.unwrap();
    repository(&root.join("work/api"));
    std::os::unix::fs::symlink(root.join("dev"), root.join("link")).unwrap();
    place.thread(None, "Fix login", Some(&root.join("dev/api")));
    place.thread(None, "Docs", Some(&root.join("dev/api.worktrees/docs")));
    place.thread(None, "Linked", Some(&root.join("link/api")));
    place.thread(None, "api notes", Some(&root.join("work/api")));
    place.thread(None, "Inside", Some(&root.join("dev/api/src")));
    place.thread(None, "api", None);
    let moved = place.thread(Some(&old.id), "Taken", Some(&root.join("dev/api")));
    let before = place.core.list_conversations(None).await.unwrap();

    let project = added(place.add("dev/api/src").await);

    assert_eq!(
        place.titles(Some(&project.id)).await,
        ["Fix login", "Docs", "Linked"]
    );
    assert_eq!(place.titles(None).await, ["api notes", "Inside", "api"]);
    assert_eq!(place.titles(Some(&old.id)).await, ["Taken"]);
    let taken = place.core.get_conversation(moved).await.unwrap();
    assert_eq!(taken.project_id, Some(old.id));
    // It is not activity.
    let after = place.core.list_conversations(None).await.unwrap();
    let times = |threads: &[talo_core::models::Conversation]| -> Vec<String> {
        threads
            .iter()
            .map(|thread| thread.updated_at.clone())
            .collect()
    };
    assert_eq!(times(&after), times(&before));
}

#[tokio::test]
async fn ca3_a_checkout_deleted_by_hand_still_counts_while_git_lists_it() {
    let place = place();
    let docs = place.root.join("dev/api.worktrees/docs");
    place.thread(None, "Docs", Some(&docs));
    fs::remove_dir_all(&docs).unwrap();
    let project = added(place.add("dev/api").await);
    assert_eq!(place.titles(Some(&project.id)).await, ["Docs"]);
}

#[tokio::test]
async fn ca4_an_old_project_gets_the_folder_that_is_chosen_and_nothing_else_changes() {
    let place = place();
    let old = place
        .core
        .create_project("My API".into(), None)
        .await
        .unwrap();
    assert_eq!(old.root_path, None);
    place.thread(Some(&old.id), "Old one", None);
    place.thread(None, "Fix login", Some(&place.root.join("dev/api")));
    let choose = |folder: &str| {
        let folder = place.root.join(folder);
        place.core.choose_project_folder(old.id.clone(), folder)
    };
    fs::create_dir(place.root.join("Downloads")).unwrap();
    assert_eq!(
        choose("Downloads").await.unwrap_err().kind,
        NOT_A_REPOSITORY
    );

    let chosen = added(choose("dev/api/src").await.unwrap());
    assert_eq!((&chosen.id, chosen.name.as_str()), (&old.id, "My API"));
    assert_eq!(
        chosen.root_path.as_deref(),
        place.root.join("dev/api").to_str()
    );
    assert_eq!(place.titles(Some(&old.id)).await, ["Old one", "Fix login"]);

    // The folder of another one is not taken, and one that has a folder keeps it.
    let other = place
        .core
        .create_project("other".into(), None)
        .await
        .unwrap();
    let folder = place.root.join("dev/api");
    let again = place
        .core
        .choose_project_folder(other.id.clone(), folder)
        .await;
    assert_eq!(existing(again.unwrap()).id, old.id);
    assert_eq!(
        place.core.get_project(other.id).await.unwrap().root_path,
        None
    );
    repository(&place.root.join("work/api"));
    assert!(choose("work/api").await.is_err());
}

#[tokio::test]
async fn ca7_a_removed_project_leaves_its_folder_and_its_threads() {
    let place = place();
    let project = added(place.add("dev/api").await);
    let new = NewConversation {
        project_id: Some(project.id.clone()),
        title: "Fix login".into(),
        repository_path: project.root_path.clone(),
        ..NewConversation::default()
    };
    let thread = place.core.create(new).await.unwrap();
    place.core.delete_project(project.id).await.unwrap();

    assert!(place.core.list_projects().await.unwrap().is_empty());
    let kept = place.core.get_conversation(thread.id).await.unwrap();
    assert_eq!(
        (kept.project_id, &kept.repository_path),
        (None, &project.root_path)
    );
    assert!(place.root.join("dev/api/.git").is_dir());
}

#[tokio::test]
async fn the_project_of_a_folder_is_that_of_its_repository() {
    let place = place();
    let docs = place.root.join("dev/api.worktrees/docs");
    assert!(place.core.project_of(docs.clone()).await.unwrap().is_none());
    let project = added(place.add("dev/api").await);
    let found = place.core.project_of(docs).await.unwrap();
    assert_eq!(found.map(|found| found.id), Some(project.id));
}

#[tokio::test]
async fn the_worktrees_as_git_lists_them_with_the_main_one_first() {
    let place = place();
    let api = place.root.join("dev/api");
    let spaces = place.root.join("dev/a worktree");
    git(
        &api,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            spaces.to_str().unwrap(),
        ],
    );
    let found = worktrees(&place.root.join("dev/api.worktrees/docs"))
        .await
        .unwrap();
    assert_eq!(found[0].path, api);
    assert_eq!(found[0].head, Head::Branch("main".into()));
    let detached = found
        .iter()
        .find(|worktree| worktree.path == spaces)
        .unwrap();
    assert!(matches!(&detached.head, Head::Detached(commit) if commit.len() == 7));
    assert_eq!(found.len(), 3);
}

#[tokio::test]
async fn git_has_a_time_limit() {
    let place = place();
    let limit = Duration::from_nanos(1);
    let error = worktrees_within(&place.root.join("dev/api"), limit).await;
    assert!(
        error
            .unwrap_err()
            .message
            .starts_with("Git did not answer in")
    );
}

/// The schema of the version before this one.
const VERSION_11: [&str; 11] = [
    include_str!("../src/database/migrations/001_core.sql"),
    include_str!("../src/database/migrations/002_external_sessions.sql"),
    include_str!("../src/database/migrations/003_message_streaming_order.sql"),
    include_str!("../src/database/migrations/004_conversation_model.sql"),
    include_str!("../src/database/migrations/005_conversation_branch.sql"),
    include_str!("../src/database/migrations/006_seen_results.sql"),
    include_str!("../src/database/migrations/007_organized_threads.sql"),
    include_str!("../src/database/migrations/008_saved_turns.sql"),
    include_str!("../src/database/migrations/009_chosen_model.sql"),
    include_str!("../src/database/migrations/010_permission_level.sql"),
    include_str!("../src/database/migrations/011_reply_model.sql"),
];

/// A database of version 11 in `folder`, with threads, and all it has.
fn version_11(folder: &Path) -> (Connection, Vec<String>) {
    let connection = Connection::open(folder.join("talo.db")).unwrap();
    for migration in VERSION_11 {
        connection.execute_batch(migration).unwrap();
    }
    connection
        .execute_batch(
            "PRAGMA user_version = 11;
             INSERT INTO projects VALUES ('p', 'Api', 'x', 'a', 'b'), ('q', 'Web', NULL, 'b', 'b');
             INSERT INTO conversations (id, project_id, title, created_at, updated_at,
                repository_path, branch, seen_sequence, pinned_at) VALUES
               ('one', 'p', 'One', 'a', 'b', '/dev/api', 'main', 2, 'c'),
               ('two', NULL, 'Two', 'a', 'c', '/dev/Web', NULL, 0, NULL);
             INSERT INTO external_sessions VALUES ('s', 'one', 'claude', 'session-1', 'a');
             INSERT INTO messages (id, conversation_id, sequence, role, content, status,
                created_at, updated_at, model_id) VALUES
               ('1', 'one', 1, 'user', 'hi', 'completed', 'a', 'a', NULL),
               ('2', 'one', 2, 'assistant', 'hello', 'completed', 'a', 'a', 'opus');",
        )
        .unwrap();
    let rows = rows(&connection);
    assert_eq!(rows.len(), 7);
    (connection, rows)
}

/// Every row of version 11, column by column.
fn rows(connection: &Connection) -> Vec<String> {
    let mut rows = Vec::new();
    for (table, columns) in [
        ("projects", "id, name, description, created_at, updated_at"),
        (
            "conversations",
            "id, project_id, title, created_at, updated_at, last_provider_id, last_model_id, \
             repository_path, branch, seen_sequence, pinned_at, settled_at, chosen_provider_id, \
             chosen_model_id, chosen_effort, permission_level",
        ),
        ("external_sessions", "*"),
        ("messages", "*"),
    ] {
        let mut statement = connection
            .prepare(&format!("SELECT {columns} FROM {table} ORDER BY id"))
            .unwrap();
        let count = statement.column_count();
        let read = statement.query_map([], |row| {
            let value = |column| Ok(format!("{:?}", row.get_ref(column)?));
            let values: rusqlite::Result<Vec<String>> = (0..count).map(value).collect();
            Ok(format!("{table}: {}", values?.join(", ")))
        });
        rows.extend(read.unwrap().map(Result::unwrap));
    }
    rows
}

#[tokio::test]
async fn ca4_a_version_11_database_keeps_everything_and_its_projects_have_no_folder() {
    let dir = tempdir().unwrap();
    let (connection, before) = version_11(dir.path());
    drop(connection);

    let core = Core::initialize(dir.path().into()).unwrap();

    let projects = core.list_projects().await.unwrap();
    let shown: Vec<_> = projects
        .iter()
        .map(|it| (it.name.as_str(), &it.root_path))
        .collect();
    assert_eq!(shown, [("Api", &None), ("Web", &None)]);
    let connection = Connection::open(dir.path().join("talo.db")).unwrap();
    assert_eq!(rows(&connection), before);
    let version = |row: &rusqlite::Row<'_>| row.get::<_, u32>(0);
    assert_eq!(
        connection
            .query_row("PRAGMA user_version", [], version)
            .unwrap(),
        14
    );
}

#[test]
fn a_migration_that_fails_leaves_the_version_11_database_as_it_was() {
    let dir = tempdir().unwrap();
    let (connection, before) = version_11(dir.path());
    // The second statement of the migration finds its name taken, once the column is there.
    connection
        .execute_batch("CREATE TABLE projects_root_path (x)")
        .unwrap();
    let schema = |connection: &Connection| -> Vec<String> {
        let mut read = connection
            .prepare("SELECT COALESCE(sql, name) FROM sqlite_master ORDER BY name")
            .unwrap();
        let read = read.query_map([], |row| row.get(0)).unwrap();
        read.map(Result::unwrap).collect()
    };
    let schema_before = schema(&connection);
    drop(connection);

    assert!(Core::initialize(dir.path().into()).is_err());

    let connection = Connection::open(dir.path().join("talo.db")).unwrap();
    assert_eq!(rows(&connection), before);
    assert_eq!(schema(&connection), schema_before);
    let version = |row: &rusqlite::Row<'_>| row.get::<_, u32>(0);
    assert_eq!(
        connection
            .query_row("PRAGMA user_version", [], version)
            .unwrap(),
        11
    );
}
