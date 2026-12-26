//! TCP socket service — the central integration point helpers connect to.
//! Binds 127.0.0.1 on an ephemeral port; the port is
//! announced via [`crate::portfile`].
//!
//! Per-connection flow: NUL-terminated domain frame → `ready` frame → loop
//! of NUL-terminated JSON request frames → `{r,e,c}` JSON response frames.

use std::sync::Arc;

use serde_json::Value;
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

use crate::framing::FrameReader;
use crate::protocol::{Response, READY};

/// Handles requests for its domains. Unknown domains get an error response
/// unless the implementation decides otherwise.
///
/// RPITIT + explicit `Send` bound: the connection task is spawned on the
/// tokio multi-thread runtime, so the handler future must be `Send`. It is
/// dropped when the client hangs up, since nobody hears the answer then.
pub trait DomainHandler: Send + Sync + 'static {
    fn handle(&self, domain: &str, request: Value) -> impl std::future::Future<Output = Response> + Send;
}

pub struct SocketService {
    port: u16,
    shutdown_tx: tokio::sync::watch::Sender<bool>,
    task: JoinHandle<()>,
}

impl SocketService {
    /// Bind 127.0.0.1 on an ephemeral port and start accepting connections.
    pub async fn start<H: DomainHandler>(handler: H) -> std::io::Result<SocketService> {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
        let port = listener.local_addr()?.port();
        let (shutdown_tx, mut shutdown_rx) = tokio::sync::watch::channel(false);
        let handler = Arc::new(handler);
        let task = tokio::spawn(async move {
            loop {
                tokio::select! {
                    accepted = listener.accept() => match accepted {
                        Ok((stream, _peer)) => {
                            let handler = handler.clone();
                            tokio::spawn(async move {
                                if let Err(e) = serve_connection(stream, handler).await {
                                    // Client disconnects are normal; tracing arrives in Phase 2.
                                    let _ = e;
                                }
                            });
                        }
                        Err(_) => break,
                    },
                    _ = shutdown_rx.changed() => break,
                }
            }
        });
        Ok(SocketService { port, shutdown_tx, task })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// Stop accepting and wait for the accept loop to exit.
    pub async fn shutdown(self) {
        let _ = self.shutdown_tx.send(true);
        let _ = self.task.await;
    }
}

async fn serve_connection<H: DomainHandler>(
    stream: tokio::net::TcpStream,
    handler: Arc<H>,
) -> std::io::Result<()> {
    let mut fr = FrameReader::new(stream);

    // Handshake: domain frame → ready frame.
    let domain_frame = match fr.read_frame().await? {
        Some(f) => f,
        None => return Ok(()), // client hung up before the handshake
    };
    let domain = String::from_utf8_lossy(&domain_frame).into_owned();
    fr.write_frame(READY.as_bytes()).await?;

    // Request loop: JSON frame in, {r,e,c} frame out.
    loop {
        let frame = match fr.read_frame().await? {
            Some(f) => f,
            None => break, // EOF
        };
        let text = String::from_utf8_lossy(&frame);
        let request: Value = match serde_json::from_str(&text) {
            Ok(v) => v,
            Err(e) => {
                let resp = Response::err(format!("malformed request JSON: {e}"));
                let out = serde_json::to_string(&resp)
                    .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
                fr.write_frame(out.as_bytes()).await?;
                continue;
            }
        };
        let resp = tokio::select! {
            // The handler first: what it does without waiting, it does even
            // for a client that has hung up already.
            biased;
            resp = handler.handle(&domain, request) => resp,
            () = fr.closed() => return Ok(()),
        };
        let out = serde_json::to_string(&resp)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        fr.write_frame(out.as_bytes()).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::SocketClient;
    use crate::protocol::DOMAIN_CLI;
    use serde_json::json;

    struct Echo;
    impl DomainHandler for Echo {
        async fn handle(&self, domain: &str, request: Value) -> Response {
            if domain != DOMAIN_CLI {
                return Response::err(format!("domain not allowed: {domain}"));
            }
            Response::ok(json!({ "echo": request }))
        }
    }

    #[tokio::test]
    async fn handshake_then_request_roundtrip() {
        let svc = SocketService::start(Echo).await.unwrap();
        let mut client = SocketClient::connect(svc.port(), DOMAIN_CLI).await.unwrap();
        let resp = client.request(&json!({ "hello": "world" })).await.unwrap();
        assert_eq!(resp["r"]["echo"]["hello"], json!("world"));
        assert!(resp.get("e").is_none());
    }

    #[tokio::test]
    async fn disallowed_domain_gets_error() {
        let svc = SocketService::start(Echo).await.unwrap();
        let mut client = SocketClient::connect(svc.port(), "not_a_domain").await.unwrap();
        let resp = client.request(&json!({})).await.unwrap();
        assert!(resp["e"].is_string());
    }

    #[tokio::test]
    async fn sequential_requests_on_one_connection() {
        let svc = SocketService::start(Echo).await.unwrap();
        let mut client = SocketClient::connect(svc.port(), DOMAIN_CLI).await.unwrap();
        for n in 1..=3 {
            let resp = client.request(&json!({ "n": n })).await.unwrap();
            assert_eq!(resp["r"]["echo"]["n"], json!(n));
        }
    }

    #[tokio::test]
    async fn a_client_that_hangs_up_ends_what_is_done_for_it() {
        /// Says when it starts to wait and, by being dropped, when it stops.
        struct Patient(tokio::sync::mpsc::UnboundedSender<String>);
        struct Note<'a>(&'a Patient);
        impl Drop for Note<'_> {
            fn drop(&mut self) {
                let _ = self.0 .0.send("dropped".into());
            }
        }
        impl DomainHandler for Patient {
            async fn handle(&self, _domain: &str, request: Value) -> Response {
                let _ = self.0.send(request.to_string());
                if request == json!("quick") {
                    return Response::exit(0);
                }
                let _note = Note(self);
                std::future::pending().await
            }
        }
        let (sender, mut events) = tokio::sync::mpsc::unbounded_channel();
        let svc = SocketService::start(Patient(sender)).await.unwrap();
        let mut next = async || {
            let limit = std::time::Duration::from_secs(10);
            tokio::time::timeout(limit, events.recv()).await.expect("nothing happened").unwrap()
        };

        let mut client = SocketClient::connect(svc.port(), DOMAIN_CLI).await.unwrap();
        let request = json!("slow");
        let mut waiting = Box::pin(client.request(&request));
        tokio::select! {
            _ = &mut waiting => panic!("it was answered"),
            seen = next() => assert_eq!(seen, "\"slow\""),
        }
        drop(waiting);
        drop(client);
        assert_eq!(next().await, "dropped");

        // One that does not wait for its answer is heard all the same.
        for _ in 0..50 {
            let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", svc.port())).await.unwrap();
            let all = format!("{DOMAIN_CLI}\0\"quick\"\0");
            tokio::io::AsyncWriteExt::write_all(&mut stream, all.as_bytes()).await.unwrap();
            tokio::io::AsyncWriteExt::shutdown(&mut stream).await.unwrap();
            assert_eq!(next().await, "\"quick\"");
        }
    }

    #[tokio::test]
    async fn shutdown_stops_service() {
        let svc = SocketService::start(Echo).await.unwrap();
        svc.shutdown().await;
    }
}
