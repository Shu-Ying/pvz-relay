use std::{
    any::Any,
    io,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    ops::RangeInclusive,
    sync::Arc,
};

use async_trait::async_trait;
use turn::relay::{RelayAddressGenerator, relay_range::RelayAddressGeneratorRanges};
use webrtc_util::{Conn, Error, Result};

type SharedConn = Arc<dyn Conn + Send + Sync>;

#[derive(Clone)]
pub(super) struct PeerPolicy {
    pub(super) public_ip: Ipv4Addr,
    pub(super) relay_ports: RangeInclusive<u16>,
}

impl PeerPolicy {
    fn allows(&self, peer: SocketAddr) -> bool {
        if peer.port() == 0 {
            return false;
        }
        match peer.ip().to_canonical() {
            IpAddr::V4(ip) if ip == self.public_ip => self.relay_ports.contains(&peer.port()),
            IpAddr::V4(ip) => {
                !ip.is_loopback()
                    && !ip.is_private()
                    && !ip.is_link_local()
                    && !ip.is_unspecified()
                    && !ip.is_multicast()
                    && !ip.is_broadcast()
            }
            IpAddr::V6(ip) => {
                !ip.is_loopback()
                    && !ip.is_unique_local()
                    && !ip.is_unicast_link_local()
                    && !ip.is_unspecified()
                    && !ip.is_multicast()
            }
        }
    }
}

pub(super) struct FilteredRelay {
    pub(super) generator: RelayAddressGeneratorRanges,
    pub(super) peer_policy: PeerPolicy,
}

#[async_trait]
impl RelayAddressGenerator for FilteredRelay {
    fn validate(&self) -> std::result::Result<(), turn::Error> {
        self.generator.validate()
    }

    fn supports_family(&self, use_ipv4: bool) -> bool {
        self.generator.supports_family(use_ipv4)
    }

    async fn allocate_conn(
        &self,
        use_ipv4: bool,
        requested_port: u16,
    ) -> std::result::Result<(SharedConn, SocketAddr), turn::Error> {
        let (inner, address) = self
            .generator
            .allocate_conn(use_ipv4, requested_port)
            .await?;
        Ok((
            Arc::new(UdpConn {
                inner,
                peer_policy: Some(self.peer_policy.clone()),
            }),
            address,
        ))
    }
}

pub(super) struct UdpConn {
    inner: SharedConn,
    peer_policy: Option<PeerPolicy>,
}

impl UdpConn {
    pub(super) fn listener(inner: SharedConn) -> Self {
        Self {
            inner,
            peer_policy: None,
        }
    }
}

#[async_trait]
impl Conn for UdpConn {
    async fn connect(&self, _addr: SocketAddr) -> Result<()> {
        Err(connected_udp_unsupported())
    }

    async fn recv(&self, _buf: &mut [u8]) -> Result<usize> {
        Err(connected_udp_unsupported())
    }

    async fn recv_from(&self, buf: &mut [u8]) -> Result<(usize, SocketAddr)> {
        loop {
            let (size, sender) = match self.inner.recv_from(buf).await {
                Err(error) if discard_receive_error(&error) => continue,
                result => result?,
            };
            if self
                .peer_policy
                .as_ref()
                .is_none_or(|policy| policy.allows(sender))
            {
                return Ok((size, sender));
            }
        }
    }

    async fn send(&self, _buf: &[u8]) -> Result<usize> {
        Err(connected_udp_unsupported())
    }

    async fn send_to(&self, buf: &[u8], target: SocketAddr) -> Result<usize> {
        if self
            .peer_policy
            .as_ref()
            .is_some_and(|policy| !policy.allows(target))
        {
            return Err(
                io::Error::new(io::ErrorKind::PermissionDenied, "TURN peer is blocked").into(),
            );
        }
        self.inner.send_to(buf, target).await
    }

    fn local_addr(&self) -> Result<SocketAddr> {
        self.inner.local_addr()
    }

    fn remote_addr(&self) -> Option<SocketAddr> {
        None
    }

    async fn close(&self) -> Result<()> {
        self.inner.close().await
    }

    fn as_any(&self) -> &(dyn Any + Send + Sync) {
        self
    }
}

fn connected_udp_unsupported() -> Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        "TURN uses unconnected UDP sockets",
    )
    .into()
}

#[cfg(windows)]
fn discard_receive_error(error: &Error) -> bool {
    // Winsock reports oversized datagrams and ICMP port-unreachable replies via recv_from.
    const WSAEMSGSIZE: i32 = 10040;
    const WSAECONNRESET: i32 = 10054;
    matches!(error, Error::Io(error) if matches!(error.0.raw_os_error(), Some(WSAEMSGSIZE | WSAECONNRESET)))
}

#[cfg(not(windows))]
fn discard_receive_error(_error: &Error) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use std::{collections::VecDeque, sync::Mutex};

    use super::*;

    fn policy() -> PeerPolicy {
        PeerPolicy {
            public_ip: Ipv4Addr::new(8, 8, 4, 4),
            relay_ports: 49160..=49200,
        }
    }

    #[test]
    fn rejects_local_ipv4_ipv6_and_mapped_peers() {
        let policy = policy();
        for address in [
            "127.255.255.254:3478",
            "10.0.0.1:3478",
            "172.31.255.254:3478",
            "192.168.0.1:3478",
            "169.254.169.254:3478",
            "0.0.0.0:3478",
            "224.0.0.1:3478",
            "[::1]:3478",
            "[fc00::1]:3478",
            "[fd00::1]:3478",
            "[fe80::1]:3478",
            "[::ffff:127.0.0.1]:3478",
            "[::ffff:192.168.1.1]:3478",
        ] {
            assert!(!policy.allows(address.parse().unwrap()), "{address}");
        }
        assert!(policy.allows("1.1.1.1:3478".parse().unwrap()));
        assert!(policy.allows("[2606:4700:4700::1111]:3478".parse().unwrap()));
    }

    #[test]
    fn permits_only_relay_ports_on_the_servers_public_ip() {
        let policy = policy();
        for port in [49159, 49201, 3478] {
            assert!(!policy.allows((policy.public_ip, port).into()));
        }
        for port in [49160, 49190, 49200] {
            assert!(policy.allows((policy.public_ip, port).into()));
        }
        assert!(!policy.allows("[::ffff:8.8.4.4]:3478".parse().unwrap()));
    }

    #[tokio::test]
    async fn blocked_packets_do_not_reach_the_socket_or_allocation() {
        let blocked = "192.168.0.1:3478".parse().unwrap();
        let public = "1.1.1.1:3478".parse().unwrap();
        let inner = Arc::new(RecordingSocket::default());
        inner
            .received
            .lock()
            .unwrap()
            .extend([Ok(blocked), Ok(public)]);
        let conn = UdpConn {
            inner: inner.clone(),
            peer_policy: Some(policy()),
        };

        assert!(conn.send_to(b"blocked", blocked).await.is_err());
        assert_eq!(conn.send_to(b"ok", public).await.unwrap(), 2);
        assert_eq!(*inner.sent.lock().unwrap(), [public]);
        assert_eq!(conn.recv_from(&mut [0; 8]).await.unwrap(), (1, public));

        let listener = UdpConn::listener(inner.clone());
        inner.received.lock().unwrap().push_back(Ok(blocked));
        assert_eq!(listener.recv_from(&mut [0; 8]).await.unwrap(), (1, blocked));
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn winsock_datagram_errors_do_not_close_the_listener() {
        let peer = "1.1.1.1:3478".parse().unwrap();
        let inner = Arc::new(RecordingSocket::default());
        inner.received.lock().unwrap().extend([
            Err(io::Error::from_raw_os_error(10040).into()),
            Err(io::Error::from_raw_os_error(10054).into()),
            Ok(peer),
        ]);
        let listener = UdpConn::listener(inner);
        assert_eq!(listener.recv_from(&mut [0; 8]).await.unwrap(), (1, peer));
    }

    #[derive(Default)]
    struct RecordingSocket {
        sent: Mutex<Vec<SocketAddr>>,
        received: Mutex<VecDeque<Result<SocketAddr>>>,
    }

    #[async_trait]
    impl Conn for RecordingSocket {
        async fn connect(&self, _addr: SocketAddr) -> Result<()> {
            unreachable!()
        }

        async fn recv(&self, _buf: &mut [u8]) -> Result<usize> {
            unreachable!()
        }

        async fn recv_from(&self, buf: &mut [u8]) -> Result<(usize, SocketAddr)> {
            let address = self.received.lock().unwrap().pop_front().unwrap()?;
            buf[0] = 1;
            Ok((1, address))
        }

        async fn send(&self, _buf: &[u8]) -> Result<usize> {
            unreachable!()
        }

        async fn send_to(&self, buf: &[u8], target: SocketAddr) -> Result<usize> {
            self.sent.lock().unwrap().push(target);
            Ok(buf.len())
        }

        fn local_addr(&self) -> Result<SocketAddr> {
            unreachable!()
        }

        fn remote_addr(&self) -> Option<SocketAddr> {
            unreachable!()
        }

        async fn close(&self) -> Result<()> {
            Ok(())
        }

        fn as_any(&self) -> &(dyn Any + Send + Sync) {
            self
        }
    }
}
