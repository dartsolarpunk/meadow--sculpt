//! Whole drapes through the editor, as a person sets them up: nothing may end up inside or
//! through anything else.

use super::*;
use crate::drape_ui::{role_for_tests, set_roles_for_tests};
use crate::select_tool::SelectCombine;
use meadow_sim::contact::{mesh_crossings, self_crossings};
use oxy_doc::Scene;
use oxy_mesh::primitives;

fn wait(e: &mut Editor) {
    let deadline = Instant::now() + Duration::from_secs(240);
    while e.job.is_some() && Instant::now() < deadline {
        e.poll_job();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(e.job.is_none(), "job did not finish");
}

fn moved(mut m: Mesh, scale: Vec3, by: Vec3) -> Mesh {
    let p = m.positions.iter().map(|p| *p * scale + by).collect();
    m.replace_positions(p);
    m
}

fn scene(e: &mut Editor, pieces: Vec<(&str, Mesh)>) -> Vec<u64> {
    let mut pieces = pieces.into_iter().map(|(name, m)| Piece::new(name, m));
    let mut scene = Scene::new(pieces.next().unwrap());
    scene.pieces.extend(pieces);
    let ids = scene.pieces.iter().map(|p| p.id).collect();
    e.replace_document(scene, None);
    ids
}

/// Every cloth against itself, each other and each solid, at every fifth frame.
fn assert_nothing_passes(e: &Editor, what: &str) {
    let cache = e.timeline.cache.as_ref().expect("baked");
    let last = cache.end;
    for f in (cache.start + 5..=last).step_by(5).chain([last]) {
        let cloths: Vec<(Vec<Vec3>, &[[u32; 3]])> = cache
            .cloth
            .iter()
            .map(|t| (cache.cloth_at(t.piece, f).unwrap(), t.template.triangles.as_slice()))
            .collect();
        for (i, (x, t)) in cloths.iter().enumerate() {
            let own = self_crossings(x, t).len();
            assert_eq!(own, 0, "{what}: cloth {i} goes through itself at frame {f}");
            for (o, ot) in &cloths[i + 1..] {
                let n = mesh_crossings(x, t, o, ot).len() + mesh_crossings(o, ot, x, t).len();
                assert_eq!(n, 0, "{what}: two cloths cross at frame {f}");
            }
            for piece in e.scene.pieces.iter().filter(|p| cache.cloth.iter().all(|t| t.piece != p.id)) {
                let (b, bt) = (&piece.mesh.positions, &piece.mesh.triangles);
                let n = mesh_crossings(x, t, b, bt).len() + mesh_crossings(b, bt, x, t).len();
                assert_eq!(n, 0, "{what}: cloth {i} goes through {} at frame {f}", piece.name);
            }
        }
    }
}

fn simulate_here(e: &mut Editor, end: u32) {
    let mut p = e.drape_physics().expect("window open");
    p.end = end;
    p.wind = false;
    e.physics_set(p, false);
    e.drape_run();
    wait(e);
    assert!(e.timeline.cache.as_ref().is_some_and(|c| c.end == end), "{}", e.status);
}

#[test]
fn a_plain_cube_flattened_to_a_sheet_drapes_over_the_ball_and_a_third_object() {
    let mut e = Editor::for_tests();
    let ids = scene(
        &mut e,
        vec![
            ("Sphere", primitives::icosphere(4, 0.5)),
            ("Cube", moved(primitives::cube(1, 1.0), Vec3::new(2.0, 0.08, 2.0), Vec3::Y * 0.75)),
            ("Imported", moved(primitives::cylinder(24, 0.2, 0.7), Vec3::ONE, Vec3::new(0.75, -0.1, 0.1))),
        ],
    );
    e.scene.set_active(1);
    e.drape_open();
    let p = e.drape_physics().unwrap();
    // Everything in the scene is solid from the start, without being set up.
    assert!(matches!(p.role_of(ids[1]), Role::Cloth(c) if c.self_collision), "cloth collides with itself");
    assert_eq!((p.role_of(ids[0]), p.role_of(ids[2])), (Role::Collider, Role::Collider));
    simulate_here(&mut e, 45);
    assert_nothing_passes(&e, "cube over ball");
    let cache = e.timeline.cache.as_ref().unwrap();
    let x = cache.cloth_at(ids[1], 45).unwrap();
    assert!(x.len() > 1000, "eight points can't fold: simulated on {}", x.len());
    let (lo, hi) = x.iter().fold((f32::MAX, f32::MIN), |(a, b), p| (a.min(p.y), b.max(p.y)));
    assert!(hi > 0.5 && lo < 0.1, "it hangs down round the ball: {lo}..{hi}");
    // The scene's cube is untouched until Apply, which gives it the points its folds need.
    assert_eq!(e.scene.get(ids[1]).unwrap().mesh.vertex_count(), 8);
    assert_eq!(fitting_bake(&e).unwrap().cloth[0].own_at(0).unwrap().len(), 8, "exports keep the cube's own points");
    e.drape_apply();
    assert_eq!(e.scene.get(ids[1]).unwrap().mesh.vertex_count(), x.len(), "{}", e.status);
    e.undo();
    assert_eq!(e.scene.get(ids[1]).unwrap().mesh.vertex_count(), 8, "one undo brings the cube back");
}

#[test]
fn the_roles_swap_and_the_ball_falls_as_cloth_onto_the_cube() {
    let mut e = Editor::for_tests();
    let ids = scene(
        &mut e,
        vec![
            ("Sphere", moved(primitives::icosphere(4, 0.5), Vec3::ONE, Vec3::Y * 0.8)),
            ("Cube", moved(primitives::cube(1, 1.0), Vec3::new(1.4, 0.4, 1.4), Vec3::ZERO)),
        ],
    );
    // The cube was the cloth before; now the ball is, and the cube is solid.
    e.scene.set_active(1);
    e.drape_open();
    e.drape_cancel();
    e.physics_set_role(ids[1], Role::Cloth(ClothRole::default()));
    e.scene.set_active(0);
    e.drape_open();
    assert_eq!(role_for_tests(&e, ids[0]), Role::Collider, "the window doesn't change roles on its own");
    set_roles_for_tests(&mut e, &[(ids[0], Role::Cloth(ClothRole::default())), (ids[1], Role::Collider)]);
    simulate_here(&mut e, 40);
    let cache = e.timeline.cache.as_ref().unwrap();
    assert_eq!(cache.cloth.iter().map(|t| t.piece).collect::<Vec<_>>(), vec![ids[0]]);
    // Its inside faces must not pass through each other as it falls flat.
    assert_nothing_passes(&e, "ball on cube");
    let x = cache.cloth_at(ids[0], 40).unwrap();
    let hi = x.iter().map(|p| p.y).fold(f32::MIN, f32::max);
    assert!(hi < 1.0, "the ball sags: top at {hi}");
}

#[test]
fn two_cloths_and_a_solid_are_kept_apart() {
    let mut e = Editor::for_tests();
    let ids = scene(
        &mut e,
        vec![
            ("Ball", primitives::icosphere(3, 0.4)),
            ("Under", moved(primitives::plane(26, 1.5), Vec3::ONE, Vec3::Y * 0.5)),
            ("Over", moved(primitives::plane(26, 1.2), Vec3::ONE, Vec3::new(0.1, 0.62, 0.05))),
        ],
    );
    e.scene.set_active(1);
    e.toggle_piece_pick(2);
    e.drape_open();
    let cloth = Role::Cloth(ClothRole::default());
    set_roles_for_tests(&mut e, &[(ids[1], cloth), (ids[2], cloth)]);
    simulate_here(&mut e, 40);
    assert_nothing_passes(&e, "two cloths");
}

/// Paint a stroke across the middle of `piece` as a finger would.
fn stroke(e: &mut Editor, from: Vec2, to: Vec2) {
    use crate::editor::PointerButton;
    let mid = Vec2::new(e.canvas[0] + e.canvas[2] * 0.5, e.canvas[1] + e.canvas[3] * 0.5);
    e.pointer = Some(mid + from);
    e.pointer_down(PointerButton::Primary);
    for i in 1..=8 {
        e.pointer_moved(mid + from.lerp(to, i as f32 / 8.0));
    }
    e.pointer_up();
}

#[test]
fn pins_painted_on_the_ball_hold_the_sheet_there_and_let_the_rest_fall() {
    let mut e = Editor::for_tests();
    let ids = scene(
        &mut e,
        vec![
            ("Ball", primitives::icosphere(5, 0.5)),
            ("Sheet", moved(primitives::plane(40, 1.8), Vec3::ONE, Vec3::Y * 0.53)),
        ],
    );
    e.scene.set_active(1);
    e.drape_open();
    assert!(e.pin_paint_open(ids[0], Some(ids[1])), "{}", e.status);
    assert!(e.pin_hides(ids[1]) && !e.pin_hides(ids[0]), "the sheet is out of the way before it was ever simulated");
    e.scene.set_active(0);
    e.frame();
    // Look down on it, so the stroke lands on the top.
    e.camera.pitch = 1.5;
    e.pin_paint.as_mut().unwrap().radius = 60.0;
    let revision = e.history.revision();
    stroke(&mut e, Vec2::new(-20.0, 0.0), Vec2::new(20.0, 0.0));
    assert_eq!(e.history.revision(), revision + 1, "a stroke is one undo step");
    let w = e.pin_weights_of(ids[0]);
    let ball = e.scene.get(ids[0]).unwrap().mesh.positions.clone();
    let red = w.iter().filter(|w| **w >= 0.95).count();
    let fade = w.iter().filter(|w| **w > 0.05 && **w < 0.95).count();
    assert!(red > 20 && fade > 20, "a red middle that fades: {red} red, {fade} fading");
    assert!(ball.iter().zip(&w).all(|(p, w)| *w == 0.0 || p.y > 0.0), "only the top is painted");
    // The view shows it: red where pinned, the ball's own colour where free.
    let (_, shown) = e.pin_view_mut().unwrap();
    let top = (0..w.len()).max_by(|a, b| w[*a].total_cmp(&w[*b])).unwrap();
    assert!(shown.color[top].x > 0.9 && shown.color[top].y < 0.1, "red: {}", shown.color[top]);
    let low = (0..w.len()).min_by(|a, b| ball[*a].y.total_cmp(&ball[*b].y)).unwrap();
    assert_eq!(shown.color[low], oxy_mesh::WHITE);
    e.undo();
    assert!(e.pin_weights_of(ids[0]).iter().all(|w| *w == 0.0), "undo takes the stroke back");
    e.redo();
    e.pin_paint_close();
    assert_eq!(e.physics().pin_target(ids[1]), Some(ids[0]));
    // Wind strong enough to carry a loose sheet off.
    let mut p = e.drape_physics().unwrap();
    p.end = 45;
    p.wind = true;
    p.wind_dir = Vec3::X;
    p.wind_speed = 14.0;
    p.gust = 0.0;
    e.physics_set(p, false);
    e.drape_run();
    wait(&mut e);
    assert_nothing_passes(&e, "painted pins");
    let cache = e.timeline.cache.as_ref().unwrap();
    let (a, b) = (cache.cloth_at(ids[1], 20).unwrap(), cache.cloth_at(ids[1], 45).unwrap());
    // On the red itself, not beside it: the nearest point of the ball is fully red.
    let on_red = |x: Vec3| {
        let near = (0..ball.len()).min_by(|i, j| ball[*i].distance(x).total_cmp(&ball[*j].distance(x))).unwrap();
        w[near] >= 0.99 && ball[near].distance(x) < 0.05
    };
    let held: Vec<usize> = (0..a.len()).filter(|&i| on_red(a[i])).collect();
    assert!(held.len() > 4, "cloth lies on the red part");
    for &i in &held {
        assert!(a[i].distance(b[i]) < 0.01, "held cloth stays put, moved {}", a[i].distance(b[i]));
    }
    let far = a.iter().zip(&b).map(|(a, b)| a.distance(*b)).fold(0.0f32, f32::max);
    assert!(far > 0.05, "the rest moves");
}

#[test]
fn a_belt_painted_on_a_body_carries_the_garment_when_the_body_moves_live() {
    let mut e = Editor::for_tests();
    let skirt = {
        let mut m = primitives::cylinder(24, 0.3, 0.6);
        // An open tube: no caps.
        let mut d = m.to_data();
        let keep: Vec<bool> = d
            .triangles
            .iter()
            .map(|t| {
                let [a, b, c] = t.map(|i| d.positions[i as usize]);
                (b - a).cross(c - a).normalize_or_zero().y.abs() < 0.5
            })
            .collect();
        d.retain_triangles(&keep);
        m = Mesh::from_data(d);
        moved(m, Vec3::new(0.96, 1.0, 0.96), Vec3::Y * -0.2)
    };
    let ids = scene(
        &mut e,
        vec![("Body", moved(primitives::icosphere(5, 0.27), Vec3::new(1.0, 2.4, 1.0), Vec3::ZERO)), ("Skirt", skirt)],
    );
    let mut p = Physics::<u64> { wind: false, end: 40, ..Default::default() };
    p.set_role(ids[1], Role::Cloth(ClothRole::default()));
    p.set_pin_target(ids[1], Some(ids[0]));
    let belt = |p: &Vec3| ((1.0 - (p.y - 0.04).abs() / 0.12) * 2.0).clamp(0.0, 1.0);
    let weights = e.scene.get(ids[0]).unwrap().mesh.positions.iter().map(|p| (belt(p) * 255.0) as u8).collect();
    p.set_paint(ids[0], weights);
    e.physics_set(p, false);
    e.physics_set_live(true);
    e.anim_play();
    let reach = |e: &mut Editor, f: u32| {
        let deadline = Instant::now() + Duration::from_secs(120);
        while e.timeline.cache.as_ref().unwrap().end < f && Instant::now() < deadline {
            e.anim_poll(Instant::now());
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(e.timeline.cache.as_ref().unwrap().end >= f, "{}", e.status);
    };
    reach(&mut e, 12);
    e.anim_pause();
    e.anim_set_frame(12);
    let middle = |x: &[Vec3]| x.iter().sum::<Vec3>() / x.len() as f32;
    let before = middle(&e.timeline.cache.as_ref().unwrap().cloth_at(ids[1], 12).unwrap());
    // The body steps to the side, turning.
    let turn = glam::Quat::from_rotation_y(0.4);
    let there: Vec<Vec3> =
        e.scene.get(ids[0]).unwrap().mesh.positions.iter().map(|p| turn * *p + Vec3::X * 0.35).collect();
    e.documents[e.active_document].scene.get_mut(ids[0]).unwrap().mesh.replace_positions(there);
    e.anim_poll(Instant::now());
    e.anim_set_frame(32);
    reach(&mut e, 32);
    let cache = e.timeline.cache.as_ref().unwrap();
    let x = cache.cloth_at(ids[1], 32).unwrap();
    let after = middle(&x);
    assert!((after.x - before.x - 0.35).abs() < 0.08, "the garment went along: {before} to {after}");
    assert!(after.y > before.y - 0.1, "and didn't fall off: {before} to {after}");
    let t = &cache.cloth[0].template.triangles;
    let body = &e.scene.get(ids[0]).unwrap().mesh;
    assert_eq!(self_crossings(&x, t).len(), 0);
    let through = mesh_crossings(&x, t, &body.positions, &body.triangles).len()
        + mesh_crossings(&body.positions, &body.triangles, &x, t).len();
    assert_eq!(through, 0, "the skirt went through the body");
}

#[test]
fn painted_pins_follow_when_an_object_gets_other_points_and_undo_restores_them() {
    let mut e = Editor::for_tests();
    let ids = scene(&mut e, vec![("Ball", primitives::icosphere(4, 0.5))]);
    let top = |m: &Mesh| m.positions.iter().map(|p| if p.y > 0.2 { 1.0 } else { 0.0 }).collect::<Vec<f32>>();
    let w = top(&e.scene.active().mesh);
    e.pin_set(ids[0], "Paint pins", &w);
    e.pins_follow();
    let finer = oxy_mesh::topo::subdivide(&e.scene.active().mesh, 0);
    e.replace_active_mesh("Subdivide", finer);
    e.pins_follow();
    let (got, want) = (e.pin_weights_of(ids[0]), top(&e.scene.active().mesh));
    let wrong = got.iter().zip(&want).filter(|(a, b)| (**a - **b).abs() > 0.5).count();
    assert!(wrong * 20 < got.len(), "{wrong} of {} weights are elsewhere", got.len());
    e.undo();
    e.pins_follow();
    assert_eq!(e.pin_weights_of(ids[0]), w, "undo brings the very same pins back");
    // A plain cube gets points to paint on, and keeps its shape.
    let ids = scene(&mut e, vec![("Cube", primitives::cube(1, 1.0))]);
    let bounds = e.scene.bounds();
    e.pin_refine(ids[0]);
    assert!(e.scene.active().mesh.vertex_count() > 1000);
    assert!((e.scene.bounds().max - bounds.max).length() < 1e-6);
    e.undo();
    assert_eq!(e.scene.active().mesh.vertex_count(), 8);
}

#[test]
fn the_pointer_picks_several_objects_a_box_and_a_whole_group() {
    let mut e = Editor::for_tests();
    let at = |x: f32| moved(primitives::icosphere(2, 0.3), Vec3::ONE, Vec3::X * x);
    let ids = scene(&mut e, vec![("A", at(-1.0)), ("B", at(0.0)), ("C", at(1.0))]);
    e.set_select_objects(true);
    e.open_select_tool();
    assert!(e.pointer_picking());
    let mask = e.scene.pieces[0].mesh.mask.clone();
    e.pick_object(1, SelectCombine::New);
    assert_eq!(e.selected_piece_ids(), vec![ids[1]]);
    e.pick_object(2, SelectCombine::Add);
    assert_eq!(e.selected_piece_ids(), vec![ids[1], ids[2]]);
    e.pick_object(2, SelectCombine::Add);
    assert_eq!(e.selected_piece_ids(), vec![ids[1]], "a second tap takes it out");
    e.pick_object(1, SelectCombine::Remove);
    assert_eq!(e.selected_piece_ids(), vec![ids[1]], "one always stays");
    // A group, picked as one by tapping one of it.
    e.pick_object(2, SelectCombine::Add);
    e.add_group();
    e.pick_object(0, SelectCombine::New);
    e.select_groups = true;
    e.pick_object(2, SelectCombine::New);
    let mut got = e.selected_piece_ids();
    got.sort_unstable();
    assert_eq!(got, vec![ids[1], ids[2]]);
    // A box over everything.
    e.select_groups = false;
    e.frame();
    let [x, y, w, h] = e.canvas;
    e.finish_area(
        SelectCombine::New,
        &[Vec2::new(x, y), Vec2::new(x + w, y + h)],
        crate::editor::SelectShape::Rectangle,
    );
    assert_eq!(e.selected_piece_ids().len(), 3, "{}", e.status);
    e.finish_select_tool();
    assert_eq!(e.scene.pieces[0].mesh.mask, mask, "picking objects leaves masks alone");
    // They are what the cloth window lists first, and all of them are solid but the cloth.
    e.drape_open();
    assert_eq!(e.selected_piece_ids().len(), 3);
}
