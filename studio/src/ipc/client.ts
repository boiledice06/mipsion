import { Channel, invoke } from '@tauri-apps/api/core';
import { StudioStore } from './store';
import { decimalString, readControl, readFailure, readHello, readMessage, validate } from './protocol';
import type { Action, Control, DecimalString, Output, Priority, Receipt } from './protocol';
export type NativePort={invoke:(command:string,args:Record<string,unknown>)=>Promise<unknown>;channel:(receive:(value:unknown)=>void)=>unknown};
const nativePort:NativePort={invoke,channel:(receive)=>{const channel=new Channel<unknown>();channel.onmessage=receive;return channel;}};
type Pending={resolve:(value:Output)=>void;reject:(error:unknown)=>void};
type Settlement={promise:Promise<void>;resolve:()=>void;reject:(error:unknown)=>void};
export type TransportTiming=Readonly<{phase:string;milliseconds:number;bytes:number;records:number}>;
/** One channel per native document. Logical reconnect never creates a channel. */
export class StudioClient {
 readonly store:StudioStore;#port:NativePort;#connect:Promise<void>|null=null;#channel:unknown;
 #next=0n;#pending=new Map<string,Pending>();#priority=new Set<string>();#receipts:Receipt[]=[];#previous:Receipt|null=null;#acking=false;#fatal=false;
 #epochs=new Map<string,bigint>();#early:unknown[]=[];#cutover=false;#closed=false;#ackTask:Promise<void>=Promise.resolve();
 #settlements=new Map<string,Settlement>();
 #timing:((sample:TransportTiming)=>void)|null=null;
 #queries=0;
 constructor(port:NativePort=nativePort,store=new StudioStore()){this.#port=port;this.store=store;}
 observeTiming(listener:(sample:TransportTiming)=>void):()=>void {if(this.#timing)throw new Error('Timing subscriber capacity');this.#timing=listener;let active=true;return()=>{if(active){active=false;this.#timing=null;}};}
 #sample(phase:string,start:number,bytes=0,records=0):void {try{this.#timing?.(Object.freeze({phase,milliseconds:performance.now()-start,bytes,records}));}catch{/* Diagnostics cannot block command or receipt accounting. */}}
 /** Await startup completion before caller-initiated resync; observable Store
  * connection can arrive while the initial Subscribe credit is settling. */
 start():Promise<void> {
  if(this.#connect)return this.#connect;
  this.#channel=this.#port.channel(value=>this.#receive(value));
  this.#connect=(async()=>{
   try {const h=readHello(await this.#port.invoke('studio_connect',{request:this.#channel}));this.store.connect(h);await this.#receipt(h.receipt);
    await this.priority({kind:'subscribe',value:{generation:'0',first:'1'}});
   }catch(e){this.#fail(e);throw e;}
  })();return this.#connect;
 }
 #id():DecimalString {if(this.#next>=18446744073709551615n)throw new Error('Request counter exhausted');return decimalString((++this.#next).toString());}
 #common(recovery=false){const s=this.store.snapshot;if(!s.session||!s.document||(this.#fatal&&!recovery))throw new Error('Disconnected session');return{schemaVersion:1,session:s.session,document:s.document,requestId:this.#id()};}
 async call(action:Action):Promise<Output> {
  const started=performance.now();
  if((this.#closed||this.store.snapshot.status?.state.kind==='closed')&&!['snapshot','capabilities','history','bounds','generation','metrics'].includes(action.kind))throw new Error('Closed session');
  if(this.#pending.size>=16)throw new Error('Ordinary reply capacity');
  if(action.kind==='history'&&this.#queries>=2)throw new Error('History response capacity');
  if(action.kind==='assemble'&&this.store.snapshot.pending.includes('assembly'))throw new Error('Assembly admission busy');
  const request={...this.#common(),expectedGeneration:this.store.snapshot.status?.generation??'0',action};validate('request',request,2*1024*1024);
  const id=request.requestId,assembly=action.kind==='assemble',query=action.kind==='history';
  const pendingKey=assembly?'assembly':['load','run','instructionStep','cycleStep','reset','setBreakpoints','cancelAssembly'].includes(action.kind)?'command:'+id:null;
  if(pendingKey)this.store.pending(pendingKey,true);if(query)this.#queries++;
  this.store.beginRequest(id,action.kind==='history'?{generation:action.value.generation,first:action.value.first,last:action.value.last}:undefined);
  if(assembly){/* Accepted replacement invalidation is reported by the backend. */}
  return new Promise<Output>((resolve,reject)=>{
   this.#pending.set(id,{resolve:value=>{if(query)this.#queries--;if(pendingKey)this.store.pending(pendingKey,false);this.#sample('rpc:'+action.kind+(action.kind==='history'?(action.value.limit===1&&action.value.first===action.value.last?':exact':':range'):''),started);resolve(value);},reject:error=>{if(query)this.#queries--;if(pendingKey)this.store.pending(pendingKey,false);reject(error);}});
   void this.#port.invoke('studio_call',{request}).then(invalidated=>{this.store.invalidateArtifact(invalidated);}).catch(async error=>{const reason=await this.#nativeError(error);const p=this.#pending.get(id);this.#pending.delete(id);this.store.endRequest(id);p?.reject(reason);this.store.error(reason);});
  });
 }
 async priority(action:Priority):Promise<Control> {
  const started=performance.now();
  const slot=action.kind==='pause'?'pause':action.kind==='shutdown'||action.kind==='close'?'shutdown':'resync';
  if(this.#priority.has(slot))throw new Error('Priority capacity');
  const request={...this.#common(action.kind==='recoverView'||action.kind==='close'),action};validate('priority',request,8192);this.#priority.add(slot);this.store.pending(slot,true);
  const cutover=action.kind==='subscribe'||action.kind==='resync';if(cutover)this.#cutover=true;
  try{
   const c=readControl(await this.#port.invoke('studio_priority',{request}));this.#identity(c.session,c.receipt);this.store.control(c);await this.#receipt(c.receipt);
   if(c.result.kind==='err')throw new Error(c.result.value);
   if(c.result.value.kind==='shutdown'){
    this.#closed=c.result.value.value.drained;
   }
   this.#sample('control:'+action.kind,started,c.receipt.bytes);return c;
  }catch(e){const error=await this.#nativeError(e);this.store.error(error);throw error;}
  finally{
   this.#priority.delete(slot);this.store.pending(slot,false);
   if(cutover){this.#cutover=false;const early=this.#early;this.#early=[];for(const v of early)this.#receive(v);}
  }
 }
 #identity(session:string,r:Receipt):void {const s=this.store.snapshot;if(session!==s.session||r.document!==s.document)throw new Error('Stale native document');}
 async #nativeError(value:unknown):Promise<unknown> {
  try{const f=readFailure(value);this.#identity(f.session,f.receipt);await this.#receipt(f.receipt);return new Error(f.error);}catch{return value;}
 }
 #receive(value:unknown):void {
  if(this.#fatal)return;
  try{
   const started=performance.now();const m=readMessage(value);this.#identity(m.session,m.receipt);this.#sample('validation',started,m.receipt.bytes);
   if(this.#cutover&&m.payload.kind!=='reply'){if(this.#early.length>=4)throw new Error('Cutover frame capacity');this.#early.push(m);return;}
   if(m.payload.kind!=='reply'){
    const epoch=m.receipt.epoch,previous=this.#epochs.get(epoch)??0n,sequence=BigInt(m.receipt.sequence);
    if(sequence!==previous+1n)throw new Error('Missing or reordered channel batch');this.#epochs.set(epoch,sequence);
    // At most four epochs can retain frame credit. Keep no unbounded journal.
    while(this.#epochs.size>5)this.#epochs.delete(this.#epochs.keys().next().value!);
   }
   const applyStarted=performance.now();this.store.message(m);this.#sample('store',applyStarted,m.receipt.bytes,m.payload.kind==='observations'?m.payload.value.records.length:0);
   const settled=this.#receipt(m.receipt);
   if(m.payload.kind==='reply'){
    const id=m.payload.value.requestId;const p=this.#pending.get(id);const out=m.payload.value.outcome;
    if(p)void settled.then(()=>{if(this.#pending.get(id)!==p)return;this.#pending.delete(id);if(out.kind==='ok')p.resolve(out.value);else p.reject(new Error(out.value));},error=>{if(this.#pending.get(id)!==p)return;this.#pending.delete(id);p.reject(error);});
   }
   void settled.catch(()=>{});
  }catch(e){this.#fail(e);}
 }
 #receipt(receipt:Receipt):Promise<void> {
  const existing=this.#settlements.get(receipt.token);if(existing)return existing.promise;
  if(this.#settlements.size>=24){this.#fail('Receipt capacity');return Promise.reject(new Error('Receipt capacity'));}
  let resolve!:()=>void,reject!:(error:unknown)=>void;const promise=new Promise<void>((yes,no)=>{resolve=yes;reject=no;});this.#settlements.set(receipt.token,{promise,resolve,reject});
  this.#receipts.push(receipt);if(!this.#acking)this.#ackTask=this.#flush();
  return promise;
 }
 async #flush():Promise<void> {
  this.#acking=true;
  try{
   while(this.#receipts.length&&!this.#fatal){
    const s=this.store.snapshot;const receipts=this.#receipts.splice(0,20);
    const request={schemaVersion:1,session:s.session,document:s.document,previous:this.#previous,receipts};validate('ack',request,8192);
    const started=performance.now();const c=readControl(await this.#port.invoke('studio_ack',{request}));this.#identity(c.session,c.receipt);this.#sample('receipt',started,c.receipt.bytes,receipts.length);
    if(c.result.kind!=='ok'||c.result.value.kind!=='ack')throw new Error('ACK rejected');
    this.#previous=c.receipt;
    for(const receipt of receipts){const entry=this.#settlements.get(receipt.token);this.#settlements.delete(receipt.token);entry?.resolve();}
    // Never enqueue c.receipt: next ordinary receipt piggybacks settlement.
   }
  }catch(e){this.#fail(e);}finally{this.#acking=false;}
 }
 #fail(error:unknown):void {
  this.#fatal=true;this.store.error(error);this.store.connection('resyncRequired');
  for(const p of this.#pending.values())p.reject(error);this.#pending.clear();this.store.invalidateRequests();this.#early=[];
  for(const entry of this.#settlements.values())entry.reject(error);this.#settlements.clear();
 }
 get metrics(){return Object.freeze({pending:this.#pending.size,priority:this.#priority.size,receipts:this.#receipts.length,settlements:this.#settlements.size,early:this.#early.length,acking:this.#acking,fatal:this.#fatal,lastAck:this.#previous?.token??null});}
 /** No local credit reset; recovery is performed by the independent native lifecycle. */
 async recoverView():Promise<void>{await this.priority({kind:'recoverView'});}
}
export const studio=new StudioClient();
