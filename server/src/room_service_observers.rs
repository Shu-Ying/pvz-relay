use std::fmt::Write as _;

use super::*;

pub(crate) const PLAYER_SEATS: usize = 4;
pub(crate) const OBSERVER_SEATS: usize = 2;
pub(crate) const PARTNER_VIEWER_OFFSET: usize = PLAYER_SEATS + OBSERVER_SEATS;
pub(crate) const VIEWER_SEATS: usize = PARTNER_VIEWER_OFFSET + PLAYER_SEATS;

// Wire seats are one-based. Partner slots 7..=10 are aliases, never publishers.
// Viewer indices and the returned publisher index are zero-based.
pub(crate) fn spectate_source(viewer: usize, seat: usize) -> Result<Option<usize>, RoomError> {
    let source = match seat {
        0 => return Ok(None),
        1..=PLAYER_SEATS => seat - 1,
        n if n > PARTNER_VIEWER_OFFSET && n <= VIEWER_SEATS => n - PARTNER_VIEWER_OFFSET - 1,
        _ => return Err("SEAT"),
    };
    Ok((viewer != source && viewer != PARTNER_VIEWER_OFFSET + source).then_some(source))
}

impl RoomState {
    pub(super) fn observer_matching(&self, predicate: impl Fn(&Member) -> bool) -> Option<usize> {
        self.observers
            .iter()
            .position(|slot| slot.as_ref().is_some_and(&predicate))
    }

    pub(super) fn observer_connection(&self, connection: u64) -> Option<usize> {
        self.observer_matching(|member| member.connection == Some(connection))
    }

    pub(super) fn viewer_member(&self, index: usize) -> Option<&Member> {
        if index < PLAYER_SEATS {
            self.members.get(index)?.as_ref()
        } else if index < PARTNER_VIEWER_OFFSET {
            self.observers.get(index - PLAYER_SEATS)?.as_ref()
        } else {
            self.members.get(index - PARTNER_VIEWER_OFFSET)?.as_ref()?.partner.as_deref()
        }
    }

    pub(super) fn reattach_observer(&mut self, index: usize, connection: u64, now: Instant) {
        let member = self.observers[index].as_mut().expect("reserved observer");
        member.connection = Some(connection);
        member.coop_capable = false;
        member.last_traffic = now;
        member.disconnected_at = None;
    }

    pub(super) fn mark_observer_offline(&mut self, index: usize, now: Instant) {
        let member = self.observers[index].as_mut().expect("connected observer");
        member.connection = None;
        member.disconnected_at = Some(now);
    }

    pub(super) fn tick_observers(&mut self, now: Instant) {
        let reservation = if self.phase == Phase::Waiting {
            WAITING_RESERVATION
        } else {
            MATCH_OBSERVER_RESERVATION
        };
        #[cfg(feature = "online-server")]
        let phase_label = self.phase_label();
        #[cfg(feature = "online-server")]
        let online_hosted = self.settings.port.is_none();
        for (obs_idx, slot) in self.observers.iter_mut().enumerate() {
            let Some(member) = slot else { continue };
            let silence = member.last_traffic + HEARTBEAT;
            if member.online() && now >= silence {
                member.connection = None;
                member.disconnected_at = Some(silence);
                #[cfg(feature = "online-server")]
                if online_hosted {
                    let seat = PLAYER_SEATS + obs_idx + 1;
                    eprintln!(
                        "pvz-relay-server room offline room={} seat={seat} role=observer phase={phase_label} reason=heartbeat_timeout",
                        self.id
                    );
                }
            }
            if member.expired(now, reservation) {
                #[cfg(feature = "online-server")]
                if online_hosted {
                    let seat = PLAYER_SEATS + obs_idx + 1;
                    eprintln!(
                        "pvz-relay-server room evict room={} seat={seat} role=observer phase={phase_label} reason=observer_timeout",
                        self.id
                    );
                }
                preserve_unconfirmed_coin_credits(&mut self.evicted_coin_credits, member);
                *slot = None;
            }
            #[cfg(not(feature = "online-server"))]
            let _ = obs_idx;
        }
    }

    pub(super) fn admit_observer(
        &mut self,
        connection: u64,
        profile: MemberProfile<'_>,
        password: &str,
        now: Instant,
    ) -> Result<(), RoomError> {
        if self.vote_kicked_identities.contains(profile.identity)
            || self.vote_kicked_keys.contains(profile.key)
        {
            return Err("VOTE_KICKED");
        }
        if self.kicked_identities.contains(profile.identity)
            || self.kicked_keys.contains_key(profile.key)
        {
            return Err("KICKED");
        }
        if let Some(seat) = self.partner_matching(|m| {
            m.key == profile.key && m.identity == profile.identity && m.observer_origin.is_some()
        }) {
            self.reattach_partner(seat, connection, now);
            return Ok(());
        }
        if !self.settings.allow_spectate {
            return Err("SPECTATE_DISABLED");
        }
        if let Some(index) =
            self.observer_matching(|m| m.key == profile.key && m.identity == profile.identity)
        {
            self.reattach_observer(index, connection, now);
            return Ok(());
        }
        if self.host_seat().is_none() {
            return Err("NOT_FOUND");
        }
        if self.settings.password != password {
            return Err("PASSWORD");
        }
        let duplicate = |m: &Member| m.key == profile.key || m.identity == profile.identity;
        if self
            .members
            .iter()
            .chain(&self.observers)
            .flatten()
            .any(|m| duplicate(m) || m.partner.as_deref().is_some_and(duplicate))
        {
            return Err("SESSION");
        }
        let slot = self
            .observers
            .iter_mut()
            .find(|slot| slot.is_none())
            .ok_or("WATCH_FULL")?;
        let mut member = prepare_member(profile, false, connection, now)?;
        member.watch_capable = true;
        *slot = Some(member);
        Ok(())
    }

    pub(super) fn mark_watch_capable(&mut self, connection: u64) -> Result<String, RoomError> {
        if let Some(index) = self.observer_connection(connection) {
            self.observers[index].as_mut().unwrap().watch_capable = true;
        } else if let Some(seat) = self.partner_connection_seat(connection) {
            self.member_mut(seat)
                .partner
                .as_mut()
                .unwrap()
                .watch_capable = true;
        } else if let Some(seat) = self.connection_seat(connection) {
            self.member_mut(seat).watch_capable = true;
        } else {
            return Err("SESSION");
        }
        Ok("WATCH_CAPABLE\n".into())
    }

    pub(super) fn move_to_observer(
        &mut self,
        connection: u64,
        index: &str,
    ) -> Result<String, RoomError> {
        self.require_waiting()?;
        if !self.settings.allow_spectate {
            return Err("SPECTATE_DISABLED");
        }
        let seat = self.connection_seat(connection).ok_or("WATCH_ROLE")?;
        let member = self.member(seat);
        if member.host {
            return Err("NOT_HOST");
        }
        if member.ready {
            return Err("READY");
        }
        if member.partner.is_some() {
            return Err("COOP_ROLE");
        }
        let index = index
            .parse::<usize>()
            .ok()
            .and_then(|i| i.checked_sub(1))
            .filter(|i| *i < OBSERVER_SEATS)
            .ok_or("SEAT")?;
        if self.observers[index].is_some() {
            return Err("WATCH_FULL");
        }
        let mut observer = self.members[seat - 1].take().expect("attached player");
        observer.watch_capable = true;
        let id = observer.id;
        self.observers[index] = Some(observer);
        self.clear_swap_for(seat);
        self.coop_invites
            .retain(|from, to| *from != id && *to != id);
        Ok("OK\n".into())
    }

    pub(super) fn observer_command(
        &mut self,
        index: usize,
        connection: u64,
        parts: &[&str],
        now: Instant,
    ) -> Result<String, RoomError> {
        let coop_enabled = self.effective_coop_enabled();
        let observer = self.observers[index].as_mut().expect("attached observer");
        observer.last_traffic = now;
        match parts {
            ["SYNC"]
            | ["SYNC", "RESULTS"]
            | ["SYNC", "RESULTS", "ANIM"] => {
                let host = self.host_seat().ok_or("CLOSED")?;
                return Ok(self.sync(host, connection, false, false, now));
            }
            ["SYNC", rev]
            | ["SYNC", "RESULTS", rev]
            | ["SYNC", "RESULTS", "ANIM", rev]
                if rev.parse::<u64>().is_ok() =>
            {
                let host = self.host_seat().ok_or("CLOSED")?;
                return Ok(self.sync(host, connection, false, false, now));
            }
            ["PING"] => return Ok("PONG\n".into()),
            ["LEAVE"] => {
                preserve_unconfirmed_coin_credits(&mut self.evicted_coin_credits, observer);
                self.observers[index] = None;
                return Ok("LEFT\n".into());
            }
            ["AVATAR", avatar] => observer.avatar = parse_avatar(avatar)?,
            ["WATCH_PLAY", target] => {
                self.require_waiting()?;
                let target = self.parse_seat(target)? - 1;
                if !self.valid_saved_seat(target) || self.members[target].is_some() {
                    return Err("SEAT");
                }
                let mut player = self.observers[index].take().expect("attached observer");
                self.coop_invites.remove(&player.id);
                player.ready = false;
                self.members[target] = Some(player);
            }
            ["COOP_CAP", "1", "2", "1"] if coop_enabled && observer.coop_capable && observer.coop_revision == 2 => {
                return Ok("COOP_CAPABLE 1 2 1\n".into());
            }
            ["COOP_CAP", "1", revision @ ("1" | "2")] if coop_enabled => {
                observer.coop_capable = true;
                observer.coop_revision = if *revision == "2" { 2 } else { 1 };
                return Ok(format!("COOP_CAPABLE 1 {revision}\n"));
            }
            ["COOP_CAP", ..] | ["COOP_INVITE", ..] if !coop_enabled => {
                return Err("COOP_DISABLED");
            }
            ["COOP_INVITE", target, id] if coop_enabled => {
                let from = observer.id;
                let revision = observer.coop_revision;
                let capable = observer.coop_capable;
                self.require_waiting()?;
                let target = self.member(self.parse_target(target, id)?);
                if !target.online() || target.partner.is_some() {
                    return Err("COOP_PAIR");
                }
                if !capable
                    || revision != 2
                    || !target.coop_capable
                    || target.coop_revision != revision
                {
                    return Err("COOP_VERSION");
                }
                if self
                    .coop_invites
                    .iter()
                    .any(|(&a, &b)| [a, b].contains(&from) || [a, b].contains(&target.id))
                {
                    return Err("COOP_INVITE");
                }
                self.coop_invites.insert(from, target.id);
            }
            ["COOP_CANCEL"] => {
                self.coop_invites.remove(&observer.id);
            }
            _ => return Err("WATCH_ROLE"),
        }
        Ok("OK\n".into())
    }

    pub(super) fn reply_to_observer(
        &mut self,
        seat: SeatId,
        index: usize,
        accept: bool,
    ) -> Result<String, RoomError> {
        let player = self.member(seat);
        let observer = self.observers[index].as_ref().expect("inviting observer");
        if accept {
            if player.partner.is_some() {
                return Err("COOP_PAIR");
            }
            if !player.coop_capable
                || !observer.coop_capable
                || player.coop_revision != 2
                || observer.coop_revision != 2
            {
                return Err("COOP_VERSION");
            }
        }
        let inviter = observer.id;
        if accept {
            let mut partner = self.observers[index].take().expect("inviting observer");
            partner.observer_origin = Some(index);
            let match_id = self.match_id;
            self.member_mut(seat).pair_with(partner, match_id);
            self.clear_swap_for(seat);
        }
        self.coop_invites.remove(&inviter);
        Ok("OK\n".into())
    }

    pub(super) fn split_to_observer(
        &mut self,
        seat: SeatId,
        preferred: usize,
    ) -> Result<(), RoomError> {
        let index = if self.observers[preferred].is_none() {
            preferred
        } else {
            self.observers
                .iter()
                .position(Option::is_none)
                .ok_or("WATCH_FULL")?
        };
        let player = self.member_mut(seat);
        player.ready = false;
        let mut partner = *player.partner.take().expect("observer partner");
        partner.observer_origin = None;
        self.observers[index] = Some(partner);
        Ok(())
    }

    pub(super) fn evict_all_observers(&mut self) {
        for slot in &mut self.observers {
            let Some(mut observer) = slot.take() else { continue };
            preserve_unconfirmed_coin_credits(&mut self.evicted_coin_credits, &mut observer);
            let id = observer.id;
            self.coop_invites
                .retain(|from, to| *from != id && *to != id);
            if let Some(conn) = observer.connection {
                self.spectate_disabled_connections.insert(conn);
                self.chat.detach(conn);
                self.sync_cache.remove(&conn);
            }
        }
    }

    pub(super) fn append_watch_seats(&self, reply: &mut String) {
        let hosted = self.settings.port.is_none();
        for (index, slot) in self.observers.iter().enumerate() {
            if let Some(member) = slot {
                write!(
                    reply,
                    "WATCH_SEAT {} {} {} {} {}",
                    index + 1,
                    member.id,
                    u8::from(member.online()),
                    member.avatar,
                    member.name
                )
                .unwrap();
                if hosted {
                    writeln!(
                        reply,
                        " {} {}",
                        member.avatar_token.as_deref().unwrap_or("-"),
                        member.avatar_rev
                    )
                    .unwrap();
                } else {
                    reply.push('\n');
                }
            } else if hosted {
                writeln!(reply, "WATCH_SEAT {} 0 0 0 - - 0", index + 1).unwrap();
            } else {
                writeln!(reply, "WATCH_SEAT {} 0 0 0 -", index + 1).unwrap();
            }
        }
    }
}
