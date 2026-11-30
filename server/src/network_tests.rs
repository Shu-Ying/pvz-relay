use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::thread;
use std::time::Duration;

use crate::network::serve;

struct Peer(BufReader<TcpStream>);

impl Peer {
    fn connect(addr: std::net::SocketAddr) -> Self {
        let stream = TcpStream::connect(addr).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        Self(BufReader::new(stream))
    }

    fn send(&mut self, line: &str) {
        writeln!(self.0.get_mut(), "{line}").unwrap();
    }

    fn read(&mut self) -> String {
        let mut response = String::new();
        assert_ne!(self.0.read_line(&mut response).unwrap(), 0);
        response.trim_end().to_owned()
    }

    fn request(&mut self, line: &str) -> String {
        self.send(line);
        self.read()
    }
}

#[test]
fn two_tcp_clients_relay_pause_gift_reconnect_and_finish() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    thread::spawn(move || serve(listener, 2).unwrap());
    let mut first = Peer::connect(addr);
    let mut second = Peer::connect(addr);
    let mut obsolete = Peer::connect(addr);
    assert_eq!(obsolete.request("JOIN 2 1 obsolete-client"), "ERR JOIN");
    let mut stale = Peer::connect(addr);
    assert_eq!(stale.request("RESUME 3 1 previous-server"), "ERR JOIN");
    assert_eq!(first.request("JOIN 3 1 first-key"), "JOINED");
    assert_eq!(first.request("SYNC"), "STATE 0 0 R 0 10");
    assert_eq!(second.request("JOIN 3 2 second-key"), "JOINED");
    assert_eq!(first.request("SYNC"), "STATE 1 0 R 0 11");
    let mut collision = Peer::connect(addr);
    assert_eq!(collision.request("JOIN 3 1 another-key"), "ERR JOIN");

    assert_eq!(first.request("PAUSE 1"), "OK");
    assert_eq!(second.request("SYNC"), "STATE 1 1 R 0 11");
    assert_eq!(second.request("PAUSE 0"), "OK");
    assert_eq!(first.request("SYNC"), "STATE 1 1 R 0 11");
    assert_eq!(first.request("PAUSE 0"), "OK");
    assert_eq!(second.request("SYNC"), "STATE 1 0 R 0 11");
    assert_eq!(first.request("GIFT 2 3"), "REJECT 2");

    let breach = "BREACH 1 4 2 38 12 90";
    assert_eq!(first.request(breach), "BREACHED 1");
    assert_eq!(first.request(breach), "BREACHED 1");
    assert_eq!(first.request("BREACH 1 4 2 39 12 90"), "REJECT 1");
    assert_eq!(first.request("BREACH 3 2 0 44 0 0"), "BREACHED 3");
    assert_eq!(second.request("SYNC"), "ZOMBIE 1 1 4 2 38 12 90");
    assert_eq!(second.read(), "ZOMBIE 1 3 2 0 44 0 0");
    assert_eq!(second.read(), "STATE 1 0 R 2 11");
    assert_eq!(first.request("GIFT 2 2"), "GIFTED 2");
    assert_eq!(second.request("SYNC"), "ZOMBIE 1 1 4 2 38 12 90");
    assert_eq!(second.read(), "ZOMBIE 1 3 2 0 44 0 0");
    assert_eq!(second.read(), "SUN 1 2 80");
    assert_eq!(second.read(), "STATE 1 0 R 2 11");
    assert_eq!(second.request("ACKZ 1 1"), "OK");
    assert_eq!(second.request("ACKZ 1 3"), "OK");
    drop(second);
    for _ in 0..50 {
        if first.request("SYNC") == "STATE 0 0 R 2 10" {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(first.request("SYNC"), "STATE 0 0 R 2 10");
    let mut second = Peer::connect(addr);
    assert_eq!(second.request("RESUME 3 2 second-key"), "JOINED");
    assert_eq!(second.request("SYNC"), "SUN 1 2 80");
    assert_eq!(second.read(), "STATE 1 0 R 2 11");
    assert_eq!(second.request("ACKS 1 2"), "OK");
    assert_eq!(first.request("CLEAR 2"), "OK");
    assert_eq!(second.request("CLEAR 1"), "RETRY");
    assert_eq!(second.request("CLEAR 2"), "OK");
    assert_eq!(first.request("SYNC"), "STATE 1 0 V 2 11");
}

#[test]
fn final_seat_breach_ends_the_match_for_both_connections() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    thread::spawn(move || serve(listener, 2).unwrap());
    let mut first = Peer::connect(addr);
    let mut second = Peer::connect(addr);
    assert_eq!(first.request("JOIN 3 1 first-key"), "JOINED");
    assert_eq!(second.request("JOIN 3 2 second-key"), "JOINED");
    assert_eq!(second.request("BREACH 1 0 4 25 0 0"), "BREACHED 1");
    assert_eq!(first.request("SYNC"), "STATE 1 0 D 0 11");
    assert_eq!(second.request("SYNC"), "STATE 1 0 D 1 11");
}

#[test]
fn three_seats_receive_a_stable_roster_and_only_the_target_gets_sun() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    thread::spawn(move || serve(listener, 3).unwrap());
    let mut a = Peer::connect(addr);
    let mut c = Peer::connect(addr);
    assert_eq!(a.request("JOIN 3 1 first-key"), "JOINED");
    assert_eq!(c.request("JOIN 3 3 third-key"), "JOINED");
    assert_eq!(a.request("SYNC"), "STATE 0 0 R 0 101");
    assert_eq!(a.request("GIFT 1 2"), "REJECT 1");

    let mut b = Peer::connect(addr);
    assert_eq!(b.request("JOIN 3 2 second-key"), "JOINED");
    assert_eq!(a.request("SYNC"), "STATE 1 0 R 0 111");
    assert_eq!(a.request("GIFT 1 2"), "REJECT 1");
    assert_eq!(a.request("GIFT 2 2"), "GIFTED 2");
    assert_eq!(a.request("GIFT 2 3"), "REJECT 2");
    assert_eq!(b.request("SYNC"), "SUN 1 2 80");
    assert_eq!(b.read(), "STATE 1 0 R 0 111");
    assert_eq!(c.request("SYNC"), "STATE 1 0 R 0 111");
}
