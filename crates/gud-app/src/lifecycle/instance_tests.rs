use super::*;

/// What versions before 0.1.4 sent; no program of today does.
fn encode_with_bars(args: &[&str], cwd: &str) -> Vec<u8> {
    let mut parts = vec![cwd];
    parts.extend(args);
    let mut bytes = parts.join("|").into_bytes();
    bytes.push(0);
    bytes
}

fn started(cwd: &str, args: &[&str]) -> Option<(PathBuf, Vec<String>)> {
    Some((PathBuf::from(cwd), args.iter().map(ToString::to_string).collect()))
}

#[test]
fn a_start_arrives_as_it_was_sent() {
    let cwd = r"C:\Users\Zoë\my projects";
    for args in [
        &["gitgud.exe"][..],
        &["gitgud.exe", "."],
        &[r"C:\Program Files\GitGud\gitgud.exe", r"D:\a folder", "gitgud://repo/C:/x%20y", "--updated"],
        &["gitgud.exe", "日本 😀", "a|b", "|"],
        &["gitgud.exe", "", "x", ""],
        &["gitgud.exe", ""],
    ] {
        let sent: Vec<OsString> = args.iter().map(OsString::from).collect();
        assert_eq!(decode(1543, &encode(&sent, Path::new(cwd))), started(cwd, &args[1..]), "{args:?}");
    }
}

#[test]
fn a_start_of_an_old_version_is_understood() {
    let cwd = r"C:\Users\Zoë\my projects";
    for args in [&["gitgud.exe"][..], &["gitgud.exe", r"D:\a folder", "日本 😀"], &["gitgud.exe", "x", ""]]
    {
        assert_eq!(decode(1542, &encode_with_bars(args, cwd)), started(cwd, &args[1..]), "{args:?}");
    }
    // It could not tell a bar in an argument from one between two.
    assert_eq!(decode(1542, &encode_with_bars(&["gitgud.exe", "a|b"], cwd)), started(cwd, &["a", "b"]));
}

#[test]
fn other_messages_are_no_start() {
    assert_eq!(decode(1, b"C:\\\0gitgud.exe\0C:\\x"), None);
    assert_eq!(decode(1543, b""), started("", &[]));
    assert_eq!(decode(1543, b"\xff\0a\0\xff"), started("\u{fffd}", &["\u{fffd}"]));
}

/// The message as 0.1.4 builds it, and as it expects it.
#[test]
fn the_format_is_the_one_of_older_versions() {
    let args = ["gitgud.exe".into(), r"C:\x".into(), "".into()];
    assert_eq!(encode(&args, Path::new(r"C:\a b")), b"C:\\a b\0gitgud.exe\0C:\\x\0");
}

#[test]
fn only_a_folder_of_its_own_changes_the_names() {
    let plain = names(None);
    assert_eq!(
        (&*plain.mutex, &*plain.class, &*plain.window),
        ("dev.gitgud.desktop-sim", "dev.gitgud.desktop-sic", "dev.gitgud.desktop-siw")
    );

    let folder = tempfile::tempdir().unwrap();
    let own = folder.path().join("Not there yet");
    let first = names(Some(&own));
    for (name, plain) in
        [(&first.mutex, plain.mutex), (&first.class, plain.class), (&first.window, plain.window)]
    {
        let suffix = name.strip_prefix(&plain).and_then(|rest| rest.strip_prefix('-')).unwrap();
        assert!(suffix.len() == 8 && suffix.bytes().all(|b| b.is_ascii_hexdigit()), "{name}");
    }
    // One folder, however it is spelled; and another one.
    let other_spelling = folder.path().join("x").join("..").join("NOT THERE YET");
    std::fs::create_dir(folder.path().join("x")).unwrap();
    assert_eq!(names(Some(&other_spelling)).mutex == first.mutex, cfg!(windows));
    assert_ne!(names(Some(folder.path())).mutex, first.mutex);
}

#[cfg(windows)]
#[test]
fn a_start_goes_by_the_answer_it_gets() {
    use super::system::{acquire_by, Answer};

    let folder = tempfile::tempdir().unwrap();
    let names = names(Some(folder.path()));
    let start = |answers: Vec<Answer>| {
        let answers = std::cell::RefCell::new(answers.into_iter());
        let answer = |_, _: &[u8]| answers.borrow_mut().next().expect("asked too often");
        let acquired = acquire_by(&names, vec!["gitgud.exe".into()], folder.path().into(), answer);
        assert!(answers.borrow_mut().next().is_none(), "asked too rarely");
        acquired
    };
    let first = start(vec![]);
    assert!(matches!(first, Acquired::First(_)));
    assert!(matches!(start(vec![Answer::Taken]), Acquired::Forwarded));
    // The mutex could be opened, but the window belongs to an administrator's.
    assert!(matches!(start(vec![Answer::Refused]), Acquired::Elevated));
    // It ended meanwhile, and another one is there.
    assert!(matches!(start(vec![Answer::Gone, Answer::Taken]), Acquired::Forwarded));
}

/// It may end between being found and being asked.
#[cfg(windows)]
#[test]
fn a_window_that_has_just_gone_is_no_gitgud_that_hangs() {
    use super::system::{find_window, send, Answer};

    let folder = tempfile::tempdir().unwrap();
    let names = names(Some(folder.path()));
    let Acquired::First(instance) = acquire_as(&names, vec!["gitgud.exe".into()], folder.path().into())
    else {
        panic!("another one runs with these settings");
    };
    let window = find_window(&names).unwrap();
    assert!(matches!(send(window, b""), Answer::Taken));
    instance.leave();
    assert!(matches!(send(window, b""), Answer::Gone));

    // Or while the message waits, because the thread does something else.
    instance.come_back();
    let (window, begins) = (find_window(&names).unwrap() as usize, std::sync::Barrier::new(2));
    std::thread::scope(|scope| {
        let start = scope.spawn(|| {
            begins.wait();
            matches!(send(window as _, b""), Answer::Gone)
        });
        begins.wait();
        std::thread::sleep(std::time::Duration::from_millis(100));
        instance.leave();
        assert!(start.join().unwrap(), "what it wanted opened is lost");
    });
}

/// An administrator's GitGud allows others no access to its mutex.
#[cfg(windows)]
#[test]
fn a_mutex_nobody_may_open_means_an_administrator() {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::Security::Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW;
    use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
    use windows_sys::Win32::System::Threading::CreateMutexW;

    use crate::lifecycle::wide;

    let folder = tempfile::tempdir().unwrap();
    let names = names(Some(folder.path()));
    let (name, rights) = (wide(&names.mutex), wide("D:P(A;;GA;;;SY)"));
    let mut descriptor = std::ptr::null_mut();
    // SAFETY: texts end with a zero, and everything lives as long as the calls.
    let mutex = unsafe {
        let made = ConvertStringSecurityDescriptorToSecurityDescriptorW(
            rights.as_ptr(),
            1,
            &mut descriptor,
            std::ptr::null_mut(),
        );
        assert_ne!(made, 0);
        let attributes = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor,
            bInheritHandle: 0,
        };
        CreateMutexW(&attributes, 0, name.as_ptr())
    };
    assert!(!mutex.is_null());
    let acquired = acquire_as(&names, vec!["gitgud.exe".into()], folder.path().into());
    assert!(matches!(acquired, Acquired::Elevated));
    // SAFETY: ours, and not used again.
    unsafe { CloseHandle(mutex) };
}
