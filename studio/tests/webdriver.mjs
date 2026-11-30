import { spawn,execFile } from 'node:child_process';
import {promisify} from 'node:util';
import { readFile, writeFile } from 'node:fs/promises';
import path from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';

const endpoint = 'http://127.0.0.1:4444';
const exec=promisify(execFile);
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

  let session,appPid;
  async function close() {
    if (session) await request('/session/' + session.sessionId, undefined, 'DELETE').catch(() => {});
    // Failure cleanup must not leave inherited pipes keeping node alive. This
    // is never native lifecycle proof: production tests assert gracefulClose
    // and the five-thread join before reaching this fallback.
    let forcedCleanup=false;
    if(appPid){const command=await readFile('/proc/'+appPid+'/cmdline').catch(()=>null);if(command?.toString().split('\0')[0]===binary){try{process.kill(appPid,'SIGTERM');forcedCleanup=true;}catch(error){if(error.code!=='ESRCH')throw error;}}}
    driver.kill();
    driver.stdout.destroy();driver.stderr.destroy();
    await writeFile(path.join(artifacts,'driver-cleanup.json'),JSON.stringify({forcedCleanup,pid:appPid??null,scope:'Emergency/legacy driver cleanup, never graceful production acceptance evidence'},null,2));
    await writeFile(path.join(artifacts, 'driver.log'), log);
  }
  try {
    await until(() => request('/status').catch(() => null), (value) => value?.ready, 12_000);
    session = await request('/session', {
      capabilities: { alwaysMatch: { browserName: 'wry', 'tauri:options': { application: binary } } },
    }, 'POST', 65_000);
    const route = '/session/' + session.sessionId;
    let activeHandle=await request(route+'/window');
    const readyDocument=await until(()=>request(route+'/execute/sync',{script:'return {href:location.href,baseURI:document.baseURI,state:document.readyState,bodyChildren:document.body?.children.length??0};',args:[]}),v=>v?.state==='complete'&&/^(?:tauri:\/\/localhost|https?:\/\/tauri\.localhost)(?:\/|$)/.test(v.href)&&v.bodyChildren>0,20000);
    const escaped=binary.replace(/[.*+?^${}()|[\]\\]/g,'\\$&');
    const pids=(await exec('pgrep',['-f','^'+escaped+'( |$)'],{timeout:5000})).stdout.trim().split(/\s+/).map(Number);
    if(pids.length!==1||!Number.isSafeInteger(pids[0]))throw Error('Cannot identify the actual native application PID');
    appPid=pids[0];const alive=()=>{try{process.kill(appPid,0);return true;}catch(error){if(error.code==='ESRCH')return false;throw error;}};
    return {
      info: { transport: 'WebKitWebDriver', capabilities: session.capabilities,appPid,readyDocument },
      nativeState(){return {pid:appPid,alive:alive(),proofs:log.split(/\r?\n/).filter(line=>line.startsWith('MIPSION_LIFECYCLE ')).map(line=>JSON.parse(line.slice(18))),join:log.split(/\r?\n/).filter(line=>line.startsWith('MIPSION_JOIN '))};},
      async heap() {return {status:'NOT TESTED',reason:'WebKitWebDriver has no JSC heap measurement endpoint'};},
      async reconnect() {
        const oldHandle=activeHandle;
        const handles=await until(()=>request(route+'/window/handles').catch(()=>[]),h=>!h.includes(oldHandle)&&h.length>0,20000);
        activeHandle=handles[0];await request(route+'/window',{handle:activeHandle});
        await until(()=>request(route+'/execute/sync',{script:'return document.readyState === "complete" && Boolean(document.querySelector(".workbench"));',args:[]}).catch(()=>false),Boolean,20000);
        return {oldTarget:oldHandle,newTarget:activeHandle,oldTargetAbsent:true};
      },
      async gracefulClose() {
        await request(route+'/execute/sync',{script:'void window.qaStudio.priority({kind:"close"}).catch(()=>{});return true;',args:[]}).catch(()=>{});
        // Session/driver closure is not proof of application exit. The external
        // Linux lifecycle runner must also verify the application PID vanished.
        await until(()=>request(route+'/window/handles').catch(()=>[]),h=>h.length===0,20000);
        await until(()=>Promise.resolve(alive()),value=>!value,20000);
        return {nativeWindowsAbsent:true,processExitVerified:true,pid:appPid,forcedKill:false};
      },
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
