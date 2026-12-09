use std::{
    io,
    process::{Child, Command},
    time::{Duration, Instant},
};

use bevy::{app::App, prelude::*};

use crate::{
    common::{Head, TephExit},
    config::{InteractorType, get_configuration},
    input::{Interactor, InteractorState},
    multiprocess::app::make_common_app,
    serialize::transcript_writer::TranscriptWriterResource,
    vrpn::VRPNObject,
};

pub(crate) fn setup() -> App {
    // session
    let session_id = crate::multiprocess::generate_session_id();

    crate::multiprocess::install_session_id(&session_id);

    // build bevy application
    let mut app = make_common_app();

    // only now are logs enabled!

    let config = get_configuration();
    let use_simulator_mode = config.child_count() == 0;

    // Having zero children makes no sense
    let child_count = config.child_count().max(1);

    app.add_plugins(crate::input::InputPlugin);

    app.add_plugins(crate::vrpn::VRPNPlugin);

    app.add_plugins(crate::remote_control::RemoteControlPlugin::default());

    app.add_plugins(crate::material::builtin_materials_plugin);
    app.add_plugins(crate::environment::environment_plugin);

    // this adds AABB calc, and visibility
    app.add_plugins(bevy::camera::visibility::VisibilityPlugin);

    app.add_systems(Startup, setup_tracked_head);

    if use_simulator_mode || std::env::var("TEPH_FORCE_SIMULATOR").is_ok() {
        app.add_plugins(crate::simulator::SimulatorPlugin);
    }

    app.add_observer(on_exit);

    app.insert_resource(LogicLaunchState {
        session_id,
        child_count,
    });

    app
}

#[derive(Debug, Resource)]
struct LogicLaunchState {
    session_id: crate::multiprocess::SessionID,
    child_count: u32,
}

pub(crate) fn finish_setup(app: &mut App) -> io::Result<()> {
    let launch = app.world().resource::<LogicLaunchState>();
    let session_id = launch.session_id.clone();
    let child_count = launch.child_count;

    app.add_plugins(crate::replication::ReplicationWriterPlugin::new(
        child_count,
    ));

    let current_exe = std::env::current_exe()?;
    let config = get_configuration();
    let vulkan_support_host =
        crate::multiprocess::vulkan_support::init_host(&config.vulkan_support, child_count);

    debug!("Using session id as {session_id:?}");

    info!("Launching {child_count} render processes");

    // Record each child as it starts so cleanup can also handle a partial launch.
    app.insert_resource(ChildProcessResource {
        children: Vec::with_capacity(child_count as usize),
        vulkan_support_host,
    });
    let mut processes = app.world_mut().resource_mut::<ChildProcessResource>();
    for rank in 0..child_count {
        let mut command = Command::new(&current_exe);
        crate::multiprocess::install_ids(&mut command, &session_id, rank);
        crate::multiprocess::vulkan_support::install_child_env(
            &mut command,
            &config.vulkan_support,
            processes.vulkan_support_host.as_ref(),
            config.render_configuration(rank).card_index,
        );
        let child = command.spawn().map_err(|error| {
            io::Error::new(
                error.kind(),
                format!("launching render rank {rank}: {error}"),
            )
        })?;
        processes.children.push(child);
    }
    Ok(())
}

#[derive(Debug, Resource)]
struct ChildProcessResource {
    children: Vec<std::process::Child>,
    vulkan_support_host: Option<crate::multiprocess::vulkan_support::VulkanSupportHost>,
}

fn setup_tracked_head(mut commands: Commands) {
    debug!("Setup tracked head");

    let config = get_configuration();

    if let Some(h) = config.vrpn.head.clone() {
        commands.spawn((
            Transform::default(),
            Head,
            VRPNObject(vec![h]),
            Name::new("Head"),
        ));
    } else {
        commands.spawn((Transform::default(), Head, Name::new("Head")));
    }

    // TODO we should reconsider our config with a dedicated sim mode flag or something.
    // but we need to be smart; if no config, auto sim mode?

    let interactor = config.interactor();
    let interactor_type = match interactor.as_ref().map(|x| x.ty).unwrap_or_default() {
        InteractorType::Controller => Interactor::Controller,
        InteractorType::Flystick => Interactor::Flystick,
    };

    let id = commands
        .spawn((
            Transform::default(),
            interactor_type,
            InteractorState::new(interactor_type),
            Name::new("Joystick"),
            InheritedVisibility::default(),
        ))
        .id();

    if let Some(interactor) = interactor {
        commands.entity(id).insert(VRPNObject(interactor.addresses));
    }
}

const CHILD_SHUTDOWN_GRACE: Duration = Duration::from_secs(10);
const CHILD_SHUTDOWN_POLL: Duration = Duration::from_millis(10);

fn shutdown_children(children: &mut [Child], grace: Duration) {
    let deadline = Instant::now() + grace;
    let mut running: Vec<_> = children.iter_mut().collect();
    loop {
        running.retain_mut(|child| !matches!(child.try_wait(), Ok(Some(_))));
        if running.is_empty() {
            return;
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        std::thread::sleep(remaining.min(CHILD_SHUTDOWN_POLL));
    }

    // Send the kill to every remaining child before waiting for any one of them.
    running.retain_mut(|child| {
        warn!(
            "Child process {} missed shutdown deadline, killing",
            child.id()
        );
        match child.kill() {
            Ok(()) => true,
            Err(error) => {
                // The child can exit between polling and killing it.
                if !matches!(child.try_wait(), Ok(Some(_))) {
                    warn!("Unable to kill child process {}: {error}", child.id());
                }
                false
            }
        }
    });
    for child in running {
        if let Err(error) = child.wait() {
            warn!("Unable to reap child process {}: {error}", child.id());
        }
    }
}

pub(crate) fn cleanup(app: &mut App) {
    debug!("Cleaning up");
    if let Some(writer) = app.world().get_non_send::<TranscriptWriterResource>() {
        writer.signal_shutdown();
    }
    if let Some(mut processes) = app.world_mut().remove_resource::<ChildProcessResource>() {
        shutdown_children(&mut processes.children, CHILD_SHUTDOWN_GRACE);
    }
}

pub(crate) fn on_exit(
    _on: On<TephExit>,
    mut writer: NonSendMut<TranscriptWriterResource>,
    mut exit_writer: MessageWriter<AppExit>,
) {
    writer.shutdown();
    exit_writer.write(AppExit::Success);
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::process::ExitStatusExt;

    use super::*;

    #[test]
    fn shutdown_reaps_renderers_that_outlast_the_grace_period() {
        let mut children = [
            Command::new("sleep").arg("5").spawn().unwrap(),
            Command::new("sleep").arg("5").spawn().unwrap(),
        ];

        shutdown_children(&mut children, Duration::from_millis(30));

        for child in &mut children {
            let status = child.try_wait().unwrap().expect("child should be reaped");
            assert_eq!(status.signal(), Some(libc::SIGKILL));
        }
    }
}
