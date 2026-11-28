import { spawn } from 'node:child_process';
import { mkdtemp, writeFile } from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';

const debugPort = 19279;
const endpoint = `http://127.0.0.1:${debugPort}`;

export async function openWebView2(binary, artifacts, until) {
  const existing = await fetch(`${endpoint}/json/version`, { signal: AbortSignal.timeout(500) }).catch(() => null);
  if (existing) throw new Error('WebView2 probe debugging port is already occupied');
  const profile = await mkdtemp(path.join(os.tmpdir(), 'mipsion-probe-webview2-'));
  const argumentsForWebView = [
    `--remote-debugging-port=${debugPort}`,
    '--remote-debugging-address=127.0.0.1',
    '--disable-background-networking',
    '--disable-quic',
    '--enable-logging=stderr',
  ];
  if (process.env.MIPSION_PROBE_SOFTWARE_GL === '1') {
    argumentsForWebView.push('--use-gl=angle', '--use-angle=swiftshader', '--enable-unsafe-swiftshader');
  }
  const child = spawn(binary, [], {
    env: {
      ...process.env,
      WEBVIEW2_USER_DATA_FOLDER: profile,
      WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: argumentsForWebView.join(' '),
    },
    windowsHide: false,
    stdio: ['ignore', 'ignore', 'pipe'],
  });
  const logs = [];
  const nativeLog = [];
  child.stderr.on('data', (chunk) => { nativeLog.push(String(chunk)); });
  const pending = new Map();
  let ws;
  let nextId = 0;
  let launchError;
  child.on('error', (error) => { launchError = error; });
  child.on('exit', (code, signal) => { launchError = new Error(`Probe process exited (${code}, ${signal})`); });

  const close = async () => {
    ws?.close();
    child.kill();
    await writeFile(path.join(artifacts, 'webview2-devtools.json'), JSON.stringify(logs, null, 2));
    await writeFile(path.join(artifacts, 'webview2-process.log'), nativeLog.join(''));
  };

  try {
    const targets = await until(async () => {
      if (launchError) throw launchError;
      return fetch(`${endpoint}/json/list`, { signal: AbortSignal.timeout(750) })
        .then((response) => response.json())
        .catch(() => []);
    }, (pages) => pages.some(isProbeTarget), 30_000);
    const target = targets.find(isProbeTarget);
    ws = new WebSocket(target.webSocketDebuggerUrl);
    await new Promise((resolve, reject) => {
      const timer = setTimeout(() => reject(new Error('No WebView2 debugging connection')), 10_000);
      ws.addEventListener('open', () => { clearTimeout(timer); resolve(); }, { once: true });
      ws.addEventListener('error', () => { clearTimeout(timer); reject(new Error('WebView2 socket failed')); }, { once: true });
    });
    ws.addEventListener('message', ({ data }) => {
      const message = JSON.parse(data);
      if (message.id !== undefined) {
        pending.get(message.id)?.(message);
        pending.delete(message.id);
      } else if (['Log.entryAdded', 'Runtime.exceptionThrown'].includes(message.method)) {
        logs.push(message);
      }
    });

    function send(method, params = {}) {
      const id = ++nextId;
      return new Promise((resolve, reject) => {
        const timer = setTimeout(() => {
          pending.delete(id);
          reject(new Error(`WebView2 ${method} timed out`));
        }, 12_000);
        pending.set(id, (message) => {
          clearTimeout(timer);
          if (message.error) reject(new Error(`WebView2 ${method}: ${message.error.message}`));
          else resolve(message.result);
        });
        ws.send(JSON.stringify({ id, method, params }));
      });
    }

    await send('Runtime.enable');
    await send('Log.enable');
    return {
      info: { transport: 'WebView2 CDP', url: target.url },
      async execute(script, args) {
        const result = await send('Runtime.evaluate', {
          expression: `(function() { ${script} }).apply(null, ${JSON.stringify(args)})`,
          returnByValue: true,
          awaitPromise: true,
        });
        if (result.exceptionDetails) {
          throw new Error(result.exceptionDetails.exception?.description ?? 'WebView2 runtime exception');
        }
        return result.result.value;
      },
      async screenshot() {
        const { data } = await send('Page.captureScreenshot', { format: 'png', fromSurface: true });
        return data;
      },
      close,
    };
  } catch (error) {
    await close();
    throw error;
  }
}

function isProbeTarget(target) {
  return target.type === 'page' && /^https?:\/\/tauri\.localhost(?:\/|$)/.test(target.url);
}
