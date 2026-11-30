import { execFile, spawn } from 'node:child_process';
import { mkdtemp, writeFile } from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import { promisify } from 'node:util';

const debugPort = 19279;
const endpoint = `http://127.0.0.1:${debugPort}`;
const exec = promisify(execFile);
const keyCodes = { Tab: 9, Enter: 13, ArrowUp: 38, ArrowDown: 40, ArrowRight: 39, Home: 36, End: 35 };

async function setClientArea(pid, width, height) {
  const command = [
    '$ErrorActionPreference="Stop"',
    'Add-Type -TypeDefinition @\'',
    'using System;',
    'using System.Runtime.InteropServices;',
    'public static class WorkbenchWindow {',
    ' [StructLayout(LayoutKind.Sequential)] public struct Rect { public int L,T,R,B; }',
    ' [DllImport("user32")] public static extern bool GetWindowRect(IntPtr h,out Rect r);',
    ' [DllImport("user32")] public static extern bool GetClientRect(IntPtr h,out Rect r);',
    ' [DllImport("user32")] public static extern bool SetWindowPos(IntPtr h,IntPtr p,int x,int y,int w,int height,uint flags);',
    ' [DllImport("user32")] public static extern bool SetProcessDPIAware();',
    '}',
    "'@",
    '[WorkbenchWindow]::SetProcessDPIAware() | Out-Null',
    '$h=(Get-Process -Id ' + pid + ').MainWindowHandle',
    '$o = New-Object WorkbenchWindow+Rect',
    '$c = New-Object WorkbenchWindow+Rect',
    'if (!$h -or ![WorkbenchWindow]::GetWindowRect($h,[ref]$o) -or ![WorkbenchWindow]::GetClientRect($h,[ref]$c)) { throw "Cannot inspect Workbench window" }',
    '$w = ' + width + ' + ($o.R-$o.L) - ($c.R-$c.L)',
    '$he = ' + height + ' + ($o.B-$o.T) - ($c.B-$c.T)',
    'if (![WorkbenchWindow]::SetWindowPos($h, [IntPtr]::Zero, 0, 0, $w, $he, 0x16)) { throw "Native resize failed" }',
  ].join('\n');
  const encoded = Buffer.from(command, 'utf16le').toString('base64');
  await exec('powershell.exe', ['-NoProfile', '-NonInteractive', '-EncodedCommand', encoded],
    { windowsHide: true, timeout: 12_000 }).catch(error=>{throw new Error('Native client resize helper: '+JSON.stringify({code:error.code,signal:error.signal,killed:error.killed,stderr:error.stderr,stdout:error.stdout}),{cause:error});});
}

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
    let activeTarget = target.id;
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
      if(ws?.readyState!==WebSocket.OPEN)return Promise.reject(new Error('Native WebView2 target is no longer open'));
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
    const readyDocument=await until(async()=>{const r=await send('Runtime.evaluate',{expression:'({href:location.href,baseURI:document.baseURI,state:document.readyState,bodyChildren:document.body?.children.length??0})',returnByValue:true});return r.result.value;},v=>v?.state==='complete'&&/^https?:\/\/tauri\.localhost(?:\/|$)/.test(v.href)&&v.bodyChildren>0,20000);
    const version = await send('Browser.getVersion').catch(() => null);
    return {
      info: { transport: 'WebView2 CDP', url: target.url, version,readyDocument },
      async heap() {return send('Runtime.getHeapUsage');},
      nativeState() {return {pid:child.pid,exitCode:child.exitCode,signalCode:child.signalCode,proofs:nativeLog.join('').split(/\r?\n/).filter(line=>line.startsWith('MIPSION_LIFECYCLE ')).map(line=>JSON.parse(line.slice(18))),join:nativeLog.join('').split(/\r?\n/).filter(line=>line.startsWith('MIPSION_JOIN '))};},
      async reconnect() {
        const oldTarget=activeTarget;
        const pages=await until(()=>fetch(`${endpoint}/json/list`,{signal:AbortSignal.timeout(750)}).then(r=>r.json()).catch(()=>[]),list=>!list.some(t=>t.id===oldTarget)&&list.some(isProbeTarget),20000);
        const next=pages.find(isProbeTarget);activeTarget=next.id;ws?.close();ws=new WebSocket(next.webSocketDebuggerUrl);
        await new Promise((resolve,reject)=>{ws.addEventListener('open',resolve,{once:true});ws.addEventListener('error',reject,{once:true});});
        ws.addEventListener('message',({data})=>{const m=JSON.parse(data);if(m.id!==undefined){pending.get(m.id)?.(m);pending.delete(m.id);}else if(['Log.entryAdded','Runtime.exceptionThrown'].includes(m.method))logs.push(m);});
        await send('Runtime.enable');await send('Log.enable');
        await until(async()=>{const r=await send('Runtime.evaluate',{expression:'document.readyState === "complete" && /^https?:$/.test(location.protocol) && Boolean(document.querySelector(".workbench"))',returnByValue:true});return r.result.value;},Boolean,20000);
        return {oldTarget,newTarget:activeTarget,oldTargetAbsent:true};
      },
      async gracefulClose() {
        const command='$h=(Get-Process -Id '+child.pid+').MainWindowHandle; Add-Type -TypeDefinition \'using System; using System.Runtime.InteropServices; public static class StudioNativeClose { [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l); }\'; if (!$h -or ![StudioNativeClose]::PostMessage($h,0x10,[IntPtr]::Zero,[IntPtr]::Zero)) { throw "Cannot request native close" }';
        await exec('powershell.exe',['-NoProfile','-NonInteractive','-EncodedCommand',Buffer.from(command,'utf16le').toString('base64')],{windowsHide:true,timeout:12000});
        await until(()=>Promise.resolve(child.exitCode),code=>code!==null,20000);if(child.exitCode!==0)throw new Error('Nonzero native exit '+child.exitCode);
        return {exitCode:child.exitCode,forcedKill:false};
      },
      async execute(script, args = []) {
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
      async press(key) {
        const code = keyCodes[key];
        if (!code) throw new Error('Unknown test key ' + key);
        const params = { key, code: key, windowsVirtualKeyCode: code, nativeVirtualKeyCode: code };
        await send('Input.dispatchKeyEvent', { ...params, type: key === 'Enter' ? 'keyDown' : 'rawKeyDown',
          ...(key === 'Enter' ? { text: '\r', unmodifiedText: '\r' } : {}) });
        await send('Input.dispatchKeyEvent', { ...params, type: 'keyUp' });
      },
      async drag(x, y, delta) {
        await send('Input.dispatchMouseEvent', { type: 'mouseMoved', x, y });
        await send('Input.dispatchMouseEvent', { type: 'mousePressed', x, y, button: 'left', buttons: 1, clickCount: 1 });
        await send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: x + delta, y, button: 'left', buttons: 1 });
        await send('Input.dispatchMouseEvent', { type: 'mouseReleased', x: x + delta, y, button: 'left', clickCount: 1 });
      },
      async size(width, height) {
        const read = async () => (await send('Runtime.evaluate', {
          expression: '[innerWidth, innerHeight, devicePixelRatio]', returnByValue: true,
        })).result.value;
        const [, , ratio] = await read();
        let physicalWidth = Math.round(width * ratio);
        let physicalHeight = Math.round(height * ratio);
        let dimensions;
        for (let attempt = 0; attempt < 4; attempt++) {
          await setClientArea(child.pid, physicalWidth, physicalHeight);
          await new Promise((resolve) => setTimeout(resolve, 180));
          dimensions = await read();
          if (dimensions[0] === width && dimensions[1] === height) return;
          physicalWidth += Math.round((width - dimensions[0]) * ratio);
          physicalHeight += Math.round((height - dimensions[1]) * ratio);
        }
        throw new Error('Native client expected ' + width + 'x' + height + ', observed ' + dimensions.join('x'));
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
