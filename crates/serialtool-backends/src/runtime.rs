//! Shared multi-thread `tokio` runtime for async network backends (TCP, Telnet, SSH).

use std::sync::OnceLock;

use tokio::runtime::{Builder, Handle, Runtime};

static SHARED_RT: OnceLock<Runtime> = OnceLock::new();

/// Access the process-wide shared multi-threaded Tokio runtime for network backends.
pub fn shared_runtime() -> &'static Runtime {
    SHARED_RT.get_or_init(|| {
        Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .thread_name("SerialToolNet")
            .build()
            .expect("build SerialTool tokio runtime")
    })
}

/// Obtain a handle to the shared runtime.
#[must_use]
pub fn runtime_handle() -> Handle {
    shared_runtime().handle().clone()
}
