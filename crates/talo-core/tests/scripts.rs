//! S11: the commands of a project, and the branch of the threads of a folder.

use std::process::Command;

use talo_core::Core;
use tempfile::tempdir;

#[tokio::test]
async fn s11_a_project_keeps_its_scripts_in_order_until_it_is_removed() {
    let data = tempdir().unwrap();
    let core = Core::initialize(data.path().to_owned()).unwrap();
    let project = core.create_project("api".into(), None).await.unwrap().id;
    let other = core.create_project("web".into(), None).await.unwrap().id;
    for (name, command) in [(" Test ", "cargo test\n"), ("Run", "cargo run")] {
        core.add_project_script(project.clone(), name.into(), command.into()).await.unwrap();
    }
    let core = Core::initialize(data.path().to_owned()).unwrap();
    let list = async |project: &String| {
        let scripts = core.project_scripts(project.clone()).await.unwrap();
        scripts.into_iter().map(|it| (it.name, it.command)).collect::<Vec<_>>()
    };
    let pair = |name: &str, command: &str| (name.to_owned(), command.to_owned());
    assert_eq!(list(&project).await, [pair("Test", "cargo test"), pair("Run", "cargo run")]);
    assert!(list(&other).await.is_empty());

    let test = core.project_scripts(project.clone()).await.unwrap()[0].id.clone();
    core.change_project_script(test.clone(), "Check".into(), "cargo check".into()).await.unwrap();
    assert_eq!(list(&project).await[0], pair("Check", "cargo check"));
    for (name, command) in [(" ", "ls"), ("List", " ")] {
        let change = core.change_project_script(test.clone(), name.into(), command.into()).await;
        assert_eq!(change.unwrap_err().kind, "validation");
        let add = core.add_project_script(project.clone(), name.into(), command.into()).await;
        assert_eq!(add.unwrap_err().kind, "validation");
    }

    core.delete_project_script(test.clone()).await.unwrap();
    core.delete_project_script(test.clone()).await.unwrap();
    assert_eq!(list(&project).await, [pair("Run", "cargo run")]);
    let gone = core.change_project_script(test, "a".into(), "b".into()).await.unwrap_err();
    assert_eq!(gone.kind, "not_found");
    core.delete_project(project.clone()).await.unwrap();
    assert!(list(&project).await.is_empty());
}

#[tokio::test]
async fn s11_the_threads_of_a_folder_are_on_its_branch() {
    let (data, repo) = (tempdir().unwrap(), tempdir().unwrap());
    let init = Command::new("git").args(["init", "-q", "-b", "main"]).current_dir(&repo).status();
    assert!(init.unwrap().success());
    let core = Core::initialize(data.path().to_owned()).unwrap();
    let folder = repo.path().to_str().unwrap().to_owned();
    let new = core.create_conversation(None, "One".into(), Some(folder)).await.unwrap();
    let loose = core.create_conversation(None, "Loose".into(), None).await.unwrap();
    let folder = new.repository_path.clone().unwrap();
    core.move_to_branch(folder, "fix".into()).await.unwrap();
    let moved = core.get_conversation(new.id).await.unwrap();
    assert_eq!(moved.branch.as_deref(), Some("fix"));
    assert_eq!(moved.updated_at, new.updated_at);
    assert_eq!(core.get_conversation(loose.id).await.unwrap().branch, None);
}
