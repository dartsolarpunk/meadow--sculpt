//! Fur guides as animated strands: the bridge between a groomed [`Coat`] and the strand
//! solver in `meadow-sim` (ported from the Tessera Projection add-on).
//!
//! Each visible guide becomes a polyline from its root along its groomed heading. The caller
//! simulates the polylines in time (gravity, gusty wind, collisions) and hands the shapes
//! back; [`GuideRig::directions`] turns them into tangent-space groom headings, which the fur
//! renderer already spreads to every strand through the groom's guide influences. Only the
//! change from the rest shape is applied, so frame zero reproduces the groom exactly.

use super::{Coat, Frame, Groom, frame};
use crate::Mesh;
use glam::{Vec2, Vec3};

/// The visible guides of a coat on a surface, ready to simulate.
#[derive(Clone, Debug)]
pub struct GuideRig {
    /// Guide index (into `Groom::directions`) of each simulated strand.
    pub guides: Vec<u32>,
    /// Strand length in scene units.
    pub lengths: Vec<f32>,
    /// The groomed heading each strand starts from.
    pub rest_directions: Vec<Vec2>,
    points: usize,
}

impl GuideRig {
    pub fn len(&self) -> usize {
        self.guides.len()
    }

    pub fn is_empty(&self) -> bool {
        self.guides.is_empty()
    }

    /// Points per strand, root first.
    pub fn points_per_strand(&self) -> usize {
        self.points
    }

    /// Rest polylines (root to tip) on `mesh`, in the order of `guides`. A strand whose root
    /// triangle is gone gets a collapsed polyline at the origin.
    pub fn rest_strands(&self, coat: &Coat, mesh: &Mesh) -> Vec<Vec<Vec3>> {
        let frames = self.frames(coat, mesh);
        frames
            .iter()
            .zip(&self.lengths)
            .zip(&self.rest_directions)
            .map(|((pose, &length), &direction)| match pose {
                Some(pose) => {
                    let heading = pose.world(direction);
                    let lie = heading.length().min(1.0);
                    let start = (pose.normal * (1.0 - lie) + heading).try_normalize().unwrap_or(pose.normal);
                    (0..self.points)
                        .map(|i| pose.point + start * length * i as f32 / (self.points - 1) as f32)
                        .collect()
                }
                None => vec![Vec3::ZERO; self.points],
            })
            .collect()
    }

    fn frames(&self, coat: &Coat, mesh: &Mesh) -> Vec<Option<Frame>> {
        let roots = coat.groom.as_ref().map(|g| &g.guide_roots);
        self.guides
            .iter()
            .map(|&g| {
                let root = coat.roots.get(*roots?.get(g as usize)? as usize)?;
                frame(root, &mesh.positions, &mesh.normals, &mesh.triangles)
            })
            .collect()
    }

    /// Groom headings for simulated strand shapes: the groom's own heading plus how far each
    /// strand has swung from its rest shape, both read in the root's tangent frame.
    /// `strand(i)` is strand `i`'s points, root first.
    pub fn directions<'a>(
        &self,
        coat: &Coat,
        mesh: &Mesh,
        rest: &[Vec<Vec3>],
        strand: impl Fn(usize) -> &'a [Vec3],
    ) -> Vec<Vec2> {
        let frames = self.frames(coat, mesh);
        (0..self.len())
            .map(|i| {
                let Some(pose) = frames[i] else { return self.rest_directions[i] };
                let now = lean(pose, strand(i));
                let then = lean(pose, &rest[i]);
                let d = self.rest_directions[i] + (now - then);
                // Combing can leave a heading past 1; never shorten one the wind didn't move.
                let cap = self.rest_directions[i].length().max(1.0);
                if d.length() > cap { d * (cap / d.length()) } else { d }
            })
            .collect()
    }
}

/// A strand's lie in its root's tangent frame: heading along the surface scaled by how far
/// it leans over (0 standing up, 1 lying flat or pointing into the surface).
fn lean(pose: Frame, points: &[Vec3]) -> Vec2 {
    let (Some(first), Some(last)) = (points.first(), points.last()) else { return Vec2::ZERO };
    let Some(dir) = (*last - *first).try_normalize() else { return Vec2::ZERO };
    let up = dir.dot(pose.normal).clamp(-1.0, 1.0);
    let flat = dir - pose.normal * up;
    let lie = (1.0 - up.max(0.0)).clamp(0.0, 1.0);
    flat.try_normalize().map_or(Vec2::ZERO, |h| pose.local(h) * lie)
}

impl Coat {
    /// The coat with a groom bound if it has none (fur that was never combed), so its guides
    /// can be simulated.
    pub fn with_groom(&self, mesh: &Mesh) -> Option<Coat> {
        let mut coat = self.clone();
        if coat.groom.is_none() {
            coat.groom = coat.bind_groom(&mesh.positions, &mesh.normals, &mesh.triangles);
        }
        coat.groom.is_some().then_some(coat)
    }

    /// The visible guides as strands of `points` points each (at least 3).
    pub fn guide_rig(&self, mesh: &Mesh, points: usize) -> Option<GuideRig> {
        let groom = self.groom.as_ref()?;
        let points = points.max(3);
        let mut rig = GuideRig { guides: Vec::new(), lengths: Vec::new(), rest_directions: Vec::new(), points };
        for (index, &root_index) in groom.guide_roots.iter().enumerate() {
            let root = &self.roots[root_index as usize];
            if mesh.hidden().get(root.triangle as usize).copied().unwrap_or(false) {
                continue;
            }
            if frame(root, &mesh.positions, &mesh.normals, &mesh.triangles).is_none() {
                continue;
            }
            let length = match &self.lengths {
                Some(lengths) => lengths[root_index as usize],
                None => self.settings.strand_length(root),
            };
            if length <= 0.0 {
                continue;
            }
            rig.guides.push(index as u32);
            rig.lengths.push(length);
            rig.rest_directions.push(groom.directions[index]);
        }
        Some(rig)
    }

    /// This coat with the simulated headings written into its groom.
    pub fn posed(&self, rig: &GuideRig, directions: &[Vec2]) -> Coat {
        let mut coat = self.clone();
        if let Some(groom) = coat.groom.as_mut() {
            set_directions(groom, rig, directions);
        }
        coat
    }
}

fn set_directions(groom: &mut Groom, rig: &GuideRig, directions: &[Vec2]) {
    for (&g, &d) in rig.guides.iter().zip(directions) {
        if let Some(slot) = groom.directions.get_mut(g as usize) {
            *slot = d;
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::fur::{Coat, Settings};
    use crate::primitives;
    use glam::Vec3;

    #[test]
    fn rest_strands_map_back_to_the_groom_and_a_swing_turns_the_heading() {
        let mesh = primitives::plane(12, 2.0);
        let mut coat = Coat::generate(&mesh.to_data(), Settings::for_span(2.0)).with_groom(&mesh).unwrap();
        assert!(coat.comb(&mesh, -Vec3::X * 0.5, Vec3::X * 0.5, Vec3::Y, 0.6, 1.0));
        let rig = coat.guide_rig(&mesh, 6).unwrap();
        assert!(!rig.is_empty());
        let rest = rig.rest_strands(&coat, &mesh);
        assert!(rest.iter().all(|s| s.len() == 6));
        // Unmoved strands give back the groom exactly.
        let same = rig.directions(&coat, &mesh, &rest, |i| &rest[i]);
        assert_eq!(same, rig.rest_directions);
        // Blow every strand over toward +z: headings turn that way.
        let blown: Vec<Vec<Vec3>> = rest
            .iter()
            .zip(&rig.lengths)
            .map(|(s, &l)| (0..6).map(|i| s[0] + Vec3::new(0.0, 0.2, 1.0).normalize() * l * i as f32 / 5.0).collect())
            .collect();
        let before = coat.groom.clone();
        let windy = rig.directions(&coat, &mesh, &rest, |i| &blown[i]);
        let posed = coat.posed(&rig, &windy);
        let groom = posed.groom.as_ref().unwrap();
        let mut toward = 0;
        for &g in &rig.guides {
            let heading = posed.guide_heading(&mesh, groom, g as usize);
            toward += usize::from(heading.z > 0.3);
        }
        assert!(toward * 10 >= rig.len() * 9, "{toward} of {} lean downwind", rig.len());
        assert!(windy.iter().zip(&rig.rest_directions).all(|(d, r)| d.length() <= r.length().max(1.0) + 1e-5));
        assert_eq!(coat.groom, before, "posing makes a copy");
    }
}
