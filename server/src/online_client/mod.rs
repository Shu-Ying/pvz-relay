mod avatar;
mod cloud_save_settings;
mod coop;
mod game_config;
mod net;
mod directory;
mod peer;
mod settings;
mod spectate;
mod update;

#[cfg(all(test, feature = "online-server"))]
pub(crate) use {
    avatar::{
        pvz_online_avatar_fetch_free, pvz_online_avatar_fetch_open, pvz_online_avatar_fetch_poll,
    },
    cloud_save_settings::{
        UID_TEST_LOCK, pvz_online_cloud_get_profile_meta, pvz_online_cloud_load,
        pvz_online_cloud_set_profile_meta, pvz_online_profile_sync_open,
    },
    net::{
        EndpointInput, Query, pvz_online_announce_fetch_open, pvz_online_protocol_version,
        pvz_online_query_free, pvz_online_query_open, pvz_online_query_poll,
    },
};
