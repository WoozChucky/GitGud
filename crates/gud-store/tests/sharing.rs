//! Settings that more than one program changes: GitGud, the `gud` command,
//! and versions of both that are older or newer than this one.

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::thread::sleep;
use std::time::{Duration, Instant};

use gud_store::ai::ProviderConfig;
use gud_store::{DamagedFile, EditorProfile, ProfileDraft, Profiles, Settings, DEFAULT_PROFILE, PATIENCE};
use tempfile::tempdir;
use toml::{toml, Table};

fn load(dir: &Path) -> Settings {
    settings(dir, DEFAULT_PROFILE)
}

fn settings(dir: &Path, id: &str) -> Settings {
    Settings::read_from(dir, id, PATIENCE).unwrap().0
}

fn profiles(dir: &Path) -> Profiles {
    Profiles::read_from(dir, PATIENCE).unwrap().0
}

fn on_disk(dir: &Path, file: &str) -> Table {
    toml::from_str(&fs::read_to_string(dir.join(file)).unwrap()).unwrap()
}

/// What GitGud and `gud` did up to 0.1.4, whose settings have the same fields:
/// read everything, change something, write everything.
fn as_before(dir: &Path, change: impl FnOnce(&mut Settings)) {
    let file = dir.join("settings.toml");
    let mut settings: Settings =
        fs::read_to_string(&file).map(|text| toml::from_str(&text).unwrap()).unwrap_or_default();
    change(&mut settings);
    fs::write(&file, toml::to_string_pretty(&settings).unwrap()).unwrap();
}

#[test]
fn an_older_program_and_this_one_lose_nothing_of_each_other() {
    let dir = tempdir().unwrap();
    let mut running = load(dir.path()); // reads once, like GitGud, and stays open
    for n in 0..200 {
        as_before(dir.path(), |s| {
            s.add_root(format!("/root{n}").into());
            s.jira.email = (n % 2 == 0).then(|| format!("{n}@x.invalid"));
        });
        running
            .change_in(dir.path(), |s| {
                s.add_favorite(format!("/favorite{n}").into());
                s.trello.api_key = Some(n.to_string());
            })
            .unwrap();
        let now = load(dir.path());
        assert_eq!((now.repo_roots.len(), now.favorite_repos.len()), (n + 1, n + 1));
        assert_eq!(now.jira.email.is_some(), n % 2 == 0, "a cleared field came back");
        assert_eq!(now.trello.api_key, Some(n.to_string()));
        assert_eq!(running.repo_roots, now.repo_roots, "this program does not know it");
    }
}

#[test]
fn what_a_newer_version_wrote_stays() {
    let dir = tempdir().unwrap();
    let newer = r#"
        future = "kept"
        favorite_repos = ["/a"]
        [jira]
        site_url = "https://x.invalid"
        future = 1
        [ui]
        locale = "es"
        [ui.future]
        deep = true
        [ai]
        user_instructions = ""
        [[ai.providers]]
        name = "one"
        base_url = "http://one"
        models = []
        future = "of one"
        [[ai.providers]]
        name = "two"
        base_url = "http://two"
        models = []
        future = "of two"
    "#;
    fs::write(dir.path().join("settings.toml"), newer).unwrap();
    load(dir.path())
        .change_in(dir.path(), |s| {
            s.jira.site_url = None;
            s.ui.locale = Some("en".into());
            s.ai.remove_provider("one");
            s.ai.upsert_provider(ProviderConfig {
                name: "two".into(),
                base_url: "http://new".into(),
                models: vec!["m".into()],
                default_model: None,
            });
            s.ai.upsert_provider(ProviderConfig {
                name: "three".into(),
                base_url: "http://three".into(),
                models: vec![],
                default_model: None,
            });
        })
        .unwrap();
    let now = on_disk(dir.path(), "settings.toml");
    assert_eq!(now["future"].as_str(), Some("kept"));
    assert_eq!(now["jira"].as_table(), Some(&toml! { future = 1 }));
    assert_eq!(now["ui"]["future"]["deep"].as_bool(), Some(true));
    assert_eq!(now["ui"]["locale"].as_str(), Some("en"));
    let providers = now["ai"]["providers"].as_array().unwrap();
    let two = toml! {
        name = "two"
        base_url = "http://new"
        models = ["m"]
        future = "of two"
    };
    let three = toml! {
        name = "three"
        base_url = "http://three"
        models = []
    };
    assert_eq!(providers, &[two.into(), three.into()]);
}

#[test]
fn profiles_are_shared_the_same_way() {
    let dir = tempdir().unwrap();
    let draft = |name: &str| ProfileDraft { name: name.into(), ..ProfileDraft::default() };
    let (mut one, mut two) = (profiles(dir.path()), profiles(dir.path()));
    one.change_in(dir.path(), |list| list.create(dir.path(), draft("One"))).unwrap();
    let (id, _) = two.change_in(dir.path(), |list| list.create(dir.path(), draft("Two"))).unwrap();
    two.change_in(dir.path(), |list| list.activate(&id)).unwrap();
    let ids = |list: &Profiles| list.profiles.iter().map(|p| p.id.clone()).collect::<Vec<_>>();
    assert_eq!(ids(&profiles(dir.path())), ["default", "one", "two"]);

    let mut file = on_disk(dir.path(), "profiles.toml");
    file["profiles"][1].as_table_mut().unwrap().insert("future".into(), 1.into());
    fs::write(dir.path().join("profiles.toml"), file.to_string()).unwrap();
    // The one a program shows is its own business.
    one.change_in(dir.path(), |list| list.update("one", draft("Uno"))).unwrap();
    assert_eq!((one.active.as_str(), ids(&one)), ("default", ids(&two)));
    let uno = on_disk(dir.path(), "profiles.toml")["profiles"][1].clone();
    assert_eq!((uno["name"].as_str(), uno["future"].as_integer()), (Some("Uno"), Some(1)));

    // What is refused changes nothing.
    let before = fs::read(dir.path().join("profiles.toml")).unwrap();
    one.change_in(dir.path(), |list| {
        list.profiles.clear();
        list.activate("nobody")
    })
    .unwrap_err();
    assert_eq!(ids(&one), ids(&two));
    assert_eq!(fs::read(dir.path().join("profiles.toml")).unwrap(), before);
}

/// Somebody explains to themselves what is set, and why.
#[test]
fn comments_stay_in_the_file() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("settings.toml");
    let text = r#"# Everything of mine
discover_depth = 7 # deep enough

# Not too often
[ui.sync]
minutes = 5     # was 1

[ui]
locale = "es" # not auto
future = { deep = true }

[ui.confirm]
# never again
amend = false

[jira]
site_url = "https://x.invalid"
"#;
    fs::write(&file, text).unwrap();
    let mut settings = load(dir.path());
    settings
        .change_in(dir.path(), |s| {
            s.ui.sync.minutes = 30;
            s.ui.locale = None;
            s.ui.display.graph_avatars = false;
            s.jira.site_url = None;
            s.jira.email = Some("me@x.invalid".into());
        })
        .unwrap();
    let after = fs::read_to_string(&file).unwrap();
    for kept in [
        "# Everything of mine\ndiscover_depth = 7 # deep enough\n",
        "# Not too often\n[ui.sync]\nminutes = 30     # was 1\n",
        "future = { deep = true }\n",
        "# never again\namend = false\n",
        "email = \"me@x.invalid\"\n",
    ] {
        assert!(after.contains(kept), "{kept} is not in {after}");
    }
    assert!(!after.contains("locale") && !after.contains("site_url"), "{after}");
    // All of it is read as it was meant, and a change of nothing changes nothing.
    let now = load(dir.path());
    assert_eq!((now.ui.sync.minutes, now.ui.display.graph_avatars), (30, false));
    settings.change_in(dir.path(), |_| ()).unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), after);

    // An older GitGud finds what it knows, and writes all of it anew.
    as_before(dir.path(), |s| {
        assert_eq!((s.ui.sync.minutes, s.discover_depth), (30, 7));
        s.ui.sync.minutes = 5;
    });
    settings.change_in(dir.path(), |s| s.discover_depth = 8).unwrap();
    assert_eq!((settings.ui.sync.minutes, load(dir.path()).ui.sync.minutes), (5, 5));
    fs::write(&file, &after).unwrap();

    // Lists of tables, too.
    let provider = |name: &str| ProviderConfig {
        name: name.into(),
        base_url: "http://x".into(),
        models: vec!["m".into()],
        default_model: None,
    };
    for name in ["one", "two"] {
        settings.change_in(dir.path(), |s| s.ai.upsert_provider(provider(name))).unwrap();
    }
    settings.change_in(dir.path(), |s| s.ai.remove_provider("one")).unwrap();
    assert_eq!(load(dir.path()).ai.providers, [provider("two")]);
    assert!(fs::read_to_string(&file).unwrap().contains("# never again\n"));
}

/// An interface knows what the preferences were when it was opened.
#[test]
fn only_what_an_interface_changed_is_changed() {
    let before = load(tempdir().unwrap().path()).ui;
    let (mut disk, mut after) = (before.clone(), before.clone());
    disk.locale = Some("es".into());
    disk.sync.minutes = 30;
    disk.confirm.amend = false;
    disk.terminal_shell = Some("theirs".into());
    after.confirm.default_branch_commit = true;
    after.terminal_shell = Some("ours".into());
    after.editor_profiles = vec![EditorProfile { name: "Vim".into(), program: "vim".into() }];
    let now = disk.with_changes(&before, &after).unwrap();
    assert_eq!((now.locale.as_deref(), now.sync.minutes), (Some("es"), 30));
    assert!(!now.confirm.amend && now.confirm.default_branch_commit);
    assert_eq!(now.terminal_shell.as_deref(), Some("ours"), "the last one counts");
    assert_eq!(now.editor_profiles.len(), 1);
    // Also what is taken away.
    let gone = now.with_changes(&now, &before).unwrap();
    assert_eq!((gone.locale, gone.editor_profiles.len()), (None, 0));
}

/// Somebody edits the file by hand while GitGud runs.
#[test]
fn a_file_damaged_meanwhile_does_not_reset_a_running_program() {
    let dir = tempdir().unwrap();
    let mut running = load(dir.path());
    running.change_in(dir.path(), |s| s.add_favorite("/a".into())).unwrap();
    // Cut off, and not even text. Neither copy takes the place of the other.
    let damaged = [("/b", &b"favorite_repos = [oops"[..], ".broken"), ("/c", b"# \xE9\n", ".broken-2")];
    for (n, (favorite, content, copy)) in damaged.into_iter().enumerate() {
        fs::write(dir.path().join("settings.toml"), content).unwrap();
        let told = running.change_in(dir.path(), |s| s.add_favorite(favorite.into())).unwrap();
        assert_eq!(load(dir.path()).favorite_repos.len(), n + 2);
        let copy = dir.path().join(format!("settings.toml{copy}"));
        assert_eq!(fs::read(&copy).unwrap(), content);
        // Whoever changed it has to know, too.
        assert_eq!(told, Some(DamagedFile { file: dir.path().join("settings.toml"), copy }));
    }
    assert_eq!(load(dir.path()).favorite_repos, ["/c", "/b", "/a"].map(PathBuf::from));

    // What cannot be copied is not replaced.
    fs::write(dir.path().join("settings.toml"), "oops").unwrap();
    fs::create_dir(dir.path().join("settings.toml.broken-3")).unwrap();
    running.change_in(dir.path(), |s| s.add_favorite("/d".into())).unwrap_err();
    assert_eq!(fs::read_to_string(dir.path().join("settings.toml")).unwrap(), "oops");
    assert_eq!(running.favorite_repos.len(), 3);
}

/// GitGud always writes the whole file, so there is nothing to follow in one
/// without content.
#[test]
fn a_file_emptied_meanwhile_does_not_reset_a_running_program() {
    let dir = tempdir().unwrap();
    let mut running = load(dir.path());
    running.change_in(dir.path(), |s| s.add_favorite("/a".into())).unwrap();
    for nothing in ["", "\r\n"] {
        fs::write(dir.path().join("settings.toml"), nothing).unwrap();
        running.change_in(dir.path(), |s| s.add_root("/r".into())).unwrap();
        assert_eq!(load(dir.path()).favorite_repos, [PathBuf::from("/a")]);
    }
}

/// A slip here would send the settings and tokens of one profile to another.
#[test]
fn changes_stay_in_their_profile() {
    let dir = tempdir().unwrap();
    load(dir.path()).change_in(dir.path(), |s| s.add_favorite("/home".into())).unwrap();
    let default = fs::read(dir.path().join("settings.toml")).unwrap();
    let mut work = settings(dir.path(), "work");
    for change in ["/a", "/b"] {
        work.change_in(dir.path(), |s| s.add_favorite(change.into())).unwrap();
        assert_eq!((work.profile.as_str(), work.vault().profile()), ("work", "work"));
    }
    let saved = settings(dir.path(), "work");
    assert_eq!(saved.favorite_repos, [PathBuf::from("/b"), "/a".into()]);
    assert_eq!(fs::read(dir.path().join("settings.toml")).unwrap(), default);
}

/// Opens a file like a program that lets others do only what `share` says.
#[cfg(windows)]
fn hold(file: &Path, share: u32) -> File {
    use std::os::windows::fs::OpenOptionsExt;
    File::options().read(true).share_mode(share).open(file).unwrap()
}

/// Virus scanners and backups do this.
#[cfg(windows)]
#[test]
fn a_file_in_use_for_a_moment_is_waited_for() {
    const READ: u32 = 1;
    let dir = tempdir().unwrap();
    let mut running = load(dir.path());
    running.change_in(dir.path(), |s| s.add_favorite("/a".into())).unwrap();
    for share in [READ, 0] {
        let held = hold(&dir.path().join("settings.toml"), share);
        let other = std::thread::spawn(move || {
            sleep(Duration::from_millis(100));
            drop(held);
        });
        running.change_in(dir.path(), |s| s.add_favorite(format!("/{share}").into())).unwrap();
        other.join().unwrap();
    }
    assert_eq!(load(dir.path()).favorite_repos.len(), 3);
}

/// Nobody knows what writing would replace.
#[cfg(windows)]
#[test]
fn a_file_that_cannot_be_read_is_not_replaced() {
    const DELETE: u32 = 4; // which includes replacing it
    let dir = tempdir().unwrap();
    let file = dir.path().join("settings.toml");
    let mut running = load(dir.path());
    fs::write(&file, "favorite_repos = ['/theirs']").unwrap();
    let held = hold(&file, DELETE);
    running.change_in(dir.path(), |s| s.add_favorite("/a".into())).unwrap_err();
    drop(held);
    assert_eq!(fs::read_to_string(&file).unwrap(), "favorite_repos = ['/theirs']");
    assert!(running.favorite_repos.is_empty());
}

#[test]
fn a_change_that_cannot_be_saved_did_not_happen() {
    let dir = tempdir().unwrap();
    let mut running = load(dir.path());
    fs::create_dir(dir.path().join("settings.toml")).unwrap();
    running.change_in(dir.path(), |s| s.add_favorite("/a".into())).unwrap_err();
    assert!(running.favorite_repos.is_empty());
}

#[test]
fn a_change_waits_for_the_one_before_but_not_for_ever() {
    let dir = tempdir().unwrap();
    let other = File::create(dir.path().join("settings.lock")).unwrap();
    other.lock().unwrap();
    let start = Instant::now();
    let refused = load(dir.path()).change_in(dir.path(), |s| s.add_favorite("/a".into()));
    assert!(refused.is_err() && start.elapsed() < Duration::from_secs(20), "{:?}", start.elapsed());
    assert!(!dir.path().join("settings.toml").exists());

    let folder = dir.path().to_path_buf();
    let waiting =
        std::thread::spawn(move || load(&folder).change_in(&folder, |s| s.add_favorite("/a".into())));
    sleep(Duration::from_millis(100));
    assert!(!waiting.is_finished(), "it did not wait");
    drop(other);
    waiting.join().unwrap().unwrap();
    assert_eq!(load(dir.path()).favorite_repos.len(), 1);
}

const DIR: &str = "GUD_TEST_SHARING_DIR";
const NAME: &str = "GUD_TEST_SHARING_NAME";
const EACH: usize = 100;

/// One of the programs of the test below, which starts it. Starts nothing.
#[test]
#[ignore = "only does something for two_programs_add_favorites_at_the_same_time"]
fn adds_favorites() {
    let (Some(dir), Ok(name)) = (std::env::var_os(DIR).map(PathBuf::from), std::env::var(NAME)) else {
        return;
    };
    let mut settings = load(&dir);
    fs::write(dir.join(format!("{name}.ready")), "").unwrap();
    let start = Instant::now();
    while !dir.join("go").exists() && start.elapsed() < Duration::from_secs(30) {
        sleep(Duration::from_millis(1));
    }
    for n in 0..EACH {
        settings.change_in(&dir, |s| s.add_favorite(format!("/{name}{n}").into())).unwrap();
    }
}

#[test]
fn two_programs_add_favorites_at_the_same_time() {
    struct Program(Child);
    impl Drop for Program {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let dir = tempdir().unwrap();
    let mut programs = ["a", "b"].map(|name| {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command.args(["--exact", "adds_favorites", "--ignored"]);
        Program(command.env(DIR, dir.path()).env(NAME, name).spawn().unwrap())
    });
    let start = Instant::now();
    let in_time = || assert!(start.elapsed() < Duration::from_secs(60), "they take too long");
    while !["a.ready", "b.ready"].iter().all(|file| dir.path().join(file).exists()) {
        in_time();
        sleep(Duration::from_millis(5));
    }
    fs::write(dir.path().join("go"), "").unwrap();
    for program in &mut programs {
        let status = loop {
            if let Some(status) = program.0.try_wait().unwrap() {
                break status;
            }
            in_time();
            sleep(Duration::from_millis(10));
        };
        assert!(status.success());
    }
    assert_eq!(load(dir.path()).favorite_repos.len(), 2 * EACH);
}
