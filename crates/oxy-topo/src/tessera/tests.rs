//! Tests of Projection Remesh and Boolean Projection on shapes with known
//! answers.

use super::boolean::{is_closed_manifold, signed_volume};
use super::*;
use glam::Vec3;
use oxy_mesh::{Mesh, MeshData, primitives};

fn volume(m: &Mesh) -> f64 {
    signed_volume(&m.positions, &m.triangles)
}

fn watertight(m: &Mesh) -> bool {
    is_closed_manifold(&m.positions, &m.triangles)
}

fn moved(m: Mesh, by: Vec3) -> Mesh {
    let mut d = m.to_data();
    d.positions.iter_mut().for_each(|p| *p += by);
    Mesh::from_data(d)
}

/// Share of triangles whose smallest angle is under `deg`.
fn sliver_share(m: &Mesh, deg: f32) -> f32 {
    let bad = m
        .triangles
        .iter()
        .filter(|t| {
            let [a, b, c] = t.map(|i| m.positions[i as usize]);
            let ang = |p: Vec3, q: Vec3, r: Vec3| (q - p).angle_between(r - p).to_degrees();
            ang(a, b, c).min(ang(b, c, a)).min(ang(c, a, b)) < deg
        })
        .count();
    bad as f32 / m.triangle_count().max(1) as f32
}

fn rel(a: f64, b: f64) -> f64 {
    (a - b).abs() / b.abs()
}

#[test]
fn sphere_pairs_into_quads_watertight_and_keeps_its_volume() {
    let src = primitives::icosphere(4, 1.0);
    let (out, r) = projection_remesh_with(&src, &ProjectionRemeshSettings::default(), &no_progress).unwrap();
    assert!(watertight(&out), "{r:?}");
    assert_eq!(r.mode, RemeshMode::Pair);
    assert!(r.quad_ratio > 0.85, "{r:?}");
    assert_eq!(out.quad_count(), r.output_quads, "the mesh knows its quads");
    assert!(rel(volume(&out), volume(&src)) < 0.01, "{} vs {}", volume(&out), volume(&src));
    assert!(r.max_deviation < 0.01, "{r:?}");
    assert!(sliver_share(&out, 15.0) < 0.05, "{}", sliver_share(&out, 15.0));
    // Every vertex is on the source sphere's surface (within its flat faces).
    for p in &out.positions {
        assert!((p.length() - 1.0).abs() < 0.01, "{p}");
    }
}

#[test]
fn cube_stays_a_cube_with_sharp_edges() {
    let src = primitives::cube(8, 2.0);
    let (out, r) = projection_remesh_with(&src, &ProjectionRemeshSettings::default(), &no_progress).unwrap();
    assert!(watertight(&out));
    assert_eq!(r.output_triangles, 0, "{r:?}");
    assert!(rel(volume(&out), 8.0) < 1e-3, "{}", volume(&out));
    let b = out.bounds();
    assert!((b.min + Vec3::ONE).abs().max_element() < 1e-4 && (b.max - Vec3::ONE).abs().max_element() < 1e-4);
    assert!(r.max_deviation < 1e-4, "{r:?}");
}

#[test]
fn higher_resolution_adds_whole_levels_and_stays_on_the_surface() {
    let src = primitives::icosphere(3, 1.0);
    let s = ProjectionRemeshSettings { resolution: 4.0, ..Default::default() };
    let (out, r) = projection_remesh_with(&src, &s, &no_progress).unwrap();
    assert_eq!(r.mode, RemeshMode::Refine { levels: 1, working_triangles: None });
    assert_eq!(r.output_triangles, 0, "a subdivision level leaves only quads");
    let target = 4.0 * src.triangle_count() as f32 / 2.0;
    let got = r.output_quads as f32;
    assert!(got / target > 0.75 && got / target < 1.5, "{got} for {target}");
    assert!(watertight(&out));
    assert!(rel(volume(&out), volume(&src)) < 0.01);
    assert!(sliver_share(&out, 15.0) < 0.05);
}

#[test]
fn in_between_resolutions_land_near_their_target_in_quads() {
    let src = primitives::icosphere(4, 1.0);
    for res in [2.0f32, 0.5] {
        let s = ProjectionRemeshSettings { resolution: res, all_quads: true, ..Default::default() };
        let (out, r) = projection_remesh_with(&src, &s, &no_progress).unwrap();
        let target = res * src.triangle_count() as f32 / 2.0;
        let got = r.output_quads as f32;
        assert_eq!(r.output_triangles, 0, "{r:?}");
        assert!(got / target > 0.75 && got / target < 1.35, "x{res}: {got} for {target} ({r:?})");
        assert!(watertight(&out));
        assert!(rel(volume(&out), volume(&src)) < 0.02, "x{res}");
    }
}

#[test]
fn lower_resolution_reduces_and_keeps_the_shape() {
    let src = primitives::icosphere(5, 1.0);
    let s = ProjectionRemeshSettings { resolution: 0.25, ..Default::default() };
    let (out, r) = projection_remesh_with(&src, &s, &no_progress).unwrap();
    assert!(matches!(r.mode, RemeshMode::Reduce { .. }), "{r:?}");
    let target = 0.25 * src.triangle_count() as f32 / 2.0;
    let faces = (r.output_quads + r.output_triangles) as f32;
    assert!(faces / target > 0.6 && faces / target < 1.4, "{faces} for {target}");
    assert!(watertight(&out), "{r:?}");
    assert!(rel(volume(&out), volume(&src)) < 0.02, "{} vs {}", volume(&out), volume(&src));
    assert!(r.max_deviation < 0.02, "{r:?}");
}

#[test]
fn an_inside_out_mesh_comes_back_facing_outward() {
    let src = primitives::icosphere(3, 1.0);
    let mut d = src.to_data();
    d.triangles.iter_mut().for_each(|t| t.swap(1, 2));
    let flipped = Mesh::from_data(d);
    assert!(volume(&flipped) < 0.0);
    let (out, r) = projection_remesh_with(&flipped, &ProjectionRemeshSettings::default(), &no_progress).unwrap();
    assert!(volume(&out) > 0.0, "{:?}", r.orientation);
    assert_eq!(r.orientation.flipped, src.triangle_count());
}

#[test]
fn symmetrize_mirrors_a_lopsided_shape() {
    let src = primitives::icosphere(4, 1.0);
    let mut d = src.to_data();
    for p in &mut d.positions {
        p.x *= 1.5;
        if p.x < 0.0 {
            p.x *= 1.04;
        }
    }
    let src = Mesh::from_data(d);
    let s = ProjectionRemeshSettings {
        symmetry: SymmetryMode::X,
        symmetrize_side: SymmetrySide::Positive,
        ..Default::default()
    };
    let (out, r) = projection_remesh_with(&src, &s, &no_progress).unwrap();
    assert!(r.symmetrized, "{r:?}");
    // Symmetric about the plane found (normal X, its offset searched).
    let plane = r.mirror_plane.unwrap();
    assert!(plane.normal.x.abs() > 0.999, "{plane:?}");
    let b = out.bounds();
    assert!((b.min.x + b.max.x - 2.0 * plane.point.x).abs() < 0.01, "{b:?} {plane:?}");
    let before = src.bounds();
    assert!((before.min.x - b.min.x).abs() > 0.01, "the untrusted side moved: {before:?} {b:?}");
}

#[test]
fn a_cancelled_remesh_stops() {
    let src = primitives::icosphere(3, 1.0);
    let stop = |f: f32, _: &str| f < 0.2;
    assert_eq!(
        projection_remesh_with(&src, &ProjectionRemeshSettings::default(), &stop).err(),
        Some(TesseraError::Cancelled)
    );
}

#[test]
fn a_huge_result_is_refused() {
    let src = primitives::icosphere(3, 1.0);
    let s = ProjectionRemeshSettings { resolution: 12.0, max_output_triangles: 10_000, ..Default::default() };
    assert!(matches!(projection_remesh(&src, &s), Err(TesseraError::TooLarge { .. })));
}

#[test]
fn paint_and_groups_follow_the_projection() {
    let src = primitives::icosphere(3, 1.0);
    let mut d = src.to_data();
    d.color = d.positions.iter().map(|p| if p.x > 0.0 { Vec3::new(1.0, 0.0, 0.0) } else { Vec3::ONE }).collect();
    let src = Mesh::from_data(d);
    let out = projection_remesh(&src, &ProjectionRemeshSettings::default()).unwrap();
    for (p, c) in out.positions.iter().zip(&out.color) {
        if p.x > 0.2 {
            assert!(c.y < 0.5, "red side stays red: {p} {c}");
        }
    }
}

// ---- Boolean Projection ----

fn bool_settings(retessellate: bool) -> BooleanProjectionSettings {
    BooleanProjectionSettings { voxel_resolution: 64, retessellate, ..Default::default() }
}

#[test]
fn overlapping_cubes_have_exact_volumes() {
    let a = primitives::cube(4, 2.0);
    let b = moved(primitives::cube(4, 2.0), Vec3::new(1.0, 0.0, 0.0));
    for (op, want) in [(BoolOp::Union, 12.0), (BoolOp::Intersection, 4.0), (BoolOp::Difference, 4.0)] {
        let (out, r) = boolean_projection_with(&a, &b, op, &bool_settings(false), &no_progress).unwrap();
        assert!(r.overlap && (r.overlap_volume - 4.0).abs() < 0.3, "{op:?} {r:?}");
        assert!(watertight(&out), "{op:?} {r:?}");
        let v = volume(&out);
        assert!(rel(v, want) < 0.01, "{op:?}: volume {v} want {want} ({r:?})");
        // The plain voxel result is further off: the projection is what makes it exact.
        let plain = crate::boolean_mesh(&a, &b, op.into(), Some(r.voxel_size), 0.0).unwrap();
        assert!(rel(v, want) < rel(volume(&plain), want), "{op:?}: {v} vs voxel {}", volume(&plain));
    }
}

#[test]
fn overlapping_cubes_retessellated_stay_watertight_and_exact() {
    let a = primitives::cube(4, 2.0);
    let b = moved(primitives::cube(4, 2.0), Vec3::new(1.0, 0.5, 0.25));
    let (out, r) = boolean_projection_with(&a, &b, BoolOp::Union, &bool_settings(true), &no_progress).unwrap();
    let want = 8.0 + 8.0 - 1.0 * 1.5 * 1.75;
    assert!(watertight(&out), "{r:?}");
    assert!(rel(volume(&out), want) < 0.01, "{} vs {want}", volume(&out));
    let rr = r.remesh.as_ref().unwrap();
    assert!(rr.quad_ratio > 0.8, "{rr:?}");
}

#[test]
fn overlapping_spheres_union_matches_the_lens_formula() {
    let a = primitives::icosphere(5, 1.0);
    let b = moved(primitives::icosphere(5, 1.0), Vec3::new(1.0, 0.0, 0.0));
    let sphere = volume(&a);
    // Lens of two unit spheres one radius apart: pi (4r + d)(2r - d)^2 / 12.
    let lens = std::f64::consts::PI * 5.0 / 12.0 * sphere / (4.0 / 3.0 * std::f64::consts::PI);
    let s = BooleanProjectionSettings { voxel_resolution: 96, retessellate: true, ..Default::default() };
    let (u, r) = boolean_projection_with(&a, &b, BoolOp::Union, &s, &no_progress).unwrap();
    assert!(watertight(&u), "{r:?}");
    assert!(rel(volume(&u), 2.0 * sphere - lens) < 0.01, "union {} want {}", volume(&u), 2.0 * sphere - lens);
    assert!(r.seam_vertices > 0, "{r:?}");
    let (i, _) = boolean_projection_with(&a, &b, BoolOp::Intersection, &s, &no_progress).unwrap();
    assert!(watertight(&i));
    assert!(rel(volume(&i), lens) < 0.02, "lens {} want {lens}", volume(&i));
    assert!(sliver_share(&u, 10.0) < 0.05, "{}", sliver_share(&u, 10.0));
}

#[test]
fn seam_vertices_lie_on_both_spheres() {
    let a = primitives::icosphere(5, 1.0);
    let b = moved(primitives::icosphere(5, 1.0), Vec3::new(1.0, 0.0, 0.0));
    let (out, r) = boolean_projection_with(&a, &b, BoolOp::Union, &bool_settings(false), &no_progress).unwrap();
    assert!(r.seam_vertices > 10, "{r:?}");
    // The seam circle is x = 0.5, radius sqrt(3)/2; every vertex is on one sphere or the other.
    for p in &out.positions {
        let da = (p.length() - 1.0).abs();
        let db = ((*p - Vec3::X).length() - 1.0).abs();
        assert!(da.min(db) < 0.01, "{p}");
    }
}

#[test]
fn disjoint_pieces_combine_exactly() {
    let a = primitives::icosphere(2, 1.0);
    let b = moved(primitives::icosphere(2, 1.0), Vec3::new(5.0, 0.0, 0.0));
    let (u, r) = boolean_projection_with(&a, &b, BoolOp::Union, &bool_settings(false), &no_progress).unwrap();
    assert!(!r.overlap);
    assert_eq!(u.triangle_count(), a.triangle_count() + b.triangle_count());
    assert!(rel(volume(&u), volume(&a) + volume(&b)) < 1e-6);
    let d = boolean_projection(&a, &b, BoolOp::Difference, &bool_settings(false)).unwrap();
    assert_eq!(d.triangle_count(), a.triangle_count());
    assert_eq!(
        boolean_projection(&a, &b, BoolOp::Intersection, &bool_settings(false)).err(),
        Some(TesseraError::Empty)
    );
}

#[test]
fn an_open_operand_is_reported() {
    let a = primitives::icosphere(2, 1.0);
    let mut d = a.to_data();
    d.triangles.truncate(d.triangles.len() - 4);
    let open = Mesh::from_data(MeshData { positions: d.positions, triangles: d.triangles, ..Default::default() });
    let b = moved(primitives::icosphere(2, 1.0), Vec3::new(0.8, 0.0, 0.0));
    let (_, r) = boolean_projection_with(&open, &b, BoolOp::Union, &bool_settings(false), &no_progress).unwrap();
    assert_eq!(r.operands_closed, [false, true]);
}
