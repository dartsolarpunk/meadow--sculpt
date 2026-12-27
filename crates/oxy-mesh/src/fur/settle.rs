//! Let gravity settle a groomed coat: each guide becomes a hanging strand, simulated with the
//! XPBD strand solver ported from the Tessera Projection add-on (`meadow-sim`), colliding with
//! the host surface. Where each strand comes to rest sets its guide's heading and lie.

use super::{Coat, Frame, frame};
use crate::Mesh;
use glam::{Vec2, Vec3};
use meadow_sim::{Collider, Hair, HairParams};

/// Points per simulated guide strand.
const STRAND_POINTS: usize = 8;
/// The solver works in metres; fur is scaled so a strand of the coat's base length is this long.
const SIM_STRAND: f32 = 0.03;

impl Coat {
    /// Simulate every visible guide under `gravity` (a world direction; its length is ignored)
    /// and write the rested shapes back as the groom. `strength` in `0..=1` is how far gravity
    /// wins over the current groom: 0 keeps it, 1 lets long fur hang freely.
    /// Returns how many guides were settled, or `None` without a groom.
    pub fn settle_with_gravity(&mut self, mesh: &Mesh, gravity: Vec3, strength: f32) -> Option<usize> {
        let groom = self.groom.as_ref()?;
        let down = gravity.try_normalize()?;
        let strength = strength.clamp(0.0, 1.0);
        let scale = SIM_STRAND / self.settings.length.max(1e-9);
        let mut frames: Vec<(usize, Frame)> = Vec::new();
        let mut strands = Vec::new();
        for (index, &root_index) in groom.guide_roots.iter().enumerate() {
            let root = &self.roots[root_index as usize];
            if mesh.hidden().get(root.triangle as usize).copied().unwrap_or(false) {
                continue;
            }
            let Some(pose) = frame(root, &mesh.positions, &mesh.normals, &mesh.triangles) else { continue };
            let length = match &self.lengths {
                Some(lengths) => lengths[root_index as usize],
                None => self.settings.strand_length(root),
            } * scale;
            // Start from the current groom so combed fur keeps its flow as it settles.
            let heading = pose.world(groom.directions[index]);
            let lie = heading.length().min(1.0);
            let start = (pose.normal * (1.0 - lie) + heading).try_normalize().unwrap_or(pose.normal);
            let base = pose.point * scale + pose.normal * (SIM_STRAND * 0.02);
            strands.push(
                (0..STRAND_POINTS)
                    .map(|i| base + start * length * i as f32 / (STRAND_POINTS - 1) as f32)
                    .collect::<Vec<_>>(),
            );
            frames.push((index, pose));
        }
        if strands.is_empty() {
            return Some(0);
        }
        let params = HairParams {
            gravity: down * 9.81,
            // A stiff groom holds; a weak one lets gravity pull it down.
            rest_shape: 0.4 * (1.0 - strength) + 0.004,
            rest_shape_root: 1.0,
            rest_shape_tip: 0.15,
            bend_compliance: 2e-4 + strength * 2e-2,
            collision_radius: SIM_STRAND * 0.03,
            wind_drag: 0.0,
            ..HairParams::default()
        };
        let mut hair = Hair::new(&strands, params);
        let scaled: Vec<Vec3> = mesh.positions.iter().map(|p| *p * scale).collect();
        hair.add_collider(Collider::new(&scaled, &mesh.triangles, SIM_STRAND * 0.5));
        hair.settle(1.0 / 60.0, 240, SIM_STRAND * 1e-4);

        let groom = self.groom.as_mut()?;
        for (strand, (index, pose)) in frames.iter().enumerate() {
            let points = hair.strand(strand);
            let shape = points[points.len() - 1] - points[0];
            let Some(dir) = shape.try_normalize() else { continue };
            let up = dir.dot(pose.normal).clamp(-1.0, 1.0);
            let flat = dir - pose.normal * up;
            let lie = (1.0 - up.max(0.0)).clamp(0.0, 1.0);
            groom.directions[*index] = match flat.try_normalize() {
                Some(heading) => pose.local(heading) * lie,
                None => Vec2::ZERO,
            };
        }
        Some(frames.len())
    }
}

#[cfg(test)]
mod tests {
    use crate::fur::{Coat, Settings};
    use crate::{Mesh, MeshData};
    use glam::Vec3;

    /// A vertical wall facing +z: fur grown on it should hang down (-y) once settled.
    #[test]
    fn fur_on_a_wall_hangs_down() {
        let n = 12;
        let mut positions = Vec::new();
        for j in 0..n {
            for i in 0..n {
                positions.push(Vec3::new(i as f32 / (n - 1) as f32 - 0.5, j as f32 / (n - 1) as f32 - 0.5, 0.0));
            }
        }
        let mut triangles = Vec::new();
        for j in 0..n - 1 {
            for i in 0..n - 1 {
                let a = (j * n + i) as u32;
                triangles.push([a, a + 1, a + n as u32]);
                triangles.push([a + 1, a + n as u32 + 1, a + n as u32]);
            }
        }
        let mesh = Mesh::from_data(MeshData { positions, triangles, ..Default::default() });
        let mut settings = Settings::for_span(1.0);
        settings.length = 0.1;
        let mut coat = Coat::generate(&mesh.to_data(), settings);
        coat.groom = coat.bind_groom(&mesh.positions, &mesh.normals, &mesh.triangles);
        assert!(coat.groom.is_some());
        let settled = coat.settle_with_gravity(&mesh, Vec3::NEG_Y, 1.0).unwrap();
        assert!(settled > 0);
        let groom = coat.groom.as_ref().unwrap();
        // Every settled guide now lies along the wall pointing down.
        let mut down = 0;
        for index in 0..groom.guide_roots.len() {
            let heading = coat.guide_heading(&mesh, groom, index);
            if heading.length() > 0.2 && heading.normalize().y < -0.7 {
                down += 1;
            }
        }
        assert!(down * 10 >= groom.guide_roots.len() * 8, "{down} of {} hang down", groom.guide_roots.len());
    }

    #[test]
    fn zero_strength_keeps_short_fur_standing() {
        let p = vec![
            Vec3::new(-1.0, 0.0, -1.0),
            Vec3::new(1.0, 0.0, -1.0),
            Vec3::new(1.0, 0.0, 1.0),
            Vec3::new(-1.0, 0.0, 1.0),
        ];
        let mesh =
            Mesh::from_data(MeshData { positions: p, triangles: vec![[0, 2, 1], [0, 3, 2]], ..Default::default() });
        // Fur on a floor facing up with gravity down: settling shouldn't flatten it.
        let mut coat = Coat::generate(&mesh.to_data(), Settings::for_span(2.0));
        coat.groom = coat.bind_groom(&mesh.positions, &mesh.normals, &mesh.triangles);
        coat.settle_with_gravity(&mesh, Vec3::NEG_Y, 0.0).unwrap();
        let groom = coat.groom.as_ref().unwrap();
        assert!(
            groom.directions.iter().all(|d| d.length() < 0.3),
            "{:?}",
            &groom.directions[..groom.directions.len().min(5)]
        );
    }
}
