mod auth;
mod config;
mod relay;

use std::{io, sync::Arc, time::Duration};

use tokio::net::UdpSocket;
use turn::{
    relay::{RelayAddressGenerator, relay_range::RelayAddressGeneratorRanges},
    server::{
        Server,
        config::{ConnConfig, ServerConfig},
    },
};
use webrtc_util::vnet::net::Net;

pub use auth::TurnAuth;
use config::Settings;
use relay::{FilteredRelay, PeerPolicy, UdpConn};

pub async fn run() -> io::Result<()> {
    let settings = Settings::load()?;
    let min_port = *settings.relay_ports.start();
    let max_port = *settings.relay_ports.end();
    let relay = FilteredRelay {
        generator: RelayAddressGeneratorRanges {
            relay_address: settings.public_ip.into(),
            min_port,
            max_port,
            max_retries: 0,
            address: settings.listen.ip().to_string(),
            net: Arc::new(Net::new(None)),
        },
        peer_policy: PeerPolicy {
            public_ip: settings.public_ip,
            relay_ports: settings.relay_ports,
        },
    };
    relay.validate().map_err(io::Error::other)?;

    let listener = UdpSocket::bind(settings.listen).await.map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("bind UDP {}: {error}", settings.listen),
        )
    })?;
    let listen = listener.local_addr()?;
    let server = Server::new(ServerConfig {
        conn_configs: vec![ConnConfig {
            conn: Arc::new(UdpConn::listener(Arc::new(listener))),
            relay_addr_generator: Box::new(relay),
        }],
        realm: settings.realm,
        auth_handler: Arc::new(TurnAuth::new(settings.secret.as_bytes())),
        channel_bind_timeout: Duration::ZERO,
        alloc_close_notify: None,
    })
    .await
    .map_err(io::Error::other)?;

    eprintln!(
        "pvz-turn startup listen_udp={listen} public_ip={} relay_udp_ports={min_port}-{max_port}",
        settings.public_ip
    );
    let signal = tokio::signal::ctrl_c().await;
    let closed = server.close().await;
    signal?;
    closed.map_err(io::Error::other)
}
