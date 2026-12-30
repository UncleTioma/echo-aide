//! A TCP connection that can be stopped while it sends.
//!
//! Windows does not wake a blocked `send` on `shutdown()`, so an upload to a server that stopped
//! reading would outlive its cancel. Here the socket never blocks on sending: it looks at the
//! cancel flag while it waits for room.

use std::io::{self, ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::{Duration, Instant};

use ureq::unversioned::transport::{
    Buffers, ConnectionDetails, Connector, Either, LazyBuffers, NextTimeout, Transport,
};
use ureq::{Error, Timeout};

use super::{cancelled_error, CancelToken};

/// How long a full socket is left alone. Short: at 1 Gbit/s a millisecond is 125 KB.
const NO_ROOM: Duration = Duration::from_millis(1);

/// Goes before ureq's own TCP connector, which steps aside for a connection already made.
#[derive(Debug)]
pub(super) struct StoppableTcp(pub Option<CancelToken>);

impl<In: Transport> Connector<In> for StoppableTcp {
    type Out = Either<In, Socket>;

    fn connect(&self, details: &ConnectionDetails, chained: Option<In>) -> Result<Option<Self::Out>, Error> {
        if let Some(chained) = chained {
            return Ok(Some(Either::A(chained)));
        }
        let Some(token) = &self.0 else { return Ok(None) };
        let limit = (!details.timeout.after.is_not_happening()).then(|| *details.timeout.after);
        let stream = connect(&details.addrs, limit, token)?;
        stream.set_nodelay(true)?;
        let buffers = LazyBuffers::new(details.config.input_buffer_size(), details.config.output_buffer_size());
        Ok(Some(Either::B(Socket { stream, buffers, token: token.clone() })))
    }
}

/// The addresses in turn; each may use half of the time that is left, the last one all of it.
fn connect(addrs: &[SocketAddr], limit: Option<Duration>, token: &CancelToken) -> Result<TcpStream, Error> {
    let started = Instant::now();
    let mut last = Error::HostNotFound;
    for (i, addr) in addrs.iter().enumerate() {
        if token.is_cancelled() {
            return Err(cancelled_error());
        }
        let result = match limit {
            Some(limit) => {
                let left = limit.saturating_sub(started.elapsed());
                let share = if i + 1 < addrs.len() { left / 2 } else { left };
                TcpStream::connect_timeout(addr, share.max(Duration::from_millis(1)))
            }
            None => TcpStream::connect(addr),
        };
        last = match result {
            Ok(stream) => return Ok(stream),
            Err(e) if is_timeout(&e) => Error::Timeout(Timeout::Connect),
            Err(e) => Error::Io(e),
        };
    }
    Err(last)
}

fn is_timeout(e: &io::Error) -> bool {
    matches!(e.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock)
}

pub(super) struct Socket {
    stream: TcpStream,
    buffers: LazyBuffers,
    token: CancelToken,
}

impl std::fmt::Debug for Socket {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Socket").finish_non_exhaustive()
    }
}

/// `Ok(None)`: no room for `limit`.
fn send_all(
    mut stream: &TcpStream,
    mut data: &[u8],
    limit: Option<Duration>,
    token: &CancelToken,
) -> io::Result<Option<()>> {
    let mut moved = Instant::now();
    while !data.is_empty() {
        if token.is_cancelled() {
            return Err(io::Error::new(ErrorKind::ConnectionAborted, "cancelled"));
        }
        match stream.write(data) {
            Ok(0) => return Err(ErrorKind::WriteZero.into()),
            Ok(n) => {
                data = &data[n..];
                moved = Instant::now();
            }
            Err(e) if e.kind() == ErrorKind::WouldBlock => {
                if limit.is_some_and(|limit| moved.elapsed() >= limit) {
                    return Ok(None);
                }
                std::thread::sleep(NO_ROOM);
            }
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(Some(()))
}

impl Transport for Socket {
    fn buffers(&mut self) -> &mut dyn Buffers {
        &mut self.buffers
    }

    fn transmit_output(&mut self, amount: usize, timeout: NextTimeout) -> Result<(), Error> {
        let timeout = timeout.for_write();
        let limit = (!timeout.after.is_not_happening()).then(|| *timeout.after);
        let output = &self.buffers.output()[..amount];
        self.stream.set_nonblocking(true)?;
        let sent = send_all(&self.stream, output, limit, &self.token);
        self.stream.set_nonblocking(false)?;
        sent?.ok_or(Error::Timeout(timeout.reason))
    }

    fn await_input(&mut self, timeout: NextTimeout) -> Result<bool, Error> {
        let timeout = timeout.for_read();
        // Zero would mean "for ever" to the system.
        let limit = (!timeout.after.is_not_happening()).then(|| (*timeout.after).max(Duration::from_millis(1)));
        self.stream.set_read_timeout(limit)?;
        match self.stream.read(self.buffers.input_append_buf()) {
            Ok(n) => {
                self.buffers.input_appended(n);
                Ok(n > 0)
            }
            Err(e) if is_timeout(&e) => Err(Error::Timeout(timeout.reason)),
            Err(e) => Err(e.into()),
        }
    }

    /// Open and silent: bytes nobody asked for make it as useless as a closed one.
    fn is_open(&mut self) -> bool {
        if self.stream.set_nonblocking(true).is_err() {
            return false;
        }
        let silent = matches!(self.stream.peek(&mut [0]), Err(e) if e.kind() == ErrorKind::WouldBlock);
        silent && self.stream.set_nonblocking(false).is_ok()
    }
}
