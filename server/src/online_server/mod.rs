pub(crate) mod cloud_save_client;
mod avatar_cache;
mod maintenance;
mod stats_http;
pub(crate) fn release_version() -> Option<String> {
    maintenance::release_version()
}
mod config;
mod coop_transport;
mod game_config;
mod protocol;
#[cfg(all(test, feature = "online-client"))]
pub(crate) use protocol::Request as AdmissionRequest;
mod rooms;
mod spectate;
mod spectate_budget;
mod transport;

#[cfg(test)]
mod tests;
#[cfg(all(test, feature = "online-client"))]
mod profile_sync_tests;
#[cfg(all(test, feature = "online-client"))]
mod avatar_tests;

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
    let mut args = std::env::args_os().skip(1);
    let (config_path, check) = match (args.next(), args.next(), args.next()) {
        (Some(flag), Some(path), None) if flag == "--config" || flag == "--check-config" => {
            (std::path::PathBuf::from(path), flag == "--check-config")
        }
        (None, None, None) => {
            let path = match std::env::var_os("PVZ_RELAY_SERVER_CONFIG").filter(|p| !p.is_empty()) {
                Some(p) => p.into(),
                None => config::discover(
                    std::env::current_exe()?
                        .parent()
                        .ok_or_else(|| io::Error::other("missing executable directory"))?,
                )?,
            };
            (path, false)
        }
        _ => {
            return Err(io::Error::other(
                "usage: pvz-relay-server [--config PATH | --check-config PATH]",
            ));
        }
    };
    let config::Candidate { settings, filter } = config::Candidate::read(&config_path)?;
    if check {
        if let Some(game_cfg) = std::env::var_os("PVZ_GAME_CONFIG").filter(|p| !p.is_empty()) {
            crate::game_config::GameConfig::from_file(std::path::Path::new(&game_cfg))?;
        } else if let Some(sibling) = config_path.parent().map(|d| d.join("game_config.json"))
            && sibling.is_file()
        {
            crate::game_config::GameConfig::from_file(&sibling)?;
        }
        println!(
            "OK {} bind={} max_rooms={}",
            config_path.display(),
            settings.bind,
            settings.max_rooms
        );
        return Ok(());
    }
    crate::room_service::chat::install(filter);
    let listener = TcpListener::bind(settings.bind).await.map_err(|error| {
        io::Error::new(error.kind(), format!("bind {}: {error}", settings.bind))
    })?;
    eprintln!(
        "pvz-relay-server startup listen={} max_rooms={} requires_password={}",
        listener.local_addr()?,
        settings.max_rooms,
        settings.requires_password()
    );
    let path = std::env::var_os("PVZ_STATS_DB_PATH")
        .filter(|p| !p.is_empty())
        .unwrap_or_else(|| "./data/stats.db".into());
    let (stats, _drain) = match crate::stats::Service::start(std::path::Path::new(&path)) {
        Ok((s, d)) => (Some(s), Some(d)),
        Err(error) => {
            eprintln!("WARN stats unavailable: {error}");
            (None, None)
        }
    };
    tokio::select! {
        result = serve_with_stats(listener, settings, stats, Some(config_path)) => result,
        result = terminate() => result,
        result = tokio::signal::ctrl_c() => result,
    }
}

async fn terminate() -> io::Result<()> {
    #[cfg(unix)]
    {
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?.recv().await;
        Ok(())
    }
    #[cfg(not(unix))]
    std::future::pending().await
}

#[cfg(test)]
async fn serve(listener: TcpListener, settings: Settings) -> io::Result<()> {
    serve_with_stats(listener, settings, None, None).await
}

#[cfg(test)]
async fn serve_with_rooms(
    listener: TcpListener,
    settings: Settings,
    rooms: Arc<Rooms>,
) -> io::Result<()> {
    serve_inner(listener, settings, None, None, Some(rooms)).await
}

async fn serve_with_stats(
    listener: TcpListener,
    settings: Settings,
    stats: Option<crate::stats::Service>,
    config_path: Option<std::path::PathBuf>,
) -> io::Result<()> {
    serve_inner(listener, settings, stats, config_path, None).await
}

async fn serve_inner(
    listener: TcpListener,
    settings: Settings,
    stats: Option<crate::stats::Service>,
    config_path: Option<std::path::PathBuf>,
    rooms_override: Option<Arc<Rooms>>,
) -> io::Result<()> {
    let header_slots = Arc::new(Semaphore::new(64));
    let slots = Arc::new(transport::Slots::new(settings.max_rooms));
    let avatar_cache = Arc::new(avatar_cache::AvatarCache::new(
        settings.avatar_cache_max_entries,
        settings.avatar_cache_max_bytes,
        settings.avatar_cache_ttl,
    ));
    let rooms = match rooms_override {
        Some(existing) => existing,
        None => Arc::new(
            Rooms::new(settings.max_rooms, settings.empty_room_ttl)
                .with_cloud(settings.cloud.clone())
                .with_speedrun(settings.speedrun.clone())
                .with_stats(stats)
                .with_coop(settings.coop_pair_rate.is_some())
                .with_game_config(crate::game_config::config_path()?),
        ),
    };
    rooms.config.latest();
    let burst = settings.spectate.map_or(0, |limits| limits.max_frame_bytes() + spectate::FRAME_HEADER)
        .max(if settings.coop_pair_rate.is_some() { crate::coop::MAX_FRAME + 4 } else { 0 });
    let global = Arc::new(Mutex::new(spectate_budget::GlobalBudget::new(settings.frame_budget_rate, burst, Instant::now())));
    global.lock().unwrap().configure(&settings, Instant::now());
    let mut reload = interval(Duration::from_secs(5));
    reload.tick().await;
    let spectate = settings.spectate.map(|limits| spectate::Service::with_budget(limits, global.clone())).map(Arc::new);
    let settings = Arc::new(settings);
    let mut next_connection = 0_u64;
    let mut last_accept_error_log: Option<Instant> = None;
    let mut suppressed_accept_errors = 0_u64;
    let mut pressure = interval(Duration::from_millis(100));
    pressure.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut sweep = interval(Duration::from_millis(250));
    sweep.set_missed_tick_behavior(MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            _ = pressure.tick(), if spectate.is_some() => {
                let hint = global.lock().unwrap().spectator_spacing(Instant::now());
                if let Some(service) = &spectate { service.refresh(None, Some(hint)); }
            }
            _ = reload.tick(), if config_path.is_some() => {
                // Apply pacing, frame budgets, and max_rooms without interrupting active sockets or rooms.
                let Some(path) = config_path.clone() else { continue };
                match tokio::task::spawn_blocking(move || config::Candidate::read(&path)).await {
                    Ok(Ok(config::Candidate { settings: next, filter })) if next.coop_pair_rate.is_some() == settings.coop_pair_rate.is_some() => {
                        crate::room_service::chat::install(filter);
                        let prev_rooms = rooms.set_max_rooms(next.max_rooms);
                        slots.grow_for_rooms(next.max_rooms);
                        if prev_rooms != next.max_rooms {
                            eprintln!("INFO hot-reloaded max_rooms {} -> {}", prev_rooms, next.max_rooms);
                        }
                        let hint = {
                            let mut budget = global.lock().unwrap();
                            let now = Instant::now();
                            budget.configure(&next, now);
                            budget.spectator_spacing(now)
                        };
                        if let Some(service) = &spectate { service.refresh(next.spectate, Some(hint)); }
                    }
                    Ok(Ok(_)) => eprintln!("WARN coop_enabled change requires restart; keeping previous configuration"),
                    Ok(Err(error)) => eprintln!("ERROR keeping previous configuration: {error}"),
                    Err(error) => eprintln!("ERROR configuration worker failed: {error}"),
                }
            }
            _ = sweep.tick() => {
                let now = Instant::now();
                global.lock().unwrap().sweep_pairs(now);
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
                let (socket, _) = match result {
                    Ok(pair) => pair,
                    Err(err) => {
                        let now = Instant::now();
                        let should_log = last_accept_error_log
                            .is_none_or(|prev| now.duration_since(prev) >= Duration::from_secs(5));
                        if should_log {
                            if suppressed_accept_errors > 0 {
                                eprintln!(
                                    "WARN listener accept error (suppressed {suppressed_accept_errors} in last 5s): {err}"
                                );
                            } else {
                                eprintln!("WARN listener accept error: {err}");
                            }
                            last_accept_error_log = Some(now);
                            suppressed_accept_errors = 0;
                        } else {
                            suppressed_accept_errors = suppressed_accept_errors.saturating_add(1);
                        }
                        if is_resource_exhausted_accept_error(&err) {
                            tokio::time::sleep(Duration::from_millis(50)).await;
                        }
                        continue;
                    }
                };
                let Ok(permit) = Arc::clone(&header_slots).try_acquire_owned() else { continue };
                next_connection += 1;
                let connection = next_connection;
                let settings = Arc::clone(&settings);
                let rooms = Arc::clone(&rooms);
                let slots = Arc::clone(&slots);
                let avatar_cache = Arc::clone(&avatar_cache);
                let spectate = spectate.clone();
                let global = global.clone();
                tokio::spawn(async move {
                    transport::handle(socket, connection, permit, &slots, &settings, &rooms, &avatar_cache, spectate.as_deref(), global).await;
                });
            }
        }
    }
}

fn is_resource_exhausted_accept_error(err: &io::Error) -> bool {
    if err.kind() == io::ErrorKind::OutOfMemory {
        return true;
    }
    #[cfg(unix)]
    {
        // ENOMEM (12), ENFILE (23), EMFILE (24), ENOBUFS (55 BSD/macOS, 105 Linux)
        matches!(err.raw_os_error(), Some(12 | 23 | 24 | 55 | 105))
    }
    #[cfg(windows)]
    {
        // WSAEMFILE (10024), WSAENOBUFS (10055)
        matches!(err.raw_os_error(), Some(10024 | 10055))
    }
    #[cfg(not(any(unix, windows)))]
    {
        false
    }
}
