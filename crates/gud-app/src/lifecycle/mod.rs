//! From the first moment of a GitGud program to its last.

mod alive;
mod exit;
pub mod handover;
pub mod instance;
pub mod interface;
mod message;
mod program;

use std::ffi::OsString;
use std::path::PathBuf;

pub use alive::lock_soon;
use instance::{Acquired, Instance};
use message::Message;

/// Exit codes of a start that could not reach the GitGud that runs.
const DOES_NOT_ANSWER: i32 = 2;
const RUNS_AS_ADMINISTRATOR: i32 = 3;

/// Makes this the only GitGud, see [`Instance::acquire`]. Otherwise gives the
/// code to end with, after what the user has to know was said.
pub fn only_one(args: Vec<OsString>, cwd: PathBuf) -> Result<Instance, i32> {
    reach(|| Instance::acquire(args.clone(), cwd.clone()), message::show)
}

/// `say` tells the user something, and gives the answer to a question.
fn reach(acquire: impl Fn() -> Acquired, say: impl Fn(Message) -> bool) -> Result<Instance, i32> {
    loop {
        match acquire() {
            Acquired::First(instance) => return Ok(instance),
            Acquired::Forwarded => return Err(0),
            Acquired::Elevated => {
                say(Message::RunsAsAdministrator);
                return Err(RUNS_AS_ADMINISTRATOR);
            }
            Acquired::Silent(Some(owner)) => {
                if !say(Message::MayBeClosed) {
                    return Err(DOES_NOT_ANSWER);
                }
                if owner.close() {
                    continue;
                }
            }
            Acquired::Silent(None) => {}
        }
        say(Message::DoesNotAnswer);
        return Err(DOES_NOT_ANSWER);
    }
}

/// Both programs are one to the taskbar, under the name that the shortcuts of
/// the installer have. Before there is a window. `folder` is the program's; a
/// copy built from source is another one.
#[cfg(windows)]
pub fn name_for_the_taskbar(folder: &std::path::Path) {
    let mut name = "dev.gitgud.desktop".to_owned();
    if !folder.join("uninstall.exe").is_file() {
        name.push_str(".dev");
    }
    // SAFETY: the text ends with a zero and lives as long as the call.
    let named = unsafe {
        windows_sys::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID(wide(&name).as_ptr())
    };
    if named < 0 {
        eprintln!("GitGud: the taskbar shows both interfaces as two programs ({named:#x})");
    }
}

#[cfg(not(windows))]
pub fn name_for_the_taskbar(_: &std::path::Path) {}

/// A text as Windows takes it.
#[cfg(windows)]
pub(crate) fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    /// What a start that meets these says, and the code it ends with.
    fn ends(met: Vec<Acquired>, yes: bool) -> (Vec<Message>, Option<i32>) {
        let (met, said) = (RefCell::new(met.into_iter()), RefCell::new(Vec::new()));
        let say = |message| {
            said.borrow_mut().push(message);
            yes
        };
        let code = reach(|| met.borrow_mut().next().expect("one try too many"), say).err();
        assert!(met.borrow_mut().next().is_none(), "one try too few");
        (said.into_inner(), code)
    }

    #[test]
    fn only_a_start_that_was_taken_over_ends_as_a_success() {
        assert_eq!(ends(vec![Acquired::Forwarded], false), (vec![], Some(0)));
        assert_eq!(ends(vec![Acquired::Elevated], false), (vec![Message::RunsAsAdministrator], Some(3)));
        assert_eq!(ends(vec![Acquired::Silent(None)], false), (vec![Message::DoesNotAnswer], Some(2)));
    }

    #[cfg(windows)]
    #[test]
    fn a_gitgud_that_does_not_answer_is_only_closed_after_a_yes() {
        use std::process::{Command, Stdio};

        // Ends by itself after ten seconds.
        let mut running = Command::new("ping")
            .args(["-n", "11", "127.0.0.1"])
            .stdout(Stdio::null())
            .spawn()
            .expect("start a program to close");
        let silent = || Acquired::Silent(instance::Owner::open(running.id()));
        let (no, yes) = (silent(), silent());
        assert_eq!(ends(vec![no], false), (vec![Message::MayBeClosed], Some(2)));
        assert!(running.try_wait().unwrap().is_none(), "closed without being asked to");
        assert_eq!(ends(vec![yes, Acquired::Forwarded], true), (vec![Message::MayBeClosed], Some(0)));
        assert!(running.try_wait().unwrap().is_some(), "still running");
    }
}
