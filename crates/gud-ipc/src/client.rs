//! Client side of the helper socket protocol (used by the `gud` CLI, helper
//! binaries and tests).

use std::io;

use serde_json::Value;
use tokio::net::TcpStream;

use crate::framing::FrameReader;
use crate::protocol::READY;

pub struct SocketClient {
    fr: FrameReader,
}

impl SocketClient {
    /// Connect to the socket service and complete the domain handshake.
    pub async fn connect(port: u16, domain: &str) -> io::Result<SocketClient> {
        let stream = TcpStream::connect(("127.0.0.1", port)).await?;
        let mut fr = FrameReader::new(stream);
        fr.write_frame(domain.as_bytes()).await?;
        let ready = fr
            .read_frame()
            .await?
            .ok_or_else(|| io::Error::new(io::ErrorKind::UnexpectedEof, "closed during handshake"))?;
        if ready != READY.as_bytes() {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "bad handshake response"));
        }
        Ok(SocketClient { fr })
    }

    /// Send one request; wait for the `{r,e,c}` response.
    pub async fn request(&mut self, req: &Value) -> io::Result<Value> {
        let out = serde_json::to_string(req).map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
        self.fr.write_frame(out.as_bytes()).await?;
        let frame = self
            .fr
            .read_frame()
            .await?
            .ok_or_else(|| io::Error::new(io::ErrorKind::UnexpectedEof, "server closed connection"))?;
        serde_json::from_slice(&frame).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
    }
}
