//! The parts of the measurement. Each start of a program is a run of its own,
//! and web and native take turns in being first.

use std::fs::File;
use std::io::Write;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::cover::Cover;
use crate::load::{look, Load, LIMIT_AVERAGE};
use crate::measure::{answers, at, frames, scroll, spread, start, steadily};
use crate::program::{round, to_front, Kind, Program};
use crate::scene::{expected, on_screen, picture, settle, Place, Scene};
use crate::screen::{ms, now, refresh_ms, Watch};

/// Places in pixels inside of the frame. They are the same in both programs;
/// `try` shows them.
/// Of the long history only the texts: the lanes left of them look the same from
/// one row to the next. The column begins further left in the native program.
fn history(kind: Kind) -> [i32; 4] {
    [if kind == Kind::Web { 842 } else { 772 }, 145, 1050, 960]
}
/// As much of the history as a small repository fills.
const COMMITS: [i32; 4] = [630, 145, 1055, 560];
const DETAILS: [i32; 4] = [1085, 145, 1590, 960];
const DIFF: [i32; 4] = [430, 162, 1035, 960];
const DIFF_HEAD: [i32; 4] = [345, 112, 800, 148];
const TERMINAL: [i32; 4] = [336, 690, 1050, 960];
const DESCRIPTION: [i32; 4] = [1096, 785, 1575, 862];
const IN_HISTORY: (i32, i32) = (760, 500);
const IN_DIFF: (i32, i32) = (700, 500);
const IN_DESCRIPTION: (i32, i32) = (1300, 820);
const IN_TERMINAL: (i32, i32) = (700, 820);
const FIRST_FILE: (i32, i32) = (1155, 331);
const BACK: (i32, i32) = (360, 130);
const SHOW_TERMINAL: (i32, i32) = (992, 77);
const ROW: i32 = 35;

/// The middle of a row of the history; 0 are the changes, 1 the newest commit.
fn row(index: i32) -> (i32, i32) {
    (760, 158 + ROW * index)
}

/// The most lines of pixels in a row that are empty although everything is
/// there. More of them are a hole: something was not drawn yet.
const EMPTY_HISTORY: usize = 45;
const EMPTY_DIFF: usize = 40;
const EMPTY_TERMINAL: usize = 30;

pub struct Gate {
    pub place: Place,
    pub runs: usize,
    pub idle: u64,
    pub parts: Vec<String>,
    raw: File,
    cover: Cover,
    refresh: f64,
    begun: Instant,
    pictures: std::collections::BTreeSet<String>,
}

pub type Done<T = ()> = Result<T, String>;

pub fn sleep(milliseconds: u64) {
    std::thread::sleep(Duration::from_millis(milliseconds));
}

impl Gate {
    pub fn new(place: Place, runs: usize, idle: u64, parts: Vec<String>) -> Done<Self> {
        std::fs::create_dir_all(place.out.join("pictures")).map_err(|e| e.to_string())?;
        let raw = File::options()
            .create(true)
            .append(true)
            .open(place.out.join("raw.jsonl"))
            .map_err(|e| e.to_string())?;
        // Of a run that was ended in the middle.
        for repo in ["shop", "ripgrep", "rust"] {
            let _ = std::fs::remove_file(place.repo(repo).join(".git").join("index.lock"));
        }
        git(&place.repo("rust"), &place.world.join("gitconfig"), &["branch", "-D", "gate-typing"]);
        Ok(Self {
            place,
            runs,
            idle,
            parts,
            raw,
            cover: Cover::new(),
            refresh: refresh_ms(),
            begun: Instant::now(),
            pictures: Default::default(),
        })
    }

    pub fn all(&mut self) -> Done {
        self.note(json!({ "part": "computer", "refresh_ms": round(self.refresh), "budget_gap_ms": round(self.refresh + 2.),
            "animations_of_windows": animations(), "wheel_lines": wheel_lines(), "look": look(2000) }))?;
        self.cover.show(true);
        to_front(self.cover.window());
        let result = (|| {
            for part in self.parts.clone() {
                for run in 1..=self.runs {
                    let order =
                        if run % 2 == 1 { [Kind::Web, Kind::Native] } else { [Kind::Native, Kind::Web] };
                    match part.as_str() {
                        "start" => self.start(run, order)?,
                        "idle" => self.idle(run, order)?,
                        "big" => self.each(run, order, Self::big)?,
                        "typing" => self.each(run, order, Self::typing)?,
                        "use" => self.each(run, order, Self::long_use)?,
                        // Once is enough: this is about what stays, not about time.
                        "pages" if run == 1 => self.each(run, order, Self::pages)?,
                        "pages" => {}
                        "work" => self.each(run, [Kind::Native, Kind::Native], Self::work)?,
                        _ => return Err(format!("there is no part {part}")),
                    }
                }
            }
            Ok(())
        })();
        self.cover.show(false);
        result
    }

    fn note(&mut self, value: Value) -> Done {
        writeln!(self.raw, "{value}").and_then(|()| self.raw.flush()).map_err(|e| e.to_string())
    }

    fn say(&self, text: &str) {
        let passed = self.begun.elapsed().as_secs();
        println!("{:02}:{:02}  {text}", passed / 60, passed % 60);
    }

    /// One picture of each state of each program, to see that it was the right one.
    pub fn keep(&mut self, program: &Program, name: &str) -> Done {
        let name = format!("{name}.{}", program.kind.name());
        if self.pictures.insert(name.clone()) {
            picture(program, &self.place.out.join("pictures").join(name + ".png"))?;
        }
        Ok(())
    }

    /// Waits a little when others are busy, but not for ever.
    fn quiet(&self) -> Value {
        let mut last = look(500);
        for _ in 0..10 {
            if last["others_percent"].as_f64().unwrap_or(0.) <= LIMIT_AVERAGE {
                break;
            }
            sleep(1000);
            last = look(500);
        }
        last
    }

    pub fn scene<'a>(&'a self, kind: Kind, name: &'a str, repos: &'a [&'a str]) -> Scene<'a> {
        Scene { place: &self.place, kind, name, repos, marks: false, vars: Vec::new(), settings: "" }
    }

    /// Runs a part for both programs, one after the other. What goes wrong is
    /// a result too: the next run begins anew.
    fn each(
        &mut self,
        run: usize,
        order: [Kind; 2],
        part: fn(&mut Self, usize, Kind) -> Done<Value>,
    ) -> Done {
        for (turn, kind) in order.into_iter().enumerate() {
            if turn == 1 && order[0] == order[1] {
                break;
            }
            let before = self.quiet();
            let load = Load::start();
            let clock = Instant::now();
            let result = part(self, run, kind);
            let took = clock.elapsed().as_secs();
            let mut value = match result {
                Ok(value) => value,
                Err(problem) => {
                    self.say(&format!("{} FAILED: {problem}", kind.name()));
                    json!({ "failed": problem })
                }
            };
            value["run"] = json!(run);
            value["program"] = json!(kind.name());
            value["seconds"] = json!(took);
            value["before"] = before;
            value["load"] = load.end();
            let name = value["part"].as_str().unwrap_or("?").to_string();
            let marked = if value["load"]["disturbed"].as_array().is_some_and(|why| !why.is_empty()) {
                ", disturbed"
            } else {
                ""
            };
            self.say(&format!("{name} {run}/{} {}: {took} s{marked}", self.runs, kind.name()));
            self.note(value)?;
        }
        Ok(())
    }

    /// Ends a program and says what it has left in its problem log.
    pub fn end(&self, scene: &Scene, program: Program, value: &mut Value) -> Done {
        value["in_front"] = json!(program.is_in_front());
        let left = program.close()?;
        value["had_to_be_stopped"] = json!(left);
        let log = scene.folder().join("config").join("logs").join("problems.log");
        if let Ok(text) = std::fs::read_to_string(&log) {
            value["problems"] = json!(text);
            let _ = std::fs::remove_file(log);
        }
        Ok(())
    }

    // ---- from the start of the process to the commits on the screen ----

    fn start(&mut self, run: usize, order: [Kind; 2]) -> Done {
        if run == 1 {
            for kind in order {
                // Makes what later starts find, such as the folder of WebView2.
                // This is the first start after a while but not a cold one.
                let scene = self.scene(kind, "start", &["shop"]);
                let program = scene.open()?;
                sleep(2500);
                program.close()?;
                sleep(1000);
            }
        }
        self.each(run, order, |gate, _, kind| {
            let scene = gate.scene(kind, "start", &["shop"]);
            to_front(gate.cover.window());
            sleep(300);
            let watch = Watch::start(expected(COMMITS))?;
            sleep(100);
            let mut program = scene.start()?;
            program.find_window()?;
            program.keep_on_top();
            sleep(3000);
            let shown = watch.end()?;
            settle(&program)?;
            if !program.is_uncovered(on_screen(&program, COMMITS)) {
                return Err("another window lies above it".into());
            }
            let mut value = start(&shown, program.started)?;
            value["part"] = json!("start");
            gate.end(&gate.scene(kind, "start", &["shop"]), program, &mut value)?;
            sleep(700);
            Ok(value)
        })
    }

    // ---- standing still: memory after 30 s, then processor time ----

    /// Both programs are open, so that while one is in front the other one is
    /// behind it. Each has its own job, so their time does not mix.
    fn idle(&mut self, run: usize, order: [Kind; 2]) -> Done {
        let before = self.quiet();
        let load = Load::start();
        let clock = Instant::now();
        let mut values = Vec::new();
        let mut programs = Vec::new();
        let shops = [self.place.own_shop(order[0])?, self.place.own_shop(order[1])?];
        for (kind, shop) in order.into_iter().zip(&shops) {
            programs.push(self.scene(kind, "idle", &[shop]).open()?);
        }
        sleep(30_000);
        for (kind, program) in order.into_iter().zip(&programs) {
            values.push(
                json!({ "part": "idle", "run": run, "program": kind.name(), "memory": program.memory() }),
            );
        }
        for program in &programs {
            program.keep_on_top();
            to_front(program.window);
            sleep(500);
            self.keep(program, "small")?;
        }
        let idle = self.idle * 1000;
        for state in ["one", "other", "minimised"] {
            match state {
                // The second one still lies on top of the first.
                "one" => drop(to_front(programs[1].window)),
                "other" => {
                    programs[0].keep_on_top();
                    to_front(programs[0].window);
                }
                _ => {
                    for program in &programs {
                        minimise(program);
                    }
                    to_front(self.cover.window());
                }
            }
            sleep(3000);
            let from: Vec<_> = programs
                .iter()
                .map(|program| (now(), program.processor(), program.processor_each()))
                .collect();
            sleep(idle);
            for (index, program) in programs.iter().enumerate() {
                let (used, started) = program.processor();
                let time = ms(from[index].0, now());
                // What goes on all the time, without the Git that looks for new
                // commits once a minute and all it starts. That is gone again,
                // so that only the ticks of all together tell of it.
                let each = program.processor_each();
                let own = |by: usize| -> f64 {
                    from[index].2.iter().filter_map(|(id, before)| Some(each.get(id)?[by] - before[by])).sum()
                };
                let git = (used - from[index].1 .0 - own(0)).max(0.);
                let percent = (own(1) + git) / time * 100.;
                let own = own(1) / time * 100.;
                let name = match (state, index) {
                    ("minimised", _) => "minimised",
                    ("one", 1) | ("other", 0) => "front",
                    _ => "behind",
                };
                values[index][name] = json!({ "percent_of_a_core": round(percent), "without_git_percent": round(own), "processes_started": started - from[index].1 .1 });
            }
        }
        for (program, value) in programs.into_iter().zip(&mut values) {
            let scene = self.scene(program.kind, "idle", &[]);
            self.end(&scene, program, value)?;
        }
        let load = load.end();
        for mut value in values {
            value["seconds"] = json!(clock.elapsed().as_secs());
            value["before"] = before.clone();
            value["load"] = load.clone();
            self.note(value)?;
        }
        self.say(&format!("idle {run}/{}: {} s", self.runs, clock.elapsed().as_secs()));
        Ok(())
    }

    // ---- a very long history, a long file, a busy terminal ----

    fn big(&mut self, _: usize, kind: Kind) -> Done<Value> {
        let mut value = json!({ "part": "big" });
        to_front(self.cover.window());
        sleep(300);
        let watch = Watch::start(expected(history(kind)))?;
        sleep(100);
        let mut program = self.scene(kind, "big", &["rust"]).start()?;
        program.find_window()?;
        program.keep_on_top();
        // Git takes some seconds to put this many commits in order.
        sleep(15_000);
        value["start"] = start(&watch.end()?, program.started)?;
        settle(&program)?;
        sleep(15_000);
        value["memory"] = program.memory();
        self.keep(&program, "history")?;
        // Now, and not after the long file, of which web keeps much.
        self.show_terminal(&program, "big")?;
        sleep(5000);
        value["memory_terminal"] = program.memory();
        program.click(SHOW_TERMINAL.0, SHOW_TERMINAL.1);
        sleep(700);

        // Near the top nothing has to be read any more. 3 s down, 3 s up.
        value["history"] = self.scrolled(&program, history(kind), EMPTY_HISTORY, || {
            let (from, _) = scroll(&program, IN_HISTORY, 2000, 3000);
            // Not quite back to the top, where nothing would move any more.
            (from, scroll(&program, IN_HISTORY, -2000, 2900).1)
        })?;
        // Fast and on, past what web has read at first.
        value["history_far"] = self
            .scrolled(&program, history(kind), EMPTY_HISTORY, || scroll(&program, IN_HISTORY, 8000, 4000))?;
        self.keep(&program, "history-far")?;
        scroll(&program, IN_HISTORY, -60_000, 1500);
        sleep(1000);

        // A click on each of twelve commits until its details are there.
        value["click"] = clicks(&program, 12)?;
        self.keep(&program, "details")?;

        // The changes of a file with 50,000 lines.
        let (x, y) = row(1);
        program.click(x, y);
        sleep(700);
        let watch = Watch::start(on_screen(&program, DIFF))?;
        sleep(100);
        let opened = program.click(FIRST_FILE.0, FIRST_FILE.1);
        sleep(6000);
        value["open_file"] = asked_for(&watch.end()?, &[opened], now());
        value["memory_file"] = program.memory();
        self.keep(&program, "file")?;
        // Opening leaves much behind that web only throws away a while later.
        sleep(24_000);
        value["memory_file_later"] = program.memory();
        value["file"] = self.scrolled(&program, DIFF, EMPTY_DIFF, || {
            let (from, _) = scroll(&program, IN_DIFF, 2000, 3000);
            (from, scroll(&program, IN_DIFF, 8000, 3000).1)
        })?;
        program.click(BACK.0, BACK.1);
        sleep(4000);
        value["memory_closed"] = program.memory();

        // The terminal: keys, and output without end.
        self.show_terminal(&program, "big")?;
        sleep(1000);
        program.click(IN_TERMINAL.0, IN_TERMINAL.1);
        sleep(500);
        value["key_terminal"] = keys(&program, TERMINAL)?;
        self.keep(&program, "terminal")?;
        let flood = self.place.folder(kind, "big").join("shell").join("flood");
        std::fs::write(&flood, "").map_err(|e| e.to_string())?;
        sleep(700);
        value["terminal"] = self.scrolled(&program, TERMINAL, EMPTY_TERMINAL, || {
            let from = now();
            sleep(6000);
            (from, now())
        })?;
        self.keep(&program, "flood")?;
        std::fs::remove_file(&flood).map_err(|e| e.to_string())?;
        sleep(500);
        program.click(SHOW_TERMINAL.0, SHOW_TERMINAL.1);
        sleep(500);

        // The commit box, last because it stays as it is.
        let (x, y) = row(0);
        program.click(x, y);
        sleep(700);
        program.click(IN_DESCRIPTION.0, IN_DESCRIPTION.1);
        sleep(500);
        value["key_commit"] = keys(&program, DESCRIPTION)?;
        self.keep(&program, "commit")?;
        let scene = self.scene(kind, "big", &["rust"]);
        self.end(&scene, program, &mut value)?;
        Ok(value)
    }

    fn show_terminal(&self, program: &Program, scene: &str) -> Done {
        program.click(SHOW_TERMINAL.0, SHOW_TERMINAL.1);
        let there = self.place.folder(program.kind, scene).join("shell").join("shell");
        for _ in 0..100 {
            if there.exists() {
                return Ok(());
            }
            sleep(50);
        }
        Err("no shell was started".into())
    }

    /// Watches a part of the window while `act` moves it.
    fn scrolled(
        &self,
        program: &Program,
        area: [i32; 4],
        empty: usize,
        act: impl FnOnce() -> (i64, i64),
    ) -> Done<Value> {
        let area = on_screen(program, area);
        let watch = Watch::start(area)?;
        sleep(100);
        let (used, clock) = (program.processor_ms(), now());
        let time = act();
        let used = (program.processor_ms() - used) / ms(clock, now()) * 100.;
        let free = program.is_uncovered(area);
        let shown = watch.end()?;
        let mut value = frames(&shown, time, self.refresh, empty);
        value["processor_percent"] = json!(round(used));
        value["covered"] = json!(!free);
        value["in_front"] = json!(program.is_in_front());
        value["from_to"] = json!([time.0, time.1]);
        Ok(value)
    }

    // ---- 2,000 letters while the history is read ----

    fn typing(&mut self, _: usize, kind: Kind) -> Done<Value> {
        let mut value = json!({ "part": "typing" });
        let scene = self.scene(kind, "typing", &["rust"]);
        let program = scene.open()?;
        sleep(1500);
        let mut seed = 99u32;
        let mut text = String::new();
        while text.len() < 2000 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            // No space after a space: a field may not care, a shell neither, but
            // this way every place in the text is unlike its neighbours.
            let letter = b"abcdefghijklmnopqrstuvwxyz0123456789 "[(seed >> 16) as usize % 37] as char;
            if !(letter == ' ' && (text.is_empty() || text.ends_with(' ') || text.len() == 1999)) {
                text.push(letter);
            }
        }
        program.click(IN_DESCRIPTION.0, IN_DESCRIPTION.1);
        sleep(300);
        let (read, took) = type_all(&self.place, &program, &text, 2, true)?;
        sleep(2500);
        let state =
            std::fs::read_to_string(scene.folder().join("config").join("ui-state.json")).unwrap_or_default();
        let state: Value = serde_json::from_str(&state).unwrap_or_default();
        let draft =
            state["values"].as_object().into_iter().flatten().find(|(key, _)| key.starts_with("gg.draft."));
        let got = draft.and_then(|(_, draft)| draft["description"].as_str()).unwrap_or_default().to_string();
        value["commit"] = compared(&text, &got, read, took);

        self.show_terminal(&program, "typing")?;
        sleep(1000);
        program.click(IN_TERMINAL.0, IN_TERMINAL.1);
        sleep(300);
        let (read, took) = type_all(&self.place, &program, &text, 2, true)?;
        sleep(1500);
        let got = std::fs::read(scene.shell().join("typed")).unwrap_or_default();
        value["terminal"] = compared(&text, &without_answers(&got), read, took);
        self.end(&self.scene(kind, "typing", &["rust"]), program, &mut value)?;
        Ok(value)
    }

    // ---- three repositories, and ten minutes of use in one ----

    fn long_use(&mut self, _: usize, kind: Kind) -> Done<Value> {
        let mut value = json!({ "part": "use" });
        let program = self.scene(kind, "use", &["shop", "ripgrep", "rust"]).open()?;
        sleep(2000);
        // Each is looked at once: what was never in front may not be read yet.
        for tab in [(215, 25), (340, 25), (440, 25)] {
            program.click(tab.0, tab.1);
            sleep(2000);
        }
        self.keep(&program, "three")?;
        sleep(24_000);
        value["memory_three"] = program.memory();

        let (head, text) = (on_screen(&program, DIFF_HEAD), on_screen(&program, DIFF));
        let mut opened = 0;
        for page in 0..3 {
            for index in 2..19 {
                if page == 2 && index == 18 {
                    break; // that makes fifty
                }
                let (x, y) = row(index);
                program.click(x, y);
                sleep(220);
                let before = crate::scene::grab(head)?.2;
                program.click(FIRST_FILE.0, FIRST_FILE.1);
                sleep(300);
                // Whoever needs longer gets it: a file counts once its lines are
                // there, and both have to have opened the same ones.
                let clock = Instant::now();
                loop {
                    if crate::scene::grab(head)?.2 != before && is_filled(&crate::scene::grab(text)?) {
                        opened += 1;
                        break;
                    }
                    if clock.elapsed() > Duration::from_secs(3) {
                        break;
                    }
                    sleep(30);
                }
                if page == 0 && index == 2 {
                    self.keep(&program, "part")?;
                }
                program.click(BACK.0, BACK.1);
                sleep(120);
            }
            // Seventeen rows, which is not a whole number of notches.
            let by = -(17 * 28 * 12 / 10);
            program.wheel(IN_HISTORY.0, IN_HISTORY.1, by);
            sleep(400);
        }
        value["files_opened"] = json!(opened);
        scroll(&program, IN_HISTORY, 8000, 6000);
        scroll(&program, IN_HISTORY, -16_000, 4000);
        sleep(15_000);
        value["memory_after"] = program.memory();
        self.keep(&program, "after")?;
        let grown = ["private_mb", "private_ws_mb"].map(|name| {
            round(
                value["memory_after"][name].as_f64().unwrap_or(0.)
                    - value["memory_three"][name].as_f64().unwrap_or(0.),
            )
        });
        value["grown"] = json!({ "private_mb": grown[0], "private_ws_mb": grown[1] });
        let scene = self.scene(kind, "use", &["shop", "ripgrep", "rust"]);
        self.end(&scene, program, &mut value)?;
        Ok(value)
    }

    // ---- what the native program does for one frame, by its own marks ----

    fn work(&mut self, _: usize, kind: Kind) -> Done<Value> {
        let mut value = json!({ "part": "work" });
        let file = self.place.out.join("marks");
        let _ = std::fs::remove_file(&file);
        let mut scene = self.scene(kind, "work", &["rust"]);
        (scene.marks, scene.vars) = (true, vec![("GATE_MARKS", file.display().to_string())]);
        let program = scene.open()?;
        let shell = scene.shell();
        sleep(15_000);
        let mut times = vec![];
        // Also from outside, to compare with what GPUI says it has handed over.
        let watch = Watch::start(on_screen(&program, history(kind)))?;
        sleep(100);
        let (from, _) = scroll(&program, IN_HISTORY, 2000, 3000);
        times.push(("history", from, scroll(&program, IN_HISTORY, -2000, 3000).1));
        let seen = frames(&watch.end()?, (from, times[0].2), self.refresh, usize::MAX);
        let watched = (from, times[0].2);
        let (from, to) = scroll(&program, IN_HISTORY, 8000, 4000);
        times.push(("history_far", from, to));
        scroll(&program, IN_HISTORY, -60_000, 1500);
        sleep(700);
        let (x, y) = row(1);
        program.click(x, y);
        sleep(700);
        program.click(FIRST_FILE.0, FIRST_FILE.1);
        sleep(3000);
        let (from, _) = scroll(&program, IN_DIFF, 2000, 3000);
        times.push(("file", from, scroll(&program, IN_DIFF, 8000, 3000).1));
        program.click(BACK.0, BACK.1);
        sleep(300);
        self.show_terminal(&program, "work")?;
        sleep(1000);
        std::fs::write(shell.join("flood"), "").map_err(|e| e.to_string())?;
        sleep(700);
        let from = now();
        sleep(6000);
        times.push(("terminal", from, now()));
        let _ = std::fs::remove_file(shell.join("flood"));
        sleep(1200);
        let marks = std::fs::read_to_string(&file).unwrap_or_default();
        let handed_over = marks
            .lines()
            .filter_map(|line| line.strip_prefix("present ")?.split(' ').next()?.parse::<i64>().ok())
            .filter(|when| crate::screen::ms(watched.0, *when) > 250. && *when <= watched.1)
            .count();
        value["second_look"] = json!({ "handed_over_by_gpui": handed_over, "pictures_seen": seen["pictures"], "merged": seen["tool_merged"] });
        for (name, from, to) in times {
            let (draw, both) = work_of(&marks, from, to);
            value[name] = json!({ "draw_ms": spread(&draw), "work_ms": spread(&both), "over_8_ms": both.iter().filter(|ms| **ms > 8.).count() });
        }
        self.end(&self.scene(kind, "work", &["rust"]), program, &mut value)?;
        let _ = std::fs::remove_file(file);
        Ok(value)
    }
}

/// Drawing and handing over of each frame. Every `present` belongs to the
/// `draw` before it.
fn work_of(marks: &str, from: i64, to: i64) -> (Vec<f64>, Vec<f64>) {
    let (mut draws, mut both) = (Vec::new(), Vec::new());
    for line in marks.lines() {
        let mut parts = line.split(' ');
        let (Some(what), Some(Ok(when)), Some(Ok(took))) =
            (parts.next(), parts.next().map(str::parse::<i64>), parts.next().map(str::parse::<f64>))
        else {
            continue;
        };
        if when < from || when > to {
            continue;
        }
        if what == "draw" {
            draws.push(took);
            both.push(took);
        } else if let Some(last) = both.last_mut() {
            *last += took;
        }
    }
    (draws, both)
}

/// Whether a file shows its lines: a good part of the lines of pixels is not
/// empty. While it says "Loading…" only a few are.
fn is_filled((width, _, pixels): &(u32, u32, Vec<u8>)) -> bool {
    let lines = pixels.chunks_exact(*width as usize * 4);
    let all = lines.len();
    lines.filter(|line| line.as_chunks::<4>().0.iter().any(|pixel| pixel != &line[..4])).count() > all / 4
}

/// Forty letters at uneven times, each until it can be seen.
pub fn keys(program: &Program, area: [i32; 4]) -> Done<Value> {
    Ok(keys_and_when(program, area)?.0)
}

/// Also when each was sent.
pub fn keys_and_when(program: &Program, area: [i32; 4]) -> Done<(Value, Vec<i64>)> {
    let watch = Watch::start(on_screen(program, area))?;
    sleep(100);
    let mut asked = Vec::new();
    for index in 0..40u64 {
        asked.push(program.key(b"MWHKDBNGX"[index as usize % 9].into()));
        // Less than it takes until a caret blinks.
        sleep(130 + index * 37 % 79);
    }
    let end = now();
    Ok((asked_for(&watch.end()?, &asked, end), asked))
}

/// Clicks on so many commits one after the other, from the third, and how long
/// until their details are there.
pub fn clicks(program: &Program, count: i32) -> Result<Value, String> {
    let watch = Watch::start(on_screen(program, DETAILS))?;
    sleep(100);
    let mut asked = Vec::new();
    for index in 2..2 + count {
        let (x, y) = row(index);
        asked.push(program.click(x, y));
        sleep(520);
    }
    let end = now();
    Ok(asked_for(&watch.end()?, &asked, end))
}

/// One letter `every` so many milliseconds. Meanwhile, if wanted, a branch comes
/// and goes, and each time the whole history is read again. A zero is no letter,
/// only its time.
pub fn type_all(
    place: &Place,
    program: &Program,
    text: &str,
    every: u64,
    with_branches: bool,
) -> Done<(usize, f64)> {
    let repo = place.repo("rust");
    let config = place.world.join("gitconfig");
    let stop = std::sync::atomic::AtomicBool::new(!with_branches);
    std::thread::scope(|scope| {
        let branches = scope.spawn(|| {
            let mut times = 0;
            while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                let what: &[&str] = if times % 2 == 0 {
                    &["branch", "gate-typing", "HEAD~30"]
                } else {
                    &["branch", "-D", "gate-typing"]
                };
                if git(&repo, &config, what) {
                    times += 1;
                }
                sleep(700);
            }
            git(&repo, &config, &["branch", "-D", "gate-typing"]);
            times
        });
        let clock = now();
        let letters: Vec<u8> = text.to_uppercase().into_bytes();
        steadily(every as i64, letters.len() as u64 * every + 200, |index| {
            if let Some(letter @ 1..) = letters.get(index as usize) {
                program.key(u16::from(*letter));
            }
        });
        let took = ms(clock, now());
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        Ok((branches.join().map_err(|_| "git failed")?, took))
    })
}

fn asked_for(shown: &[crate::screen::Shown], asked: &[i64], end: i64) -> Value {
    let (first, complete, none) = answers(shown, asked, end);
    json!({ "first_ms": spread(&first), "complete_ms": spread(&complete), "without_an_answer": none,
        "all_first_ms": first.iter().map(|ms| round(*ms)).collect::<Vec<_>>(),
        "all_complete_ms": complete.iter().map(|ms| round(*ms)).collect::<Vec<_>>(),
        "median_ms": round(at(&complete, 0.5)) })
}

pub fn minimise(program: &Program) {
    use windows::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_SHOWMINNOACTIVE};
    unsafe {
        let _ = ShowWindow(program.window, SW_SHOWMINNOACTIVE);
    }
}

pub fn git(repo: &Path, config: &Path, what: &[&str]) -> bool {
    let mut command = Command::new("git.exe");
    command.arg("-C").arg(repo).args(what).env("GIT_CONFIG_GLOBAL", config);
    command.output().is_ok_and(|output| output.status.success())
}

/// What a console says by itself, such as where the cursor is, is not typed.
fn without_answers(bytes: &[u8]) -> String {
    let (mut text, mut inside) = (String::new(), false);
    for byte in bytes {
        match byte {
            0x1b => inside = true,
            b'[' if inside => {}
            b'@'..=b'~' if inside => inside = false,
            _ if inside => {}
            _ => text.push(char::from(*byte)),
        }
    }
    text
}

fn compared(typed: &str, got: &str, read: usize, took: f64) -> Value {
    let same = typed.bytes().zip(got.bytes()).take_while(|(a, b)| a == b).count();
    let sorted = |text: &str| {
        let mut letters = text.as_bytes().to_vec();
        letters.sort_unstable();
        letters
    };
    json!({
        "typed": typed.len(),
        "arrived": got.len(),
        "right": typed == got,
        "first_difference": if typed == got { Value::Null } else { json!(same) },
        "only_another_order": typed != got && sorted(typed) == sorted(got),
        "history_read_again": read,
        "took_ms": round(took),
    })
}

fn animations() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::*;
    let mut on = windows::core::BOOL(0);
    unsafe {
        let _ = SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&raw mut on).cast()),
            Default::default(),
        );
    }
    on.as_bool()
}

fn wheel_lines() -> u32 {
    use windows::Win32::UI::WindowsAndMessaging::*;
    let mut lines = 0u32;
    unsafe {
        let _ = SystemParametersInfoW(
            SPI_GETWHEELSCROLLLINES,
            0,
            Some((&raw mut lines).cast()),
            Default::default(),
        );
    }
    lines
}
