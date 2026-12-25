use crate::{
    core_3d::Transparent3d,
    oit::{resolve::OitResolvePipelineId, OrderIndependentTransparencySettings},
};
use bevy_camera::{MainPassResolutionOverride, Viewport};
use bevy_ecs::prelude::*;
use bevy_log::error;
#[cfg(feature = "trace")]
use bevy_log::info_span;
use bevy_render::{
    RenderApp,
    camera::ExtractedCamera,
    diagnostic::RecordDiagnostics,
    extract_component::ExtractComponent,
    render_phase::{PhaseItem, ViewSortedRenderPhases},
    sync_world::MainEntity,
    render_resource::{PipelineCache, RenderPassDescriptor, StoreOp, TextureUsages},
    renderer::{RenderContext, ViewQuery},
    view::{ExtractedView, ViewDepthStencilTexture, ViewTarget},
};

/// Allows the transparent pass to discard the view's main depth and multisampled color
/// after their last use. Downstream passes that still load or sample either attachment after
/// [`main_transparent_pass_3d`] must set [`PreserveMainPassAttachments`] before
/// `Core3dSystems::MainPass`; declaring `TextureUsages::TEXTURE_BINDING` keeps main depth
/// shader-bindable without forcing `StoreOp::Store` on idle frames. Later passes can still
/// read the prepass depth and resolved color. Shared attachments and OIT views are retained
/// even on an opted-in view.
#[derive(Component, Clone, Copy, ExtractComponent)]
#[extract_app(RenderApp)]
pub struct DiscardUnusedMainPassAttachments;

/// Marks a render-world view whose post-transparent passes still load or sample the view's main
/// depth or multisampled color attachment after [`main_transparent_pass_3d`].
///
/// Cleared each frame in [`RenderSystems::Specialize`](bevy_render::RenderSystems::Specialize)
/// before downstream pass systems set the flags they require for the frame.
#[derive(Component, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PreserveMainPassAttachments {
    /// Keep [`ViewDepthStencilTexture`] stored (`StoreOp::Store`) at the end of
    /// [`main_transparent_pass_3d`].
    pub depth: bool,
    /// Keep the multisampled [`ViewTarget`] color texture stored (`StoreOp::Store`) at the end
    /// of [`main_transparent_pass_3d`].
    pub msaa_color: bool,
}

/// Resets per-frame [`PreserveMainPassAttachments`] flags on all views before preparation and
/// queuing systems mark post-transparent consumers for the current frame.
pub fn reset_preserve_main_pass_attachments(
    mut commands: Commands,
    mut preserved: Query<&mut PreserveMainPassAttachments>,
    missing: Query<Entity, (With<ExtractedView>, Without<PreserveMainPassAttachments>)>,
) {
    for mut flags in &mut preserved {
        *flags = PreserveMainPassAttachments::default();
    }
    for entity in &missing {
        commands
            .entity(entity)
            .insert(PreserveMainPassAttachments::default());
    }
}

/// NVForever patch (particle moments, nvforever particle_moments.rs): the transparent items
/// [`main_transparent_pass_3d`] leaves out, by main entity. They stay in the phase, sorted and
/// with their pipelines, for passes of their own to draw with `render_range`. Empty or absent:
/// the whole phase in one call, as upstream.
#[derive(Resource, Default)]
pub struct MainTransparentPassSkips(pub bevy_platform::collections::HashSet<MainEntity>);

/// The runs of consecutive kept items, in the phase's order.
pub fn kept_runs(skipped: impl Iterator<Item = bool>) -> Vec<core::ops::Range<usize>> {
    let mut runs: Vec<core::ops::Range<usize>> = Vec::new();
    for (index, skipped) in skipped.enumerate() {
        if skipped {
            continue;
        }
        match runs.last_mut() {
            Some(run) if run.end == index => run.end = index + 1,
            _ => runs.push(index..index + 1),
        }
    }
    runs
}

/// Resolves the [`StoreOp`] for the main depth and multisampled color attachments at the end of
/// [`main_transparent_pass_3d`].
pub fn main_pass_store_ops(
    discard: bool,
    has_oit: bool,
    depth_usage: TextureUsages,
    depth_shared: bool,
    has_resolve_target: bool,
    msaa_color_shared: bool,
    preserve: PreserveMainPassAttachments,
) -> (StoreOp, StoreOp) {
    let store = |should_discard| {
        if should_discard {
            StoreOp::Discard
        } else {
            StoreOp::Store
        }
    };
    // COPY_SRC is used by the earlier depth prepass to take its own snapshot.
    // TEXTURE_BINDING keeps main depth shader-bindable on DiscardUnusedMainPassAttachments views
    // without forcing StoreOp::Store on frames where no shader reads it; active readers opt in
    // per frame via PreserveMainPassAttachments::depth.
    let depth_discardable = (depth_usage
        - (TextureUsages::COPY_SRC | TextureUsages::TEXTURE_BINDING))
        == TextureUsages::RENDER_ATTACHMENT;
    (
        store(discard && !has_oit && depth_discardable && !depth_shared && !preserve.depth),
        store(
            discard
                && !has_oit
                && has_resolve_target
                && !msaa_color_shared
                && !preserve.msaa_color,
        ),
    )
}

pub fn main_transparent_pass_3d(
    world: &World,
    view: ViewQuery<(
        &ExtractedCamera,
        &ExtractedView,
        &ViewTarget,
        &ViewDepthStencilTexture,
        Option<&MainPassResolutionOverride>,
        Has<OrderIndependentTransparencySettings>,
        Option<&OitResolvePipelineId>,
        Has<DiscardUnusedMainPassAttachments>,
        Option<&PreserveMainPassAttachments>,
    )>,
    depth_textures: Query<(Entity, &ViewDepthStencilTexture)>,
    view_targets: Query<(Entity, &ViewTarget)>,
    transparent_phases: Res<ViewSortedRenderPhases<Transparent3d>>,
    skips: Option<Res<MainTransparentPassSkips>>,
    mut ctx: RenderContext,
) {
    let view_entity = view.entity();

    let (
        camera,
        extracted_view,
        target,
        depth,
        resolution_override,
        has_oit,
        oit_resolve_pipeline_id,
        discard,
        preserve,
    ) = view.into_inner();
    let preserve = preserve.copied().unwrap_or_default();

    let Some(transparent_phase) = transparent_phases.get(&extracted_view.retained_view_entity)
    else {
        return;
    };

    if !transparent_phase.items.is_empty() {
        #[cfg(feature = "trace")]
        let _main_transparent_pass_3d_span = info_span!("main_transparent_pass_3d").entered();

        let diagnostics = ctx.diagnostic_recorder();
        let diagnostics = diagnostics.as_deref();

        if has_oit {
            // We can't run transparent phase if OitResolvePipelineId is not ready
            // Otherwise we will write to `oit_atomic_counter` and `oit_heads` buffer without resetting them
            // which causes corrupted linked list(can have circular references) on the next pass
            let Some(oit_resolve_pipeline_id) = oit_resolve_pipeline_id else {
                return;
            };
            let pipeline_cache = world.resource::<PipelineCache>();
            if pipeline_cache
                .get_render_pipeline(oit_resolve_pipeline_id.0)
                .is_none()
            {
                return;
            }
        }

        let mut color_attachment = target.get_color_attachment();
        let depth_texture = depth.texture();
        let (depth_store, color_store) = main_pass_store_ops(
            discard,
            has_oit,
            depth_texture.usage(),
            discard
                && depth_textures.iter().any(|(entity, other)| {
                    entity != view_entity && other.texture().id() == depth_texture.id()
                }),
            color_attachment.resolve_target.is_some(),
            discard
                && target.sampled_main_texture().is_some_and(|sampled| {
                    view_targets.iter().any(|(entity, other)| {
                        entity != view_entity
                            && other
                                .sampled_main_texture()
                                .is_some_and(|other| other.id() == sampled.id())
                    })
                }),
            preserve,
        );
        color_attachment.ops.store = color_store;
        let mut render_pass = ctx.begin_tracked_render_pass(RenderPassDescriptor {
            label: Some("main_transparent_pass_3d"),
            color_attachments: &[Some(color_attachment)],
            // NOTE: For the transparent pass we load the depth buffer. There should be no
            // need to write to it, but store is set to `true` as a workaround for issue #3776,
            // https://github.com/bevyengine/bevy/issues/3776
            // so that wgpu does not clear the depth buffer.
            // As the opaque and alpha mask passes run first, opaque meshes can occlude
            // transparent ones.
            depth_stencil_attachment: Some(depth.get_attachment(depth_store)),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        let pass_span = diagnostics.pass_span(&mut render_pass, "main_transparent_pass_3d");

        if let Some(viewport) =
            Viewport::from_viewport_and_override(camera.viewport.as_ref(), resolution_override)
        {
            render_pass.set_camera_viewport(&viewport);
        }

        // NVForever patch: without skips the whole phase, as upstream.
        match skips.as_deref().filter(|skips| !skips.0.is_empty()) {
            None => {
                if let Err(err) = transparent_phase.render(&mut render_pass, world, view_entity) {
                    error!("Error encountered while rendering the transparent phase {err:?}");
                }
            }
            Some(skips) => {
                let runs = kept_runs(
                    transparent_phase
                        .items
                        .values()
                        .map(|item| skips.0.contains(&item.main_entity())),
                );
                for run in runs {
                    if let Err(err) =
                        transparent_phase.render_range(&mut render_pass, world, view_entity, run)
                    {
                        error!("Error encountered while rendering the transparent phase {err:?}");
                        break;
                    }
                }
            }
        }

        pass_span.end(&mut render_pass);
    }

    // WebGL2 quirk: if ending with a render pass with a custom viewport, the viewport isn't
    // reset for the next render pass so add an empty render pass without a custom viewport
    #[cfg(all(feature = "webgl", target_arch = "wasm32", not(feature = "webgpu")))]
    if camera.viewport.is_some() {
        #[cfg(feature = "trace")]
        let _reset_viewport_pass_3d = info_span!("reset_viewport_pass_3d").entered();
        let pass_descriptor = RenderPassDescriptor {
            label: Some("reset_viewport_pass_3d"),
            color_attachments: &[Some(target.get_color_attachment())],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        };

        ctx.command_encoder().begin_render_pass(&pass_descriptor);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PREPASS_SOURCE: TextureUsages =
        TextureUsages::RENDER_ATTACHMENT.union(TextureUsages::COPY_SRC);

    #[test]
    fn kept_runs_are_the_phase_without_the_skipped_items_in_order() {
        assert_eq!(kept_runs([false, false, false].into_iter()), [0..3]);
        assert_eq!(kept_runs([true, false, false, true, true, false].into_iter()), [1..3, 5..6]);
        assert!(kept_runs([true, true].into_iter()).is_empty());
        assert!(kept_runs(core::iter::empty()).is_empty());
    }

    #[test]
    fn opted_in_view_discards_depth_and_msaa_source_after_resolving() {
        assert_eq!(
            main_pass_store_ops(
                true,
                false,
                PREPASS_SOURCE,
                false,
                true,
                false,
                PreserveMainPassAttachments::default(),
            ),
            (StoreOp::Discard, StoreOp::Discard)
        );
    }

    #[test]
    fn single_sample_color_and_the_default_path_are_stored() {
        assert_eq!(
            main_pass_store_ops(
                true,
                false,
                PREPASS_SOURCE,
                false,
                false,
                false,
                PreserveMainPassAttachments::default(),
            ),
            (StoreOp::Discard, StoreOp::Store)
        );
        assert_eq!(
            main_pass_store_ops(
                false,
                false,
                PREPASS_SOURCE,
                false,
                true,
                false,
                PreserveMainPassAttachments::default(),
            ),
            (StoreOp::Store, StoreOp::Store)
        );
    }

    #[test]
    fn oit_keeps_its_inputs_and_texture_binding_discards_unless_preserved() {
        assert_eq!(
            main_pass_store_ops(
                true,
                true,
                PREPASS_SOURCE,
                false,
                true,
                false,
                PreserveMainPassAttachments::default(),
            ),
            (StoreOp::Store, StoreOp::Store)
        );
        assert_eq!(
            main_pass_store_ops(
                true,
                false,
                PREPASS_SOURCE | TextureUsages::TEXTURE_BINDING,
                false,
                true,
                false,
                PreserveMainPassAttachments::default(),
            ),
            (StoreOp::Discard, StoreOp::Discard)
        );
        assert_eq!(
            main_pass_store_ops(
                true,
                false,
                PREPASS_SOURCE | TextureUsages::TEXTURE_BINDING,
                false,
                true,
                false,
                PreserveMainPassAttachments {
                    depth: true,
                    msaa_color: false,
                },
            ),
            (StoreOp::Store, StoreOp::Discard)
        );
    }

    #[test]
    fn each_shared_attachment_is_stored_independently() {
        assert_eq!(
            main_pass_store_ops(
                true,
                false,
                PREPASS_SOURCE,
                true,
                true,
                false,
                PreserveMainPassAttachments::default(),
            ),
            (StoreOp::Store, StoreOp::Discard)
        );
        assert_eq!(
            main_pass_store_ops(
                true,
                false,
                PREPASS_SOURCE,
                false,
                true,
                true,
                PreserveMainPassAttachments::default(),
            ),
            (StoreOp::Discard, StoreOp::Store)
        );
    }

    #[test]
    fn preserve_flags_retain_depth_and_msaa_color_independently() {
        assert_eq!(
            main_pass_store_ops(
                true,
                false,
                PREPASS_SOURCE,
                false,
                true,
                false,
                PreserveMainPassAttachments {
                    depth: true,
                    msaa_color: false,
                },
            ),
            (StoreOp::Store, StoreOp::Discard)
        );
        assert_eq!(
            main_pass_store_ops(
                true,
                false,
                PREPASS_SOURCE,
                false,
                true,
                false,
                PreserveMainPassAttachments {
                    depth: false,
                    msaa_color: true,
                },
            ),
            (StoreOp::Discard, StoreOp::Store)
        );
    }
}
