// Reads Coral out of her game (github.com/dartsolarpunk/coral) for the demo project:
//
//   python3 packaging/demo/make-demo.py /path/to/coral      (runs this, then the Rust builder)
//
// It runs the game's own modules, so whatever model, coat, groom and headset the game has is what comes
// out: nothing about her shape is repeated here. Writes one JSON header and one binary file with every
// mesh as positions, sRGB colors and triangles, plus the length and lie of the fur on her body.
import { register } from 'node:module';
import { readFileSync, writeFileSync } from 'node:fs';
import { pathToFileURL } from 'node:url';

const [coral, images, out] = process.argv.slice(2);
process.env.CORAL = coral;
register('./coral-hooks.mjs', import.meta.url);
const game = (p) => import(pathToFileURL(coral + '/src/' + p).href);

// The few browser things the model code touches. Pictures were decoded to plain RGBA by make-demo.py.
const picture = (name) => {
  const { width, height } = JSON.parse(readFileSync(`${images}/${name}.json`));
  return { width, height, data: new Uint8ClampedArray(readFileSync(`${images}/${name}.rgba`)), close() {} };
};
globalThis.createImageBitmap = async (blob) => picture(blob.name);
globalThis.Blob = class { constructor([part]) { this.name = part.name; } };
globalThis.document = {
  createElement: () => {
    let shown = null, size = 0;
    return {
      set width(w) { size = w; }, set height(h) { size = h; },
      getContext: () => ({
        drawImage(image) { shown = image; },
        getImageData: () => {
          const d = new Uint8ClampedArray(size * size * 4);
          for (let y = 0; y < size; y++) for (let x = 0; x < size; x++) {
            const sx = Math.floor((x + 0.5) * shown.width / size), sy = Math.floor((y + 0.5) * shown.height / size);
            const a = (sy * shown.width + sx) * 4, b = (y * size + x) * 4;
            for (let k = 0; k < 4; k++) d[b + k] = shown.data[a + k];
          }
          return { data: d };
        },
      }),
    };
  },
};

const THREE = await import(pathToFileURL(coral + '/vendor/three.module.min.js').href);
const { createPantherModel } = await game('panther/model.js');
const { groom, findLeather } = await game('panther/fur.js');
const { BONES, BONE_INDEX } = await game('panther/skeleton.js');
const { LID } = await game('panther/eyes.js');
const { createHeadset } = await game('laser/headset.js');

const bytes = (name) => {
  const b = readFileSync(`${coral}/assets/${name}`);
  return b.buffer.slice(b.byteOffset, b.byteOffset + b.byteLength);
};
const ctx = {
  asset: async (name) => (/\.(webp|jpg|png)$/.test(name) ? { name } : bytes(name)),
  uniforms: new Proxy({}, { get: (o, k) => (o[k] ??= { value: new THREE.Vector4() }) }),
  quality: { tier: 'medium' }, renderer: { capabilities: { getMaxAnisotropy: () => 1, maxTextureSize: 2048 } },
  rng: (seed) => () => ((seed = (seed * 1664525 + 1013904223) >>> 0) / 4294967296),
};
globalThis.setTimeout = () => 0;
const model = await createPantherModel(ctx);
const fine = process.env.CORAL_FINE && model.geometries.fine;
const body = fine || model.geometries.lod0;

const srgb = (v) => { v = Math.min(1, Math.max(0, v)); return v <= 0.0031308 ? v * 12.92 : 1.055 * v ** (1 / 2.4) - 0.055; };
const sampler = (image) => (u, v) => { // bilinear, like the game's textures (v runs down)
  const x = (u - Math.floor(u)) * image.width - 0.5, y = (v - Math.floor(v)) * image.height - 0.5;
  const x0 = Math.floor(x), y0 = Math.floor(y), fx = x - x0, fy = y - y0, c = [0, 0, 0];
  for (const [i, j, w] of [[0, 0, (1 - fx) * (1 - fy)], [1, 0, fx * (1 - fy)], [0, 1, (1 - fx) * fy], [1, 1, fx * fy]]) {
    const o = (Math.min(image.height - 1, Math.max(0, y0 + j)) * image.width + Math.min(image.width - 1, Math.max(0, x0 + i))) * 4;
    for (let k = 0; k < 3; k++) c[k] += image.data[o + k] / 255 * w;
  }
  return c;
};

const meshes = [], chunks = [];
let offset = 0;
const put = (a) => { const at = offset, b = Buffer.from(a.buffer, a.byteOffset, a.byteLength); chunks.push(b); offset += b.length; return at; };

/** One mesh, with the points that sit on top of each other joined, so it sculpts as one closed skin. `per` adds values per point. */
function add(name, geo, color, { offset: move = [0, 0, 0], matrix, groups, per = {}, keep, weld = 2e5 } = {}) {
  const P = geo.attributes.position, ix = geo.index ? geo.index.array : Uint32Array.from({ length: P.count }, (_, i) => i);
  const at = new Map(), rep = new Uint32Array(P.count), pos = [], col = [], sum = [], v = new THREE.Vector3(), extra = Object.fromEntries(Object.keys(per).map((k) => [k, []]));
  for (let i = 0; i < P.count; i++) {
    v.fromBufferAttribute(P, i); if (matrix) v.applyMatrix4(matrix); v.x += move[0]; v.y += move[1]; v.z += move[2];
    const key = `${Math.round(v.x * weld)},${Math.round(v.y * weld)},${Math.round(v.z * weld)}`; let r = at.get(key);
    if (r === undefined) { r = pos.length / 3; at.set(key, r); pos.push(v.x, v.y, v.z); col.push(0, 0, 0); sum.push(0); for (const k in per) extra[k].push(...per[k](i)); }
    rep[i] = r; const c = color(i); for (let k = 0; k < 3; k++) col[r * 3 + k] += c[k]; sum[r]++;
  }
  for (let i = 0; i < sum.length; i++) for (let k = 0; k < 3; k++) col[i * 3 + k] /= sum[i];
  const tri = [], grp = [];
  for (let t = 0; t < ix.length; t += 3) {
    if (keep && !keep(ix[t])) continue;
    const a = rep[ix[t]], b = rep[ix[t + 1]], c = rep[ix[t + 2]]; if (a === b || b === c || a === c) continue;
    tri.push(a, b, c); grp.push(groups ? groups(ix[t], ix[t + 1], ix[t + 2]) : 0);
  }
  // Only the points the kept triangles use.
  const use = new Int32Array(sum.length).fill(-1); let n = 0; for (const i of tri) if (use[i] < 0) use[i] = n++;
  const pack = (src, d) => { const o = new Float32Array(n * d); for (let i = 0; i < use.length; i++) if (use[i] >= 0) for (let k = 0; k < d; k++) o[use[i] * d + k] = src[i * d + k]; return o; };
  const m = { name, points: n, triangles: tri.length / 3, positions: put(pack(pos, 3)), colors: put(pack(col, 3)), indices: put(Uint32Array.from(tri, (i) => use[i])), groups: put(Uint32Array.from(grp)) };
  for (const k in extra) m[k] = put(pack(extra[k], extra[k].length / sum.length));
  meshes.push(m);
}

// ---- her body: the pattern of her hair as paint, and the groom of the game's coat
const bare = findLeather(model.geometries.lod0, model.material.map, [BONES[BONE_INDEX.eyeL].slice(2, 5)]);
const coat = groom(body, [BONES[BONE_INDEX.eyeL].slice(2, 5)], bare);
const headset = createHeadset(ctx, { model });
headset.press(true);
const press = ctx.uniforms.uPress.value, smooth = (a, b, x) => { const t = Math.min(1, Math.max(0, (x - a) / (b - a))); return t * t * (3 - 2 * t); };
const pressed = (x, y, z) => { const d = x * press.x + y * press.y + z * press.z + press.w; return y < 0.5 ? 1 : 0.3 + 0.7 * smooth(0.006, d > 0 ? 0.026 : 0.014, Math.abs(d)); }; // as in the game: the strap holds the hair down
const U = body.attributes.uv, SI = body.attributes.skinIndex, SW = body.attributes.skinWeight, BP = body.attributes.position;
const hair = sampler(model.hair.image), skin = sampler(model.material.map.image);
/** Regions people know, by the bone that moves the skin most. */
const region = (bone) => {
  const s = /R$/.test(bone) ? 1 : 0;
  if (/^ear/.test(bone)) return 2; if (/^(jaw|tongue)/.test(bone)) return 3; if (/^(head|brow|lip|lid|eye)/.test(bone)) return 1;
  if (/^neck/.test(bone)) return 4; if (/^tail/.test(bone)) return 14; if (/^hips/.test(bone)) return 6; if (/^(chest|spine|root)/.test(bone)) return 5;
  if (/^(scapula|humerus|radius)/.test(bone)) return 7 + s; if (/^(femur|tibia)/.test(bone)) return 9 + s; if (/^tarsus/.test(bone)) return 9 + s;
  return (/^(h\d|foot)/.test(bone) ? 12 : 11);
};
const boneAt = (i) => { let b = 0, w = -1; for (let k = 0; k < 4; k++) if (SW.getComponent(i, k) > w) { w = SW.getComponent(i, k); b = SI.getComponent(i, k); } return BONES[b][0]; };
add('body', body, (i) => {
  // Hair color where fur grows; nose, lips and pads keep the color of her painted skin.
  const f = smooth(0.0004, 0.002, coat.len[i]), a = hair(U.getX(i), U.getY(i)), b = skin(U.getX(i), U.getY(i));
  return [0, 1, 2].map((k) => b[k] + (a[k] - b[k]) * f);
}, {
  weld: 5e3, groups: (a, b, c) => region(boneAt([a, b, c].sort((p, q) => SW.getX(q) - SW.getX(p))[0])),
  per: { fur_length: (i) => [coat.len[i] * pressed(BP.getX(i), BP.getY(i), BP.getZ(i))], fur_lie: (i) => [coat.comb[i * 3], coat.comb[i * 3 + 1], coat.comb[i * 3 + 2]] },
});

// ---- teeth, gums and claws are one mesh in the game
const parts = model.meshes.parts.geometry, pc = parts.attributes.color, pb = (i) => BONES[parts.attributes.skinIndex.getX(i)][0];
const claw = (i) => /^([fh]\d|dew)/.test(pb(i)), linear = (a) => (i) => [srgb(a.getX(i)), srgb(a.getY(i)), srgb(a.getZ(i))];
add('teeth', parts, linear(pc), { keep: (i) => !claw(i) });
add('claws', parts, linear(pc), { keep: claw });

// ---- eyes: the game draws the iris in a shader, so work out its rings per point
const eg = model.meshes.eyes.geometry, E = eg.attributes.aEye, K = eg.attributes.aKind, eu = model.eyes.uniforms;
const mix = (a, b, t) => a.map((v, k) => v + (b[k] - v) * t), rgb = (c) => [c.r, c.g, c.b];
const iris = (i) => {
  const r = Math.hypot(E.getX(i), E.getY(i)) / 0.8, front = E.getZ(i) > 0;
  let c = r < 0.30 ? [0.002, 0.002, 0.003] : mix(rgb(eu.uIrisIn.value), rgb(eu.uIris.value), smooth(0.35, 0.6, r));
  if (r >= 0.30) c = mix(c, rgb(eu.uIrisOut.value), smooth(0.72, 0.98, r));
  if (r > 1 || !front) c = [0.02, 0.024, 0.04];
  // The viewport tints by paint and keeps near-white pale, so hold the icy blue a little deeper.
  return c.map((v) => srgb(v * (r > 0.3 && r <= 1 ? 0.62 : 1)));
};
add('eyes', eg, iris, { keep: (i) => K.getX(i) < 0.5 });
const lid = rgb(eu.uLidTint.value).map(srgb);
add('eyelids', eg, (i) => (K.getX(i) > 1.5 ? lid : [0.1, 0.11, 0.14]), { keep: (i) => K.getX(i) > 0.5 });
const tu = model.meshes.tongue.geometry.attributes.uv;
add('tongue', model.meshes.tongue.geometry, (i) => mix([0.5, 0.085, 0.105], [0.8, 0.24, 0.255], smooth(-0.05, 0.75, tu.getX(i))).map(srgb));
if (model.geometries.whiskers) add('whiskers', model.geometries.whiskers, () => [0.91, 0.957, 1]);

// ---- the laser headset, in the pieces it is built from. It is made round her head bone.
const h = BONES[BONE_INDEX.head].slice(2, 5), S = globalThis.__headsetParts;
if (S.length !== 20) throw new Error(`the headset has ${S.length} parts, not 20: name them again here`);
const join = (list) => { // a plain merge: every part is unindexed with the same attributes
  const g = new THREE.BufferGeometry(); for (const k of ['position', 'color']) { const n = list.reduce((s, q) => s + q.attributes[k].array.length, 0), a = new Float32Array(n); let o = 0; for (const q of list) { a.set(q.attributes[k].array, o); o += q.attributes[k].array.length; } g.setAttribute(k, new THREE.BufferAttribute(a, 3)); } return g; };
for (const [name, ids] of Object.entries({ headset_strap: [0, 1, 2], headset_clasp: [3], headset_mount: [4, 14], headset_laser: [5], headset_fins: [6, 7, 8, 9, 10, 11, 12], headset_cable: [13], headset_arm: [15, 16, 17, 18], headset_frame: [19] })) {
  const g = join(ids.map((i) => S[i])); add(name, g, linear(g.attributes.color), { offset: h, weld: 1e6 });
}
const loose = headset.root.children.slice(1), names = ['headset_lens', 'headset_light', 'headset_glass'], tint = { headset_lens: [0.05, 0.3, 1], headset_light: [0.1, 0.55, 1], headset_glass: [0.35, 0.7, 1] };
if (loose.length !== 3) throw new Error('the headset has other loose parts than lens, light and glass');
loose.forEach((m, i) => { m.updateMatrix(); add(names[i], m.geometry, () => tint[names[i]], { offset: h, matrix: m.matrix, weld: 1e6 }); });

writeFileSync(`${out}/coral.bin`, Buffer.concat(chunks));
writeFileSync(`${out}/coral.json`, JSON.stringify({ meshes, eye: BONES[BONE_INDEX.eyeL].slice(2, 5), head: h, lid: LID }));
for (const m of meshes) console.log(m.name.padEnd(16), String(m.points).padStart(8), 'points', String(m.triangles).padStart(8), 'triangles');
