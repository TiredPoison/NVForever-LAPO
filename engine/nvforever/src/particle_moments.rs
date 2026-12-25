//! Particle depth blending: alpha-blended particle systems that hide each other by depth,
//! whatever order they are drawn in [design: docs/design/weather-wind.md "Particle depth
//! blending"; the idea is moment-based order-independent transparency, cut down to the
//! absorbance and two depth moments so it fits one image and the pipelines the engine has].
//!
//! Before the row, and with it off: each system is one blended mesh in the sorted transparent
//! pass. Bevy sorts whole meshes by one point each, so two clouds of smoke that pass through
//! each other are drawn one wholly over the other, and swap in a single frame when their
//! points cross.
//!
//! With the row on (weather_options.rs `Choice::ParticleDepth`, off by default also under
//! Advanced weather), every particle system of particles.rs whose material is alpha-blended
//! is drawn three times, by the same mesh:
//!
//! 1. Its *moment* draw ([`MomentWrite`], a child with a copy of the material in the role
//!    `MOMENT_WRITE`), before the transparent pass, into the view's moment image
//!    ([`ViewParticleMoments`]): per pixel the sum of the fragments' absorbance, of that
//!    times the depth, and of that times the depth squared.
//! 2. The system's own draw, in the sorted transparent pass as before, in the role
//!    `MOMENT_HIDE`: no colour, only its alpha, so it dims what was drawn before it. A product
//!    of dimmings is the same in any order, and glass or water between two systems is still
//!    dimmed by the nearer one alone.
//! 3. Its *colour* draw ([`MomentAdd`], the second child, role `MOMENT_ADD`), after the
//!    transparent pass: each fragment's colour, added, times its alpha and the share of it
//!    the moments say the nearer particles let through (nif_material.wesl
//!    `nvf_moment_share`).
//!
//! The colour draw reads the moments from the view's transmission texture, which every NIF
//! pipeline already has bound: the moment image is copied into it before the draw. The frame
//! copy it held was for the transparent pass, which is over; FSR's particle layer, which draws
//! additive particles again and reads that copy, runs before the copy is replaced.
//!
//! Limits, all [design]:
//! - One sample per pixel and an HDR view that binds the transmission texture only
//!   (`nvf_assets::nif_material::moments_apply`): with MSAA, with Light glow off, or in a view
//!   without `ScreenSpaceTransmission`, the pipelines carry no role, the system's own draw is
//!   the ordinary blended one and the two children are drawn nowhere.
//! - The colour is added after every other transparent shape, so glass nearer than the smoke
//!   does not tint the smoke's colour (it is still dimmed by smoke nearer than it).
//! - Two moments place the others' absorbance as one even slab about its mean depth: exact for
//!   one and two fragments in a pixel, an estimate for more.
//! - Additive and multiplied particles, and the effect shaders' particles
//!   (effect_particles.rs, Bevy's own material), are drawn as before.
//!
//! Developer aid: `NVF_PARTICLE_MOMENTS=log` logs the pairs kept, once a second while it
//! changes.

use bevy::camera::{visibility::{NoFrustumCulling, RenderLayers}, MainPassResolutionOverride, Viewport};
use bevy::core_pipeline::{
    core_3d::{main_transparent_pass_3d, MainTransparentPassSkips, PreserveMainPassAttachments, Transparent3d},
    Core3d, Core3dSystems,
};
use bevy::light::NotShadowCaster;
use bevy::pbr::ViewTransmissionTexture;
use bevy::platform::collections::{HashMap, HashSet};
use bevy::prelude::*;
use bevy::render::{
    camera::ExtractedCamera,
    render_phase::{PhaseItem, SortedRenderPhase, ViewSortedRenderPhases},
    render_resource::{TextureDescriptor, TextureDimension, TextureUsages},
    renderer::{RenderContext, RenderDevice, ViewQuery},
    sync_world::MainEntity,
    texture::{CachedTexture, TextureCache},
    view::{ExtractedView, Msaa, ViewDepthStencilTexture, ViewTarget},
    Extract, ExtractSchedule, Render, RenderApp, RenderSystems,
};
use nvf_assets::{
    nif_material::{MOMENT_ADD, MOMENT_HIDE, MOMENT_WRITE},
    NifMaterial,
};
use std::ops::Range;

use crate::fsr::FsrReactive;
use crate::weather_options::{self, Choice};

/// A particle system's moment draw: the child that adds to the view's moment image.
#[derive(Component, Clone, Copy, Default)]
pub struct MomentWrite;

/// A particle system's colour draw: the child that adds the colour after the transparent pass.
#[derive(Component, Clone, Copy, Default)]
pub struct MomentAdd;

/// On a particle system that has its two children, and the material they were made for.
#[derive(Component, Clone, Copy)]
pub struct MomentPair {
    write: Entity,
    add: Entity,
    of: AssetId<NifMaterial>,
}

/// The two copies of each paired material, by the system's own material.
#[derive(Resource, Default)]
struct PairMaterials(HashMap<AssetId<NifMaterial>, (Handle<NifMaterial>, Handle<NifMaterial>)>);

/// Whether a material is one the row pairs: alpha-blended (the blend whose result depends on
/// the order), in no role or already hidden. Additive and multiplied shapes do not depend on
/// the order among themselves and stay as they are.
pub fn pairs(alpha_mode: AlphaMode, role: u8) -> bool {
    alpha_mode == AlphaMode::Blend && (role == 0 || role == MOMENT_HIDE)
}

/// A copy of `material` in `role`.
fn in_role(material: &NifMaterial, role: u8) -> NifMaterial {
    let mut copy = material.clone();
    copy.extension.moment = role;
    copy
}

/// Keeps every blended particle system paired while the row is on, and unpaired while it is
/// off. A system's material may be animated (particles.rs `IdleParticleMaterial`) or swapped:
/// the copies follow the material's changes, and the children the system's mesh and material.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn pair(
    mut commands: Commands,
    mut materials: ResMut<Assets<NifMaterial>>,
    mut copies: ResMut<PairMaterials>,
    mut events: MessageReader<AssetEvent<NifMaterial>>,
    systems: Query<(Entity, &Mesh3d, &MeshMaterial3d<NifMaterial>, Option<&RenderLayers>, Option<&MomentPair>), With<FsrReactive>>,
    mut children: Query<(&mut Mesh3d, &mut MeshMaterial3d<NifMaterial>), (Without<FsrReactive>, Or<(With<MomentWrite>, With<MomentAdd>)>)>,
    mut logged: Local<(usize, f32)>,
    time: Res<Time>,
) {
    let on = weather_options::on(Choice::ParticleDepth);
    let mut changed: HashSet<AssetId<NifMaterial>> = HashSet::default();
    for event in events.read() {
        match event {
            AssetEvent::Modified { id } if copies.0.contains_key(id) => {
                changed.insert(*id);
            }
            AssetEvent::Removed { id } | AssetEvent::Unused { id } => {
                copies.0.remove(id);
            }
            _ => {}
        }
    }
    if !on {
        if copies.0.is_empty() && systems.iter().all(|(.., pair)| pair.is_none()) {
            return;
        }
        for (entity, .., pair) in &systems {
            if let Some(pair) = pair {
                commands.entity(pair.write).try_despawn();
                commands.entity(pair.add).try_despawn();
                commands.entity(entity).try_remove::<MomentPair>();
            }
        }
        for (id, _) in copies.0.drain() {
            if materials.get(id).is_some_and(|m| m.extension.moment == MOMENT_HIDE) {
                if let Some(mut material) = materials.get_mut(id) {
                    material.extension.moment = 0;
                }
            }
        }
        return;
    }
    let mut kept = 0;
    for (entity, mesh, material, layers, pair) in &systems {
        let id = material.id();
        let Some(own) = materials.get(id) else { continue };
        if !pairs(own.base.alpha_mode, own.extension.moment) {
            if let Some(pair) = pair {
                commands.entity(pair.write).try_despawn();
                commands.entity(pair.add).try_despawn();
                commands.entity(entity).try_remove::<MomentPair>();
            }
            continue;
        }
        kept += 1;
        // The copies first, from the material as it is; then the system's own into its role.
        let fresh = !copies.0.contains_key(&id);
        if fresh || changed.contains(&id) {
            let (write, add) = (in_role(own, MOMENT_WRITE), in_role(own, MOMENT_ADD));
            if let Some((w, a)) = copies.0.get(&id).cloned() {
                if let Some(mut m) = materials.get_mut(w.id()) {
                    *m = write;
                }
                if let Some(mut m) = materials.get_mut(a.id()) {
                    *m = add;
                }
            } else {
                let handles = (materials.add(write), materials.add(add));
                copies.0.insert(id, handles);
            }
            changed.remove(&id);
        }
        if materials.get(id).is_some_and(|m| m.extension.moment != MOMENT_HIDE) {
            if let Some(mut m) = materials.get_mut(id) {
                m.extension.moment = MOMENT_HIDE;
            }
        }
        let Some((write, add)) = copies.0.get(&id).cloned() else { continue };
        match pair {
            None => {
                let mut spawn = |material: Handle<NifMaterial>, write: bool| {
                    let mut child = commands.spawn((Mesh3d(mesh.0.clone()), MeshMaterial3d(material), Transform::IDENTITY, Visibility::Inherited, NotShadowCaster, NoFrustumCulling, ChildOf(entity)));
                    if write {
                        child.insert(MomentWrite);
                    } else {
                        child.insert(MomentAdd);
                    }
                    if let Some(layers) = layers {
                        child.insert(layers.clone());
                    }
                    child.id()
                };
                let pair = MomentPair { write: spawn(write, true), add: spawn(add, false), of: id };
                commands.entity(entity).insert(pair);
            }
            Some(pair) => {
                for (child, handle) in [(pair.write, write), (pair.add, add)] {
                    let Ok((mut child_mesh, mut child_material)) = children.get_mut(child) else { continue };
                    if child_mesh.0 != mesh.0 {
                        child_mesh.0 = mesh.0.clone();
                    }
                    if pair.of != id || child_material.id() != handle.id() {
                        child_material.0 = handle;
                    }
                }
                if pair.of != id {
                    commands.entity(entity).insert(MomentPair { of: id, ..*pair });
                }
            }
        }
    }
    if *AID_LOG && kept != logged.0 && time.elapsed_secs() - logged.1 >= 1.0 {
        info!("particle moments: {kept} blended particle systems paired, {} materials copied", copies.0.len());
        *logged = (kept, time.elapsed_secs());
    }
}

/// `NVF_PARTICLE_MOMENTS=log`.
static AID_LOG: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| std::env::var("NVF_PARTICLE_MOMENTS").is_ok_and(|v| v.trim() == "log"));

/// The main entities of the two added draws, this frame (a mesh's phase items name it by its
/// main entity; fsr.rs `ReactiveEntities` carries its mark over the same way).
#[derive(Resource, Default)]
struct MomentEntities {
    write: HashSet<MainEntity>,
    add: HashSet<MainEntity>,
}

fn extract(
    mut set: ResMut<MomentEntities>,
    mut skips: ResMut<MainTransparentPassSkips>,
    write: Extract<Query<Entity, With<MomentWrite>>>,
    add: Extract<Query<Entity, With<MomentAdd>>>,
) {
    set.write.clear();
    set.write.extend(write.iter().map(MainEntity::from));
    set.add.clear();
    set.add.extend(add.iter().map(MainEntity::from));
    // This module is the skip list's only writer: the two added draws are never in the sorted
    // pass, whatever the view.
    skips.0.clear();
    skips.0.extend(set.write.iter().chain(set.add.iter()).copied());
}

/// A view's moment image: the absorbance and its two depth moments, summed per pixel, in the
/// view's own format and at its target's size (the transmission texture's, which it is copied
/// into).
#[derive(Component)]
pub struct ViewParticleMoments(CachedTexture);

/// Whether a view takes the moments: the condition the pipelines' roles have, by the view's
/// colour format and sample count
/// (`nvf_assets::nif_material::moments_apply`), said of the view.
pub fn view_takes_moments(format: wgpu::TextureFormat, samples: u32, transmission: bool) -> bool {
    nvf_assets::nif_material::moments_apply(Some(format), samples, false, transmission)
}

/// The runs of consecutive phase items of `set`, in the phase's order.
fn runs_of(phase: &SortedRenderPhase<Transparent3d>, set: &HashSet<MainEntity>) -> Vec<Range<usize>> {
    marked_runs(phase.items.values().map(|item| set.contains(&item.main_entity())))
}

/// The runs of consecutive marked items.
pub fn marked_runs(marked: impl Iterator<Item = bool>) -> Vec<Range<usize>> {
    let mut runs: Vec<Range<usize>> = Vec::new();
    for (index, marked) in marked.enumerate() {
        if !marked {
            continue;
        }
        match runs.last_mut() {
            Some(run) if run.end == index => run.end = index + 1,
            _ => runs.push(index..index + 1),
        }
    }
    runs
}

/// Gives each view that draws paired particles its moment image, and keeps its depth stored
/// past the transparent pass for the colour draw. A view that draws none has no image and
/// costs nothing.
#[allow(clippy::type_complexity)]
fn prepare(
    mut commands: Commands,
    mut cache: ResMut<TextureCache>,
    device: Res<RenderDevice>,
    set: Res<MomentEntities>,
    phases: Res<ViewSortedRenderPhases<Transparent3d>>,
    mut views: Query<(Entity, &ExtractedCamera, &ExtractedView, &Msaa, Option<&mut PreserveMainPassAttachments>, Has<ViewParticleMoments>, Has<bevy::pbr::ScreenSpaceTransmission>)>,
) {
    for (entity, camera, view, msaa, preserve, had, transmission) in &mut views {
        let draws = !set.add.is_empty()
            && view_takes_moments(view.target_format, msaa.samples(), transmission)
            && phases.get(&view.retained_view_entity).is_some_and(|phase| phase.items.values().any(|item| set.add.contains(&item.main_entity())));
        let Some(size) = camera.physical_target_size.filter(|_| draws) else {
            if had {
                commands.entity(entity).remove::<ViewParticleMoments>();
            }
            continue;
        };
        let texture = cache.get(
            &device,
            TextureDescriptor {
                label: Some("nvf_particle_moments"),
                size: wgpu::Extent3d { width: size.x, height: size.y, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: TextureDimension::D2,
                format: view.target_format,
                usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC,
                view_formats: &[],
            },
        );
        commands.entity(entity).insert(ViewParticleMoments(texture));
        if let Some(mut preserve) = preserve {
            preserve.depth = true;
        } else {
            commands.entity(entity).insert(PreserveMainPassAttachments { depth: true, msaa_color: false });
        }
    }
}

/// The moment draws, over zero, tested against the finished opaque depth (a particle behind a
/// wall adds nothing, as it draws nothing).
fn moment_pass(
    world: &World,
    view: ViewQuery<(&ExtractedCamera, &ExtractedView, &ViewDepthStencilTexture, &ViewParticleMoments, Option<&MainPassResolutionOverride>)>,
    phases: Res<ViewSortedRenderPhases<Transparent3d>>,
    set: Res<MomentEntities>,
    mut ctx: RenderContext,
) {
    let view_entity = view.entity();
    let (camera, extracted, depth, moments, resolution) = view.into_inner();
    let Some(phase) = phases.get(&extracted.retained_view_entity) else { return };
    let runs = runs_of(phase, &set.write);
    let mut pass = ctx.begin_tracked_render_pass(wgpu::RenderPassDescriptor {
        label: Some("nvf_particle_moments"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: &moments.0.default_view, depth_slice: None, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store } })],
        depth_stencil_attachment: Some(depth.get_attachment(wgpu::StoreOp::Store)),
        timestamp_writes: None, occlusion_query_set: None, multiview_mask: None,
    });
    if let Some(viewport) = Viewport::from_viewport_and_override(camera.viewport.as_ref(), resolution) {
        pass.set_camera_viewport(&viewport);
    }
    for run in runs {
        if let Err(error) = phase.render_range(&mut pass, world, view_entity, run) {
            error!("particle moments: the moment draws failed: {error:?}");
            return;
        }
    }
}

/// The colour draws, added to the view's colour after the transparent pass, the moments in the
/// transmission texture's place for them to read.
#[allow(clippy::type_complexity)]
fn colour_pass(
    world: &World,
    view: ViewQuery<(&ExtractedCamera, &ExtractedView, &ViewTarget, &ViewDepthStencilTexture, &ViewParticleMoments, Option<&ViewTransmissionTexture>, Option<&MainPassResolutionOverride>)>,
    phases: Res<ViewSortedRenderPhases<Transparent3d>>,
    set: Res<MomentEntities>,
    mut ctx: RenderContext,
    mut told: Local<bool>,
) {
    let view_entity = view.entity();
    let (camera, extracted, target, depth, moments, transmission, resolution) = view.into_inner();
    let Some(phase) = phases.get(&extracted.retained_view_entity) else { return };
    let runs = runs_of(phase, &set.add);
    if runs.is_empty() {
        return;
    }
    // Without a transmission texture the pipelines read Bevy's stand-in, which holds no
    // absorbance: every fragment keeps its whole alpha, and the colours add unhidden.
    if let Some(transmission) = transmission {
        let (from, to) = (&moments.0.texture, &transmission.texture);
        if from.size() != to.size() || from.format() != to.format() {
            // The frame copy is not moments: the colour draws would read it as such.
            if !std::mem::replace(&mut *told, true) {
                error!("particle moments: the moment image ({:?}, {:?}) does not fit the transmission texture ({:?}, {:?}); the particles' colour is not drawn", from.size(), from.format(), to.size(), to.format());
            }
            return;
        }
        ctx.command_encoder().copy_texture_to_texture(from.as_image_copy(), to.as_image_copy(), from.size());
    }
    let mut pass = ctx.begin_tracked_render_pass(wgpu::RenderPassDescriptor {
        label: Some("nvf_particle_moment_colour"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: target.main_texture_view(), depth_slice: None, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store } })],
        depth_stencil_attachment: Some(depth.get_attachment(wgpu::StoreOp::Store)),
        timestamp_writes: None, occlusion_query_set: None, multiview_mask: None,
    });
    if let Some(viewport) = Viewport::from_viewport_and_override(camera.viewport.as_ref(), resolution) {
        pass.set_camera_viewport(&viewport);
    }
    for run in runs {
        if let Err(error) = phase.render_range(&mut pass, world, view_entity, run) {
            error!("particle moments: the colour draws failed: {error:?}");
            return;
        }
    }
}

pub struct ParticleMomentsPlugin;

impl Plugin for ParticleMomentsPlugin {
    fn build(&self, app: &mut App) {
        // After the particle systems are spawned and their materials animated this frame.
        app.init_resource::<PairMaterials>().add_systems(PostUpdate, pair);
        let Some(render) = app.get_sub_app_mut(RenderApp) else { return };
        render
            .init_resource::<MomentEntities>()
            .init_resource::<MainTransparentPassSkips>()
            .add_systems(ExtractSchedule, extract)
            .add_systems(Render, prepare.in_set(RenderSystems::PrepareResources))
            .add_systems(Core3d, moment_pass.in_set(Core3dSystems::MainPass).after(bevy::pbr::main_transmissive_pass_3d).before(main_transparent_pass_3d))
            .add_systems(Core3d, colour_pass.in_set(Core3dSystems::MainPass).after(main_transparent_pass_3d).after(crate::fsr::particle_layer));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_alpha_blended_materials_in_no_role_or_hidden_are_paired() {
        assert!(pairs(AlphaMode::Blend, 0));
        assert!(pairs(AlphaMode::Blend, MOMENT_HIDE), "a system already paired stays paired");
        for role in [MOMENT_WRITE, MOMENT_ADD] {
            assert!(!pairs(AlphaMode::Blend, role), "a copy is never paired itself");
        }
        for mode in [AlphaMode::Opaque, AlphaMode::Add, AlphaMode::Multiply, AlphaMode::Premultiplied, AlphaMode::Mask(0.5)] {
            assert!(!pairs(mode, 0), "{mode:?}");
        }
    }

    #[test]
    fn a_copy_differs_from_its_material_by_the_role_alone() {
        let material = NifMaterial::default();
        assert_eq!(material.extension.moment, 0, "no shape has a role until the row gives it one");
        for role in [MOMENT_WRITE, MOMENT_ADD] {
            let copy = in_role(&material, role);
            assert_eq!(copy.extension.moment, role);
            assert_eq!(copy.base.alpha_mode, material.base.alpha_mode);
            assert_eq!(nvf_assets::nif_material::NifSurfaceKey::from(&copy.extension), nvf_assets::nif_material::NifSurfaceKey { moment: role, ..nvf_assets::nif_material::NifSurfaceKey::from(&material.extension) });
        }
    }

    #[test]
    fn the_view_and_the_pipelines_agree_on_where_the_moments_apply() {
        use nvf_assets::nif_material::moments_apply;
        for (format, samples) in [(wgpu::TextureFormat::Rgba16Float, 1), (wgpu::TextureFormat::Rgba16Float, 4), (wgpu::TextureFormat::Rgba8UnormSrgb, 1), (wgpu::TextureFormat::Bgra8UnormSrgb, 4)] {
            let takes = format == wgpu::TextureFormat::Rgba16Float && samples == 1;
            assert_eq!(view_takes_moments(format, samples, true), takes, "{format:?}, {samples} samples");
            assert_eq!(moments_apply(Some(format), samples, false, true), takes, "the pipelines, the same");
            assert!(!moments_apply(Some(format), samples, true, true), "never a prepass");
            assert!(!view_takes_moments(format, samples, false), "never a view without the transmission texture's binding");
        }
        assert!(!moments_apply(None, 1, false, true), "no colour target: a depth-only pipeline");
    }

    #[test]
    fn marked_runs_keep_the_phase_order() {
        assert!(marked_runs([false, false].into_iter()).is_empty());
        assert_eq!(marked_runs([true, true, false, true].into_iter()), [0..2, 3..4]);
        // The sorted pass draws the rest: the two lists never share an item.
        let marked = [false, true, true, false, true];
        let (kept, drawn) = (bevy::core_pipeline::core_3d::kept_runs(marked.into_iter()), marked_runs(marked.into_iter()));
        let mut all: Vec<usize> = kept.into_iter().chain(drawn).flatten().collect();
        all.sort_unstable();
        assert_eq!(all, [0, 1, 2, 3, 4]);
    }

    /// The shader's three hooks and the estimate's fixed points, held in the source: the hooks
    /// come after every other write of the colour, and the fragment's own part leaves the sums
    /// before the others' are read.
    #[test]
    fn the_shader_has_the_three_roles_after_every_other_change_of_the_colour() {
        let shader = include_str!("../../nvf-assets/src/nif_material.wesl");
        let end = shader.rfind("    return out;\n}").expect("nif_fragment's end");
        let hooks = [
            "@if(!PREPASS_PIPELINE && NVF_MOMENT_HIDE) out.color = vec4(0.0, 0.0, 0.0, out.color.a);",
            "@if(!PREPASS_PIPELINE && NVF_MOMENT_WRITE) out.color = nvf_moment_write(out.color.a, in.position.z);",
            "@if(!PREPASS_PIPELINE && NVF_MOMENT_ADD) out.color = vec4(out.color.rgb * nvf_moment_share(out.color.a, in.position), 0.0);",
        ];
        let mut last = 0;
        for hook in hooks {
            assert_eq!(shader.matches(hook).count(), 1, "{hook}");
            let at = shader.find(hook).unwrap();
            assert!(at > last && at < end, "{hook}: in order, before the return");
            last = at;
        }
        let after = &shader[last + hooks[2].len()..end];
        assert!(!after.contains("out.color"), "nothing writes the colour after the hooks");
        assert!(shader.contains("let others = sums.x - absorbance;"));
        assert!(shader.contains("if others > 0.02 {"), "a lone fragment keeps its whole alpha");
        for (role, def) in [(MOMENT_HIDE, "NVF_MOMENT_HIDE"), (MOMENT_WRITE, "NVF_MOMENT_WRITE"), (MOMENT_ADD, "NVF_MOMENT_ADD")] {
            assert_eq!(nvf_assets::nif_material::moment_def(role), Some(def));
        }
        assert_eq!(nvf_assets::nif_material::moment_def(0), None);
    }

    /// CPU mirror of nif_material.wesl `nvf_moment_share` over one pixel's fragments
    /// (alpha, depth in the moments' unit): each fragment's alpha times what the moments leave
    /// of it.
    fn shares(fragments: &[(f32, f32)]) -> Vec<f32> {
        let absorbance = |a: f32| -(1.0 - a.clamp(0.0, 1.0).min(0.98)).ln();
        let sums = fragments.iter().fold([0.0_f32; 3], |s, &(a, d)| [s[0] + absorbance(a), s[1] + absorbance(a) * d, s[2] + absorbance(a) * d * d]);
        fragments
            .iter()
            .map(|&(a, d)| {
                let own = absorbance(a);
                let others = sums[0] - own;
                let mut seen = 1.0;
                if others > 0.02 {
                    let mean = (sums[1] - own * d) / others;
                    let spread = ((sums[2] - own * d * d) / others - mean * mean).max(0.0).sqrt() + 0.004;
                    let nearer = (0.5 + (d - mean) / (3.4641 * spread)).clamp(0.0, 1.0);
                    seen = (-others * nearer).exp();
                }
                a.clamp(0.0, 1.0) * seen
            })
            .collect()
    }

    #[test]
    fn one_and_two_fragments_are_exact_and_the_order_never_matters() {
        // Alone: its whole alpha.
        assert_eq!(shares(&[(0.4, 0.3)]), [0.4]);
        // Two, well apart: the nearer whole, the farther through the nearer.
        let two = shares(&[(0.5, 0.30), (0.25, 0.50)]);
        assert!((two[0] - 0.5).abs() < 1e-4, "the nearer: {}", two[0]);
        assert!((two[1] - 0.25 * 0.5).abs() < 1e-4, "the farther, through the nearer: {}", two[1]);
        // The same fragments in the other order: the same shares, each with its fragment.
        let swapped = shares(&[(0.25, 0.50), (0.5, 0.30)]);
        assert!((swapped[1] - two[0]).abs() < 1e-6 && (swapped[0] - two[1]).abs() < 1e-6);
        // Several: no share above its alpha, and the nearest hidden least.
        let many = [(0.3, 0.20), (0.3, 0.25), (0.3, 0.30), (0.3, 0.35)];
        let got = shares(&many);
        for (share, (alpha, _)) in got.iter().zip(many) {
            assert!(*share > 0.0 && *share <= alpha + 1e-6);
        }
        assert!(got.windows(2).all(|w| w[0] > w[1]), "nearer particles are hidden less: {got:?}");
        // Two at the same depth share the pixel evenly: neither is in front.
        let level = shares(&[(0.5, 0.4), (0.5, 0.4)]);
        assert!((level[0] - level[1]).abs() < 1e-6 && level[0] < 0.5 && level[0] > 0.25, "{level:?}");
    }
}
