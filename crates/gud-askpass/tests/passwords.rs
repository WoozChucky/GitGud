//! Which passwords GitGud remembers: a real git asks a real `gud-askpass` for
//! a server in this file. Secrets stay in memory, and no login or setting of
//! the user's own git is used.

use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gud_app::lifecycle::interface::Interface;
use gud_app::{Core, CoreOptions, Event, EventSink};
use gud_ipc::protocol::PromptKind;
use gud_store::{ProfileDraft, Vault};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};

/// Longer than anything here takes, so that nothing hangs for ever.
const LIMIT: Duration = Duration::from_secs(60);

struct Prompts(UnboundedSender<Event>);

impl EventSink for Prompts {
    fn send(&self, event: Event) {
        let _ = self.0.send(event);
    }
}

/// A server with one empty repository, for whoever knows the password.
#[derive(Clone)]
struct Server {
    address: String,
    /// `name:password`
    login: Arc<Mutex<String>>,
    /// A password that is stored for `ann` while the next wrong one is refused.
    better: Arc<Mutex<Option<String>>>,
}

impl Server {
    async fn start(login: &str) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let server = Self { address, login: Arc::new(Mutex::new(login.into())), better: Arc::default() };
        let this = server.clone();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let server = this.clone();
                tokio::spawn(async move {
                    let mut request = Vec::new();
                    let mut byte = [0];
                    while !request.ends_with(b"\r\n\r\n") && stream.read(&mut byte).await.is_ok_and(|n| n > 0)
                    {
                        request.push(byte[0]);
                    }
                    let request = String::from_utf8_lossy(&request).into_owned();
                    // A proxy is asked for a whole address.
                    let (status, realm, header) = if request.starts_with("GET http://") {
                        ("407 Proxy Authentication Required", "Proxy-Authenticate", "proxy-authorization: ")
                    } else {
                        ("401 Unauthorized", "WWW-Authenticate", "authorization: ")
                    };
                    let given = request.lines().find_map(|line| {
                        line.to_lowercase().starts_with(header).then(|| line[header.len()..].to_string())
                    });
                    let known = format!("Basic {}", base64(server.login.lock().unwrap().as_bytes()));
                    if given.as_ref().is_some_and(|given| *given != known) {
                        if let Some(better) = server.better.lock().unwrap().take() {
                            Vault::new("default").set("pw", &server.targets()[1], &better).unwrap();
                        }
                    }
                    let answer = if given.is_some_and(|given| given == known) {
                        let nothing = format!("{} capabilities^{{}}\0agent=test/1.0\n", "0".repeat(40));
                        let refs = format!(
                            "001e# service=git-upload-pack\n0000{:04x}{nothing}0000",
                            nothing.len() + 4
                        );
                        let kind = "application/x-git-upload-pack-advertisement";
                        format!("HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{refs}", refs.len())
                    } else {
                        format!("HTTP/1.1 {status}\r\n{realm}: Basic realm=\"test\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                    };
                    let _ = stream.write_all(answer.as_bytes()).await;
                    let _ = stream.shutdown().await;
                });
            }
        });
        server
    }

    fn accepts(&self, login: &str) {
        *self.login.lock().unwrap() = login.into();
    }

    /// What git asks for the user name of, and for the password of `ann`.
    fn targets(&self) -> [String; 2] {
        [format!("http://{}", self.address), format!("http://ann@{}", self.address)]
    }
}

fn base64(bytes: &[u8]) -> String {
    const DIGITS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let digit = |group: &[u8], at: usize| {
        let bits = (0..3).fold(0, |bits, i| bits << 8 | u32::from(*group.get(i).unwrap_or(&0)));
        if at > group.len() {
            '='
        } else {
            DIGITS[(bits >> (18 - 6 * at)) as usize & 63] as char
        }
    };
    bytes.chunks(3).flat_map(|group| (0..4).map(move |at| digit(group, at))).collect()
}

struct Program {
    core: Core,
    events: UnboundedReceiver<Event>,
    repo: PathBuf,
    /// The profile to change to when git asks for a password.
    switch_to: Option<String>,
    commits: u32,
    _folder: TempDir,
}

/// What git was refused or not, and what was asked for.
type Fetched = (Result<(), String>, Vec<PromptKind>);

impl Program {
    /// The environment belongs to the process: call it once per test, which
    /// all share the variables but not the folders behind them.
    async fn start(remotes: &[(&str, &Server)]) -> Self {
        gud_store::credentials::use_memory();
        let folder = TempDir::new().unwrap();
        let helpers = folder.path().join("helpers");
        std::fs::create_dir(&helpers).unwrap();
        let helper = Path::new(env!("CARGO_BIN_EXE_gud-askpass"));
        std::fs::copy(helper, helpers.join(helper.file_name().unwrap())).unwrap();
        std::fs::write(folder.path().join("gitconfig"), "").unwrap();
        std::env::set_var("GUD_CONFIG_DIR", folder.path().join("config"));
        std::env::set_var("GIT_CONFIG_GLOBAL", folder.path().join("gitconfig"));
        std::env::set_var("GIT_CONFIG_NOSYSTEM", "1");
        for proxy in ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "NO_PROXY"] {
            std::env::remove_var(proxy);
        }

        let repo = folder.path().join("repo");
        std::fs::create_dir(&repo).unwrap();
        git(&repo, &["init", "-q"]);
        let settings = [
            ("credential.helper", ""),
            ("user.name", "T"),
            ("user.email", "t@test.invalid"),
            ("commit.gpgsign", "false"),
        ];
        for (key, value) in settings {
            git(&repo, &["config", key, value]);
        }
        for (name, server) in remotes {
            git(&repo, &["remote", "add", name, &format!("http://{}/app.git", server.address)]);
        }
        let (sender, events) = unbounded_channel();
        let core = Core::new(CoreOptions {
            events: Arc::new(Prompts(sender)),
            runtime: tokio::runtime::Handle::current(),
            helpers,
            version: "1.2.3",
            interface: Interface::Native,
            opened: Vec::new(),
        });
        core.start(core.handler()).await.unwrap();
        Self { core, events, repo, switch_to: None, commits: 0, _folder: folder }
    }

    /// Fetches from `remote`, or from all, and answers what git asks for.
    async fn fetch(&mut self, remote: Option<&str>, name: &str, password: &str, remember: bool) -> Fetched {
        let core = self.core.clone();
        let fetch = core.fetch_remote(self.repo.display().to_string(), remote.map(Into::into));
        self.answering(async { fetch.await.map(drop) }, name, password, remember).await
    }

    /// What it says when nobody wants to say who they are.
    async fn cancel_fetch(&mut self) -> String {
        let core = self.core.clone();
        let fetch = core.fetch_remote(self.repo.display().to_string(), Some("origin".into()));
        let cancelling = async {
            while let Some(event) = self.events.recv().await {
                if let Event::Prompt(prompt) = event {
                    self.core.prompt_cancel(prompt.session_id).await.unwrap();
                }
            }
        };
        tokio::select! {
            result = within(fetch) => result.map(drop).unwrap_err(),
            () = cancelling => unreachable!("the core is still there"),
        }
    }

    /// Commits something new, and answers what the hooks ask for.
    async fn commit(&mut self, name: &str, password: &str, remember: bool) -> Fetched {
        self.commits += 1;
        std::fs::write(self.repo.join("a.txt"), self.commits.to_string()).unwrap();
        git(&self.repo, &["add", "a.txt"]);
        let core = self.core.clone();
        let commit = core.commit(self.repo.display().to_string(), "c".into(), None, None, None, None);
        self.answering(commit, name, password, remember).await
    }

    async fn answering(
        &mut self,
        work: impl Future<Output = Result<(), String>>,
        name: &str,
        password: &str,
        remember: bool,
    ) -> Fetched {
        let core = self.core.clone();
        let answers = HashMap::from([("u", name), ("pw", password)]);
        let mut asked = Vec::new();
        let answering = async {
            while let Some(event) = self.events.recv().await {
                let Event::Prompt(prompt) = event else { continue };
                asked.push(prompt.kind);
                if let Some(profile) = self.switch_to.take_if(|_| prompt.kind == PromptKind::Password) {
                    core.switch_profile(profile).unwrap();
                }
                let answer = answers[prompt.kind.as_str()].to_string();
                core.prompt_answer(prompt.session_id, answer, Some(remember)).await.unwrap();
            }
        };
        let result = tokio::select! {
            result = within(work) => result,
            () = answering => unreachable!("the core is still there"),
        };
        (result, asked)
    }

    /// Kinds and targets, as Settings list them.
    fn remembered(&self) -> Vec<(String, String)> {
        let listed = self.core.get_settings().unwrap().remembered;
        for entry in &listed {
            assert!(self.stored(&entry.kind, &entry.target).is_some(), "{entry:?} is only listed");
        }
        listed.into_iter().map(|entry| (entry.kind, entry.target)).collect()
    }

    fn stored(&self, kind: &str, target: &str) -> Option<String> {
        Vault::new("default").get(kind, target)
    }
}

fn git(repo: &Path, args: &[&str]) {
    assert!(std::process::Command::new("git").args(args).current_dir(repo).status().unwrap().success());
}

async fn within<T>(work: impl Future<Output = T>) -> T {
    tokio::time::timeout(LIMIT, work).await.expect("nothing happened")
}

fn failed((result, asked): &Fetched) -> &[PromptKind] {
    let error = result.as_ref().unwrap_err();
    assert!(error.contains("Authentication failed for") || error.contains("407"), "{error}");
    asked
}

const BOTH: [PromptKind; 2] = [PromptKind::Username, PromptKind::Password];

fn entries(server: &Server) -> Vec<(String, String)> {
    let [name, password] = server.targets();
    vec![("u".into(), name), ("pw".into(), password)]
}

/// Has `ssh-add` read the key next to the repository, twice, and answers it with
/// each of `typed` in turn. What `ssh` does with a wrong passphrase, it does too:
/// it asks again, from a new helper. Tells how often it asked.
#[cfg(windows)]
async fn unlock(program: &mut Program, typed: &[&str]) -> (Result<(), String>, usize) {
    let add = "SSH_ASKPASS_REQUIRE=force SSH_ASKPASS=\"$GIT_ASKPASS\" GUD_ASKPASS_SSH_KEY=the-key ssh-add -q ../key";
    let hook = format!("#!/bin/sh\nssh-agent sh -c '{add} && {add}'\n");
    let file = program.repo.join(".git/hooks/pre-commit");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, hook).unwrap();
    let core = program.core.clone();
    let (repo, mut answers) = (program.repo.display().to_string(), typed.iter());
    let mut asked = 0;
    let answering = async {
        while let Some(event) = program.events.recv().await {
            let Event::Prompt(prompt) = event else { continue };
            assert_eq!(
                (prompt.kind, prompt.url_or_key.as_deref()),
                (PromptKind::Passphrase, Some("the-key"))
            );
            asked += 1;
            match answers.next() {
                Some(answer) => {
                    core.prompt_answer(prompt.session_id, (*answer).into(), Some(true)).await.unwrap()
                }
                None => core.prompt_cancel(prompt.session_id).await.unwrap(),
            }
        }
    };
    let commit = program.core.commit(repo, "c".into(), Some(true), None, None, None);
    let result = tokio::select! {
        result = within(commit) => result,
        () = answering => unreachable!("the core is still there"),
    };
    std::fs::remove_file(file).unwrap();
    (result, asked)
}

#[cfg(windows)]
async fn only_passphrases_that_work_are_remembered(program: &mut Program) {
    let key = program.repo.with_file_name("key");
    git(&program.repo, &["commit", "-q", "--allow-empty", "-m", "c"]);
    // `git` finds the programs that come with it.
    let make = format!(
        "alias.key=!ssh-keygen -q -t ed25519 -C '' -N right -f '{}'",
        key.display().to_string().replace('\\', "/")
    );
    git(&program.repo, &["-c", &make, "key"]);
    let stored = |program: &Program| program.stored("p", "the-key");

    // A typo is asked about again, and only what was right is used again.
    assert_eq!(unlock(program, &["typo", "right"]).await, (Ok(()), 2));
    assert_eq!(stored(program).as_deref(), Some("right"));
    assert_eq!(unlock(program, &[]).await, (Ok(()), 0));

    // A stored one that is wrong is not tried again either.
    Vault::new("default").set("p", "the-key", "outdated").unwrap();
    let (result, asked) = unlock(program, &["typo"]).await;
    assert_eq!((result.is_err(), asked), (true, 2));
    assert_eq!((stored(program), program.remembered()), (None, vec![]));
    Vault::new("default").set("p", "the-key", "outdated").unwrap();
    assert_eq!(unlock(program, &["right"]).await, (Ok(()), 1));
    assert_eq!(stored(program).as_deref(), Some("right"));
    program.core.forget_credential("default".into(), "p".into(), "the-key".into()).unwrap();
}

/// One test, because the environment that keeps the user's own git out
/// belongs to the whole process.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_passwords_that_work_are_remembered() {
    let server = Server::start("ann:right").await;
    let mut program = Program::start(&[("origin", &server)]).await;
    let origin = Some("origin");

    // A wrong one is asked for again, and not sent again and again.
    assert_eq!(failed(&program.fetch(origin, "ann", "wrong", true).await), BOTH);
    assert_eq!(program.remembered(), []);
    assert_eq!(program.stored("pw", &server.targets()[1]), None);
    let (result, asked) = program.fetch(origin, "ann", "right", true).await;
    assert_eq!((result, &asked[..]), (Ok(()), &BOTH[..]));
    assert_eq!(program.remembered(), entries(&server));
    assert_eq!(program.fetch(origin, "-", "-", true).await, (Ok(()), vec![]));

    // Who cancels is told that, and not what git could not read then.
    for (kind, target) in entries(&server) {
        program.core.forget_credential("default".into(), kind, target).unwrap();
    }
    let error = program.cancel_fetch().await;
    assert!(error.starts_with("error: the question for a password was cancelled"), "{error}");
    assert!(!error.contains("askpass") && !error.contains("Some("), "{error}");
    assert_eq!(program.fetch(origin, "ann", "right", true).await, (Ok(()), BOTH.to_vec()));

    // One that stops working is forgotten, and the next prompt asks.
    server.accepts("ann:new");
    assert_eq!(failed(&program.fetch(origin, "-", "-", true).await), []);
    assert_eq!(program.remembered(), []);
    assert_eq!(program.stored("pw", &server.targets()[1]), None);
    assert_eq!(program.fetch(origin, "ann", "new", false).await, (Ok(()), BOTH.to_vec()));
    assert_eq!(program.remembered(), [], "nobody wanted it remembered");

    // One that somebody stored while the old one was refused stays.
    let vault = Vault::new("default");
    assert_eq!(program.fetch(origin, "ann", "new", true).await, (Ok(()), BOTH.to_vec()));
    vault.set("pw", &server.targets()[1], "outdated").unwrap();
    *server.better.lock().unwrap() = Some("new".into());
    assert_eq!(failed(&program.fetch(origin, "-", "-", true).await), []);
    assert_eq!(program.remembered(), entries(&server)[1..]);
    assert_eq!(program.fetch(origin, "ann", "-", true).await, (Ok(()), vec![PromptKind::Username]));
    for (kind, target) in entries(&server) {
        program.core.forget_credential("default".into(), kind, target).unwrap();
    }

    // A commit succeeds whatever its hook was told, but the password is wrong.
    let hooks = program.repo.join(".git/hooks");
    std::fs::create_dir_all(&hooks).unwrap();
    let hook = hooks.join("post-commit");
    std::fs::write(&hook, "#!/bin/sh\ngit fetch origin\nexit 0\n").unwrap();
    assert_eq!(program.commit("ann", "wrong", true).await, (Ok(()), BOTH.to_vec()));
    assert_eq!(program.remembered(), [], "a refused password was stored");
    assert_eq!(program.commit("ann", "new", true).await, (Ok(()), BOTH.to_vec()));
    assert_eq!(program.remembered(), entries(&server));
    server.accepts("ann:newer");
    assert_eq!(program.commit("-", "-", true).await, (Ok(()), vec![]));
    assert_eq!(program.remembered(), [], "a refused password is still stored");
    std::fs::remove_file(hook).unwrap();
    server.accepts("ann:new");

    // Not every refusal can be read. A command that failed has proven nothing.
    let hook = hooks.join("pre-commit");
    std::fs::write(&hook, "#!/bin/sh\ngit fetch origin 2>/dev/null\nexit 1\n").unwrap();
    let (result, asked) = program.commit("ann", "wrong", true).await;
    let error = result.unwrap_err();
    assert!(!error.contains("Authentication failed"), "{error}");
    assert_eq!(asked, BOTH);
    assert_eq!(program.remembered(), [], "stored although git failed");
    assert_eq!(program.stored("pw", &server.targets()[1]), None);
    std::fs::remove_file(hook).unwrap();

    // Forgetting by hand.
    assert_eq!(program.fetch(origin, "ann", "new", true).await, (Ok(()), BOTH.to_vec()));
    program.core.forget_credential("default".into(), "pw".into(), server.targets()[1].clone()).unwrap();
    assert_eq!(program.remembered(), entries(&server)[..1]);
    assert_eq!(program.stored("pw", &server.targets()[1]), None);
    program
        .core
        .forget_credential("default".into(), "pw".into(), server.targets()[1].clone())
        .expect("it is gone already");
    assert_eq!(program.fetch(origin, "-", "new", true).await, (Ok(()), vec![PromptKind::Password]));

    #[cfg(windows)]
    {
        program.core.forget_credential("default".into(), "u".into(), server.targets()[0].clone()).unwrap();
        program.core.forget_credential("default".into(), "pw".into(), server.targets()[1].clone()).unwrap();
        only_passphrases_that_work_are_remembered(&mut program).await;
    }

    // Two remotes on one server ask once, and a server that refuses its
    // password takes no other with it.
    let second = Server::start("ann:second").await;
    let mut program = Program::start(&[("a", &second), ("b", &second), ("c", &server)]).await;
    let remember = Vault::new("default");
    for ((kind, target), secret) in entries(&server).iter().zip(["ann", "outdated"]) {
        remember.set(kind, target, secret).unwrap();
    }
    assert_eq!(program.fetch(Some("a"), "ann", "second", true).await, (Ok(()), BOTH.to_vec()));
    assert_eq!(failed(&program.fetch(None, "-", "-", true).await), []);
    assert_eq!(program.remembered(), entries(&second));
    assert_eq!(program.stored("pw", &server.targets()[1]), None);
    git(&program.repo, &["remote", "remove", "c"]);
    for (kind, target) in entries(&second) {
        program.core.forget_credential("default".into(), kind, target).unwrap();
    }
    assert_eq!(program.fetch(None, "ann", "second", true).await, (Ok(()), BOTH.to_vec()));
    assert_eq!(program.remembered(), entries(&second));

    // What is typed belongs to the profile git was started in.
    let draft = |name: &str| ProfileDraft {
        name: name.into(),
        color: "blue".into(),
        git_name: "".into(),
        git_email: "".into(),
    };
    let work = program.core.create_profile(draft("Work")).unwrap().profiles.pop().unwrap().id;
    for (kind, target) in entries(&second) {
        program.core.forget_credential("default".into(), kind, target).unwrap();
    }
    program.switch_to = Some(work.clone());
    assert_eq!(program.fetch(None, "ann", "second", true).await, (Ok(()), BOTH.to_vec()));
    assert_eq!(program.remembered(), [], "it went to the profile that is active now");
    assert_eq!(Vault::new(&work).get("pw", &second.targets()[1]), None);
    program.core.switch_profile("default".into()).unwrap();
    assert_eq!(program.remembered(), entries(&second));
    program.core.delete_profile(work).unwrap();

    // A proxy has a password too.
    let proxy = Server::start("ann:proxy").await;
    git(&program.repo, &["config", "http.proxy", &format!("http://ann@{}", proxy.address)]);
    let password = vec![PromptKind::Password];
    assert_eq!(failed(&program.fetch(Some("a"), "-", "wrong", true).await), password);
    assert_eq!(program.stored("pw", &proxy.targets()[1]), None);
    remember.set("pw", &proxy.targets()[1], "wrong").unwrap();
    assert_eq!(failed(&program.fetch(Some("a"), "-", "-", true).await), []);
    assert_eq!(program.stored("pw", &proxy.targets()[1]), None);
    assert_eq!(program.fetch(Some("a"), "-", "proxy", true).await, (Ok(()), password));
}
