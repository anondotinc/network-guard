//! interprocess 2.4.4's local socket uses an unbounded named-pipe connect
//! and returns Unsupported for both stream timeouts. Use its bounded pipe
//! constructor and nonblocking byte mode on the client end only.
use super::{check_peer, timed_out, ConnectError, IO_TIMEOUT};
use interprocess::local_socket::{prelude::*, Stream};
use interprocess::os::windows::named_pipe::{pipe_mode::Bytes, DuplexPipeStream};
use interprocess::ConnectWaitMode;
use std::io::{self, Read, Write};
use std::os::windows::io::{AsHandle, AsRawHandle};
use std::ptr::null_mut;
use std::time::{Duration, Instant};
use windows_sys::Win32::{Foundation::ERROR_SEM_TIMEOUT, System::Pipes::PeekNamedPipe};

/// One budget covers connection plus hello. A fresh budget covers each
/// subsequent request and its complete reply, including partial reads.
pub struct Client {
    stream: Stream,
    deadline: Instant,
}

impl Client {
    pub(super) fn connect(timeout: Duration) -> Result<Self, ConnectError> {
        Self::open(&crate::identity::pipe_name(), timeout)
    }

    fn open(name: &str, timeout: Duration) -> Result<Self, ConnectError> {
        use ConnectError::{Unreachable, Unresponsive};
        let deadline = Instant::now().checked_add(timeout).ok_or(Unresponsive)?;
        // Same local-only prefix as GenericNamespaced. The lower-level
        // constructor propagates the timeout to WaitNamedPipeW.
        let path = format!(r"\\.\pipe\{name}");
        let pipe = DuplexPipeStream::<Bytes>::connect_by_path_with_wait_mode(path, ConnectWaitMode::Timeout(timeout)).map_err(|err| {
            if timed_out(&err) || err.raw_os_error() == Some(ERROR_SEM_TIMEOUT as i32) {
                Unresponsive
            } else {
                Unreachable(err)
            }
        })?;
        let stream = Stream::NamedPipe(pipe.into());
        check_peer(&stream).map_err(Unreachable)?;
        stream.set_nonblocking(true).map_err(Unreachable)?;
        Ok(Self { stream, deadline })
    }

    pub(super) fn begin_request(&mut self) {
        self.deadline = Instant::now() + IO_TIMEOUT;
    }
}

fn until(deadline: Instant, mut attempt: impl FnMut() -> io::Result<usize>) -> io::Result<usize> {
    while Instant::now() < deadline {
        match attempt() {
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                std::thread::sleep(deadline.saturating_duration_since(Instant::now()).min(Duration::from_millis(5)));
            }
            result => return result,
        }
    }
    Err(io::ErrorKind::TimedOut.into())
}

impl Read for Client {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        until(self.deadline, || {
            // An empty nonblocking ReadFile can report ERROR_NO_DATA, which
            // Rust/interprocess can turn into EOF. Peek first to distinguish
            // an idle peer from a disconnected pipe.
            let Stream::NamedPipe(pipe) = &self.stream;
            let handle = pipe.as_handle().as_raw_handle();
            let mut available = 0;
            // SAFETY: interprocess opened this local handle with FILE_FLAG_OVERLAPPED.
            // No bytes are copied. Only the count is requested, into a live u32.
            if unsafe { PeekNamedPipe(handle, null_mut(), 0, null_mut(), &mut available, null_mut()) } == 0 {
                return Err(io::Error::last_os_error());
            }
            if available == 0 {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            self.stream.read(buf)
        })
    }
}

impl Write for Client {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        // A full nonblocking byte pipe may report a successful short write,
        // including zero. write_all advances over any accepted prefix.
        until(self.deadline, || match self.stream.write(buf) {
            Ok(0) if !buf.is_empty() => Err(io::ErrorKind::WouldBlock.into()),
            other => other,
        })
    }

    fn flush(&mut self) -> io::Result<()> {
        // Local sockets are unbuffered; FlushFileBuffers would wait for the peer.
        Ok(())
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        // The response was consumed or the request was abandoned. Do not
        // queue a background flush to a potentially unresponsive peer.
        let Stream::NamedPipe(pipe) = &self.stream;
        pipe.inner().assume_flushed();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ipc::{exchange, read_frame, windows::private_descriptor, write_frame, MAX_FRAME};
    use interprocess::local_socket::{GenericNamespaced, Listener, ListenerOptions};
    use interprocess::os::windows::local_socket::ListenerOptionsExt;

    const SHORT: Duration = Duration::from_millis(100);
    const WATCHDOG: Duration = Duration::from_secs(3);

    fn listen(case: &str) -> (String, Listener) {
        let name = format!("anon-guard-deadline-{case}-{}", std::process::id());
        let address = name.clone().to_ns_name::<GenericNamespaced>().unwrap();
        let listener = ListenerOptions::new().name(address).security_descriptor(private_descriptor().unwrap()).create_sync().unwrap();
        (name, listener)
    }

    // Close the stalled peer even if a regression would hang the test.
    fn stall(peer: impl Send, test: impl FnOnce()) {
        std::thread::scope(|scope| {
            let (tx, rx) = std::sync::mpsc::channel::<()>();
            scope.spawn(move || {
                let _ = rx.recv_timeout(WATCHDOG);
                drop(peer);
            });
            test();
            drop(tx);
        });
    }

    #[test]
    fn busy_pipe_times_out_before_the_hello() {
        let (name, listener) = listen("busy");
        let first = Client::open(&name, WATCHDOG).unwrap();
        // The sole listening instance is occupied. No accept dispatches another.
        stall((listener, first), || {
            assert!(matches!(Client::open(&name, SHORT), Err(ConnectError::Unresponsive)));
        });
    }

    #[test]
    fn idle_partial_and_full_pipes_do_not_hold_the_caller() {
        for case in ["idle", "partial", "full"] {
            let (name, listener) = listen(case);
            let mut client = Client::open(&name, WATCHDOG).unwrap();
            let mut server = listener.accept().unwrap();
            if case == "partial" {
                server.write_all(&[3, 0, 0, 0, 1]).unwrap();
            }
            stall(server, || {
                let start = Instant::now();
                client.deadline = start + SHORT;
                let err = if case == "full" {
                    client.write_all(&vec![0; MAX_FRAME * 8]).unwrap_err()
                } else {
                    read_frame(&mut client).unwrap_err()
                };
                assert_eq!(err.kind(), io::ErrorKind::TimedOut, "{case}");
                assert!((SHORT..WATCHDOG).contains(&start.elapsed()), "{case}");
            });
        }
    }

    #[test]
    fn pooled_client_renews_the_deadline_for_each_request() {
        let (name, listener) = listen("pooled");
        let mut client = Client::open(&name, WATCHDOG).unwrap();
        let mut server = listener.accept().unwrap();
        for n in [1, 2] {
            client.deadline = Instant::now();
            write_frame(&mut server, &[n]).unwrap();
            assert_eq!(exchange(&mut client, b"request").unwrap(), [n]);
            assert_eq!(read_frame(&mut server).unwrap().unwrap(), b"request");
        }
    }
}
