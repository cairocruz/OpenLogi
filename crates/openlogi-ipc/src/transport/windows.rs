//! The agent's endpoint on Windows: a named pipe.

use std::ffi::OsStr;
use std::io;
use std::time::Duration;

use interprocess::ConnectWaitMode;
use interprocess::local_socket::tokio::Stream;
use interprocess::local_socket::{GenericFilePath, Name, ToFsName};
use interprocess::os::windows::named_pipe::local_socket::tokio::Stream as PipeSocket;
use interprocess::os::windows::named_pipe::{pipe_mode, tokio::DuplexPipeStream};

/// The agent's pipe. The listener is named by it and [`connect`] opens it, so
/// both ends meet at one path.
const PIPE_PATH: &str = r"\\.\pipe\openlogi-agent.sock";

/// How long [`connect`] sleeps before trying again a pipe whose every instance
/// was taken. The agent puts out the next instance as it accepts a client.
const BUSY_RETRY: Duration = Duration::from_millis(20);

/// [`super::endpoint_name`] on Windows: a fixed per-machine pipe name. The
/// default DACL grants the creating user + administrators, which is acceptable
/// for a single-user desktop; per-user isolation on a shared machine is a future
/// hardening point. A `\\.\pipe\` path passes through unchanged, so this is the
/// same pipe the namespaced name `openlogi-agent.sock` maps to.
pub(super) fn endpoint_name() -> io::Result<Name<'static>> {
    PIPE_PATH.to_fs_name::<GenericFilePath>()
}

/// A pipe needs nothing in place before a listener takes its name.
pub(super) fn listener_name() -> io::Result<Name<'static>> {
    endpoint_name()
}

/// Open the pipe, trying again while every instance is taken (between the
/// agent accepting one client and putting out the next instance) for as long
/// as the caller lets the attempt run.
///
/// `interprocess`'s own connect waits for a busy pipe on a blocking thread with
/// no bound instead, and a Tokio runtime shutting down waits for that thread:
/// a CLI process that met a busy pipe stayed open long after its handshake
/// timed out, and held up the hook or installer that ran it.
pub(super) async fn connect() -> io::Result<Stream> {
    loop {
        // A zero wait reports a busy pipe as `TimedOut` rather than handing
        // the wait to a blocking thread.
        match DuplexPipeStream::<pipe_mode::Bytes>::connect_by_path_with_wait_mode(
            OsStr::new(PIPE_PATH),
            ConnectWaitMode::Timeout(Duration::ZERO),
        )
        .await
        {
            Ok(pipe) => return Ok(Stream::from(PipeSocket::from(pipe))),
            Err(e) if e.kind() == io::ErrorKind::TimedOut => {
                tokio::time::sleep(BUSY_RETRY).await;
            }
            Err(e) => return Err(e),
        }
    }
}
