//! Questions Git's helpers ask, from the moment they are shown until somebody
//! answers them or nobody can any more.

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::sync::oneshot;

use crate::events::{Event, EventSink};

/// What an interface shows, and what it is found by.
pub(crate) trait Question: Clone {
    fn session_id(&self) -> &str;
    fn command_id(&self) -> Option<&str>;
    fn event(&self) -> Event;
}

struct Open<Q, A> {
    /// Tells two questions with one session id apart.
    number: u64,
    question: Q,
    /// `None` once git is gone: whoever waits is about to notice.
    answer: Option<oneshot::Sender<A>>,
}

struct List<Q, A> {
    last: u64,
    by_session: HashMap<String, Open<Q, A>>,
    /// Git commands that exited while a helper of theirs may go on.
    exited: HashSet<String>,
}

pub(crate) struct Waiting<Q, A> {
    list: Mutex<List<Q, A>>,
    limit: Duration,
}

impl<Q: Question, A> Waiting<Q, A> {
    /// Nobody waits for an answer longer than `limit`.
    pub fn new(limit: Duration) -> Self {
        Self { list: Mutex::new(List { last: 0, by_session: HashMap::new(), exited: HashSet::new() }), limit }
    }

    fn list(&self) -> MutexGuard<'_, List<Q, A>> {
        self.list.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// All open questions, the oldest first.
    pub fn questions(&self) -> Vec<Q> {
        let list = self.list();
        let mut open: Vec<_> = list.by_session.values().filter(|open| open.answer.is_some()).collect();
        open.sort_by_key(|open| open.number);
        open.into_iter().map(|open| open.question.clone()).collect()
    }

    /// Takes a question off the list, to answer it. `None` when nobody waits.
    pub fn take(&self, session_id: &str) -> Option<(Q, oneshot::Sender<A>)> {
        let mut list = self.list();
        // One without git stays, so that its end is still announced.
        let answer = list.by_session.get_mut(session_id)?.answer.take()?;
        list.by_session.remove(session_id).map(|open| (open.question, answer))
    }

    /// Shows a question and waits for its answer. `None` when there will be
    /// none: the time ran out, git ended, or a newer question took its session
    /// id. When the helper hangs up, whoever waits here is dropped. Unless the
    /// question was answered or replaced, its end is announced, always from here
    /// and so never before the question itself.
    pub async fn ask(&self, events: &dyn EventSink, question: Q) -> Option<A> {
        let (sender, answer) = oneshot::channel();
        let (event, session_id) = (question.event(), question.session_id().to_string());
        let number = {
            let mut list = self.list();
            if question.command_id().is_some_and(|command| list.exited.contains(command)) {
                return None;
            }
            list.last += 1;
            let number = list.last;
            list.by_session.insert(session_id.clone(), Open { number, question, answer: Some(sender) });
            number
        };
        let _asked = Asked { waiting: self, events, session_id, number };
        events.send(event);
        tokio::time::timeout(self.limit, answer).await.ok()?.ok()
    }

    /// Ends all questions of a git command that is not there any more, and
    /// shows no new ones until [`git_ended`](Self::git_ended).
    pub fn git_exited(&self, command_id: &str) {
        let mut list = self.list();
        list.exited.insert(command_id.to_string());
        for open in list.by_session.values_mut() {
            if open.question.command_id() == Some(command_id) {
                open.answer = None;
            }
        }
    }

    /// Nobody asks for this command any more.
    pub fn git_ended(&self, command_id: &str) {
        self.list().exited.remove(command_id);
    }
}

/// Held for as long as somebody waits for the answer.
struct Asked<'a, Q: Question, A> {
    waiting: &'a Waiting<Q, A>,
    events: &'a dyn EventSink,
    session_id: String,
    number: u64,
}

impl<Q: Question, A> Drop for Asked<'_, Q, A> {
    fn drop(&mut self) {
        {
            let mut list = self.waiting.list();
            // Answered, or the id belongs to a newer question by now.
            if list.by_session.get(&self.session_id).is_none_or(|open| open.number != self.number) {
                return;
            }
            list.by_session.remove(&self.session_id);
        }
        // No newer question can come before this: its helper is only started
        // once git knows that this one has ended.
        self.events.send(Event::PromptGone { session_id: std::mem::take(&mut self.session_id) });
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::future::Future;
    use std::pin::pin;
    use std::sync::Arc;
    use std::task::{Context, Waker};

    use super::*;
    use gud_ipc::protocol::PromptKind;

    use crate::prompts::PromptInfo;

    /// Keeps the names and session ids of what it is sent.
    #[derive(Default)]
    pub struct Sent(Mutex<Vec<String>>);

    impl EventSink for Sent {
        fn send(&self, event: Event) {
            let session = event.payload()["session_id"].as_str().unwrap_or_default().to_string();
            self.0.lock().unwrap().push(format!("{} {session}", event.name().trim_start_matches("gud://")));
        }
    }

    impl Sent {
        pub fn take(&self) -> Vec<String> {
            std::mem::take(&mut self.0.lock().unwrap())
        }
    }

    fn question(session_id: &str, command_id: &str) -> PromptInfo {
        PromptInfo {
            session_id: session_id.into(),
            kind: PromptKind::Password,
            url_or_key: None,
            command_id: Some(command_id.into()),
        }
    }

    /// Git ends on another thread while the question is on its way.
    struct Ending {
        waiting: Arc<Waiting<PromptInfo, u8>>,
        sent: Sent,
    }

    impl EventSink for Ending {
        fn send(&self, event: Event) {
            if matches!(event, Event::Prompt(_)) {
                std::thread::scope(|threads| {
                    threads.spawn(|| self.waiting.git_exited("git"));
                });
                assert!(self.waiting.questions().is_empty() && self.waiting.take("a").is_none());
            }
            self.sent.send(event);
        }
    }

    fn waiting(limit: Duration) -> Waiting<PromptInfo, u8> {
        Waiting::new(limit)
    }

    const LONG: Duration = Duration::from_secs(60);

    #[tokio::test]
    async fn an_answered_question_does_not_go() {
        let (waiting, sent) = (waiting(LONG), Sent::default());
        let answer = async {
            let (question, answer) = waiting.take("a").expect("it was asked first");
            assert_eq!(question.session_id, "a");
            answer.send(7).unwrap();
        };
        let (answer, ()) = tokio::join!(waiting.ask(&sent, question("a", "git")), answer);
        assert_eq!((answer, sent.take()), (Some(7), vec!["prompt a".to_string()]));
        assert!(waiting.questions().is_empty() && waiting.take("a").is_none());
    }

    #[tokio::test]
    async fn a_question_goes_when_the_time_runs_out() {
        let (waiting, sent) = (waiting(Duration::from_millis(20)), Sent::default());
        assert_eq!(waiting.ask(&sent, question("a", "git")).await, None);
        assert_eq!(sent.take(), ["prompt a", "prompt-gone a"]);
        assert!(waiting.questions().is_empty());
    }

    #[tokio::test]
    async fn a_question_goes_with_whoever_asked_it() {
        let (waiting, sent) = (waiting(LONG), Sent::default());
        {
            let mut asking = pin!(waiting.ask(&sent, question("a", "git")));
            assert!(asking.as_mut().poll(&mut Context::from_waker(Waker::noop())).is_pending());
            assert_eq!(waiting.questions().len(), 1);
        }
        assert_eq!(sent.take(), ["prompt a", "prompt-gone a"]);
        assert!(waiting.questions().is_empty());
    }

    #[tokio::test]
    async fn questions_go_with_their_git_command() {
        let (waiting, sent) = (waiting(LONG), Sent::default());
        let end = async {
            let open: Vec<_> = waiting.questions().into_iter().map(|question| question.session_id).collect();
            assert_eq!(open, ["a", "a-sign", "b"], "not in the order they came");
            sent.take();
            waiting.git_exited("git");
            assert!(waiting.take("a").is_none(), "nobody reads the answer");
            let open: Vec<_> = waiting.questions().into_iter().map(|question| question.session_id).collect();
            assert_eq!(open, ["b"]);
            waiting.take("b").unwrap().1.send(1).unwrap();
        };
        let (a, sign, b, ()) = tokio::join!(
            waiting.ask(&sent, question("a", "git")),
            waiting.ask(&sent, question("a-sign", "git")),
            waiting.ask(&sent, question("b", "other")),
            end
        );
        assert_eq!((a, sign, b), (None, None, Some(1)));
        let mut gone = sent.take();
        gone.sort();
        assert_eq!(gone, ["prompt-gone a", "prompt-gone a-sign"]);
        assert!(waiting.list().by_session.is_empty());

        assert_eq!(waiting.ask(&sent, question("late", "git")).await, None);
        assert!(sent.take().is_empty(), "it was shown although git is gone");
        waiting.git_ended("git");
        assert!(waiting.list().exited.is_empty());
    }

    #[tokio::test]
    async fn a_question_comes_before_its_end() {
        let waiting = Arc::new(waiting(LONG));
        let ending = Ending { waiting: waiting.clone(), sent: Sent::default() };
        assert_eq!(waiting.ask(&ending, question("a", "git")).await, None);
        assert_eq!(ending.sent.take(), ["prompt a", "prompt-gone a"]);
        assert!(waiting.list().by_session.is_empty());
    }

    #[tokio::test]
    async fn a_replaced_question_does_not_take_the_new_one_with_it() {
        let (waiting, sent) = (waiting(LONG), Sent::default());
        let mut first = pin!(waiting.ask(&sent, question("a", "git")));
        assert!(first.as_mut().poll(&mut Context::from_waker(Waker::noop())).is_pending());
        let end = async {
            assert_eq!(first.await, None);
            waiting.take("a").expect("the new one is gone").1.send(2).unwrap();
        };
        let (second, ()) = tokio::join!(waiting.ask(&sent, question("a", "git")), end);
        assert_eq!((second, sent.take()), (Some(2), vec!["prompt a".to_string(); 2]));
    }
}
