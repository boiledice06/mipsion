import { mkdir, readFile, writeFile } from 'node:fs/promises';

const directory = new URL('../src/design/', import.meta.url);
const source = JSON.parse(await readFile(new URL('tokens.json', directory), 'utf8'));
const { $schemaVersion, themes, ...groups } = source;
const categories = ['primitive', 'semantic', 'stage', 'signal', 'provenance', 'type', 'space',
  'radius', 'material', 'elevation', 'blur', 'motion', 'layout', 'accessibility'];
const themeNames = ['glass-dark', 'solid-dark', 'high-contrast'];
if ($schemaVersion !== 1 || categories.some((key) => !groups[key])
    || themeNames.some((key) => !themes[key])) throw new Error('Unknown token schema or missing category');

function flatten(group, prefix = '') {
  return Object.entries(group).flatMap(([key, value]) => {
    if (!/^[a-z][a-zA-Z0-9]*$/.test(key) || value === null || Array.isArray(value)) {
      throw new Error('Invalid token key or value: ' + prefix + key);
    }
    const id = prefix + key;
    return typeof value === 'object' && !('kind' in value)
      ? flatten(value, id + '.')
      : [[id, value]];
  });
}

const initial = new Map(flatten(groups));
const rgb = /^#[a-fA-F0-9]{6}$/;
const alpha = (value) => typeof value === 'number' && value >= 0 && value <= 1;
const variable = (id) => '--' + id.replace(/\./g, '-').replace(/[A-Z]/g, (s) => '-' + s.toLowerCase());
if (new Set([...initial.keys()].map(variable)).size !== initial.size) throw new Error('Duplicate CSS variable');

function resolve(graph, id, path = []) {
  if (path.includes(id)) throw new Error('Cyclic token reference: ' + [...path, id].join(' → '));
  if (!graph.has(id)) throw new Error('Unknown token reference: ' + id);
  const value = graph.get(id);
  const next = [...path, id];
  const paint = (colorId, opacity) => {
    const color = resolve(graph, colorId, next);
    if (typeof color !== 'string' || !rgb.test(color) || !alpha(opacity)) {
      throw new Error('Invalid color or alpha at ' + id);
    }
    if (opacity === 1) return color;
    const channels = color.slice(1).match(/../g).map((pair) => parseInt(pair, 16));
    return 'rgba(' + [...channels, opacity].join(', ') + ')';
  };
  if (typeof value === 'string' || typeof value === 'number' && Number.isFinite(value)) return value;
  switch (value.kind) {
    case 'ref': return resolve(graph, value.id, next);
    case 'length':
      if (!['px', 'ms'].includes(value.unit) || !Number.isFinite(value.value) || value.value < 0) break;
      return value.value + value.unit;
    case 'color': return paint(value.id, value.alpha);
    case 'gradient': {
      if (!Number.isFinite(value.angle) || value.stops.length < 2) break;
      let previous = -1;
      const stops = value.stops.map(({ position, id: color, alpha: opacity }) => {
        if (!Number.isFinite(position) || position < previous || position < 0 || position > 100) {
          throw new Error('Invalid gradient stop at ' + id);
        }
        previous = position;
        return paint(color, opacity) + ' ' + position + '%';
      });
      return 'linear-gradient(' + [value.angle + 'deg', ...stops].join(', ') + ')';
    }
    case 'shadow':
      return value.layers.map(({ x, y, blur, spread, id: color, alpha: opacity, inset }) => {
        if (![x, y, blur, spread].every(Number.isFinite) || blur < 0) throw new Error('Invalid shadow at ' + id);
        return (inset ? 'inset ' : '') + [x, y, blur, spread].map((n) => n + 'px').join(' ') + ' ' + paint(color, opacity);
      }).join(', ');
  }
  throw new Error('Invalid token at ' + id);
}

const values = {};
for (const name of themeNames) {
  const graph = new Map(initial);
  for (const [id, value] of Object.entries(themes[name])) {
    if (!graph.has(id) || id.startsWith('primitive.') || id.startsWith('layout.')) {
      throw new Error('Invalid theme override: ' + name + ' / ' + id);
    }
    graph.set(id, value);
  }
  values[name] = Object.fromEntries([...graph.keys()].map((id) => [id, resolve(graph, id)]));
}
const base = values['glass-dark'];
if (!(base['layout.minWidth'] < base['layout.standard'] && base['layout.standard'] < base['layout.wide'])) {
  throw new Error('Invalid responsive breakpoints');
}
const overrides = Object.fromEntries(themeNames.map((n) =>
  [n, Object.fromEntries(Object.entries(values[n]).filter(([id, value]) => base[id] !== value))]));
const cssBlock = (selector, fields) => selector + ' {\n' +
  Object.entries(fields).map(([id, v]) => '  ' + variable(id) + ': ' + v + ';').join('\n') + '\n}\n';
const header = 'Generated from tokens.json by npm run tokens:generate.';
const css = '/* ' + header + ' */\n' + cssBlock(':root', base)
  + themeNames.slice(1).map((name) => cssBlock('[data-theme="' + name + '"]', overrides[name])).join('');
const ts = '// ' + header + '\n'
  + 'export const designTokens = ' + JSON.stringify(base, null, 2) + ' as const;\n'
  + 'export const themeNames = ' + JSON.stringify(themeNames) + ' as const;\n'
  + 'export type ThemeName = (typeof themeNames)[number];\n'
  + 'export type TokenId = keyof typeof designTokens;\n'
  + 'const overrides: Record<ThemeName, Partial<Record<TokenId, string | number>>> = '
  + JSON.stringify(overrides, null, 2) + ';\n'
  + 'export function themeToken(theme: ThemeName, id: TokenId): string | number {\n'
  + '  return overrides[theme][id] ?? designTokens[id];\n}\n';
const outputs = [['tokens.css', css], ['tokens.ts', ts]];
const target = new URL('generated/', directory);
const check = process.argv.includes('--check');
if (!check) await mkdir(target, { recursive: true });
for (const [name, content] of outputs) {
  const file = new URL(name, target);
  if (check) {
    const existing = (await readFile(file, 'utf8')).replace(/\r\n/g, '\n');
    if (existing !== content) throw new Error('Stale generated file: ' + name);
  } else await writeFile(file, content);
}
console.log((check ? 'Verified ' : 'Generated ') + outputs.length + ' files from ' + initial.size + ' tokens.');
