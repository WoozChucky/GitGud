//! A host of repositories on this computer. It gives the answers a test wants,
//! holds some of them back, and knows what it was asked.
//!
//! Nothing else can be asked in a test: with the feature `test-hosts`, a
//! request to any address but 127.0.0.1 fails.

use std::io::{self, BufRead as _, BufReader, Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

use gud_app::sign_in::{GitHubAddresses, GitLabAddresses};
use gud_app::Addresses;
use serde_json::Value;

/// What came in. The path is as it was sent, with its query.
#[derive(Clone, Debug, PartialEq)]
pub struct Request {
    pub method: String,
    pub path: String,
    /// As they were sent, names in small letters.
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl Request {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(given, _)| given == name).map(|(_, value)| value.as_str())
    }

    /// `null` for a request without one.
    pub fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or_default()
    }

    /// "GET /user"
    pub fn line(&self) -> String {
        format!("{} {}", self.method, self.path)
    }

    fn is_for(&self, path: &str) -> bool {
        let sent = &self.path;
        sent == path || sent.split_once('?').is_some_and(|(sent, _)| sent == path)
    }
}

struct Answer {
    method: String,
    path: String,
    status: u16,
    headers: String,
    body: Vec<u8>,
}

#[derive(Default)]
struct State {
    answers: Vec<Answer>,
    requests: Vec<Request>,
    /// Paths that are held, by the number of their gate.
    held: Vec<(u64, String)>,
    gates: u64,
    is_over: bool,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    /// Something is not held any more.
    opened: Condvar,
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Ends when it is dropped.
pub struct Host {
    address: String,
    shared: Arc<Shared>,
}

/// While it is there, what it is for gets no answer.
#[must_use = "dropping it lets the answers go"]
pub struct Gate {
    number: u64,
    shared: Arc<Shared>,
}

impl Host {
    pub fn start() -> Self {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", server.local_addr().unwrap());
        let shared = Arc::<Shared>::default();
        let serves = shared.clone();
        thread::spawn(move || {
            for connection in server.incoming() {
                if serves.state().is_over {
                    return;
                }
                let shared = serves.clone();
                // A connection that ends in the middle is no fault of the host.
                thread::spawn(move || connection.and_then(|connection| serve(&shared, connection)));
            }
        });
        Self { address, shared }
    }

    /// `http://127.0.0.1:` and its port.
    pub fn address(&self) -> &str {
        &self.address
    }

    pub fn url(&self, path: &str) -> String {
        format!("{}{path}", self.address)
    }

    /// What is asked from now on gets this. A path without a query stands for
    /// all of them. The latest that fits counts; what fits none is a 404.
    pub fn answers(&self, method: &str, path: &str, status: u16, json: Value) {
        let headers = [("content-type", "application/json")];
        self.answers_with(method, path, status, &headers, json.to_string().into_bytes());
    }

    /// The same with anything, such as a picture or the address of a next page.
    pub fn answers_with(
        &self,
        method: &str,
        path: &str,
        status: u16,
        headers: &[(&str, &str)],
        body: impl Into<Vec<u8>>,
    ) {
        let headers = headers.iter().map(|(name, value)| format!("{name}: {value}\r\n")).collect();
        let answer = Answer { method: method.into(), path: path.into(), status, headers, body: body.into() };
        self.shared.state().answers.push(answer);
    }

    /// Requests for this path arrive and wait. What they get is what the host
    /// answers by the time the gate opens.
    pub fn holds(&self, path: &str) -> Gate {
        let mut state = self.shared.state();
        state.gates += 1;
        let number = state.gates;
        state.held.push((number, path.into()));
        Gate { number, shared: self.shared.clone() }
    }

    /// All that came until now, also what waits for its answer.
    pub fn requests(&self) -> Vec<Request> {
        self.shared.state().requests.clone()
    }

    /// How often this was asked.
    pub fn count(&self, method: &str, path: &str) -> usize {
        let state = self.shared.state();
        state.requests.iter().filter(|request| request.method == method && request.is_for(path)).count()
    }

    /// Every server whose address no setting names is here, each below its own
    /// name: `/bitbucket`, `/codeberg`, `/azure` and `/trello`.
    pub fn addresses(&self) -> Addresses {
        Addresses {
            bitbucket: self.url("/bitbucket"),
            codeberg: self.url("/codeberg"),
            azure: self.url("/azure"),
            trello: self.url("/trello"),
            github: GitHubAddresses {
                device_code: self.url("/login/device/code"),
                token: self.url("/login/oauth/access_token"),
                api: self.address.clone(),
            },
            gitlab: GitLabAddresses {
                authorize: self.url("/oauth/authorize"),
                token: self.url("/oauth/token"),
                api: self.url("/api/v4"),
            },
        }
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.shared.state().is_over = true;
        self.shared.opened.notify_all();
        // Its thread waits for one more.
        let _ = TcpStream::connect(self.address.trim_start_matches("http://"));
    }
}

impl Gate {
    pub fn open(self) {}
}

impl Drop for Gate {
    fn drop(&mut self) {
        self.shared.state().held.retain(|(number, _)| *number != self.number);
        self.shared.opened.notify_all();
    }
}

fn serve(shared: &Shared, mut connection: TcpStream) -> io::Result<()> {
    connection.set_read_timeout(Some(Duration::from_secs(10)))?;
    let Some(request) = read(&connection)? else { return Ok(()) };
    let mut state = shared.state();
    state.requests.push(request.clone());
    while !state.is_over && state.held.iter().any(|(_, path)| request.is_for(path)) {
        state = shared.opened.wait(state).unwrap_or_else(PoisonError::into_inner);
    }
    let answer = state.answers.iter().rev();
    let fits = |answer: &&Answer| answer.method == request.method && request.is_for(&answer.path);
    let (status, headers, body) = match { answer }.find(fits) {
        Some(answer) => (answer.status, answer.headers.clone(), answer.body.clone()),
        None => {
            let why =
                serde_json::json!({ "message": format!("the test has no answer for {}", request.line()) });
            (404, "content-type: application/json\r\n".into(), why.to_string().into_bytes())
        }
    };
    drop(state);
    write!(
        connection,
        "HTTP/1.1 {status} Test\r\n{headers}content-length: {}\r\nconnection: close\r\n\r\n",
        body.len()
    )?;
    connection.write_all(&body)
}

/// None when nothing was sent.
fn read(connection: &TcpStream) -> io::Result<Option<Request>> {
    let mut lines = BufReader::new(connection);
    let mut line = String::new();
    lines.read_line(&mut line)?;
    let mut first = line.split_whitespace();
    let (Some(method), Some(path)) = (first.next(), first.next()) else { return Ok(None) };
    let (method, path) = (method.to_owned(), path.to_owned());
    let mut headers = Vec::new();
    loop {
        let mut line = String::new();
        lines.read_line(&mut line)?;
        let Some((name, value)) = line.trim_end().split_once(": ") else { break };
        headers.push((name.to_lowercase(), value.to_owned()));
    }
    let mut request = Request { method, path, headers, body: String::new() };
    let length = request.header("content-length").and_then(|length| length.parse().ok()).unwrap_or(0);
    let mut body = vec![0; length];
    lines.read_exact(&mut body)?;
    request.body = String::from_utf8_lossy(&body).into_owned();
    Ok(Some(request))
}
