// Technical validation driver. Fixture sources and values stay outside the app.
import assert from 'node:assert/strict';
import {mkdir,readFile,writeFile} from 'node:fs/promises';
import path from 'node:path';
import {test} from 'node:test';
import {openWebView2} from './webview2.mjs';
import {openWebDriver,until} from './webdriver.mjs';

const artifacts=path.resolve(process.env.MIPSION_PROBE_ARTIFACTS??'typed-ipc-artifacts');
test('Batch 84 production typed IPC, actual Core observations and Store', {timeout:240000},async()=>{
 assert.ok(process.env.MIPSION_PROBE_BINARY);assert.ok(process.env.MIPSION_PROBE_NETWORK_MODE);
 assert.equal(await fetch('http://127.0.0.1:1420',{signal:AbortSignal.timeout(500)}).then(()=>true,()=>false),false,'Vite must be stopped');
 await mkdir(artifacts,{recursive:true});
 const manifest=JSON.parse(await readFile('dist/.vite/manifest.json','utf8'));
 const entry='/'+manifest['src/ipc/client.ts'].file;
 const browser=process.platform==='win32'?await openWebView2(path.resolve(process.env.MIPSION_PROBE_BINARY),artifacts,until):await openWebDriver(path.resolve(process.env.MIPSION_PROBE_BINARY),artifacts);
 const save=(name,data)=>writeFile(path.join(artifacts,name+'.json'),JSON.stringify(data,null,2));
 const execute=(script,args=[])=>browser.execute(script,args);
 const read=()=>execute(`const s=window.qaStudio?.store.snapshot;return s?{session:s.session,document:s.document,generation:s.status?.generation,state:s.status?.state.kind,engine:s.status?.engine?.kind,cycles:s.status?.cycles,observations:s.status?.observations,cacheRecords:s.history.length,cacheBytes:s.cacheBytes,connection:s.connection,errors:s.errors,metrics:window.qaStudio.metrics}:null;`);
 async function action(script,timeout=30000){
  await execute(`window.qaDone=false;window.qaResult=null;window.qaError=null;Promise.resolve().then(async()=>{${script}}).then(value=>{window.qaResult=value??null;window.qaDone=true;},error=>{window.qaError=String(error?.stack??error);window.qaDone=true;});return true;`);
  await until(()=>execute('return window.qaDone;'),Boolean,timeout);
  const result=await execute('return {value:window.qaResult,error:window.qaError};');assert.equal(result.error,null);return result.value;
 }
 try {
  await browser.size(1440,960);
  assert.equal(await execute(`return import(arguments[0]).then(async module=>{window.qaStudio=module.studio;await module.studio.start();return Boolean(module.studio);});`,[entry]),true,'Production client named export');
  await until(read,s=>s?.connection==='connected',20000);const empty=await read();assert.equal(empty.state,'empty');assert.equal(empty.generation,'0');assert.equal(empty.cacheRecords,0);assert.equal(empty.metrics.fatal,false);
  await save('runtime',{...browser.info,networkMode:process.env.MIPSION_PROBE_NETWORK_MODE,technicalTestContent:true,entry,empty,jsHeapInstrumentation:process.platform==='win32'?'CDP endpoint available; measurements recorded separately':'NOT TESTED: WebKitWebDriver does not expose JSC heap'});
  const fixture='technical_loop: addiu $t0,$t0,1\nsw $t0,256($zero)\nlw $t1,256($zero)\nb technical_loop\nnop';
  const assembled=await action(`return await qaStudio.call({kind:'assemble',value:{source:${JSON.stringify(fixture)},base:0,sourceRevision:'9007199254740993'}});`);assert.equal(assembled.kind,'assembled');
  const artifact=assembled.value.artifact;
  const rejected=await action(`return await qaStudio.call({kind:'load',value:{artifact:${JSON.stringify(artifact)},sourceRevision:'1',memorySize:4096,entry:0,engine:{kind:'functional'}}});`);assert.equal(rejected.value.artifactConsumed,false);assert.equal((await read()).generation,'0');
  const load=await action(`return await qaStudio.call({kind:'load',value:{artifact:${JSON.stringify(artifact)},sourceRevision:'9007199254740993',memorySize:4096,entry:0,engine:{kind:'pipeline',value:{forwarding:true,caches:null}}}});`);assert.equal(load.value.artifactConsumed,true);assert.equal(load.value.error,null);
  await action(`await qaStudio.call({kind:'cycleStep'});return await qaStudio.call({kind:'instructionStep',value:{budget:'1000000'}});`);
  const inspection=await action(`return await qaStudio.call({kind:'inspect',value:{address:0,length:32}});`);assert.equal(inspection.value.inspection.revisions.source,'9007199254740993');assert.equal(inspection.value.inspection.architecture.cp0Registers.length,32);
  await action(`return await qaStudio.call({kind:'run',value:{boundaries:'10000'}});`);
  await until(read,s=>s.state!=='running'&&BigInt(s.observations)>=10000n,30000);
  const paused=await action(`return await qaStudio.priority({kind:'pause'});`);assert.notEqual(paused.current.state.kind,'running');
  await until(read,s=>s.cacheRecords>0,10000);const running=await read();assert.equal(running.metrics.fatal,false);
  const history=await action(`return await qaStudio.call({kind:'history',value:{generation:qaStudio.store.snapshot.status.generation,first:'1',last:'64',limit:64}});`);assert.equal(history.kind,'history');assert.ok(history.value.records.length<=64);assert.equal(history.value.records[0].body.kind,'pipeline');
  const oldGeneration=(await read()).generation;
  await action(`return await qaStudio.call({kind:'reset'});`);const reset=await read();assert.ok(BigInt(reset.generation)>BigInt(oldGeneration));assert.notEqual(reset.state,'running');
  const old=await action(`return await qaStudio.call({kind:'history',value:{generation:${JSON.stringify(oldGeneration)},first:'1',last:'8',limit:8}});`);assert.equal(old.value.records[0].generation,oldGeneration);assert.equal((await read()).generation,reset.generation);
  await action(`for(let i=0;i<100;i++){await qaStudio.priority({kind:'resync',value:{generation:qaStudio.store.snapshot.status.generation,first:'1'}});}return true;`,60000);
  const metrics=await action(`return await qaStudio.call({kind:'metrics'});`);assert.ok(metrics.value.delivery.highWaterFrames<=4);assert.ok(metrics.value.delivery.highWaterReplies<=16);assert.equal((await read()).metrics.fatal,false);
  await writeFile(path.join(artifacts,'actual-session.png'),Buffer.from(await browser.screenshot(),'base64'));
  await save('smoke',{technicalTestContent:true,assembled,rejected,load,inspection,paused,history,old,metrics,final:await read()});
  // Fetch the later native bodies first. Tauri's Channel must keep them bounded
  // and ordered; no new receipt is inferred merely from successful fetch.
  await action(`window.qaHeld=[];window.qaOldFetch=window.fetch;window.fetch=(url,options)=>{if(decodeURIComponent(String(url)).includes('plugin:__TAURI_CHANNEL__|fetch'))return new Promise((resolve,reject)=>qaHeld.push({url,options,resolve,reject,decoded:false}));return qaOldFetch(url,options);};await qaStudio.priority({kind:'resync',value:{generation:${JSON.stringify(oldGeneration)},first:'1'}});window.qaPending=Array.from({length:16},()=>qaStudio.call({kind:'inspect',value:{address:0,length:4096}}));return true;`);
  await until(()=>execute('return window.qaHeld.length;'),n=>n>=16,20000);
  const outOfOrderPaused=await action(`return await qaStudio.priority({kind:'pause'});`);assert.equal(outOfOrderPaused.delivery.frames,4);assert.equal(outOfOrderPaused.delivery.replies,16);
  await action(`window.fetch=qaOldFetch;for(let i=qaHeld.length-1;i>0;i--){const held=qaHeld[i];const response=await qaOldFetch(held.url,held.options);const decode=response.json.bind(response);response.json=()=>decode().then(value=>{held.decoded=true;return value;});held.resolve(response);}return true;`);
  await until(()=>execute('return window.qaHeld.slice(1).every(h=>h.decoded);'),Boolean,20000);assert.equal((await read()).metrics.pending,16);
  await action(`const held=qaHeld[0];held.resolve(await qaOldFetch(held.url,held.options));await Promise.all(qaPending);return true;`);assert.equal((await read()).metrics.fatal,false);assert.equal((await read()).cycles,'0');
  await save('out-of-order',{technicalTestContent:true,outOfOrderPaused,retainedLaterBodiesUntilFirst:true,after:await read()});
  const recoveries=[];
  for(let iteration=0;iteration<20;iteration++){
   const before=await read();
   await action(`window.qaHeld=[];window.qaOldFetch=window.fetch;window.fetch=(url,options)=>{if(decodeURIComponent(String(url)).includes('plugin:__TAURI_CHANNEL__|fetch')){if(qaHeld.length>=24)throw Error('technical hold capacity');return new Promise((resolve,reject)=>qaHeld.push({url,options,resolve,reject}));}return qaOldFetch(url,options);};await qaStudio.priority({kind:'resync',value:{generation:${JSON.stringify(oldGeneration)},first:'1'}});window.qaPending=Array.from({length:16},()=>qaStudio.call({kind:'inspect',value:{address:0,length:4096}}).catch(e=>String(e)));return true;`);
   const heldNativeFetches=await until(()=>execute('return window.qaHeld.length;'),n=>n>=16,20000);
   const fenced=await action(`return await qaStudio.priority({kind:'pause'});`);
   assert.equal(fenced.delivery.frames,4);assert.equal(fenced.delivery.replies,16);assert.notEqual(fenced.current.state.kind,'running');
   const heap=await browser.heap();
   if(iteration===0)await execute('setTimeout(()=>location.reload(),0);return true;');
   else await execute('void qaStudio.recoverView().catch(()=>{});return true;');
   const recreation=await browser.reconnect();
   assert.equal(await execute(`return import(arguments[0]).then(async module=>{window.qaStudio=module.studio;await module.studio.start();return Boolean(module.studio);});`,[entry]),true);
   await until(read,s=>s?.connection==='connected',20000);const after=await read();
   assert.equal(after.session,before.session);assert.equal(after.generation,before.generation);assert.notEqual(after.state,'running');assert.equal(BigInt(after.document),BigInt(before.document)+1n);assert.equal(after.metrics.fatal,false);
   const retained=await action(`return await qaStudio.call({kind:'history',value:{generation:${JSON.stringify(oldGeneration)},first:'1',last:'1',limit:1}});`);assert.equal(retained.value.records[0].generation,oldGeneration);
   const native=browser.nativeState?.()??{status:'Native proof is recorded by the external Linux lifecycle runner'};
   recoveries.push({iteration,before,fenced,heldNativeFetches,heap,recreation,after,native});await save('recoveries',recoveries);
  }
  const invalidAck=await action(`try{const s=qaStudio.store.snapshot;await window.__TAURI_INTERNALS__.invoke('studio_ack',{request:{schemaVersion:1,session:s.session,document:s.document,previous:null,receipts:[{token:'18446744073709551615',document:s.document,epoch:'0',sequence:'0',bytes:1}]}});throw Error('invalid ACK accepted');}catch(error){if(error.error!=='invalidAck')throw error;return error;}`);await save('invalid-ack',invalidAck);
  // The external driver deliberately withholds that error receipt. Its credit
  // is reclaimed only by another verified native destruction, never a timeout.
  await execute('void qaStudio.recoverView().catch(()=>{});return true;');const errorRecovery=await browser.reconnect();
  await execute(`return import(arguments[0]).then(async module=>{window.qaStudio=module.studio;await module.studio.start();return true;});`,[entry]);await until(read,s=>s?.connection==='connected',20000);await save('invalid-ack-recovery',{errorRecovery,after:await read(),native:browser.nativeState()});
  // Actual eviction while native delivery is stalled. Control traffic remains
  // independent, and an active Run is paused before any held body is drained.
  const evictionGeneration=(await read()).generation;
  await action(`window.qaHeld=[];window.qaOldFetch=window.fetch;window.fetch=(url,options)=>{if(decodeURIComponent(String(url)).includes('plugin:__TAURI_CHANNEL__|fetch'))return new Promise((resolve,reject)=>qaHeld.push({url,options,resolve,reject}));return qaOldFetch(url,options);};await qaStudio.priority({kind:'resync',value:{generation:${JSON.stringify(evictionGeneration)},first:'1'}});window.qaPendingRun=qaStudio.call({kind:'run',value:{boundaries:'100000000'}});return true;`);
  const runningStalled=await until(()=>action(`return await qaStudio.priority({kind:'resync',value:{generation:${JSON.stringify(evictionGeneration)},first:'1'}});`),c=>c.current.state.kind==='running'&&BigInt(c.current.observations)>=100000n&&c.delivery.frames===4,20000);
  const pausedStalled=await action(`return await qaStudio.priority({kind:'pause'});`);assert.equal(pausedStalled.current.state.kind,'paused');assert.equal(pausedStalled.current.stop.kind,'userPause');assert.equal(pausedStalled.delivery.frames,4);
  const heldBeforeDrain=await execute('return qaHeld.length;');assert.ok(heldBeforeDrain>0&&heldBeforeDrain<=4);
  await action(`window.fetch=qaOldFetch;await Promise.all(qaHeld.splice(0).map(async h=>{try{h.resolve(await qaOldFetch(h.url,h.options));}catch(e){h.reject(e);throw e;}}));return await qaPendingRun;`);
  await until(read,s=>s.connection==='resyncRequired',20000);
  const settledHistory=await until(()=>action(`return await qaStudio.call({kind:'metrics'});`),m=>m.value.history.pendingObservations===0&&m.value.history.queuedRecords===0,20000);assert.ok(BigInt(settledHistory.value.history.evicted)>0n);
  const evictedQuery=await action(`return await qaStudio.call({kind:'history',value:{generation:${JSON.stringify(evictionGeneration)},first:'1',last:'1',limit:1}});`);assert.equal(evictedQuery.value.records.length,0);assert.ok(evictedQuery.value.gaps.some(g=>g.availability.kind==='evicted'));
  const afterDrain=await read();assert.equal(afterDrain.state,'paused');assert.equal(afterDrain.observations,pausedStalled.current.observations);assert.equal(afterDrain.metrics.fatal,false);
  const replayFirst=String(BigInt(evictedQuery.value.generation.evictedThrough)+1n);
  await save('stalled-eviction',{technicalTestContent:true,consumerDrainedBeforePause:false,runningStalled,pausedStalled,heldBeforeDrain,settledHistory,evictedQuery,afterDrain,replayFirst});
  await action(`window.qaHeld=[];window.qaOldFetch=window.fetch;window.fetch=(url,options)=>{if(decodeURIComponent(String(url)).includes('plugin:__TAURI_CHANNEL__|fetch'))return new Promise((resolve,reject)=>qaHeld.push({url,options,resolve,reject}));return qaOldFetch(url,options);};await qaStudio.priority({kind:'resync',value:{generation:${JSON.stringify(evictionGeneration)},first:${JSON.stringify(replayFirst)}}});window.qaPending=Array.from({length:16},()=>qaStudio.call({kind:'inspect',value:{address:0,length:4096}}).catch(e=>String(e)));return true;`);
  await until(()=>execute('return window.qaHeld.length;'),n=>n>=16,20000);
  const shutdown=await action(`return await qaStudio.priority({kind:'shutdown'});`);assert.equal(shutdown.result.value.value.drained,true);assert.equal(shutdown.delivery.frames,4);assert.equal(shutdown.delivery.replies,16);assert.equal((await read()).state,'closed');await save('shutdown',{shutdown,pendingFrontendReplies:(await read()).metrics.pending,consumerDrained:false});
  const close=await browser.gracefulClose();const native=browser.nativeState();assert.ok(native.join.some(line=>{const j=JSON.parse(line.slice(13));return j.adapterThreadsJoined===5&&j.joinFailures===0&&j.workerState==='Closed';}),'All five adapters must join before process exit');await save('graceful-close',{close,native});
 }catch(error){await save('failure',{error:String(error?.stack??error),state:await read().catch(()=>null),held:await execute('return window.qaHeld?.length??null;').catch(()=>null),native:browser.nativeState?.()});await browser.screenshot().then(data=>writeFile(path.join(artifacts,'failure.png'),Buffer.from(data,'base64'))).catch(()=>{});throw error;}finally{await browser.close();}
});
