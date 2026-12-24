//! GitGud reads what git says, so git has to say it in English. The only test
//! of its file, because the environment belongs to the whole process.

use std::path::Path;
use std::process::Command;

use gud_git::GitExecutor;
use tempfile::TempDir;

/// German for one message, as the `git.mo` git loads.
fn translate(folder: &Path) {
    const TEXTS: [(&str, &str); 2] = [
        ("", "Content-Type: text/plain; charset=UTF-8\n"),
        ("not a git repository (or any of the parent directories): %s", "kein Git-Repository: %s"),
    ];
    let (header, count) = (28, TEXTS.len() as u32);
    let (mut table, mut data) = (Vec::new(), Vec::new());
    for text in TEXTS.iter().map(|text| text.0).chain(TEXTS.iter().map(|text| text.1)) {
        table.extend([text.len() as u32, header + 16 * count + data.len() as u32]);
        data.extend(text.as_bytes());
        data.push(0);
    }
    let numbers = [0x9504_12de, 0, count, header, header + 8 * count, 0, 0].into_iter().chain(table);
    let mut file: Vec<u8> = numbers.flat_map(u32::to_le_bytes).collect();
    file.extend(data);
    std::fs::create_dir_all(folder.join("de/LC_MESSAGES")).unwrap();
    std::fs::write(folder.join("de/LC_MESSAGES/git.mo"), file).unwrap();
}

#[tokio::test]
async fn git_speaks_english_and_hooks_see_the_users_locale() {
    let tmp = TempDir::new().unwrap();
    translate(&tmp.path().join("texts"));
    std::env::set_var("GIT_TEXTDOMAINDIR", tmp.path().join("texts").to_string_lossy().replace('\\', "/"));
    std::env::set_var("GIT_CEILING_DIRECTORIES", tmp.path());
    let locale = [("LANG", "de_DE.UTF-8"), ("LC_ALL", "de_DE.UTF-8"), ("LC_CTYPE", "de_AT.UTF-8")];
    for (name, value) in locale {
        std::env::set_var(name, value);
    }
    std::env::set_var("LANGUAGE", "de");
    let folder = tmp.path().join("no repository");
    std::fs::create_dir(&folder).unwrap();

    let exec = GitExecutor::system();
    // Some builds of git know no other language; the variable counts for them too.
    let plain = Command::new(exec.bin()).arg("status").current_dir(&folder).output().unwrap();
    let german = String::from_utf8_lossy(&plain.stderr).contains("kein Git-Repository");
    if !german {
        eprintln!("this git has no translations");
    }

    let said = exec.run(&folder, &["status"]).await.unwrap().stderr;
    assert!(said.contains("not a git repository"), "{said}");
    // An alias gets the environment a hook gets.
    let show = "alias.locale=!echo $LANGUAGE $LANG $LC_ALL $LC_CTYPE";
    let seen = exec.run_ok(&folder, &["-c", show, "locale"]).await.unwrap().stdout;
    let users: Vec<_> = locale.iter().map(|(_, value)| *value).collect();
    assert_eq!(seen.trim(), format!("en {}", users.join(" ")));
}
