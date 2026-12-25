//! Changes to the web interface while GitGud runs.

use futures::channel::{mpsc, oneshot};
use futures::StreamExt as _;
use gpui::{App, AsyncApp, Task};
use gud_app::lifecycle::handover::{self, Leaving};
use gud_app::lifecycle::interface::Interface;

use crate::start::{self, Program};

/// What the core asks for from its own thread. The window belongs to this one.
#[derive(Clone, Copy)]
enum Step {
    Hold,
    Leave,
    GoOn,
}

struct Steps(mpsc::UnboundedSender<(Step, std::sync::mpsc::Sender<()>)>);

impl Steps {
    fn take(&self, step: Step) {
        let (done, is_done) = std::sync::mpsc::channel();
        // While the program ends nobody takes it, and nothing is left to do.
        if self.0.unbounded_send((step, done)).is_ok() {
            let _ = is_done.recv();
        }
    }
}

impl Leaving for Steps {
    fn hold(&self) {
        self.take(Step::Hold);
    }

    fn leave(&self) {
        self.take(Step::Leave);
    }

    fn go_on(&self) {
        self.take(Step::GoOn);
    }
}

/// GitGud ends after that, unless it fails. The error is what
/// [`handover::SwitchError`] says.
pub fn to_web(cx: &mut App) -> Task<Result<(), String>> {
    let Some(program) = cx.try_global::<Program>().cloned() else {
        return Task::ready(Err("there is no window yet".into()));
    };
    let core = program.model.read(cx).bridge().core().clone();
    let (steps, mut asked) = mpsc::unbounded();
    let (ended, end) = oneshot::channel();
    // It waits, so it needs a thread of its own.
    let thread = std::thread::Builder::new().name("change of interface".into()).spawn(move || {
        let _ = ended.send(handover::switch(&core, Interface::Web, &Steps(steps)));
    });
    cx.spawn(async move |cx| {
        thread.map_err(|e| e.to_string())?;
        while let Some((step, done)) = asked.next().await {
            take(step, &program, cx).await;
            drop(done);
        }
        end.await.map_err(|_| "the change ended without an answer")?.map_err(|e| e.to_string())?;
        cx.update(start::quit);
        Ok(())
    })
}

async fn take(step: Step, program: &Program, cx: &mut AsyncApp) {
    let Program { window, instance, model } = program;
    match step {
        Step::Hold => {
            window.takes_input(false);
            window.save_place();
            let core = cx.update(|cx| {
                model.update(cx, |model, _| model.save_rest());
                model.read(cx).bridge().core().clone()
            });
            // Settings and tabs are saved one after the other; this is behind them.
            let _ = core.run_ordered(|_| Ok(())).await;
        }
        Step::Leave => instance.leave(),
        Step::GoOn => {
            instance.come_back();
            window.takes_input(true);
            window.come_to_the_front(); // a new window may have had the focus
        }
    }
}
