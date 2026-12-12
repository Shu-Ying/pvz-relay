mod maintenance;
mod config;
mod coop_transport;
mod game_config;
mod protocol;
mod rooms;
mod spectate;
mod spectate_budget;
mod transport;

#[cfg(test)]
mod tests;

use std::{
    io,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use tokio::{
    net::TcpListener,
    sync::Semaphore,
    time::{MissedTickBehavior, interval},
};

use config::Settings;
use rooms::Rooms;

pub async fn run() -> io::Result<()> {
    let settings = Settings::load()?;
    let listener = TcpListener::bind(settings.bind).await.map_err(|error| {
        io::Error::new(error.kind(), format!("bind {}: {error}", settings.bind))
    })?;
    eprintln!(
        "pvz-relay-server startup listen={} max_rooms={} requires_password={}",
        listener.local_addr()?,
        settings.max_rooms,
        settings.requires_password()
    );
    tokio::select! {
        result = serve(listener, settings) => result,
        result = tokio::signal::ctrl_c() => result,
    }
}

async fn serve(listener: TcpListener, settings: Settings) -> io::Result<()> {
    let header_slots = Arc::new(Semaphore::new(64));
    let slots = Arc::new(transport::Slots::new(settings.max_rooms));
    let rooms = Arc::new(Rooms::new(settings.max_rooms, settings.empty_room_ttl)
        .with_coop(settings.coop_pair_rate.is_some()).with_game_config(crate::game_config::config_path()?));
    rooms.config.latest();
    let burst = settings.spectate.map_or(0, |limits| limits.max_frame_bytes() + spectate::FRAME_HEADER)
        .max(if settings.coop_pair_rate.is_some() { crate::coop::MAX_FRAME + 4 } else { 0 });
    let global = Arc::new(Mutex::new(spectate_budget::GlobalBudget::new(settings.frame_budget_rate, burst, Instant::now())));
    let spectate = settings.spectate.map(|limits| spectate::Service::with_budget(limits, global.clone())).map(Arc::new);
    let settings = Arc::new(settings);
    let mut next_connection = 0_u64;
    let mut sweep = interval(Duration::from_millis(250));
    sweep.set_missed_tick_behavior(MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            _ = sweep.tick() => {
                let now = Instant::now();
                rooms.sweep(now);
                // One filesystem poll for all subscribers. Wake them only on a
                // new schedule, a countdown milestone or cancellation.
                let event = maintenance::pending().map(|p| p.event());
                rooms.maintenance_event.send_if_modified(|last| {
                    if *last == event { return false; }
                    *last = event;
                    true
                });
                if let Some(spectate) = &spectate {
                    spectate.sweep(now);
                }
            },
            result = listener.accept() => {
                let (socket, _) = result?;
                let Ok(permit) = Arc::clone(&header_slots).try_acquire_owned() else { continue };
                next_connection += 1;
                let connection = next_connection;
                let settings = Arc::clone(&settings);
                let rooms = Arc::clone(&rooms);
                let slots = Arc::clone(&slots);
                let spectate = spectate.clone();
                let global = global.clone();
                tokio::spawn(async move {
                    transport::handle(socket, connection, permit, &slots, &settings, &rooms, spectate.as_deref(), global).await;
                });
            }
        }
    }
}
