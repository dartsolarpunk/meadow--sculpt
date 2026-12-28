//! Blender `.blend` import: the mesh objects of a Blender file, read without Blender.
//!
//! Written from Blender's public descriptions of the file format, not from Blender's source
//! (which is GPL; see docs/CLEAN_ROOM.md): "The mystery of the blend" (doc/blender_file_format
//! in Blender's repository, the classic header, block headers and SDNA) and the Blender 5.0
//! release notes (Core: "the .blend file format changed to support larger buffers ... affects
//! the file header and the header of each block").
//!
//! A `.blend` is a memory dump of Blender's data with a catalogue of its own structures:
//!
//! ```text
//! file      := [zstd or gzip wrapper] header block* "ENDB"-block
//! header    := "BLENDER" ptr:('_' 4 bytes | '-' 8 bytes) endian:('v' little | 'V' big) version:3 digits
//!                                                                         (12 bytes, up to 4.x)
//!            | "BLENDER" size:"17" '-' format:"01" 'v' version:4 digits   (17 bytes, 5.0 and later)
//! block     := code:4 len:i32 old:ptr sdna:i32 nr:i32 data:len          (classic, 20 or 24 bytes)
//!            | code:4 sdna:i32 old:u64 len:i64 nr:i64 data:len          (format 01, 32 bytes)
//! DNA1 data := "SDNA" "NAME" n:i32 name\0*n (pad 4) "TYPE" n:i32 type\0*n (pad 4)
//!              "TLEN" len:u16*types (pad 4) "STRC" n:i32 (type:u16 fields:u16 (type:u16 name:u16)*fields)*n
//! ```
//!
//! `old` is the address the block had in Blender's memory; pointers inside blocks hold such
//! addresses, so a pointer is followed by finding the block whose `old` it is. The SDNA
//! (block `DNA1`) gives every structure's fields with C-style names (`*data` a pointer,
//! `co[3]` an array), and from those and the type sizes, their offsets: so one generic reader
//! works across Blender versions as fields come and go.
//!
//! What is read: every object of mesh type (`OB` blocks whose `type` is 1) with its mesh (`ME`
//! block): point positions (the generic attribute "position" of Blender 3.5 and later, or the
//! older `MVert` array), faces (the face offsets and the ".corner_vert" attribute of 3.6+, or
//! the older `MPoly`/`MLoop` arrays), the first UV map (a 2D float corner attribute that isn't
//! internal), and the object's location, rotation and scale with its parents. Blender is Z-up
//! and Meadow is Y-up like glTF, so points are turned the way Blender's glTF exporter turns
//! them: (x, y, z) becomes (x, z, -y). Modifiers, shape keys, materials and linked libraries
//! are not applied.

use crate::{Error, Result};
use glam::{Mat4, Quat, Vec2, Vec3};
use oxy_mesh::Mesh;
use std::collections::HashMap;

fn err(msg: impl Into<String>) -> Error {
    Error::Format(msg.into())
}

/// Most pieces made from one file, and points or corners in one mesh.
const MAX_OBJECTS: usize = 10_000;
const MAX_ELEMENTS: usize = 200_000_000;
/// A decompressed file may be at most this big (4 GiB).
const MAX_FILE: usize = 4 << 30;

/// The header of a `.blend`, as read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlendHeader {
    pub pointer_size: usize,
    pub little_endian: bool,
    /// Blender's version that wrote the file, e.g. 405 for 4.5, 500 for 5.0.
    pub version: u32,
    /// 0: the classic block headers; 1: the 64-bit block headers of Blender 5.0+.
    pub format: u32,
    /// Bytes before the first block.
    pub size: usize,
    /// The file was compressed (zstd or gzip).
    pub compressed: bool,
}

/// Undo the zstd (Blender 3.0+) or gzip (older) compression of a saved `.blend`.
fn decompress(bytes: &[u8]) -> Result<(Vec<u8>, bool)> {
    if bytes.starts_with(&[0x28, 0xB5, 0x2F, 0xFD]) {
        // Blender writes several zstd frames (so it can seek) and a skippable frame with the
        // seek table at the end (RFC 8878 §3.1.2): decode every frame, skip skippable ones.
        use std::io::Read;
        let mut out = Vec::new();
        let mut src = bytes;
        while src.len() >= 4 {
            let magic = u32::from_le_bytes([src[0], src[1], src[2], src[3]]);
            if magic & 0xFFFF_FFF0 == 0x184D_2A50 {
                let size = src.get(4..8).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]) as usize);
                let skip = size.and_then(|n| n.checked_add(8)).ok_or_else(|| err("zstd: cut short"))?;
                src = src.get(skip..).ok_or_else(|| err("zstd: cut short"))?;
                continue;
            }
            let left = (MAX_FILE + 1 - out.len().min(MAX_FILE)) as u64;
            let decoder = ruzstd::decoding::StreamingDecoder::new(&mut src).map_err(|e| err(format!("zstd: {e}")))?;
            decoder.take(left).read_to_end(&mut out).map_err(|e| err(format!("zstd: {e}")))?;
            if out.len() > MAX_FILE {
                return Err(err("the .blend file is too large"));
            }
        }
        return Ok((out, true));
    }
    if bytes.starts_with(&[0x1F, 0x8B, 8]) {
        // RFC 1952: a 10-byte header, then optional fields by flag.
        let flags = *bytes.get(3).ok_or_else(|| err("gzip header cut short"))?;
        let mut at = 10;
        if flags & 4 != 0 {
            let n = bytes.get(at..at + 2).ok_or_else(|| err("gzip header cut short"))?;
            at += 2 + u16::from_le_bytes([n[0], n[1]]) as usize;
        }
        for bit in [8, 16] {
            if flags & bit != 0 {
                let end = bytes.get(at..).and_then(|b| b.iter().position(|&c| c == 0));
                at += end.ok_or_else(|| err("gzip header cut short"))? + 1;
            }
        }
        if flags & 2 != 0 {
            at += 2;
        }
        let body = bytes.get(at..).ok_or_else(|| err("gzip header cut short"))?;
        let out = miniz_oxide::inflate::decompress_to_vec_with_limit(body, MAX_FILE)
            .map_err(|e| err(format!("gzip: {e:?}")))?;
        return Ok((out, true));
    }
    Ok((bytes.to_vec(), false))
}

fn parse_header(b: &[u8]) -> Result<BlendHeader> {
    if !b.starts_with(b"BLENDER") || b.len() < 12 {
        return Err(err("not a Blender file"));
    }
    let digits = |s: &[u8]| -> Option<u32> {
        s.iter().try_fold(0u32, |n, c| c.is_ascii_digit().then(|| n * 10 + u32::from(c - b'0')))
    };
    if b[7].is_ascii_digit() {
        // "BLENDER" size(2) '-' format(2) endian version(4).
        let size = digits(&b[7..9]).ok_or_else(|| err("bad .blend header"))? as usize;
        if size != 17 || b.len() < 17 || b[9] != b'-' {
            return Err(err(format!("unsupported .blend header (size {size})")));
        }
        let format = digits(&b[10..12]).ok_or_else(|| err("bad .blend header"))?;
        if format != 1 {
            return Err(err(format!(".blend file format {format} is newer than Meadow Sculpt reads")));
        }
        let little_endian = match b[12] {
            b'v' => true,
            b'V' => false,
            _ => return Err(err("bad .blend header")),
        };
        let version = digits(&b[13..17]).ok_or_else(|| err("bad .blend header"))?;
        return Ok(BlendHeader { pointer_size: 8, little_endian, version, format, size: 17, compressed: false });
    }
    let pointer_size = match b[7] {
        b'_' => 4,
        b'-' => 8,
        _ => return Err(err("bad .blend header")),
    };
    let little_endian = match b[8] {
        b'v' => true,
        b'V' => false,
        _ => return Err(err("bad .blend header")),
    };
    let version = digits(&b[9..12]).ok_or_else(|| err("bad .blend header"))?;
    Ok(BlendHeader { pointer_size, little_endian, version, format: 0, size: 12, compressed: false })
}

#[derive(Debug, Clone)]
struct Block {
    code: [u8; 4],
    sdna: usize,
    old: u64,
    start: usize,
    len: usize,
}

#[derive(Debug, Clone)]
struct Field {
    name: String,
    ty: usize,
    pointer: bool,
    count: usize,
    offset: usize,
    size: usize,
}

#[derive(Debug, Clone)]
struct StructDef {
    ty: usize,
    size: usize,
    fields: Vec<Field>,
}

#[derive(Debug, Default)]
struct Dna {
    types: Vec<String>,
    structs: Vec<StructDef>,
    struct_of_type: HashMap<usize, usize>,
    struct_by_name: HashMap<String, usize>,
}

/// A parsed file: its bytes, blocks and catalogue.
struct Blend {
    header: BlendHeader,
    data: Vec<u8>,
    blocks: Vec<Block>,
    by_address: HashMap<u64, usize>,
    dna: Dna,
}

impl Blend {
    fn parse(bytes: &[u8]) -> Result<Self> {
        let (data, compressed) = decompress(bytes)?;
        let mut header = parse_header(&data)?;
        header.compressed = compressed;
        let le = header.little_endian;
        let r32 = |b: &[u8]| -> u32 {
            let a = [b[0], b[1], b[2], b[3]];
            if le { u32::from_le_bytes(a) } else { u32::from_be_bytes(a) }
        };
        let r64 = |b: &[u8]| -> u64 {
            let a: [u8; 8] = b[..8].try_into().expect("8 bytes");
            if le { u64::from_le_bytes(a) } else { u64::from_be_bytes(a) }
        };
        let ptr = |b: &[u8]| -> u64 { if header.pointer_size == 8 { r64(b) } else { u64::from(r32(b)) } };
        let head_len = if header.format == 1 { 32 } else { 16 + header.pointer_size };
        let mut blocks = Vec::new();
        let mut at = header.size;
        let mut ended = false;
        while at + head_len <= data.len() {
            let h = &data[at..at + head_len];
            let code: [u8; 4] = h[..4].try_into().expect("4 bytes");
            let (sdna, old, len, nr) = if header.format == 1 {
                (r32(&h[4..]) as usize, r64(&h[8..]), r64(&h[16..]), r64(&h[24..]))
            } else {
                let p = header.pointer_size;
                (r32(&h[8 + p..]) as usize, ptr(&h[8..]), u64::from(r32(&h[4..])), u64::from(r32(&h[12 + p..])))
            };
            let start = at + head_len;
            let len = usize::try_from(len).map_err(|_| err("a .blend block is too large"))?;
            if start.checked_add(len).is_none_or(|end| end > data.len()) {
                return Err(err("a .blend block runs past the end of the file"));
            }
            if &code == b"ENDB" {
                ended = true;
                break;
            }
            let _ = nr;
            blocks.push(Block { code, sdna, old, start, len });
            at = start + len;
        }
        if !ended {
            return Err(err("the .blend file is cut short (no end block)"));
        }
        let dna_block =
            blocks.iter().find(|b| &b.code == b"DNA1").ok_or_else(|| err("the .blend file has no catalogue (DNA1)"))?;
        let dna = parse_dna(&data[dna_block.start..dna_block.start + dna_block.len], le, header.pointer_size)?;
        let by_address = blocks.iter().enumerate().filter(|(_, b)| b.old != 0).map(|(i, b)| (b.old, i)).collect();
        Ok(Blend { header, data, blocks, by_address, dna })
    }

    fn bytes(&self, block: &Block) -> &[u8] {
        &self.data[block.start..block.start + block.len]
    }

    fn block_at(&self, address: u64) -> Option<&Block> {
        self.by_address.get(&address).map(|&i| &self.blocks[i])
    }

    /// The structure stored at `address` (the start of a block), as a view.
    fn deref(&self, address: u64) -> Option<View<'_>> {
        let block = self.block_at(address)?;
        let def = self.dna.structs.get(block.sdna)?;
        let bytes = self.bytes(block);
        (bytes.len() >= def.size).then_some(View { blend: self, def, bytes: &bytes[..def.size] })
    }

    fn u32(&self, b: &[u8]) -> u32 {
        let a = [b[0], b[1], b[2], b[3]];
        if self.header.little_endian { u32::from_le_bytes(a) } else { u32::from_be_bytes(a) }
    }

    fn f32(&self, b: &[u8]) -> f32 {
        f32::from_bits(self.u32(b))
    }

    fn ptr(&self, b: &[u8]) -> u64 {
        if self.header.pointer_size == 8 {
            let a: [u8; 8] = b[..8].try_into().expect("8 bytes");
            if self.header.little_endian { u64::from_le_bytes(a) } else { u64::from_be_bytes(a) }
        } else {
            u64::from(self.u32(b))
        }
    }

    /// `count` values of `elem` bytes from the block at `address`.
    fn array(&self, address: u64, elem: usize, count: usize) -> Option<&[u8]> {
        if address == 0 || count > MAX_ELEMENTS {
            return None;
        }
        let block = self.block_at(address)?;
        self.bytes(block).get(..elem.checked_mul(count)?)
    }

    fn floats(&self, address: u64, count: usize) -> Option<Vec<f32>> {
        Some(self.array(address, 4, count)?.as_chunks::<4>().0.iter().map(|c| self.f32(c)).collect())
    }

    fn ints(&self, address: u64, count: usize) -> Option<Vec<u32>> {
        Some(self.array(address, 4, count)?.as_chunks::<4>().0.iter().map(|c| self.u32(c)).collect())
    }
}

fn parse_dna(b: &[u8], le: bool, pointer_size: usize) -> Result<Dna> {
    let mut at = 0usize;
    let bad = || err("the .blend catalogue (DNA1) is damaged");
    let take = |at: &mut usize, n: usize| -> Result<&[u8]> {
        let s = b.get(*at..at.checked_add(n).ok_or_else(bad)?).ok_or_else(bad)?;
        *at += n;
        Ok(s)
    };
    let i32_at = |s: &[u8]| -> usize {
        let a = [s[0], s[1], s[2], s[3]];
        (if le { u32::from_le_bytes(a) } else { u32::from_be_bytes(a) }) as usize
    };
    let u16_at = |s: &[u8]| -> usize {
        let a = [s[0], s[1]];
        (if le { u16::from_le_bytes(a) } else { u16::from_be_bytes(a) }) as usize
    };
    let align = |at: &mut usize| *at = at.next_multiple_of(4);
    if take(&mut at, 4)? != b"SDNA" || take(&mut at, 4)? != b"NAME" {
        return Err(bad());
    }
    let strings = |at: &mut usize, n: usize| -> Result<Vec<String>> {
        let mut out = Vec::with_capacity(n.min(1 << 16));
        for _ in 0..n {
            let rest = b.get(*at..).ok_or_else(bad)?;
            let end = rest.iter().position(|&c| c == 0).ok_or_else(bad)?;
            out.push(String::from_utf8_lossy(&rest[..end]).into_owned());
            *at += end + 1;
        }
        Ok(out)
    };
    let n = i32_at(take(&mut at, 4)?);
    if n > 1 << 20 {
        return Err(bad());
    }
    let names = strings(&mut at, n)?;
    align(&mut at);
    if take(&mut at, 4)? != b"TYPE" {
        return Err(bad());
    }
    let n = i32_at(take(&mut at, 4)?);
    if n > 1 << 20 {
        return Err(bad());
    }
    let types = strings(&mut at, n)?;
    align(&mut at);
    if take(&mut at, 4)? != b"TLEN" {
        return Err(bad());
    }
    let lengths: Vec<u16> =
        take(&mut at, 2 * types.len())?.as_chunks::<2>().0.iter().map(|c| u16_at(c) as u16).collect();
    align(&mut at);
    if take(&mut at, 4)? != b"STRC" {
        return Err(bad());
    }
    let n = i32_at(take(&mut at, 4)?);
    if n > 1 << 20 {
        return Err(bad());
    }
    let mut raw = Vec::with_capacity(n);
    for _ in 0..n {
        let h = take(&mut at, 4)?;
        let (ty, count) = (u16_at(h), u16_at(&h[2..]));
        let fields = take(&mut at, 4 * count)?;
        raw.push((ty, fields.as_chunks::<4>().0.iter().map(|f| (u16_at(f), u16_at(&f[2..]))).collect::<Vec<_>>()));
    }
    let mut structs = Vec::with_capacity(raw.len());
    for (ty, fields) in raw {
        let mut offset = 0;
        let mut out = Vec::with_capacity(fields.len());
        for (fty, fname) in fields {
            let full = names.get(fname).ok_or_else(bad)?;
            let ty_len = *lengths.get(fty).ok_or_else(bad)? as usize;
            let pointer = full.starts_with('*') || full.starts_with("(*");
            // Array sizes: every [n] multiplies.
            let mut count = 1usize;
            let mut rest = full.as_str();
            while let Some(open) = rest.find('[') {
                let close = rest[open..].find(']').ok_or_else(bad)? + open;
                count = count.saturating_mul(rest[open + 1..close].parse::<usize>().unwrap_or(1));
                rest = &rest[close + 1..];
            }
            let name: String =
                full.trim_start_matches("(*").trim_start_matches('*').split(['[', ')']).next().unwrap_or("").to_owned();
            let size = (if pointer { pointer_size } else { ty_len }).saturating_mul(count);
            out.push(Field { name, ty: fty, pointer, count, offset, size });
            offset += size;
        }
        let size = *lengths.get(ty).ok_or_else(bad)? as usize;
        if offset != size {
            log::warn!(".blend catalogue: {} adds up to {offset} bytes, not {size}", types[ty]);
        }
        structs.push(StructDef { ty, size, fields: out });
    }
    let struct_of_type = structs.iter().enumerate().map(|(i, s)| (s.ty, i)).collect();
    let struct_by_name = structs.iter().enumerate().map(|(i, s)| (types[s.ty].clone(), i)).collect();
    Ok(Dna { types, structs, struct_of_type, struct_by_name })
}

/// One structure's bytes and its layout.
#[derive(Clone, Copy)]
struct View<'a> {
    blend: &'a Blend,
    def: &'a StructDef,
    bytes: &'a [u8],
}

impl<'a> View<'a> {
    fn field(&self, name: &str) -> Option<&'a Field> {
        self.def.fields.iter().find(|f| f.name == name)
    }

    fn first<'n>(&self, names: &[&'n str]) -> Option<&'a Field> {
        names.iter().find_map(|n| self.field(n))
    }

    fn raw(&self, f: &Field) -> &'a [u8] {
        &self.bytes[f.offset..f.offset + f.size]
    }

    fn type_name(&self, f: &Field) -> &'a str {
        &self.blend.dna.types[f.ty]
    }

    /// An integer field (char, short, int, int64 and their unsigned forms).
    fn int(&self, names: &[&str]) -> Option<i64> {
        let f = self.first(names)?;
        if f.pointer {
            return None;
        }
        let b = self.raw(f);
        let le = self.blend.header.little_endian;
        Some(match (self.type_name(f), f.size / f.count.max(1)) {
            ("char" | "int8_t", _) => b[0] as i8 as i64,
            ("uchar" | "uint8_t", _) => b[0] as i64,
            (_, 2) => {
                let a = [b[0], b[1]];
                if le { i16::from_le_bytes(a) as i64 } else { i16::from_be_bytes(a) as i64 }
            }
            (_, 4) => self.blend.u32(b) as i32 as i64,
            (_, 8) => {
                let a: [u8; 8] = b[..8].try_into().ok()?;
                if le { i64::from_le_bytes(a) } else { i64::from_be_bytes(a) }
            }
            _ => return None,
        })
    }

    fn floats(&self, names: &[&str]) -> Option<Vec<f32>> {
        let f = self.first(names)?;
        (self.type_name(f) == "float" && !f.pointer)
            .then(|| self.raw(f).as_chunks::<4>().0.iter().map(|c| self.blend.f32(c)).collect())
    }

    fn ptr(&self, names: &[&str]) -> Option<u64> {
        let f = self.first(names)?;
        f.pointer.then(|| self.blend.ptr(self.raw(f)))
    }

    fn string(&self, names: &[&str]) -> Option<String> {
        let f = self.first(names)?;
        let b = self.raw(f);
        let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
        Some(String::from_utf8_lossy(&b[..end]).into_owned())
    }

    /// A field that is itself a structure.
    fn sub(&self, names: &[&str]) -> Option<View<'a>> {
        let f = self.first(names)?;
        if f.pointer {
            return None;
        }
        let def = &self.blend.dna.structs[*self.blend.dna.struct_of_type.get(&f.ty)?];
        Some(View { blend: self.blend, def, bytes: self.raw(f).get(..def.size)? })
    }
}

/// A CustomData layer (Blender up to 4.x) or a stored attribute (5.0+): its name, type
/// number, data address and element size (from the data block's size).
struct Layer {
    name: String,
    kind: i64,
    data: u64,
    elem: usize,
    /// From the attribute storage of Blender 5.0+ (its type numbers differ).
    stored: bool,
}

/// The attributes of one domain (0 points, 2 faces, 3 corners) in Blender 5.0+'s
/// `AttributeStorage`: `Attribute { char *name; short data_type; int8 domain; int8
/// storage_type; void *data }`, with array storage (`storage_type` 0) pointing at an
/// `AttributeArray { void *data; ...; int64 size }`. Field names come from the file's SDNA.
fn stored_attributes(view: Option<View<'_>>, domain: i64, count: usize) -> Vec<Layer> {
    let Some(st) = view else { return Vec::new() };
    let blend = st.blend;
    let (Some(address), Some(total)) = (st.ptr(&["dna_attributes"]), st.int(&["dna_attributes_num"])) else {
        return Vec::new();
    };
    let Some(block) = blend.block_at(address) else { return Vec::new() };
    let Some(def) = blend.dna.structs.get(block.sdna) else { return Vec::new() };
    let bytes = blend.bytes(block);
    (0..total.clamp(0, 4096) as usize)
        .filter_map(|i| {
            let a = View { blend, def, bytes: bytes.get(i * def.size..(i + 1) * def.size)? };
            if a.int(&["domain"])? != domain || a.int(&["storage_type"]).unwrap_or(0) != 0 {
                return None;
            }
            let name = a.ptr(&["name"]).and_then(|p| blend.block_at(p)).map(|b| {
                let s = blend.bytes(b);
                String::from_utf8_lossy(&s[..s.iter().position(|&c| c == 0).unwrap_or(s.len())]).into_owned()
            })?;
            let array = blend.deref(a.ptr(&["data"])?)?;
            let data = array.ptr(&["data"])?;
            let elem = blend.block_at(data).map_or(0, |b| b.len.checked_div(count).unwrap_or(0));
            Some(Layer { name, kind: a.int(&["data_type"]).unwrap_or(-1), data, elem, stored: true })
        })
        .collect()
}

fn layers(view: Option<View<'_>>, count: usize) -> Vec<Layer> {
    let Some(cd) = view else { return Vec::new() };
    let blend = cd.blend;
    let (Some(address), Some(total)) = (cd.ptr(&["layers"]), cd.int(&["totlayer"])) else { return Vec::new() };
    let Some(def) = blend.dna.struct_by_name.get("CustomDataLayer").map(|&i| &blend.dna.structs[i]) else {
        return Vec::new();
    };
    let Some(block) = blend.block_at(address) else { return Vec::new() };
    let bytes = blend.bytes(block);
    (0..total.clamp(0, 4096) as usize)
        .filter_map(|i| {
            let b = bytes.get(i * def.size..(i + 1) * def.size)?;
            let v = View { blend, def, bytes: b };
            let data = v.ptr(&["data"])?;
            let elem = blend.block_at(data).map_or(0, |b| b.len.checked_div(count).unwrap_or(0));
            Some(Layer {
                name: v.string(&["name"]).unwrap_or_default(),
                kind: v.int(&["type"]).unwrap_or(-1),
                data,
                elem,
                stored: false,
            })
        })
        .collect()
}

/// Blender's Z-up to Meadow's (and glTF's) Y-up.
const Z_UP_TO_Y_UP: Mat4 = Mat4::from_cols_array(&[
    1.0, 0.0, 0.0, 0.0, //
    0.0, 0.0, -1.0, 0.0, //
    0.0, 1.0, 0.0, 0.0, //
    0.0, 0.0, 0.0, 1.0,
]);

/// An object's own transform from its location, rotation (in its rotation mode) and scale.
fn local_matrix(ob: &View<'_>) -> Mat4 {
    let v3 =
        |names: &[&str], d: Vec3| ob.floats(names).filter(|v| v.len() >= 3).map_or(d, |v| Vec3::new(v[0], v[1], v[2]));
    let loc = v3(&["loc"], Vec3::ZERO) + v3(&["dloc"], Vec3::ZERO);
    let scale = v3(&["scale", "size"], Vec3::ONE) * v3(&["dscale"], Vec3::ONE);
    let mode = ob.int(&["rotmode"]).unwrap_or(1);
    let rot = match mode {
        0 => ob
            .floats(&["quat"])
            .filter(|q| q.len() == 4)
            .map_or(Quat::IDENTITY, |q| Quat::from_xyzw(q[1], q[2], q[3], q[0]).normalize()),
        -1 => {
            let axis = v3(&["rotAxis"], Vec3::Y);
            let angle = ob.floats(&["rotAngle"]).and_then(|a| a.first().copied()).unwrap_or(0.0);
            Quat::from_axis_angle(axis.try_normalize().unwrap_or(Vec3::Y), angle)
        }
        m => {
            let e = v3(&["rot"], Vec3::ZERO);
            // Blender's euler modes 1..=6 name the axes in the order they are applied.
            let order: [usize; 3] = match m {
                2 => [0, 2, 1],
                3 => [1, 0, 2],
                4 => [1, 2, 0],
                5 => [2, 0, 1],
                6 => [2, 1, 0],
                _ => [0, 1, 2],
            };
            let axis = |i: usize| Quat::from_axis_angle([Vec3::X, Vec3::Y, Vec3::Z][i], e[i]);
            axis(order[2]) * axis(order[1]) * axis(order[0])
        }
    };
    Mat4::from_scale_rotation_translation(scale, rot, loc)
}

fn matrix(ob: &View<'_>, names: &[&str]) -> Option<Mat4> {
    let m = ob.floats(names)?;
    (m.len() == 16 && m.iter().all(|x| x.is_finite())).then(|| Mat4::from_cols_slice(&m))
}

/// An object's world matrix: its own transform under its parents'.
fn world_matrix(ob: &View<'_>, depth: usize) -> Mat4 {
    let own = local_matrix(ob);
    let parent = ob.ptr(&["parent"]).filter(|&p| p != 0).and_then(|p| ob.blend.deref(p));
    match parent {
        Some(parent) if depth < 64 => {
            let inverse = matrix(ob, &["parentinv"]).unwrap_or(Mat4::IDENTITY);
            world_matrix(&parent, depth + 1) * inverse * own
        }
        _ => own,
    }
}

/// One mesh's points, triangles and corner UVs (in Blender's space and point order).
struct MeshParts {
    positions: Vec<Vec3>,
    /// Polygons as corner lists.
    faces: Vec<Vec<u32>>,
    /// UV per corner, in the order of `faces`' corners.
    uvs: Option<Vec<Vec2>>,
}

fn read_mesh(me: &View<'_>) -> Result<MeshParts> {
    let blend = me.blend;
    let verts = me.int(&["totvert", "verts_num"]).unwrap_or(0).max(0) as usize;
    let faces_n = me.int(&["totpoly", "faces_num"]).unwrap_or(0).max(0) as usize;
    let corners = me.int(&["totloop", "corners_num"]).unwrap_or(0).max(0) as usize;
    if verts > MAX_ELEMENTS || faces_n > MAX_ELEMENTS || corners > MAX_ELEMENTS {
        return Err(err("a mesh in the .blend file is too large"));
    }
    let storage = me.sub(&["attribute_storage"]);
    let mut vdata = layers(me.sub(&["vdata", "vert_data"]), verts);
    vdata.extend(stored_attributes(storage, 0, verts));
    let mut ldata = layers(me.sub(&["ldata", "corner_data"]), corners);
    ldata.extend(stored_attributes(storage, 3, corners));
    let pdata = layers(me.sub(&["pdata", "face_data"]), faces_n);
    let to_vec3 = |f: Vec<f32>| f.as_chunks::<3>().0.iter().map(|c| Vec3::new(c[0], c[1], c[2])).collect::<Vec<_>>();
    // Positions: the "position" attribute (3.5+), else the MVert array (co is its first field).
    let positions = if let Some(l) = vdata.iter().find(|l| l.name == "position" && l.elem == 12) {
        to_vec3(blend.floats(l.data, verts * 3).ok_or_else(|| err("mesh positions are missing"))?)
    } else {
        let address = vdata
            .iter()
            .find(|l| !l.stored && l.kind == 0 && l.elem >= 12)
            .map(|l| (l.data, l.elem))
            .or_else(|| {
                me.ptr(&["mvert"])
                    .filter(|&p| p != 0)
                    .map(|p| (p, blend.block_at(p).map_or(0, |b| b.len / verts.max(1))))
            })
            .ok_or_else(|| err("a mesh has no point positions this reader knows"))?;
        let bytes = blend.array(address.0, address.1, verts).ok_or_else(|| err("mesh positions are missing"))?;
        bytes.chunks_exact(address.1).map(|c| Vec3::new(blend.f32(c), blend.f32(&c[4..]), blend.f32(&c[8..]))).collect()
    };
    // Corners: ".corner_vert" (3.6+), else MLoop (v is its first field).
    let corner_verts: Vec<u32> = if let Some(l) = ldata.iter().find(|l| l.name == ".corner_vert" && l.elem == 4) {
        blend.ints(l.data, corners).ok_or_else(|| err("mesh corners are missing"))?
    } else {
        let address =
            ldata.iter().find(|l| !l.stored && l.kind == 26 && l.elem >= 8).map(|l| (l.data, l.elem)).or_else(|| {
                me.ptr(&["mloop"])
                    .filter(|&p| p != 0)
                    .map(|p| (p, blend.block_at(p).map_or(0, |b| b.len / corners.max(1))))
            });
        match address {
            Some((a, e)) if e >= 4 => blend
                .array(a, e, corners)
                .ok_or_else(|| err("mesh corners are missing"))?
                .chunks_exact(e)
                .map(|c| blend.u32(c))
                .collect(),
            _ => Vec::new(),
        }
    };
    // Faces: offsets (3.6+: one per face plus the end), else MPoly (loopstart, totloop).
    let offsets: Vec<u32> = if let Some(p) = me.ptr(&["poly_offset_indices", "face_offset_indices"]).filter(|&p| p != 0)
    {
        blend.ints(p, faces_n + 1).ok_or_else(|| err("mesh face offsets are missing"))?
    } else {
        let address = pdata.iter().find(|l| l.kind == 25 && l.elem >= 8).map(|l| (l.data, l.elem)).or_else(|| {
            me.ptr(&["mpoly"]).filter(|&p| p != 0).map(|p| (p, blend.block_at(p).map_or(0, |b| b.len / faces_n.max(1))))
        });
        match address {
            Some((a, e)) if e >= 8 => {
                let polys: Vec<(u32, u32)> = blend
                    .array(a, e, faces_n)
                    .ok_or_else(|| err("mesh faces are missing"))?
                    .chunks_exact(e)
                    .map(|c| (blend.u32(c), blend.u32(&c[4..])))
                    .collect();
                let mut offsets: Vec<u32> = polys.iter().map(|p| p.0).collect();
                offsets.push(polys.last().map_or(0, |p| p.0 + p.1));
                offsets
            }
            _ => Vec::new(),
        }
    };
    let mut faces = Vec::with_capacity(faces_n);
    for w in offsets.windows(2) {
        let (a, b) = (w[0] as usize, w[1] as usize);
        let Some(corner) = corner_verts.get(a..b) else { return Err(err("a mesh face runs past its corners")) };
        if corner.iter().any(|&v| v as usize >= positions.len()) {
            return Err(err("a mesh face uses a point that isn't there"));
        }
        faces.push(corner.to_vec());
    }
    // The first UV map: a 2D float corner attribute (type 49 in 3.5+, MLoopUV 16 before) that
    // isn't internal (internal names start with '.').
    // Blender 5.0+ names the active UV map on the mesh; its type numbers are its own, so a
    // stored 2D corner attribute is taken only by that name (or, failing it, any that isn't
    // the 2D integer type 4).
    let uv_name = ["active_uv_map_attribute", "default_uv_map_attribute"].iter().find_map(|f| {
        let b = blend.block_at(me.ptr(&[f])?)?;
        let s = blend.bytes(b);
        Some(String::from_utf8_lossy(&s[..s.iter().position(|&c| c == 0).unwrap_or(s.len())]).into_owned())
    });
    let uv_layer = ldata
        .iter()
        .find(|l| l.elem == 8 && uv_name.as_deref() == Some(l.name.as_str()))
        .or_else(|| {
            ldata.iter().find(|l| !l.name.starts_with('.') && l.elem == 8 && l.kind == if l.stored { 6 } else { 49 })
        })
        .or_else(|| ldata.iter().find(|l| !l.stored && l.kind == 16 && l.elem >= 8));
    let uvs = uv_layer.and_then(|l| {
        let bytes = blend.array(l.data, l.elem, corners)?;
        let per_corner: Vec<Vec2> =
            bytes.chunks_exact(l.elem).map(|c| Vec2::new(blend.f32(c), blend.f32(&c[4..]))).collect();
        let used: Vec<Vec2> =
            offsets.windows(2).flat_map(|w| per_corner[w[0] as usize..w[1] as usize].iter().copied()).collect();
        Some(used)
    });
    Ok(MeshParts { positions, faces, uvs })
}

/// What a `.blend` holds, for the import dialog and tests.
#[derive(Debug, Clone, PartialEq)]
pub struct BlendSummary {
    pub header: BlendHeader,
    pub objects: usize,
    pub mesh_objects: usize,
}

/// Look at a `.blend`'s header and objects without building meshes.
pub fn inspect_blend(bytes: &[u8]) -> Result<BlendSummary> {
    let blend = Blend::parse(bytes)?;
    let objects: Vec<_> = blend.blocks.iter().filter(|b| &b.code[..2] == b"OB" && b.code[2] == 0).collect();
    let mesh_objects =
        objects.iter().filter_map(|b| blend.deref(b.old)).filter(|ob| ob.int(&["type"]) == Some(1)).count();
    Ok(BlendSummary { header: blend.header, objects: objects.len(), mesh_objects })
}

/// Import the mesh objects of a `.blend` file as named pieces, in world space (Y up).
pub fn import_blend(bytes: &[u8]) -> Result<Vec<(String, Mesh)>> {
    let blend = Blend::parse(bytes)?;
    let mut pieces = Vec::new();
    let mut skipped = Vec::new();
    for block in blend.blocks.iter().filter(|b| b.code == *b"OB\0\0") {
        if pieces.len() >= MAX_OBJECTS {
            break;
        }
        let Some(ob) = blend.dna.structs.get(block.sdna).and_then(|def| {
            let bytes = blend.bytes(block);
            (bytes.len() >= def.size).then_some(View { blend: &blend, def, bytes: &bytes[..def.size] })
        }) else {
            continue;
        };
        if ob.int(&["type"]) != Some(1) {
            continue;
        }
        let name = ob.sub(&["id"]).and_then(|id| id.string(&["name"])).unwrap_or_default();
        let name = name.get(2..).unwrap_or("").to_owned();
        let name = if name.trim().is_empty() { format!("Blender object {}", pieces.len() + 1) } else { name };
        let Some(me) = ob.ptr(&["data"]).filter(|&p| p != 0).and_then(|p| blend.deref(p)) else {
            skipped.push(name);
            continue;
        };
        let parts = match read_mesh(&me) {
            Ok(parts) => parts,
            Err(e) => {
                log::warn!("skipping {name} in the .blend file: {e}");
                skipped.push(name);
                continue;
            }
        };
        let world = Z_UP_TO_Y_UP * world_matrix(&ob, 0);
        let flip = world.determinant() < 0.0;
        let positions: Vec<Vec3> = parts.positions.iter().map(|p| world.transform_point3(*p)).collect();
        // Fan-triangulate each polygon, remembering which polygon each triangle came from.
        let mut tris = Vec::new();
        let mut uvs = Vec::new();
        let mut faces = Vec::new();
        let mut corner = 0usize;
        for (fi, face) in parts.faces.iter().enumerate() {
            for k in 1..face.len().saturating_sub(1) {
                let (a, b, c) = (0, k, k + 1);
                let (b, c) = if flip { (c, b) } else { (b, c) };
                tris.push([face[a], face[b], face[c]]);
                if let Some(uv) = &parts.uvs {
                    uvs.push([uv[corner + a], uv[corner + b], uv[corner + c]]);
                }
                faces.push(fi as u32);
            }
            corner += face.len();
        }
        if tris.is_empty() {
            skipped.push(name);
            continue;
        }
        let mesh = crate::finish_with(positions, tris, Vec::new(), uvs, Vec::new(), faces)?;
        pieces.push((name, mesh));
    }
    if pieces.is_empty() {
        return Err(err(if skipped.is_empty() {
            "no mesh objects in this .blend file".to_owned()
        } else {
            format!("none of the mesh objects in this .blend file could be read ({})", skipped.join(", "))
        }));
    }
    Ok(pieces)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A minimal `.blend` writer for tests: our own small catalogue (not Blender's), enough to
    /// exercise the generic reader: an Object with a Mesh in the 3.6+ layout.
    pub(crate) struct Writer {
        pub pointer_size: usize,
        pub big_header: bool,
        names: Vec<String>,
        types: Vec<(String, u16)>,
        structs: Vec<(usize, Vec<(usize, usize)>)>,
        blocks: Vec<TestBlock>,
    }

    /// code, SDNA index, old address, data, count.
    type TestBlock = ([u8; 4], usize, u64, Vec<u8>, usize);

    impl Writer {
        pub fn new(pointer_size: usize, big_header: bool) -> Self {
            let mut w =
                Writer { pointer_size, big_header, names: vec![], types: vec![], structs: vec![], blocks: vec![] };
            for (t, l) in [("char", 1), ("short", 2), ("int", 4), ("float", 4), ("void", 0)] {
                w.types.push((t.into(), l));
            }
            w
        }

        fn ty(&mut self, name: &str) -> usize {
            self.types.iter().position(|t| t.0 == name).unwrap()
        }

        fn name(&mut self, n: &str) -> usize {
            if let Some(i) = self.names.iter().position(|x| x == n) {
                return i;
            }
            self.names.push(n.into());
            self.names.len() - 1
        }

        /// Declare a struct of `(type, field name)` pairs; returns its index.
        pub fn def(&mut self, name: &str, fields: &[(&str, &str)]) -> usize {
            let mut size = 0;
            let mut list = Vec::new();
            for (t, n) in fields {
                let ti = self.ty(t);
                let ni = self.name(n);
                let mut count = 1;
                let mut rest = *n;
                while let Some(o) = rest.find('[') {
                    let c = rest[o..].find(']').unwrap() + o;
                    count *= rest[o + 1..c].parse::<usize>().unwrap();
                    rest = &rest[c + 1..];
                }
                size += if n.starts_with('*') { self.pointer_size } else { self.types[ti].1 as usize } * count;
                list.push((ti, ni));
            }
            self.types.push((name.into(), size as u16));
            self.structs.push((self.types.len() - 1, list));
            self.structs.len() - 1
        }

        pub fn block(&mut self, code: &[u8], sdna: usize, old: u64, data: Vec<u8>, nr: usize) {
            let mut c = [0u8; 4];
            c[..code.len()].copy_from_slice(code);
            self.blocks.push((c, sdna, old, data, nr));
        }

        pub fn ptr(&self, v: u64) -> Vec<u8> {
            if self.pointer_size == 8 { v.to_le_bytes().to_vec() } else { (v as u32).to_le_bytes().to_vec() }
        }

        pub fn finish(&self) -> Vec<u8> {
            let mut dna = b"SDNANAME".to_vec();
            dna.extend((self.names.len() as u32).to_le_bytes());
            for n in &self.names {
                dna.extend(n.as_bytes());
                dna.push(0);
            }
            while !dna.len().is_multiple_of(4) {
                dna.push(0);
            }
            dna.extend(b"TYPE");
            dna.extend((self.types.len() as u32).to_le_bytes());
            for t in &self.types {
                dna.extend(t.0.as_bytes());
                dna.push(0);
            }
            while !dna.len().is_multiple_of(4) {
                dna.push(0);
            }
            dna.extend(b"TLEN");
            for t in &self.types {
                dna.extend(t.1.to_le_bytes());
            }
            while !dna.len().is_multiple_of(4) {
                dna.push(0);
            }
            dna.extend(b"STRC");
            dna.extend((self.structs.len() as u32).to_le_bytes());
            for (t, f) in &self.structs {
                dna.extend((*t as u16).to_le_bytes());
                dna.extend((f.len() as u16).to_le_bytes());
                for (a, b) in f {
                    dna.extend((*a as u16).to_le_bytes());
                    dna.extend((*b as u16).to_le_bytes());
                }
            }
            let mut out = Vec::new();
            if self.big_header {
                out.extend(b"BLENDER17-01v0503");
            } else {
                out.extend(b"BLENDER");
                out.push(if self.pointer_size == 8 { b'-' } else { b'_' });
                out.extend(b"v405");
            }
            let mut all: Vec<_> = self.blocks.clone();
            all.push((*b"DNA1", 0, 0, dna, 1));
            all.push((*b"ENDB", 0, 0, Vec::new(), 0));
            for (code, sdna, old, data, nr) in all {
                out.extend(code);
                if self.big_header {
                    out.extend((sdna as u32).to_le_bytes());
                    out.extend(old.to_le_bytes());
                    out.extend((data.len() as u64).to_le_bytes());
                    out.extend((nr as u64).to_le_bytes());
                } else {
                    out.extend((data.len() as u32).to_le_bytes());
                    out.extend(self.ptr(old));
                    out.extend((sdna as u32).to_le_bytes());
                    out.extend((nr as u32).to_le_bytes());
                }
                out.extend(data);
            }
            out
        }
    }

    fn f32s(v: &[f32]) -> Vec<u8> {
        v.iter().flat_map(|x| x.to_le_bytes()).collect()
    }
    fn i32s(v: &[i32]) -> Vec<u8> {
        v.iter().flat_map(|x| x.to_le_bytes()).collect()
    }

    /// A file with one object "Plane" (a quad and a triangle, moved by +2 in Blender's z and
    /// scaled 2× in x) and one non-mesh object.
    pub(crate) fn sample_file(pointer_size: usize, big_header: bool) -> Vec<u8> {
        let mut w = Writer::new(pointer_size, big_header);
        let id = w.def("ID", &[("char", "name[66]"), ("short", "flag")]);
        let layer = w.def("CustomDataLayer", &[("int", "type"), ("char", "name[64]"), ("void", "*data")]);
        let cd = w.def("CustomData", &[("CustomDataLayer", "*layers"), ("int", "totlayer"), ("int", "pad")]);
        let mesh = w.def(
            "Mesh",
            &[
                ("ID", "id"),
                ("int", "totvert"),
                ("int", "totpoly"),
                ("int", "totloop"),
                ("int", "pad"),
                ("int", "*poly_offset_indices"),
                ("CustomData", "vdata"),
                ("CustomData", "ldata"),
            ],
        );
        let object = w.def(
            "Object",
            &[
                ("ID", "id"),
                ("short", "type"),
                ("short", "rotmode"),
                ("void", "*data"),
                ("void", "*parent"),
                ("float", "loc[3]"),
                ("float", "rot[3]"),
                ("float", "scale[3]"),
                ("float", "parentinv[4][4]"),
            ],
        );
        let _ = id;
        let id_bytes = |name: &str| {
            let mut b = vec![0u8; 68];
            b[..name.len()].copy_from_slice(name.as_bytes());
            b
        };
        let layer_bytes = |w: &Writer, kind: i32, name: &str, data: u64| {
            let mut b = kind.to_le_bytes().to_vec();
            let mut n = vec![0u8; 64];
            n[..name.len()].copy_from_slice(name.as_bytes());
            b.extend(n);
            b.extend(w.ptr(data));
            b
        };
        let cd_bytes = |w: &Writer, layers: u64, n: i32| {
            let mut b = w.ptr(layers);
            b.extend(i32s(&[n, 0]));
            b
        };
        // Points of a quad (0..4) and a triangle (1, 4, 2) in Blender's z-up space.
        let positions = f32s(&[0., 0., 0., 1., 0., 0., 1., 1., 0., 0., 1., 0., 2., 0., 0.]);
        let corners = i32s(&[0, 1, 2, 3, 1, 4, 2]);
        let offsets = i32s(&[0, 4, 7]);
        let uvs = f32s(&[0., 0., 1., 0., 1., 1., 0., 1., 0.5, 0., 1., 0., 0.75, 1.]);
        let mut me = id_bytes("MEPlaneMesh");
        me.extend(i32s(&[5, 2, 7, 0]));
        me.extend(w.ptr(0x3000));
        me.extend(cd_bytes(&w, 0x4000, 1));
        me.extend(cd_bytes(&w, 0x5000, 2));
        let mut ob = id_bytes("OBPlane");
        ob.extend(1i16.to_le_bytes());
        ob.extend(1i16.to_le_bytes()); // XYZ euler
        ob.extend(w.ptr(0x2000));
        ob.extend(w.ptr(0));
        ob.extend(f32s(&[0., 0., 2., 0., 0., 0., 2., 1., 1.]));
        ob.extend(f32s(&Mat4::IDENTITY.to_cols_array()));
        let mut lamp = id_bytes("OBLight");
        lamp.extend(10i16.to_le_bytes());
        lamp.extend(1i16.to_le_bytes());
        lamp.extend(w.ptr(0));
        lamp.extend(w.ptr(0));
        lamp.extend(f32s(&[0.; 9]));
        lamp.extend(f32s(&Mat4::IDENTITY.to_cols_array()));
        let vlayers = layer_bytes(&w, 48, "position", 0x6000);
        let mut llayers = layer_bytes(&w, 11, ".corner_vert", 0x7000);
        llayers.extend(layer_bytes(&w, 49, "UVMap", 0x8000));
        w.block(b"OB", object, 0x1000, ob, 1);
        w.block(b"OB", object, 0x1100, lamp, 1);
        w.block(b"ME", mesh, 0x2000, me, 1);
        w.block(b"DATA", 0, 0x3000, offsets, 3);
        w.block(b"DATA", layer, 0x4000, vlayers, 1);
        w.block(b"DATA", layer, 0x5000, llayers, 2);
        w.block(b"DATA", 0, 0x6000, positions, 5);
        w.block(b"DATA", 0, 0x7000, corners, 7);
        w.block(b"DATA", 0, 0x8000, uvs, 7);
        let _ = cd;
        w.finish()
    }

    #[test]
    fn reads_mesh_objects_from_classic_and_5x_headers() {
        for (ps, big) in [(8, false), (4, false), (8, true)] {
            let bytes = sample_file(ps, big);
            let summary = inspect_blend(&bytes).unwrap();
            assert_eq!((summary.objects, summary.mesh_objects), (2, 1));
            assert_eq!(summary.header.version, if big { 503 } else { 405 });
            assert_eq!(summary.header.format, u32::from(big));
            let pieces = import_blend(&bytes).unwrap();
            assert_eq!(pieces.len(), 1, "the light is skipped");
            let (name, mesh) = &pieces[0];
            assert_eq!(name, "Plane");
            assert_eq!(mesh.triangle_count(), 3, "a quad and a triangle");
            // Blender (2x, y, z + 2) becomes Meadow (2x, z + 2, -y).
            let b = mesh.bounds();
            assert!((b.min - Vec3::new(0.0, 2.0, -1.0)).length() < 1e-5, "{:?}", b);
            assert!((b.max - Vec3::new(4.0, 2.0, 0.0)).length() < 1e-5, "{:?}", b);
            assert!(mesh.has_uvs());
        }
    }

    #[test]
    fn zstd_and_gzip_wrapped_files_open_and_damage_is_an_error() {
        let bytes = sample_file(8, true);
        // A stored (uncompressed) deflate stream inside gzip: enough to test the wrapper.
        let deflate = miniz_oxide::deflate::compress_to_vec(&bytes, 6);
        let mut gz = vec![0x1F, 0x8B, 8, 0, 0, 0, 0, 0, 0, 3];
        gz.extend(deflate);
        gz.extend([0; 8]);
        assert_eq!(import_blend(&gz).unwrap().len(), 1);
        assert!(inspect_blend(&gz).unwrap().header.compressed);
        for cut in [5, 12, 40, bytes.len() / 2, bytes.len() - 9] {
            assert!(import_blend(&bytes[..cut]).is_err(), "cut at {cut}");
        }
        assert!(import_blend(b"not a blend").is_err());
        let mut newer = bytes.clone();
        newer[10..12].copy_from_slice(b"02");
        assert!(import_blend(&newer).is_err());
    }

    /// Real Blender files, when present: `MEADOW_BLEND_FIXTURES` names a folder of `.blend`
    /// files (Blender's own data files are GPL, so they aren't kept in this repository).
    #[test]
    fn real_blender_files_when_available() {
        let Ok(dir) = std::env::var("MEADOW_BLEND_FIXTURES") else { return };
        let mut read = 0;
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_none_or(|e| e != "blend") {
                continue;
            }
            let bytes = std::fs::read(&path).unwrap();
            let summary = inspect_blend(&bytes).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            match import_blend(&bytes) {
                Ok(pieces) => {
                    for (name, mesh) in &pieces {
                        eprintln!(
                            "{}: Blender {} format {} — {name}: {} points, {} triangles, uvs {}, bounds {:?}",
                            path.display(),
                            summary.header.version,
                            summary.header.format,
                            mesh.vertex_count(),
                            mesh.triangle_count(),
                            mesh.has_uvs(),
                            mesh.bounds()
                        );
                        assert!(mesh.positions.iter().all(|p| p.is_finite()));
                    }
                    read += 1;
                }
                Err(e) => eprintln!("{}: Blender {} — {e} ({summary:?})", path.display(), summary.header.version),
            }
        }
        assert!(read > 0, "no .blend in {dir} gave meshes");
    }
}
