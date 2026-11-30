// All data below is explicitly technical test content.
import assert from 'node:assert/strict';
import { test } from 'node:test';
import {readFile} from 'node:fs/promises';
import { StudioStore, StudioClient, decimalString, validate, readMessage, bytes } from '../.ipc-test/ipc.js';
const d=decimalString;
const status=(generation='1',state='paused')=>({session:d('9007199254740993'),generation:d(generation),loadedRevision:d(generation),state:{kind:state},flow:{kind:'idle'},stop:null,engine:{kind:'functional'},boundaries:d('0'),observations:d('0'),cycles:null,retired:null});
const generation=(n='1')=>({session:d('9007199254740993'),generation:d(n),loadedRevision:d(n),engine:{kind:'functional'},committed:d('100'),finalSequence:null,evictedThrough:d('0')});
const snapshot=(n='1',revision='1')=>({capabilities:{instructionStep:true,cycleStep:false,pipelineObservations:false,retirementCount:false,addressBreakpoints:true},statusRevision:d(revision),status:status(n),historyRevision:d(revision),committedOrder:d('1'),producerOrder:d('1'),expiredThrough:d('0'),bounds:null,generations:[generation(n)],historyFault:null});
const record=(sequence='1',gen='1')=>({session:d('9007199254740993'),generation:d(gen),sequence:d(sequence),body:{kind:'functional',value:{step:d(sequence),pc:0,nextPc:4,instruction:0,mnemonic:'nop',registerChanges:[],hiChange:null,loChange:null,exception:null}}});
const receipt=(sequence='1',epoch='1',token=sequence)=>({token:d(token),document:d('1'),epoch:d(epoch),sequence:d(sequence),bytes:0});
const encoded=m=>{for(let i=0;i<4;i++){const n=bytes(m);if(n===m.receipt.bytes)return m;m.receipt.bytes=n;}throw Error('fixedpoint');};
const message=(payload,sequence='1',epoch='1')=>encoded({schemaVersion:1,session:d('9007199254740993'),receipt:receipt(sequence,epoch),payload:payload.kind==='status'?{...payload,value:{error:null,...payload.value}}:payload});
const hello=()=>encoded({schemaVersion:1,document:d('1'),snapshot:snapshot(),limits:{batchRecords:64,batchBytes:262144,frames:4,replies:16,sourceBytes:262144,cacheBytes:33554432,cacheRecords:8192},receipt:receipt('0','0','99'),artifact:null,loadDispositions:[],loadJournalExpired:false});
const delivery={frames:0,replies:0,controls:0,retired:0,quarantined:0,reservedBytes:0,highWaterBytes:0,highWaterFrames:0,highWaterReplies:0,publishing:0,acknowledgedDocument:d('0'),acknowledgedEpoch:d('0'),acknowledgedGeneration:d('0'),acknowledgedSequence:d('0')};
const subscribed=(epoch='1')=>encoded({delivery,schemaVersion:1,session:d('9007199254740993'),receipt:receipt('1','0','100'),statusRevision:d('2'),current:status(),stopped:null,result:{kind:'ok',value:{kind:'subscribed',value:{epoch:d(epoch),cutover:snapshot()}}}});
test('shared cross-language goldens validate every DTO and all top-level variants',async()=>{
 const golden=JSON.parse(await readFile(new URL('./ipc-goldens.json',import.meta.url),'utf8'));assert.equal(golden.technicalTestContent,true);assert.ok(golden.fixtures.length>100);
 for(const fixture of golden.fixtures)assert.deepEqual(validate(fixture.name,fixture.value),fixture.value);
});
test('u64 strings preserve 2^53 boundaries and u64 max; malformed numeric forms fail',()=>{
 for(const n of ['0','9007199254740991','9007199254740992','9007199254740993','18446744073709551615'])assert.equal(d(n),n);
 for(const n of ['','01','00','-1','+1','1e3','18446744073709551616'])assert.throws(()=>d(n));
});
test('schema validates every enum variant and fixed array length; unknown structures fail',()=>{
 for(const kind of ['interrupt','tlbModified','tlbRefillLoad','tlbRefillStore','tlbInvalidLoad','tlbInvalidStore','addressErrorLoad','addressErrorStore','syscall','breakpoint','reservedInstruction','overflow','trap','floatingPoint','machineCheck','instructionBusError','dataBusError'])validate('ExceptionDto',{kind});
 validate('ExceptionDto',{kind:'coprocessorUnusable',value:3});
 for(const v of [{kind:'unknown'},{kind:'interrupt',value:0},{kind:'coprocessorUnusable'},{kind:'coprocessorUnusable',value:256}])assert.throws(()=>validate('ExceptionDto',v));
 const r=record();validate('ObservationDto',r);r.body.value.registerChanges=Array(33).fill({index:0,before:0,after:0});assert.throws(()=>validate('ObservationDto',r));
 const m=message({kind:'status',value:{statusRevision:d('1'),status:status()}});readMessage(m);m.schemaVersion=2;assert.throws(()=>readMessage(m));
 m.schemaVersion=1;m.payload.value.status.boundaries=9007199254740992;assert.throws(()=>readMessage(m));
});
test('immutable Store rejects stale live mutations while retaining valid old-generation history',()=>{
 const store=new StudioStore();store.connect(hello());store.control(subscribed());
 store.applySnapshot(snapshot('2','20'));store.applySnapshot(snapshot('1','19'));assert.equal(store.snapshot.status.generation,'2');
 store.message(message({kind:'observations',value:{statusRevision:d('18'),producerAsOf:status('1'),historyRevision:d('2'),generation:generation(),records:[record()]} }));
 assert.equal(store.lookup('9007199254740993','1','1').sequence,'1');assert.equal(store.snapshot.live,null);assert.equal(store.snapshot.status.generation,'2');
 assert.ok(Object.isFrozen(store.snapshot));assert.ok(Object.isFrozen(store.snapshot.history[0].body.value));assert.throws(()=>{store.snapshot.history[0].body.value.pc=99;});
 store.message(message({kind:'status',value:{statusRevision:d('100'),status:status('1')}},'2','1'));assert.equal(store.snapshot.status.generation,'2');
 store.control(subscribed('2'));store.message(message({kind:'status',value:{statusRevision:d('101'),status:status('3')}},'3','1'));assert.equal(store.snapshot.status.generation,'2');
});
test('a retained batch publishes one live prefix and deeply freezes externally shallow-frozen records',()=>{
 const store=new StudioStore();store.connect(hello());store.control(subscribed());
 const records=Array.from({length:64},(_,i)=>record(String(i+1)));Object.freeze(records[0]);
 let previous=null;const live=[];const off=store.subscribe(s=>{if(s.live!==previous){previous=s.live;live.push({sequence:s.live?.sequence,retained:s.history.length});}});
 store.message(message({kind:'observations',value:{statusRevision:d('3'),producerAsOf:status(),historyRevision:d('3'),generation:generation(),records}}));off();
 assert.deepEqual(live,[{sequence:'64',retained:64}]);assert.equal(store.snapshot.coverage.through,'64');
 assert.ok(Object.isFrozen(store.snapshot.history));assert.ok(Object.isFrozen(records[0].body.value.registerChanges));assert.throws(()=>records[0].body.value.pc=9);
 const retained=store.snapshot;store.pending('pause',true);assert.equal(store.snapshot.history,retained.history);assert.equal(retained.pending.length,0);
});

test('snapshot generation catalog is published as one bounded immutable batch',()=>{
 const store=new StudioStore();store.connect(hello());const seen=[];let previous=store.snapshot.generations;
 const off=store.subscribe(s=>{if(s.generations!==previous){previous=s.generations;seen.push(s.generations.length);}});
 const next=snapshot('128','9');next.generations=Array.from({length:128},(_,i)=>generation(String(i+1)));store.applySnapshot(next);off();
 assert.deepEqual(seen,[128]);assert.equal(store.snapshot.generations.at(-1).generation,'128');assert.ok(Object.isFrozen(store.snapshot.generations[127]));
});

test('cache capacities, subscribers and error retention remain bounded',()=>{
 const store=new StudioStore({records:2,bytes:2048});store.connect(hello());store.control(subscribed());
 for(let i=1;i<=20;i++)store.message(message({kind:'observations',value:{statusRevision:d(String(i+10)),producerAsOf:status(),historyRevision:d(String(i)),generation:generation(),records:[record(String(i))]}},String(i)));
 assert.equal(store.snapshot.history.length,2);assert.equal(store.lookup('9007199254740993','1','1'),undefined);assert.ok(store.snapshot.cacheBytes<=2048);
 const disposers=Array.from({length:32},()=>store.subscribe(()=>{}));assert.throws(()=>store.subscribe(()=>{}));for(const dispose of disposers){dispose();dispose();}assert.equal(store.subscriberCount,0);
 for(let i=0;i<100;i++)store.error('technical '+i+'한'.repeat(3000));assert.equal(store.snapshot.errors.length,64);for(const e of store.snapshot.errors)assert.ok(new TextEncoder().encode(e).length<=4096);
});
test('snapshot cutover does not manufacture records or imply user resume',()=>{
 const store=new StudioStore();store.connect(hello());store.control(subscribed());assert.equal(store.snapshot.history.length,0);assert.equal(store.snapshot.status.state.kind,'paused');
 store.pending('pause',true);assert.equal(store.snapshot.status.state.kind,'paused');store.pending('pause',false);
 store.message(message({kind:'streamGap',value:{availability:{kind:'pendingIngestion'},requested:{session:d('9007199254740993'),generation:d('1'),sequence:d('1')},statusRevision:d('5'),producerAsOf:status()}}));
 assert.equal(store.snapshot.connection,'resyncRequired');assert.equal(store.snapshot.history.length,0);assert.equal(store.snapshot.status.state.kind,'paused');
});
test('client ordinary promises and independent priority slots are bounded; no recursive ACK loop',async()=>{
 let receive;let token=1000;let ackCount=0;let holdPause;
 const port={channel:fn=>{receive=fn;return '__CHANNEL__:1';},invoke:async(command,{request})=>{
  if(command==='studio_connect')return hello();
  if(command==='studio_ack'){ackCount++;return encoded({delivery,schemaVersion:1,session:d('9007199254740993'),receipt:receipt('0','0',String(token++)),statusRevision:d('2'),current:status(),stopped:null,result:{kind:'ok',value:{kind:'ack',value:{released:request.receipts.length}}}});}
  if(command==='studio_priority'){
   if(request.action.kind==='pause')await new Promise(r=>{holdPause=r;});
   return request.action.kind==='subscribe'?subscribed():encoded({delivery,schemaVersion:1,session:d('9007199254740993'),receipt:receipt(request.requestId,'0',String(token++)),statusRevision:d('3'),current:status(),stopped:status(),result:{kind:'ok',value:{kind:'paused'}}});
  }return null;
 }};
 const client=new StudioClient(port);await client.start();await Promise.resolve();await Promise.resolve();const idle=ackCount;await Promise.resolve();assert.equal(ackCount,idle);
 const pending=Array.from({length:16},()=>client.call({kind:'snapshot'}));await assert.rejects(client.call({kind:'snapshot'}),/capacity/);
 const pause=client.priority({kind:'pause'});await assert.rejects(client.priority({kind:'pause'}),/capacity/);holdPause();await pause;
 // A malformed frame fails closed, explicitly rejects pending work, and does
 // not pretend that its native credit was released.
 receive({schemaVersion:2});await Promise.all(pending.map(p=>assert.rejects(p)));assert.equal(client.metrics.fatal,true);assert.equal(client.metrics.pending,0);
});
test('priority completion waits for its exact credit release without retry or sleep',async()=>{
 let entered,release;const atAck=new Promise(r=>{entered=r;});const gate=new Promise(r=>{release=r;});let epoch=0;let controls=0;let token=2000;
 const port={channel:()=> '__CHANNEL__:1',invoke:async(command,{request})=>{
  if(command==='studio_connect')return hello();
  if(command==='studio_priority'){controls++;return subscribed(String(++epoch));}
  if(command==='studio_ack'){
   if(request.receipts.some(r=>r.token==='100')&&epoch===1){entered();await gate;}
   return encoded({delivery,schemaVersion:1,session:d('9007199254740993'),receipt:receipt('0','0',String(token++)),statusRevision:d('3'),current:status(),stopped:null,result:{kind:'ok',value:{kind:'ack',value:{released:request.receipts.length}}}});
  }throw Error('unexpected');
 }};
 const client=new StudioClient(port);let completed=false;const startup=client.start().then(()=>{completed=true;});await atAck;
 assert.equal(completed,false);assert.equal(controls,1);await assert.rejects(client.priority({kind:'resync',value:{generation:'1',first:'1'}}),/capacity/);
 release();await startup;assert.equal(completed,true);
 await client.priority({kind:'resync',value:{generation:'1',first:'1'}});assert.equal(controls,2);
});
test('startup completion fences initial Subscribe credit even when connected is already visible',async()=>{
 let entered,release;const atAck=new Promise(r=>{entered=r;});const gate=new Promise(r=>{release=r;});let epoch=0,token=6000,channels=0;
 const port={channel:()=>{channels++;return '__CHANNEL__:1';},invoke:async(command,{request})=>{
  if(command==='studio_connect')return hello();
  if(command==='studio_priority'){const c=subscribed(String(++epoch));c.receipt=receipt(request.requestId,'0',String(5000+epoch));return encoded(c);}
  if(command==='studio_ack'){
   if(request.receipts.some(r=>r.token==='5001')){entered();await gate;}
   return encoded({delivery,schemaVersion:1,session:d('9007199254740993'),receipt:receipt('0','0',String(token++)),statusRevision:d('2'),current:status(),stopped:null,result:{kind:'ok',value:{kind:'ack',value:{released:request.receipts.length}}}});
  }throw Error('Unexpected technical test command');
 }};
 const client=new StudioClient(port);const startup=client.start();let complete=false;void startup.then(()=>{complete=true;});await atAck;
 assert.equal(client.store.snapshot.connection,'connected');assert.equal(complete,false);assert.equal(client.metrics.priority,1);
 await assert.rejects(client.priority({kind:'resync',value:{generation:'1',first:'1'}}),/Priority capacity/);
 assert.equal(client.start(),startup);release();await startup;assert.equal(client.metrics.priority,0);
 await client.priority({kind:'resync',value:{generation:'1',first:'1'}});assert.equal(channels,1);assert.equal(epoch,2);
});

test('historical cursor rejects older replies while preserving their valid records',()=>{
 const store=new StudioStore();store.connect(hello());store.control(subscribed());store.applySnapshot(snapshot('2','20'));
 store.beginRequest('10',{generation:'1',first:'1',last:'1'});store.beginRequest('11',{generation:'1',first:'2',last:'2'});
 const reply=(id,sequence)=>message({kind:'reply',value:{requestId:d(id),live:snapshot('2','21'),outcome:{kind:'ok',value:{kind:'history',value:{generation:generation(),records:[record(sequence)],gaps:[],nextCursor:null,historyRevision:d('21'),producerAsOf:status('2')}}}}},id,'0');
 store.message(reply('11','2'));store.message(reply('10','1'));assert.equal(store.snapshot.historicalCursor.requestId,'11');assert.equal(store.lookup('9007199254740993','1','1').sequence,'1');assert.equal(store.snapshot.status.generation,'2');assert.equal(store.snapshot.live,null);
});
test('subscriber ownership is unique and initial callback failure does not leak a slot',()=>{
 const store=new StudioStore();assert.throws(()=>store.subscribe(()=>{throw Error('technical callback failure');}));assert.equal(store.subscriberCount,0);
 const callback=()=>{};const off=store.subscribe(callback);assert.throws(()=>store.subscribe(callback),/Duplicate/);off();off();assert.equal(store.subscriberCount,0);
});
test('engine/body mismatches fail validation and do not invent unsupported fields',()=>{
 const m=message({kind:'observations',value:{statusRevision:d('1'),producerAsOf:status(),historyRevision:d('1'),generation:{...generation(),engine:{kind:'pipeline'}},records:[record()]}});
 assert.throws(()=>readMessage(m),/engine/);
});
