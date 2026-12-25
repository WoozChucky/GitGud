//! What the lists of Jira and Trello decide.

/// The names under which the web interface remembers it too.
pub const BOARD_KEY: &str = "gitgud.trello.board";

/// How many tickets or cards to ask for.
pub const LIMIT: u64 = 50;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum State {
    #[default]
    Open,
    Closed,
    All,
}

impl State {
    pub const ALL: [Self; 3] = [Self::Open, Self::Closed, Self::All];

    /// As the commands of the core call it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Closed => "closed",
            Self::All => "all",
        }
    }
}

/// Which tickets are listed. Jira knows projects and whose they are, Trello
/// only its boards, of which one has to be chosen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Query {
    pub mine: bool,
    pub state: State,
    pub project: String,
    pub text: String,
    /// Empty for the first one there is.
    pub board: String,
}

impl Query {
    pub fn new(board: &str) -> Self {
        Self {
            mine: true,
            state: State::Open,
            project: String::new(),
            text: String::new(),
            board: board.into(),
        }
    }

    /// Takes what is in the fields.
    pub fn take_typed(&mut self, project: &str, text: &str) {
        (self.project, self.text) = (project.trim().to_owned(), text.trim().to_owned());
    }

    pub fn project(&self) -> Option<String> {
        filled(&self.project)
    }

    pub fn text(&self) -> Option<String> {
        filled(&self.text)
    }

    /// The board to list. The one that was chosen may have been deleted since;
    /// None when there are none at all.
    pub fn board_of<'a>(&self, boards: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
        let mut boards = boards.into_iter().peekable();
        let first = boards.peek().copied();
        boards.find(|board| *board == self.board).or(first)
    }
}

fn filled(text: &str) -> Option<String> {
    (!text.is_empty()).then(|| text.to_owned())
}

/// How far it is, whatever the project calls it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Progress {
    New,
    Started,
    Done,
    /// The tracker says something else, or nothing.
    Unknown,
}

impl Progress {
    /// From `TrackerIssue::status_category`.
    pub fn of(category: &str) -> Self {
        match category {
            "new" | "open" => Self::New,
            "indeterminate" => Self::Started,
            "done" => Self::Done,
            _ => Self::Unknown,
        }
    }
}
