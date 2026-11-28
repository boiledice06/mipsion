import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { mkdir, writeFile } from 'node:fs/promises';
import path from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';
import { test } from 'node:test';
import { openWebView2 } from './webview2.mjs';

const artifacts = path.resolve(process.env.MIPSION_PROBE_ARTIFACTS ?? 'probe-artifacts');
const endpoint = 'http://127.0.0.1:4444';

async function request(route, body, method = body === undefined ? 'GET' : 'POST', timeout = 30_000) {
  const res = await fetch(`${endpoint}${route}`, {
    method,
    headers: { 'Content-Type': 'application/json' },
    body: body === undefined ? undefined : JSON.stringify(body),
    signal: AbortSignal.timeout(timeout),
  }).catch((error) => { throw new Error(`${method} ${route}: ${error.message}`, { cause: error }); });
  const { value } = await res.json();
  if (!res.ok || value?.error) throw new Error(`${method} ${route}: ${value?.message ?? res.status}`);
  return value;
}

async function until(read, isReady, duration = 65_000) {
  const deadline = Date.now() + duration;
  while (Date.now() < deadline) {
    const value = await read();
    if (isReady(value)) return value;
    await delay(200);
  }
  throw new Error('Timed out waiting for the technical fixture');
}

async function openWebDriver(binary) {
  const args = ['--port', '4444', '--native-port', '4445'];
  if (process.env.MIPSION_PROBE_NATIVE_DRIVER) {
    args.push('--native-driver', process.env.MIPSION_PROBE_NATIVE_DRIVER);
  }
  const driver = spawn(process.env.MIPSION_PROBE_DRIVER ?? 'tauri-driver', args, {
    stdio: ['ignore', 'pipe', 'pipe'],
    windowsHide: true,
  });
  let driverLog = '';
  driver.stdout.on('data', (value) => { driverLog += value; });
  driver.stderr.on('data', (value) => { driverLog += value; });
  driver.on('error', (error) => { driverLog += String(error); });

  let session;
  async function close() {
    if (session) await request(`/session/${session.sessionId}`, undefined, 'DELETE').catch(() => {});
    driver.kill();
    await writeFile(path.join(artifacts, 'driver.log'), driverLog);
  }
  try {
    await until(() => request('/status').catch(() => null), (value) => value?.ready, 12_000);
    session = await request('/session', {
      capabilities: {
        alwaysMatch: {
          browserName: 'wry',
          'tauri:options': { application: binary },
        },
      },
    }, 'POST', 65_000);
    const route = `/session/${session.sessionId}`;
    return {
      info: { transport: 'WebKitWebDriver', capabilities: session.capabilities },
      execute: (script, args) => request(`${route}/execute/sync`, { script, args }),
      screenshot: () => request(`${route}/screenshot`),
      close,
    };
  } catch (error) {
    await close();
    throw error;
  }
}

test('Batch 79 native production probe', { timeout: 220_000 }, async (t) => {
  assert.ok(process.env.MIPSION_PROBE_BINARY, 'Set the absolute Release probe binary path');
  assert.ok(process.env.MIPSION_PROBE_NETWORK_MODE, 'Record the process networking isolation');
  await mkdir(artifacts, { recursive: true });
  assert.equal(await fetch('http://127.0.0.1:1420', { signal: AbortSignal.timeout(500) }).then(
    () => 'running',
    () => 'unreachable',
  ), 'unreachable', 'Vite must be stopped before the production WebView is started');

  const binary = path.resolve(process.env.MIPSION_PROBE_BINARY);
  const browser = process.platform === 'win32'
    ? await openWebView2(binary, artifacts, until)
    : await openWebDriver(binary);
  try {
    const { execute } = browser;
    const read = (id) => execute('return document.querySelector(`[data-testid="${arguments[0]}"]`)?.textContent;', [id]);
    const click = (id) => execute('document.querySelector(`[data-testid="${arguments[0]}"]`).click();', [id]);
    await until(() => read('phase'), (value) => value === 'idle', 12_000);
    const screenshot = async (name) => {
      const base64 = await browser.screenshot();
      await writeFile(path.join(artifacts, `${name}.png`), Buffer.from(base64, 'base64'));
    };
    const write = (name, value) => writeFile(path.join(artifacts, `${name}.json`), JSON.stringify(value, null, 2));
    await write('runtime', {
      platform: process.platform,
      architecture: process.arch,
      node: process.version,
      networkMode: process.env.MIPSION_PROBE_NETWORK_MODE,
      webView: browser.info,
    });
    const run = async (button, name) => {
      await click(button);
      const phase = await until(() => read('phase'), (value) => value === 'ready' || value === 'failed');
      await screenshot(name);
      const raw = await read('result');
      const value = raw ? JSON.parse(raw) : null;
      await write(name, { phase, failure: await read('failure'), result: value });
      assert.equal(phase, 'ready', await read('failure'));
      assert.ok(value?.technicalFixture);
      assert.equal(value.ipc.native.productionAssets, true);
      const rustArch = { x64: 'x86_64', arm64: 'aarch64' }[process.arch];
      assert.equal(value.ipc.native.architecture, rustArch);
      assert.match(value.ipc.native.webviewVersion, /^\d+/);
      assert.deepEqual(value.ipc.messages.map(({ sequence }) => sequence), [0, 1, 2]);
      assert.equal(value.asset.width, 32);
      assert.equal(new URL(value.asset.url).origin, new URL(value.documentUrl).origin);
      assert.deepEqual(value.svg, { width: 32, height: 32 });
      assert.deepEqual(value.canvasPixels, [[246, 201, 135, 255], [246, 201, 135, 255]]);
      assert.equal(value.cspBlocked, true);
      assert.deepEqual(value.unexpectedCspViolations, []);
      assert.equal(value.repetitions.length, 3);
      for (const repetition of value.repetitions) {
        assert.equal(repetition.monaco.mirroredModel, true);
        assert.ok(repetition.monaco.workerMessages > 0);
        const pageUrl = new URL(value.documentUrl);
        for (const source of repetition.monaco.workerUrls) {
          const workerUrl = new URL(source);
          assert.equal(workerUrl.protocol, pageUrl.protocol);
          assert.equal(workerUrl.host, pageUrl.host);
          assert.match(workerUrl.pathname, /\/assets\/.*\.js$/);
        }
        assert.equal(repetition.cleanup.monaco.workersStarted, repetition.cleanup.monaco.workersTerminated);
        assert.equal(repetition.cleanup.framesRemaining, 0);
      }
      for (const url of value.resourceUrls) {
        if (/^https?:\/\//.test(url)) {
          const origins = [new URL(value.documentUrl).origin, 'http://ipc.localhost', 'https://ipc.localhost'];
          assert.ok(origins.includes(new URL(url).origin), `Unexpected HTTP(S) resource ${url}`);
        }
      }
      await click('cleanup');
      assert.equal(await until(() => read('phase'), (value) => value === 'cleaned' || value === 'failed'), 'cleaned');
      await write(`${name}-cleanup`, JSON.parse(await read('result')));
      return value;
    };

    await t.test('automatic rendering and native resources', async () => {
      const value = await run('run', 'automatic');
      const graphics = value.active.graphics;
      if (graphics.mode === 'webgl2') {
        assert.match(graphics.glVersion, /^WebGL 2/);
        assert.ok(graphics.acceleration);
        if (graphics.renderer === 'Apple GPU') assert.equal(graphics.acceleration, 'unclassified');
      } else {
        assert.equal(graphics.reason, 'WebGL2 context unavailable');
      }
      if (process.env.MIPSION_REQUIRE_HARDWARE === '1') assert.equal(graphics.acceleration, 'hardware reported');
      if (value.glass.supported) assert.match(value.glass.computedFilter, /blur\(/);
    });
    await t.test('forced SVG and opaque fallback', async () => {
      const value = await run('fallback', 'fallback');
      assert.equal(value.active.graphics.mode, 'svg');
      assert.equal(value.active.graphics.reason, 'Technical fixture forced WebGL2 unavailable');
      assert.ok(['', 'none'].includes(value.glass.computedFilter));
      assert.equal(value.glass.background, 'rgb(38, 53, 68)');
    });
  } finally {
    await browser.close();
  }
});
