pub mod common;
pub(crate) mod config;
pub mod environment;
pub(crate) mod http;
pub mod input;
pub mod material;
pub mod multiprocess;
#[cfg(feature = "profiling")]
mod profiling;
pub mod remote_control;
mod render;
pub mod replication;
pub mod serialize;
pub(crate) mod simulator;
pub mod ui;
pub(crate) mod vrpn;

use std::{fmt::Debug, num::NonZero, time::Duration};

pub use bevy;

use bevy::{
    DefaultPlugins,
    app::{App, AppExit, Plugin, PluginGroup, Plugins},
    asset::AssetPlugin,
    ecs::error::BevyError,
    prelude::{Asset, Component, Resource},
};
use replication::ReplicationRegistryAppExt;
use serialize::{ContextFromWorld, FastRead, FastWrite, RemappableAsset};

pub mod prelude {
    pub use super::ApplyMode;
    pub use super::TephriteApp;
    pub use super::TephriteAppConfig;
    pub use super::run;
    pub use crate::common::*;

    pub use crate::serialize::*;

    pub use crate::input::*;
    pub use crate::material::*;
}

struct NonTephDefaultPlugin;

impl Plugin for NonTephDefaultPlugin {
    fn build(&self, _app: &mut App) {}
}

pub trait TephriteApp: Plugin {
    fn non_tephrite_plugin() -> impl Plugin {
        NonTephDefaultPlugin
    }

    /// Command line processing. This will only be done on the logic process. Return an error of any kind to
    /// halt the application. Command line processing will happen BEFORE your plugin is added to the scene.
    #[allow(unused)]
    fn process_command_line(app: &mut App) -> Result<(), BevyError> {
        Ok(())
    }

    /// Add Tephrite-specific configuration that must be applied to both the
    /// logic process and every render process.
    ///
    /// This hook runs after the user plugin has been added to the logic app and
    /// during render process setup before the replication reader is installed.
    /// It is the right place to register mirrored components, assets, resources,
    /// and renderer-side plugins that must exist on both sides of the process
    /// boundary.
    ///
    /// Table IDs for mirrored data are assigned by insertion order. Because this
    /// hook is executed by both sides from the same binary, registrations made
    /// here produce matching tables without sending table metadata over the
    /// transcript.
    #[allow(unused)]
    fn configure_tephrite(config: &mut TephriteAppConfig) {}

    /// Run cleanup or reporting code after the logic app exits.
    ///
    /// In multiprocess mode, this runs in the logic process after its render
    /// processes have shut down, with access to the logic app's world.
    /// In `TEPH_DISABLE` mode, this runs after Bevy's runner returns. The
    /// runner owns the original app, so the hook receives an empty app.
    ///
    /// In multiprocess mode, the logic app must enter its run loop for this hook to run.
    #[allow(unused)]
    fn on_exit(app: &mut App, result: AppExit) {}
}

type AppConfigurator = Box<dyn FnOnce(&mut App) + Send + 'static>;

#[derive(Debug, Clone, Copy)]
pub enum ApplyMode {
    Both,
    RenderOnly,
}

/// Shared Tephrite configuration applied to both logic and render apps.
///
/// `TephriteAppConfig` stores an ordered list of app mutations. The list is
/// built once in the logic process and once in each render process by calling
/// [`TephriteApp::configure_tephrite`]. Built-in mirror registrations are added
/// first, then user-provided configuration is appended.
///
/// Use this instead of conditionally configuring only the logic or render path
/// when a type must be mirrored. Deterministic insertion order is what gives the
/// replication registry stable compact table IDs.
pub struct TephriteAppConfig {
    // Plugins can be split between both worlds or only render
    configurators: Vec<(AppConfigurator, ApplyMode)>,
}

impl TephriteAppConfig {
    /// Create a config preloaded with Tephrite's built-in mirror registrations.
    ///
    /// Tests and custom harnesses that bypass [`run`] can use this and then
    /// call [`Self::apply_to`] before installing the replication writer or
    /// reader plugin.
    pub fn new() -> Self {
        let mut config = Self {
            configurators: Vec::new(),
        };
        config.register_builtin_mirrors();
        config
    }

    /// Queue an arbitrary app mutation to run on both logic and render apps.
    ///
    /// This is the escape hatch for setup that is more specific than the mirror
    /// helpers below. The closure is stored and executed later, preserving the
    /// order in which calls were made.
    pub fn configure_app<F>(&mut self, configure: F, mode: ApplyMode) -> &mut Self
    where
        F: FnOnce(&mut App) + Send + 'static,
    {
        self.configurators.push((Box::new(configure), mode));
        self
    }

    /// Add Bevy plugins to both logic and render apps.
    ///
    /// Use this for renderer support plugins required by mirrored data that should be created on both logic and render processes. The
    /// plugin value is consumed by the queued closure, so construct it directly
    /// in the call.
    pub fn add_plugins<M, Marker>(&mut self, plugins: M) -> &mut Self
    where
        M: Plugins<Marker> + Send + 'static,
        Marker: 'static,
    {
        self.configure_app(
            |app| {
                app.add_plugins(plugins);
            },
            ApplyMode::Both,
        )
    }

    /// Add Bevy plugins to only render apps.
    ///
    /// Use this for renderer support plugins required by mirrored data. The
    /// plugin value is consumed by the queued closure, so construct it directly
    /// in the call.
    pub fn add_plugins_render_only<M, Marker>(&mut self, plugins: M) -> &mut Self
    where
        M: Plugins<Marker> + Send + 'static,
        Marker: 'static,
    {
        self.configure_app(
            |app| {
                app.add_plugins(plugins);
            },
            ApplyMode::RenderOnly,
        )
    }

    /// Register a component type for automatic entity replication.
    ///
    /// Any entity that has at least one mirrored component is tracked, along
    /// with its parent chain. The component must implement Tephrite's fast
    /// serializer on both write and read sides.
    pub fn mirror_component<C>(&mut self) -> &mut Self
    where
        C: Component + FastWrite + FastRead<Ret = C> + 'static,
        C::Context: ContextFromWorld,
    {
        self.configure_app(
            |app| {
                app.replicate_component::<C>();
            },
            ApplyMode::Both,
        )
    }

    /// Register an asset type for mirroring through the transcript.
    ///
    /// Asset IDs are remapped on the render side, so mirrored asset types must
    /// implement [`RemappableAsset`] in addition to fast serialization.
    pub fn mirror_asset<A>(&mut self) -> &mut Self
    where
        A: Asset + FastWrite + FastRead<Ret = A> + RemappableAsset + Debug + 'static,
        A::Context: ContextFromWorld,
    {
        self.configure_app(
            |app| {
                app.replicate_asset::<A>();
            },
            ApplyMode::Both,
        )
    }

    /// Register a resource type for mirroring through the transcript.
    ///
    /// Changed resources are sent as complete resource values. Resource removal
    /// is also tracked and mirrored to the render app.
    pub fn mirror_resource<R>(&mut self) -> &mut Self
    where
        R: Resource + FastWrite + FastRead<Ret = R> + 'static,
        R::Context: ContextFromWorld,
    {
        self.configure_app(
            |app| {
                app.replicate_resource::<R>();
            },
            ApplyMode::Both,
        )
    }

    /// Apply all queued configuration to an app.
    ///
    /// Normal applications do not need to call this directly; [`run`] applies
    /// the config to both process roles. It is public for tests and custom app
    /// harnesses that construct writer/reader apps manually.
    pub fn apply_to(self, app: &mut App, is_render_process: bool) {
        for configurator in self.configurators {
            match configurator.1 {
                ApplyMode::Both => configurator.0(app),
                ApplyMode::RenderOnly => {
                    if is_render_process {
                        configurator.0(app);
                    }
                }
            }
        }
    }

    fn register_builtin_mirrors(&mut self) {
        self.configure_app(
            |app| {
                crate::replication::register_builtin_replication_types(app.world_mut());
            },
            ApplyMode::Both,
        );
    }
}

impl Default for TephriteAppConfig {
    fn default() -> Self {
        Self::new()
    }
}

fn apply_tephrite_config<T: TephriteApp>(app: &mut App, is_render_process: bool) {
    let mut config = TephriteAppConfig::new();
    T::configure_tephrite(&mut config);
    config.apply_to(app, is_render_process);
}

/// Primary entry point for your application
///
/// As this is a multiprocess application, we need to steal control from normal execution paths.
/// This function takes care of this for you; pass in a plugin that defines your application.
/// See examples for demonstrations of this approach.
///
pub fn run<T: TephriteApp>(user_plugin: T) -> bevy::app::AppExit {
    if std::env::var("TEPH_DISABLE").is_ok() {
        let mut app = App::new();

        let plugins = DefaultPlugins.set(AssetPlugin {
            unapproved_path_mode: bevy::asset::UnapprovedPathMode::Allow,
            ..Default::default()
        });
        #[cfg(feature = "profiling")]
        let plugins = plugins.set(profiling::with_capture(bevy::log::LogPlugin::default()));
        app.add_plugins(plugins);
        app.add_plugins(user_plugin);
        app.add_plugins(T::non_tephrite_plugin());
        apply_tephrite_config::<T>(&mut app, true);

        let result = app.run();
        T::on_exit(&mut app, result.clone());
        return result;
    }

    if multiprocess::is_child_process() {
        multiprocess::render_process::run::<T>()
    } else {
        let mut app = multiprocess::logic_process::setup();

        if let Err(err) = T::process_command_line(&mut app) {
            bevy::log::error!("Terminating application: {err}");
            return bevy::app::AppExit::Error(NonZero::new(1u8).unwrap());
        }

        app.add_plugins(user_plugin);
        apply_tephrite_config::<T>(&mut app, false);
        if let Err(error) = multiprocess::logic_process::finish_setup(&mut app) {
            bevy::log::error!("Unable to start render processes: {error}");
            multiprocess::logic_process::cleanup(&mut app);
            return AppExit::error();
        }

        let result = run_offscreen_mode(&mut app);
        multiprocess::logic_process::cleanup(&mut app);
        T::on_exit(&mut app, result.clone());

        result
    }
}

/// Run the logic app without consuming it through Bevy's runner.
///
/// This mirrors `ScheduleRunnerPlugin::run_loop` while keeping ownership with
/// the caller so `TephriteApp::on_exit` can inspect the world after shutdown.
fn run_offscreen_mode(app: &mut App) -> AppExit {
    let pacer = Duration::from_secs_f64(1.0 / 60.0);

    prepare_app_for_manual_runner(app);

    loop {
        match loop_runner(app, Some(pacer)) {
            Ok(Some(delay)) => bevy::platform::thread::sleep(delay),
            Ok(None) => continue,
            Err(x) => return x,
        }
    }
}

fn prepare_app_for_manual_runner(app: &mut App) {
    use bevy::app::PluginsState;

    if app.plugins_state() == PluginsState::Cleaned {
        return;
    }

    while app.plugins_state() == PluginsState::Adding {
        bevy::tasks::tick_global_task_pools_on_main_thread();
    }

    app.finish();
    app.cleanup();
}

#[inline]
fn loop_runner(app: &mut App, wait: Option<Duration>) -> Result<Option<Duration>, AppExit> {
    let start_time = std::time::Instant::now();

    #[cfg(feature = "profiling")]
    let update = bevy::log::info_span!("tephrite.logic.update").entered();
    app.update();
    #[cfg(feature = "profiling")]
    drop(update);

    if let Some(exit) = app.should_exit() {
        return Err(exit);
    };

    if let Some(wait) = wait {
        let exe_time = start_time.elapsed();
        if exe_time < wait {
            return Ok(Some(wait - exe_time));
        }
    }

    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::prelude::{MessageWriter, PostStartup, PreStartup, ResMut, Startup, Update};

    #[derive(Resource, Default)]
    struct BothPluginApplied;

    #[derive(Resource, Default)]
    struct RenderOnlyPluginApplied;

    struct InsertBothPlugin;

    impl Plugin for InsertBothPlugin {
        fn build(&self, app: &mut App) {
            app.insert_resource(BothPluginApplied);
        }
    }

    struct InsertRenderOnlyPlugin;

    impl Plugin for InsertRenderOnlyPlugin {
        fn build(&self, app: &mut App) {
            app.insert_resource(RenderOnlyPluginApplied);
        }
    }

    #[test]
    fn tephrite_config_skips_render_only_plugins_for_logic_apps() {
        let mut config = TephriteAppConfig::new();
        config.add_plugins(InsertBothPlugin);
        config.add_plugins_render_only(InsertRenderOnlyPlugin);

        let mut app = App::new();
        config.apply_to(&mut app, false);

        assert!(app.world().contains_resource::<BothPluginApplied>());
        assert!(!app.world().contains_resource::<RenderOnlyPluginApplied>());
    }

    #[test]
    fn tephrite_config_applies_render_only_plugins_for_render_apps() {
        let mut config = TephriteAppConfig::new();
        config.add_plugins(InsertBothPlugin);
        config.add_plugins_render_only(InsertRenderOnlyPlugin);

        let mut app = App::new();
        config.apply_to(&mut app, true);

        assert!(app.world().contains_resource::<BothPluginApplied>());
        assert!(app.world().contains_resource::<RenderOnlyPluginApplied>());
    }

    #[derive(Resource, Default)]
    struct ManualRunnerCounts {
        pre_startup: u32,
        startup: u32,
        post_startup: u32,
        update: u32,
    }

    fn count_pre_startup(mut counts: ResMut<ManualRunnerCounts>) {
        counts.pre_startup += 1;
    }

    fn count_startup(mut counts: ResMut<ManualRunnerCounts>) {
        counts.startup += 1;
    }

    fn count_post_startup(mut counts: ResMut<ManualRunnerCounts>) {
        counts.post_startup += 1;
    }

    fn count_update_and_exit(
        mut counts: ResMut<ManualRunnerCounts>,
        mut exit_writer: MessageWriter<AppExit>,
    ) {
        counts.update += 1;
        exit_writer.write(AppExit::Success);
    }

    #[test]
    fn manual_runner_runs_startup_schedules_before_update() {
        let mut app = App::new();
        app.init_resource::<ManualRunnerCounts>()
            .add_systems(PreStartup, count_pre_startup)
            .add_systems(Startup, count_startup)
            .add_systems(PostStartup, count_post_startup)
            .add_systems(Update, count_update_and_exit);

        let result = run_offscreen_mode(&mut app);
        let counts = app.world().resource::<ManualRunnerCounts>();

        assert_eq!(result, AppExit::Success);
        assert_eq!(counts.pre_startup, 1);
        assert_eq!(counts.startup, 1);
        assert_eq!(counts.post_startup, 1);
        assert_eq!(counts.update, 1);
    }

    #[test]
    fn manual_loop_runs_startup_schedules_only_once() {
        let mut app = App::new();
        app.init_resource::<ManualRunnerCounts>()
            .add_systems(PreStartup, count_pre_startup)
            .add_systems(Startup, count_startup)
            .add_systems(PostStartup, count_post_startup)
            .add_systems(Update, count_update_and_exit);

        prepare_app_for_manual_runner(&mut app);

        assert_eq!(loop_runner(&mut app, None), Err(AppExit::Success));
        app.world_mut()
            .resource_mut::<bevy::ecs::message::Messages<AppExit>>()
            .clear();
        assert_eq!(loop_runner(&mut app, None), Err(AppExit::Success));

        let counts = app.world().resource::<ManualRunnerCounts>();
        assert_eq!(counts.pre_startup, 1);
        assert_eq!(counts.startup, 1);
        assert_eq!(counts.post_startup, 1);
        assert_eq!(counts.update, 2);
    }
}
