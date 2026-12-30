//! Triangle to quad pairing: neighbouring triangles whose shared edge is
//! flat enough and whose quad would be well shaped are joined.
//!
//! Ported from Tessera Projection by its author; licensed for Meadow
//! Sculpt under LICENSE-MEADOW (`arc_flow/core/retopo_fast.py`,
//! `pair_triangles`): mutual-best matching rounds with a Karp-Sipser style
//! penalty for triangles with many options, then augmenting rounds that
//! re-pair a matched neighbour so a stranded triangle can join. The add-on's
//! accurate path used Blender's own "join triangles" operator, which was not
//! consulted or ported; this matching is used for every input here.

use super::analysis::{Edges, NONE};
use glam::Vec3;

/// A polygon mesh of quads and leftover triangles.
#[derive(Debug, Clone, Default)]
pub struct PolyMesh {
    pub positions: Vec<Vec3>,
    /// Quads, counter-clockwise seen from outside.
    pub quads: Vec<[u32; 4]>,
    pub tris: Vec<[u32; 3]>,
}

impl PolyMesh {
    pub fn face_count(&self) -> usize {
        self.quads.len() + self.tris.len()
    }

    /// Unique polygon edges (quad diagonals are not edges) as `[low, high]`.
    pub fn edges(&self) -> Vec<[u32; 2]> {
        let mut e: Vec<[u32; 2]> = Vec::with_capacity(2 * self.quads.len() + 2 * self.tris.len());
        let mut push = |a: u32, b: u32| e.push([a.min(b), a.max(b)]);
        for q in &self.quads {
            for i in 0..4 {
                push(q[i], q[(i + 1) % 4]);
            }
        }
        for t in &self.tris {
            for i in 0..3 {
                push(t[i], t[(i + 1) % 3]);
            }
        }
        e.sort_unstable();
        e.dedup();
        e
    }
}

/// Options of [`pair_triangles`].
pub struct PairOptions {
    /// Largest dihedral angle across the shared edge (radians).
    pub join_angle: f32,
    /// Largest deviation of a quad corner from 90 degrees (radians).
    pub shape_angle: f32,
    pub rounds: usize,
}

/// Join triangles into quads. `dihedral` and `protect` (edges never
/// crossed, e.g. sharp edges) are per entry of `edges`.
pub fn pair_triangles(
    positions: &[Vec3],
    triangles: &[[u32; 3]],
    edges: &Edges,
    dihedral: &[f32],
    protect: &[bool],
    opts: &PairOptions,
) -> PolyMesh {
    let nf = triangles.len();
    // Candidate edges: (edge, quad corners b c a d, score).
    struct Cand {
        fa: u32,
        fb: u32,
        quad: [u32; 4],
        score: f32,
    }
    let mut cands: Vec<Cand> = Vec::new();
    let corner = |l: u32, k: u32| -> u32 {
        let t = l / 3;
        triangles[t as usize][((l % 3 + k) % 3) as usize]
    };
    for e in 0..edges.len() {
        if edges.count[e] != 2 || dihedral[e] >= opts.join_angle || protect[e] {
            continue;
        }
        let [la, lb] = edges.loops[e];
        let (fa, fb) = (la / 3, lb / 3);
        if fa == fb || corner(la, 0) == corner(lb, 0) {
            continue; // not consistently oriented
        }
        let a = corner(la, 0);
        let b = corner(la, 1);
        let c = corner(la, 2);
        let d = corner(lb, 2);
        if d == c {
            continue;
        }
        let quad = [b, c, a, d];
        let q = quad.map(|i| positions[i as usize]);
        let mut dev = 0.0f32;
        for i in 0..4 {
            let p = q[(i + 3) % 4] - q[i];
            let n = q[(i + 1) % 4] - q[i];
            let cos = p.dot(n) / (p.length() * n.length()).max(1e-30);
            dev = dev.max((cos.clamp(-1.0, 1.0).acos() - std::f32::consts::FRAC_PI_2).abs());
        }
        if dev > opts.shape_angle {
            continue;
        }
        let score = 1.0 - dev / std::f32::consts::FRAC_PI_2 - cands.len() as f32 * 1e-12;
        cands.push(Cand { fa, fb, quad, score });
    }
    let mut partner = vec![NONE; nf]; // candidate index each face is paired by
    let mut per_face: Vec<[u32; 3]> = vec![[NONE; 3]; nf];
    for (i, c) in cands.iter().enumerate() {
        for f in [c.fa, c.fb] {
            if let Some(slot) = per_face[f as usize].iter_mut().find(|s| **s == NONE) {
                *slot = i as u32;
            }
        }
    }
    let other = |c: &Cand, f: u32| if c.fa == f { c.fb } else { c.fa };
    // Mutual-best rounds.
    let mut deg = vec![0u32; nf];
    let mut best = vec![f32::NEG_INFINITY; nf];
    for _ in 0..opts.rounds {
        deg.iter_mut().for_each(|d| *d = 0);
        let live: Vec<usize> = (0..cands.len())
            .filter(|&i| partner[cands[i].fa as usize] == NONE && partner[cands[i].fb as usize] == NONE)
            .collect();
        if live.is_empty() {
            break;
        }
        for &i in &live {
            deg[cands[i].fa as usize] += 1;
            deg[cands[i].fb as usize] += 1;
        }
        let sc = |i: usize| {
            let c = &cands[i];
            c.score - 0.5 * (deg[c.fa as usize].min(6) + deg[c.fb as usize].min(6)) as f32
        };
        best.iter_mut().for_each(|b| *b = f32::NEG_INFINITY);
        for &i in &live {
            let s = sc(i);
            for f in [cands[i].fa, cands[i].fb] {
                best[f as usize] = best[f as usize].max(s);
            }
        }
        let mut mutual: Vec<(f32, usize)> = live
            .iter()
            .filter_map(|&i| {
                let s = sc(i);
                (s >= best[cands[i].fa as usize] && s >= best[cands[i].fb as usize]).then_some((s, i))
            })
            .collect();
        if mutual.is_empty() {
            break;
        }
        mutual.sort_by(|x, y| y.0.total_cmp(&x.0));
        for (_, i) in mutual {
            let c = &cands[i];
            if partner[c.fa as usize] == NONE && partner[c.fb as usize] == NONE {
                partner[c.fa as usize] = i as u32;
                partner[c.fb as usize] = i as u32;
            }
        }
    }
    // Augmenting rounds: an unmatched triangle f next to a matched g (whose
    // partner is w) takes g, and w re-pairs with another unmatched x.
    for _ in 0..16 {
        let mut changed = false;
        for f in 0..nf as u32 {
            if partner[f as usize] != NONE {
                continue;
            }
            'edges: for &e1 in &per_face[f as usize] {
                if e1 == NONE {
                    continue;
                }
                let g = other(&cands[e1 as usize], f);
                let pe = partner[g as usize];
                if pe == NONE {
                    // Both free (left over by the rounds): just pair them.
                    partner[f as usize] = e1;
                    partner[g as usize] = e1;
                    changed = true;
                    break;
                }
                let w = other(&cands[pe as usize], g);
                for &e2 in &per_face[w as usize] {
                    if e2 == NONE || e2 == pe {
                        continue;
                    }
                    let x = other(&cands[e2 as usize], w);
                    if x != f && partner[x as usize] == NONE {
                        partner[f as usize] = e1;
                        partner[g as usize] = e1;
                        partner[w as usize] = e2;
                        partner[x as usize] = e2;
                        changed = true;
                        break 'edges;
                    }
                }
            }
        }
        if !changed {
            break;
        }
    }
    let mut out = PolyMesh { positions: positions.to_vec(), ..Default::default() };
    for f in 0..nf {
        let p = partner[f];
        if p == NONE {
            out.tris.push(triangles[f]);
        } else if cands[p as usize].fa == f as u32 {
            out.quads.push(cands[p as usize].quad);
        }
    }
    out
}

/// One level of simple subdivision: every n-gon becomes n quads (corner,
/// edge midpoint, face centre, edge midpoint). `sharp` edges are passed
/// on to their two halves, which are returned with the new mesh.
pub fn simple_split(
    m: &PolyMesh,
    sharp: &std::collections::HashSet<[u32; 2]>,
) -> (PolyMesh, std::collections::HashSet<[u32; 2]>) {
    use std::collections::HashMap;
    let mut positions = m.positions.clone();
    let mut mids: HashMap<[u32; 2], u32> = HashMap::new();
    let mut new_sharp = std::collections::HashSet::new();
    let mut quads = Vec::with_capacity(4 * m.quads.len() + 3 * m.tris.len());
    let mut mid = |a: u32, b: u32, positions: &mut Vec<Vec3>| -> u32 {
        let k = [a.min(b), a.max(b)];
        *mids.entry(k).or_insert_with(|| {
            positions.push((positions[a as usize] + positions[b as usize]) * 0.5);
            (positions.len() - 1) as u32
        })
    };
    let faces = m.quads.iter().map(|q| q.as_slice()).chain(m.tris.iter().map(|t| t.as_slice()));
    for f in faces {
        let n = f.len();
        let c = f.iter().map(|&v| m.positions[v as usize]).sum::<Vec3>() / n as f32;
        positions.push(c);
        let ci = (positions.len() - 1) as u32;
        let ms: Vec<u32> = (0..n).map(|i| mid(f[i], f[(i + 1) % n], &mut positions)).collect();
        for i in 0..n {
            let prev = ms[(i + n - 1) % n];
            quads.push([f[i], ms[i], ci, prev]);
            let k = [f[i].min(f[(i + 1) % n]), f[i].max(f[(i + 1) % n])];
            if sharp.contains(&k) {
                new_sharp.insert([f[i].min(ms[i]), f[i].max(ms[i])]);
                let nb = f[(i + 1) % n];
                new_sharp.insert([nb.min(ms[i]), nb.max(ms[i])]);
            }
        }
    }
    (PolyMesh { positions, quads, tris: Vec::new() }, new_sharp)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tessera::analysis::{edge_dihedral, face_geometry};
    use oxy_mesh::primitives;

    fn pair(m: &oxy_mesh::Mesh) -> PolyMesh {
        let e = Edges::new(&m.triangles);
        let (n, _, _) = face_geometry(&m.positions, &m.triangles);
        let d = edge_dihedral(&n, &e);
        let protect = vec![false; e.len()];
        pair_triangles(
            &m.positions,
            &m.triangles,
            &e,
            &d,
            &protect,
            &PairOptions { join_angle: 40f32.to_radians(), shape_angle: 60f32.to_radians(), rounds: 10 },
        )
    }

    #[test]
    fn a_triangulated_grid_pairs_completely() {
        let m = primitives::cube(8, 2.0);
        let p = pair(&m);
        assert_eq!(p.tris.len(), 0, "every face of a cube grid pairs");
        assert_eq!(p.quads.len(), m.triangle_count() / 2);
    }

    #[test]
    fn pairing_keeps_orientation() {
        let m = primitives::icosphere(3, 1.0);
        let p = pair(&m);
        assert!(p.quads.len() * 2 > m.triangle_count() * 8 / 10, "{} quads of {}", p.quads.len(), m.triangle_count());
        for q in &p.quads {
            let [a, b, c, d] = q.map(|i| p.positions[i as usize]);
            let n = (c - a).cross(d - b);
            assert!(n.dot((a + b + c + d) * 0.25) > 0.0, "quad faces outward");
        }
    }

    #[test]
    fn split_makes_pure_quads() {
        let m = primitives::icosphere(1, 1.0);
        let p = pair(&m);
        let (s, _) = simple_split(&p, &Default::default());
        assert!(s.tris.is_empty());
        assert_eq!(s.quads.len(), 4 * p.quads.len() + 3 * p.tris.len());
    }
}
