use bevy::{
    app::{App, PanicHandlerPlugin},
    diagnostic::DiagnosticsPlugin,
    image::{CompressedImageFormatSupport, CompressedImageFormats},
    log::LogPlugin,
    prelude::*,
    sprite_render::{ColorMaterialPlugin, Mesh2dRenderPlugin},
    time::TimePlugin,
};

pub(crate) fn make_common_app() -> App {
    // build bevy application
    let mut app = App::new();

    let log = LogPlugin {
        filter: "info,bevy_render=off".into(),
        level: if std::env::var("TEPH_DEBUG").is_ok() {
            bevy::log::Level::DEBUG
        } else {
            bevy::log::Level::INFO
        },
        ..Default::default()
    };
    #[cfg(feature = "profiling")]
    let log = crate::profiling::with_capture(log);

    app.add_plugins((
        PanicHandlerPlugin,
        log,
        bevy::diagnostic::FrameCountPlugin,
        TaskPoolPlugin::default(),
    ));
    app.add_plugins((
        TimePlugin,
        TransformPlugin,
        DiagnosticsPlugin,
        AssetPlugin {
            unapproved_path_mode: bevy::asset::UnapprovedPathMode::Allow,
            ..Default::default()
        },
        bevy::world_serialization::WorldSerializationPlugin,
        bevy::input::InputPlugin,
    ));

    app.init_asset::<bevy::shader::Shader>()
        .init_asset_loader::<bevy::shader::ShaderLoader>();

    app.add_plugins((
        AnimationPlugin,
        bevy::scene::ScenePlugin,
        bevy::mesh::MeshPlugin,
        bevy::image::ImagePlugin::default(),
        bevy::core_pipeline::CorePipelinePlugin,
        Mesh2dRenderPlugin::default(),
        ColorMaterialPlugin::default(), // we dont use this directly, other things might
        bevy::gltf::GltfPlugin::default(),
        LogicPbrPlugin,
        bevy::render::texture::TexturePlugin,
        bevy::text::TextPlugin,
        bevy::gizmos::GizmoPlugin,
    ));

    app.world_mut()
        .insert_resource(CompressedImageFormatSupport(CompressedImageFormats::BC));

    app
}

/// Sets up PBR assets without installing render-world light sync hooks.
struct LogicPbrPlugin;

impl Plugin for LogicPbrPlugin {
    fn build(&self, app: &mut App) {
        use bevy::pbr::*;

        let debug_flags = bevy::render::RenderDebugFlags::default();

        app.register_asset_reflect::<StandardMaterial>()
            .init_resource::<DefaultOpaqueRendererMethod>()
            .add_plugins((
                MeshRenderPlugin {
                    use_gpu_instance_buffer_builder: true,
                    debug_flags,
                },
                MaterialsPlugin { debug_flags },
                MaterialPlugin::<StandardMaterial> {
                    debug_flags,
                    ..Default::default()
                },
                ScreenSpaceAmbientOcclusionPlugin,
                FogPlugin,
                LightmapPlugin,
                LightProbePlugin,
                VolumetricFogPlugin,
                ScreenSpaceReflectionsPlugin,
                ScreenSpaceTransmissionPlugin,
                ClusteredDecalPlugin,
                ContactShadowsPlugin,
            ))
            .add_plugins((
                decal::ForwardDecalPlugin,
                ScatteringMediumPlugin,
                AtmospherePlugin,
            ));

        super::gltf::register_material_handler(app);
        app.add_plugins(deferred::DeferredPbrLightingPlugin);

        // Initialize the default material handle.
        app.world_mut()
            .resource_mut::<Assets<StandardMaterial>>()
            .insert(
                &Handle::<StandardMaterial>::default(),
                StandardMaterial {
                    base_color: Color::srgb(1.0, 0.0, 0.5),
                    ..Default::default()
                },
            )
            .unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn point_light_can_be_despawned_without_a_render_world() {
        let mut app = make_common_app();
        let light = app.world_mut().spawn(PointLight::default()).id();

        assert!(app.world_mut().despawn(light));
    }

    #[test]
    fn gltf_material_loads_without_a_render_world() {
        let mut app = make_common_app();
        crate::prepare_app_for_manual_runner(&mut app);

        let server = app.world().resource::<AssetServer>().clone();
        let handle = server.load::<StandardMaterial>("NREL3_packed.glb#Material0/std");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);

        loop {
            app.update();
            match server.load_state(handle.id()) {
                bevy::asset::LoadState::Loaded => break,
                bevy::asset::LoadState::Failed(error) => panic!("glTF material failed: {error}"),
                _ => assert!(
                    std::time::Instant::now() < deadline,
                    "glTF material load timed out"
                ),
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }

        let materials = app.world().resource::<Assets<StandardMaterial>>();
        let material = materials.get(&handle).unwrap();
        assert!(material.double_sided);
        assert!(material.base_color_texture.is_some());
    }
}
