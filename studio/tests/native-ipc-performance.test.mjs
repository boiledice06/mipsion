// Batch 84 technical performance fixtures; no product performance threshold.
import assert from 'node:assert/strict';
import {mkdir,readFile,writeFile} from 'node:fs/promises';
import path from 'node:path';
import {test} from 'node:test';
import {spawn} from 'node:child_process';
import {openWebView2} from './webview2.mjs';
import {openWebDriver,until} from './webdriver.mjs';
const artifacts=path.resolve(process.env.MIPSION_PROBE_ARTIFACTS??'ipc-performance-artifacts');
test('Batch 84 B3 native transport, sustained streaming and generation churn',{timeout:2400000},async()=>{
 assert.ok(process.env.MIPSION_PROBE_BINARY);assert.ok(process.env.MIPSION_PROBE_NETWORK_MODE);
 assert.equal(await fetch('http://127.0.0.1:1420',{signal:AbortSignal.timeout(500)}).then(()=>true,()=>false),false);
 await mkdir(artifacts,{recursive:true});const manifest=JSON.parse(await readFile('dist/.vite/manifest.json','utf8'));const entry='/'+manifest['src/ipc/client.ts'].file;
 const browser=process.platform==='win32'?await openWebView2(path.resolve(process.env.MIPSION_PROBE_BINARY),artifacts,until):await openWebDriver(path.resolve(process.env.MIPSION_PROBE_BINARY),artifacts);
 const sampler=spawn('python',['../tools/sample_ipc_rss.py','--pid',String(browser.nativeState().pid),'--output',artifacts],{stdio:['pipe','ignore','inherit'],windowsHide:true});
 let samplerError,primaryError;const samplerDone=new Promise(resolve=>{sampler.once('exit',resolve);sampler.once('error',error=>{samplerError=error;resolve(null);});});sampler.stdin.on('error',error=>{samplerError??=error;});
 const execute=(script,args=[])=>browser.execute(script,args);const save=(name,value)=>writeFile(path.join(artifacts,name+'.json'),JSON.stringify(value,null,2));
 async function action(script,timeout=120000){
  await execute(`window.qaDone=false;window.qaValue=null;window.qaError=null;Promise.resolve().then(async()=>{${script}}).then(value=>{window.qaValue=value??null;window.qaDone=true;},error=>{window.qaError=String(error?.stack??error);window.qaDone=true;});return true;`);
  await until(()=>execute('return window.qaDone;'),Boolean,timeout);const r=await execute('return {value:window.qaValue,error:window.qaError};');assert.equal(r.error,null);return r.value;
 }
 const source='loop: addiu $t0,$t0,1\nsw $t0,256($zero)\nlw $t1,256($zero)\naddu $t2,$t1,$t0\nb loop\nnop';
 const engines=[{kind:'functional'},{kind:'pipeline',value:{forwarding:true,caches:{instruction:{capacity:1024,lineSize:16,ways:2},data:{capacity:1024,lineSize:16,ways:2},missLatency:8}}}];
 const throughput=[],retention=[],heaps=[];
 try{
  assert.equal(await execute(`return import(arguments[0]).then(async m=>{window.qaStudio=m.studio;await m.studio.start();return Boolean(m.studio);});`,[entry]),true);
  await until(()=>execute('return window.qaStudio.store.snapshot.connection;'),v=>v==='connected',20000);
  await action(`
   window.qaTiming={};window.qaTimingDrop=qaStudio.observeTiming(sample=>{const rows=qaTiming[sample.phase]??(qaTiming[sample.phase]=[]);if(rows.length<1000)rows.push(sample);});
   window.qaFetch=[];window.qaFetchOld=window.fetch;window.fetch=(url,options)=>{if(!decodeURIComponent(String(url)).includes('plugin:__TAURI_CHANNEL__|fetch'))return qaFetchOld(url,options);const start=performance.now();return qaFetchOld(url,options).then(response=>{const decode=response.json.bind(response);response.json=()=>decode().then(value=>{if(qaFetch.length<1000)qaFetch.push({milliseconds:performance.now()-start,bytes:value.receipt?.bytes??0});return value;});return response;});};
   window.qaWait=(predicate)=>new Promise((resolve,reject)=>{let off=()=>{},done=false;const timer=setTimeout(()=>{off();reject(Error('technical streaming deadline'));},120000);off=qaStudio.store.subscribe(s=>{if(!done&&predicate(s)){done=true;clearTimeout(timer);off();resolve();}});if(done)off();});
   window.qaRun=async(count,chunk=4096)=>{let produced=0,pacing=0;const generation=qaStudio.store.snapshot.status.generation;const start=performance.now();while(produced<count){const n=Math.min(chunk,count-produced);await qaStudio.call({kind:'run',value:{boundaries:String(n)}});produced+=n;const wait=performance.now();await qaWait(s=>s.status.generation===generation&&s.status.state.kind!=='running'&&s.coverage?.generation===generation&&BigInt(s.coverage.through)>=BigInt(produced));pacing+=performance.now()-wait;}return{elapsedMs:performance.now()-start,observationWaitMs:pacing,actualBoundaries:qaStudio.store.snapshot.status.boundaries,actualCycles:qaStudio.store.snapshot.status.cycles,deliveredThrough:qaStudio.store.snapshot.coverage.through,generation,cacheRecords:qaStudio.store.snapshot.history.length,cacheBytes:qaStudio.store.snapshot.cacheBytes};};return true;
  `);
  for(const engine of engines){
   const assembled=await action(`return await qaStudio.call({kind:'assemble',value:{source:${JSON.stringify(source)},base:0,sourceRevision:'9007199254740993'}});`);assert.equal(assembled.kind,'assembled');
   const loaded=await action(`return await qaStudio.call({kind:'load',value:{artifact:${JSON.stringify(assembled.value.artifact)},sourceRevision:'9007199254740993',memorySize:4096,entry:0,engine:${JSON.stringify(engine)}}});`);assert.equal(loaded.value.error,null);
   for(let sample=-3;sample<20;sample++){
    const row=await action(`window.qaProgress={stage:'reset',engine:${JSON.stringify(engine.kind)},sample:${sample}};await qaStudio.call({kind:'reset'});qaProgress.stage='resync';await qaStudio.priority({kind:'resync',value:{generation:qaStudio.store.snapshot.status.generation,first:'1'}});qaProgress.stage='run';return await qaRun(100000);`,180000);
    assert.equal(row.actualBoundaries,'100000');assert.equal(row.deliveredThrough,'100000');assert.ok(row.cacheRecords<=8192);assert.ok(row.cacheBytes<=33554432);throughput.push({engine:engine.kind,sample,warmup:sample<0,profile:'lossless paced, 4096 boundary chunks',...row});await save('throughput',throughput);
   }
  }
  await action(`await qaStudio.call({kind:'reset'});await qaStudio.priority({kind:'resync',value:{generation:qaStudio.store.snapshot.status.generation,first:'1'}});return true;`);
  for(let block=0;block<10;block++){
   const rows=await action(`const rows=[];for(let i=0;i<10;i++){const generation=qaStudio.store.snapshot.status.generation;const target=BigInt(qaStudio.store.snapshot.status.observations)+10000n;const start=performance.now();await qaStudio.call({kind:'run',value:{boundaries:'10000'}});await qaWait(s=>s.status.state.kind!=='running'&&s.coverage?.generation===generation&&BigInt(s.coverage.through)>=target);rows.push({actualCycles:qaStudio.store.snapshot.status.cycles,cacheRecords:qaStudio.store.snapshot.history.length,cacheBytes:qaStudio.store.snapshot.cacheBytes,operationMs:performance.now()-start,metrics:(await qaStudio.call({kind:'metrics'})).value});}return rows;`,180000);
   retention.push(...rows.map(r=>({phase:'million_actual_cycles',...r})));heaps.push({phase:'million_actual_cycles',block,heap:await browser.heap()});await save('retention',retention);await save('heap',heaps);
  }
  assert.equal(retention.at(-1).actualCycles,'1000000');
  await action(`const last=qaStudio.store.snapshot.status.observations;const first=String(BigInt(last)-63n);const follow=String(BigInt(last)+1n);for(let i=0;i<1000;i++){await qaStudio.priority({kind:'pause'});await qaStudio.call({kind:'history',value:{generation:qaStudio.store.snapshot.status.generation,first:last,last,limit:1}});await qaStudio.call({kind:'history',value:{generation:qaStudio.store.snapshot.status.generation,first,last,limit:64}});await qaStudio.priority({kind:'resync',value:{generation:qaStudio.store.snapshot.status.generation,first:follow}});}return true;`,180000);
  for(let block=0;block<100;block++){
   const row=await action(`const start=performance.now();for(let i=0;i<50;i++)await qaStudio.call({kind:'reset'});await qaStudio.priority({kind:'resync',value:{generation:qaStudio.store.snapshot.status.generation,first:'1'}});return{generation:qaStudio.store.snapshot.status.generation,actualCycles:qaStudio.store.snapshot.status.cycles,cacheRecords:qaStudio.store.snapshot.history.length,cacheBytes:qaStudio.store.snapshot.cacheBytes,operationMs:performance.now()-start,metrics:(await qaStudio.call({kind:'metrics'})).value};`);
   retention.push({phase:'5000_actual_generations',block,...row});if(block%10===0)heaps.push({phase:'5000_actual_generations',block,heap:await browser.heap()});await save('retention',retention);
  }
  const shutdown=await action(`const first=await qaStudio.priority({kind:'shutdown'});for(let i=1;i<1000;i++){const reply=await qaStudio.priority({kind:'shutdown'});if(!reply.result.value.value.drained)throw Error('idempotent shutdown failed');}return{first,repeatedClosedSession:999};`,180000);assert.equal(shutdown.first.result.value.value.drained,true);await save('shutdown',shutdown);
  const timing=await execute('return {timing:window.qaTiming,fetch:window.qaFetch};');await save('timing',timing);await action('qaTimingDrop();return true;');
  const close=await browser.gracefulClose();await save('graceful-close',{close,native:browser.nativeState()});
  await save('environment',{technicalTestContent:true,...browser.info,networkMode:process.env.MIPSION_PROBE_NETWORK_MODE,source,engines,warmups:3,samplesPerEngine:20,chunk:4096,boundaries:100000,latencySamples:1000,shutdownSamples:1000,shutdownContext:'One loaded session stop/drain/join plus 999 idempotent commands to the closed session, reported separately. No claim of 1000 native process shutdowns or full B4.',heapInstrumentation:process.platform==='win32'?'Runtime.getHeapUsage: actual renderer heap, separately from logical JSON accounting':'NOT TESTED: WebKitWebDriver has no JSC heap endpoint'});
  await save('heap',heaps);
 }catch(error){primaryError=error;const frontend=await execute(`const s=window.qaStudio?.store.snapshot;return {progress:window.qaProgress,error:window.qaError,done:window.qaDone,client:window.qaStudio?.metrics,status:s?.status,coverage:s?.coverage,connection:s?.connection,errors:s?.errors,cacheRecords:s?.history.length,cacheBytes:s?.cacheBytes,timingCounts:Object.fromEntries(Object.entries(window.qaTiming??{}).map(([k,v])=>[k,v.length])),fetchCount:window.qaFetch?.length};`).catch(e=>({unavailable:String(e)}));await save('failure',{error:String(error?.stack??error),frontend,native:browser.nativeState()});throw error;}finally{sampler.stdin?.end();const code=await samplerDone;await browser.close();if(primaryError){if(samplerError||code!==0)await save('sampler-failure',{code,error:String(samplerError??'No samples after primary failure'),primaryFailurePreserved:true});}else{if(samplerError)throw samplerError;assert.equal(code,0,'Native Rust RSS sampler must finish successfully');}}
});
