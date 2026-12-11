//! Materials follow a texture reloaded in place ([`super::TextureCache::reload_at`]).
//!
//! A reload replaces the `Image` under the same handle, so the render world makes the image a
//! new texture and view (its size and levels differ). Bevy's bindless material slabs keep
//! their own clone of every texture view a material bound when it was prepared, and nothing
//! makes them take the new one: the materials would go on drawing the old texture (and keep
//! it alive) until each is prepared again. So the render world watches each reloaded image
//! and, once its `GpuImage` shows another view, puts the new view into every slab slot that
//! held the old one (`MaterialBindGroupAllocators::replace_texture_view`, a vendored change,
//! engine/vendor/README.md), before the slabs' bind groups are made that frame.
//!
//! The main world tells the render world through [`TextureViewSwaps`], one shared value in
//! both worlds (as bc5_field.rs shares its frame count): the cache asks to watch an image the
//! moment its reload is asked for, and the render world's extraction notes the view the
//! image's `GpuImage` has then, before the new image can be extracted (a reload is read on
//! another thread and put in at the earliest in the next frame's `PreUpdate`, whose
//! extraction comes after this one). A watched image whose view changed is followed once and
//! dropped; one with no `GpuImage` when it is noted has no view a material could hold, and is
//! not watched. Non-bindless materials are not followed (their bind groups are made whole
//! when they are prepared): they keep the old view until prepared again.
//!
//! Nothing happens unless a reload is asked for: the two render-world systems return at once
//! while nothing is watched.

use bevy::prelude::*;
use bevy::render::material_bind_groups::{prepare_material_bind_groups, MaterialBindGroupAllocators};
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::TextureViewId;
use bevy::render::texture::GpuImage;
use bevy::render::{ExtractSchedule, Render, RenderApp, RenderSystems};
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

/// What the main world asks of the render world's follower.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Ask {
    /// Note the image's view now and follow it when it changes.
    Watch(AssetId<Image>),
    /// Stop following the image (its reload failed).
    Unwatch(AssetId<Image>),
}

#[derive(Default)]
struct Shared {
    asks: Mutex<Vec<Ask>>,
    /// Material slots that took a new view since the last [`TextureViewSwaps::take_slots_changed`].
    slots_changed: AtomicUsize,
}

/// The link between the texture cache and the render world's follower: one value shared by
/// both worlds (the cache holds it; [`TextureViewSwapPlugin`] puts a clone in the render
/// world).
#[derive(Resource, Clone, Default)]
pub struct TextureViewSwaps(Arc<Shared>);

impl TextureViewSwaps {
    /// Follow the image's view from now on (the cache, as a reload is asked for).
    pub fn watch(&self, id: AssetId<Image>) {
        self.asks().push(Ask::Watch(id));
    }

    /// Stop following the image (the cache, as a reload fails).
    pub fn unwatch(&self, id: AssetId<Image>) {
        self.asks().push(Ask::Unwatch(id));
    }

    /// The material slots that took a new view since the last call.
    pub fn take_slots_changed(&self) -> usize {
        self.0.slots_changed.swap(0, Ordering::Relaxed)
    }

    fn asks(&self) -> std::sync::MutexGuard<'_, Vec<Ask>> {
        self.0.asks.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The asks since the last call, in order.
    pub(super) fn take_asks(&self) -> Vec<Ask> {
        std::mem::take(&mut *self.asks())
    }
}

/// The render world's watched images and the view each had when last seen.
#[derive(Resource, Default, Debug)]
struct Watched(HashMap<AssetId<Image>, TextureViewId>);

impl Watched {
    /// Take the main world's asks: a watched image's view is noted from `view_of` (its
    /// `GpuImage` now); one without a view is not watched.
    fn take(&mut self, asks: Vec<Ask>, view_of: impl Fn(AssetId<Image>) -> Option<TextureViewId>) {
        for ask in asks {
            match ask {
                Ask::Watch(id) => match view_of(id) {
                    Some(view) => {
                        self.0.insert(id, view);
                    }
                    None => {
                        self.0.remove(&id);
                    }
                },
                Ask::Unwatch(id) => {
                    self.0.remove(&id);
                }
            }
        }
    }

    /// The watched images whose view changed, with the old view, dropped from the watch;
    /// images gone from the render world are dropped too.
    fn changed(&mut self, view_of: impl Fn(AssetId<Image>) -> Option<TextureViewId>) -> Vec<(AssetId<Image>, TextureViewId)> {
        let mut changed = Vec::new();
        self.0.retain(|&id, &mut old| match view_of(id) {
            None => false,
            Some(view) if view == old => true,
            Some(_) => {
                changed.push((id, old));
                false
            }
        });
        changed
    }
}

/// Adds the follower (module notes). The texture cache must be in the app first (it holds the
/// link: `ArchivePlugin` adds both).
pub struct TextureViewSwapPlugin;

impl Plugin for TextureViewSwapPlugin {
    fn build(&self, app: &mut App) {
        let link = app.world().get_resource::<super::TextureCache>().map(|c| c.view_swaps.clone()).unwrap_or_default();
        app.add_systems(PreUpdate, finish_reloads);
        if let Some(render) = app.get_sub_app_mut(RenderApp) {
            render
                .insert_resource(link)
                .init_resource::<Watched>()
                .add_systems(ExtractSchedule, take_asks)
                .add_systems(Render, follow_views.in_set(RenderSystems::PrepareBindGroups).before(prepare_material_bind_groups));
        }
    }
}

/// Main world: put in the reloaded images once they are read
/// ([`super::TextureCache::finish_reloads`]). Touches nothing while no reload is pending.
fn finish_reloads(cache: Option<ResMut<super::TextureCache>>, images: Option<ResMut<Assets<Image>>>) {
    let (Some(mut cache), Some(mut images)) = (cache, images) else { return };
    if !cache.reloading() {
        return;
    }
    cache.finish_reloads(&mut images);
}

/// Render world, at extraction: take the asks and note each watched image's view as its
/// `GpuImage` has it now, before this extraction's images are prepared.
fn take_asks(link: Res<TextureViewSwaps>, mut watched: ResMut<Watched>, gpu: Option<Res<RenderAssets<GpuImage>>>) {
    let asks = link.take_asks();
    if asks.is_empty() {
        return;
    }
    watched.take(asks, |id| gpu.as_deref().and_then(|g| g.get(id)).map(|g| g.texture_view.id()));
}

/// Render world, before the material slabs' bind groups are made: point every bindless
/// material at a watched image's new view.
fn follow_views(
    link: Res<TextureViewSwaps>,
    mut watched: ResMut<Watched>,
    gpu: Option<Res<RenderAssets<GpuImage>>>,
    allocators: Option<ResMut<MaterialBindGroupAllocators>>,
) {
    if watched.0.is_empty() {
        return;
    }
    let Some(gpu) = gpu.as_deref() else { return };
    let changed = watched.changed(|id| gpu.get(id).map(|g| g.texture_view.id()));
    let Some(mut allocators) = allocators else { return };
    for (id, old) in changed {
        let Some(new) = gpu.get(id) else { continue };
        let slots = allocators.replace_texture_view(old, &new.texture_view);
        debug!("texture view swap: {slots} material slots took the new view of {id:?}");
        link.0.slots_changed.fetch_add(slots, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids() -> (AssetId<Image>, AssetId<Image>) {
        let images = Assets::<Image>::default();
        (images.reserve_handle().id(), images.reserve_handle().id())
    }

    /// A watched image is noted with its view then, followed once when the view changes,
    /// and dropped; one without a view, unwatched or gone is not followed.
    #[test]
    fn a_watched_image_is_followed_once_when_its_view_changes() {
        let (a, b) = ids();
        let (old, new, other) = (TextureViewId::new(), TextureViewId::new(), TextureViewId::new());
        let link = TextureViewSwaps::default();
        link.watch(a);
        link.watch(b);
        let mut watched = Watched::default();
        // `b` has no GpuImage yet: no material can hold a view of it.
        watched.take(link.take_asks(), |id| (id == a).then_some(old));
        assert_eq!(watched.0.len(), 1);
        assert!(link.take_asks().is_empty(), "the asks are taken once");

        // Unchanged: still watched.
        assert!(watched.changed(|_| Some(old)).is_empty());
        assert_eq!(watched.0.len(), 1);
        // Changed: followed with the old view, then dropped.
        assert_eq!(watched.changed(|_| Some(new)), vec![(a, old)]);
        assert!(watched.0.is_empty());

        // Watched again (the way back), then unwatched (a failed reload): nothing follows.
        link.watch(a);
        link.unwatch(a);
        watched.take(link.take_asks(), |_| Some(new));
        assert!(watched.changed(|_| Some(other)).is_empty());

        // Gone from the render world: dropped without following.
        link.watch(a);
        watched.take(link.take_asks(), |_| Some(new));
        assert!(watched.changed(|_| None).is_empty());
        assert!(watched.0.is_empty());
    }

    #[test]
    fn the_slot_count_is_taken_once() {
        let link = TextureViewSwaps::default();
        let render_side = link.clone();
        render_side.0.slots_changed.fetch_add(7, Ordering::Relaxed);
        assert_eq!(link.take_slots_changed(), 7);
        assert_eq!(link.take_slots_changed(), 0);
    }
}
