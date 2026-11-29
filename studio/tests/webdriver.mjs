import { spawn } from 'node:child_process';
import { writeFile } from 'node:fs/promises';
import path from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';

const endpoint = 'http://127.0.0.1:4444';
const keyValues = { Tab: '\uE004', Enter: '\uE007', ArrowRight: '\uE014', ArrowDown: '\uE015',
  ArrowUp: '\uE013', Home: '\uE011', End: '\uE010' };

export async function until(read, isReady, duration = 65_000) {
  const deadline = Date.now() + duration;
  while (Date.now() < deadline) {
    const value = await read();
    if (isReady(value)) return value;
    await delay(200);
  }
  throw new Error('Timed out waiting for the native WebView');
}

async function request(route, body, method = body === undefined ? 'GET' : 'POST', timeout = 30_000) {
  const res = await fetch(endpoint + route, {
    method,
    headers: { 'Content-Type': 'application/json' },
    body: body === undefined ? undefined : JSON.stringify(body),
    signal: AbortSignal.timeout(timeout),
  }).catch((error) => { throw new Error(method + ' ' + route + ': ' + error.message, { cause: error }); });
  const { value } = await res.json();
  if (!res.ok || value?.error) throw new Error(method + ' ' + route + ': ' + (value?.message ?? res.status));
  return value;
}

export async function openWebDriver(binary, artifacts) {
  const args = ['--port', '4444', '--native-port', '4445'];
  if (process.env.MIPSION_PROBE_NATIVE_DRIVER) args.push('--native-driver', process.env.MIPSION_PROBE_NATIVE_DRIVER);
  const driver = spawn(process.env.MIPSION_PROBE_DRIVER ?? 'tauri-driver', args, {
    stdio: ['ignore', 'pipe', 'pipe'], windowsHide: true,
  });
  let log = '';
  driver.stdout.on('data', (line) => { log += line; });
  driver.stderr.on('data', (line) => { log += line; });
  driver.on('error', (error) => { log += String(error); });

  let session;
  async function close() {
    if (session) await request('/session/' + session.sessionId, undefined, 'DELETE').catch(() => {});
    driver.kill();
    await writeFile(path.join(artifacts, 'driver.log'), log);
  }
  try {
    await until(() => request('/status').catch(() => null), (value) => value?.ready, 12_000);
    session = await request('/session', {
      capabilities: { alwaysMatch: { browserName: 'wry', 'tauri:options': { application: binary } } },
    }, 'POST', 65_000);
    const route = '/session/' + session.sessionId;
    return {
      info: { transport: 'WebKitWebDriver', capabilities: session.capabilities },
      execute: (script, args = []) => request(route + '/execute/sync', { script, args }),
      screenshot: () => request(route + '/screenshot'),
      async press(key) {
        const value = keyValues[key];
        if (!value) throw new Error('Unknown test key ' + key);
        await request(route + '/actions', { actions: [{
          id: 'keyboard', type: 'key', actions: [{ type: 'keyDown', value }, { type: 'keyUp', value }],
        }] });
      },
      async drag(x, y, delta) {
        await request(route + '/actions', { actions: [{
          id: 'mouse', type: 'pointer', parameters: { pointerType: 'mouse' }, actions: [
            { type: 'pointerMove', origin: 'viewport', x, y },
            { type: 'pointerDown', button: 0 },
            { type: 'pointerMove', origin: 'viewport', x: x + delta, y, duration: 150 },
            { type: 'pointerUp', button: 0 },
          ],
        }] });
      },
      async size(width, height) {
        const rect = await request(route + '/window/rect');
        const [currentWidth, currentHeight] = await request(route + '/execute/sync', {
          script: 'return [innerWidth, innerHeight]', args: [],
        });
        await request(route + '/window/rect', { width: rect.width + width - currentWidth,
          height: rect.height + height - currentHeight });
      },
      close,
    };
  } catch (error) {
    await close();
    throw error;
  }
}
