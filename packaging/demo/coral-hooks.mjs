// Node module hooks for export-coral.mjs: three.js comes from the game's own vendor folder, and two of
// the game's modules hand out parts they keep to themselves in the browser.
import { pathToFileURL } from 'node:url';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

const root = process.env.CORAL;
const local = (p) => ({ url: pathToFileURL(root + p).href, shortCircuit: true });

export async function resolve(spec, ctx, next) {
  if (spec === 'three') return local('/vendor/three.module.min.js');
  if (spec.startsWith('three/addons/')) return local('/vendor/addons/' + spec.slice(13));
  return next(spec, ctx);
}

export async function load(url, ctx, next) {
  const add = url.endsWith('/src/panther/fur.js') ? '\nexport { groom, findLeather };' : '';
  const headset = url.endsWith('/src/laser/headset.js');
  if (!add && !headset) return next(url, ctx);
  let source = readFileSync(fileURLToPath(url), 'utf8') + add;
  if (headset) {
    if (!source.includes('mergeGeometries(solid)')) throw new Error('headset.js no longer merges `solid`');
    source = source.replace('mergeGeometries(solid)', 'mergeGeometries(globalThis.__headsetParts = solid)');
  }
  return { format: 'module', source, shortCircuit: true };
}
