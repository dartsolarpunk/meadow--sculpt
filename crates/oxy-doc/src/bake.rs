//! Baked physics animation kept with the project: the optional `PBAK` section.
//!
//! A bake is what Physics & animation computed over the scene's frame range: for each cloth
//! piece, every frame after the first as positions quantized to 16 bits per axis within that
//! frame's bounding box (the first frame is the rest pose, the piece's own mesh); for each
//! hair piece, every frame after the first as one tangent-space groom heading per simulated
//! fur guide. That is exactly what the app keeps in memory, so saving and reopening loses
//! nothing and costs no extra precision.
//!
//! A bake is only meaningful for the geometry and settings it was made from. The writer
//! stores a 64-bit stamp of those (see [`crate::format`]'s `bake_stamp`: the `PHYS` section
//! and every piece's mesh, visibility and fur) and the reader recomputes it: a bake whose
//! stamp no longer matches opens as **stale** (shown as out of date, never played), the
//! same as a bake the user has edited past in the app.
//!
//! ```text
//! version:u8 (1)  flags:u8 (bit 0: written stale)  fps:u8  reserved:u8
//! start:u32  end:u32                       frame range baked (end >= start)
//! stamp:u64                                see above
//! cloth:u32  hair:u32                      track counts
//! per cloth track:
//!   piece:u32  vertices:u32  frames:u32    frames == end - start
//!   per frame: lo:f32*3  step:f32*3  q:u16*3*vertices    point = lo + q * step
//! per hair track:
//!   piece:u32  guides:u32  points:u32  frames:u32
//!   guide:u32*guides                       guide index of each strand in the groom
//!   length:f32*guides  rest:f32*2*guides   strand lengths and rest headings
//!   per frame: heading:f32*2*guides
//! ```
//!
//! All integers little-endian; pieces are indices among the file's pieces. Older readers skip
//! the section and open the project without the bake (as before this section existed).

use glam::{Vec2, Vec3};
use std::sync::Arc;

pub(crate) const VERSION: u8 = 1;
/// The most a `PBAK` section may hold once decompressed (2 GiB).
pub const MAX_BYTES: u64 = 2 << 30;

/// Positions stored as 16 bits per axis within the frame's bounding box.
#[derive(Clone, Debug, PartialEq)]
pub struct Quantized {
    pub lo: Vec3,
    pub step: Vec3,
    pub q: Vec<[u16; 3]>,
}

impl Quantized {
    pub fn new(points: &[Vec3]) -> Self {
        let (lo, hi) =
            points.iter().fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(l, h), p| (l.min(*p), h.max(*p)));
        let (lo, hi) = if points.is_empty() { (Vec3::ZERO, Vec3::ZERO) } else { (lo, hi) };
        let step = ((hi - lo) / 65535.0).max(Vec3::splat(1e-12));
        let q = points
            .iter()
            .map(|p| {
                let c = ((*p - lo) / step).round().clamp(Vec3::ZERO, Vec3::splat(65535.0));
                [c.x as u16, c.y as u16, c.z as u16]
            })
            .collect();
        Self { lo, step, q }
    }

    pub fn decode(&self) -> Vec<Vec3> {
        self.q.iter().map(|c| self.lo + Vec3::new(c[0] as f32, c[1] as f32, c[2] as f32) * self.step).collect()
    }

    pub fn len(&self) -> usize {
        self.q.len()
    }

    pub fn is_empty(&self) -> bool {
        self.q.is_empty()
    }

    pub fn bytes(&self) -> usize {
        self.q.len() * 6 + 24
    }
}

/// One cloth piece's frames after the first.
#[derive(Clone, Debug, PartialEq)]
pub struct ClothBake {
    pub piece: u32,
    pub frames: Arc<Vec<Quantized>>,
}

/// One hair piece's simulated guides and their headings, frames after the first.
#[derive(Clone, Debug, PartialEq)]
pub struct HairBake {
    pub piece: u32,
    /// Guide index (in the coat's groom) of each simulated strand.
    pub guides: Vec<u32>,
    /// Strand length in scene units.
    pub lengths: Vec<f32>,
    /// The groomed heading each strand started from.
    pub rest: Vec<Vec2>,
    /// Points per simulated strand.
    pub points: u32,
    pub frames: Arc<Vec<Vec<Vec2>>>,
}

/// A physics bake saved with the project.
#[derive(Clone, Debug, PartialEq)]
pub struct SavedBake {
    pub fps: u8,
    pub start: u32,
    /// The last frame baked (a stopped bake keeps what it finished).
    pub end: u32,
    pub cloth: Vec<ClothBake>,
    pub hair: Vec<HairBake>,
    /// The bake doesn't match the scene it is saved with (set by the reader, or by a writer
    /// that keeps an out-of-date bake).
    pub stale: bool,
}

impl SavedBake {
    pub fn frames(&self) -> u32 {
        self.end - self.start + 1
    }

    /// Bytes the frames take in memory (and roughly on disk before compression).
    pub fn bytes(&self) -> usize {
        self.cloth.iter().flat_map(|t| t.frames.iter().map(Quantized::bytes)).sum::<usize>()
            + self.hair.iter().map(|t| t.frames.iter().map(|f| f.len() * 8).sum::<usize>()).sum::<usize>()
    }

    pub(crate) fn encode(&self, stamp: u64) -> Vec<u8> {
        let mut out = Vec::with_capacity(32 + self.bytes() + 64 * (self.cloth.len() + self.hair.len()));
        let u32s = |out: &mut Vec<u8>, v: u32| out.extend_from_slice(&v.to_le_bytes());
        let f32s = |out: &mut Vec<u8>, v: f32| out.extend_from_slice(&v.to_le_bytes());
        out.extend_from_slice(&[VERSION, u8::from(self.stale), self.fps, 0]);
        u32s(&mut out, self.start);
        u32s(&mut out, self.end);
        out.extend_from_slice(&stamp.to_le_bytes());
        u32s(&mut out, self.cloth.len() as u32);
        u32s(&mut out, self.hair.len() as u32);
        for t in &self.cloth {
            u32s(&mut out, t.piece);
            u32s(&mut out, t.frames.first().map_or(0, Quantized::len) as u32);
            u32s(&mut out, t.frames.len() as u32);
            let n = t.frames.first().map_or(0, Quantized::len);
            for f in t.frames.iter() {
                for v in [f.lo, f.step] {
                    v.to_array().into_iter().for_each(|c| f32s(&mut out, c));
                }
                // Every frame of a track has the same point count; pad or cut to keep it so.
                for i in 0..n {
                    let c = f.q.get(i).copied().unwrap_or_default();
                    c.into_iter().for_each(|x| out.extend_from_slice(&x.to_le_bytes()));
                }
            }
        }
        for t in &self.hair {
            let g = t.guides.len();
            u32s(&mut out, t.piece);
            u32s(&mut out, g as u32);
            u32s(&mut out, t.points);
            u32s(&mut out, t.frames.len() as u32);
            t.guides.iter().for_each(|&x| u32s(&mut out, x));
            (0..g).for_each(|i| f32s(&mut out, t.lengths.get(i).copied().unwrap_or(0.0)));
            for i in 0..g {
                let r = t.rest.get(i).copied().unwrap_or_default();
                f32s(&mut out, r.x);
                f32s(&mut out, r.y);
            }
            for f in t.frames.iter() {
                for i in 0..g {
                    let d = f.get(i).copied().unwrap_or_default();
                    f32s(&mut out, d.x);
                    f32s(&mut out, d.y);
                }
            }
        }
        out
    }

    /// The bake and the stamp it was written with, or `None` if the section is damaged or
    /// from a newer version.
    pub(crate) fn decode(raw: &[u8], pieces: usize) -> Option<(Self, u64)> {
        let mut r = Bytes { raw, at: 0 };
        let [version, flags, fps, _] = r.take(4)? else { return None };
        if *version != VERSION {
            return None;
        }
        let (start, end, stamp) = (r.u32()?, r.u32()?, r.u64()?);
        if end < start || end - start > crate::physics::MAX_FRAMES {
            return None;
        }
        let frames = (end - start) as usize;
        let (cloth_n, hair_n) = (r.u32()? as usize, r.u32()? as usize);
        if cloth_n + hair_n > crate::physics::MAX_ROLES {
            return None;
        }
        let mut cloth = Vec::with_capacity(cloth_n);
        for _ in 0..cloth_n {
            let (piece, n, count) = (r.u32()?, r.u32()? as usize, r.u32()? as usize);
            if count != frames || piece as usize >= pieces {
                return None;
            }
            // Check the size before allocating.
            if r.left() < count.checked_mul(24 + n.checked_mul(6)?)? {
                return None;
            }
            let mut list = Vec::with_capacity(count);
            for _ in 0..count {
                let lo = r.vec3()?;
                let step = r.vec3()?;
                let body = r.take(n * 6)?;
                let q = body
                    .as_chunks::<6>()
                    .0
                    .iter()
                    .map(|c| [0, 2, 4].map(|k| u16::from_le_bytes([c[k], c[k + 1]])))
                    .collect();
                if !(lo.is_finite() && step.is_finite()) {
                    return None;
                }
                list.push(Quantized { lo, step, q });
            }
            cloth.push(ClothBake { piece, frames: Arc::new(list) });
        }
        let mut hair = Vec::with_capacity(hair_n);
        for _ in 0..hair_n {
            let (piece, g, points, count) = (r.u32()?, r.u32()? as usize, r.u32()?, r.u32()? as usize);
            if count != frames || piece as usize >= pieces || !(2..=256).contains(&points) {
                return None;
            }
            if r.left() < g.checked_mul(16)?.checked_add(count.checked_mul(g.checked_mul(8)?)?)? {
                return None;
            }
            let guides = (0..g).map(|_| r.u32()).collect::<Option<Vec<_>>>()?;
            let lengths = (0..g).map(|_| r.f32()).collect::<Option<Vec<_>>>()?;
            let rest = (0..g).map(|_| r.vec2()).collect::<Option<Vec<_>>>()?;
            let mut list = Vec::with_capacity(count);
            for _ in 0..count {
                list.push((0..g).map(|_| r.vec2()).collect::<Option<Vec<_>>>()?);
            }
            hair.push(HairBake { piece, guides, lengths, rest, points, frames: Arc::new(list) });
        }
        if r.left() != 0 {
            return None;
        }
        Some((SavedBake { fps: *fps, start, end, cloth, hair, stale: flags & 1 != 0 }, stamp))
    }
}

struct Bytes<'a> {
    raw: &'a [u8],
    at: usize,
}

impl<'a> Bytes<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let s = self.raw.get(self.at..self.at.checked_add(n)?)?;
        self.at += n;
        Some(s)
    }
    fn left(&self) -> usize {
        self.raw.len() - self.at
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }
    fn f32(&mut self) -> Option<f32> {
        Some(f32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
    fn vec2(&mut self) -> Option<Vec2> {
        Some(Vec2::new(self.f32()?, self.f32()?))
    }
    fn vec3(&mut self) -> Option<Vec3> {
        Some(Vec3::new(self.f32()?, self.f32()?, self.f32()?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::physics::{ClothRole, HairRole, Physics, Role};
    use crate::{Piece, Scene, format};
    use oxy_mesh::primitives::{icosphere, plane};

    /// A scene with a towel (cloth) and a ball (hair role), and a bake of `frames` frames.
    fn sample(frames: u32) -> (Scene, SavedBake) {
        let mut scene = Scene::new(Piece::new("Ball", icosphere(2, 0.5)));
        scene.pieces.push(Piece::new("Towel", plane(12, 1.0)));
        let mut physics = Physics::<u64> { start: 5, end: 4 + frames, ..Default::default() };
        physics.set_role(scene.pieces[1].id, Role::Cloth(ClothRole::default()));
        physics.set_role(scene.pieces[0].id, Role::Hair(HairRole::default()));
        scene.physics = Some(physics);
        let rest = scene.pieces[1].mesh.positions.clone();
        let cloth = (1..frames)
            .map(|k| {
                let moved: Vec<Vec3> =
                    rest.iter().map(|p| *p + Vec3::new(0.0, -0.01 * k as f32 * p.x.abs(), 0.003 * k as f32)).collect();
                Quantized::new(&moved)
            })
            .collect();
        let guides = vec![0, 3, 7];
        let hair =
            (1..frames).map(|k| guides.iter().map(|&g| Vec2::new(0.01 * k as f32, g as f32 * 0.1)).collect()).collect();
        let bake = SavedBake {
            fps: 24,
            start: 5,
            end: 4 + frames,
            cloth: vec![ClothBake { piece: 1, frames: Arc::new(cloth) }],
            hair: vec![HairBake {
                piece: 0,
                guides,
                lengths: vec![0.1, 0.2, 0.3],
                rest: vec![Vec2::ZERO, Vec2::X * 0.5, Vec2::Y * 0.25],
                points: 8,
                frames: Arc::new(hair),
            }],
            stale: false,
        };
        (scene, bake)
    }

    #[test]
    fn a_bake_round_trips_through_a_project_file_and_stays_current() {
        let (scene, bake) = sample(30);
        let mut data = scene.to_data();
        data.physics_bake = Some(bake.clone());
        let bytes = format::encode(&data);
        let file = format::decode(&bytes).unwrap();
        let back = file.physics_bake.as_ref().expect("bake kept");
        assert_eq!(*back, bake, "frames come back bit for bit");
        assert!(!back.stale);
        assert_eq!(file, data);
        // The positions decode to within one quantization step of what was baked.
        let rest = &scene.pieces[1].mesh.positions;
        let decoded = back.cloth[0].frames[10].decode();
        let expect: Vec<Vec3> = rest.iter().map(|p| *p + Vec3::new(0.0, -0.11 * p.x.abs(), 0.033)).collect();
        for (a, b) in decoded.iter().zip(&expect) {
            assert!(a.distance(*b) < 1e-4, "{a} vs {b}");
        }
    }

    #[test]
    fn a_bake_of_changed_geometry_or_settings_opens_stale() {
        let (scene, bake) = sample(6);
        let mut data = scene.to_data();
        data.physics_bake = Some(bake.clone());
        let bytes = format::encode(&data);
        // Change the stamp the file was written with: the reader sees a mismatch.
        let tag = bytes.windows(4).rposition(|t| t == b"PBAK").unwrap();
        let mut raw = bake.encode(12345);
        raw[1] = 0;
        let packed = lz4_flex::block::compress(&raw);
        let mut edited = bytes[..tag].to_vec();
        edited.extend_from_slice(b"PBAK");
        edited.extend_from_slice(&(raw.len() as u64).to_le_bytes());
        edited.extend_from_slice(&(packed.len() as u64).to_le_bytes());
        edited.extend_from_slice(&crc32fast::hash(&raw).to_le_bytes());
        edited.extend_from_slice(&packed);
        let file = format::decode(&edited).unwrap();
        assert!(file.physics_bake.as_ref().unwrap().stale, "a stamp that doesn't match opens stale");
        // Moving a point of the towel changes the stamp too.
        let mut moved = data.clone();
        moved.pieces[1].mesh.positions[3].y += 0.5;
        assert_ne!(format::bake_stamp(&moved), format::bake_stamp(&data));
        let mut windier = data.clone();
        windier.physics.as_mut().unwrap().wind_speed += 1.0;
        assert_ne!(format::bake_stamp(&windier), format::bake_stamp(&data));
        let mut hidden = data.clone();
        hidden.pieces[0].visible = false;
        assert_ne!(format::bake_stamp(&hidden), format::bake_stamp(&data));
        // A bake written stale stays stale.
        let mut stale = data.clone();
        stale.physics_bake.as_mut().unwrap().stale = true;
        assert!(format::decode(&format::encode(&stale)).unwrap().physics_bake.unwrap().stale);
    }

    #[test]
    fn older_readers_and_damage_drop_only_the_bake() {
        let (scene, bake) = sample(8);
        let mut data = scene.to_data();
        data.physics_bake = Some(bake);
        let bytes = format::encode(&data);
        let tag = bytes.windows(4).rposition(|t| t == b"PBAK").unwrap();
        // An older reader doesn't know the tag: it skips it.
        let mut renamed = bytes.clone();
        renamed[tag..tag + 4].copy_from_slice(b"PBAX");
        let old = format::decode(&renamed).unwrap();
        assert!(old.physics_bake.is_none());
        assert_eq!(old.pieces, data.pieces);
        assert_eq!(old.physics, data.physics);
        // A bad checksum drops only the bake.
        let mut damaged = bytes.clone();
        let last = damaged.len() - 3;
        damaged[last] ^= 0x55;
        let file = format::decode(&damaged).unwrap();
        assert!(file.physics_bake.is_none());
        assert_eq!(file.pieces, data.pieces);
        // A project without a bake has no section, and one from before this section opens.
        let plain = format::encode(&scene.to_data());
        assert!(!plain.windows(4).any(|t| t == b"PBAK"));
        assert!(format::decode(&plain).unwrap().physics_bake.is_none());
    }

    #[test]
    fn decode_rejects_damage_without_panicking() {
        let (_, bake) = sample(5);
        let raw = bake.encode(7);
        let (back, stamp) = SavedBake::decode(&raw, 2).unwrap();
        assert_eq!((back, stamp), (bake.clone(), 7));
        for cut in [0, 3, 20, raw.len() / 2, raw.len() - 1] {
            assert!(SavedBake::decode(&raw[..cut], 2).is_none(), "cut at {cut}");
        }
        let mut longer = raw.clone();
        longer.push(0);
        assert!(SavedBake::decode(&longer, 2).is_none());
        let mut newer = raw.clone();
        newer[0] = 2;
        assert!(SavedBake::decode(&newer, 2).is_none());
        // A track on a piece the file doesn't have.
        assert!(SavedBake::decode(&raw, 1).is_none());
        // A huge count can't make the reader allocate.
        let mut huge = raw.clone();
        huge[28..32].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(SavedBake::decode(&huge, 2).is_none());
    }

    #[test]
    fn the_saved_bake_is_compact() {
        // 120 frames of a 13×13 towel and 3 guides: 6 bytes a point a frame before LZ4.
        let (scene, bake) = sample(120);
        let points = scene.pieces[1].mesh.positions.len();
        let raw = bake.encode(0);
        let expected = 119 * (24 + 6 * points) + 119 * 3 * 8;
        assert!(raw.len() < expected + 200, "{} vs {expected}", raw.len());
        let mut data = scene.to_data();
        let without = format::encode(&data).len();
        data.physics_bake = Some(bake);
        let with = format::encode(&data).len();
        // LZ4 on top; at most the raw size plus framing.
        assert!(with - without <= raw.len() + 64, "{} extra bytes for {} raw", with - without, raw.len());
    }
}
