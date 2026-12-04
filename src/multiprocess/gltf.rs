use bevy::{
    asset::LoadContext,
    ecs::world::EntityWorldMut,
    gltf::{
        GltfAssetLabel, GltfLoaderSettings, GltfMaterial,
        extensions::{ErasedGltfExtensionHandler, GltfExtensionHandler, GltfExtensionHandlers},
        gltf,
    },
    prelude::*,
};

pub(super) fn register_material_handler(app: &mut App) {
    let handlers = app.world().resource::<GltfExtensionHandlers>();
    bevy::tasks::block_on(async {
        handlers.0.write().await.push(Box::new(LogicGltfMaterials));
    });
}

/// Installs the mesh materials that Bevy's full PBR plugin normally supplies.
#[derive(Clone)]
struct LogicGltfMaterials;

impl GltfExtensionHandler for LogicGltfMaterials {
    fn dyn_clone(&self) -> Box<dyn ErasedGltfExtensionHandler> {
        Box::new(self.clone())
    }

    fn on_root(&mut self, context: &mut LoadContext<'_>, _: &gltf::Gltf, _: &GltfLoaderSettings) {
        let label = format!("{}/std", GltfAssetLabel::DefaultMaterial);
        context.add_labeled_asset(label, standard_material(&GltfMaterial::default()));
    }

    fn on_material(
        &mut self,
        context: &mut LoadContext<'_>,
        _: &gltf::Material,
        _: Handle<GltfMaterial>,
        material: &GltfMaterial,
        label: &str,
    ) {
        context.add_labeled_asset(format!("{label}/std"), standard_material(material));
    }

    fn on_spawn_mesh_and_material(
        &mut self,
        context: &mut LoadContext<'_>,
        _: &gltf::Primitive,
        _: &gltf::Mesh,
        _: &gltf::Material,
        entity: &mut EntityWorldMut,
        label: &str,
    ) {
        let handle = context.get_label_handle::<StandardMaterial>(format!("{label}/std"));
        entity.insert(MeshMaterial3d(handle));
    }
}

fn standard_material(material: &GltfMaterial) -> StandardMaterial {
    StandardMaterial {
        base_color: material.base_color,
        base_color_channel: material.base_color_channel.clone(),
        base_color_texture: material.base_color_texture.clone(),
        emissive: material.emissive,
        emissive_channel: material.emissive_channel.clone(),
        emissive_texture: material.emissive_texture.clone(),
        perceptual_roughness: material.perceptual_roughness,
        metallic: material.metallic,
        metallic_roughness_channel: material.metallic_roughness_channel.clone(),
        metallic_roughness_texture: material.metallic_roughness_texture.clone(),
        reflectance: material.reflectance,
        specular_tint: material.specular_tint,
        specular_transmission: material.specular_transmission,
        thickness: material.thickness,
        ior: material.ior,
        attenuation_distance: material.attenuation_distance,
        attenuation_color: material.attenuation_color,
        normal_map_channel: material.normal_map_channel.clone(),
        normal_map_texture: material.normal_map_texture.clone(),
        occlusion_channel: material.occlusion_channel.clone(),
        occlusion_texture: material.occlusion_texture.clone(),
        clearcoat: material.clearcoat,
        clearcoat_perceptual_roughness: material.clearcoat_perceptual_roughness,
        anisotropy_strength: material.anisotropy_strength,
        anisotropy_rotation: material.anisotropy_rotation,
        double_sided: material.double_sided,
        cull_mode: material.cull_mode,
        unlit: material.unlit,
        alpha_mode: material.alpha_mode,
        uv_transform: material.uv_transform,
        ..Default::default()
    }
}
