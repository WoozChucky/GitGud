//! NUL-terminated frame framing for the socket protocol.
//!
//! Every message in both directions is a NUL-terminated byte frame:
//! handshake domain, `ready`, requests, responses. Reading and writing
//! share one owned `TcpStream` (the protocol is strictly request/response,
//! so no concurrent halves are needed — and tokio's `into_split`/
//! `try_clone` are not available cross-platform on Windows).

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

pub struct FrameReader {
    stream: TcpStream,
    buf: Vec<u8>,
}

impl FrameReader {
    pub fn new(stream: TcpStream) -> Self {
        Self { stream, buf: Vec::new() }
    }

    /// Read one NUL-terminated frame (NUL stripped). `None` = clean EOF.
    pub async fn read_frame(&mut self) -> std::io::Result<Option<Vec<u8>>> {
        loop {
            if let Some(pos) = self.buf.iter().position(|&b| b == 0) {
                let mut frame = self.buf.drain(..=pos).collect::<Vec<u8>>();
                frame.pop(); // strip the NUL
                return Ok(Some(frame));
            }
            let mut chunk = [0u8; 4096];
            let n = self.stream.read(&mut chunk).await?;
            if n == 0 {
                return Ok(None);
            }
            self.buf.extend_from_slice(&chunk[..n]);
        }
    }

    /// Returns when the other side has closed the connection. What it sends
    /// until then is kept for [`read_frame`](Self::read_frame). Can be dropped
    /// at any time.
    pub async fn closed(&mut self) {
        let mut chunk = [0u8; 4096];
        while let Ok(n @ 1..) = self.stream.read(&mut chunk).await {
            self.buf.extend_from_slice(&chunk[..n]);
        }
    }

    /// Write `bytes` as one NUL-terminated frame.
    pub async fn write_frame(&mut self, bytes: &[u8]) -> std::io::Result<()> {
        self.stream.write_all(bytes).await?;
        self.stream.write_all(b"\0").await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;

    #[tokio::test]
    async fn frames_round_trip_across_two_reads() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();

        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut fr = FrameReader::new(stream);
            let a = fr.read_frame().await.unwrap().unwrap();
            assert_eq!(a, b"hello");
            fr.write_frame(b"world").await.unwrap();
            let b = fr.read_frame().await.unwrap().unwrap();
            assert_eq!(b, b"second");
        });

        let stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let mut fr = FrameReader::new(stream);
        fr.write_frame(b"hello").await.unwrap();
        let resp = fr.read_frame().await.unwrap().unwrap();
        assert_eq!(resp, b"world");
        fr.write_frame(b"second").await.unwrap();
        server.await.unwrap();
    }

    #[tokio::test]
    async fn two_frames_in_one_chunk() {
        // Exercises the buffered-remainder path: both frames arrive in a
        // single read.
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut fr = FrameReader::new(stream);
            let a = fr.read_frame().await.unwrap().unwrap();
            let b = fr.read_frame().await.unwrap().unwrap();
            assert_eq!((a, b), (b"x".to_vec(), b"y".to_vec()));
        });
        let mut stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        tokio::io::AsyncWriteExt::write_all(&mut stream, b"x\0y\0").await.unwrap();
        server.await.unwrap();
    }
}
