//! Blender `.blend` export: Meadow's pieces as a Blender file that Blender 4.2 LTS and later
//! open directly (File > Open), with names, transforms, parents, groups as collections, UVs,
//! vertex colour, materials, and the physics roles and settings the Tessera Projection add-on
//! reads, as custom properties.
//!
//! Written from public descriptions of the file format, not from Blender's source (which is GPL;
//! see docs/CLEAN_ROOM.md): "The mystery of the blend" (the classic header, block headers and the
//! SDNA catalogue) and the bytes of `.blend` files Blender itself wrote here, read with this
//! crate's own reader. The format in short (see also `blend.rs`):
//!
//! ```text
//! file   := "BLENDER" '-' 'v' "402"  block*  DNA1-block  ENDB-block   (64-bit pointers, little endian)
//! block  := code:4 len:i32 old:u64 sdna:i32 nr:i32 data:len            (24-byte header)
//! ```
//!
//! A file is a dump of C structures. Each block holds `nr` structures of the type the SDNA
//! catalogue lists at index `sdna`; pointers are the `old` addresses of other blocks. The
//! catalogue (block `DNA1`) names every structure's fields and types, and Blender maps the
//! fields of a file's structures onto its own **by name**, so a file may describe only the
//! fields it writes: Blender fills in the rest with zeros (and, for an older file version, its
//! own defaults). This writer therefore ships its own small catalogue: the structures and
//! fields below, named and typed as Blender 4.2 names them (read from the catalogue of files
//! Blender 4.2 wrote), laid out by this crate. Values that Blender's own files hold by default
//! (scale 1, display sizes, render resolution, ...) are written explicitly where a zero would
//! be wrong.
//!
//! The file says it was written by Blender 4.2 (version 402, sub-version 68, readable by 3.6.13
//! and later) in the classic header layout, which Blender 4.2 reads as its own and Blender 5.x
//! reads (and upgrades) like any 4.2 file. Mesh data uses the generic attribute layout of
//! Blender 4.x: points "position", edges ".edge_verts", corners ".corner_vert" and
//! ".corner_edge", face offsets, and any other attributes (UV maps are 2D float corner
//! attributes, vertex colour a byte-colour point attribute).
//!
//! What Meadow writes (see [`encode_blend`]): one mesh object per piece, its origin at the
//! centre of its bounds; parents; groups as nested collections; a material per piece with the
//! base colour, roughness and metallic; UVs, vertex colour, the sculpting mask
//! (".sculpt_mask") and face groups (".sculpt_face_set"); living-stroke layers as shape keys;
//! a baked cloth as one shape key per frame stepped by an action (as Blender's glTF importer
//! builds it); fur guides as a hair curves object with the baked frames as point attributes;
//! and Tessera's custom properties (`meadow_role`, `meadow_piece`, `meadow_bake`,
//! `meadow_bake_cloth` on objects, `meadow_tessera_env` on the scene), in the keys and layout
//! the Tessera add-on's Meadow importer writes them.

use crate::scene::{ExportPiece, ExportStats, visible_geometry_mapped};
use crate::tessera::{TesseraRole, TesseraScene};
use crate::{Error, Result};
use glam::{EulerRot, Mat4, Vec2, Vec3};
use std::collections::HashMap;
use std::path::Path;
use std::sync::OnceLock;

// ================================================================================ catalogue

/// The basic types, in the order Blender's own catalogues list them, with their sizes.
const BASIC: [(&str, u16); 13] = [
    ("char", 1),
    ("uchar", 1),
    ("short", 2),
    ("ushort", 2),
    ("int", 4),
    ("long", 8),
    ("ulong", 8),
    ("float", 4),
    ("double", 8),
    ("int64_t", 8),
    ("uint64_t", 8),
    ("void", 0),
    ("int8_t", 1),
];

type Fields = &'static [(&'static str, &'static str)];

/// The structures this writer uses: (type, [(field type, field name)]). Names and types are
/// Blender 4.2's; only the fields Meadow writes are listed, in an order that keeps every field
/// naturally aligned. Index 0 is the structure Blender 4.2's files give to plain arrays.
const STRUCTS: &[(&str, Fields)] = &[
    ("DrawDataList", &[("DrawData", "*first"), ("DrawData", "*last")]),
    ("ListBase", &[("void", "*first"), ("void", "*last")]),
    (
        "ID",
        &[
            ("void", "*next"),
            ("void", "*prev"),
            ("ID", "*newid"),
            ("Library", "*lib"),
            ("AssetMetaData", "*asset_data"),
            ("char", "name[66]"),
            ("short", "flag"),
            ("int", "tag"),
            ("int", "us"),
            ("int", "icon_id"),
            ("int", "recalc"),
            ("int", "recalc_up_to_undo_push"),
            ("int", "recalc_after_undo_push"),
            ("int", "session_uid"),
            ("IDProperty", "*properties"),
        ],
    ),
    // Blender 5.x looks this structure up while opening any file.
    ("Library", &[("ID", "id"), ("char", "filepath[1024]")]),
    ("IDPropertyData", &[("void", "*pointer"), ("ListBase", "group"), ("int", "val"), ("int", "val2")]),
    (
        "IDProperty",
        &[
            ("IDProperty", "*next"),
            ("IDProperty", "*prev"),
            ("char", "type"),
            ("char", "subtype"),
            ("short", "flag"),
            ("char", "name[64]"),
            ("char", "_pad0[4]"),
            ("IDPropertyData", "data"),
            ("int", "len"),
            ("int", "totallen"),
        ],
    ),
    ("vec3f", &[("float", "x"), ("float", "y"), ("float", "z")]),
    ("vec2f", &[("float", "x"), ("float", "y")]),
    ("vec2i", &[("int", "x"), ("int", "y")]),
    ("MIntProperty", &[("int", "i")]),
    ("MFloatProperty", &[("float", "f")]),
    ("MLoopCol", &[("char", "r"), ("char", "g"), ("char", "b"), ("char", "a")]),
    ("MDeformWeight", &[("int", "def_nr"), ("float", "weight")]),
    ("MDeformVert", &[("MDeformWeight", "*dw"), ("int", "totweight"), ("int", "flag")]),
    (
        "bDeformGroup",
        &[
            ("bDeformGroup", "*next"),
            ("bDeformGroup", "*prev"),
            ("char", "name[64]"),
            ("char", "flag"),
            ("char", "_pad0[7]"),
        ],
    ),
    (
        "CustomDataLayer",
        &[
            ("int", "type"),
            ("int", "offset"),
            ("int", "flag"),
            ("int", "active"),
            ("int", "active_rnd"),
            ("int", "active_clone"),
            ("int", "active_mask"),
            ("int", "uid"),
            ("char", "name[68]"),
            ("char", "_pad1[4]"),
            ("void", "*data"),
        ],
    ),
    (
        "CustomData",
        &[
            ("CustomDataLayer", "*layers"),
            ("int", "typemap[53]"),
            ("int", "totlayer"),
            ("int", "maxlayer"),
            ("int", "totsize"),
            ("char", "_pad[8]"),
        ],
    ),
    (
        "Mesh",
        &[
            ("ID", "id"),
            ("Key", "*key"),
            ("Material", "**mat"),
            ("int", "totvert"),
            ("int", "totedge"),
            ("int", "totpoly"),
            ("int", "totloop"),
            ("int", "*poly_offset_indices"),
            ("CustomData", "vdata"),
            ("CustomData", "edata"),
            ("CustomData", "pdata"),
            ("CustomData", "ldata"),
            ("ListBase", "vertex_group_names"),
            ("int", "vertex_group_active_index"),
            ("int", "act_face"),
            ("float", "size[3]"),
            ("char", "texflag"),
            ("char", "editflag"),
            ("ushort", "flag"),
            ("float", "remesh_voxel_size"),
            ("int", "face_sets_color_default"),
            ("char", "*active_color_attribute"),
            ("char", "*default_color_attribute"),
            ("short", "totcol"),
            ("char", "_pad9[6]"),
        ],
    ),
    (
        "Material",
        &[
            ("ID", "id"),
            ("float", "r"),
            ("float", "g"),
            ("float", "b"),
            ("float", "a"),
            ("float", "specr"),
            ("float", "specg"),
            ("float", "specb"),
            ("float", "spec"),
            ("float", "roughness"),
            ("float", "metallic"),
            ("char", "pr_type"),
            ("char", "blend_shadow"),
            ("char", "blend_flag"),
            ("char", "_pad9[1]"),
            ("float", "alpha_threshold"),
        ],
    ),
    (
        "KeyBlock",
        &[
            ("KeyBlock", "*next"),
            ("KeyBlock", "*prev"),
            ("float", "pos"),
            ("float", "curval"),
            ("short", "relative"),
            ("short", "flag"),
            ("int", "totelem"),
            ("int", "uid"),
            ("char", "_pad9[4]"),
            ("void", "*data"),
            ("char", "name[64]"),
            ("float", "slidermin"),
            ("float", "slidermax"),
        ],
    ),
    (
        "Key",
        &[
            ("ID", "id"),
            ("AnimData", "*adt"),
            ("KeyBlock", "*refkey"),
            ("char", "elemstr[32]"),
            ("int", "elemsize"),
            ("char", "_pad[4]"),
            ("ListBase", "block"),
            ("ID", "*from"),
            ("int", "totkey"),
            ("short", "flag"),
            ("char", "type"),
            ("char", "_pad2"),
            ("float", "ctime"),
            ("int", "uidgen"),
        ],
    ),
    ("AnimData", &[("bAction", "*action"), ("float", "act_influence"), ("char", "_pad9[4]")]),
    (
        "BezTriple",
        &[
            ("float", "vec[3][3]"),
            ("char", "ipo"),
            ("uchar", "h1"),
            ("uchar", "h2"),
            ("uchar", "f1"),
            ("uchar", "f2"),
            ("uchar", "f3"),
            ("char", "hide"),
            ("char", "easing"),
            ("float", "back"),
            ("float", "amplitude"),
            ("float", "period"),
            ("char", "auto_handle_type"),
            ("char", "_pad[3]"),
        ],
    ),
    (
        "FCurve",
        &[
            ("FCurve", "*next"),
            ("FCurve", "*prev"),
            ("BezTriple", "*bezt"),
            ("int", "totvert"),
            ("short", "flag"),
            ("short", "extend"),
            ("char", "auto_smoothing"),
            ("char", "_pad[3]"),
            ("int", "array_index"),
            ("char", "*rna_path"),
        ],
    ),
    (
        "bAction",
        &[
            ("ID", "id"),
            ("ListBase", "curves"),
            ("int", "flag"),
            ("int", "idroot"),
            ("float", "frame_start"),
            ("float", "frame_end"),
        ],
    ),
    (
        "CurvesGeometry",
        &[
            ("int", "*curve_offsets"),
            ("CustomData", "point_data"),
            ("CustomData", "curve_data"),
            ("int", "point_size"),
            ("int", "curve_size"),
        ],
    ),
    (
        "Curves",
        &[
            ("ID", "id"),
            ("CurvesGeometry", "geometry"),
            ("int", "flag"),
            ("int", "attributes_active_index"),
            ("Object", "*surface"),
        ],
    ),
    (
        "Object",
        &[
            ("ID", "id"),
            ("short", "type"),
            ("short", "partype"),
            ("int", "par1"),
            ("Object", "*parent"),
            ("void", "*data"),
            ("Material", "**mat"),
            ("char", "*matbits"),
            ("int", "totcol"),
            ("int", "actcol"),
            ("float", "loc[3]"),
            ("float", "size[3]"),
            ("float", "dscale[3]"),
            ("float", "rot[3]"),
            ("float", "quat[4]"),
            ("float", "dquat[4]"),
            ("float", "rotAxis[3]"),
            ("float", "drotAxis[3]"),
            ("float", "parentinv[4][4]"),
            ("float", "constinv[4][4]"),
            ("short", "flag"),
            ("short", "protectflag"),
            ("short", "trackflag"),
            ("short", "upflag"),
            ("short", "base_flag"),
            ("short", "col_group"),
            ("short", "col_mask"),
            ("short", "rotmode"),
            ("short", "actdef"),
            ("char", "duplicator_visibility_flag"),
            ("char", "dt"),
            ("char", "empty_drawtype"),
            ("char", "_pad9[3]"),
            ("float", "empty_drawsize"),
            ("float", "dupfacesca"),
            ("float", "col[4]"),
        ],
    ),
    ("CollectionObject", &[("CollectionObject", "*next"), ("CollectionObject", "*prev"), ("Object", "*ob")]),
    ("CollectionChild", &[("CollectionChild", "*next"), ("CollectionChild", "*prev"), ("Collection", "*collection")]),
    (
        "Collection",
        &[
            ("ID", "id"),
            ("ID", "*owner_id"),
            ("ListBase", "gobject"),
            ("ListBase", "children"),
            ("uchar", "flag"),
            ("int8_t", "color_tag"),
            ("char", "_pad9[6]"),
        ],
    ),
    (
        "LayerCollection",
        &[
            ("LayerCollection", "*next"),
            ("LayerCollection", "*prev"),
            ("Collection", "*collection"),
            ("short", "flag"),
            ("short", "local_collections_bits"),
            ("char", "_pad9[4]"),
        ],
    ),
    (
        "ViewLayer",
        &[
            ("ViewLayer", "*next"),
            ("ViewLayer", "*prev"),
            ("char", "name[64]"),
            ("short", "flag"),
            ("char", "_pad[6]"),
            ("ListBase", "layer_collections"),
            ("LayerCollection", "*active_collection"),
            ("int", "layflag"),
            ("int", "passflag"),
            ("float", "pass_alpha_threshold"),
            ("char", "_pad1[4]"),
        ],
    ),
    (
        "UnifiedPaintSettings",
        &[
            ("int", "size"),
            ("float", "unprojected_radius"),
            ("float", "alpha"),
            ("float", "weight"),
            ("int", "flag"),
            ("int", "input_samples"),
            ("float", "overlap_factor"),
            ("float", "size_pressure_value"),
        ],
    ),
    (
        "ToolSettings",
        &[
            ("float", "vgroup_weight"),
            ("float", "doublimit"),
            ("char", "object_flag"),
            ("char", "selectmode"),
            ("char", "uvcalc_flag"),
            ("char", "uv_selectmode"),
            ("float", "uvcalc_margin"),
            ("short", "annotate_thickness"),
            ("char", "autokey_mode"),
            ("char", "transform_pivot_point"),
            ("float", "proportional_size"),
            ("float", "select_thresh"),
            ("short", "snap_mode"),
            ("short", "snap_uv_mode"),
            ("short", "snap_anim_mode"),
            ("short", "snap_flag"),
            ("short", "snap_flag_anim"),
            ("char", "snap_transform_mode_flag"),
            ("char", "plane_axis"),
            ("short", "snap_face_nearest_steps"),
            ("short", "snap_mode_tools"),
            ("int", "sculpt_paint_unified_size"),
            ("float", "sculpt_paint_unified_alpha"),
            ("UnifiedPaintSettings", "unified_paint_settings"),
            ("float", "snap_angle_increment_2d"),
            ("float", "snap_angle_increment_2d_precision"),
            ("float", "snap_angle_increment_3d"),
            ("float", "snap_angle_increment_3d_precision"),
        ],
    ),
    (
        "RenderData",
        &[
            ("int", "cfra"),
            ("int", "sfra"),
            ("int", "efra"),
            ("int", "frame_step"),
            ("short", "size"),
            ("short", "frs_sec"),
            ("int", "xsch"),
            ("int", "ysch"),
            ("float", "xasp"),
            ("float", "yasp"),
            ("float", "frs_sec_base"),
            ("float", "framelen"),
            ("int", "images"),
            ("int", "framapto"),
            ("char", "engine[32]"),
        ],
    ),
    (
        "UnitSettings",
        &[
            ("float", "scale_length"),
            ("char", "system"),
            ("char", "system_rotation"),
            ("short", "flag"),
            ("char", "length_unit"),
            ("char", "mass_unit"),
            ("char", "time_unit"),
            ("char", "temperature_unit"),
            ("char", "_pad[4]"),
        ],
    ),
    ("PhysicsSettings", &[("float", "gravity[3]"), ("int", "flag")]),
    (
        "Scene",
        &[
            ("ID", "id"),
            ("ToolSettings", "*toolsettings"),
            ("ListBase", "view_layers"),
            ("Collection", "*master_collection"),
            ("RenderData", "r"),
            ("UnitSettings", "unit"),
            ("PhysicsSettings", "physics_settings"),
            ("char", "_pad9[4]"),
        ],
    ),
    (
        "FileGlobal",
        &[
            ("char", "subvstr[4]"),
            ("short", "subversion"),
            ("short", "minversion"),
            ("short", "minsubversion"),
            ("char", "_pad[6]"),
            ("bScreen", "*curscreen"),
            ("Scene", "*curscene"),
            ("ViewLayer", "*cur_view_layer"),
            ("void", "*_pad1"),
            ("int", "fileflags"),
            ("int", "globalf"),
            ("char", "filename[1024]"),
        ],
    ),
];

/// The Blender version the file says wrote it, and the oldest that may open it.
const VERSION: u32 = 402;
const SUBVERSION: i64 = 68;
const MIN_VERSION: i64 = 306;
const MIN_SUBVERSION: i64 = 13;

/// Custom-data layer types (the numbers Blender 4.2 files store).
const CD_MDEFORMVERT: i32 = 2;
const CD_PROP_FLOAT: i32 = 10;
const CD_PROP_INT32: i32 = 11;
const CD_PROP_BYTE_COLOR: i32 = 17;
const CD_PROP_INT32_2D: i32 = 46;
const CD_PROP_FLOAT3: i32 = 48;
const CD_PROP_FLOAT2: i32 = 49;
const TYPEMAP_LEN: usize = 53;

/// ID property types.
const IDP_STRING: i64 = 0;
const IDP_INT: i64 = 1;
const IDP_ARRAY: i64 = 5;
const IDP_GROUP: i64 = 6;
const IDP_DOUBLE: i64 = 8;
const IDP_BOOLEAN: i64 = 10;

/// Object types.
const OB_EMPTY: i64 = 0;
const OB_MESH: i64 = 1;
const OB_CURVES: i64 = 27;

/// An ID shared by another (the scene's own collection): `LIB_EMBEDDED_DATA`.
const ID_FLAG_EMBEDDED: i64 = 1024;

#[derive(Clone, Copy, Debug)]
struct FieldLayout {
    offset: usize,
    /// Bytes of one element (8 for a pointer).
    elem: usize,
    count: usize,
    pointer: bool,
    ty: &'static str,
}

struct StructLayout {
    size: usize,
    fields: HashMap<&'static str, FieldLayout>,
}

struct Catalogue {
    types: Vec<&'static str>,
    sizes: Vec<u16>,
    names: Vec<&'static str>,
    /// Per structure: its type index and (type index, name index) per field.
    structs: Vec<(u16, Vec<(u16, u16)>)>,
    layout: HashMap<&'static str, StructLayout>,
    sdna: HashMap<&'static str, i32>,
}

/// The field's name without pointer stars and array sizes: "**mat" → "mat", "vec[3][3]" → "vec".
fn base_name(name: &str) -> &str {
    let n = name.trim_start_matches('*');
    n.split('[').next().unwrap_or(n)
}

fn element_count(name: &str) -> usize {
    name.split('[').skip(1).filter_map(|d| d.trim_end_matches(']').parse::<usize>().ok()).product()
}

fn catalogue() -> &'static Catalogue {
    static CAT: OnceLock<Catalogue> = OnceLock::new();
    CAT.get_or_init(|| {
        let mut types: Vec<&'static str> = BASIC.iter().map(|b| b.0).collect();
        let mut sizes: Vec<u16> = BASIC.iter().map(|b| b.1).collect();
        let mut names: Vec<&'static str> = Vec::new();
        let ty = |types: &mut Vec<&'static str>, sizes: &mut Vec<u16>, t: &'static str| -> u16 {
            if let Some(i) = types.iter().position(|&x| x == t) {
                return i as u16;
            }
            types.push(t);
            sizes.push(0);
            (types.len() - 1) as u16
        };
        for (name, _) in STRUCTS {
            ty(&mut types, &mut sizes, name);
        }
        let mut layout = HashMap::new();
        let mut structs = Vec::new();
        let mut sdna = HashMap::new();
        for (i, (sname, fields)) in STRUCTS.iter().enumerate() {
            let mut offset = 0;
            let mut map = HashMap::new();
            let mut list = Vec::new();
            for &(fty, fname) in fields.iter() {
                let t = ty(&mut types, &mut sizes, fty);
                let n = match names.iter().position(|&x| x == fname) {
                    Some(n) => n,
                    None => {
                        names.push(fname);
                        names.len() - 1
                    }
                };
                list.push((t, n as u16));
                let pointer = fname.starts_with('*');
                let elem = if pointer { 8 } else { usize::from(sizes[t as usize]) };
                let count = element_count(fname);
                map.insert(base_name(fname), FieldLayout { offset, elem, count, pointer, ty: fty });
                offset += elem * count;
            }
            let t = ty(&mut types, &mut sizes, sname);
            sizes[t as usize] = offset as u16;
            structs.push((t, list));
            layout.insert(*sname, StructLayout { size: offset, fields: map });
            sdna.insert(*sname, i as i32);
        }
        Catalogue { types, sizes, names, structs, layout, sdna }
    })
}

impl Catalogue {
    /// The `DNA1` block's bytes.
    fn encode(&self) -> Vec<u8> {
        fn pad(out: &mut Vec<u8>) {
            while !out.len().is_multiple_of(4) {
                out.push(0);
            }
        }
        let mut out = b"SDNANAME".to_vec();
        out.extend_from_slice(&(self.names.len() as i32).to_le_bytes());
        for n in &self.names {
            out.extend_from_slice(n.as_bytes());
            out.push(0);
        }
        pad(&mut out);
        out.extend_from_slice(b"TYPE");
        out.extend_from_slice(&(self.types.len() as i32).to_le_bytes());
        for t in &self.types {
            out.extend_from_slice(t.as_bytes());
            out.push(0);
        }
        pad(&mut out);
        out.extend_from_slice(b"TLEN");
        for s in &self.sizes {
            out.extend_from_slice(&s.to_le_bytes());
        }
        pad(&mut out);
        out.extend_from_slice(b"STRC");
        out.extend_from_slice(&(self.structs.len() as i32).to_le_bytes());
        for (t, fields) in &self.structs {
            out.extend_from_slice(&t.to_le_bytes());
            out.extend_from_slice(&(fields.len() as u16).to_le_bytes());
            for (ft, fname) in fields {
                out.extend_from_slice(&ft.to_le_bytes());
                out.extend_from_slice(&fname.to_le_bytes());
            }
        }
        out
    }
}

// ================================================================================ records

/// One structure's bytes, filled field by field. Field paths go through embedded structures
/// ("r.cfra", "id.name"). An unknown path is a bug in this file's tables (the tests write every
/// path used).
struct Rec {
    ty: &'static str,
    buf: Vec<u8>,
}

impl Rec {
    fn new(ty: &'static str) -> Self {
        let size = catalogue().layout[ty].size;
        Rec { ty, buf: vec![0; size] }
    }

    fn locate(&self, path: &str) -> (usize, FieldLayout) {
        let cat = catalogue();
        let mut ty = self.ty;
        let mut base = 0;
        let mut parts = path.split('.').peekable();
        while let Some(part) = parts.next() {
            let f = *cat.layout[ty]
                .fields
                .get(part)
                .unwrap_or_else(|| panic!(".blend writer: {ty} has no field {part} ({path})"));
            if parts.peek().is_none() {
                return (base + f.offset, f);
            }
            base += f.offset;
            ty = f.ty;
        }
        unreachable!("empty field path")
    }

    /// Numbers into a field (or its first elements), each in the field's own type.
    fn num(&mut self, path: &str, values: &[f64]) -> &mut Self {
        let (at, f) = self.locate(path);
        assert!(!f.pointer && values.len() <= f.count, ".blend writer: {path} takes {} values", f.count);
        for (i, &v) in values.iter().enumerate() {
            let o = at + i * f.elem;
            let b = &mut self.buf[o..o + f.elem];
            match f.ty {
                "float" => b.copy_from_slice(&(v as f32).to_le_bytes()),
                "double" => b.copy_from_slice(&v.to_le_bytes()),
                "int" | "uint" => b.copy_from_slice(&(v as i64 as i32).to_le_bytes()),
                "short" | "ushort" => b.copy_from_slice(&(v as i64 as i16).to_le_bytes()),
                "char" | "uchar" | "int8_t" => b[0] = v as i64 as u8,
                other => panic!(".blend writer: {path} is a {other}"),
            }
        }
        self
    }

    fn ptr(&mut self, path: &str, address: u64) -> &mut Self {
        let (at, f) = self.locate(path);
        assert!(f.pointer, ".blend writer: {path} is not a pointer");
        self.buf[at..at + 8].copy_from_slice(&address.to_le_bytes());
        self
    }

    /// A character array, cut to fit with its terminating zero.
    fn text(&mut self, path: &str, s: &str) -> &mut Self {
        let (at, f) = self.locate(path);
        assert!(f.ty == "char" && !f.pointer, ".blend writer: {path} is not text");
        let b = fit(s, f.count - 1);
        self.buf[at..at + b.len()].copy_from_slice(b.as_bytes());
        self
    }

    fn bytes(&self) -> &[u8] {
        &self.buf
    }
}

/// `s` cut to at most `max` bytes on a character boundary.
fn fit(s: &str, max: usize) -> &str {
    let mut end = s.len().min(max);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

// ================================================================================ file

/// Blocks bigger than this can't be described by the classic 32-bit block length.
const MAX_BLOCK: usize = i32::MAX as usize;

struct FileOut {
    out: Vec<u8>,
    next: u64,
    too_big: bool,
}

impl FileOut {
    fn new() -> Self {
        let mut out = Vec::new();
        out.extend_from_slice(format!("BLENDER-v{VERSION}").as_bytes());
        FileOut { out, next: 0x10_0000, too_big: false }
    }

    /// A fresh address for a block. Addresses only identify blocks; they never overlap.
    fn addr(&mut self) -> u64 {
        self.next += 0x100;
        self.next
    }

    fn block(&mut self, code: &[u8; 4], sdna: i32, address: u64, nr: usize, data: &[u8]) {
        if data.len() > MAX_BLOCK {
            self.too_big = true;
            return;
        }
        self.out.extend_from_slice(code);
        self.out.extend_from_slice(&(data.len() as i32).to_le_bytes());
        self.out.extend_from_slice(&address.to_le_bytes());
        self.out.extend_from_slice(&sdna.to_le_bytes());
        self.out.extend_from_slice(&(nr as i32).to_le_bytes());
        self.out.extend_from_slice(data);
    }

    /// One or more structures (`data` holds `nr` of them).
    fn structs(&mut self, code: &[u8; 4], ty: &str, address: u64, nr: usize, data: &[u8]) {
        let sdna = catalogue().sdna[ty];
        self.block(code, sdna, address, nr, data);
    }

    fn rec(&mut self, code: &[u8; 4], address: u64, rec: &Rec) {
        self.structs(code, rec.ty, address, 1, rec.bytes());
    }

    /// A plain array (numbers, pointers, text).
    fn raw(&mut self, address: u64, data: &[u8]) {
        self.block(b"DATA", 0, address, 1, data);
    }

    fn text(&mut self, address: u64, s: &str) {
        let mut b = s.as_bytes().to_vec();
        b.push(0);
        self.raw(address, &b);
    }

    fn finish(mut self) -> Result<Vec<u8>> {
        let dna = catalogue().encode();
        let a = self.addr();
        self.block(b"DNA1", 0, a, 1, &dna);
        self.block(b"ENDB", 0, 0, 0, &[]);
        if self.too_big {
            return Err(Error::Format("a piece is too large for a .blend file (over 2 GB in one array)".into()));
        }
        Ok(self.out)
    }
}

fn f32s(v: impl IntoIterator<Item = f32>) -> Vec<u8> {
    v.into_iter().flat_map(f32::to_le_bytes).collect()
}

fn i32s(v: impl IntoIterator<Item = i32>) -> Vec<u8> {
    v.into_iter().flat_map(i32::to_le_bytes).collect()
}

fn ptrs(v: impl IntoIterator<Item = u64>) -> Vec<u8> {
    v.into_iter().flat_map(u64::to_le_bytes).collect()
}

// ================================================================================ scene model

/// A custom property (Blender "ID property").
#[derive(Clone, Debug, PartialEq)]
pub enum IdProp {
    Int(i32),
    Double(f64),
    Bool(bool),
    Str(String),
    Group(Vec<(String, IdProp)>),
    Ints(Vec<i32>),
    Doubles(Vec<f64>),
}

/// Where an attribute's values live.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Domain {
    /// Mesh points or curve points.
    Point,
    /// Mesh faces.
    Face,
    /// Mesh face corners.
    Corner,
    /// Hair curves (one per strand).
    Curve,
}

/// An attribute's values, one per element of its domain.
#[derive(Clone, Debug, PartialEq)]
pub enum AttrData {
    Float(Vec<f32>),
    Int(Vec<i32>),
    Float2(Vec<Vec2>),
    Float3(Vec<Vec3>),
    /// sRGB bytes with alpha.
    ByteColor(Vec<[u8; 4]>),
}

impl AttrData {
    fn len(&self) -> usize {
        match self {
            AttrData::Float(v) => v.len(),
            AttrData::Int(v) => v.len(),
            AttrData::Float2(v) => v.len(),
            AttrData::Float3(v) => v.len(),
            AttrData::ByteColor(v) => v.len(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Attribute {
    pub name: String,
    pub domain: Domain,
    pub data: AttrData,
}

/// A material: Blender's material colour (linear RGBA), roughness and metallic. Blender 4.2
/// uses them in the viewport; Blender 5.x builds a Principled BSDF node tree from them.
#[derive(Clone, Debug, PartialEq)]
pub struct BlendMaterial {
    pub name: String,
    pub color: [f32; 4],
    pub roughness: f32,
    pub metallic: f32,
}

/// A shape key: every point's position, shown at `value` (0..=1).
#[derive(Clone, Debug, PartialEq)]
pub struct ShapeKey {
    pub name: String,
    pub positions: Vec<Vec3>,
    pub value: f32,
    /// When set, the key is part of a stepped animation: fully on from this frame until the
    /// next animated key's frame, off otherwise.
    pub frame: Option<i32>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct BlendMesh {
    pub name: String,
    pub positions: Vec<Vec3>,
    /// Each face's first corner, plus the total corner count at the end.
    pub face_offsets: Vec<u32>,
    /// Each corner's point.
    pub corner_verts: Vec<u32>,
    pub attributes: Vec<Attribute>,
    /// The byte-colour point attribute to show as the active and default colour.
    pub color_attribute: Option<String>,
    pub material: Option<BlendMaterial>,
    /// The first key is the basis ("Basis", the rest positions) and is added by the writer.
    pub shape_keys: Vec<ShapeKey>,
    /// Vertex groups: name and a weight per point (0 = not in the group).
    pub vertex_groups: Vec<(String, Vec<f32>)>,
}

/// Hair strands (a Blender "hair curves" object, 4.2 and later).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BlendHair {
    pub name: String,
    pub positions: Vec<Vec3>,
    /// Points per strand.
    pub points_per_curve: usize,
    pub radius: f32,
    pub attributes: Vec<Attribute>,
    /// The mesh object the strands grow on (an index into [`BlendScene::objects`]).
    pub surface: Option<usize>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum BlendData {
    #[default]
    Empty,
    Mesh(Box<BlendMesh>),
    Hair(Box<BlendHair>),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct BlendObject {
    pub name: String,
    /// An index into [`BlendScene::objects`].
    pub parent: Option<usize>,
    /// An index into [`BlendScene::collections`]; `None`: the scene's own collection.
    pub collection: Option<usize>,
    /// Where the object is in the world, in Blender's space (Z up).
    pub world: Mat4,
    pub data: BlendData,
    pub props: Vec<(String, IdProp)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BlendCollection {
    pub name: String,
    /// An index into [`BlendScene::collections`]; `None`: under the scene's own collection.
    pub parent: Option<usize>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BlendScene {
    pub name: String,
    pub fps: u32,
    pub frame_start: i32,
    pub frame_end: i32,
    pub frame_current: i32,
    /// Blender's space (Z up), m/s².
    pub gravity: Vec3,
    pub props: Vec<(String, IdProp)>,
    pub collections: Vec<BlendCollection>,
    pub objects: Vec<BlendObject>,
}

impl Default for BlendScene {
    fn default() -> Self {
        BlendScene {
            name: "Scene".into(),
            fps: 24,
            frame_start: 1,
            frame_end: 250,
            frame_current: 1,
            gravity: Vec3::new(0.0, 0.0, -9.81),
            props: Vec::new(),
            collections: Vec::new(),
            objects: Vec::new(),
        }
    }
}

// ================================================================================ writing

/// Names unique within one kind of data block, cut to Blender 4.2's 63 bytes.
#[derive(Default)]
struct Names(HashMap<[u8; 2], std::collections::HashSet<String>>);

impl Names {
    fn unique(&mut self, code: [u8; 2], name: &str) -> String {
        let taken = self.0.entry(code).or_default();
        let clean = if name.is_empty() { "Unnamed" } else { name };
        let base = fit(clean, 63).to_owned();
        if taken.insert(base.clone()) {
            return base;
        }
        for i in 1.. {
            let suffix = format!(".{i:03}");
            let n = format!("{}{suffix}", fit(clean, 63 - suffix.len()));
            if taken.insert(n.clone()) {
                return n;
            }
        }
        unreachable!()
    }
}

fn id_rec(ty: &'static str, code: [u8; 2], name: &str) -> Rec {
    let mut r = Rec::new(ty);
    let full = format!("{}{}{name}", code[0] as char, code[1] as char);
    r.text("id.name", &full);
    r
}

/// Write `props` as the ID property group at `root` (after the owner's block).
fn write_props(f: &mut FileOut, root: u64, props: &[(String, IdProp)]) {
    write_group(f, root, Rec::new("IDProperty"), props);
}

/// Write the group `group` at `at`, then its children (a group's block comes before theirs).
fn write_group(f: &mut FileOut, at: u64, mut group: Rec, props: &[(String, IdProp)]) {
    let addrs: Vec<u64> = props.iter().map(|_| f.addr()).collect();
    group.num("type", &[IDP_GROUP as f64]).num("len", &[props.len() as f64]);
    if let (Some(first), Some(last)) = (addrs.first(), addrs.last()) {
        group.ptr("data.group.first", *first).ptr("data.group.last", *last);
    }
    f.rec(b"DATA", at, &group);
    for (i, (name, value)) in props.iter().enumerate() {
        let mut p = Rec::new("IDProperty");
        p.text("name", name);
        if i > 0 {
            p.ptr("prev", addrs[i - 1]);
        }
        if i + 1 < addrs.len() {
            p.ptr("next", addrs[i + 1]);
        }
        let mut data: Option<Vec<u8>> = None;
        match value {
            IdProp::Int(v) => {
                p.num("type", &[IDP_INT as f64]).num("data.val", &[f64::from(*v)]);
            }
            IdProp::Bool(v) => {
                p.num("type", &[IDP_BOOLEAN as f64]).num("data.val", &[f64::from(u8::from(*v))]);
            }
            IdProp::Double(v) => {
                // The 8 bytes of the double sit where `val` and `val2` are.
                let b = v.to_le_bytes();
                let lo = i32::from_le_bytes([b[0], b[1], b[2], b[3]]);
                let hi = i32::from_le_bytes([b[4], b[5], b[6], b[7]]);
                p.num("type", &[IDP_DOUBLE as f64])
                    .num("data.val", &[f64::from(lo)])
                    .num("data.val2", &[f64::from(hi)]);
            }
            IdProp::Str(s) => {
                let mut b = s.as_bytes().to_vec();
                b.push(0);
                p.num("type", &[IDP_STRING as f64]).num("len", &[b.len() as f64]).num("totallen", &[b.len() as f64]);
                data = Some(b);
            }
            IdProp::Ints(v) => {
                p.num("type", &[IDP_ARRAY as f64]).num("subtype", &[IDP_INT as f64]);
                p.num("len", &[v.len() as f64]).num("totallen", &[v.len() as f64]);
                data = Some(i32s(v.iter().copied()));
            }
            IdProp::Doubles(v) => {
                p.num("type", &[IDP_ARRAY as f64]).num("subtype", &[IDP_DOUBLE as f64]);
                p.num("len", &[v.len() as f64]).num("totallen", &[v.len() as f64]);
                data = Some(v.iter().flat_map(|x| x.to_le_bytes()).collect());
            }
            IdProp::Group(children) => {
                write_group(f, addrs[i], p, children);
                continue;
            }
        }
        match data {
            Some(bytes) => {
                let a = f.addr();
                p.ptr("data.pointer", a);
                f.rec(b"DATA", addrs[i], &p);
                f.raw(a, &bytes);
            }
            None => f.rec(b"DATA", addrs[i], &p),
        }
    }
}

/// One custom-data layer: its type, name, data block address, the structure of its values,
/// their count and bytes.
struct Layer {
    ty: i32,
    name: String,
    data: u64,
    sdna: &'static str,
    count: usize,
    bytes: Vec<u8>,
}

/// The layers of one custom-data block (`vdata`, `ldata`, ...).
struct Layers {
    list: Vec<Layer>,
}

impl Layers {
    fn new() -> Self {
        Layers { list: Vec::new() }
    }

    fn add(&mut self, f: &mut FileOut, ty: i32, name: &str, sdna: &'static str, count: usize, bytes: Vec<u8>) {
        let data = f.addr();
        self.list.push(Layer { ty, name: name.to_owned(), data, sdna, count, bytes });
    }

    fn attribute(&mut self, f: &mut FileOut, a: &Attribute) {
        let n = a.data.len();
        match &a.data {
            AttrData::Float(v) => self.add(f, CD_PROP_FLOAT, &a.name, "MFloatProperty", n, f32s(v.iter().copied())),
            AttrData::Int(v) => self.add(f, CD_PROP_INT32, &a.name, "MIntProperty", n, i32s(v.iter().copied())),
            AttrData::Float2(v) => {
                self.add(f, CD_PROP_FLOAT2, &a.name, "vec2f", n, f32s(v.iter().flat_map(|p| [p.x, p.y])))
            }
            AttrData::Float3(v) => {
                self.add(f, CD_PROP_FLOAT3, &a.name, "vec3f", n, f32s(v.iter().flat_map(|p| p.to_array())))
            }
            AttrData::ByteColor(v) => {
                self.add(f, CD_PROP_BYTE_COLOR, &a.name, "MLoopCol", n, v.iter().flatten().copied().collect())
            }
        }
    }

    /// Fill the `CustomData` at `path` in `rec`; returns what to write after the owner.
    fn fill(self, f: &mut FileOut, rec: &mut Rec, path: &str) -> Option<(u64, Self)> {
        if self.list.is_empty() {
            rec.num(&format!("{path}.typemap"), &[-1.0; TYPEMAP_LEN]);
            return None;
        }
        let mut typemap = [-1.0; TYPEMAP_LEN];
        for (i, l) in self.list.iter().enumerate() {
            let t = l.ty as usize;
            if t < TYPEMAP_LEN && typemap[t] < 0.0 {
                typemap[t] = i as f64;
            }
        }
        let a = f.addr();
        rec.ptr(&format!("{path}.layers"), a)
            .num(&format!("{path}.typemap"), &typemap)
            .num(&format!("{path}.totlayer"), &[self.list.len() as f64])
            .num(&format!("{path}.maxlayer"), &[self.list.len() as f64]);
        Some((a, self))
    }

    fn write(f: &mut FileOut, at: u64, layers: Self) {
        let mut all = Vec::new();
        for l in &layers.list {
            let mut r = Rec::new("CustomDataLayer");
            r.num("type", &[f64::from(l.ty)]).text("name", &l.name).ptr("data", l.data);
            all.extend_from_slice(r.bytes());
        }
        f.structs(b"DATA", "CustomDataLayer", at, layers.list.len(), &all);
        for l in layers.list {
            if l.count > 0 {
                f.structs(b"DATA", l.sdna, l.data, l.count, &l.bytes);
            }
        }
    }
}

/// Local location, rotation (XYZ Euler, radians) and scale of a matrix.
fn decompose(m: Mat4) -> (Vec3, Vec3, Vec3) {
    let (scale, rot, loc) = m.to_scale_rotation_translation();
    // Blender's XYZ Euler applies X, then Y, then Z: R = Rz·Ry·Rx.
    let (z, y, x) = rot.to_euler(EulerRot::ZYX);
    (loc, Vec3::new(x, y, z), scale)
}

/// The parent of each object after dropping loops and out-of-range indices.
fn checked_parents(objects: &[BlendObject]) -> Vec<Option<usize>> {
    let mut parents: Vec<Option<usize>> =
        objects.iter().enumerate().map(|(i, o)| o.parent.filter(|&p| p < objects.len() && p != i)).collect();
    for i in 0..parents.len() {
        let mut seen = 0;
        let mut at = parents[i];
        while let Some(p) = at {
            seen += 1;
            if p == i || seen > objects.len() {
                parents[i] = None;
                break;
            }
            at = parents[p];
        }
    }
    parents
}

/// Encode `scene` as a `.blend` file.
pub fn write_blend(scene: &BlendScene) -> Result<Vec<u8>> {
    let mut f = FileOut::new();
    let mut names = Names::default();
    let n = scene.objects.len();
    let parents = checked_parents(&scene.objects);
    let collections: Vec<Option<usize>> = {
        // Parents must be earlier collections (no loops).
        scene.collections.iter().enumerate().map(|(i, c)| c.parent.filter(|&p| p < i)).collect()
    };

    let scene_addr = f.addr();
    let view_layer = f.addr();
    let glob_addr = f.addr();
    let ob_addr: Vec<u64> = (0..n).map(|_| f.addr()).collect();
    let gr_addr: Vec<u64> = scene.collections.iter().map(|_| f.addr()).collect();

    // ------------------------------------------------------------------ GLOB
    let mut g = Rec::new("FileGlobal");
    g.text("subvstr", &format!("{SUBVERSION:4}"))
        .num("subversion", &[SUBVERSION as f64])
        .num("minversion", &[MIN_VERSION as f64])
        .num("minsubversion", &[MIN_SUBVERSION as f64])
        .ptr("curscene", scene_addr)
        .ptr("cur_view_layer", view_layer);
    f.rec(b"GLOB", glob_addr, &g);

    // ------------------------------------------------------------------ scene
    let scene_name = names.unique(*b"SC", &scene.name);
    let mut sc = id_rec("Scene", *b"SC", &scene_name);
    let tools = f.addr();
    let master = f.addr();
    let props_addr = (!scene.props.is_empty()).then(|| f.addr());
    if let Some(a) = props_addr {
        sc.ptr("id.properties", a);
    }
    let fps = scene.fps.clamp(1, i16::MAX as u32);
    sc.ptr("toolsettings", tools)
        .ptr("view_layers.first", view_layer)
        .ptr("view_layers.last", view_layer)
        .ptr("master_collection", master)
        .num("r.cfra", &[f64::from(scene.frame_current)])
        .num("r.sfra", &[f64::from(scene.frame_start)])
        .num("r.efra", &[f64::from(scene.frame_end.max(scene.frame_start))])
        .num("r.frame_step", &[1.0])
        .num("r.size", &[100.0])
        .num("r.frs_sec", &[f64::from(fps)])
        .num("r.frs_sec_base", &[1.0])
        // Time remapping off (old 100 frames = new 100 frames); a zero here freezes time.
        .num("r.framelen", &[1.0])
        .num("r.images", &[100.0])
        .num("r.framapto", &[100.0])
        .num("r.xsch", &[1920.0])
        .num("r.ysch", &[1080.0])
        .num("r.xasp", &[1.0])
        .num("r.yasp", &[1.0])
        .text("r.engine", "BLENDER_EEVEE_NEXT")
        .num("unit.scale_length", &[1.0])
        .num("unit.system", &[1.0]) // metric
        .num("unit.length_unit", &[3.0]) // metres
        .num("unit.mass_unit", &[2.0]) // kilograms
        .num("unit.time_unit", &[3.0]) // seconds
        .num("physics_settings.gravity", &scene.gravity.to_array().map(f64::from))
        .num("physics_settings.flag", &[1.0]); // use gravity
    f.rec(b"SC\0\0", scene_addr, &sc);
    if let Some(a) = props_addr {
        write_props(&mut f, a, &scene.props);
    }
    write_tool_settings(&mut f, tools);
    let mut vl = Rec::new("ViewLayer");
    let lc = f.addr();
    vl.text("name", "ViewLayer")
        .num("flag", &[5.0])
        .num("layflag", &[32767.0])
        .num("passflag", &[1.0])
        .num("pass_alpha_threshold", &[0.5])
        .ptr("layer_collections.first", lc)
        .ptr("layer_collections.last", lc)
        .ptr("active_collection", lc);
    f.rec(b"DATA", view_layer, &vl);
    let mut l = Rec::new("LayerCollection");
    l.ptr("collection", master).num("local_collections_bits", &[-1.0]);
    f.rec(b"DATA", lc, &l);
    // The scene's own collection: an embedded ID written with the scene.
    let mut mc = id_rec("Collection", *b"GR", "Scene Collection");
    mc.num("id.flag", &[ID_FLAG_EMBEDDED as f64]).ptr("owner_id", scene_addr).num("color_tag", &[-1.0]);
    let in_master: Vec<usize> =
        (0..n).filter(|&i| scene.objects[i].collection.is_none_or(|c| c >= collections.len())).collect();
    let top: Vec<usize> = (0..scene.collections.len()).filter(|&c| collections[c].is_none()).collect();
    let tail = collection_lists(&mut f, &mut mc, &in_master, &ob_addr, &top, &gr_addr);
    f.rec(b"DATA", master, &mc);
    tail(&mut f);

    // ------------------------------------------------------------------ collections
    for (c, col) in scene.collections.iter().enumerate() {
        let name = names.unique(*b"GR", &col.name);
        let mut r = id_rec("Collection", *b"GR", &name);
        r.num("color_tag", &[-1.0]);
        let objs: Vec<usize> = (0..n).filter(|&i| scene.objects[i].collection == Some(c)).collect();
        let kids: Vec<usize> = (0..scene.collections.len()).filter(|&k| collections[k] == Some(c)).collect();
        let tail = collection_lists(&mut f, &mut r, &objs, &ob_addr, &kids, &gr_addr);
        f.rec(b"GR\0\0", gr_addr[c], &r);
        tail(&mut f);
    }

    // ------------------------------------------------------------------ objects and data
    let worlds: Vec<Mat4> = scene.objects.iter().map(|o| o.world).collect();
    for (i, ob) in scene.objects.iter().enumerate() {
        let name = names.unique(*b"OB", &ob.name);
        let mut r = id_rec("Object", *b"OB", &name);
        let local = match parents[i] {
            Some(p) => worlds[p].inverse() * worlds[i],
            None => worlds[i],
        };
        let (loc, rot, scale) = decompose(local);
        const IDENTITY: [f64; 16] = [1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.];
        r.num("loc", &loc.to_array().map(f64::from))
            .num("rot", &rot.to_array().map(f64::from))
            .num("size", &scale.to_array().map(f64::from))
            .num("dscale", &[1.0; 3])
            .num("quat", &[1.0, 0.0, 0.0, 0.0])
            .num("dquat", &[1.0, 0.0, 0.0, 0.0])
            .num("rotAxis", &[0.0, 1.0, 0.0])
            .num("drotAxis", &[0.0, 1.0, 0.0])
            .num("parentinv", &IDENTITY)
            .num("constinv", &IDENTITY)
            .num("rotmode", &[1.0]) // XYZ Euler
            .num("flag", &[2048.0])
            .num("protectflag", &[1024.0])
            .num("trackflag", &[1.0])
            .num("upflag", &[2.0])
            .num("duplicator_visibility_flag", &[3.0])
            .num("base_flag", &[214.0])
            .num("col_group", &[1.0])
            .num("col_mask", &[-1.0])
            .num("dt", &[5.0]) // textured
            .num("empty_drawtype", &[2.0]) // plain axes
            .num("empty_drawsize", &[1.0])
            .num("dupfacesca", &[1.0])
            .num("col", &[1.0; 4]);
        if let Some(p) = parents[i] {
            r.ptr("parent", ob_addr[p]);
        }
        let props_addr = (!ob.props.is_empty()).then(|| f.addr());
        if let Some(a) = props_addr {
            r.ptr("id.properties", a);
        }
        let data_addr = f.addr();
        let mut slots = None;
        match &ob.data {
            BlendData::Empty => {
                r.num("type", &[OB_EMPTY as f64]);
            }
            BlendData::Mesh(m) => {
                r.num("type", &[OB_MESH as f64]).ptr("data", data_addr);
                if m.material.is_some() {
                    let (mat, bits) = (f.addr(), f.addr());
                    r.ptr("mat", mat).ptr("matbits", bits).num("totcol", &[1.0]).num("actcol", &[1.0]);
                    slots = Some((mat, bits));
                }
                if !m.vertex_groups.is_empty() {
                    r.num("actdef", &[1.0]);
                }
            }
            BlendData::Hair(_) => {
                r.num("type", &[OB_CURVES as f64]).ptr("data", data_addr);
            }
        }
        f.rec(b"OB\0\0", ob_addr[i], &r);
        if let Some(a) = props_addr {
            write_props(&mut f, a, &ob.props);
        }
        if let Some((mat, bits)) = slots {
            // The object's own slot is empty: the material comes from the mesh.
            f.raw(mat, &ptrs([0]));
            f.raw(bits, &[0]);
        }
        match &ob.data {
            BlendData::Empty => {}
            BlendData::Mesh(m) => write_mesh(&mut f, &mut names, data_addr, m)?,
            BlendData::Hair(h) => {
                let surface = h.surface.filter(|&s| s < n).map(|s| ob_addr[s]);
                write_hair(&mut f, &mut names, data_addr, h, surface)?;
            }
        }
    }
    f.finish()
}

/// Fill a collection's object and child lists; returns the writer of their blocks, to run
/// after the collection's own block.
fn collection_lists(
    f: &mut FileOut,
    r: &mut Rec,
    objects: &[usize],
    ob_addr: &[u64],
    children: &[usize],
    gr_addr: &[u64],
) -> impl FnOnce(&mut FileOut) + use<> {
    let oa: Vec<u64> = objects.iter().map(|_| f.addr()).collect();
    let ca: Vec<u64> = children.iter().map(|_| f.addr()).collect();
    if let (Some(a), Some(b)) = (oa.first(), oa.last()) {
        r.ptr("gobject.first", *a).ptr("gobject.last", *b);
    }
    if let (Some(a), Some(b)) = (ca.first(), ca.last()) {
        r.ptr("children.first", *a).ptr("children.last", *b);
    }
    let mut recs = Vec::new();
    for (k, &o) in objects.iter().enumerate() {
        let mut c = Rec::new("CollectionObject");
        c.ptr("ob", ob_addr[o]);
        if k > 0 {
            c.ptr("prev", oa[k - 1]);
        }
        if k + 1 < oa.len() {
            c.ptr("next", oa[k + 1]);
        }
        recs.push((oa[k], c));
    }
    for (k, &ch) in children.iter().enumerate() {
        let mut c = Rec::new("CollectionChild");
        c.ptr("collection", gr_addr[ch]);
        if k > 0 {
            c.ptr("prev", ca[k - 1]);
        }
        if k + 1 < ca.len() {
            c.ptr("next", ca[k + 1]);
        }
        recs.push((ca[k], c));
    }
    move |f: &mut FileOut| {
        for (a, c) in recs {
            f.rec(b"DATA", a, &c);
        }
    }
}

/// Tool settings with Blender's usual defaults (edit and sculpt modes need them).
fn write_tool_settings(f: &mut FileOut, at: u64) {
    let mut t = Rec::new("ToolSettings");
    t.num("vgroup_weight", &[1.0])
        .num("doublimit", &[0.001])
        .num("object_flag", &[1.0])
        .num("selectmode", &[1.0])
        .num("uvcalc_flag", &[5.0])
        .num("uv_selectmode", &[1.0])
        .num("uvcalc_margin", &[0.001])
        .num("annotate_thickness", &[3.0])
        .num("autokey_mode", &[2.0])
        .num("transform_pivot_point", &[3.0])
        .num("proportional_size", &[1.0])
        .num("select_thresh", &[0.01])
        .num("snap_mode", &[256.0])
        .num("snap_uv_mode", &[256.0])
        .num("snap_anim_mode", &[1.0])
        .num("snap_flag", &[768.0])
        .num("snap_flag_anim", &[1.0])
        .num("snap_transform_mode_flag", &[1.0])
        .num("plane_axis", &[2.0])
        .num("snap_face_nearest_steps", &[1.0])
        .num("snap_mode_tools", &[63.0])
        .num("sculpt_paint_unified_size", &[35.0])
        .num("sculpt_paint_unified_alpha", &[0.5])
        .num("unified_paint_settings.size", &[50.0])
        .num("unified_paint_settings.unprojected_radius", &[0.29])
        .num("unified_paint_settings.alpha", &[0.5])
        .num("unified_paint_settings.weight", &[1.0])
        .num("unified_paint_settings.flag", &[33.0])
        .num("unified_paint_settings.input_samples", &[1.0])
        .num("unified_paint_settings.overlap_factor", &[0.2])
        .num("unified_paint_settings.size_pressure_value", &[1.0])
        .num("snap_angle_increment_2d", &[5f64.to_radians()])
        .num("snap_angle_increment_2d_precision", &[1f64.to_radians()])
        .num("snap_angle_increment_3d", &[5f64.to_radians()])
        .num("snap_angle_increment_3d_precision", &[1f64.to_radians()]);
    f.rec(b"DATA", at, &t);
}

fn check_len(what: &str, got: usize, want: usize) -> Result<()> {
    if got != want {
        return Err(Error::Format(format!(".blend export: {what} has {got} values, expected {want}")));
    }
    Ok(())
}

/// The unique edges of the faces, and each corner's edge (the edge from it to the next corner).
fn edges_of(face_offsets: &[u32], corner_verts: &[u32]) -> (Vec<[u32; 2]>, Vec<u32>) {
    let mut keys: Vec<(u64, u32)> = Vec::with_capacity(corner_verts.len());
    for w in face_offsets.windows(2) {
        let (s, e) = (w[0] as usize, w[1] as usize);
        for c in s..e {
            let a = corner_verts[c];
            let b = corner_verts[if c + 1 == e { s } else { c + 1 }];
            let (lo, hi) = (a.min(b), a.max(b));
            keys.push(((u64::from(lo) << 32) | u64::from(hi), c as u32));
        }
    }
    keys.sort_unstable();
    let mut edges = Vec::new();
    let mut corner_edges = vec![0u32; corner_verts.len()];
    let mut last = None;
    for (k, c) in keys {
        if last != Some(k) {
            edges.push([(k >> 32) as u32, k as u32]);
            last = Some(k);
        }
        corner_edges[c as usize] = (edges.len() - 1) as u32;
    }
    (edges, corner_edges)
}

fn write_mesh(f: &mut FileOut, names: &mut Names, at: u64, m: &BlendMesh) -> Result<()> {
    let nv = m.positions.len();
    let faces = m.face_offsets.len().saturating_sub(1);
    let nc = m.corner_verts.len();
    if m.face_offsets.first().copied().unwrap_or(0) != 0
        || m.face_offsets.last().copied().unwrap_or(0) as usize != nc
        || m.face_offsets.windows(2).any(|w| w[1] < w[0] + 3)
        || m.corner_verts.iter().any(|&v| v as usize >= nv)
    {
        return Err(Error::Format(format!(".blend export: {} has invalid faces", m.name)));
    }
    for a in &m.attributes {
        let want = match a.domain {
            Domain::Point => nv,
            Domain::Face => faces,
            Domain::Corner => nc,
            Domain::Curve => 0,
        };
        check_len(&format!("attribute {}", a.name), a.data.len(), want)?;
    }
    for k in &m.shape_keys {
        check_len(&format!("shape key {}", k.name), k.positions.len(), nv)?;
    }
    for (g, w) in &m.vertex_groups {
        check_len(&format!("vertex group {g}"), w.len(), nv)?;
    }
    let (edges, corner_edges) =
        if m.face_offsets.len() > 1 { edges_of(&m.face_offsets, &m.corner_verts) } else { (Vec::new(), Vec::new()) };
    let name = names.unique(*b"ME", &m.name);
    let mut r = id_rec("Mesh", *b"ME", &name);
    r.num("totvert", &[nv as f64])
        .num("totedge", &[edges.len() as f64])
        .num("totpoly", &[faces as f64])
        .num("totloop", &[nc as f64])
        .num("act_face", &[-1.0])
        .num("size", &[1.0; 3])
        .num("texflag", &[3.0])
        .num("editflag", &[1.0])
        .num("flag", &[16640.0])
        .num("remesh_voxel_size", &[0.1])
        .num("face_sets_color_default", &[1.0]);
    let offsets = f.addr();
    if faces > 0 {
        r.ptr("poly_offset_indices", offsets);
    }
    let mat = m.material.as_ref().map(|_| (f.addr(), f.addr()));
    if let Some((slots, _)) = mat {
        r.ptr("mat", slots).num("totcol", &[1.0]);
    }
    let color = m.color_attribute.as_ref().filter(|c| m.attributes.iter().any(|a| &a.name == *c));
    let color_names = color.map(|_| (f.addr(), f.addr()));
    if let Some((a, d)) = color_names {
        r.ptr("active_color_attribute", a).ptr("default_color_attribute", d);
    }
    let key = (!m.shape_keys.is_empty()).then(|| f.addr());
    if let Some(k) = key {
        r.ptr("key", k);
    }
    let groups: Vec<u64> = m.vertex_groups.iter().map(|_| f.addr()).collect();
    if let (Some(a), Some(b)) = (groups.first(), groups.last()) {
        r.ptr("vertex_group_names.first", *a)
            .ptr("vertex_group_names.last", *b)
            .num("vertex_group_active_index", &[0.0]);
    }

    let mut vdata = Layers::new();
    let mut edata = Layers::new();
    let mut pdata = Layers::new();
    let mut ldata = Layers::new();
    // Vertex groups: one weight list per point that is in any group.
    let mut dverts = None;
    if !m.vertex_groups.is_empty() {
        let mut list = Rec::new("MDeformVert");
        let mut all = Vec::with_capacity(nv * list.buf.len());
        let mut weights = Vec::new();
        for v in 0..nv {
            let w: Vec<(usize, f32)> = m
                .vertex_groups
                .iter()
                .enumerate()
                .filter(|(_, (_, w))| w[v] > 0.0)
                .map(|(g, (_, w))| (g, w[v]))
                .collect();
            list.buf.fill(0);
            if !w.is_empty() {
                let a = f.addr();
                list.ptr("dw", a).num("totweight", &[w.len() as f64]);
                weights.push((a, w));
            }
            all.extend_from_slice(list.bytes());
        }
        vdata.add(f, CD_MDEFORMVERT, "", "MDeformVert", nv, all);
        dverts = Some(weights);
    }
    vdata.add(f, CD_PROP_FLOAT3, "position", "vec3f", nv, f32s(m.positions.iter().flat_map(|p| p.to_array())));
    edata.add(
        f,
        CD_PROP_INT32_2D,
        ".edge_verts",
        "vec2i",
        edges.len(),
        i32s(edges.iter().flatten().map(|&v| v as i32)),
    );
    ldata.add(f, CD_PROP_INT32, ".corner_vert", "MIntProperty", nc, i32s(m.corner_verts.iter().map(|&v| v as i32)));
    ldata.add(f, CD_PROP_INT32, ".corner_edge", "MIntProperty", nc, i32s(corner_edges.iter().map(|&v| v as i32)));
    for a in &m.attributes {
        match a.domain {
            Domain::Point => vdata.attribute(f, a),
            Domain::Face => pdata.attribute(f, a),
            Domain::Corner => ldata.attribute(f, a),
            Domain::Curve => {}
        }
    }
    let v = vdata.fill(f, &mut r, "vdata");
    let e = edata.fill(f, &mut r, "edata");
    let p = pdata.fill(f, &mut r, "pdata");
    let l = ldata.fill(f, &mut r, "ldata");
    f.rec(b"ME\0\0", at, &r);
    for (i, (a, (gname, _))) in groups.iter().zip(&m.vertex_groups).enumerate() {
        let mut g = Rec::new("bDeformGroup");
        g.text("name", gname);
        if i > 0 {
            g.ptr("prev", groups[i - 1]);
        }
        if i + 1 < groups.len() {
            g.ptr("next", groups[i + 1]);
        }
        f.rec(b"DATA", *a, &g);
    }
    for (addr, layers) in [v, e, p, l].into_iter().flatten() {
        Layers::write(f, addr, layers);
    }
    if let Some(weights) = dverts {
        for (a, w) in weights {
            let mut b = Vec::with_capacity(w.len() * 8);
            for (g, x) in &w {
                b.extend_from_slice(&(*g as i32).to_le_bytes());
                b.extend_from_slice(&x.to_le_bytes());
            }
            f.structs(b"DATA", "MDeformWeight", a, w.len(), &b);
        }
    }
    if faces > 0 {
        f.raw(offsets, &i32s(m.face_offsets.iter().map(|&o| o as i32)));
    }
    let mat_addr = m.material.as_ref().map(|_| f.addr());
    if let (Some((slots, _)), Some(ma)) = (mat, mat_addr) {
        f.raw(slots, &ptrs([ma]));
    }
    if let (Some((a, d)), Some(c)) = (color_names, color) {
        f.text(a, c);
        f.text(d, c);
    }
    if let Some(k) = key {
        write_key(f, names, k, at, &name, m)?;
    }
    if let (Some(material), Some(ma)) = (&m.material, mat_addr) {
        let mname = names.unique(*b"MA", &material.name);
        let mut r = id_rec("Material", *b"MA", &mname);
        let [cr, cg, cb, ca] = material.color.map(f64::from);
        r.num("r", &[cr])
            .num("g", &[cg])
            .num("b", &[cb])
            .num("a", &[ca])
            .num("specr", &[1.0])
            .num("specg", &[1.0])
            .num("specb", &[1.0])
            .num("spec", &[0.5])
            .num("roughness", &[f64::from(material.roughness)])
            .num("metallic", &[f64::from(material.metallic)])
            .num("pr_type", &[1.0])
            .num("blend_shadow", &[1.0])
            .num("blend_flag", &[64.0])
            .num("alpha_threshold", &[0.5]);
        f.rec(b"MA\0\0", ma, &r);
    }
    Ok(())
}

/// Blender's code for shape-key data, as an action's target type ('K','E').
const ID_KE: i64 = 0x454B;

/// The shape keys of `m` (after the mesh at `mesh`), with the action that steps the animated
/// ones.
fn write_key(f: &mut FileOut, names: &mut Names, at: u64, mesh: u64, mesh_name: &str, m: &BlendMesh) -> Result<()> {
    let nv = m.positions.len();
    let mut keys: Vec<(&str, &[Vec3], f32)> = vec![("Basis", &m.positions, 0.0)];
    keys.extend(m.shape_keys.iter().map(|k| (k.name.as_str(), k.positions.as_slice(), k.value)));
    let blocks: Vec<u64> = keys.iter().map(|_| f.addr()).collect();
    let data: Vec<u64> = keys.iter().map(|_| f.addr()).collect();
    let name = names.unique(*b"KE", &format!("{mesh_name} Keys"));
    let mut r = id_rec("Key", *b"KE", &name);
    let animated: Vec<(usize, i32)> =
        m.shape_keys.iter().enumerate().filter_map(|(i, k)| k.frame.map(|fr| (i + 1, fr))).collect();
    let adt = (!animated.is_empty()).then(|| (f.addr(), f.addr()));
    r.ptr("refkey", blocks[0])
        .num("elemstr", &[3.0, 4.0])
        .num("elemsize", &[12.0])
        .ptr("block.first", blocks[0])
        .ptr("block.last", *blocks.last().unwrap_or(&blocks[0]))
        .ptr("from", mesh)
        .num("totkey", &[keys.len() as f64])
        .num("type", &[1.0]) // relative keys
        .num("uidgen", &[(keys.len() + 1) as f64]);
    if let Some((a, _)) = adt {
        r.ptr("adt", a);
    }
    f.rec(b"KE\0\0", at, &r);
    if let Some((a, action)) = adt {
        let mut d = Rec::new("AnimData");
        d.ptr("action", action).num("act_influence", &[1.0]);
        f.rec(b"DATA", a, &d);
    }
    for (i, (kname, pos, value)) in keys.iter().enumerate() {
        let mut b = Rec::new("KeyBlock");
        b.num("pos", &[i as f64 * 0.1])
            .num("curval", &[f64::from(*value)])
            .num("totelem", &[nv as f64])
            .num("uid", &[(i + 1) as f64])
            .ptr("data", data[i])
            .text("name", kname)
            .num("slidermax", &[1.0]);
        if i > 0 {
            b.ptr("prev", blocks[i - 1]);
        }
        if i + 1 < blocks.len() {
            b.ptr("next", blocks[i + 1]);
        }
        f.rec(b"DATA", blocks[i], &b);
        f.raw(data[i], &f32s(pos.iter().flat_map(|p| p.to_array())));
    }
    if let Some((_, action)) = adt {
        write_action(f, names, action, &format!("{mesh_name} Bake"), &keys, &animated);
    }
    Ok(())
}

/// A legacy action (Blender 5.x upgrades it to its layered actions on load) with one constant
/// F-curve per animated key: 1 from its frame until the next animated key's frame, else 0.
fn write_action(
    f: &mut FileOut,
    names: &mut Names,
    at: u64,
    name: &str,
    keys: &[(&str, &[Vec3], f32)],
    animated: &[(usize, i32)],
) {
    let name = names.unique(*b"AC", name);
    let mut r = id_rec("bAction", *b"AC", &name);
    let curves: Vec<(u64, u64, u64)> = animated.iter().map(|_| (f.addr(), f.addr(), f.addr())).collect();
    let first = animated.iter().map(|a| a.1).min().unwrap_or(0);
    let last = animated.iter().map(|a| a.1).max().unwrap_or(0);
    r.ptr("curves.first", curves[0].0)
        .ptr("curves.last", curves[curves.len() - 1].0)
        .num("idroot", &[ID_KE as f64])
        .num("frame_start", &[f64::from(first - 1)])
        .num("frame_end", &[f64::from(last)]);
    f.rec(b"AC\0\0", at, &r);
    let mut frames: Vec<i32> = animated.iter().map(|a| a.1).collect();
    frames.sort_unstable();
    // Every curve starts off one frame before the first animated key (the rest pose).
    let start = first - 1;
    for (k, &(key, frame)) in animated.iter().enumerate() {
        let next = frames.get(frames.partition_point(|&x| x <= frame)).copied();
        let mut points: Vec<(f32, f32)> = vec![(start as f32, 0.0)];
        points.push((frame as f32, 1.0));
        if let Some(n) = next {
            points.push((n as f32, 0.0));
        }
        let (fc_addr, bezt_addr, path_addr) = curves[k];
        let mut fc = Rec::new("FCurve");
        fc.ptr("bezt", bezt_addr)
            .num("totvert", &[points.len() as f64])
            .num("flag", &[1.0]) // visible
            .num("auto_smoothing", &[1.0])
            .ptr("rna_path", path_addr);
        if k > 0 {
            fc.ptr("prev", curves[k - 1].0);
        }
        if k + 1 < curves.len() {
            fc.ptr("next", curves[k + 1].0);
        }
        f.rec(b"DATA", fc_addr, &fc);
        let mut all = Vec::new();
        for (x, y) in &points {
            let mut b = Rec::new("BezTriple");
            let (x, y) = (f64::from(*x), f64::from(*y));
            b.num("vec", &[x - 1.0 / 3.0, y, 0.0, x, y, 0.0, x + 1.0 / 3.0, y, 0.0])
                .num("ipo", &[0.0]) // constant
                .num("h1", &[4.0]) // automatic (clamped) handles
                .num("h2", &[4.0])
                .num("back", &[1.70158])
                .num("amplitude", &[0.8])
                .num("period", &[4.1])
                .num("auto_handle_type", &[1.0]);
            all.extend_from_slice(b.bytes());
        }
        f.structs(b"DATA", "BezTriple", bezt_addr, points.len(), &all);
        f.text(path_addr, &format!("key_blocks[\"{}\"].value", escape(keys[key].0)));
    }
}

/// A name inside a quoted RNA path.
fn escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

fn write_hair(f: &mut FileOut, names: &mut Names, at: u64, h: &BlendHair, surface: Option<u64>) -> Result<()> {
    let ppc = h.points_per_curve.max(1);
    let np = h.positions.len();
    if !np.is_multiple_of(ppc) {
        return Err(Error::Format(format!(".blend export: {} has {np} points, not a multiple of {ppc}", h.name)));
    }
    let nc = np / ppc;
    for a in &h.attributes {
        let want = match a.domain {
            Domain::Point => np,
            Domain::Curve => nc,
            _ => usize::MAX,
        };
        check_len(&format!("attribute {}", a.name), a.data.len(), want)?;
    }
    let name = names.unique(*b"CV", &h.name);
    let mut r = id_rec("Curves", *b"CV", &name);
    let offsets = f.addr();
    r.ptr("geometry.curve_offsets", offsets)
        .num("geometry.point_size", &[np as f64])
        .num("geometry.curve_size", &[nc as f64]);
    if let Some(s) = surface {
        r.ptr("surface", s);
    }
    let mut points = Layers::new();
    let mut curves = Layers::new();
    points.add(f, CD_PROP_FLOAT3, "position", "vec3f", np, f32s(h.positions.iter().flat_map(|p| p.to_array())));
    points.add(f, CD_PROP_FLOAT, "radius", "MFloatProperty", np, f32s(std::iter::repeat_n(h.radius, np)));
    for a in &h.attributes {
        match a.domain {
            Domain::Point => points.attribute(f, a),
            _ => curves.attribute(f, a),
        }
    }
    let p = points.fill(f, &mut r, "geometry.point_data");
    let c = curves.fill(f, &mut r, "geometry.curve_data");
    f.rec(b"CV\0\0", at, &r);
    for (addr, layers) in [p, c].into_iter().flatten() {
        Layers::write(f, addr, layers);
    }
    f.raw(offsets, &i32s((0..=nc).map(|i| (i * ppc) as i32)));
    Ok(())
}

// ================================================================================ Meadow export

/// What [`encode_blend`] needs beyond each piece's mesh, per piece (same order as the pieces).
#[derive(Clone, Debug, Default)]
pub struct BlendPieceInfo {
    /// The piece (index into the pieces) this piece is parented to.
    pub parent: Option<usize>,
    /// The groups the piece is in, outermost first; they become nested collections.
    pub group_path: Vec<String>,
    /// The piece's render material (base colour, roughness, metallic).
    pub material: Option<oxy_mesh::render_material::RenderMaterial>,
}

/// Tessera's custom-property keys (the Tessera add-on's Meadow importer writes the same).
pub const ROLE_KEY: &str = "meadow_role";
pub const PIECE_KEY: &str = "meadow_piece";
pub const BAKE_KEY: &str = "meadow_bake";
pub const ENV_KEY: &str = "meadow_tessera_env";
/// Point attributes holding the hair's baked frames: `meadow_bake_00000`, `..._00001`, ...
pub const HAIR_BAKE_PREFIX: &str = "meadow_bake_";

/// Meadow (Y up) to Blender (Z up), as Blender's glTF importer turns points: (x, y, z) → (x, -z, y).
fn to_blender(p: Vec3) -> Vec3 {
    Vec3::new(p.x, -p.z, p.y)
}

fn srgb_to_linear(c: u8) -> f32 {
    let c = f32::from(c) / 255.0;
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

/// Faces from triangles, joining the pairs that share one of `diagonals` into quads (when the
/// UVs agree along the diagonal). Returns face offsets, corner points and each corner's
/// triangle and place in it.
fn faces_from(
    triangles: &[[u32; 3]],
    diagonals: &std::collections::HashSet<[u32; 2]>,
    uvs: Option<&[[Vec2; 3]]>,
) -> (Vec<u32>, Vec<u32>, Vec<(u32, u8)>) {
    let mut offsets = vec![0u32];
    let mut corners = Vec::with_capacity(triangles.len() * 3);
    let mut origin = Vec::with_capacity(triangles.len() * 3);
    let mut used = vec![false; triangles.len()];
    // Triangles by their directed diagonal edges (a → b): the partner of a triangle with the
    // diagonal a → b is the one with b → a.
    let mut by_edge: HashMap<(u32, u32), Vec<u32>> = HashMap::new();
    if !diagonals.is_empty() {
        for (t, tri) in triangles.iter().enumerate() {
            for k in 0..3 {
                let (a, b) = (tri[k], tri[(k + 1) % 3]);
                if diagonals.contains(&[a.min(b), a.max(b)]) {
                    by_edge.entry((a, b)).or_default().push(t as u32);
                }
            }
        }
    }
    let uv_at = |t: usize, v: u32| -> Option<Vec2> {
        let k = triangles[t].iter().position(|&x| x == v)?;
        uvs.map(|u| u[t][k])
    };
    for t in 0..triangles.len() {
        if used[t] {
            continue;
        }
        used[t] = true;
        let tri = triangles[t];
        let mut quad = None;
        if !diagonals.is_empty() {
            for k in 0..3 {
                let (a, b) = (tri[k], tri[(k + 1) % 3]);
                let key = [a.min(b), a.max(b)];
                if !diagonals.contains(&key) {
                    continue;
                }
                let other =
                    by_edge.get(&(b, a)).and_then(|l| l.iter().map(|&o| o as usize).find(|&o| o != t && !used[o]));
                if let Some(o) = other
                    && uv_at(t, a) == uv_at(o, a)
                    && uv_at(t, b) == uv_at(o, b)
                {
                    let d = triangles[o].iter().copied().find(|&x| x != a && x != b).unwrap_or(a);
                    quad = Some((o, k, d));
                    break;
                }
            }
        }
        match quad {
            Some((o, k, d)) => {
                used[o] = true;
                // t: a b c (a→b the diagonal), o: b a d. Quad: b c a d.
                let (a, b, c) = (tri[k], tri[(k + 1) % 3], tri[(k + 2) % 3]);
                let pos = |tt: usize, v: u32| triangles[tt].iter().position(|&x| x == v).unwrap_or(0) as u8;
                for (v, tt) in [(b, t), (c, t), (a, t), (d, o)] {
                    corners.push(v);
                    origin.push((tt as u32, pos(tt, v)));
                }
            }
            None => {
                for (k, &v) in tri.iter().enumerate() {
                    corners.push(v);
                    origin.push((t as u32, k as u8));
                }
            }
        }
        offsets.push(corners.len() as u32);
    }
    (offsets, corners, origin)
}

/// The scene a Meadow export writes: see the module docs. `physics` matches pieces by index.
pub fn build_scene(
    pieces: &[ExportPiece],
    info: &[BlendPieceInfo],
    physics: Option<&TesseraScene>,
) -> Result<(BlendScene, ExportStats)> {
    let mut scene = BlendScene::default();
    let default_info = BlendPieceInfo::default();
    // Frames as the glTF export picks them (every `step`th, the rest pose first).
    let (step, picked) = match physics {
        Some(s) => {
            let step = crate::tessera::frame_step(s);
            let total = s.frame_end.saturating_sub(s.frame_start) as usize;
            (step, (0..=total).filter(|k| (*k as u32).is_multiple_of(step)).collect::<Vec<usize>>())
        }
        None => (1, vec![0]),
    };
    if let Some(s) = physics {
        scene.fps = s.fps.max(1);
        scene.frame_start = s.frame_start as i32;
        scene.frame_current = s.frame_start as i32;
        scene.frame_end = s.frame_end.max(s.frame_start) as i32;
        let gravity = if s.environment.gravity_on { s.environment.gravity } else { Vec3::ZERO };
        scene.gravity = to_blender(gravity);
        scene.props.push((ENV_KEY.into(), IdProp::Str(crate::tessera::environment_json(&s.environment).to_string())));
    }
    let mut groups: HashMap<Vec<String>, usize> = HashMap::new();
    let mut object_of = vec![None; pieces.len()];
    let mut stats = ExportStats { pieces: 0, triangles: 0 };
    let mut hair_objects = Vec::new();
    for (i, piece) in pieces.iter().enumerate() {
        let info = info.get(i).unwrap_or(&default_info);
        let (g, remap, tri_remap) = visible_geometry_mapped(piece, None);
        if g.triangles.is_empty() {
            continue;
        }
        stats.pieces += 1;
        stats.triangles += g.triangles.len();
        let m = piece.mesh;
        // Collections for the group path, outermost first.
        let mut collection = None;
        // The exporter's own group path, or the piece's (Meadow's groups) when it gives none.
        let group_path = if info.group_path.is_empty() { &piece.group_path } else { &info.group_path };
        for depth in 1..=group_path.len() {
            let path = group_path[..depth].to_vec();
            let c = match groups.get(&path) {
                Some(&c) => c,
                None => {
                    scene.collections.push(BlendCollection { name: path[depth - 1].clone(), parent: collection });
                    groups.insert(path, scene.collections.len() - 1);
                    scene.collections.len() - 1
                }
            };
            collection = Some(c);
        }
        let points: Vec<Vec3> = g.positions.iter().map(|&p| to_blender(p)).collect();
        let (lo, hi) =
            points.iter().fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(lo, hi), &p| (lo.min(p), hi.max(p)));
        let centre = (lo + hi) * 0.5;
        let local: Vec<Vec3> = points.iter().map(|&p| p - centre).collect();
        let (face_offsets, corner_verts, origin) = faces_from(&g.triangles, &g.diagonals, g.uvs.as_deref());
        let mut attributes = Vec::new();
        if let Some(uvs) = &g.uvs {
            let uv: Vec<Vec2> = origin.iter().map(|&(t, k)| uvs[t as usize][k as usize]).collect();
            attributes.push(Attribute { name: "UVMap".into(), domain: Domain::Corner, data: AttrData::Float2(uv) });
        }
        let mut color_attribute = None;
        if let Some(colors) = &g.colors {
            let to_byte = |x: f32| (x.clamp(0.0, 1.0) * 255.0).round() as u8;
            let c: Vec<[u8; 4]> = colors.iter().map(|c| [to_byte(c.x), to_byte(c.y), to_byte(c.z), 255]).collect();
            attributes.push(Attribute { name: "Color".into(), domain: Domain::Point, data: AttrData::ByteColor(c) });
            color_attribute = Some("Color".to_owned());
        }
        // Sculpting mask and face groups, by the exported points and triangles.
        let mut mask = vec![0.0f32; points.len()];
        for (v, &r) in remap.iter().enumerate() {
            if r != u32::MAX {
                mask[r as usize] = m.mask.get(v).copied().unwrap_or(0.0);
            }
        }
        if mask.iter().any(|&x| x != 0.0) {
            attributes.push(Attribute {
                name: ".sculpt_mask".into(),
                domain: Domain::Point,
                data: AttrData::Float(mask),
            });
        }
        let mut tri_group = vec![0u32; g.triangles.len()];
        for (t, &r) in tri_remap.iter().enumerate() {
            if r != u32::MAX {
                tri_group[r as usize] = m.groups().get(t).copied().unwrap_or(0);
            }
        }
        if tri_group.iter().any(|&x| x != tri_group[0]) {
            let sets: Vec<i32> = face_offsets[..face_offsets.len() - 1]
                .iter()
                .map(|&o| (tri_group[origin[o as usize].0 as usize] as i32).saturating_add(1))
                .collect();
            attributes.push(Attribute {
                name: ".sculpt_face_set".into(),
                domain: Domain::Face,
                data: AttrData::Int(sets),
            });
        }
        let material = info.material.map(|rm| BlendMaterial {
            name: format!("{} Material", piece.name),
            color: [
                srgb_to_linear(rm.base_color[0]),
                srgb_to_linear(rm.base_color[1]),
                srgb_to_linear(rm.base_color[2]),
                1.0,
            ],
            roughness: rm.roughness,
            metallic: rm.metallic,
        });
        let mut shape_keys: Vec<ShapeKey> = g
            .shapes
            .iter()
            .map(|(name, deltas, w)| ShapeKey {
                name: name.clone(),
                positions: local.iter().zip(deltas).map(|(&p, &d)| p + to_blender(d)).collect(),
                value: *w,
                frame: None,
            })
            .collect();
        let mut props: Vec<(String, IdProp)> = Vec::new();
        let mut vertex_groups = Vec::new();
        let mut hair = None;
        if let Some(s) = physics {
            for p in s.pieces.iter().filter(|p| p.piece == i) {
                props.push((ROLE_KEY.into(), IdProp::Str(p.role.key().into())));
                let mut row = serde_json::json!({"name": piece.name, "role": p.role.key()});
                match &p.role {
                    TesseraRole::Cloth(c) => {
                        let n = m.positions.len();
                        let total = s.frame_end.saturating_sub(s.frame_start) as usize;
                        let baked = total > 0 && c.frames.len() >= total && c.frames.iter().all(|f| f.len() == n);
                        let mut written = 0;
                        if baked {
                            for &k in picked.iter().filter(|&&k| k > 0) {
                                let mut pos = local.clone();
                                for (v, &r) in remap.iter().enumerate() {
                                    if r != u32::MAX {
                                        pos[r as usize] = to_blender(c.frames[k - 1][v]) - centre;
                                    }
                                }
                                let frame = s.frame_start as i32 + k as i32;
                                shape_keys.push(ShapeKey {
                                    name: format!("Frame {frame}"),
                                    positions: pos,
                                    value: 0.0,
                                    frame: Some(frame),
                                });
                                written += 1;
                            }
                            if written > 0 {
                                // The rest pose holds from the first frame until the second sample.
                                props.push((
                                    format!("{BAKE_KEY}_cloth"),
                                    IdProp::Group(vec![
                                        ("start".into(), IdProp::Int(s.frame_start as i32)),
                                        ("step".into(), IdProp::Int(step as i32)),
                                        ("fps".into(), IdProp::Double(f64::from(s.fps))),
                                    ]),
                                ));
                            }
                        }
                        // The glTF route counts the rest pose as a morph target too.
                        let morphs = if written > 0 { written + 1 } else { 0 };
                        let mut cj = crate::tessera::cloth_json(c, morphs);
                        if let Some(o) = cj.as_object_mut() {
                            o.remove("pin_weights");
                        }
                        row["cloth"] = cj;
                        if c.pin_weights.len() == n {
                            let mut w = vec![0.0f32; points.len()];
                            for (v, &r) in remap.iter().enumerate() {
                                if r != u32::MAX {
                                    w[r as usize] = c.pin_weights[v];
                                }
                            }
                            if w.iter().any(|&x| x > 0.0) {
                                vertex_groups.push(("ClothPins".to_owned(), w));
                            }
                        }
                    }
                    TesseraRole::Hair(h) => {
                        let ppg = h.points_per_guide.max(1);
                        let per = h.count() * ppg;
                        let total = s.frame_end.saturating_sub(s.frame_start) as usize;
                        let mut frames: Vec<Vec<Vec3>> = Vec::new();
                        if per > 0 && total > 0 && h.baked_points.len() >= total * per && h.rest_points.len() >= per {
                            for &k in &picked {
                                let src = if k == 0 {
                                    &h.rest_points[..per]
                                } else {
                                    &h.baked_points[(k - 1) * per..k * per]
                                };
                                frames.push(src.iter().map(|&p| to_blender(p) - centre).collect());
                            }
                        }
                        row["hair"] = crate::tessera::hair_json(h, frames.len());
                        if per > 0 && h.rest_points.len() >= per {
                            let rest: Vec<Vec3> =
                                h.rest_points[..per].iter().map(|&p| to_blender(p) - centre).collect();
                            let mut attributes = vec![Attribute {
                                name: "meadow_rest".into(),
                                domain: Domain::Point,
                                data: AttrData::Float3(rest.clone()),
                            }];
                            if h.root_face.len() == h.count() && h.root_bary.len() == h.count() {
                                let faces: Vec<i32> = h
                                    .root_face
                                    .iter()
                                    .map(|&t| {
                                        tri_remap
                                            .get(t as usize)
                                            .map_or(-1, |&r| if r == u32::MAX { -1 } else { r as i32 })
                                    })
                                    .collect();
                                attributes.push(Attribute {
                                    name: "meadow_root_face".into(),
                                    domain: Domain::Curve,
                                    data: AttrData::Int(faces),
                                });
                                attributes.push(Attribute {
                                    name: "meadow_root_bary".into(),
                                    domain: Domain::Curve,
                                    data: AttrData::Float2(h.root_bary.clone()),
                                });
                            }
                            let count = frames.len();
                            for (k, fr) in frames.into_iter().enumerate() {
                                attributes.push(Attribute {
                                    name: format!("{HAIR_BAKE_PREFIX}{k:05}"),
                                    domain: Domain::Point,
                                    data: AttrData::Float3(fr),
                                });
                            }
                            let mut hprops = vec![(ROLE_KEY.to_owned(), IdProp::Str("hair".into()))];
                            if count > 0 {
                                hprops.push((
                                    BAKE_KEY.into(),
                                    IdProp::Group(vec![
                                        ("start".into(), IdProp::Int(s.frame_start as i32)),
                                        ("step".into(), IdProp::Int(step as i32)),
                                        ("count".into(), IdProp::Int(count as i32)),
                                        ("fps".into(), IdProp::Double(f64::from(s.fps))),
                                    ]),
                                ));
                            }
                            hair = Some((
                                BlendHair {
                                    name: format!("{} Hair", piece.name),
                                    positions: rest,
                                    points_per_curve: ppg,
                                    radius: 0.004,
                                    attributes,
                                    surface: None,
                                },
                                hprops,
                            ));
                        }
                    }
                    TesseraRole::None | TesseraRole::Collider => {}
                }
                props.push((PIECE_KEY.into(), IdProp::Str(row.to_string())));
            }
        }
        let mesh = BlendMesh {
            name: piece.name.to_owned(),
            positions: local,
            face_offsets,
            corner_verts,
            attributes,
            color_attribute,
            material,
            shape_keys,
            vertex_groups,
        };
        scene.objects.push(BlendObject {
            name: piece.name.to_owned(),
            parent: info.parent,
            collection,
            world: Mat4::from_translation(centre),
            data: BlendData::Mesh(Box::new(mesh)),
            props,
        });
        object_of[i] = Some(scene.objects.len() - 1);
        if let Some(h) = hair {
            hair_objects.push((scene.objects.len() - 1, h));
        }
    }
    if stats.pieces == 0 {
        return Err(Error::Format("nothing to export (no visible faces)".into()));
    }
    // Parents by piece index → by object index (pieces left out drop their children's link).
    for o in scene.objects.iter_mut() {
        o.parent = o.parent.and_then(|p| object_of.get(p).copied().flatten());
    }
    for (owner, (mut hair, props)) in hair_objects {
        hair.surface = Some(owner);
        let o = &scene.objects[owner];
        let (world, collection) = (o.world, o.collection);
        scene.objects.push(BlendObject {
            name: hair.name.clone(),
            parent: Some(owner),
            collection,
            world,
            data: BlendData::Hair(Box::new(hair)),
            props,
        });
    }
    Ok((scene, stats))
}

/// Encode visible pieces as a `.blend` (see the module docs). `info` is per piece (missing
/// entries: no parent, no group, no material); `physics` matches pieces by index.
pub fn encode_blend(
    pieces: &[ExportPiece],
    info: &[BlendPieceInfo],
    physics: Option<&TesseraScene>,
) -> Result<(Vec<u8>, ExportStats)> {
    let (scene, stats) = build_scene(pieces, info, physics)?;
    Ok((write_blend(&scene)?, stats))
}

/// [`encode_blend`] to a file (written atomically).
pub fn export_blend(
    pieces: &[ExportPiece],
    info: &[BlendPieceInfo],
    physics: Option<&TesseraScene>,
    path: &Path,
) -> Result<ExportStats> {
    let (bytes, stats) = encode_blend(pieces, info, physics)?;
    crate::write_atomic(path, &bytes)?;
    Ok(stats)
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxy_mesh::{Mesh, MeshData, primitives};

    /// One block of a file: (code, sdna, address, nr, data).
    type RawBlock<'a> = ([u8; 4], i32, u64, usize, &'a [u8]);

    /// The blocks of a file this writer made.
    fn blocks(b: &[u8]) -> Vec<RawBlock<'_>> {
        assert!(b.starts_with(b"BLENDER-v402"));
        let mut at = 12;
        let mut out = Vec::new();
        while at + 24 <= b.len() {
            let code: [u8; 4] = b[at..at + 4].try_into().unwrap();
            let len = i32::from_le_bytes(b[at + 4..at + 8].try_into().unwrap()) as usize;
            let addr = u64::from_le_bytes(b[at + 8..at + 16].try_into().unwrap());
            let sdna = i32::from_le_bytes(b[at + 16..at + 20].try_into().unwrap());
            let nr = i32::from_le_bytes(b[at + 20..at + 24].try_into().unwrap()) as usize;
            out.push((code, sdna, addr, nr, &b[at + 24..at + 24 + len]));
            at += 24 + len;
            if &code == b"ENDB" {
                break;
            }
        }
        assert_eq!(at, b.len(), "the file ends with ENDB");
        out
    }

    /// A field of a structure this writer wrote.
    fn field<'a>(ty: &'static str, data: &'a [u8], path: &str) -> &'a [u8] {
        let r = Rec::new(ty);
        let (at, f) = r.locate(path);
        &data[at..at + f.elem * f.count]
    }

    fn ptr_of(ty: &'static str, data: &[u8], path: &str) -> u64 {
        u64::from_le_bytes(field(ty, data, path)[..8].try_into().unwrap())
    }

    fn cstr(b: &[u8]) -> String {
        String::from_utf8_lossy(&b[..b.iter().position(|&c| c == 0).unwrap_or(b.len())]).into_owned()
    }

    /// The custom properties (name → raw value text) in the group at `root`.
    fn props(b: &[RawBlock], root: u64) -> HashMap<String, String> {
        let by_addr: HashMap<u64, &[u8]> = b.iter().map(|x| (x.2, x.4)).collect();
        let mut out = HashMap::new();
        let mut at = ptr_of("IDProperty", by_addr[&root], "data.group.first");
        while at != 0 {
            let p = by_addr[&at];
            let name = cstr(field("IDProperty", p, "name"));
            let ty = field("IDProperty", p, "type")[0] as i64;
            let value = match ty {
                IDP_STRING => cstr(by_addr[&ptr_of("IDProperty", p, "data.pointer")]),
                IDP_INT | IDP_BOOLEAN => {
                    i32::from_le_bytes(field("IDProperty", p, "data.val").try_into().unwrap()).to_string()
                }
                IDP_DOUBLE => {
                    let a = field("IDProperty", p, "data.val");
                    let b2 = field("IDProperty", p, "data.val2");
                    f64::from_le_bytes([a, b2].concat().try_into().unwrap()).to_string()
                }
                IDP_GROUP => format!("{:?}", {
                    let mut m: Vec<_> = props(b, at).into_iter().collect();
                    m.sort();
                    m
                }),
                _ => format!("type {ty}"),
            };
            out.insert(name, value);
            at = ptr_of("IDProperty", p, "next");
        }
        out
    }

    #[test]
    fn catalogue_fields_are_aligned_and_named_once() {
        let cat = catalogue();
        for (name, fields) in STRUCTS {
            let l = &cat.layout[name];
            for (fty, fname) in fields.iter() {
                let f = l.fields[base_name(fname)];
                let align = if f.pointer {
                    8
                } else {
                    usize::from(cat.sizes[cat.types.iter().position(|t| t == fty).unwrap()]).clamp(1, 8)
                };
                let embedded_ptrs =
                    STRUCTS.iter().find(|s| s.0 == *fty).is_some_and(|s| s.1.iter().any(|(_, n)| n.starts_with('*')));
                let align =
                    if cat.layout.contains_key(fty) && !f.pointer { if embedded_ptrs { 8 } else { 4 } } else { align };
                assert_eq!(f.offset % align, 0, "{name}.{fname} at {} is not {align}-aligned", f.offset);
            }
            let has_ptr = fields.iter().any(|(_, n)| n.starts_with('*'));
            if has_ptr {
                assert_eq!(l.size % 8, 0, "{name} is {} bytes", l.size);
            }
            assert_eq!(l.fields.len(), fields.len(), "{name} has a field twice");
        }
        // The catalogue parses as a catalogue: the four sections in order.
        let dna = cat.encode();
        for tag in [&b"NAME"[..], b"TYPE", b"TLEN", b"STRC"] {
            assert!(dna.windows(4).any(|w| w == tag));
        }
        assert_eq!(cat.sdna["DrawDataList"], 0, "plain arrays use structure 0");
    }

    #[test]
    fn euler_decomposition_rebuilds_the_matrix() {
        let m = Mat4::from_scale_rotation_translation(
            Vec3::new(1.0, 2.0, 0.5),
            glam::Quat::from_euler(EulerRot::ZYX, 0.3, -0.7, 1.2),
            Vec3::new(1.0, -2.0, 3.0),
        );
        let (loc, rot, scale) = decompose(m);
        let back = Mat4::from_scale_rotation_translation(
            scale,
            glam::Quat::from_euler(EulerRot::ZYX, rot.z, rot.y, rot.x),
            loc,
        );
        assert!(back.abs_diff_eq(m, 1e-5));
        // Blender's XYZ Euler: X first, then Y, then Z.
        let rx = Mat4::from_rotation_x(rot.x);
        let ry = Mat4::from_rotation_y(rot.y);
        let rz = Mat4::from_rotation_z(rot.z);
        let r = Mat4::from_translation(loc) * rz * ry * rx * Mat4::from_scale(scale);
        assert!(r.abs_diff_eq(m, 1e-5));
    }

    #[test]
    fn faces_join_quads_on_their_diagonals_and_edges_are_shared() {
        // Two triangles of a square sharing the diagonal 0-2.
        let tris = [[0, 1, 2], [0, 2, 3]];
        let diag = [[0u32, 2u32]].into_iter().collect();
        let (offsets, corners, origin) = faces_from(&tris, &diag, None);
        assert_eq!(offsets, vec![0, 4]);
        assert_eq!(corners, vec![0, 1, 2, 3], "one quad, winding kept");
        assert_eq!(origin.len(), 4);
        let (none_off, _, _) = faces_from(&tris, &Default::default(), None);
        assert_eq!(none_off, vec![0, 3, 6]);
        // A UV seam on the diagonal keeps the triangles.
        let uvs = [[Vec2::ZERO, Vec2::X, Vec2::ONE], [Vec2::splat(0.5), Vec2::ONE, Vec2::Y]];
        let (seam, _, _) = faces_from(&tris, &diag, Some(&uvs));
        assert_eq!(seam, vec![0, 3, 6]);
        let (edges, ce) = edges_of(&offsets, &corners);
        assert_eq!(edges.len(), 4);
        let (edges, ce2) = edges_of(&none_off, &[0, 1, 2, 0, 2, 3]);
        assert_eq!(edges.len(), 5, "the diagonal is one edge");
        assert_eq!(ce2[2], ce2[3], "both triangles use the shared diagonal");
        assert_eq!(ce.len(), 4);
    }

    fn painted_cube() -> Mesh {
        let mut d = primitives::cube(2, 1.0).to_data();
        d.color = d.positions.iter().map(|p| (*p + Vec3::splat(0.5)).clamp(Vec3::ZERO, Vec3::ONE)).collect();
        d.uv = d
            .triangles
            .iter()
            .map(|t| t.map(|v| Vec2::new(d.positions[v as usize].x + 0.5, d.positions[v as usize].y + 0.5)))
            .collect();
        d.mask = d.positions.iter().map(|p| if p.y > 0.4 { 1.0 } else { 0.0 }).collect();
        d.groups = (0..d.triangles.len()).map(|t| (t / 8) as u32).collect();
        Mesh::from_data(d)
    }

    #[test]
    fn pieces_round_trip_through_the_blend_reader() {
        let cube = painted_cube();
        let mut ball = primitives::icosphere(2, 0.5);
        for p in &mut ball.positions {
            *p += Vec3::new(2.0, 1.0, -1.0);
        }
        let ball = Mesh::from_data(ball.to_data());
        let pieces = [ExportPiece::new("Cube", &cube), ExportPiece::new("Ball", &ball)];
        let info = [
            BlendPieceInfo { group_path: vec!["Body".into(), "Head".into()], ..Default::default() },
            BlendPieceInfo { parent: Some(0), group_path: vec!["Body".into()], material: Some(Default::default()) },
        ];
        let (bytes, stats) = encode_blend(&pieces, &info, None).unwrap();
        assert_eq!(stats.pieces, 2);
        let summary = crate::inspect_blend(&bytes).unwrap();
        assert_eq!(summary.header.version, 402);
        let back = crate::import_blend(&bytes).unwrap();
        assert_eq!(back.len(), 2);
        for ((name, mesh), src) in back.iter().zip([&cube, &ball]) {
            assert!(name == "Cube" || name == "Ball");
            assert_eq!(mesh.positions.len(), src.positions.len(), "{name}");
            let near = |p: Vec3| src.positions.iter().map(|q| q.distance(p)).fold(f32::MAX, f32::min);
            assert!(mesh.positions.iter().all(|&p| near(p) < 1e-5), "{name} points in place");
        }
        assert!(back[0].1.has_uvs(), "UVs survive");
        let b = blocks(&bytes);
        let codes: Vec<&[u8]> = b.iter().map(|x| &x.0[..2]).collect();
        assert_eq!(codes.iter().filter(|c| **c == b"GR").count(), 2, "two group collections");
        assert_eq!(codes.iter().filter(|c| **c == b"MA").count(), 1);
        let layer_names: Vec<String> = b
            .iter()
            .filter(|x| x.1 == catalogue().sdna["CustomDataLayer"])
            .flat_map(|x| {
                x.4.chunks(catalogue().layout["CustomDataLayer"].size)
                    .map(|l| cstr(field("CustomDataLayer", l, "name")))
            })
            .collect();
        for want in [
            "position",
            ".edge_verts",
            ".corner_vert",
            ".corner_edge",
            "UVMap",
            "Color",
            ".sculpt_mask",
            ".sculpt_face_set",
        ] {
            assert!(layer_names.iter().any(|n| n == want), "{want} in {layer_names:?}");
        }
        // The ball is parented to the cube; its world place is kept by its local transform.
        let obs: Vec<&[u8]> = b.iter().filter(|x| &x.0 == b"OB\0\0").map(|x| x.4).collect();
        let parent = ptr_of("Object", obs[1], "parent");
        assert_eq!(parent, b.iter().find(|x| &x.0 == b"OB\0\0").unwrap().2);
    }

    #[test]
    fn physics_lands_as_tessera_properties_shape_keys_and_hair() {
        let (towel, ball, physics) = crate::tessera::tests::sample();
        let pieces = [ExportPiece::new("Towel", &towel), ExportPiece::new("Ball", &ball)];
        let (bytes, _) = encode_blend(&pieces, &[], Some(&physics)).unwrap();
        let b = blocks(&bytes);
        let sc = b.iter().find(|x| &x.0 == b"SC\0\0").unwrap();
        let env = props(&b, ptr_of("Scene", sc.4, "id.properties"));
        let env: serde_json::Value = serde_json::from_str(&env[ENV_KEY]).unwrap();
        assert_eq!(env["wind"]["seed"], 7);
        assert_eq!(env["quality"], "high");
        let obs: Vec<_> = b.iter().filter(|x| &x.0 == b"OB\0\0").collect();
        assert_eq!(obs.len(), 3, "towel, ball and the ball's hair");
        let towel_props = props(&b, ptr_of("Object", obs[0].4, "id.properties"));
        assert_eq!(towel_props[ROLE_KEY], "cloth");
        let row: serde_json::Value = serde_json::from_str(&towel_props[PIECE_KEY]).unwrap();
        assert_eq!(row["cloth"]["preset"], "denim");
        assert_eq!(row["cloth"]["morph_targets"], 7);
        assert!(row["cloth"].get("pin_weights").is_none(), "no accessor fields");
        assert!(towel_props[&format!("{BAKE_KEY}_cloth")].contains("\"start\""));
        // Six baked frames after the rest pose: Basis + 6 keys, 6 stepped F-curves.
        let keys = b.iter().filter(|x| x.1 == catalogue().sdna["KeyBlock"]).count();
        assert_eq!(keys, 7);
        let curves = b.iter().filter(|x| x.1 == catalogue().sdna["FCurve"]).count();
        assert_eq!(curves, 6);
        assert!(b.iter().any(|x| &x.0 == b"AC\0\0"));
        assert!(b.iter().any(|x| x.1 == catalogue().sdna["bDeformGroup"]), "pins as a vertex group");
        let hair_props = props(&b, ptr_of("Object", obs[2].4, "id.properties"));
        assert_eq!(hair_props[ROLE_KEY], "hair");
        assert!(hair_props[BAKE_KEY].contains("(\"count\", \"7\")"), "{}", hair_props[BAKE_KEY]);
        let cv = b.iter().find(|x| &x.0 == b"CV\0\0").unwrap();
        assert_eq!(i32::from_le_bytes(field("Curves", cv.4, "geometry.curve_size").try_into().unwrap()), 2);
        assert_eq!(ptr_of("Curves", cv.4, "surface"), obs[1].2, "the hair grows on the ball");
    }

    #[test]
    fn names_are_unique_and_fit() {
        let mut n = Names::default();
        assert_eq!(n.unique(*b"OB", "A"), "A");
        assert_eq!(n.unique(*b"OB", "A"), "A.001");
        assert_eq!(n.unique(*b"ME", "A"), "A");
        let long = "é".repeat(40);
        let u = n.unique(*b"OB", &long);
        assert!(u.len() <= 63 && long.starts_with(&u));
        assert!(n.unique(*b"OB", &long).ends_with(".001"));
    }

    #[test]
    fn bad_input_is_an_error_not_a_panic() {
        let empty = Mesh::from_data(MeshData::default());
        assert!(encode_blend(&[ExportPiece::new("E", &empty)], &[], None).is_err());
        let m = BlendMesh {
            name: "Bad".into(),
            positions: vec![Vec3::ZERO; 2],
            face_offsets: vec![0, 3],
            corner_verts: vec![0, 1, 5],
            ..Default::default()
        };
        let scene = BlendScene {
            objects: vec![BlendObject { name: "Bad".into(), data: BlendData::Mesh(Box::new(m)), ..Default::default() }],
            ..Default::default()
        };
        assert!(write_blend(&scene).is_err());
        // A parent loop is dropped instead of written.
        let loop_scene = BlendScene {
            objects: vec![
                BlendObject { name: "A".into(), parent: Some(1), ..Default::default() },
                BlendObject { name: "B".into(), parent: Some(0), ..Default::default() },
            ],
            ..Default::default()
        };
        assert!(write_blend(&loop_scene).is_ok());
    }

    fn prop_json(p: &IdProp) -> serde_json::Value {
        use serde_json::json;
        match p {
            IdProp::Int(v) => json!(v),
            IdProp::Double(v) => json!(v),
            IdProp::Bool(v) => json!(v),
            IdProp::Str(v) => json!(v),
            IdProp::Ints(v) => json!(v),
            IdProp::Doubles(v) => json!(v),
            IdProp::Group(g) => serde_json::Value::Object(g.iter().map(|(k, v)| (k.clone(), prop_json(v))).collect()),
        }
    }

    fn attr_json(a: &Attribute) -> serde_json::Value {
        use serde_json::json;
        let data = match &a.data {
            AttrData::Float(v) => json!(v),
            AttrData::Int(v) => json!(v),
            AttrData::Float2(v) => json!(v.iter().map(|p| [p.x, p.y]).collect::<Vec<_>>()),
            AttrData::Float3(v) => json!(v.iter().map(|p| p.to_array()).collect::<Vec<_>>()),
            AttrData::ByteColor(v) => json!(v),
        };
        let domain = match a.domain {
            Domain::Point => "POINT",
            Domain::Face => "FACE",
            Domain::Corner => "CORNER",
            Domain::Curve => "CURVE",
        };
        json!({"name": a.name, "domain": domain, "data": data})
    }

    /// What the file should show in Blender, for `scripts/blender_blend_check.py`.
    fn truth(scene: &BlendScene) -> serde_json::Value {
        use serde_json::json;
        let parents = checked_parents(&scene.objects);
        let col_name =
            |c: Option<usize>| c.map_or("Scene Collection".to_owned(), |c| scene.collections[c].name.clone());
        let objects: Vec<serde_json::Value> = scene
            .objects
            .iter()
            .enumerate()
            .map(|(i, o)| {
                let world = o.world;
                let mut v = json!({
                    "name": o.name,
                    "parent": parents[i].map(|p| scene.objects[p].name.clone()),
                    "collection": col_name(o.collection),
                    "world": world.transpose().to_cols_array(),
                    "props": serde_json::Value::Object(o.props.iter().map(|(k, p)| (k.clone(), prop_json(p))).collect()),
                });
                match &o.data {
                    BlendData::Empty => v["type"] = json!("EMPTY"),
                    BlendData::Mesh(m) => {
                        v["type"] = json!("MESH");
                        v["positions"] = json!(m.positions.iter().map(|p| world.transform_point3(*p).to_array()).collect::<Vec<_>>());
                        v["face_offsets"] = json!(m.face_offsets);
                        v["corner_verts"] = json!(m.corner_verts);
                        v["attributes"] = json!(m.attributes.iter().map(attr_json).collect::<Vec<_>>());
                        v["color_attribute"] = json!(m.color_attribute);
                        v["material"] = json!(m.material.as_ref().map(|x| json!({"name": x.name, "color": x.color, "roughness": x.roughness, "metallic": x.metallic})));
                        v["shape_keys"] = json!(m.shape_keys.iter().map(|k| json!({
                            "name": k.name, "value": k.value, "frame": k.frame,
                            "positions": k.positions.iter().map(|p| world.transform_point3(*p).to_array()).collect::<Vec<_>>(),
                        })).collect::<Vec<_>>());
                        v["vertex_groups"] = json!(m.vertex_groups.iter().map(|(n, w)| json!({"name": n, "weights": w})).collect::<Vec<_>>());
                    }
                    BlendData::Hair(h) => {
                        v["type"] = json!("CURVES");
                        v["points_per_curve"] = json!(h.points_per_curve);
                        v["positions"] = json!(h.positions.iter().map(|p| p.to_array()).collect::<Vec<_>>());
                        v["attributes"] = json!(h.attributes.iter().map(attr_json).collect::<Vec<_>>());
                        v["surface"] = json!(h.surface.map(|s| scene.objects[s].name.clone()));
                    }
                }
                v
            })
            .collect();
        json!({
            "scene": {"name": scene.name, "fps": scene.fps, "frame_start": scene.frame_start, "frame_end": scene.frame_end,
                      "gravity": scene.gravity.to_array(),
                      "props": serde_json::Value::Object(scene.props.iter().map(|(k, p)| (k.clone(), prop_json(p))).collect())},
            "collections": scene.collections.iter().map(|c| json!({"name": c.name, "parent": col_name(c.parent)})).collect::<Vec<_>>(),
            "objects": objects,
        })
    }

    fn write_sample(dir: &std::path::Path, name: &str, scene: &BlendScene) {
        std::fs::write(dir.join(format!("{name}.blend")), write_blend(scene).unwrap()).unwrap();
        std::fs::write(dir.join(format!("{name}.truth.json")), truth(scene).to_string()).unwrap();
    }

    /// A rotated, scaled parent empty with a mesh child and a grandchild, all props types.
    fn transform_scene() -> BlendScene {
        let quad = BlendMesh {
            name: "Quad".into(),
            positions: vec![
                Vec3::new(-1.0, -1.0, 0.0),
                Vec3::new(1.0, -1.0, 0.0),
                Vec3::new(1.0, 1.0, 0.0),
                Vec3::new(-1.0, 1.0, 0.0),
            ],
            face_offsets: vec![0, 4],
            corner_verts: vec![0, 1, 2, 3],
            attributes: vec![Attribute {
                name: "UVMap".into(),
                domain: Domain::Corner,
                data: AttrData::Float2(vec![Vec2::ZERO, Vec2::X, Vec2::ONE, Vec2::Y]),
            }],
            ..Default::default()
        };
        let root = Mat4::from_scale_rotation_translation(
            Vec3::new(2.0, 2.0, 2.0),
            glam::Quat::from_euler(EulerRot::ZYX, 0.5, 0.25, -0.75),
            Vec3::new(1.0, 2.0, 3.0),
        );
        let child = root
            * Mat4::from_scale_rotation_translation(
                Vec3::new(0.5, 1.0, 1.5),
                glam::Quat::from_rotation_z(1.0),
                Vec3::new(0.0, 1.0, 0.0),
            );
        let grandchild = child * Mat4::from_translation(Vec3::new(0.0, 0.0, 2.0));
        let props = vec![
            ("an_int".into(), IdProp::Int(-7)),
            ("a_double".into(), IdProp::Double(0.125)),
            ("a_bool".into(), IdProp::Bool(true)),
            ("a_string".into(), IdProp::Str("ünïcode ✓".into())),
            ("ints".into(), IdProp::Ints(vec![1, 2, 3])),
            ("doubles".into(), IdProp::Doubles(vec![0.5, -1.5])),
            (
                "group".into(),
                IdProp::Group(vec![
                    ("inner".into(), IdProp::Group(vec![("x".into(), IdProp::Int(1))])),
                    ("s".into(), IdProp::Str("t".into())),
                ]),
            ),
        ];
        BlendScene {
            name: "Transforms".into(),
            fps: 30,
            frame_start: 10,
            frame_end: 40,
            frame_current: 12,
            props: vec![("scene_prop".into(), IdProp::Str("yes".into()))],
            collections: vec![
                BlendCollection { name: "Outer".into(), parent: None },
                BlendCollection { name: "Inner".into(), parent: Some(0) },
            ],
            objects: vec![
                BlendObject { name: "Root".into(), world: root, collection: Some(0), props, ..Default::default() },
                BlendObject {
                    name: "Child".into(),
                    parent: Some(0),
                    world: child,
                    collection: Some(1),
                    data: BlendData::Mesh(Box::new(quad)),
                    ..Default::default()
                },
                BlendObject { name: "Grandchild".into(), parent: Some(1), world: grandchild, ..Default::default() },
            ],
            ..Default::default()
        }
    }

    /// With OXY_BLEND_SAMPLES=<dir>, write the sample files `scripts/blender_blend_check.py`
    /// opens in Blender.
    #[test]
    fn write_samples_for_blender_when_asked() {
        let Some(dir) = std::env::var_os("OXY_BLEND_SAMPLES") else { return };
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        let cube = painted_cube();
        let mut ball = primitives::icosphere(2, 0.5);
        for p in &mut ball.positions {
            *p += Vec3::new(2.0, 1.0, -1.0);
        }
        let ball = Mesh::from_data(ball.to_data());
        let pieces = [ExportPiece::new("Cube", &cube), ExportPiece::new("Ball", &ball)];
        let red = oxy_mesh::render_material::RenderMaterial {
            base_color: [200, 30, 40],
            roughness: 0.3,
            metallic: 0.8,
            ..Default::default()
        };
        let info = [
            BlendPieceInfo { group_path: vec!["Body".into(), "Head".into()], ..Default::default() },
            BlendPieceInfo { parent: Some(0), group_path: vec!["Body".into()], material: Some(red) },
        ];
        write_sample(&dir, "meadow_basic", &build_scene(&pieces, &info, None).unwrap().0);
        let (towel, ball, physics) = crate::tessera::tests::sample();
        let pieces = [ExportPiece::new("Towel", &towel), ExportPiece::new("Ball", &ball)];
        write_sample(&dir, "meadow_physics", &build_scene(&pieces, &[], Some(&physics)).unwrap().0);
        write_sample(&dir, "meadow_transforms", &transform_scene());
    }
}
