//! Pure ASCII terminal renderer for `GraphFeed` (part 5a).
//!
//! Layout contract (from `ops::graph` / `gud_graph`): rows are newest-first;
//! every edge runs from its parent (`from`, the LARGER row index) up to its
//! child (`to`, smaller). Lane 0 is the first-parent spine; side branches
//! extend to the right. Drawing rules:
//!
//! - commit → `●` at its lane (bold, lane-colored);
//! - an edge runs vertically in its own lane between child and parent → `│`;
//! - where that lane is not the child's, the child's row carries a curve
//!   glyph (`╮` lane right / `╭` lane left); where it is not the parent's,
//!   the parent's row does (`╯` / `╰`). A curve on top of another line
//!   becomes a junction (`┤` / `├`).
//!
//! Simplification: curves over several columns show only their outer end.

use std::collections::HashMap;

use gud_git::ops::graph::{GraphFeed, GraphRow};

#[derive(Debug, Clone, Copy)]
pub struct RenderOpts {
    pub color: bool,
}

/// Render the feed as terminal lines (no trailing newlines).
pub fn graph_lines(feed: &GraphFeed, opts: &RenderOpts) -> Vec<String> {
    let rows = &feed.rows;
    if rows.is_empty() {
        return Vec::new();
    }
    let n = rows.len();
    let width =
        rows.iter().map(|r| r.lane).chain(feed.edges.iter().map(|e| e.lane)).max().unwrap_or(0) as usize + 1;

    // oid → row index (log oids are unique within a feed).
    let idx: HashMap<&str, usize> = rows.iter().enumerate().map(|(i, r)| (r.oid.as_str(), i)).collect();

    let mut dot: Vec<Vec<Option<u32>>> = vec![vec![None; width]; n];
    let mut via: Vec<Vec<Option<u32>>> = vec![vec![None; width]; n];
    let mut curve: Vec<Vec<Option<(char, u32)>>> = vec![vec![None; width]; n];

    for (i, r) in rows.iter().enumerate() {
        dot[i][r.lane as usize] = Some(r.lane);
    }
    for e in &feed.edges {
        let Some(&c) = idx.get(e.to_oid.as_str()) else { continue };
        // A parent beyond the limit: the line runs off the bottom.
        let p = idx.get(e.from_oid.as_str()).copied().unwrap_or(n);
        let lane = e.lane as usize;
        for row in via.iter_mut().take(p).skip(c + 1) {
            row[lane].get_or_insert(e.lane);
        }
        if e.lane != e.to_lane {
            curve[c][lane] = Some((if e.lane > e.to_lane { '╮' } else { '╭' }, e.lane));
        }
        if p < n && e.lane != e.from_lane {
            // Another line may leave the same row in this lane.
            let ch = if e.lane > e.from_lane { '╯' } else { '╰' };
            let glyph = if curve[p][lane].is_some() { junction(ch) } else { ch };
            curve[p][lane] = Some((glyph, e.lane));
        }
    }

    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);

    let mut out = Vec::with_capacity(n);
    for (i, r) in rows.iter().enumerate() {
        let mut band = String::with_capacity(width * 8);
        for l in 0..width {
            let cell = if let Some(lane) = dot[i][l] {
                Some(('●', lane_code(lane), true))
            } else if let Some((ch, lane)) = curve[i][l] {
                Some((if via[i][l].is_some() { junction(ch) } else { ch }, lane_code(lane), false))
            } else {
                via[i][l].map(|lane| ('│', lane_code(lane), false))
            };
            match cell {
                Some((ch, code, bold)) => {
                    if opts.color {
                        let sep = if bold { ";1" } else { "" };
                        band.push_str(&format!("\x1b[{code}{sep}m{ch}\x1b[0m"));
                    } else {
                        band.push(ch);
                    }
                }
                None => band.push(' '),
            }
        }
        let band = band.trim_end();

        let mut line = String::new();
        line.push_str(band);
        line.push(' ');
        let deco = decoration(r, feed);
        if !deco.is_empty() {
            line.push_str(&paint(&format!("({deco})"), 36, true, opts.color));
            line.push(' ');
        }
        line.push_str(&r.subject);
        if !r.author_name.is_empty() {
            let suffix = format!("  — {}, {}", r.author_name, rel_time(r.author_time, now));
            line.push_str(&paint(&suffix, 90, false, opts.color));
        }
        out.push(line);
    }
    out
}

/// A curve that meets a vertical line in the same cell.
fn junction(curve: char) -> char {
    if matches!(curve, '╮' | '╯' | '┤') {
        '┤'
    } else {
        '├'
    }
}

/// Ref decoration: `HEAD -> main` first, then other refs.
fn decoration(r: &GraphRow, feed: &GraphFeed) -> String {
    let mut parts: Vec<String> = Vec::new();
    if r.is_head {
        parts.push(match &feed.head_branch {
            Some(b) => format!("HEAD -> {b}"),
            None => "HEAD".to_string(),
        });
    }
    for ref_ in &r.refs {
        // The head branch is already shown via `HEAD -> ...`.
        if r.is_head && ref_.kind == "branch" && feed.head_branch.as_deref() == Some(ref_.name.as_str()) {
            continue;
        }
        parts.push(ref_.name.clone());
    }
    parts.join(", ")
}

fn lane_code(lane: u32) -> u8 {
    const PALETTE: [u8; 12] = [31, 32, 33, 34, 35, 36, 91, 92, 93, 94, 95, 96];
    PALETTE[(lane as usize) % PALETTE.len()]
}

fn paint(s: &str, code: u8, bold: bool, color: bool) -> String {
    if !color {
        return s.to_string();
    }
    if bold {
        format!("\x1b[{code};1m{s}\x1b[0m")
    } else {
        format!("\x1b[{code}m{s}\x1b[0m")
    }
}

/// Humanized "age" of a unix-seconds timestamp (pure, for tests).
pub fn rel_time(ts: i64, now: i64) -> String {
    let d = now.saturating_sub(ts);
    if d < 0 {
        return "in the future".to_string(); // clock skew
    }
    if d < 60 {
        return "just now".to_string();
    }
    let m = d / 60;
    if m < 60 {
        return plural(m, "min");
    }
    let h = d / 3600;
    if h < 24 {
        return plural(h, "hour");
    }
    let days = d / 86_400;
    if days < 7 {
        return plural(days, "day");
    }
    if days < 30 {
        return plural(days / 7, "week");
    }
    if days < 365 {
        return plural(days / 30, "month");
    }
    plural(days / 365, "year")
}

fn plural(n: i64, unit: &str) -> String {
    if n == 1 {
        format!("1 {unit} ago")
    } else {
        format!("{n} {unit}s ago")
    }
}

// ---- GitHub display helpers (Phase 5 part 5d) ----

use gud_integrations::models::{Issue, IssueState, PrState, PullRequest};

/// RFC3339 (`YYYY-MM-DDTHH:MM:SS` + `Z` or `±HH:MM`) → unix seconds.
/// Hand-rolled on purpose: the workspace carries no date dependency and the
/// integrations models deliberately keep raw provider strings.
/// Fractional seconds are ignored; anything unexpected → None (callers then
/// print the raw string).
pub fn rfc3339_to_epoch(s: &str) -> Option<i64> {
    let (date, rest) = s.split_once('T')?;
    let mut dp = date.split('-');
    let (y, m, d): (i64, i64, i64) =
        (dp.next()?.parse().ok()?, dp.next()?.parse().ok()?, dp.next()?.parse().ok()?);
    if dp.next().is_some() || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    // time: HH:MM:SS[.frac] followed by Z / ±HH:MM / end-of-string
    let cut = rest.find(['Z', '+', '-']).unwrap_or(rest.len());
    let (time, offset) = rest.split_at(cut);
    let mut tp = time.split(':');
    let (hh, mm, ss): (i64, i64, i64) =
        (tp.next()?.parse().ok()?, tp.next()?.parse().ok()?, tp.next()?.split('.').next()?.parse().ok()?);
    if hh > 23 || mm > 59 || ss > 60 {
        return None;
    }
    let off_secs = match offset {
        "" | "Z" => 0,
        o if o.starts_with('+') => offset_secs(&o[1..])?,
        o if o.starts_with('-') => -offset_secs(&o[1..])?,
        _ => return None,
    };
    Some(days_from_civil(y, m, d) * 86_400 + hh * 3600 + mm * 60 + ss - off_secs)
}

fn offset_secs(hhmm: &str) -> Option<i64> {
    let (h, m) = hhmm.split_once(':')?;
    let h: i64 = h.parse().ok()?;
    let m: i64 = m.parse().ok()?;
    Some(h * 3600 + m * 60)
}

/// Days since 1970-01-01 for a proleptic-Gregorian date (Hinnant's
/// `days_from_civil`; exact for the range GitHub emits).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400; // [0, 399]
    let doy = (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Relative age of an RFC3339 string (reuses `rel_time`); the raw string
/// on parse failure.
pub fn iso_age(iso: &str, now: i64) -> String {
    match rfc3339_to_epoch(iso) {
        Some(ts) => rel_time(ts, now),
        None => iso.to_string(),
    }
}

/// One-line PR summary for `gud pr list` (pure, for tests).
pub fn pr_line(pr: &PullRequest, now: i64) -> String {
    let badge = if pr.draft {
        " [draft]"
    } else {
        match pr.state {
            PrState::Merged => " [merged]",
            PrState::Closed => " [closed]",
            PrState::Open => "",
        }
    };
    format!(
        "#{}{} {} — {} → {} · {} · {}",
        pr.number,
        badge,
        pr.title,
        pr.source_branch,
        pr.target_branch,
        pr.author.login,
        iso_age(&pr.updated_at, now)
    )
}

/// One-line issue summary for `gud issue list` (pure, for tests).
pub fn issue_line(issue: &Issue, now: i64) -> String {
    let badge = match issue.state {
        IssueState::Closed => " [closed]",
        IssueState::Open => "",
    };
    let labels = if issue.labels.is_empty() {
        String::new()
    } else {
        let names: Vec<&str> = issue.labels.iter().map(|l| l.name.as_str()).collect();
        format!(" · {}", names.join(","))
    };
    format!(
        "#{}{} {}{} · {} · {}",
        issue.number,
        badge,
        issue.title,
        labels,
        issue.author.login,
        iso_age(&issue.updated_at, now)
    )
}

/// One-line tracker-issue summary for `gud jira list` (pure, for
/// tests). Jira keys are strings, so this mirrors
/// [`issue_line`] rather than reusing it.
pub fn tracker_issue_line(issue: &gud_integrations::models::TrackerIssue, now: i64) -> String {
    let badge = match issue.state {
        IssueState::Closed => " [closed]",
        IssueState::Open => "",
    };
    let assignee = issue.assignee.as_ref().map(|u| u.login.as_str()).unwrap_or("unassigned");
    format!(
        "{}{} {} [{} · {}] · {} · {}",
        issue.key,
        badge,
        issue.title,
        issue.issue_type,
        issue.status,
        assignee,
        iso_age(&issue.updated_at, now)
    )
}

/// Multi-line tracker-issue detail for `gud jira view` (pure, for
/// tests). Ends with the web URL — the `open_url`-style handoff.
pub fn tracker_issue_detail(issue: &gud_integrations::models::TrackerIssue, now: i64) -> String {
    let state = match issue.state {
        IssueState::Open => "open",
        IssueState::Closed => "closed",
    };
    let assignee = issue.assignee.as_ref().map(|u| u.login.as_str()).unwrap_or("(unassigned)");
    let category = if issue.status_category.is_empty() { "?" } else { &issue.status_category };
    let mut out = String::new();
    out.push_str(&format!("{}  {} [{}]\n", issue.key, issue.title, issue.issue_type));
    out.push_str(&format!("  project:    {} ({})\n", issue.project_name, issue.project_key));
    out.push_str(&format!("  status:     {} ({} · category: {category})\n", issue.status, state));
    out.push_str(&format!("  assignee:   {assignee}\n"));
    out.push_str(&format!("  author:     {}\n", issue.author.login));
    out.push_str(&format!("  created:    {}\n", iso_age(&issue.created_at, now)));
    out.push_str(&format!("  updated:    {}\n", iso_age(&issue.updated_at, now)));
    if !issue.labels.is_empty() {
        let names: Vec<&str> = issue.labels.iter().map(|l| l.name.as_str()).collect();
        out.push_str(&format!("  labels:     {}\n", names.join(", ")));
    }
    if let Some(desc) = issue.description.as_deref().filter(|d| !d.trim().is_empty()) {
        out.push_str(&format!("  description: {desc}\n"));
    }
    if !issue.transitions.is_empty() {
        let names: Vec<String> = issue.transitions.iter().map(|t| format!("{} ({})", t.name, t.id)).collect();
        out.push_str(&format!(
            "  transitions: {}\n    apply with `gud jira transition {} <ID>`\n",
            names.join(", "),
            issue.key
        ));
    }
    out.push_str(&format!("  {}\n", issue.url));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use gud_git::ops::graph::{GraphEdge, GraphRow, RefInfo};
    use gud_integrations::models::{Label, UserRef};

    fn row(oid: &str, lane: u32, subject: &str) -> GraphRow {
        GraphRow {
            oid: oid.into(),
            lane,
            parents: vec![],
            subject: subject.into(),
            author_name: String::new(), // empty = suffix omitted
            author_email: String::new(),
            author_time: 0,
            refs: vec![],
            is_head: false,
        }
    }

    fn edge(from: &str, fl: u32, to: &str, tl: u32, lane: u32) -> GraphEdge {
        GraphEdge { from_oid: from.into(), from_lane: fl, to_oid: to.into(), to_lane: tl, lane }
    }

    fn feed(rows: Vec<GraphRow>, edges: Vec<GraphEdge>) -> GraphFeed {
        GraphFeed { head_branch: None, head_oid: None, rows, edges }
    }

    const NO_COLOR: RenderOpts = RenderOpts { color: false };

    /// Merge topology: M merges P1 (side, lane 1) and P2 (spine) onto B.
    /// Expected bands:
    ///   ●╮   M: dot + curve down to P1
    ///   │●   the run from M to P2, and P1
    ///   ●│   P2, and the run from P1 to B
    ///   ●╯   B, where P1's line ends
    #[test]
    fn merge_renders_dots_curves_and_runs() {
        let f = feed(
            vec![row("M", 0, "merge"), row("P1", 1, "side"), row("P2", 0, "spine"), row("B", 0, "base")],
            vec![
                edge("P1", 1, "M", 0, 1),
                edge("P2", 0, "M", 0, 0),
                edge("B", 0, "P1", 1, 1),
                edge("B", 0, "P2", 0, 0),
            ],
        );
        let lines = graph_lines(&f, &NO_COLOR);
        let bands: Vec<&str> = lines.iter().map(|l| l.split(' ').next().unwrap()).collect();
        assert_eq!(bands, ["●╮", "│●", "●│", "●╯"]);
        // Subjects survive after the band.
        assert!(lines[0].ends_with("merge"));
    }

    /// Fork: child C on lane 1 above its parent B on the spine → its line
    /// ends at the parent's row.
    #[test]
    fn fork_ends_at_its_parent() {
        let f = feed(vec![row("C", 1, "branch tip"), row("B", 0, "base")], vec![edge("B", 0, "C", 1, 1)]);
        let lines = graph_lines(&f, &NO_COLOR);
        assert!(lines[0].starts_with(" ● "), "{}", lines[0]);
        assert!(lines[1].starts_with("●╯ "), "{}", lines[1]);
    }

    #[test]
    fn empty_feed_renders_nothing() {
        assert!(graph_lines(&feed(vec![], vec![]), &NO_COLOR).is_empty());
    }

    #[test]
    fn head_and_refs_decorate() {
        let mut r = row("M", 0, "tip");
        r.is_head = true;
        r.refs = vec![
            RefInfo { name: "main".into(), kind: "branch".into() },
            RefInfo { name: "v1.0.0".into(), kind: "tag".into() },
        ];
        let f = GraphFeed {
            head_branch: Some("main".into()),
            head_oid: Some("M".into()),
            rows: vec![r],
            edges: vec![],
        };
        let line = &graph_lines(&f, &NO_COLOR)[0];
        assert!(line.contains("(HEAD -> main, v1.0.0)"), "{line}");
    }

    #[test]
    fn color_toggle() {
        let f = feed(vec![row("A", 0, "a")], vec![]);
        let plain = graph_lines(&f, &NO_COLOR);
        assert!(!plain[0].contains('\x1b'));
        let colored = graph_lines(&f, &RenderOpts { color: true });
        assert!(colored[0].contains("\x1b[31;1m●\x1b[0m"), "{}", colored[0]);
    }

    #[test]
    fn rel_time_boundaries() {
        assert_eq!(rel_time(100, 100), "just now");
        assert_eq!(rel_time(100, 159), "just now");
        assert_eq!(rel_time(100, 160), "1 min ago");
        assert_eq!(rel_time(0, 3600 * 2), "2 hours ago");
        assert_eq!(rel_time(0, 86_400), "1 day ago");
        assert_eq!(rel_time(0, 86_400 * 14), "2 weeks ago");
        assert_eq!(rel_time(0, 86_400 * 60), "2 months ago");
        assert_eq!(rel_time(0, 86_400 * 400), "1 year ago");
        assert_eq!(rel_time(200, 100), "in the future");
    }

    // ---- RFC3339 + line formatters ----

    #[test]
    fn rfc3339_to_epoch_known_values() {
        // Anchors: 1970-01-01 = 0, 2000-01-01 = 10957 days, 2026-01-01 =
        // 1767225600; 2026-12-22 is day 355 of the year.
        assert_eq!(rfc3339_to_epoch("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(rfc3339_to_epoch("2000-01-01T00:00:00Z"), Some(10_957 * 86_400));
        assert_eq!(rfc3339_to_epoch("2026-12-22T00:00:00Z"), Some(1_797_897_600));
        assert_eq!(rfc3339_to_epoch("2026-12-22T10:30:00Z"), Some(1_797_935_400));
        assert_eq!(rfc3339_to_epoch("2026-12-22T10:30:00+01:00"), Some(1_797_931_800));
        assert_eq!(rfc3339_to_epoch("2026-12-22T10:30:00.123Z"), Some(1_797_935_400));
    }

    #[test]
    fn rfc3339_rejects_garbage() {
        assert_eq!(rfc3339_to_epoch("not a date"), None);
        assert_eq!(rfc3339_to_epoch("2026-13-22T00:00:00Z"), None); // month 13
        assert_eq!(rfc3339_to_epoch("2026-12-22T25:00:00Z"), None); // hour 25
        assert_eq!(rfc3339_to_epoch("2026-12-22"), None); // no time part
    }

    #[test]
    fn iso_age_falls_back_to_raw() {
        assert_eq!(iso_age("garbage", 0), "garbage");
        let now = rfc3339_to_epoch("2026-12-22T12:00:00Z").unwrap();
        assert_eq!(iso_age("2026-12-22T00:00:00Z", now), "12 hours ago");
    }

    fn sample_pr(number: u64, state: PrState, draft: bool) -> PullRequest {
        PullRequest {
            number,
            title: "Add widgets".into(),
            state,
            author: UserRef { login: "alice".into(), avatar_url: None },
            source_branch: "feat/widgets".into(),
            target_branch: "main".into(),
            draft,
            created_at: "2026-12-19T00:00:00Z".into(),
            updated_at: "2026-12-22T00:00:00Z".into(),
            url: "https://github.com/o/r/pull/1".into(),
            labels: vec![],
            body: String::new(),
        }
    }

    #[test]
    fn pr_line_formats() {
        let now = rfc3339_to_epoch("2026-12-22T12:00:00Z").unwrap();
        assert_eq!(
            pr_line(&sample_pr(42, PrState::Open, true), now),
            "#42 [draft] Add widgets — feat/widgets → main · alice · 12 hours ago"
        );
        assert_eq!(
            pr_line(&sample_pr(7, PrState::Merged, false), now),
            "#7 [merged] Add widgets — feat/widgets → main · alice · 12 hours ago"
        );
        assert_eq!(
            pr_line(&sample_pr(7, PrState::Closed, false), now),
            "#7 [closed] Add widgets — feat/widgets → main · alice · 12 hours ago"
        );
    }

    #[test]
    fn issue_line_formats() {
        let now = rfc3339_to_epoch("2026-12-22T12:00:00Z").unwrap();
        let mut issue = Issue {
            number: 7,
            title: "Crash on startup".into(),
            state: IssueState::Open,
            status: None,
            kind: None,
            author: UserRef { login: "bob".into(), avatar_url: None },
            assignees: vec![],
            body: String::new(),
            created_at: String::new(),
            updated_at: "2026-12-22T00:00:00Z".into(),
            url: String::new(),
            labels: vec![],
        };
        assert_eq!(issue_line(&issue, now), "#7 Crash on startup · bob · 12 hours ago");
        issue.state = IssueState::Closed;
        issue.labels.push(Label { name: "bug".into(), color: "d73a4a".into() });
        issue.labels.push(Label { name: "infra".into(), color: String::new() });
        assert_eq!(issue_line(&issue, now), "#7 [closed] Crash on startup · bug,infra · bob · 12 hours ago");
    }

    // ---- Phase 6j: tracker-issue rendering ----

    fn sample_tracker_issue() -> gud_integrations::models::TrackerIssue {
        gud_integrations::models::TrackerIssue {
            key: "GUD-123".into(),
            title: "Crash on startup".into(),
            state: IssueState::Open,
            status: "In Progress".into(),
            status_category: "indeterminate".into(),
            issue_type: "Bug".into(),
            project_key: "GUD".into(),
            project_name: "GitGud".into(),
            author: UserRef { login: "bob".into(), avatar_url: None },
            assignee: Some(UserRef { login: "mia".into(), avatar_url: None }),
            created_at: "2026-12-21T00:00:00Z".into(),
            updated_at: "2026-12-22T00:00:00Z".into(),
            url: "https://acme.atlassian.net/browse/GUD-123".into(),
            labels: vec![],
            description: None,
            transitions: vec![],
        }
    }

    #[test]
    fn tracker_issue_line_formats() {
        let now = rfc3339_to_epoch("2026-12-22T12:00:00Z").unwrap();
        let mut issue = sample_tracker_issue();
        assert_eq!(
            tracker_issue_line(&issue, now),
            "GUD-123 Crash on startup [Bug · In Progress] · mia · 12 hours ago"
        );
        // Closed badge + unassigned.
        issue.state = IssueState::Closed;
        issue.assignee = None;
        assert_eq!(
            tracker_issue_line(&issue, now),
            "GUD-123 [closed] Crash on startup [Bug · In Progress] · unassigned · 12 hours ago"
        );
    }

    #[test]
    fn tracker_issue_detail_shapes() {
        let now = rfc3339_to_epoch("2026-12-22T12:00:00Z").unwrap();
        let mut issue = sample_tracker_issue();
        issue.description = Some("Stack trace here".into());
        issue.transitions.push(gud_integrations::models::StatusTransition {
            id: "31".into(),
            name: "Start Progress".into(),
            to_status: "In Progress".into(),
            to_category: "indeterminate".into(),
        });
        let out = tracker_issue_detail(&issue, now);
        assert!(out.contains("GUD-123  Crash on startup [Bug]"), "{out}");
        assert!(out.contains("project:    GitGud (GUD)"), "{out}");
        assert!(out.contains("status:     In Progress (open · category: indeterminate)"), "{out}");
        assert!(out.contains("assignee:   mia"), "{out}");
        assert!(out.contains("description: Stack trace here"), "{out}");
        assert!(out.contains("transitions: Start Progress (31)"), "{out}");
        assert!(out.contains("https://acme.atlassian.net/browse/GUD-123"), "{out}");
        // Empty description stays out of the output.
        issue.description = None;
        assert!(!tracker_issue_detail(&issue, now).contains("description:"), "desc leaked");
    }
}
