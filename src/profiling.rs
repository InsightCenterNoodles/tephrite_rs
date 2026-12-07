use std::{
    env,
    fs::{OpenOptions, create_dir_all},
    mem::MaybeUninit,
    path::PathBuf,
};

use bevy::{
    app::{App, PreStartup},
    log::{
        BoxedLayer, Level, LogPlugin, info,
        tracing_subscriber::fmt::{FormattedFields, format::DefaultFields},
    },
};
use tracing_chrome::{ChromeLayerBuilder, EventOrSpan};

const TRACE_DIR: &str = "TEPH_TRACE_DIR";

pub(crate) fn with_capture(mut log: LogPlugin) -> LogPlugin {
    if env::var_os(TRACE_DIR).is_some_and(|path| !path.is_empty()) {
        log.level = log.level.max(Level::INFO);
        log.custom_layer = chrome_layer;
    }
    log
}

fn chrome_layer(app: &mut App) -> Option<BoxedLayer> {
    let dir = PathBuf::from(env::var_os(TRACE_DIR)?);
    let role = if env::var("TEPH_DISABLE").is_ok() {
        "single".to_owned()
    } else if crate::multiprocess::is_child_process() {
        format!("render-{}", crate::multiprocess::child_process_id())
    } else {
        "logic".to_owned()
    };
    let path = dir.join(format!("{role}-{}.json", std::process::id()));
    let file = match create_dir_all(&dir)
        .and_then(|()| OpenOptions::new().write(true).create_new(true).open(&path))
    {
        Ok(file) => file,
        Err(error) => {
            eprintln!(
                "Could not create Tephrite trace {}: {error}",
                path.display()
            );
            return None;
        }
    };

    let (layer, guard) = ChromeLayerBuilder::new()
        .writer(file)
        .include_args(true)
        .include_locations(false)
        .name_fn(Box::new(|event_or_span| match event_or_span {
            EventOrSpan::Event(event) => event.metadata().name().into(),
            EventOrSpan::Span(span) => {
                let name = span.metadata().name();
                if matches!(name, "system" | "system_commands")
                    && let Some(fields) = span.extensions().get::<FormattedFields<DefaultFields>>()
                {
                    return format!("{name}: {fields}");
                }
                name.into()
            }
        }))
        .build();
    app.insert_non_send(guard)
        .add_systems(PreStartup, clock_sync);
    Some(Box::new(layer))
}

fn clock_sync() {
    // Chrome timestamps are relative to each capture. Read the host clock once
    // so the captures can be aligned independently of wall-clock adjustments.
    let mut stamp = MaybeUninit::<libc::timespec>::uninit();
    // SAFETY: clock_gettime initializes the output on success.
    let status = unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, stamp.as_mut_ptr()) };
    if status != 0 {
        bevy::log::warn!("Could not read the host clock for Tephrite trace alignment");
        return;
    }
    // SAFETY: clock_gettime succeeded.
    let stamp = unsafe { stamp.assume_init() };
    let host_time_us = stamp.tv_sec as u64 * 1_000_000 + stamp.tv_nsec as u64 / 1_000;
    info!(name: "tephrite.clock_sync", host_time_us);
}
