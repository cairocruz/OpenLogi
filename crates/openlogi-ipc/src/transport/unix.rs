//! The agent's endpoint on Unix: a socket file.

use std::io;
use std::path::PathBuf;

use interprocess::local_socket::tokio::Stream;
use interprocess::local_socket::traits::tokio::Stream as _;
use interprocess::local_socket::{GenericFilePath, Name, ToFsName};

/// [`super::endpoint_name`] on Unix.
pub(super) fn endpoint_name() -> io::Result<Name<'static>> {
    socket_path()?.to_fs_name::<GenericFilePath>()
}

/// The socket's name once its directory exists, which a fresh profile lacks.
pub(super) fn listener_name() -> io::Result<Name<'static>> {
    if let Some(parent) = socket_path()?.parent() {
        std::fs::create_dir_all(parent)?;
    }
    endpoint_name()
}

/// A connect to a socket file reaches the listener's backlog or fails at once;
/// waiting for a full backlog to drain is a readiness future, not a thread.
pub(super) async fn connect() -> io::Result<Stream> {
    Stream::connect(endpoint_name()?).await
}

fn socket_path() -> io::Result<PathBuf> {
    openlogi_core::paths::agent_socket_path().map_err(|e| io::Error::other(e.to_string()))
}
