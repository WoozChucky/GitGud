//! Which interface opens: the web one in this program, or the native one next
//! to it. `gitgud.exe` decides that at every start, before anything else.
//!
//! Whatever is missing, damaged or unknown means web, which can always update
//! GitGud. No start may fail because of what is read here.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::files;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Interface {
    Web,
    Native,
}

/// Everything a decision depends on.
pub struct Facts<'a> {
    /// What the user chose; `None` stands for what this version starts with.
    pub chosen: Option<Interface>,
    /// What `--interface` or `GUD_INTERFACE` asks for, for this start.
    pub forced: Option<Interface>,
    /// Whether the native program is there.
    pub native_beside: bool,
    /// Whether the web interface has handed over what it remembers.
    pub imported: bool,
    /// Whether it remembers anything, because it ran on this computer.
    pub webview_profile: bool,
    /// As `NativeRuns::known_to` gives them.
    pub runs: &'a NativeRuns,
    pub now: SystemTime,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Decision {
    pub interface: Interface,
    pub reason: Reason,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    /// Nobody chose.
    Default,
    Chosen,
    Forced,
    /// Native was wanted, but its program is not there.
    NotInstalled,
    /// Native was wanted, but would not know yet what web remembers.
    NotImported,
    /// Native was wanted, but failed too often.
    Paused,
}

impl std::fmt::Display for Decision {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let interface = match self.interface {
            Interface::Web => "web",
            Interface::Native => "native",
        };
        let reason = match self.reason {
            Reason::Default => "the default",
            Reason::Chosen => "as chosen",
            Reason::Forced => "as asked for this start",
            Reason::NotInstalled => "there is no native program",
            Reason::NotImported => "it has to hand over what it remembers first",
            Reason::Paused => "native failed too often",
        };
        write!(f, "{interface} interface: {reason}")
    }
}

/// Decides for one start.
pub fn decide(facts: &Facts) -> Decision {
    let web = |reason| Decision { interface: Interface::Web, reason };
    let native = |reason| Decision { interface: Interface::Native, reason };
    match (facts.forced, facts.chosen) {
        (Some(Interface::Web), _) => web(Reason::Forced),
        (None, None) => web(Reason::Default),
        (None, Some(Interface::Web)) => web(Reason::Chosen),
        _ if !facts.native_beside => web(Reason::NotInstalled),
        (Some(Interface::Native), _) => native(Reason::Forced),
        _ if facts.webview_profile && !facts.imported => web(Reason::NotImported),
        _ if facts.runs.paused(facts.now) => web(Reason::Paused),
        _ => native(Reason::Chosen),
    }
}

/// How far a run of the native program came.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Stage {
    /// It had not shown its window yet.
    Starting,
    Ready,
    /// It had worked for a while.
    Stable,
}

/// A run of the native program that ended badly.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Failure {
    /// Seconds since 1970.
    pub at: u64,
    /// Its exit code, or what else is known.
    pub reason: String,
    pub stage: Stage,
}

/// What went wrong with the native program: `native-run.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NativeRuns {
    /// The GitGud all of this is about.
    version: String,
    /// The graphics cards and drivers it last failed with.
    gpu: String,
    /// The oldest first. A start that works takes none of them away.
    pub failures: Vec<Failure>,
    /// How many starts failed since the last one that worked.
    starts_failed: u32,
    /// Stays until something changes; time alone repairs nothing.
    suspended: bool,
}

/// More are not needed to decide.
const KEPT: usize = 10;

impl NativeRuns {
    /// Forgets what is no longer true: another version may have fixed it, and
    /// so may another driver. `gpu` is only asked while native is paused.
    pub fn known_to(self, version: &str, gpu: impl FnOnce() -> String) -> Self {
        if self.version == version && !(self.suspended && self.gpu != gpu()) {
            return self;
        }
        Self { version: version.into(), ..Self::default() }
    }

    /// Notes a run that ended badly, in what `known_to` returned.
    pub fn failed(&mut self, stage: Stage, reason: &str, gpu: &str, now: SystemTime) {
        let at = seconds(now);
        self.failures.push(Failure { at, reason: reason.into(), stage });
        self.starts_failed = if stage == Stage::Starting { self.starts_failed.saturating_add(1) } else { 0 };
        self.failures.drain(..self.failures.len().saturating_sub(KEPT));
        self.gpu = gpu.into();
        self.suspended = self.paused(now);
    }

    /// Notes that native came up: failed starts before that are no row any more.
    /// They still are bad endings of their day.
    pub fn became_ready(&mut self) {
        self.starts_failed = 0;
    }

    /// Whether native is not tried: after two starts in a row that failed, or
    /// three bad endings within a day.
    pub fn paused(&self, now: SystemTime) -> bool {
        const DAY: u64 = 24 * 60 * 60;
        // One from the future was noted while the clock was wrong.
        let recent = |failure: &&Failure| seconds(now).checked_sub(failure.at).is_some_and(|age| age <= DAY);
        self.suspended || self.starts_failed >= 2 || self.failures.iter().filter(recent).count() >= 3
    }
}

fn seconds(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}

const CHOICE: &str = "interface.json";
const RUNS: &str = "native-run.json";
const UI_STATE: &str = "ui-state.json";

/// The files a decision is made from, in GitGud's config folder.
struct Files(PathBuf);

impl Files {
    fn read(&self, name: &str) -> Option<Value> {
        serde_json::from_slice(&std::fs::read(self.0.join(name)).ok()?).ok()
    }

    fn chosen(&self) -> Option<Interface> {
        Interface::deserialize(self.read(CHOICE)?.get("interface")?).ok()
    }

    /// Whether `ui-state.json` has what the page used to keep by itself.
    fn imported(&self) -> bool {
        self.read(UI_STATE).is_some_and(|state| state.get("imported") == Some(&Value::Bool(true)))
    }

    fn runs(&self) -> NativeRuns {
        self.read(RUNS).and_then(|runs| serde_json::from_value(runs).ok()).unwrap_or_default()
    }

    fn save_runs(&self, runs: &NativeRuns) -> std::io::Result<()> {
        files::replace(&self.0.join(RUNS), &serde_json::to_vec_pretty(runs)?)
    }

    fn choose(&self, interface: Interface) -> std::io::Result<()> {
        // First, so that a choice that was saved is also followed.
        self.save_runs(&NativeRuns::default())?;
        let choice = json!({ "interface": interface }).to_string();
        files::replace(&self.0.join(CHOICE), choice.as_bytes())
    }

    /// See `decide_now`.
    fn decide(
        &self,
        forced: Option<Interface>,
        folder: &Path,
        webview_profile: impl FnOnce() -> bool,
        version: &str,
    ) -> Decision {
        let chosen = self.chosen();
        let native = [forced, chosen].contains(&Some(Interface::Native));
        // Most starts are not about native; they need not wait for its files.
        let runs = if native { self.runs().known_to(version, graphics) } else { NativeRuns::default() };
        decide(&Facts {
            chosen,
            forced,
            native_beside: native && folder.is_absolute() && folder.join("gitgud-native.exe").is_file(),
            imported: native && self.imported(),
            webview_profile: native && webview_profile(),
            runs: &runs,
            now: SystemTime::now(),
        })
    }
}

/// Remembers what the user chose, for every start from now on. Only for a
/// choice of the user: no file means that this version decides, and what a
/// start falls back to is no choice. Native is tried again, whatever happened.
pub fn choose(interface: Interface) -> std::io::Result<()> {
    Files(gud_store::Settings::dir()).choose(interface)
}

/// Looks around and decides. `folder` is the program's, `webview_profile` tells
/// whether the web interface has ever run here.
pub fn decide_now(
    forced: Option<Interface>,
    folder: &Path,
    webview_profile: impl FnOnce() -> bool,
    version: &str,
) -> Decision {
    Files(gud_store::Settings::dir()).decide(forced, folder, webview_profile, version)
}

/// The graphics cards of this computer and the versions of their drivers, such
/// as `NVIDIA GeForce RTX 4070 / 32.0.15.6094`. From the registry, because
/// asking the graphics system would load it into every program that asks.
#[cfg(windows)]
pub fn graphics() -> String {
    const CARDS: &str = r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}";
    let Ok(cards) = winreg::HKLM.open_subkey(CARDS) else { return String::new() };
    let card = |name: String| {
        let card = cards.open_subkey(name).ok()?;
        let text = |name| card.get_value::<String, _>(name).ok();
        Some(format!("{} / {}", text("DriverDesc")?, text("DriverVersion")?))
    };
    cards.enum_keys().flatten().filter_map(card).collect::<Vec<_>>().join(", ")
}

#[cfg(not(windows))]
pub fn graphics() -> String {
    String::new()
}

/// Takes out of the arguments of a start what is meant for GitGud itself:
/// neither another GitGud nor the installer of an update may get it. The last
/// `--interface` counts.
fn take_arguments(args: &mut Vec<OsString>) -> Option<Interface> {
    let mut forced = None;
    let mut left = Vec::new();
    let mut given = std::mem::take(args).into_iter().peekable();
    left.extend(given.next()); // the program
    while let Some(arg) = given.next() {
        let text = arg.to_string_lossy();
        if text == "--interface" {
            // Anything but a name stays: it may be a folder.
            if let Some(interface) = given.peek().and_then(|value| named(&value.to_string_lossy())) {
                forced = Some(interface);
                given.next();
            }
        } else if let Some(value) = text.strip_prefix("--interface=") {
            forced = named(value).or(forced);
        } else if text != "--updated" {
            left.push(arg);
        }
    }
    *args = left;
    forced
}

fn named(name: &str) -> Option<Interface> {
    [("web", Interface::Web), ("native", Interface::Native)]
        .into_iter()
        .find_map(|(known, interface)| name.eq_ignore_ascii_case(known).then_some(interface))
}

/// What `--interface web|native` or the variable `GUD_INTERFACE` ask for this
/// one start; the argument goes first. Both are gone afterwards, or everything
/// GitGud starts would pass them on, the installer of an update included.
/// Call it before there is a second thread.
pub fn take_forced(args: &mut Vec<OsString>) -> Option<Interface> {
    const VARIABLE: &str = "GUD_INTERFACE";
    let variable = std::env::var(VARIABLE).ok();
    std::env::remove_var(VARIABLE);
    take_arguments(args).or_else(|| named(variable?.trim()))
}

#[cfg(test)]
#[path = "interface_tests.rs"]
mod tests;
