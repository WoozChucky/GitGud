//! Makes one page of the raw data: median, smallest and largest of the runs,
//! and what that means for the budgets of the design.

use std::fmt::Write;
use std::path::Path;

use serde_json::Value;

use crate::measure::{at, fell_behind};

/// What is taken from the runs: name, part, where it is in the data, unit.
const ROWS: [(&str, &str, &str, &str); 61] = [
    ("Start, small repository: window seen", "start", "/window_ms", "ms"),
    ("Start, small repository: commits on the screen", "start", "/complete_ms", "ms"),
    ("Start, 350,000 commits: commits on the screen", "big", "/start/complete_ms", "ms"),
    ("Memory, private, small repository after 30 s", "idle", "/memory/private_mb", "MB"),
    ("Memory, private working set, the same", "idle", "/memory/private_ws_mb", "MB"),
    ("Memory, private, 350,000 commits after 30 s", "big", "/memory/private_mb", "MB"),
    ("Memory, private working set, the same", "big", "/memory/private_ws_mb", "MB"),
    (
        "Memory, private, with the changes of a file of 50,000 lines, after 6 s",
        "big",
        "/memory_file/private_mb",
        "MB",
    ),
    ("Memory, private working set, the same", "big", "/memory_file/private_ws_mb", "MB"),
    ("Memory, private, with that file, after 30 s", "big", "/memory_file_later/private_mb", "MB"),
    ("Memory, private working set, the same", "big", "/memory_file_later/private_ws_mb", "MB"),
    ("Memory, private, that file closed again", "big", "/memory_closed/private_mb", "MB"),
    ("Memory, private working set, the same", "big", "/memory_closed/private_ws_mb", "MB"),
    (
        "Memory, private, 350,000 commits and a terminal, without its shell",
        "big",
        "/memory_terminal/private_mb",
        "MB",
    ),
    ("Memory, private working set, the same", "big", "/memory_terminal/private_ws_mb", "MB"),
    ("Memory, private, three repositories after 30 s", "use", "/memory_three/private_mb", "MB"),
    ("Memory, private working set, the same", "use", "/memory_three/private_ws_mb", "MB"),
    ("Memory, private, then 50 files and much scrolling", "use", "/memory_after/private_mb", "MB"),
    ("Memory, private working set, the same", "use", "/memory_after/private_ws_mb", "MB"),
    ("Grown by that, private", "use", "/grown/private_mb", "MB"),
    ("Grown by that, private working set", "use", "/grown/private_ws_mb", "MB"),
    ("Memory, private, small repository and a host, after 30 s", "pages", "/memory_before/private_mb", "MB"),
    ("Memory, private working set, the same", "pages", "/memory_before/private_ws_mb", "MB"),
    ("Memory, private, every page opened once and closed", "pages", "/memory_after/private_mb", "MB"),
    ("Memory, private working set, the same", "pages", "/memory_after/private_ws_mb", "MB"),
    ("Grown by that, private", "pages", "/grown/private_mb", "MB"),
    ("Grown by that, private working set", "pages", "/grown/private_ws_mb", "MB"),
    ("Processor while idle, in front", "idle", "/front/percent_of_a_core", "% of a core"),
    ("Processor while idle, behind another window", "idle", "/behind/percent_of_a_core", "% of a core"),
    ("Processor while idle, minimised", "idle", "/minimised/percent_of_a_core", "% of a core"),
    (
        "The same without the Git it runs once a minute, in front",
        "idle",
        "/front/without_git_percent",
        "% of a core",
    ),
    ("Behind another window", "idle", "/behind/without_git_percent", "% of a core"),
    ("Minimised", "idle", "/minimised/without_git_percent", "% of a core"),
    ("Scrolling the history: between two pictures, 99 %", "big", "/history/p99", "ms"),
    ("Scrolling the history: refreshes without a new picture", "big", "/history/share_without_percent", "%"),
    ("Scrolling the history: longest standstill", "big", "/history/max", "ms"),
    ("Scrolling the history: pictures with a hole", "big", "/history/pictures_with_a_hole", ""),
    ("Scrolling the history: way it moved", "big", "/history/moved_px", "px"),
    ("Scrolling the history: processor", "big", "/history/processor_percent", "% of a core"),
    ("Fast and far down: refreshes without a new picture", "big", "/history_far/share_without_percent", "%"),
    ("Fast and far down: longest standstill", "big", "/history_far/max", "ms"),
    ("Fast and far down: way it got in the same time", "big", "/history_far/moved_px", "px"),
    ("Scrolling the long file: between two pictures, 99 %", "big", "/file/p99", "ms"),
    ("Scrolling the long file: refreshes without a new picture", "big", "/file/share_without_percent", "%"),
    ("Scrolling the long file: longest standstill", "big", "/file/max", "ms"),
    ("Scrolling the long file: way it moved", "big", "/file/moved_px", "px"),
    ("Scrolling the long file: processor", "big", "/file/processor_percent", "% of a core"),
    ("Busy terminal: between two pictures, 99 %", "big", "/terminal/p99", "ms"),
    ("Busy terminal: refreshes without a new picture", "big", "/terminal/share_without_percent", "%"),
    ("Busy terminal: longest standstill", "big", "/terminal/max", "ms"),
    ("Busy terminal: processor, with what prints", "big", "/terminal/processor_percent", "% of a core"),
    ("Click on a commit until something changes, median", "big", "/click/first_ms/p50", "ms"),
    ("Click on a commit until all details are there, median", "big", "/click/complete_ms/p50", "ms"),
    ("The same, slowest of twelve", "big", "/click/complete_ms/max", "ms"),
    ("Click on the long file until its changes are there", "big", "/open_file/complete_ms/max", "ms"),
    ("Key in the commit box until it is seen, median", "big", "/key_commit/first_ms/p50", "ms"),
    ("The same, 90 % of the keys", "big", "/key_commit/first_ms/p90", "ms"),
    ("Key in the terminal until it is seen, median", "big", "/key_terminal/first_ms/p50", "ms"),
    ("The same, 90 % of the keys", "big", "/key_terminal/first_ms/p90", "ms"),
    ("Files opened, of 50", "use", "/files_opened", ""),
    ("Keys that nothing came of", "big", "/key_commit/without_an_answer", ""),
];

struct Runs {
    all: Vec<Value>,
}

/// Why a run does not count as quiet.
fn disturbed(run: &Value) -> Vec<String> {
    let mut why: Vec<String> = run["load"]["disturbed"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(String::from)
        .collect();
    if run["in_front"] == false && run["part"] != "idle" {
        why.push("another window took the keyboard".into());
    }
    for scene in ["history", "history_far", "file", "terminal"] {
        if run[scene]["covered"] == true {
            why.push(format!("something lay above the window ({scene})"));
        }
        if fell_behind(&run[scene]) {
            why.push(format!("the tool did not keep up ({scene})"));
        }
    }
    why
}

impl Runs {
    /// The runs of a part, without disturbed ones as long as three are left.
    fn of(&self, part: &str, program: &str) -> (Vec<&Value>, usize) {
        let all: Vec<&Value> = self
            .all
            .iter()
            .filter(|run| run["part"] == part && run["program"] == program && run["failed"].is_null())
            .collect();
        let quiet: Vec<&Value> = all.iter().filter(|run| disturbed(run).is_empty()).copied().collect();
        let bad = all.len() - quiet.len();
        if quiet.len() >= 3 {
            (quiet, 0)
        } else {
            (all, bad)
        }
    }

    fn values(&self, part: &str, program: &str, path: &str) -> (Vec<f64>, usize) {
        let (runs, bad) = self.of(part, program);
        (runs.iter().filter_map(|run| run.pointer(path)?.as_f64()).collect(), bad)
    }

    fn cell(&self, part: &str, program: &str, path: &str) -> String {
        let (values, bad) = self.values(part, program, path);
        if values.is_empty() {
            return "–".into();
        }
        let mark = if bad > 0 { format!(" !{bad}") } else { String::new() };
        format!(
            "**{}** ({} to {}, n={}){mark}",
            short(at(&values, 0.5)),
            short(at(&values, 0.)),
            short(at(&values, 1.)),
            values.len()
        )
    }

    fn median(&self, part: &str, program: &str, path: &str) -> Option<f64> {
        let (values, _) = self.values(part, program, path);
        (!values.is_empty()).then(|| at(&values, 0.5))
    }

    /// The gaps of all runs together: one run has too few for 99 %.
    fn gaps(&self, program: &str, scene: &str) -> Vec<f64> {
        let (runs, _) = self.of("big", program);
        runs.iter()
            .flat_map(|run| run[scene]["gaps_ms"].as_array().into_iter().flatten().filter_map(Value::as_f64))
            .collect()
    }
}

fn short(value: f64) -> String {
    if value.abs() >= 100. {
        format!("{value:.0}")
    } else if value.abs() >= 10. {
        format!("{value:.1}")
    } else {
        format!("{value:.2}")
    }
}

pub fn write(out: &Path) -> Result<(), String> {
    let raw = std::fs::read_to_string(out.join("raw.jsonl")).map_err(|e| e.to_string())?;
    let all: Vec<Value> = raw.lines().filter_map(|line| serde_json::from_str(line).ok()).collect();
    let computer = all.iter().rfind(|line| line["part"] == "computer").cloned().unwrap_or_default();
    let runs = Runs { all };
    let mut text = page(&runs, &computer);
    text += &notes(&runs);
    std::fs::write(out.join("summary.md"), &text).map_err(|e| e.to_string())?;
    println!("\n{text}\nWritten to {}", out.join("summary.md").display());
    Ok(())
}

fn page(runs: &Runs, computer: &Value) -> String {
    let limit = computer["budget_gap_ms"].as_f64().unwrap_or(18.7);
    let mut text = String::from("# Web and native, measured from outside\n\n");
    let _ = writeln!(
        text,
        "Median (smallest to largest, number of runs). `!2` means that two of these runs were disturbed and are only \
         counted because fewer than three quiet ones are left: **such a number decides nothing.** The screen shows a \
         picture every {} ms; animations of Windows are {}.\n",
        computer["refresh_ms"],
        if computer["animations_of_windows"] == true { "on" } else { "off" }
    );
    text += "## Budgets\n\n| What | Budget | Native | |\n|---|---|---|---|\n";
    let mut budget = |what: &str, wanted: String, got: Option<f64>, unit: &str, kept: bool, sure: bool| {
        let Some(got) = got else {
            let _ = writeln!(text, "| {what} | {wanted} | not measured | |");
            return;
        };
        let word = match (kept, sure) {
            (true, true) => "kept",
            (false, true) => "**missed**",
            _ => "undecided: the runs were disturbed",
        };
        let _ = writeln!(text, "| {what} | {wanted} | {} {unit} | {word} |", short(got));
    };
    let sure = |part: &str| ["web", "native"].iter().all(|program| runs.of(part, program).1 == 0);
    for (name, scene) in [("history", "history"), ("long file", "file"), ("busy terminal", "terminal")] {
        let gaps = runs.gaps("native", scene);
        let got = (!gaps.is_empty()).then(|| at(&gaps, 0.99));
        let name = format!("Scrolling, {name}: between two pictures, 99 % of all runs together");
        budget(&name, format!("at most {limit} ms"), got, "ms", got <= Some(limit), sure("big"));
    }
    for (name, scene) in [("history", "history"), ("long file", "file"), ("busy terminal", "terminal")] {
        let got = runs.median("work", "native", &format!("/{scene}/work_ms/p99"));
        let sure = runs.of("work", "native").1 == 0;
        budget(
            &format!("Work for a frame, {name}, 99 %"),
            "at most 8 ms".into(),
            got,
            "ms",
            got <= Some(8.),
            sure,
        );
    }
    let got = runs.median("start", "native", "/complete_ms");
    budget(
        "Commits on the screen, warm start",
        "at most 400 ms".into(),
        got,
        "ms",
        got <= Some(400.),
        sure("start"),
    );
    for (name, path) in [("private", "/memory/private_mb"), ("private working set", "/memory/private_ws_mb")]
    {
        let got = runs.median("idle", "native", path);
        let half = runs.median("idle", "web", path).unwrap_or(0.) / 2.;
        // Memory does not depend on what others do.
        budget(
            &format!("Memory, small repository, idle, {name}"),
            if half > 0. {
                format!("under {} MB, half of web", short(half))
            } else {
                "under half of web".into()
            },
            got,
            "MB",
            got < Some(half),
            true,
        );
    }
    for state in ["front", "behind", "minimised"] {
        let got = runs.median("idle", "native", &format!("/{state}/percent_of_a_core"));
        budget(
            &format!("Processor while idle, {state}"),
            "at most 1 % of a core".into(),
            got,
            "%",
            got <= Some(1.),
            sure("idle"),
        );
    }

    text += "\n## Was it the same work?\n\n";
    for (name, path) in [("history", "/history/moved_px"), ("long file", "/file/moved_px")] {
        if let (Some(web), Some(native)) =
            (runs.median("big", "web", path), runs.median("big", "native", path))
        {
            let same = (web / native.max(1.) - 1.).abs() < 0.1;
            let word = if same { "yes" } else { "**NO: the numbers of this scene must not be compared**" };
            let _ = writeln!(
                text,
                "- {name}: web moved {web:.0} px and native {native:.0} px for the same wheel: {word}"
            );
        }
    }
    if let (Some(web), Some(native)) =
        (runs.median("use", "web", "/files_opened"), runs.median("use", "native", "/files_opened"))
    {
        let word = if web == 50. && native == 50. { "yes" } else { "**NO**" };
        let _ = writeln!(text, "- files opened and seen: web {web:.0}, native {native:.0} of 50: {word}");
    }
    text += "\n## Hard stops\n\n";
    let mut stops = Vec::new();
    let situations = [
        ("idle", "/memory"),
        ("big", "/memory"),
        ("big", "/memory_file"),
        ("big", "/memory_file_later"),
        ("big", "/memory_terminal"),
        ("big", "/memory_closed"),
        ("use", "/memory_three"),
        ("use", "/memory_after"),
        ("pages", "/memory_before"),
        ("pages", "/memory_after"),
    ];
    for (part, path) in situations {
        for kind in ["private_mb", "private_ws_mb"] {
            let path = format!("{path}/{kind}");
            if let (Some(web), Some(native)) =
                (runs.median(part, "web", &path), runs.median(part, "native", &path))
            {
                if native > web {
                    stops.push(format!(
                        "more memory than web: {part}{path}, {} instead of {} MB",
                        short(native),
                        short(web)
                    ));
                }
            }
        }
    }
    for state in ["front", "behind", "minimised"] {
        if let Some(got) =
            runs.median("idle", "native", &format!("/{state}/percent_of_a_core")).filter(|got| *got > 3.)
        {
            stops.push(format!("{} % of a core while idle, {state}", short(got)));
        }
    }
    for run in runs.all.iter().filter(|run| run["program"] == "native") {
        for place in ["commit", "terminal"] {
            if run["part"] == "typing" && run[place]["right"] == false {
                stops.push(format!(
                    "typing in the {place} lost or moved something: run {}, {}",
                    run["run"], run[place]
                ));
            }
        }
        if let Some(problem) = run["failed"].as_str() {
            stops.push(format!("a run failed, look at why: {} {}, {problem}", run["part"], run["run"]));
        }
        if let Some(problems) = run["problems"].as_str() {
            stops.push(format!(
                "its problem log is not empty: {} {}, {}",
                run["part"],
                run["run"],
                problems.trim()
            ));
        }
    }
    if stops.is_empty() {
        text += "None of those that numbers can show.";
    }
    for stop in &stops {
        let _ = writeln!(text, "- {stop}");
    }
    text += " Whether scrolling *visibly* drops frames is for eyes: the lines about standstills below say where to look.\n\n";
    text
}

fn notes(runs: &Runs) -> String {
    let mut text = String::from(
        "## All numbers\n\n| What | Unit | Web | Native | Native / web |\n|---|---|---|---|---|\n",
    );
    for (name, part, path, unit) in ROWS {
        let share = match (runs.median(part, "web", path), runs.median(part, "native", path)) {
            (Some(web), Some(native)) if web > 0. => format!("{:.2}", native / web),
            _ => String::new(),
        };
        let _ = writeln!(
            text,
            "| {name} | {unit} | {} | {} | {share} |",
            runs.cell(part, "web", path),
            runs.cell(part, "native", path)
        );
    }
    for (name, scene) in [("history", "history"), ("long file", "file"), ("busy terminal", "terminal")] {
        let [web, native] = ["web", "native"].map(|program| {
            let gaps = runs.gaps(program, scene);
            if gaps.is_empty() {
                "–".into()
            } else {
                format!("{} (n={})", short(at(&gaps, 0.99)), gaps.len())
            }
        });
        let _ = writeln!(
            text,
            "| Scrolling, {name}: 99 % of the gaps of all runs together | ms | {web} | {native} | |"
        );
    }
    for program in ["web", "native"] {
        let (typed, _) = runs.of("typing", program);
        let right = |place: &str| typed.iter().filter(|run| run[place]["right"] == true).count();
        let _ = writeln!(text, "\n{program}: 2,000 letters arrived whole and in order in {} of {} runs in the commit box, in {} of {} in the terminal.", right("commit"), typed.len(), right("terminal"), typed.len());
    }
    text += "\nWork of the native program for a frame, by its own marks (not comparable with anything of web):\n\n| Scene | half | 99 % | most | over 8 ms |\n|---|---|---|---|---|\n";
    for scene in ["history", "history_far", "file", "terminal"] {
        let cell = |path: &str| runs.cell("work", "native", &format!("/{scene}{path}"));
        let _ = writeln!(
            text,
            "| {scene} | {} | {} | {} | {} |",
            cell("/work_ms/p50"),
            cell("/work_ms/p99"),
            cell("/work_ms/max"),
            cell("/over_8_ms")
        );
    }
    text += "\n## Runs that were disturbed or went wrong\n\n";
    let mut none = true;
    for run in &runs.all {
        let mut why = disturbed(run);
        why.extend(run["failed"].as_str().map(|problem| format!("FAILED: {problem}")));
        why.extend(
            run["problems"]
                .as_str()
                .map(|problems| format!("problem log: {}", problems.trim().replace('\n', " / "))),
        );
        if run["program"].is_null() || why.is_empty() {
            continue;
        }
        none = false;
        let busiest: Vec<String> = run["load"]["busiest_percent_of_a_core"]
            .as_object()
            .into_iter()
            .flatten()
            .take(3)
            .map(|(name, used)| format!("{name} {used} %"))
            .collect();
        let _ = writeln!(
            text,
            "- {} {} {}: {}. Busiest: {}",
            run["part"].as_str().unwrap_or("?"),
            run["run"],
            run["program"].as_str().unwrap_or("?"),
            why.join("; "),
            busiest.join(", ")
        );
    }
    if none {
        text += "None.\n";
    }
    text
}
