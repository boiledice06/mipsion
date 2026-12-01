import assert from 'node:assert/strict';
import { mkdir, readFile, writeFile } from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import { test } from 'node:test';
import { openWebDriver, until } from './webdriver.mjs';
import { openWebView2 } from './webview2.mjs';

const artifacts = path.resolve(process.env.MIPSION_PROBE_ARTIFACTS ?? 'workbench-artifacts');
const pages = ['workspace', 'circuit', 'pipeline', 'machine', 'performance', 'settings'];
const nav = '.activity-bar button';
const fixture = process.env.MIPSION_DESIGN_FIXTURE === '1';

test('Batch 80 production Workbench in a native WebView', { timeout: 240_000 }, async (t) => {
  assert.ok(process.env.MIPSION_PROBE_BINARY, 'An absolute Workbench Release binary path is required');
  assert.ok(process.env.MIPSION_PROBE_NETWORK_MODE, 'Record the native networking arrangement');
  assert.equal(await fetch('http://127.0.0.1:1420', { signal: AbortSignal.timeout(500) })
    .then(() => 'reachable', () => 'unreachable'), 'unreachable', 'Vite dev server must be stopped');
  await mkdir(artifacts, { recursive: true });
  const binary = path.resolve(process.env.MIPSION_PROBE_BINARY);
  const browser = process.platform === 'win32' ? await openWebView2(binary, artifacts, until) :
    await openWebDriver(binary, artifacts);
  const execute = (script, args = []) => browser.execute(script, args);
  const json = (file, value) => writeFile(path.join(artifacts, file + '.json'), JSON.stringify(value, null, 2));
  const click = (selector) => execute('document.querySelector(arguments[0]).click();', [selector]);
  const current = () => execute('return document.querySelector(".workbench")?.dataset.page ?? null;');
  const focus = (selector) => execute('document.querySelector(arguments[0]).focus();', [selector]);
  const waitPage = (page) => until(current, (value) => value === page, 5_000);
  const open = async (index) => {
    await click('.activity-item:nth-child(' + (index + 1) + ') button');
    await waitPage(pages[index]);
  };
  const shot = async (name) => {
    const bytes = Buffer.from(await browser.screenshot(), 'base64');
    await writeFile(path.join(artifacts, name + '.png'), bytes);
    return [bytes.readUInt32BE(16), bytes.readUInt32BE(20)];
  };
  const viewport = () => execute('return { width: innerWidth, height: innerHeight, dpr: devicePixelRatio };');
  async function size(width, height) {
    const actual = await viewport();
    if (actual.width !== width || actual.height !== height) await browser.size(width, height);
    return until(viewport, (v) => v.width === width && v.height === height, 8_000);
  }
  const geometry = () => execute(`
    const selectors = ['.title-bar', '.execution-toolbar', '.activity-bar', '.status-bar', '.panel'];
    return Object.fromEntries(selectors.map(selector => [selector, [...document.querySelectorAll(selector)].filter(el => el.getClientRects().length).map(el => {
      const {x, y, width, height} = el.getBoundingClientRect();
      return { name: el.getAttribute('aria-label'), x, y, width, height };
    })]));
  `);

  async function contrast(name) {
    const samples = await execute(`
      const textSamples = ['.title-bar h1', '.execution-program strong', '.execution-status .status-indicator',
        '.datapath-cell .panel-header h2', '.datapath-cell .panel-header p',
        '.source-cell .caption', '.status-bar > span:last-child']
        .map(selector => {
          const el = document.querySelector(selector);
          if (!el) return null;
          const nodes = document.createTreeWalker(el, NodeFilter.SHOW_TEXT);
          let node = nodes.nextNode();
          while (node && !node.nodeValue.trim()) node = nodes.nextNode();
          if (!node) return null;
          const text = document.createRange();
          text.selectNodeContents(node);
          const r = text.getBoundingClientRect();
          const computed = getComputedStyle(el);
          return { selector, x: r.x, y: r.y, width: r.width, height: r.height, color: computed.color,
            size: computed.fontSize, weight: computed.fontWeight };
        }).filter(Boolean);
      const indicators = [['.execution-status .status-indicator-mark', 'borderTopColor'],
        ['.nav-button[aria-current="page"] .nav-icon', 'backgroundColor']]
        .map(([selector, prop]) => {
          const el = document.querySelector(selector);
          const { x, y, width, height } = el.getBoundingClientRect();
          return { selector, x, y, width, height, color: getComputedStyle(el)[prop], target: 3 };
        });
      return { dpr: devicePixelRatio, regions: [...textSamples, ...indicators] };
    `);
    await json(name + '-contrast', samples);
    await execute(`
      const style = document.createElement('style');
      style.id = 'qa-background-capture';
      style.textContent = '.workbench * { -webkit-text-fill-color: transparent !important; }'
        + '.status-indicator-mark, .nav-icon { visibility: hidden !important; }';
      document.head.append(style);
    `);
    try { await shot(name + '-background'); }
    finally { await execute('document.getElementById("qa-background-capture").remove();'); }
  }

  try {
    await until(current, (page) => page === 'workspace', 20_000).catch(async (error) => {
      const state = await execute('return { href: location.href, title: document.title, state: document.readyState, text: document.body?.textContent?.trim().slice(0, 200) };');
      await json('startup-failure', state);
      await shot('startup-failure').catch(() => {});
      throw new Error('Native Workbench did not mount: ' + JSON.stringify(state), { cause: error });
    });
    await execute('return document.fonts.ready.then(() => true);');
    if (!fixture) await until(() => execute('return document.querySelector(".assembly-editor")?.dataset.worker === "ready" && ![...document.querySelectorAll(".execution-commands button")].find(b => b.textContent.trim() === "Assemble")?.disabled;'), Boolean, 15000);
    if (fixture) await until(() => execute('return Boolean(document.querySelector(".fixture-caption"));'), Boolean);
    await json('native-runtime', {
      system: process.platform, release: os.release(), architecture: process.arch, node: process.version,
      networkMode: process.env.MIPSION_PROBE_NETWORK_MODE, webView: browser.info, fixture,
      view: await execute(`
        return { href: location.href, userAgent: navigator.userAgent, devicePixelRatio,
          backdrop: CSS.supports('backdrop-filter: blur(1px)'), viewport: [innerWidth, innerHeight],
          naturalFonts: [...document.fonts].map(font => [font.family, font.status]) };
      `),
    });

    await t.test('native layout, packaged asset origins and all six Glass Dark pages', async () => {
      const referenceViewport = await size(1440, 960);
      assert.equal(await execute('return document.querySelector(".workbench").dataset.theme;'), 'glass-dark');
      if (!fixture) assert.doesNotMatch(await execute('return document.querySelector("main").textContent;'), /DESIGN FIXTURE|0x[0-9A-F]{8}/i);
      assert.deepEqual(await execute(`
        return [...document.querySelectorAll('.execution-commands button')].map(button => [button.textContent.trim(), button.disabled]);
      `), ['Open', 'Assemble', 'Load', 'Run', 'Pause', 'Cycle Step', 'Instruction Step', 'Reset'].map((name) => [name, !['Open','Assemble'].includes(name)]));
      assert.match(await execute('return document.querySelector(".status-bar").textContent;'), /EMPTY.*No program loaded/);
      await execute('window.qaShell = document.querySelector(".workbench"); window.qaCanvasCount=document.querySelectorAll("canvas").length;');
      const views = {};
      for (const [index, page] of pages.entries()) {
        await open(index);
        assert.equal(await execute('return window.qaShell === document.querySelector(".workbench");'), true);
        assert.equal(await execute('return document.querySelector(".activity-bar [aria-current=page]").getAttribute("aria-label");'),
          ['Workspace', 'Circuit Studio', 'Pipeline Studio', 'Machine State', 'Performance', 'Settings'][index]);
        const raster = await shot(page + '-glass-dark');
        views[page] = { raster, geometry: await geometry() };
      }
      await json('reference-geometry', { viewport: referenceViewport, views });
      const assets = await execute(`
        return Promise.all(['Inter', 'JetBrains Mono'].map(family => document.fonts.load('13px "' + family + '"')))
          .then(loaded => {
            const fontUrls = [...document.styleSheets].flatMap(sheet => [...sheet.cssRules]
              .filter(rule => rule.type === CSSRule.FONT_FACE_RULE)
              .flatMap(rule => [...rule.style.getPropertyValue('src').matchAll(/url\\(["']?([^"')]+)["']?\\)/g)]
                .map(match => new URL(match[1], sheet.href || location.href).href)));
            return {
              fonts: loaded.map(faces => faces.map(face => ({ family: face.family, status: face.status }))),
              declared: [...fontUrls,
                ...[...document.querySelectorAll('script[src], link[href]')].map(node => node.src || node.href)],
              timing: performance.getEntriesByType('resource').map(entry => entry.name),
            };
          });
      `);
      await json('resource-urls', assets);
      const location = new URL(await execute('return location.href;'));
      assert.doesNotMatch(location.href, /127\.0\.0\.1:1420/);
      // Some native WebKitGTK builds omit custom-scheme fonts from Resource Timing.
      assert.equal(assets.declared.filter((resource) => /\.woff2$/.test(resource)).length, 2);
      assert.ok(assets.fonts.every((faces) => faces.length > 0 && faces.every((font) => font.status === 'loaded')));
      // Declared assets remain packaged-only. Batch84 additionally uses the
      // existing CSP's local Tauri bridge; it is not an external asset origin.
      for (const resource of assets.declared) {
        const url = new URL(resource);
        assert.equal(url.protocol, location.protocol, resource);
        assert.equal(url.host, location.host, resource);
      }
      const nativeCommands=new Set(['studio_connect','studio_call','studio_priority','studio_ack','plugin:__TAURI_CHANNEL__|fetch']);
      for (const resource of assets.timing) {
        const url=new URL(resource);
        if ((url.protocol==='http:'&&url.host==='ipc.localhost')||(url.protocol==='ipc:'&&url.host==='localhost')) {
          assert.ok(nativeCommands.has(decodeURIComponent(url.pathname).replace(/^\//,'')),resource);
        } else {
          assert.equal(url.protocol,location.protocol,resource);assert.equal(url.host,location.host,resource);
        }
      }
      assert.equal(await execute(`
        return window.__TAURI_INTERNALS__.invoke('probe_status').then(() => false, () => true);
      `), true, 'Probe IPC must be unavailable in Workbench');
      await open(0);
      await contrast('workspace-glass-dark');
    });

    await t.test('keyboard, themes, reduced motion and repeated navigation', async () => {
      await open(0);
      await focus(nav);
      const reached = [];
      for (let index = 1; index <= pages.length; index++) {
        await browser.press('ArrowDown');
        await browser.press('Enter');
        const next = pages[index % pages.length];
        await waitPage(next).catch(async (error) => {
          const actual = await current();
          const active = await execute('return document.activeElement?.getAttribute("aria-label");');
          throw new Error('Expected ' + next + ', found ' + actual + ', focused ' + active, { cause: error });
        });
        reached.push(next);
      }
      await json('keyboard-navigation', reached);
      const ring = await execute(`
        const el = document.activeElement, style = getComputedStyle(el);
        return { matches: el.matches(':focus-visible'), style: style.outlineStyle, width: style.outlineWidth,
          dpr: devicePixelRatio, color: style.outlineColor, rect: el.getBoundingClientRect().toJSON() };
      `);
      assert.ok(ring.matches);
      assert.equal(ring.style, 'solid');
      assert.ok(parseFloat(ring.width) * ring.dpr >= 2, 'Focus outline must occupy at least two device pixels');
      await json('focus', ring);
      await shot('activity-keyboard-focus');

      await open(5);
      await click('.settings-categories button:nth-child(4)');
      await click('input[aria-label="Reduced Motion"]');
      const durations = await execute('return getComputedStyle(document.querySelector(".nav-button")).transitionDuration;');
      assert.ok(durations.split(',').every((duration) => parseFloat(duration) === 0));
      await click('.settings-categories button:nth-child(3)');
      for (const theme of ['solid-dark', 'high-contrast']) {
        await execute(`
          const select = document.querySelector('select[aria-label="Theme"]');
          select.value = arguments[0]; select.dispatchEvent(new Event('change', { bubbles: true }));
        `, [theme]);
        await until(() => execute('return document.querySelector(".workbench").dataset.theme;'), (value) => value === theme, 3_000);
        await open(0);
        const style = await execute(`
          const panel = document.querySelector('.datapath-cell .panel'), css = getComputedStyle(panel);
          return { color: css.backgroundColor, image: css.backgroundImage, filter: css.backdropFilter || css.webkitBackdropFilter };
        `);
        assert.equal(style.image, 'none');
        assert.notEqual(style.color, 'rgba(0, 0, 0, 0)');
        await json(theme + '-surface', style);
        await shot('workspace-' + theme);
        await contrast('workspace-' + theme);
        await open(5);
        await click('.settings-categories button:nth-child(3)');
      }
      await execute(`
        const proof = document.createElement('p');
        proof.id = 'qa-korean-font';
        proof.lang = 'ko';
        proof.className = 'settings-row';
        proof.textContent = 'QA font sample · 한글 표기 확인 · 0x001A';
        document.querySelector('.settings-page .side .panel-content').append(proof);
      `);
      try { await shot('korean-font-sample'); }
      finally { await execute('document.getElementById("qa-korean-font").remove();'); }

      for (let iteration = 0; iteration < 3; iteration++) {
        for (let index = 0; index < pages.length; index++) await open(index);
      }
      assert.deepEqual(await execute(`
        return [document.querySelectorAll('.activity-bar').length, document.querySelectorAll('main').length,
          document.querySelectorAll('canvas').length - window.qaCanvasCount, document.getAnimations().length];
      `), [1, 1, 0, 0]);
    });

    await t.test('native window breakpoints, inspectors and pointer/keyboard resize', async () => {
      await open(0);
      const separator = '.workspace-split-primary [role=separator]';
      const handle = () => execute(`
        const el = document.querySelector(arguments[0]); const r = el.getBoundingClientRect();
        return { x: r.x + r.width / 2, y: r.y + r.height / 2,
          now: Number(el.getAttribute('aria-valuenow')), min: Number(el.getAttribute('aria-valuemin')) };
      `, [separator]);
      const before = await handle();
      await focus(separator);
      await browser.press('ArrowRight');
      let after = await handle();
      assert.equal(after.now, before.now + 8);
      await browser.drag(Math.round(after.x), Math.round(after.y), 16);
      after = await handle();
      assert.equal(after.now, before.now + 24);
      await browser.press('Home');
      assert.equal((await handle()).now, before.min);
      const sizes = [];
      for (const [width, height, layout] of [[1280, 800, 'wide'], [1279, 800, 'standard'],
        [1024, 760, 'standard'], [1023, 760, 'compact'], [900, 600, 'compact']]) {
        const view = await size(width, height);
        await until(() => execute('return document.querySelector(".workbench").dataset.layout;'),
          (value) => value === layout, 4_000);
        const details = await execute(`
          const buttons = [...document.querySelectorAll('.execution-commands button')].map(el => el.getBoundingClientRect());
          const toolbar = document.querySelector('.execution-toolbar').getBoundingClientRect();
          const status = document.querySelector('.status-bar').getBoundingClientRect();
          const main = document.querySelector('.workbench-main');
          return { toolbarClipped: buttons.some(b => b.left < toolbar.left || b.right > toolbar.right ||
            b.top < toolbar.top || b.bottom > toolbar.bottom), statusClipped: status.bottom > innerHeight,
            scrollWidth: main.scrollWidth, clientWidth: main.clientWidth };
        `);
        assert.equal(details.toolbarClipped, false);
        assert.equal(details.statusClipped, false);
        assert.equal(details.scrollWidth, details.clientWidth);
        if (layout !== 'wide') {
          const toggle = '.inspector-toggle';
          await execute('if (document.querySelector(arguments[0]).getAttribute("aria-expanded") === "true") document.querySelector(arguments[0]).click();', [toggle]);
          await click(toggle);
          assert.equal(await execute('return document.querySelector("#workspace-inspectors").hidden;'), false);
        }
        sizes.push({ view, layout, ...details });
        await shot('workspace-' + width + 'x' + height);
      }
      await json('responsive-results', sizes);
    });
    const manifest=JSON.parse(await readFile('dist/.vite/manifest.json','utf8'));
    await execute('return import(arguments[0]).then(m=>{window.qaStudio=m.studio;return true;});',['/'+manifest['src/ipc/client.ts'].file]);
    const close=await browser.gracefulClose();const native=browser.nativeState();
    await json('graceful-close',{close,native});assert.equal(close.forcedKill,false);
    assert.ok(native.join.some(line=>{const j=JSON.parse(line.slice(13));return j.adapterThreadsJoined===5&&j.joinFailures===0&&j.workerState==='Closed';}));
  } finally {
    await browser.close();
  }
});
