use std::{fmt, sync::Arc, time::Duration};

use tokio::{
    sync::{Notify, OwnedSemaphorePermit, Semaphore, mpsc, oneshot},
    time::{sleep, timeout},
};
use webrtc::{
    api::{
        APIBuilder,
        setting_engine::{SctpMaxMessageSize, SettingEngine},
    },
    data_channel::{RTCDataChannel, data_channel_init::RTCDataChannelInit},
    ice_transport::{
        ice_candidate::RTCIceCandidateInit, ice_candidate_pair::RTCIceCandidatePair,
        ice_candidate_type::RTCIceCandidateType, ice_server::RTCIceServer,
    },
    peer_connection::{
        RTCPeerConnection, configuration::RTCConfiguration,
        peer_connection_state::RTCPeerConnectionState,
        policy::ice_transport_policy::RTCIceTransportPolicy,
        sdp::session_description::RTCSessionDescription,
    },
};

use crate::relay_diagnostics::diagnostic_tag;
use crate::spectate_wire::{MAX_DATAGRAM, SpectateLink};

use super::{
    PeerSpectate,
    config::{Config, IceServer, Path},
    diagnostics::Diagnostics,
    signal::{Negotiation, Routed},
    stream::{BUFFER_CAPACITY, MAX_CHUNK, PeerStream, Pipe},
};

const CANDIDATE_LIMIT: usize = 128;
const DATA_LABEL: &str = "pvz-relay-v4";
const SPECTATE_LABEL: &str = "pvz-spectate-v1";
const SPECTATE_SEND_TIMEOUT: Duration = Duration::from_millis(100);
const DRAIN_TIME: Duration = Duration::from_millis(350);
const BUFFER_POLL: Duration = Duration::from_millis(10);
const IO_TIMEOUT: Duration = Duration::from_secs(2);

#[cfg(test)]
mod tests;

pub(super) struct PathPeer {
    pub path: Path,
    pub stream: PeerStream,
    inbound: mpsc::Sender<Negotiation>,
}

impl PathPeer {
    pub fn signal(&self, negotiation: Negotiation) {
        if let Err(mpsc::error::TrySendError::Full(_)) = self.inbound.try_send(negotiation) {
            self.stream.0.close_during_negotiation();
        }
    }

    pub fn status(&self) -> (bool, bool, bool) {
        self.stream.0.status()
    }
}

pub(super) fn start_paths(
    config: &Config,
    assigned: &[IceServer],
    requested_paths: &[Path],
    attempt_id: &str,
    offerer: bool,
    output: &mpsc::Sender<Routed>,
    activity: &Arc<Notify>,
    budget: &Arc<Semaphore>,
) -> Vec<PathPeer> {
    let mut peers = Vec::new();
    let attempt = diagnostic_tag(attempt_id);
    for &path in config.paths() {
        let trace = PathDiagnostics {
            log: config.log.clone(),
            attempt,
            path,
        };
        if !requested_paths.contains(&path) {
            trace.write(format_args!("path_skipped reason=not_requested"));
            continue;
        }
        let ice_servers = config.ice_servers(path, assigned);
        if ice_servers.is_empty() {
            trace.write(format_args!("path_skipped reason=no_usable_ice_server"));
            continue;
        }
        let Ok(permit) = budget.clone().try_acquire_owned() else {
            trace.write(format_args!("path_skipped reason=path_limit"));
            break;
        };
        trace.write(format_args!(
            "path_start servers={} offerer={offerer}",
            ice_servers.len()
        ));
        let (inbound, input) = mpsc::channel(CANDIDATE_LIMIT);
        let pipe = Pipe::new(activity.clone());
        let worker = PathWorker {
            path,
            trace,
            attempt_id: attempt_id.to_owned(),
            offerer,
            output: output.clone(),
            input,
            lifecycle: ClosePipe(pipe.clone()),
            _permit: permit,
        };
        tokio::spawn(worker.run(ice_servers));
        peers.push(PathPeer {
            path,
            stream: PeerStream(pipe),
            inbound,
        });
    }
    peers
}

#[derive(Clone)]
struct PathDiagnostics {
    log: Diagnostics,
    attempt: u64,
    path: Path,
}

impl PathDiagnostics {
    fn write(&self, event: fmt::Arguments<'_>) {
        self.log.write(format_args!(
            "attempt={:016x} path={:?} {event}",
            self.attempt, self.path
        ));
    }
}

struct ClosePipe(Arc<Pipe>);

impl Drop for ClosePipe {
    fn drop(&mut self) {
        self.0.close();
    }
}

struct PathWorker {
    path: Path,
    trace: PathDiagnostics,
    attempt_id: String,
    offerer: bool,
    output: mpsc::Sender<Routed>,
    input: mpsc::Receiver<Negotiation>,
    lifecycle: ClosePipe,
    _permit: OwnedSemaphorePermit,
}

impl PathWorker {
    async fn run(mut self, ice_servers: Vec<RTCIceServer>) {
        let policy = match self.path {
            Path::Direct => RTCIceTransportPolicy::All,
            Path::Relay => RTCIceTransportPolicy::Relay,
        };
        let mut settings = SettingEngine::default();
        settings.set_sctp_max_message_size_can_send(SctpMaxMessageSize::Bounded(MAX_CHUNK as u32));
        settings.set_sctp_max_message_size_can_receive(MAX_CHUNK as u32);
        let api = APIBuilder::new().with_setting_engine(settings).build();
        let Ok(pc) = api
            .new_peer_connection(RTCConfiguration {
                ice_servers,
                ice_transport_policy: policy,
                ..Default::default()
            })
            .await
        else {
            self.trace
                .write(format_args!("path_failed stage=peer_connection"));
            return;
        };
        let side = self.lifecycle.0.spectate.clone();
        let dtls = pc.sctp().transport();
        let ice = dtls.ice_transport();
        let observed_side = side.clone();
        let trace = self.trace.clone();
        ice.on_selected_candidate_pair_change(Box::new(move |pair| {
            update_spectate_link(&observed_side, &trace, &pair);
            Box::pin(async {})
        }));
        let spectate_channel = match open_spectate_channel(&pc, &side).await {
            Ok(channel) => Some(channel),
            Err(_) => {
                side.close();
                self.trace
                    .write(format_args!("spectate_channel_create_failed"));
                None
            }
        };
        let result = self.establish(&pc).await;
        match self.finish_negotiation(result) {
            Ok(channel) => {
                if let Some(pair) = ice.get_selected_candidate_pair().await {
                    update_spectate_link(&side, &self.trace, &pair);
                }
                let spectating = spectate_channel.map(|spectator| {
                    tokio::spawn(drive_spectate(
                        side,
                        spectator,
                        self.lifecycle.0.clone(),
                        channel.clone(),
                    ))
                });
                self.trace.write(format_args!("data_channel_open"));
                self.drive(&channel).await;
                self.trace.write(format_args!("data_channel_end"));
                if let Some(spectating) = spectating {
                    spectating.abort();
                }
            }
            Err(stage) => self.trace.write(format_args!("path_failed stage={stage}")),
        }
        let _ = timeout(DRAIN_TIME, pc.close()).await;
    }

    async fn establish(
        &mut self,
        pc: &RTCPeerConnection,
    ) -> Result<Arc<RTCDataChannel>, &'static str> {
        let pipe = self.lifecycle.0.clone();
        let state_pipe = pipe.clone();
        let state_trace = self.trace.clone();
        pc.on_peer_connection_state_change(Box::new(move |state| {
            state_trace.write(format_args!("peer_state state={state:?}"));
            if matches!(
                state,
                RTCPeerConnectionState::Failed | RTCPeerConnectionState::Closed
            ) {
                state_pipe.close();
            }
            Box::pin(async {})
        }));
        let ice_trace = self.trace.clone();
        pc.on_ice_connection_state_change(Box::new(move |state| {
            ice_trace.write(format_args!("ice_state state={state:?}"));
            Box::pin(async {})
        }));
        let (local_ice, mut candidates) = mpsc::channel(CANDIDATE_LIMIT);
        let candidate_pipe = pipe.clone();
        let candidate_trace = self.trace.clone();
        pc.on_ice_candidate(Box::new(move |candidate| {
            if candidate.is_none() {
                candidate_trace.write(format_args!("local_gathering_end"));
            }
            let candidate = candidate.and_then(|candidate| {
                let family = if candidate.address.contains(':') {
                    "ipv6"
                } else {
                    "ipv4_or_name"
                };
                candidate_trace.write(format_args!(
                    "local_candidate type={:?} protocol={:?} family={family}",
                    candidate.typ, candidate.protocol
                ));
                candidate.to_json().ok()
            });
            if let Err(mpsc::error::TrySendError::Full(_)) = local_ice.try_send(candidate) {
                candidate_trace.write(format_args!("local_candidate_queue_full"));
                candidate_pipe.close_during_negotiation();
            }
            Box::pin(async {})
        }));
        // Both peers use the same ordered, reliable channel negotiated alongside the SDP.
        let channel = pc
            .create_data_channel(
                DATA_LABEL,
                Some(RTCDataChannelInit {
                    ordered: Some(true),
                    negotiated: Some(0),
                    ..Default::default()
                }),
            )
            .await
            .map_err(|_| "data_channel_create")?;
        let (open_notice, mut opened) = oneshot::channel();
        install_channel_handlers(&channel, &pipe, open_notice);

        if self.offerer {
            let offer = pc.create_offer(None).await.map_err(|_| "offer_create")?;
            let sdp = offer.sdp.clone();
            pc.set_local_description(offer)
                .await
                .map_err(|_| "offer_local_description")?;
            self.send(Negotiation::Offer { sdp })?;
            self.trace.write(format_args!("offer_sent"));
        }
        let mut remote_set = false;
        let mut remote_candidates = Vec::new();
        loop {
            let (closed, finishing) = pipe.stopping();
            if closed || finishing.is_some() {
                return Err("path_closed_before_data_channel");
            }
            tokio::select! {
                biased;
                notice = &mut opened => {
                    notice.map_err(|_| "path_closed_before_data_channel")?;
                    return Ok(channel);
                }
                _ = pipe.outgoing.notified() => {}
                candidate = candidates.recv(), if self.offerer || remote_set => {
                    self.send(Negotiation::Candidate { candidate: candidate.ok_or("local_candidate_stream_closed")? })?;
                }
                message = self.input.recv() => {
                    match message.ok_or("negotiation_stream_closed")? {
                        Negotiation::Offer { sdp } if !self.offerer && !remote_set => {
                            let offer = RTCSessionDescription::offer(sdp).map_err(|_| "offer_parse")?;
                            pc.set_remote_description(offer).await.map_err(|_| "offer_remote_description")?;
                            let answer = pc.create_answer(None).await.map_err(|_| "answer_create")?;
                            let sdp = answer.sdp.clone();
                            pc.set_local_description(answer).await.map_err(|_| "answer_local_description")?;
                            self.send(Negotiation::Answer { sdp })?;
                            self.trace.write(format_args!("answer_sent"));
                            remote_set = true;
                        }
                        Negotiation::Answer { sdp } if self.offerer && !remote_set => {
                            let answer = RTCSessionDescription::answer(sdp).map_err(|_| "answer_parse")?;
                            pc.set_remote_description(answer).await.map_err(|_| "answer_remote_description")?;
                            self.trace.write(format_args!("answer_received"));
                            remote_set = true;
                        }
                        Negotiation::Candidate { candidate } if remote_set => {
                            add_candidate(pc, candidate, &self.trace).await;
                        }
                        Negotiation::Candidate { candidate } if remote_candidates.len() < CANDIDATE_LIMIT => {
                            remote_candidates.push(candidate);
                        }
                        _ => return Err("unexpected_negotiation"),
                    }
                    if remote_set {
                        for candidate in remote_candidates.drain(..) {
                            add_candidate(pc, candidate, &self.trace).await;
                        }
                    }
                }
            }
        }
    }

    fn finish_negotiation(
        &mut self,
        result: Result<Arc<RTCDataChannel>, &'static str>,
    ) -> Result<Arc<RTCDataChannel>, &'static str> {
        // Selecting the game stream may drop the last signaling sender.
        self.input.close();
        let channel = result?;
        if !self.lifecycle.0.try_open() {
            return Err("path_closed_before_data_channel");
        }
        Ok(channel)
    }

    fn send(&self, negotiation: Negotiation) -> Result<(), &'static str> {
        self.output
            .try_send(Routed {
                attempt_id: self.attempt_id.clone(),
                path: self.path,
                negotiation,
            })
            .map_err(|_| "negotiation_send_failed")
    }

    async fn drive(&self, channel: &RTCDataChannel) {
        let pipe = &self.lifecycle.0;
        loop {
            let (closed, finishing) = pipe.stopping();
            if closed || finishing.is_some_and(|started| started.elapsed() >= DRAIN_TIME) {
                return;
            }
            let buffered = channel.buffered_amount().await;
            if buffered < BUFFER_CAPACITY {
                if let Some(chunk) = pipe.pop_outgoing() {
                    match timeout(IO_TIMEOUT, channel.send(&chunk)).await {
                        Ok(Ok(count)) if count == chunk.len() => pipe.delivered(count),
                        _ => {
                            self.trace.write(format_args!("data_channel_send_failed"));
                            return;
                        }
                    }
                    continue;
                }
                if finishing.is_some() && buffered == 0 {
                    return;
                }
            }
            if buffered >= BUFFER_CAPACITY || finishing.is_some() {
                tokio::select! {
                    _ = pipe.outgoing.notified() => {}
                    _ = sleep(BUFFER_POLL) => {}
                }
            } else {
                pipe.outgoing.notified().await;
            }
        }
    }
}

fn update_spectate_link(side: &PeerSpectate, trace: &PathDiagnostics, pair: &RTCIceCandidatePair) {
    use RTCIceCandidateType::{Relay, Unspecified};
    let link = match (pair.local.typ, pair.remote.typ) {
        (Relay, _) | (_, Relay) => SpectateLink::Turn,
        (Unspecified, _) | (_, Unspecified) => SpectateLink::Unknown,
        _ => SpectateLink::Direct,
    };
    if side.set_link(link) {
        trace.write(format_args!(
            "spectate_ice link={} local={} remote={}",
            link.label(),
            pair.local.typ,
            pair.remote.typ
        ));
    }
}

async fn open_spectate_channel(
    pc: &RTCPeerConnection,
    side: &Arc<PeerSpectate>,
) -> webrtc::error::Result<Arc<RTCDataChannel>> {
    let channel = pc
        .create_data_channel(
            SPECTATE_LABEL,
            Some(RTCDataChannelInit {
                ordered: Some(false),
                max_retransmits: Some(0),
                negotiated: Some(2),
                ..Default::default()
            }),
        )
        .await?;
    let open = side.clone();
    channel.on_open(Box::new(move || {
        open.open();
        Box::pin(async {})
    }));
    let incoming = side.clone();
    channel.on_message(Box::new(move |message| {
        if !message.is_string {
            incoming.ingest(message.data);
        }
        Box::pin(async {})
    }));
    let close = side.clone();
    channel.on_close(Box::new(move || {
        close.close();
        Box::pin(async {})
    }));
    let error = side.clone();
    channel.on_error(Box::new(move |_| {
        error.close();
        Box::pin(async {})
    }));
    Ok(channel)
}

async fn drive_spectate(
    side: Arc<PeerSpectate>,
    channel: Arc<RTCDataChannel>,
    pipe: Arc<Pipe>,
    control: Arc<RTCDataChannel>,
) {
    loop {
        let (open, closed) = side.status();
        if closed {
            return;
        }
        if !open {
            side.changed.notified().await;
            continue;
        }
        let Some(packet) = side.pop_outgoing() else {
            side.changed.notified().await;
            continue;
        };
        let pending = async {
            while pipe.control_pending()
                || control.buffered_amount().await != 0
                || channel.buffered_amount().await >= MAX_DATAGRAM
            {
                sleep(Duration::from_millis(1)).await;
            }
        };
        if timeout(SPECTATE_SEND_TIMEOUT, pending).await.is_err() {
            continue;
        }
        match timeout(SPECTATE_SEND_TIMEOUT, channel.send(&packet)).await {
            Ok(Ok(sent)) if sent == packet.len() => {}
            Ok(_) => {
                side.close();
                return;
            }
            Err(_) => {}
        }
    }
}

async fn add_candidate(
    pc: &RTCPeerConnection,
    candidate: Option<RTCIceCandidateInit>,
    trace: &PathDiagnostics,
) {
    if pc
        .add_ice_candidate(candidate.unwrap_or_default())
        .await
        .is_err()
    {
        trace.write(format_args!("remote_candidate_rejected"));
    }
}

fn install_channel_handlers(
    channel: &RTCDataChannel,
    pipe: &Arc<Pipe>,
    opened: oneshot::Sender<()>,
) {
    channel.on_open(Box::new(move || {
        let _ = opened.send(());
        Box::pin(async {})
    }));
    let message_pipe = pipe.clone();
    channel.on_message(Box::new(move |message| {
        if message.is_string {
            message_pipe.close();
        } else {
            message_pipe.receive(&message.data);
        }
        Box::pin(async {})
    }));
    let close_pipe = pipe.clone();
    channel.on_close(Box::new(move || {
        close_pipe.close();
        Box::pin(async {})
    }));
    let error_pipe = pipe.clone();
    channel.on_error(Box::new(move |_| {
        error_pipe.close();
        Box::pin(async {})
    }));
}
