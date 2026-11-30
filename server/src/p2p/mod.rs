mod config;
mod diagnostics;
mod host;
mod rtc;
mod signal;
mod spectate;
mod stream;

#[cfg(any(windows, target_os = "android"))]
mod client;

pub use diagnostics::Diagnostics;
pub use host::{HostControl, HostEvent, HostRoom, start_host};
pub use spectate::PeerSpectate;
pub use stream::PeerStream;

fn worker_runtime() -> std::io::Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
}
