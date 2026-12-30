//! Drapes the cases people try first and says how long a frame takes and whether anything went
//! through: `cargo run --release -p meadow-sim --example drape_cases [case] [frames] [folder]`.
//! With a folder it also writes pictures (PPM) from outside, below and cut in half.

use glam::{Mat3, Quat, Vec3};
use meadow_sim::{Cloth, Collider, Preset, Quality, contact};
use std::time::Instant;

type Shape = (Vec<Vec3>, Vec<[u32; 3]>);

fn sphere(levels: u32, r: f32) -> Shape {
    let t = (1.0 + 5f32.sqrt()) / 2.0;
    let mut p: Vec<Vec3> = [
        (-1.0, t, 0.0),
        (1.0, t, 0.0),
        (-1.0, -t, 0.0),
        (1.0, -t, 0.0),
        (0.0, -1.0, t),
        (0.0, 1.0, t),
        (0.0, -1.0, -t),
        (0.0, 1.0, -t),
        (t, 0.0, -1.0),
        (t, 0.0, 1.0),
        (-t, 0.0, -1.0),
        (-t, 0.0, 1.0),
    ]
    .iter()
    .map(|&(x, y, z)| Vec3::new(x, y, z).normalize())
    .collect();
    let mut f: Vec<[u32; 3]> = vec![
        [0, 11, 5],
        [0, 5, 1],
        [0, 1, 7],
        [0, 7, 10],
        [0, 10, 11],
        [1, 5, 9],
        [5, 11, 4],
        [11, 10, 2],
        [10, 7, 6],
        [7, 1, 8],
        [3, 9, 4],
        [3, 4, 2],
        [3, 2, 6],
        [3, 6, 8],
        [3, 8, 9],
        [4, 9, 5],
        [2, 4, 11],
        [6, 2, 10],
        [8, 6, 7],
        [9, 8, 1],
    ];
    for _ in 0..levels {
        let mut mids = std::collections::HashMap::new();
        let mut out = Vec::new();
        for t in &f {
            let m: [u32; 3] = std::array::from_fn(|k| {
                let (a, b) = (t[k], t[(k + 1) % 3]);
                *mids.entry((a.min(b), a.max(b))).or_insert_with(|| {
                    p.push((p[a as usize] + p[b as usize]).normalize());
                    p.len() as u32 - 1
                })
            });
            out.extend([[t[0], m[0], m[2]], [t[1], m[1], m[0]], [t[2], m[2], m[1]], [m[0], m[1], m[2]]]);
        }
        f = out;
    }
    (p.iter().map(|q| *q * r).collect(), f)
}

/// A box with `n` rows of faces along its long sides.
fn slab(n: usize, size: Vec3) -> Shape {
    let mut p: Vec<Vec3> = Vec::new();
    let mut t = Vec::new();
    let mut place = std::collections::HashMap::new();
    let ny = ((n as f32 * size.y / size.x).ceil() as usize).max(1);
    for axis in 0..3 {
        for side in [-0.5f32, 0.5] {
            let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
            let count = |a: usize| if a == 1 { ny } else { n };
            let mut at = |i: usize, j: usize| {
                let mut q = Vec3::ZERO;
                q[axis] = side;
                q[u] = i as f32 / count(u) as f32 - 0.5;
                q[v] = j as f32 / count(v) as f32 - 0.5;
                *place.entry(q.to_array().map(|x| (x * 1e5).round() as i32)).or_insert_with(|| {
                    p.push(q * size);
                    p.len() as u32 - 1
                })
            };
            for i in 0..count(u) {
                for j in 0..count(v) {
                    let q = [at(i, j), at(i + 1, j), at(i + 1, j + 1), at(i, j + 1)];
                    let f = if side > 0.0 { q } else { [q[3], q[2], q[1], q[0]] };
                    t.push([f[0], f[1], f[2]]);
                    t.push([f[0], f[2], f[3]]);
                }
            }
        }
    }
    (p, t)
}

fn tube(r: f32, lo: f32, hi: f32, around: usize, up: usize) -> Shape {
    let mut p = Vec::new();
    let mut t = Vec::new();
    for j in 0..=up {
        for i in 0..around {
            let a = i as f32 / around as f32 * std::f32::consts::TAU;
            p.push(Vec3::new(a.cos() * r, lo + (hi - lo) * j as f32 / up as f32, a.sin() * r));
        }
    }
    for j in 0..up {
        for i in 0..around {
            let q = [
                j * around + i,
                j * around + (i + 1) % around,
                (j + 1) * around + (i + 1) % around,
                (j + 1) * around + i,
            ];
            let q = q.map(|v| v as u32);
            t.push([q[0], q[2], q[1]]);
            t.push([q[0], q[3], q[2]]);
        }
    }
    (p, t)
}

fn moved(s: &Shape, by: Vec3) -> Shape {
    (s.0.iter().map(|p| *p + by).collect(), s.1.clone())
}

struct Case {
    cloth: Vec<Shape>,
    bodies: Vec<(Shape, Vec<f32>)>,
    pin_to: Option<usize>,
    ground: Option<f32>,
    wind: Vec3,
    /// How the bodies move, by the time in seconds.
    motion: Option<fn(f32, Vec3) -> Vec3>,
}

fn case(name: &str) -> Case {
    let mut c = Case { cloth: vec![], bodies: vec![], pin_to: None, ground: None, wind: Vec3::ZERO, motion: None };
    match name {
        // The cube squashed to a sheet, dropped on the ball.
        "sheet" | "pins" => {
            c.cloth.push(moved(&slab(44, Vec3::new(2.4, 0.12, 2.4)), Vec3::Y * 1.3));
            let ball = sphere(5, 1.0);
            let paint = ball.0.iter().map(|p| ((p.y - 0.55) / 0.3).clamp(0.0, 1.0)).collect();
            c.bodies.push((ball, if name == "pins" { paint } else { vec![] }));
            c.pin_to = (name == "pins").then_some(0);
            c.ground = Some(-1.47);
        }
        // The ball as cloth over the squashed cube, in wind.
        "ball" | "ball-fine" => {
            c.cloth.push(moved(&sphere(if name == "ball" { 5 } else { 6 }, 1.0), Vec3::Y * 0.4));
            c.bodies.push((moved(&slab(1, Vec3::new(2.4, 0.12, 2.4)), Vec3::Y * -1.2), vec![]));
            c.ground = Some(-1.47);
            c.wind = Vec3::Z * 4.0;
        }
        // One thin sheet over a ball, as in the app's Drape demo.
        "over" => {
            c.cloth.push(meadow_sim::cloth::grid(30, 30, 2.0, 2.0, Vec3::Y * 0.8));
            c.bodies.push((sphere(3, 0.6), vec![]));
        }
        // Two sheets and a third object.
        "two" => {
            c.cloth.push(moved(&slab(30, Vec3::new(2.0, 0.08, 2.0)), Vec3::Y * 1.2));
            c.cloth.push(moved(&slab(30, Vec3::new(1.6, 0.08, 1.6)), Vec3::new(0.2, 1.5, 0.1)));
            c.bodies.push((sphere(5, 0.8), vec![]));
            c.bodies.push((moved(&slab(1, Vec3::splat(0.6)), Vec3::new(0.9, -0.3, 0.6)), vec![]));
            c.ground = Some(-0.9);
        }
        // A belt and a skirt on a body that sways and turns.
        "belt" => {
            let skin = tube(0.5, -1.4, 1.0, 64, 70);
            let paint = skin
                .0
                .iter()
                .map(|p| (1.0 - (p.y - 0.42).abs() / 0.16).clamp(0.0, 1.0) * 1.6)
                .map(|w| w.min(1.0))
                .collect();
            c.cloth.push(tube(0.56, 0.36, 0.48, 72, 5));
            c.cloth.push(tube(0.53, -0.6, 0.45, 72, 40));
            c.bodies.push((skin, paint));
            c.pin_to = Some(0);
            c.motion = Some(|t, p| {
                let sway = (t * 2.5).sin() * (1.0 - (-t * 2.0).exp());
                Quat::from_rotation_y(sway * 1.2) * Quat::from_rotation_z(sway * 0.25) * p + Vec3::X * 0.5 * sway
            });
        }
        // A sheet falling in a heap: layers on layers.
        "heap" => {
            c.cloth.push(moved(
                &{
                    let (p, t) = slab(40, Vec3::new(2.4, 0.06, 1.2));
                    (p.iter().map(|q| Quat::from_rotation_z(1.45) * *q).collect(), t)
                },
                Vec3::Y * 0.3,
            ));
            c.ground = Some(-1.0);
        }
        _ => panic!("cases: sheet pins ball ball-fine two belt heap"),
    }
    c
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let name = args.get(1).map_or("sheet", String::as_str);
    let frames: usize = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(60);
    let c = case(name);
    let span = 0.01 * 3.46;
    let mut cloth: Option<Cloth> = None;
    for s in &c.cloth {
        let mut f = Preset::Cotton.fabric();
        f.margin = match &*name.to_string() {
            "belt" => 0.02,
            "over" => 0.028,
            _ => span,
        };
        f.thickness = f.margin * 0.5;
        let mut one = Cloth::new(s.0.clone(), s.1.clone(), f, Quality::BALANCED);
        one.set_reach(0, 0.1);
        match &mut cloth {
            Some(all) => {
                all.append(one);
            }
            None => cloth = Some(one),
        }
    }
    let mut cloth = cloth.unwrap();
    cloth.ground = c.ground.map(|g| g - span);
    cloth.wind = c.wind;
    for (s, paint) in &c.bodies {
        let b = cloth.add_collider(Collider::new(&s.0, &s.1)).unwrap();
        cloth.set_body_pins(b, paint.clone());
    }
    for p in 0..cloth.part_count() {
        cloth.pin_to_body(p, c.pin_to);
    }
    let start = Instant::now();
    let (mut worst, mut slowest) = (0, 0.0f32);
    for k in 0..frames {
        let t0 = Instant::now();
        for s in 0..4 {
            if let Some(m) = c.motion {
                let t = (k as f32 + (s + 1) as f32 / 4.0) / 30.0;
                for (b, (shape, _)) in c.bodies.iter().enumerate() {
                    cloth.move_body(b, shape.0.iter().map(|p| m(t, *p)).collect());
                }
            }
            cloth.step(1.0 / 120.0);
        }
        slowest = slowest.max(t0.elapsed().as_secs_f32());
        let own = contact::self_crossings(&cloth.x, cloth.triangles());
        let mut n = own.len();
        if std::env::var("SHOW").is_ok() {
            for (e, t) in &own {
                let t = cloth.triangles()[*t as usize];
                println!(
                    "  edge {e:?} triangle {t:?} at {} {:?}",
                    cloth.x[e[0] as usize],
                    t.map(|v| cloth.x[v as usize].distance(cloth.x[e[0] as usize]))
                );
            }
        }
        for b in 0..c.bodies.len() {
            let (bx, bt) = (cloth.body_positions(b).to_vec(), &c.bodies[b].0.1);
            n += contact::mesh_crossings(&cloth.x, cloth.triangles(), &bx, bt).len();
            n += contact::mesh_crossings(&bx, bt, &cloth.x, cloth.triangles()).len();
        }
        worst = worst.max(n);
        if n > 0 {
            println!("frame {k}: {n} crossings");
        }
        if let Some(folder) = args.get(3)
            && (k + 1) % (frames / 4).max(1) == 0
        {
            picture(&cloth, &c, &format!("{folder}/{name}-{:03}", k + 1));
        }
    }
    println!(
        "{name}: {} vertices, {frames} frames in {:.1} s (slowest {slowest:.2} s), most crossings {worst}, stretch {:.2}, held {}",
        cloth.x.len(),
        start.elapsed().as_secs_f32(),
        cloth.max_stretch(),
        cloth.held().iter().flatten().count()
    );
}

/// From in front, from below, and cut through the middle.
fn picture(cloth: &Cloth, c: &Case, path: &str) {
    const N: usize = 420;
    let mut out = vec![0u8; N * 3 * N * 3];
    for view in 0..3 {
        let turn = match view {
            0 => Mat3::from_rotation_x(0.35) * Mat3::from_rotation_y(0.6),
            1 => Mat3::from_rotation_x(-0.9) * Mat3::from_rotation_y(0.6),
            _ => Mat3::from_rotation_y(0.0),
        };
        let mut depth = vec![f32::MIN; N * N];
        let mut draw = |x: &[Vec3], tris: &[[u32; 3]], front: Vec3, back: Vec3| {
            for t in tris {
                let w = t.map(|i| x[i as usize]);
                if view == 2 && (w[0].z + w[1].z + w[2].z) / 3.0 > 0.0 {
                    continue;
                }
                let p = w.map(|q| {
                    let q = turn * q;
                    Vec3::new((q.x / 3.4 + 0.5) * N as f32, (0.5 - (q.y + 0.1) / 3.4) * N as f32, q.z)
                });
                let n = (turn * (w[1] - w[0]).cross(w[2] - w[0])).normalize_or_zero();
                let color = if n.z >= 0.0 { front } else { back };
                let shade = 0.25 + 0.75 * n.dot(Vec3::new(0.4, 0.7, 0.6).normalize()).abs();
                let area = (p[1] - p[0]).truncate().perp_dot((p[2] - p[0]).truncate());
                if area.abs() < 1e-9 {
                    continue;
                }
                let lo = p[0].min(p[1]).min(p[2]).max(Vec3::ZERO);
                let hi = p[0].max(p[1]).max(p[2]).min(Vec3::splat(N as f32 - 1.0));
                for py in lo.y as usize..=hi.y.max(0.0) as usize {
                    for px in lo.x as usize..=hi.x.max(0.0) as usize {
                        let q = glam::Vec2::new(px as f32 + 0.5, py as f32 + 0.5);
                        let e = |a: Vec3, b: Vec3| (b.truncate() - a.truncate()).perp_dot(q - a.truncate()) / area;
                        let (a, b, g) = (e(p[1], p[2]), e(p[2], p[0]), e(p[0], p[1]));
                        if a < 0.0 || b < 0.0 || g < 0.0 {
                            continue;
                        }
                        let z = a * p[0].z + b * p[1].z + g * p[2].z;
                        if z > depth[py * N + px] {
                            depth[py * N + px] = z;
                            let s = color * shade * 255.0;
                            let o = (py * N * 3 + view * N + px) * 3;
                            out[o..o + 3].copy_from_slice(&[s.x as u8, s.y as u8, s.z as u8]);
                        }
                    }
                }
            }
        };
        for (b, body) in c.bodies.iter().enumerate() {
            draw(cloth.body_positions(b), &body.0.1, Vec3::splat(0.6), Vec3::new(0.7, 0.2, 0.2));
        }
        for p in 0..cloth.part_count() {
            let r = cloth.part_range(p);
            let tris: Vec<[u32; 3]> =
                cloth.triangles().iter().copied().filter(|t| r.contains(&(t[0] as usize))).collect();
            let front = if p == 0 { Vec3::new(1.0, 0.6, 0.45) } else { Vec3::new(0.45, 0.7, 1.0) };
            draw(&cloth.x, &tris, front, Vec3::new(0.3, 0.8, 0.4));
        }
    }
    let mut file = format!("P6 {} {N} 255\n", N * 3).into_bytes();
    file.extend_from_slice(&out[..N * 3 * N * 3]);
    std::fs::write(format!("{path}.ppm"), file).expect("write picture");
}
