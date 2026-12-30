//! Scene physics for animation (the "Physics from Tessera" feature): the environment
//! (gravity, wind, air drag, floor), the frame range and rate, and what each piece is in the
//! simulation. Saved as the optional `PHYS` section; files without it load as before and
//! older versions skip it. Painted pins (how strongly each vertex of a body holds the cloth that
//! touches it) and which body pins which cloth are in the optional `PHPN` section after it.

use glam::Vec3;
use std::sync::Arc;

/// Longest frame range a scene can ask for.
pub const MAX_FRAMES: u32 = 3_600;
/// Most role rows kept in a file.
pub const MAX_ROLES: usize = 4_096;
pub const FRAME_RATES: [u8; 3] = [24, 30, 60];
pub(crate) const MAX_BYTES: usize = HEADER + MAX_ROLES * ROLE_BYTES;

/// What a piece does in the simulation. Pieces with no row are static colliders.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Role {
    /// Ignored by the simulation.
    None,
    /// A static body cloth and hair collide with.
    Collider,
    Cloth(ClothRole),
    /// The piece's fur guides are simulated as strands.
    Hair(HairRole),
}

impl Role {
    pub fn label(self) -> &'static str {
        match self {
            Role::None => "None",
            Role::Collider => "Collider",
            Role::Cloth(_) => "Cloth",
            Role::Hair(_) => "Hair / fur",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClothRole {
    /// Index of the fabric preset (Silk, Cotton, Denim, Leather, Cape).
    pub preset: u8,
    pub pin_mask: bool,
    /// Pin everything above this fraction of the piece's height (against gravity).
    pub pin_above: Option<f32>,
    pub pin_group: Option<u32>,
    /// Gap kept from bodies in scene units; 0 picks one from the piece's size.
    pub thickness: f32,
    pub self_collision: bool,
    /// Friction against the bodies, 0 (slides freely) to 1 (sticks); None uses the fabric's.
    pub friction: Option<f32>,
    /// Multiplies the fabric's stretch and bend stiffness; None is the fabric as it comes.
    pub stiffness: Option<f32>,
}

impl Default for ClothRole {
    fn default() -> Self {
        Self {
            preset: 1,
            pin_mask: true,
            pin_above: None,
            pin_group: None,
            thickness: 0.0,
            self_collision: true,
            friction: None,
            stiffness: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HairRole {
    /// How strongly strands hold their groom, 0 (free) to 1 (stiff).
    pub stiffness: f32,
    /// Velocity lost per step, 0 to 1.
    pub damping: f32,
    /// Multiplies the wind's pull on the strands.
    pub wind_response: f32,
    /// Collide with the piece itself and the colliders.
    pub collide: bool,
}

impl Default for HairRole {
    fn default() -> Self {
        Self { stiffness: 0.35, damping: 0.08, wind_response: 1.0, collide: true }
    }
}

/// Piece references are session ids in a [`crate::Scene`] and piece indices in a file.
#[derive(Clone, Debug, PartialEq)]
pub struct Physics<P> {
    pub gravity: bool,
    /// m/s².
    pub gravity_strength: f32,
    pub gravity_dir: Vec3,
    pub wind: bool,
    pub wind_dir: Vec3,
    /// m/s.
    pub wind_speed: f32,
    /// 0 steady to 1 very gusty.
    pub gust: f32,
    /// Gusts per second.
    pub gust_rate: f32,
    /// Swirl strength as a fraction of the wind speed.
    pub turbulence: f32,
    /// Size of the swirls in scene units.
    pub turbulence_scale: f32,
    pub seed: u32,
    /// Wind only near `center`, fading out to nothing at `radius`.
    pub wind_zone: Option<WindZone>,
    /// Fraction of velocity lost per second to the air.
    pub air_drag: f32,
    pub floor: bool,
    pub floor_height: f32,
    /// 0 fast, 1 balanced, 2 high.
    pub quality: u8,
    /// Solver substeps per frame (1..=16).
    pub substeps: u8,
    /// One of [`FRAME_RATES`].
    pub fps: u8,
    pub start: u32,
    pub end: u32,
    pub roles: Vec<(P, Role)>,
    /// Painted pins: for a body, how strongly each vertex holds cloth that touches it, 0 (free)
    /// to 255 (fully pinned). A list whose length isn't the piece's vertex count holds nothing.
    pub pin_paint: Vec<(P, Arc<Vec<u8>>)>,
    /// Which body's paint pins which cloth: (cloth, body).
    pub pin_to: Vec<(P, P)>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WindZone {
    pub center: Vec3,
    pub radius: f32,
    /// Fraction of the radius at full strength.
    pub inner: f32,
}

impl<P> Default for Physics<P> {
    fn default() -> Self {
        Self {
            gravity: true,
            gravity_strength: 9.81,
            gravity_dir: Vec3::NEG_Y,
            wind: true,
            wind_dir: Vec3::Z,
            wind_speed: 4.0,
            gust: 0.5,
            gust_rate: 0.5,
            turbulence: 0.25,
            turbulence_scale: 0.5,
            seed: 1,
            wind_zone: None,
            air_drag: 0.05,
            floor: false,
            floor_height: 0.0,
            quality: 1,
            substeps: 2,
            fps: 30,
            start: 1,
            end: 120,
            roles: Vec::new(),
            pin_paint: Vec::new(),
            pin_to: Vec::new(),
        }
    }
}

impl<P: Copy + PartialEq> Physics<P> {
    /// A piece's role; pieces without a row are static colliders.
    pub fn role_of(&self, piece: P) -> Role {
        self.roles.iter().find(|(p, _)| *p == piece).map_or(Role::Collider, |(_, r)| *r)
    }

    pub fn set_role(&mut self, piece: P, role: Role) {
        self.roles.retain(|(p, _)| *p != piece);
        if role != Role::Collider {
            self.roles.push((piece, role));
        }
    }

    /// The pins painted on `piece`.
    pub fn paint_of(&self, piece: P) -> Option<&Arc<Vec<u8>>> {
        self.pin_paint.iter().find(|(p, _)| *p == piece).map(|(_, w)| w)
    }

    /// Set the pins painted on `piece`; nothing painted takes its row away.
    pub fn set_paint(&mut self, piece: P, weights: Vec<u8>) {
        self.pin_paint.retain(|(p, _)| *p != piece);
        if weights.iter().any(|w| *w > 0) {
            self.pin_paint.push((piece, Arc::new(weights)));
        }
    }

    /// The body whose paint pins `cloth`.
    pub fn pin_target(&self, cloth: P) -> Option<P> {
        self.pin_to.iter().find(|(c, _)| *c == cloth).map(|(_, b)| *b)
    }

    pub fn set_pin_target(&mut self, cloth: P, body: Option<P>) {
        self.pin_to.retain(|(c, _)| *c != cloth);
        if let Some(body) = body.filter(|b| *b != cloth) {
            self.pin_to.push((cloth, body));
        }
    }

    pub fn frame_count(&self) -> u32 {
        self.end.saturating_sub(self.start) + 1
    }

    pub fn map_pieces<U>(&self, mut find: impl FnMut(P) -> Option<U>) -> Physics<U> {
        let Physics { roles, .. } = self;
        Physics {
            roles: roles.iter().filter_map(|(p, r)| Some((find(*p)?, *r))).collect(),
            pin_paint: self.pin_paint.iter().filter_map(|(p, w)| Some((find(*p)?, Arc::clone(w)))).collect(),
            pin_to: self.pin_to.iter().filter_map(|(c, b)| Some((find(*c)?, find(*b)?))).collect(),
            gravity: self.gravity,
            gravity_strength: self.gravity_strength,
            gravity_dir: self.gravity_dir,
            wind: self.wind,
            wind_dir: self.wind_dir,
            wind_speed: self.wind_speed,
            gust: self.gust,
            gust_rate: self.gust_rate,
            turbulence: self.turbulence,
            turbulence_scale: self.turbulence_scale,
            seed: self.seed,
            wind_zone: self.wind_zone,
            air_drag: self.air_drag,
            floor: self.floor,
            floor_height: self.floor_height,
            quality: self.quality,
            substeps: self.substeps,
            fps: self.fps,
            start: self.start,
            end: self.end,
        }
    }

    /// Bring every setting into its range (after editing or loading).
    pub fn sanitize(&mut self) {
        let f = |v: f32, lo: f32, hi: f32, default: f32| if v.is_finite() { v.clamp(lo, hi) } else { default };
        self.gravity_strength = f(self.gravity_strength, 0.0, 100.0, 9.81);
        self.gravity_dir = self.gravity_dir.try_normalize().unwrap_or(Vec3::NEG_Y);
        self.wind_dir = self.wind_dir.try_normalize().unwrap_or(Vec3::Z);
        self.wind_speed = f(self.wind_speed, 0.0, 60.0, 4.0);
        self.gust = f(self.gust, 0.0, 1.0, 0.0);
        self.gust_rate = f(self.gust_rate, 0.0, 10.0, 0.5);
        self.turbulence = f(self.turbulence, 0.0, 2.0, 0.0);
        self.turbulence_scale = f(self.turbulence_scale, 1e-3, 1e4, 0.5);
        self.air_drag = f(self.air_drag, 0.0, 20.0, 0.0);
        self.floor_height = f(self.floor_height, -1e6, 1e6, 0.0);
        if let Some(z) = &mut self.wind_zone {
            if !z.center.is_finite() {
                z.center = Vec3::ZERO;
            }
            z.radius = f(z.radius, 1e-4, 1e6, 1.0);
            z.inner = f(z.inner, 0.0, 1.0, 0.5);
        }
        self.quality = self.quality.min(2);
        self.substeps = self.substeps.clamp(1, 16);
        if !FRAME_RATES.contains(&self.fps) {
            self.fps = 30;
        }
        self.start = self.start.min(MAX_FRAMES);
        self.end = self.end.clamp(self.start, self.start + MAX_FRAMES - 1);
        self.roles.truncate(MAX_ROLES);
        self.pin_paint.truncate(MAX_ROLES);
        self.pin_to.truncate(MAX_ROLES);
        self.pin_to.retain(|(c, b)| c != b);
        for (_, role) in &mut self.roles {
            match role {
                Role::Cloth(c) => {
                    c.preset = c.preset.min(4);
                    c.pin_above = c.pin_above.filter(|h| h.is_finite()).map(|h| h.clamp(0.0, 1.0));
                    c.thickness = f(c.thickness, 0.0, 1e4, 0.0);
                    c.friction = c.friction.filter(|v| v.is_finite()).map(|v| v.clamp(0.0, 1.0));
                    c.stiffness = c.stiffness.filter(|v| v.is_finite()).map(|v| v.clamp(0.05, 20.0));
                }
                Role::Hair(h) => {
                    h.stiffness = f(h.stiffness, 0.0, 1.0, 0.35);
                    h.damping = f(h.damping, 0.0, 1.0, 0.08);
                    h.wind_response = f(h.wind_response, 0.0, 4.0, 1.0);
                }
                Role::None | Role::Collider => {}
            }
        }
    }
}

const VERSION: u8 = 1;
/// version u8, flags u8 (1 gravity, 2 wind, 4 floor, 8 zone), quality u8, substeps u8, fps u8,
/// then u32 seed, start, end, then 22 f32 (gravity strength, gravity dir xyz, wind dir xyz,
/// speed, gust, gust rate, turbulence, turbulence scale, air drag, floor height, zone centre
/// xyz, zone radius, zone inner, three reserved zeros), then the u32 role count.
const HEADER: usize = 5 + 12 + 22 * 4 + 4;
/// piece u32, kind u8, flags u8, preset u8, pad u8, four f32, u32 group. Cloth: flags 1 pin mask,
/// 2 self-collision, 4 pin above (f32 0), 8 friction (f32 2), 16 stiffness (f32 3); f32 1 is the
/// thickness. Friction and stiffness came later in version 1: older files have neither flag
/// and zeros there, and older readers ignore both.
const ROLE_BYTES: usize = 4 + 4 + 16 + 4;
const NO_GROUP: u32 = u32::MAX;

impl Physics<u32> {
    /// PHYS v1, little-endian, laid out as `HEADER` then `ROLE_BYTES` per role.
    pub(crate) fn encode(&self, pieces: usize) -> Vec<u8> {
        let mut p = self.clone();
        p.sanitize();
        p.roles.retain(|(i, _)| (*i as usize) < pieces);
        let flags =
            u8::from(p.gravity) | u8::from(p.wind) << 1 | u8::from(p.floor) << 2 | u8::from(p.wind_zone.is_some()) << 3;
        let mut out = vec![VERSION, flags, p.quality, p.substeps, p.fps];
        for v in [p.seed, p.start, p.end] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        let zone = p.wind_zone.unwrap_or(WindZone { center: Vec3::ZERO, radius: 1.0, inner: 0.5 });
        for v in [
            p.gravity_strength,
            p.gravity_dir.x,
            p.gravity_dir.y,
            p.gravity_dir.z,
            p.wind_dir.x,
            p.wind_dir.y,
            p.wind_dir.z,
            p.wind_speed,
            p.gust,
            p.gust_rate,
            p.turbulence,
            p.turbulence_scale,
            p.air_drag,
            p.floor_height,
            zone.center.x,
            zone.center.y,
            zone.center.z,
            zone.radius,
            zone.inner,
            0.0,
            0.0,
            0.0,
        ] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out.extend_from_slice(&(p.roles.len() as u32).to_le_bytes());
        for (piece, role) in &p.roles {
            out.extend_from_slice(&piece.to_le_bytes());
            let (kind, flags, preset, values, group) = match *role {
                Role::None => (0u8, 0u8, 0u8, [0.0; 4], NO_GROUP),
                Role::Collider => (1, 0, 0, [0.0; 4], NO_GROUP),
                Role::Cloth(c) => (
                    2,
                    u8::from(c.pin_mask)
                        | u8::from(c.self_collision) << 1
                        | u8::from(c.pin_above.is_some()) << 2
                        | u8::from(c.friction.is_some()) << 3
                        | u8::from(c.stiffness.is_some()) << 4,
                    c.preset,
                    [c.pin_above.unwrap_or(0.0), c.thickness, c.friction.unwrap_or(0.0), c.stiffness.unwrap_or(0.0)],
                    c.pin_group.unwrap_or(NO_GROUP),
                ),
                Role::Hair(h) => (3, u8::from(h.collide), 0, [h.stiffness, h.damping, h.wind_response, 0.0], NO_GROUP),
            };
            out.extend_from_slice(&[kind, flags, preset, 0]);
            for v in values {
                out.extend_from_slice(&v.to_le_bytes());
            }
            out.extend_from_slice(&group.to_le_bytes());
        }
        out
    }

    pub(crate) fn decode(raw: &[u8], pieces: usize) -> Option<Self> {
        if raw.len() < HEADER || raw[0] != VERSION {
            return None;
        }
        let u32_at = |o: usize| u32::from_le_bytes(raw[o..o + 4].try_into().expect("4 bytes"));
        let f32_at = |o: usize| f32::from_le_bytes(raw[o..o + 4].try_into().expect("4 bytes"));
        let flags = raw[1];
        let f = |i: usize| f32_at(17 + 4 * i);
        let count = u32_at(HEADER - 4) as usize;
        if count > MAX_ROLES || raw.len() != HEADER + count * ROLE_BYTES {
            return None;
        }
        let mut roles = Vec::with_capacity(count);
        for r in 0..count {
            let o = HEADER + r * ROLE_BYTES;
            let piece = u32_at(o);
            if piece as usize >= pieces {
                continue;
            }
            let [kind, bits, preset, _] = raw[o + 4..o + 8] else { return None };
            let v = |i: usize| f32_at(o + 8 + 4 * i);
            let group = u32_at(o + 24);
            let role = match kind {
                0 => Role::None,
                1 => Role::Collider,
                2 => Role::Cloth(ClothRole {
                    preset,
                    pin_mask: bits & 1 != 0,
                    self_collision: bits & 2 != 0,
                    pin_above: (bits & 4 != 0).then(|| v(0)),
                    thickness: v(1),
                    pin_group: (group != NO_GROUP).then_some(group),
                    friction: (bits & 8 != 0).then(|| v(2)),
                    stiffness: (bits & 16 != 0).then(|| v(3)),
                }),
                3 => {
                    Role::Hair(HairRole { stiffness: v(0), damping: v(1), wind_response: v(2), collide: bits & 1 != 0 })
                }
                // A role from a newer version: leave the piece a collider.
                _ => continue,
            };
            roles.push((piece, role));
        }
        let mut p = Physics {
            gravity: flags & 1 != 0,
            wind: flags & 2 != 0,
            floor: flags & 4 != 0,
            quality: raw[2],
            substeps: raw[3],
            fps: raw[4],
            seed: u32_at(5),
            start: u32_at(9),
            end: u32_at(13),
            gravity_strength: f(0),
            gravity_dir: Vec3::new(f(1), f(2), f(3)),
            wind_dir: Vec3::new(f(4), f(5), f(6)),
            wind_speed: f(7),
            gust: f(8),
            gust_rate: f(9),
            turbulence: f(10),
            turbulence_scale: f(11),
            air_drag: f(12),
            floor_height: f(13),
            wind_zone: (flags & 8 != 0).then(|| WindZone {
                center: Vec3::new(f(14), f(15), f(16)),
                radius: f(17),
                inner: f(18),
            }),
            roles,
            pin_paint: Vec::new(),
            pin_to: Vec::new(),
        };
        p.sanitize();
        Some(p)
    }

    /// `PHPN` v1, little-endian: version u8, then the u32 count of (cloth u32, body u32) rows and
    /// the rows, then the u32 count of painted bodies, each a piece u32, a vertex count u32 and a
    /// byte per vertex in the saved mesh's order. `None` when there is nothing to save.
    pub(crate) fn encode_pins(&self, pieces: usize) -> Option<Vec<u8>> {
        let known = |i: u32| (i as usize) < pieces;
        let to: Vec<_> = self.pin_to.iter().filter(|(c, b)| known(*c) && known(*b)).take(MAX_ROLES).collect();
        let paint: Vec<_> = self.pin_paint.iter().filter(|(p, _)| known(*p)).take(MAX_ROLES).collect();
        if to.is_empty() && paint.is_empty() {
            return None;
        }
        let mut out = vec![PINS_VERSION];
        out.extend_from_slice(&(to.len() as u32).to_le_bytes());
        for (c, b) in to {
            out.extend_from_slice(&c.to_le_bytes());
            out.extend_from_slice(&b.to_le_bytes());
        }
        out.extend_from_slice(&(paint.len() as u32).to_le_bytes());
        for (p, w) in paint {
            out.extend_from_slice(&p.to_le_bytes());
            out.extend_from_slice(&(w.len() as u32).to_le_bytes());
            out.extend_from_slice(w);
        }
        Some(out)
    }

    /// Read a `PHPN` section into these settings. RETURNS: whether it was understood; if not,
    /// nothing changes.
    pub(crate) fn decode_pins(&mut self, raw: &[u8], pieces: usize) -> bool {
        fn number(raw: &mut &[u8]) -> Option<u32> {
            let (n, rest) = raw.split_first_chunk::<4>()?;
            *raw = rest;
            Some(u32::from_le_bytes(*n))
        }
        type Pins = (Vec<(u32, u32)>, Vec<(u32, Arc<Vec<u8>>)>);
        let read = || -> Option<Pins> {
            let (&version, mut raw) = raw.split_first()?;
            if version != PINS_VERSION {
                return None;
            }
            let known = |i: u32| (i as usize) < pieces;
            let (mut to, mut paint) = (Vec::new(), Vec::new());
            for _ in 0..Some(number(&mut raw)?).filter(|n| *n as usize <= MAX_ROLES)? {
                let row = (number(&mut raw)?, number(&mut raw)?);
                if known(row.0) && known(row.1) {
                    to.push(row);
                }
            }
            for _ in 0..Some(number(&mut raw)?).filter(|n| *n as usize <= MAX_ROLES)? {
                let (piece, n) = (number(&mut raw)?, number(&mut raw)? as usize);
                let (weights, rest) = raw.split_at_checked(n)?;
                raw = rest;
                if known(piece) {
                    paint.push((piece, Arc::new(weights.to_vec())));
                }
            }
            raw.is_empty().then_some((to, paint))
        };
        let Some((to, paint)) = read() else { return false };
        (self.pin_to, self.pin_paint) = (to, paint);
        self.sanitize();
        true
    }
}

const PINS_VERSION: u8 = 1;
/// Largest `PHPN` section read.
pub(crate) const MAX_PINS_BYTES: u64 = 1 << 30;

/// Painted weights for the same points in another order (`from[i]` had `weights[i]`), matched by
/// place: saving and opening a piece with subdivision levels reorders its vertices.
pub(crate) fn reorder_paint(weights: &[u8], from: &[Vec3], to: &[Vec3]) -> Option<Vec<u8>> {
    if weights.len() != from.len() || from == to {
        return None;
    }
    let key = |p: &Vec3| p.to_array().map(f32::to_bits);
    let at: std::collections::HashMap<[u32; 3], u8> = from.iter().map(key).zip(weights.iter().copied()).collect();
    Some(to.iter().map(|p| at.get(&key(p)).copied().unwrap_or(0)).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Piece, Scene, format};
    use oxy_mesh::primitives::{cube, icosphere};

    fn sample(scene: &Scene) -> Physics<u64> {
        let mut p = Physics::<u64> {
            wind_speed: 7.5,
            gust: 0.8,
            seed: 42,
            fps: 24,
            start: 10,
            end: 90,
            floor: true,
            floor_height: -0.25,
            wind_zone: Some(WindZone { center: Vec3::new(1.0, 2.0, 3.0), radius: 4.0, inner: 0.25 }),
            ..Default::default()
        };
        p.set_role(
            scene.pieces[1].id,
            Role::Cloth(ClothRole {
                preset: 4,
                pin_above: Some(0.9),
                pin_group: Some(3),
                friction: Some(0.6),
                stiffness: Some(2.5),
                ..Default::default()
            }),
        );
        p.set_role(scene.pieces[0].id, Role::Hair(HairRole { stiffness: 0.2, ..Default::default() }));
        p.set_role(scene.pieces[2].id, Role::None);
        p
    }

    fn scene() -> Scene {
        let mut scene = Scene::new(Piece::new("Body", icosphere(2, 1.0)));
        scene.pieces.push(Piece::new("Towel", cube(1, 1.0)));
        scene.pieces.push(Piece::new("Ignored", cube(1, 1.0)));
        scene
    }

    #[test]
    fn physics_round_trips_through_a_project_file() {
        let mut scene = scene();
        let physics = sample(&scene);
        let towel = scene.pieces[1].id;
        scene.physics = Some(physics.clone());
        let data = scene.to_data();
        let file = format::decode(&format::encode(&data)).unwrap();
        assert_eq!(file, data);
        let reopened = Scene::from_data(file).unwrap();
        let got = reopened.physics.as_ref().unwrap();
        assert_eq!(got.wind_zone, physics.wind_zone);
        assert_eq!((got.fps, got.start, got.end, got.seed), (24, 10, 90, 42));
        assert!(matches!(got.role_of(reopened.pieces[1].id), Role::Cloth(c) if c.preset == 4 && c.pin_group == Some(3)
                && c.friction == Some(0.6) && c.stiffness == Some(2.5)));
        assert!(matches!(got.role_of(reopened.pieces[0].id), Role::Hair(h) if h.stiffness == 0.2));
        assert_eq!(got.role_of(reopened.pieces[2].id), Role::None);
        assert_ne!(reopened.pieces[1].id, towel, "ids are new; roles follow the piece order");
        assert_eq!(reopened.to_data().physics, data.physics);
    }

    #[test]
    fn cloth_rows_without_friction_or_stiffness_read_as_the_fabric_defaults() {
        // A cloth row as written before friction and stiffness existed: flags 1 (pin mask),
        // zeros in the two spare values.
        let mut p = Physics::<u32>::default();
        p.set_role(0, Role::Cloth(ClothRole::default()));
        let raw = p.encode(1);
        let got = Physics::<u32>::decode(&raw, 1).unwrap();
        let Role::Cloth(c) = got.role_of(0) else { panic!("cloth") };
        assert_eq!((c.friction, c.stiffness), (None, None));
        assert_eq!(raw[HEADER + 5] & !7, 0, "no new flags are written for a plain cloth row");
    }

    #[test]
    fn painted_pins_round_trip_and_older_or_damaged_sections_leave_the_rest() {
        let mut scene = scene();
        let (body, towel) = (scene.pieces[0].id, scene.pieces[1].id);
        scene.pieces[0].multires = Some(oxy_mesh::multires::Multires::new(&scene.pieces[0].mesh));
        let mut p = sample(&scene);
        // Painted by height, so a vertex's weight says where it is.
        let by_height = |m: &oxy_mesh::Mesh| -> Vec<u8> {
            m.positions.iter().map(|p| ((p.y + 1.0) * 100.0).round().clamp(0.0, 255.0) as u8).collect()
        };
        p.set_paint(body, by_height(&scene.pieces[0].mesh));
        p.set_pin_target(towel, Some(body));
        p.set_pin_target(body, Some(body));
        assert_eq!(p.pin_target(body), None, "nothing is pinned to itself");
        scene.physics = Some(p);
        let data = scene.to_data();
        let bytes = format::encode(&data);
        let file = format::decode(&bytes).unwrap();
        assert_eq!(file.physics, data.physics);
        let back = Scene::from_data(file).unwrap();
        let got = back.physics.as_ref().unwrap();
        assert_eq!(got.pin_target(back.pieces[1].id), Some(back.pieces[0].id));
        assert_eq!(**got.paint_of(back.pieces[0].id).unwrap(), by_height(&back.pieces[0].mesh));
        // Older readers skip the section; a damaged one is dropped on its own.
        let tag = bytes.windows(4).rposition(|t| t == b"PHPN").unwrap();
        let mut renamed = bytes.clone();
        renamed[tag..tag + 4].copy_from_slice(b"PHPX");
        let old = format::decode(&renamed).unwrap().physics.unwrap();
        assert!(old.pin_paint.is_empty() && old.pin_to.is_empty() && old.roles == data.physics.as_ref().unwrap().roles);
        let raw = data.physics.as_ref().unwrap().encode_pins(3).unwrap();
        let mut p = Physics::<u32>::default();
        assert!(!p.decode_pins(&raw[..raw.len() - 1], 3) && p == Physics::default());
        assert!(!p.decode_pins(&[9], 3));
        assert!(p.decode_pins(&raw, 1) && p.pin_to.is_empty() && p.pin_paint.len() == 1);
        // Nothing painted, nothing written.
        p.set_paint(0, vec![0; 12]);
        assert!(p.encode_pins(1).is_none());
    }

    #[test]
    fn files_without_or_with_a_damaged_physics_section_still_load() {
        let mut scene = scene();
        scene.physics = Some(sample(&scene));
        let data = scene.to_data();
        let bytes = format::encode(&data);
        let tag = bytes.windows(4).rposition(|t| t == b"PHYS").unwrap();
        // An older reader: the section is unknown and skipped.
        let mut renamed = bytes.clone();
        renamed[tag..tag + 4].copy_from_slice(b"PHYX");
        let old = format::decode(&renamed).unwrap();
        assert!(old.physics.is_none());
        assert_eq!(old.pieces, data.pieces);
        // A bad checksum drops only the physics.
        let mut damaged = bytes.clone();
        damaged[tag + 20] ^= 1;
        let file = format::decode(&damaged).unwrap();
        assert!(file.physics.is_none());
        assert_eq!(file.pieces, data.pieces);
        // A project without physics has no section.
        let plain = format::encode(&self::scene().to_data());
        assert!(!plain.windows(4).any(|t| t == b"PHYS"));
    }

    #[test]
    fn decode_rejects_bad_versions_and_sizes_and_clamps_values() {
        let mut p = Physics::<u32>::default();
        p.roles.push((0, Role::Hair(HairRole::default())));
        let raw = p.encode(1);
        assert_eq!(Physics::decode(&raw, 1).unwrap(), p);
        let mut v = raw.clone();
        v[0] = 9;
        assert!(Physics::decode(&v, 1).is_none());
        assert!(Physics::decode(&raw[..raw.len() - 1], 1).is_none());
        // A role on a piece that isn't there is dropped.
        assert!(Physics::decode(&raw, 0).unwrap().roles.is_empty());
        let mut wild = p.clone();
        wild.fps = 7;
        wild.end = u32::MAX;
        wild.wind_speed = f32::NAN;
        wild.substeps = 0;
        let back = Physics::decode(&wild.encode(1), 1).unwrap();
        assert_eq!(back.fps, 30);
        assert_eq!(back.substeps, 1);
        assert!(back.frame_count() <= MAX_FRAMES);
        assert!(back.wind_speed.is_finite());
    }
}
