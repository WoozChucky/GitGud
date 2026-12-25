//! Reads what a view of code shows and gets it ready, all off the interface's
//! thread. Dropping a [`Job`] ends what it does, Git included, so that going
//! through a list of files leaves nothing behind that still works for the
//! files passed by.

use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::channel::{mpsc, oneshot};
use futures::future::{select, Either};
use gud_app::Core;
use gud_diff::{Side, Text};

use super::colours::{self, Colours, Painter};
use super::sheet::Sheet;

/// What to read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Wanted {
    /// The changes of a file on the disk. `target` is what the core calls it.
    Hunks {
        file: String,
        target: &'static str,
    },
    /// A file with conflicts, whose changes are not in parts that can be staged.
    Conflict {
        file: String,
    },
    Commit {
        oid: String,
        file: String,
        whole: bool,
    },
    Blame {
        oid: String,
        file: String,
    },
}

pub enum Part {
    Sheet(Arc<Sheet>),
    /// Instead of the code. The rest may have been left out.
    Message {
        text: String,
        is_cut: bool,
    },
    /// It is not text.
    Binary,
    /// It has no text to show.
    Nothing,
    Failed(String),
    /// The next lines of one side.
    Colours(Side, Colours),
}

/// Work for one view. What it finds comes out of `parts`.
pub struct Job {
    cancel: Arc<AtomicBool>,
    _gone: oneshot::Sender<()>,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

/// So much time goes to colours before anything is shown, so that most files
/// have theirs at once.
const FIRST: Duration = Duration::from_millis(12);
/// And between two parts of them later.
const LATER: Duration = Duration::from_millis(60);
/// How long hunks wait for their colours.
const PATIENCE: Duration = Duration::from_millis(60);
/// Files that have little in common are compared less exactly after this. Monaco
/// takes five seconds, in which nothing is shown.
const LONGEST: Duration = Duration::from_secs(1);
/// More of a message than anyone reads.
const LONGEST_MESSAGE: usize = 100_000;

type Sender = mpsc::UnboundedSender<Part>;

pub fn start(core: &Core, path: String, wanted: Wanted) -> (Job, mpsc::UnboundedReceiver<Part>) {
    let cancel = Arc::new(AtomicBool::new(false));
    let (gone, is_gone) = oneshot::channel();
    let (sender, parts) = mpsc::unbounded();
    let job = Job { cancel: cancel.clone(), _gone: gone };
    // It answers through the channel.
    drop(core.run(move |core| async move {
        let work = Box::pin(run(core, path, wanted, cancel, sender.clone()));
        if let Either::Left((Err(error), _)) = select(work, is_gone).await {
            let _ = sender.unbounded_send(Part::Failed(error));
        }
        Ok(())
    }));
    (job, parts)
}

/// Work that keeps a processor busy, with what it says when it fails.
fn compute(work: impl FnOnce() + Send + 'static) -> impl Future<Output = Result<(), String>> {
    let done = tokio::task::spawn_blocking(work);
    async { done.await.map_err(|error| error.to_string()) }
}

async fn run(
    core: Core,
    path: String,
    wanted: Wanted,
    cancel: Arc<AtomicBool>,
    to: Sender,
) -> Result<(), String> {
    match wanted {
        Wanted::Conflict { file } => {
            let text = core.repo_diff(path, "staged".into(), Some(file)).await?;
            let _ = to.unbounded_send(message(text));
            Ok(())
        }
        Wanted::Hunks { file, target } => {
            let view = core.repo_diff_hunks(path.clone(), target.into(), file.clone()).await?;
            if view.binary || view.hunks.is_empty() {
                let _ = to.unbounded_send(if view.binary { Part::Binary } else { Part::Nothing });
                return Ok(());
            }
            let (sender, sheet) = oneshot::channel();
            let hunks = view.hunks;
            compute(move || {
                let _ = sender.send(Arc::new(Sheet::hunks(hunks, target != "untracked")));
            })
            .await?;
            let sheet = sheet.await.map_err(|error| error.to_string())?;
            // The colours need whole files, which takes Git once or twice more.
            // They are waited for a moment: text that changes its colours right
            // after it appeared is more of a disturbance than one that comes later.
            let (sender, mut colours) = mpsc::unbounded();
            let of = sheet.clone();
            let work = async move {
                let Ok(sides) = core.working_file_sides(path, file.clone(), target == "staged").await else {
                    return Ok(());
                };
                compute(move || {
                    let sides = (sides.old.as_str(), sides.new.as_str());
                    let colours = colours::of_hunks(&file, &of, sides, &cancel);
                    if let Some(colours) = colours {
                        let _ = sender.unbounded_send(Part::Colours(Side::New, colours));
                    }
                })
                .await
            };
            let mut work = Box::pin(work);
            let done = tokio::time::timeout(PATIENCE, &mut work).await;
            let _ = to.unbounded_send(Part::Sheet(sheet));
            if done.is_err() {
                let _ = work.await;
            }
            while let Ok(part) = colours.try_recv() {
                let _ = to.unbounded_send(part);
            }
            Ok(())
        }
        Wanted::Commit { oid, file, whole } => {
            let sides = core.commit_file_sides(path, oid, file.clone()).await?;
            compute(move || {
                let bytes = [sides.old.len(), sides.new.len()];
                let new = Text::new(sides.new);
                let sheet = if whole {
                    Sheet::file(&file, new)
                } else {
                    let old = Text::new(sides.old);
                    let options = gud_diff::Options { time: LONGEST };
                    let Some(diff) = gud_diff::diff(&old, &new, &options, &cancel) else { return };
                    Sheet::diff(&file, old, new, diff)
                };
                paint(&file, Arc::new(sheet), bytes, &cancel, &to);
            })
            .await
        }
        Wanted::Blame { oid, file } => {
            let lines = core.repo_blame(path, oid, file.clone()).await?;
            compute(move || {
                let bytes = lines.iter().map(|line| line.content.len() + 1).sum();
                let sheet = Arc::new(Sheet::blame(lines));
                let _ = to.unbounded_send(Part::Sheet(sheet.clone()));
                if let Some(colours) = colours::whole(&file, &sheet.new, bytes, &cancel) {
                    let _ = to.unbounded_send(Part::Colours(Side::New, colours));
                }
            })
            .await
        }
    }
}

fn message(mut text: String) -> Part {
    let end = super::line::floor(&text, LONGEST_MESSAGE);
    let is_cut = end < text.len();
    text.truncate(end);
    Part::Message { text, is_cut }
}

/// Hands over a sheet and then its colours, both sides in turn.
fn paint(file: &str, sheet: Arc<Sheet>, bytes: [usize; 2], cancel: &AtomicBool, to: &Sender) {
    let start = Instant::now();
    let sides = [(Side::New, bytes[1]), (Side::Old, bytes[0])];
    let mut painters: Vec<_> = sides
        .into_iter()
        .filter(|(side, _)| *side == Side::New || !sheet.diff.changes.is_empty())
        .filter_map(|(side, bytes)| {
            let language = colours::language(file, sheet.text(side), bytes)?;
            Some((side, Painter::new(language, true)))
        })
        .collect();
    // What there is after a moment comes first, so that it is seen at once.
    let mut first = Vec::new();
    let mut ends = start + FIRST;
    painters.retain_mut(|(side, painter)| {
        let part = painter.next(sheet.text(*side), cancel, || Instant::now() < ends);
        ends += FIRST;
        part.map(|part| first.push(Part::Colours(*side, part))).is_some()
    });
    let _ = to.unbounded_send(Part::Sheet(sheet.clone()));
    for part in first {
        let _ = to.unbounded_send(part);
    }
    while !painters.is_empty() {
        painters.retain_mut(|(side, painter)| {
            let end = Instant::now() + LATER;
            match painter.next(sheet.text(*side), cancel, || Instant::now() < end) {
                Some(part) => to.unbounded_send(Part::Colours(*side, part)).is_ok(),
                None => false,
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_without_end_is_cut_between_characters() {
        let cut = |text: String| match message(text) {
            Part::Message { text, is_cut } => (text.len(), is_cut),
            _ => panic!("no message"),
        };
        assert_eq!(cut("* Unmerged path a.txt".into()), (21, false));
        assert_eq!(cut("a".repeat(LONGEST_MESSAGE)), (LONGEST_MESSAGE, false));
        // Three bytes each, so that the limit is within one.
        assert_eq!(cut("字".repeat(LONGEST_MESSAGE)), (LONGEST_MESSAGE - 1, true));
    }

    #[test]
    fn a_job_that_nobody_wants_any_more_is_cancelled() {
        let (gone, mut is_gone) = oneshot::channel();
        let job = Job { cancel: Arc::default(), _gone: gone };
        let cancel = job.cancel.clone();
        assert!(!cancel.load(Ordering::Relaxed) && matches!(is_gone.try_recv(), Ok(None)));
        drop(job);
        assert!(cancel.load(Ordering::Relaxed) && is_gone.try_recv().is_err());
    }
}
