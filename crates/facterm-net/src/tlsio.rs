//! A tiny async driver for a rustls client connection over a tokio
//! `TcpStream` (avoids pulling tokio-rustls for the few operations needed).

use crate::{NetError, Result};
use rustls::ClientConnection;
use std::io::{Read, Write};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

pub(crate) struct TlsStream {
    pub tcp: TcpStream,
    pub conn: ClientConnection,
    rbuf: Vec<u8>,
}

impl TlsStream {
    /// Perform the handshake. On failure the pending alert is flushed.
    pub async fn handshake(tcp: TcpStream, conn: ClientConnection) -> Result<Self> {
        let mut s = TlsStream {
            tcp,
            conn,
            rbuf: vec![0u8; 16 * 1024],
        };
        loop {
            s.flush_tls().await?;
            if !s.conn.is_handshaking() {
                break;
            }
            if s.conn.wants_read() {
                let n = s.tcp.read(&mut s.rbuf).await?;
                if n == 0 {
                    return Err(NetError::Tls(
                        "connection closed by peer during the TLS handshake".into(),
                    ));
                }
                if let Err(e) = s.feed(n) {
                    let _ = s.flush_tls().await;
                    return Err(e);
                }
            }
        }
        Ok(s)
    }

    fn feed(&mut self, n: usize) -> Result<()> {
        let mut slice = &self.rbuf[..n];
        while !slice.is_empty() {
            let used = self
                .conn
                .read_tls(&mut slice)
                .map_err(|e| NetError::Tls(e.to_string()))?;
            self.conn.process_new_packets()?;
            if used == 0 {
                return Err(NetError::Tls("TLS receive buffer full".into()));
            }
        }
        Ok(())
    }

    async fn flush_tls(&mut self) -> Result<()> {
        while self.conn.wants_write() {
            let mut out = Vec::new();
            self.conn
                .write_tls(&mut out)
                .map_err(|e| NetError::Tls(e.to_string()))?;
            self.tcp.write_all(&out).await?;
        }
        Ok(())
    }

    pub async fn write_all(&mut self, data: &[u8]) -> Result<()> {
        self.conn
            .writer()
            .write_all(data)
            .map_err(|e| NetError::Tls(e.to_string()))?;
        self.flush_tls().await
    }

    /// Read plaintext. Returns 0 at end of stream (clean or not).
    pub async fn read(&mut self, buf: &mut [u8]) -> Result<usize> {
        loop {
            match self.conn.reader().read(buf) {
                Ok(n) => return Ok(n),
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(0),
                Err(e) => return Err(NetError::Tls(e.to_string())),
            }
            let n = self.tcp.read(&mut self.rbuf).await?;
            if n == 0 {
                return Ok(0);
            }
            self.feed(n)?;
            self.flush_tls().await?;
        }
    }

    pub async fn close(&mut self) {
        self.conn.send_close_notify();
        let _ = self.flush_tls().await;
        let _ = self.tcp.shutdown().await;
    }
}
