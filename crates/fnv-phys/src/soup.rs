//! The triangles of the world's still collision, for what wants the shape of the world
//! and not an answer to a ray (the engine's acoustic scene): each reference's still
//! collision and each cell's ground as triangles in game units with their Havok material
//! codes [design: the advanced audio proposal, 6.2: acoustic geometry comes from
//! collision, not from render meshes].
//!
//! - **When they are made.** With the collision itself: [`PreparedRef::with_soup`] and
//!   [`PreparedTerrain::with_soup`] run where the shapes are built (a loader thread), so
//!   nothing is copied out of the world on the thread that steps it. A reference added
//!   without them (a dropped item, one rebuilt in place) has its triangles made as it is
//!   added.
//! - **How they are handed over.** A world asked to ([`PhysWorld::feed_soups`]) keeps a
//!   list of what came and went ([`SoupEvent`]), taken with
//!   [`PhysWorld::take_soup_events`]; asking also lists what is in the world already.
//! - **Still**: a static object's shapes. A keyframed one (a door's leaf, a gate) moves,
//!   so it is not in a reference's triangles; [`PhysWorld::keyframed_soup`] gives it
//!   where it is now, and [`PhysWorld::keyframed_pose`] a number that changes when it
//!   moves or stops being solid.
//!
//! It only reads the world: stepping, queries, traces and `PhysWorld::state_digest` are
//! the same whether it is used or not.

use crate::convert::arr3;
use crate::layers::LayerSet;
use crate::world::{Owner, PhysWorld, PreparedRef, PreparedTerrain};
use fnv_collide::Motion;
use rapier3d::math::Pose;
use rapier3d::parry::shape::Shape;
use rapier3d::prelude::RigidBodyHandle;
use std::sync::Arc;

/// Triangles, game units, world space.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Soup {
    pub vertices: Vec<[f32; 3]>,
    pub triangles: Vec<[u32; 3]>,
    /// The Havok material code of each triangle (`None`: its collider has none).
    pub materials: Vec<Option<u32>>,
    /// A cell's ground.
    pub terrain: bool,
}

impl Soup {
    /// Its bounding box (`None`: no vertices).
    pub fn bounds(&self) -> Option<([f32; 3], [f32; 3])> {
        let first = *self.vertices.first()?;
        Some(self.vertices.iter().fold((first, first), |(lo, hi), v| (std::array::from_fn(|i| lo[i].min(v[i])), std::array::from_fn(|i| hi[i].max(v[i])))))
    }

    /// `shape` at `pose` (rapier units, `k` to a game unit), with `codes` for its
    /// triangles: one each, or one for all. A shape with no faces worth having (a ball,
    /// a capsule) adds nothing.
    fn add(&mut self, shape: &dyn Shape, pose: &Pose, k: f32, codes: &[u32]) {
        let (vertices, triangles) = if let Some(m) = shape.as_trimesh() {
            (m.vertices().to_vec(), m.indices().to_vec())
        } else if let Some(c) = shape.as_convex_polyhedron() {
            c.to_trimesh()
        } else if let Some(c) = shape.as_cuboid() {
            c.to_trimesh()
        } else {
            return;
        };
        let base = self.vertices.len() as u32;
        self.vertices.extend(vertices.into_iter().map(|v| arr3(pose.transform_point(v) / k)));
        self.materials.extend((0..triangles.len()).map(|i| if codes.len() == triangles.len() { codes.get(i) } else { codes.first() }.copied()));
        self.triangles.extend(triangles.into_iter().map(|t| t.map(|i| i + base)));
    }

    /// Itself, unless it has no triangle or no side as long as `least`.
    fn worth(self, least: f32) -> Option<Soup> {
        let (lo, hi) = self.bounds()?;
        let longest = (0..3).map(|i| hi[i] - lo[i]).fold(0.0f32, f32::max);
        (!self.triangles.is_empty() && longest >= least).then_some(self)
    }
}

/// Which collision is wanted as triangles: not what is on the layers of `exclude`, and
/// not a reference with no side `least` long (game units).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SoupWant {
    pub exclude: LayerSet,
    pub least: f32,
}

/// What came into the world or went out of it.
#[derive(Debug, Clone, PartialEq)]
pub enum SoupEvent {
    /// A reference's still collision (in place of what it had).
    Ref(u32, Arc<Soup>),
    RefGone(u32),
    /// The ground of the exterior cell at this grid place.
    Terrain((i32, i32), Arc<Soup>),
    TerrainGone((i32, i32)),
}

pub(crate) struct SoupFeed {
    pub(crate) want: SoupWant,
    pub(crate) events: Vec<SoupEvent>,
}

impl PreparedRef {
    /// Its still collision as triangles, as `want` has it.
    pub(crate) fn still_soup(&self, k: f32, want: &SoupWant) -> Option<Soup> {
        let mut out = Soup::default();
        for o in self.objects.iter().filter(|o| o.motion == Motion::Static && !o.rooted && !want.exclude.contains(o.layer)) {
            for leaf in &o.leaves {
                let one = o.material.code.map(|c| [c]);
                let codes: &[u32] = if leaf.materials.is_empty() { one.as_ref().map_or(&[], |c| c.as_slice()) } else { &leaf.materials };
                out.add(&*leaf.shape, &(o.pose * leaf.pose), k, codes);
            }
        }
        out.worth(want.least)
    }

    /// With its still collision's triangles made now, for a world that feeds them
    /// ([`PhysWorld::feed_soups`] with the same `want`): where the shapes are built, not
    /// where they are added.
    pub fn with_soup(mut self, params: &crate::world::PhysParams, want: &SoupWant) -> PreparedRef {
        self.soup = Some(self.still_soup(1.0 / params.units_per_metre, want).map(Arc::new));
        self
    }
}

impl PreparedTerrain {
    pub(crate) fn ground_soup(&self, k: f32) -> Option<Soup> {
        let mut out = Soup { terrain: true, ..Default::default() };
        out.add(&*self.collider.shape, &self.collider.position, k, &[]);
        out.worth(0.0)
    }

    /// With its triangles made now (see [`PreparedRef::with_soup`]).
    pub fn with_soup(mut self, params: &crate::world::PhysParams) -> PreparedTerrain {
        self.soup = Some(self.ground_soup(1.0 / params.units_per_metre).map(Arc::new));
        self
    }
}

fn pose_bits(h: u64, p: &Pose) -> u64 {
    let (t, r) = (p.translation, p.rotation);
    [t.x, t.y, t.z, r.x, r.y, r.z, r.w].iter().fold(h, |h, v| (h ^ u64::from(v.to_bits())).wrapping_mul(0x0000_0100_0000_01b3))
}

impl PhysWorld {
    /// Keep (`Some`) or stop keeping (`None`) the list of triangles that come and go.
    /// Asked to keep it, the world lists what it holds now first: each reference's still
    /// collision and each cell's ground, copied here and now.
    pub fn feed_soups(&mut self, want: Option<SoupWant>) {
        let Some(want) = want else {
            self.soups = None;
            return;
        };
        let mut events = Vec::new();
        for (&grid, &h) in &self.terrain {
            let Some(co) = self.w.colliders.get(h) else { continue };
            let mut soup = Soup { terrain: true, ..Default::default() };
            soup.add(co.shape(), co.position(), self.k, &[]);
            if let Some(soup) = soup.worth(0.0) {
                events.push(SoupEvent::Terrain(grid, Arc::new(soup)));
            }
        }
        for (&form_id, bodies) in &self.refs {
            let moving = self.keyframed.get(&form_id);
            let still = bodies.iter().copied().filter(|b| !moving.is_some_and(|m| m.contains(b)));
            if let Some(soup) = self.bodies_soup(still, &want) {
                events.push(SoupEvent::Ref(form_id, Arc::new(soup)));
            }
        }
        self.soups = Some(SoupFeed { want, events });
    }

    /// What [`PhysWorld::feed_soups`] last asked for.
    pub fn soup_want(&self) -> Option<SoupWant> {
        self.soups.as_ref().map(|f| f.want)
    }

    /// What came and went since the last call (nothing unless [`PhysWorld::feed_soups`]
    /// asked for it), in the order it happened.
    pub fn take_soup_events(&mut self) -> Vec<SoupEvent> {
        self.soups.as_mut().map(|f| std::mem::take(&mut f.events)).unwrap_or_default()
    }

    /// The solid colliders of fixed `bodies` as triangles where they are now, as `want`
    /// has them.
    fn bodies_soup(&self, bodies: impl Iterator<Item = RigidBodyHandle>, want: &SoupWant) -> Option<Soup> {
        let mut out = Soup::default();
        for b in bodies {
            let Some(body) = self.w.bodies.get(b).filter(|body| body.is_fixed()) else { continue };
            for &c in body.colliders() {
                let Some(co) = self.w.colliders.get(c).filter(|co| !co.is_sensor() && co.is_enabled()) else { continue };
                if !matches!(Owner::decode(co.user_data), Some(Owner::Ref { layer, .. }) if !want.exclude.contains(layer)) {
                    continue;
                }
                out.add(co.shape(), co.position(), self.k, self.materials.get(&c).map_or(&[], |m| &m[..]));
            }
        }
        out.worth(want.least)
    }

    /// The references with a keyframed body (a door's leaf, a gate, an animated object).
    pub fn keyframed_refs(&self) -> impl Iterator<Item = u32> + '_ {
        self.keyframed.keys().copied()
    }

    /// Where reference `form_id`'s keyframed bodies are: a number that changes when one
    /// moves or stops or starts being solid, and the middle of them (game units).
    pub fn keyframed_pose(&self, form_id: u32) -> Option<(u64, [f32; 3])> {
        let bodies = self.keyframed.get(&form_id)?;
        let (mut h, mut middle, mut n) = (0xcbf2_9ce4_8422_2325u64, [0.0f32; 3], 0.0f32);
        for &b in bodies {
            let Some(body) = self.w.bodies.get(b) else { continue };
            h = pose_bits(h, body.position());
            let solid = body.colliders().iter().any(|&c| self.w.colliders.get(c).is_some_and(|co| co.is_enabled()));
            h = (h ^ u64::from(solid)).wrapping_mul(0x0000_0100_0000_01b3);
            let at = arr3(body.position().translation / self.k);
            middle = std::array::from_fn(|i| middle[i] + at[i]);
            n += 1.0;
        }
        (n > 0.0).then(|| (h, middle.map(|c| c / n)))
    }

    /// Reference `form_id`'s keyframed bodies as triangles where they are now (`None`:
    /// none, not solid now, or nothing `want` has).
    pub fn keyframed_soup(&self, form_id: u32, want: &SoupWant) -> Option<Soup> {
        self.bodies_soup(self.keyframed.get(&form_id)?.iter().copied(), want)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::{PhysParams, RefPose};
    use fnv_collide::{CollisionObject, Iso, Shape as Havok};

    fn boxed(half_extents: [f32; 3], motion: Motion, layer: u8) -> CollisionObject {
        CollisionObject {
            node: None,
            node_block: 0,
            node_transform: Iso::IDENTITY,
            body_transform: Iso::IDENTITY,
            motion,
            layer,
            mass: 10.0,
            friction: 0.5,
            restitution: 0.0,
            shape: Havok::Box { half_extents }.into(),
            shell: 0.0,
            material: Some(7),
            wind: false,
        }
    }

    fn wall(motion: Motion, layer: u8) -> CollisionObject {
        boxed([100.0, 10.0, 150.0], motion, layer)
    }

    fn at(form_id: u32, x: f32) -> RefPose {
        RefPose { form_id, position: [x, 0.0, 0.0], rotation: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0], scale: 1.0 }
    }

    #[test]
    fn the_ground_comes_and_goes_as_its_triangles() {
        let mut w = PhysWorld::new(PhysParams::default());
        // Nothing is kept until it is asked for.
        w.add_terrain((0, 0), &[250.0; 33 * 33]);
        assert!(w.take_soup_events().is_empty());
        // Asking lists what is there already.
        w.feed_soups(Some(SoupWant::default()));
        let [SoupEvent::Terrain((0, 0), ground)] = &w.take_soup_events()[..] else { panic!("the ground") };
        assert!(ground.terrain && ground.triangles.len() >= 32 * 32 * 2 && ground.materials.len() == ground.triangles.len());
        assert!(ground.materials.iter().all(Option::is_none));
        let (lo, hi) = ground.bounds().unwrap();
        assert!(hi[0] - lo[0] > 4000.0 && (lo[2] - 250.0).abs() < 0.01 && (hi[2] - 250.0).abs() < 0.01, "{lo:?} {hi:?}");
        assert!(ground.triangles.iter().flatten().all(|&i| (i as usize) < ground.vertices.len()));
        assert!(w.take_soup_events().is_empty(), "taken once");
        // Made with the shapes, it is the same ground; replaced, the old goes first.
        let p = PreparedTerrain::new(&w.params, (0, 0), &[250.0; 33 * 33]).with_soup(&w.params);
        w.insert_terrain(p);
        let events = w.take_soup_events();
        let [SoupEvent::TerrainGone((0, 0)), SoupEvent::Terrain((0, 0), again)] = &events[..] else { panic!("{}", events.len()) };
        assert_eq!(again, ground);
        assert!(w.remove_terrain((0, 0)));
        assert_eq!(w.take_soup_events(), [SoupEvent::TerrainGone((0, 0))]);
        w.feed_soups(None);
        w.add_terrain((0, 0), &[250.0; 33 * 33]);
        assert!(w.take_soup_events().is_empty());
    }

    #[test]
    fn a_references_still_collision_is_its_triangles_where_it_stands() {
        let mut w = PhysWorld::new(PhysParams::default());
        let mut exclude = LayerSet::default();
        exclude.insert(9);
        let want = SoupWant { exclude, least: 70.0 };
        w.feed_soups(Some(want));
        // A wall and a leaf that moves: the wall's box only, at its place, with its material.
        let objects = [wall(Motion::Static, 1), wall(Motion::Keyframed, 1)];
        w.insert_ref(PreparedRef::new(&w.params, &at(5, 1000.0), &objects).with_soup(&w.params, &want));
        let events = w.take_soup_events();
        let [SoupEvent::Ref(5, soup)] = &events[..] else { panic!("{}", events.len()) };
        assert_eq!((soup.triangles.len(), soup.vertices.len()), (12, 8));
        assert!(soup.materials.iter().all(|m| *m == Some(7)) && !soup.terrain);
        let (lo, hi) = soup.bounds().unwrap();
        assert!((lo[0] - 900.0).abs() < 0.5 && (hi[0] - 1100.0).abs() < 0.5 && (hi[2] - 150.0).abs() < 0.5, "{lo:?} {hi:?}");
        // Added without them (as a dropped item is), they are made as it is added: the same.
        w.add_ref(&at(5, 1000.0), &objects);
        let events = w.take_soup_events();
        let [SoupEvent::RefGone(5), SoupEvent::Ref(5, again)] = &events[..] else { panic!("{}", events.len()) };
        assert_eq!(again, soup);
        // The leaf is its own, where it is now, and not while it is not solid.
        assert_eq!(w.keyframed_refs().collect::<Vec<_>>(), [5]);
        let (pose, middle) = w.keyframed_pose(5).unwrap();
        assert!((middle[0] - 1000.0).abs() < 0.5);
        assert_eq!(w.keyframed_soup(5, &want).unwrap().triangles.len(), 12);
        w.set_ref_keyframed_solid(5, false);
        assert!(w.keyframed_soup(5, &want).is_none());
        assert_ne!(w.keyframed_pose(5).unwrap().0, pose);
        w.set_ref_keyframed_solid(5, true);
        assert_eq!(w.keyframed_pose(5).unwrap().0, pose);
        // What is small, on a layer left out, or loose is nobody's wall.
        w.add_ref(&at(6, 0.0), &[boxed([10.0, 10.0, 10.0], Motion::Static, 1)]);
        w.add_ref(&at(7, 0.0), &[wall(Motion::Static, 9)]);
        w.add_ref(&at(8, 0.0), &[wall(Motion::Dynamic, 1)]);
        assert!(w.take_soup_events().is_empty());
        // Asked again, the world lists what it holds: the wall, not the leaf.
        w.feed_soups(Some(want));
        let events = w.take_soup_events();
        let [SoupEvent::Ref(5, listed)] = &events[..] else { panic!("{}", events.len()) };
        assert_eq!(listed.triangles.len(), 12);
        // Gone with its reference.
        assert!(w.remove_ref(5));
        assert_eq!(w.take_soup_events(), [SoupEvent::RefGone(5)]);
    }
}
