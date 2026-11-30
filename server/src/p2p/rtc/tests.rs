use std::{
    future::Future,
    io::{Read, Write},
    sync::atomic::{AtomicBool, Ordering},
    task::{Context, Wake, Waker},
};

use super::*;

const TEST_TIMEOUT: Duration = Duration::from_secs(10);

struct ObserveSignalingClose {
    pipe: Arc<Pipe>,
    woke_before_publication: AtomicBool,
}

impl Wake for ObserveSignalingClose {
    fn wake(self: Arc<Self>) {
        self.woke_before_publication
            .store(!self.pipe.status().0, Ordering::Relaxed);
    }
}

fn path(offerer: bool, activity: &Arc<Notify>) -> (PathPeer, PathWorker, mpsc::Receiver<Routed>) {
    let (inbound, input) = mpsc::channel(CANDIDATE_LIMIT);
    let (output, outgoing) = mpsc::channel(CANDIDATE_LIMIT);
    let pipe = Pipe::new(activity.clone());
    let log_path = std::env::temp_dir()
        .join(format!("pvz-relay-test-{}", std::process::id()))
        .join("relay-p2p.json");
    let trace = PathDiagnostics {
        log: Diagnostics::new(&log_path.to_string_lossy(), "test"),
        attempt: 0,
        path: Path::Direct,
    };
    let peer = PathPeer {
        path: trace.path,
        stream: PeerStream(pipe.clone()),
        inbound,
    };
    let worker = PathWorker {
        path: trace.path,
        trace,
        attempt_id: "loopback".to_owned(),
        offerer,
        output,
        input,
        lifecycle: ClosePipe(pipe),
        _permit: Arc::new(Semaphore::new(1)).try_acquire_owned().unwrap(),
    };
    (peer, worker, outgoing)
}

#[tokio::test]
async fn handoff_closes_signaling_before_game_traffic_takes_over() {
    let mut settings = SettingEngine::default();
    settings.set_include_loopback_candidate(true);
    settings.set_ip_filter(Box::new(|ip| ip.is_loopback()));
    let api = APIBuilder::new().with_setting_engine(settings).build();
    let offer_pc = api.new_peer_connection(Default::default()).await.unwrap();
    let answer_pc = api.new_peer_connection(Default::default()).await.unwrap();
    let offer_activity = Arc::new(Notify::new());
    let answer_activity = Arc::new(Notify::new());
    let (offer_peer, mut offer_worker, mut offers) = path(true, &offer_activity);
    let (answer_peer, mut answer_worker, mut answers) = path(false, &answer_activity);

    let (offer_channel, answer_channel) = timeout(TEST_TIMEOUT, async {
        tokio::select! {
            result = async {
                tokio::try_join!(offer_worker.establish(&offer_pc), answer_worker.establish(&answer_pc))
            } => result.unwrap(),
            () = async {
                loop {
                    tokio::select! {
                        offer = offers.recv() => answer_peer.signal(offer.unwrap().negotiation),
                        answer = answers.recv() => offer_peer.signal(answer.unwrap().negotiation),
                    }
                }
            } => unreachable!(),
        }
    })
    .await
    .expect("loopback data channels did not open");

    assert_eq!(offer_peer.status(), (false, false, false));
    assert_eq!(answer_peer.status(), (false, false, false));
    let observer = Arc::new(ObserveSignalingClose {
        pipe: offer_peer.stream.0.clone(),
        woke_before_publication: AtomicBool::new(false),
    });
    let waker = Waker::from(observer.clone());
    let mut closed = Box::pin(offer_peer.inbound.closed());
    assert!(
        closed
            .as_mut()
            .poll(&mut Context::from_waker(&waker))
            .is_pending()
    );
    let offer_channel = offer_worker.finish_negotiation(Ok(offer_channel)).unwrap();
    assert!(observer.woke_before_publication.load(Ordering::Relaxed));
    drop(closed);
    assert!(offer_peer.inbound.is_closed());
    assert!(offer_peer.status().0);
    let PathPeer {
        stream: mut offer_stream,
        inbound,
        ..
    } = offer_peer;
    drop(inbound);

    let request = b"first game packet";
    offer_stream.write_all(request).unwrap();
    timeout(TEST_TIMEOUT, async {
        tokio::select! {
            _ = offer_worker.drive(&offer_channel) => panic!("game channel closed after handoff"),
            _ = answer_activity.notified() => {}
        }
    })
    .await
    .expect("peer did not receive game traffic after signaling closed");
    assert_eq!(answer_peer.status(), (false, true, false));

    assert!(!answer_peer.inbound.is_closed());
    let answer_channel = answer_worker
        .finish_negotiation(Ok(answer_channel))
        .unwrap();
    assert!(answer_peer.inbound.is_closed());
    assert_eq!(answer_peer.status(), (true, true, false));
    let PathPeer {
        stream: mut answer_stream,
        inbound,
        ..
    } = answer_peer;
    drop(inbound);
    let mut received = [0; b"first game packet".len()];
    answer_stream.read_exact(&mut received).unwrap();
    assert_eq!(&received, request);

    // Consume the readiness notification before waiting for the reply.
    timeout(TEST_TIMEOUT, offer_activity.notified())
        .await
        .unwrap();
    let reply = b"game reply";
    answer_stream.write_all(reply).unwrap();
    timeout(TEST_TIMEOUT, async {
        tokio::select! {
            _ = answer_worker.drive(&answer_channel) => panic!("peer channel closed after handoff"),
            _ = offer_activity.notified() => {}
        }
    })
    .await
    .expect("offerer did not receive the game reply");
    assert_eq!(offer_stream.0.status(), (true, true, false));
    let mut received = [0; b"game reply".len()];
    offer_stream.read_exact(&mut received).unwrap();
    assert_eq!(&received, reply);
    offer_pc.close().await.unwrap();
    answer_pc.close().await.unwrap();
}

#[test]
fn stopped_pipe_cannot_be_published_or_selected() {
    for published in [false, true] {
        let closed = Pipe::new(Arc::new(Notify::new()));
        let finishing = Pipe::new(Arc::new(Notify::new()));
        if published {
            assert!(closed.try_open());
            assert!(finishing.try_open());
        }
        closed.receive(b"game data");
        closed.close();
        drop(PeerStream(finishing.clone()));

        assert!(!closed.try_open());
        assert!(!finishing.try_open());
        assert_eq!(closed.status(), (false, true, true));
        assert_eq!(finishing.status(), (false, false, false));
    }
}

#[tokio::test]
async fn negotiation_sender_dropped_before_open_still_fails() {
    let api = APIBuilder::new().build();
    let pc = api.new_peer_connection(Default::default()).await.unwrap();
    let (peer, mut worker, _outgoing) = path(false, &Arc::new(Notify::new()));
    let PathPeer {
        stream, inbound, ..
    } = peer;
    drop(inbound);

    let result = timeout(TEST_TIMEOUT, worker.establish(&pc)).await.unwrap();
    assert!(matches!(result, Err("negotiation_stream_closed")));
    assert!(!stream.0.status().0);
    pc.close().await.unwrap();
}

#[test]
fn full_negotiation_queue_only_closes_an_unpublished_path() {
    let activity = Arc::new(Notify::new());
    let (peer, _worker, _outgoing) = path(false, &activity);
    for _ in 0..peer.inbound.capacity() {
        peer.signal(Negotiation::Candidate { candidate: None });
    }
    assert_eq!(peer.status(), (false, false, false));
    peer.signal(Negotiation::Candidate { candidate: None });
    assert_eq!(peer.status(), (false, false, true));

    let (peer, mut worker, _outgoing) = path(false, &activity);
    for _ in 0..peer.inbound.capacity() {
        peer.signal(Negotiation::Candidate { candidate: None });
    }
    let event = peer
        .inbound
        .try_send(Negotiation::Candidate { candidate: None });
    assert!(matches!(event, Err(mpsc::error::TrySendError::Full(_))));
    // The full result was observed before readiness but handled after publication.
    worker.input.close();
    assert!(peer.stream.0.try_open());
    peer.stream.0.close_during_negotiation();
    peer.signal(Negotiation::Candidate { candidate: None });
    assert_eq!(peer.status(), (true, false, false));
}
