//! Projection Remesh and Boolean Projection timings on a ~200k-triangle
//! sculpt-like mesh (a bumpy sphere with ridges).
//!
//! `cargo run --release -p oxy-topo --example tessera_timing`
use glam::Vec3;
use oxy_mesh::{Mesh, primitives};
use oxy_topo::tessera::{
    BoolOp, BooleanProjectionSettings, ProjectionRemeshSettings, boolean_projection_with, no_progress,
    projection_remesh_with,
};
use std::time::Instant;

/// A UV sphere with ~`2 * seg * rings` triangles, bumps and a few sharp ridges.
fn bumpy(seg: u32, rings: u32, at: Vec3) -> Mesh {
    let mut d = primitives::uv_sphere(seg, rings, 1.0).to_data();
    for p in &mut d.positions {
        let n = p.normalize_or_zero();
        let bump = 0.04 * (7.0 * n.x).sin() * (5.0 * n.y).cos() + 0.06 * (1.0 - (6.0 * n.z).sin().abs()).powi(8);
        *p = n * (1.0 + bump) + at;
    }
    Mesh::from_data(d)
}

fn main() {
    let src = bumpy(320, 316, Vec3::ZERO);
    println!(
        "input: {} triangles, {} vertices, {} threads",
        src.triangle_count(),
        src.vertex_count(),
        rayon::current_num_threads()
    );
    for res in [1.0f32, 0.25, 2.0] {
        let s = ProjectionRemeshSettings { resolution: res, ..Default::default() };
        let t = Instant::now();
        let (out, r) = projection_remesh_with(&src, &s, &no_progress).expect("remesh");
        let secs = t.elapsed().as_secs_f32();
        println!(
            "projection remesh x{res}: {:.2} s -> {} triangles, {} quads + {} tris ({:.1}% quads), max dev {:.3}% of diag, mode {:?}",
            secs,
            out.triangle_count(),
            r.output_quads,
            r.output_triangles,
            r.quad_ratio * 100.0,
            r.max_deviation * 100.0,
            r.mode
        );
        let stages: Vec<String> = r.stages.iter().map(|(n, s)| format!("{n} {s:.2}")).collect();
        println!("  stages (s): {}", stages.join(", "));
    }
    let a = bumpy(224, 224, Vec3::ZERO);
    let b = bumpy(224, 224, Vec3::new(0.9, 0.3, 0.0));
    for (res, retess) in [(160u32, false), (160, true)] {
        let s = BooleanProjectionSettings { voxel_resolution: res, retessellate: retess, ..Default::default() };
        let t = Instant::now();
        let (out, r) = boolean_projection_with(&a, &b, BoolOp::Union, &s, &no_progress).expect("boolean");
        println!(
            "boolean projection union {}+{} tris @ {res} voxels, retessellate {retess}: {:.2} s -> {} triangles; {} seam vertices",
            a.triangle_count(),
            b.triangle_count(),
            t.elapsed().as_secs_f32(),
            out.triangle_count(),
            r.seam_vertices
        );
        let stages: Vec<String> = r.stages.iter().map(|(n, s)| format!("{n} {s:.2}")).collect();
        println!("  stages (s): {}", stages.join(", "));
    }
}
