import { bytes } from './protocol';
import type { CapabilitiesDto, Control, DecimalString, GapDto, GenerationDto, Hello, LoadDisposition, Message, ObservationDto, Output, Snapshot, StatusDto } from './protocol';
export type HistoricalCursor=Readonly<{requestId:string;generation:string;first:string;last:string|null;next:DecimalString|null;historyRevision:bigint;producerAsOf:StatusDto;gaps:readonly GapDto[]}>;
export type Connection = 'disconnected'|'connected'|'resyncRequired'|'recovering'|'closed';
export type StoreState = Readonly<{
 session:DecimalString|null;document:DecimalString|null;epoch:bigint;connection:Connection;
 status:StatusDto|null;statusRevision:bigint;historyRevision:bigint;producerOrder:bigint;committedOrder:bigint;expiredThrough:bigint;
 capabilities:CapabilitiesDto|null;pending:readonly string[];artifact:Readonly<{id:DecimalString;revision:DecimalString}>|null;
 live:ObservationDto|null;history:readonly ObservationDto[];cacheBytes:number;generations:readonly GenerationDto[];
 errors:readonly string[];cursor:Readonly<{generation:DecimalString;next:DecimalString}>|null;
 coverage:Readonly<{generation:DecimalString;through:DecimalString}>|null;
 loadDispositions:readonly LoadDisposition[];loadJournalExpired:boolean;
 historicalCursor:HistoricalCursor|null;
}>;
// Weak ownership remembers only objects this module has deeply frozen. It
// neither retains old snapshots nor repeatedly scans large frozen arrays.
const frozenValues=new WeakSet<object>();
function frozen<T>(value:T):T {
 if(value&&typeof value==='object'&&!frozenValues.has(value)){Object.freeze(value);frozenValues.add(value);for(const v of Object.values(value))frozen(v);}return value;
}
const initial=():StoreState=>frozen({session:null,document:null,epoch:0n,connection:'disconnected',status:null,statusRevision:0n,historyRevision:0n,producerOrder:0n,committedOrder:0n,expiredThrough:0n,capabilities:null,pending:[],artifact:null,live:null,history:[],cacheBytes:0,generations:[],errors:[],cursor:null,coverage:null,loadDispositions:[],loadJournalExpired:false,historicalCursor:null});
const key=(r:ObservationDto)=>`${r.session}/${r.generation}/${r.sequence}`;
/** No framework import, detached buffers, mutable Maps, or query leases escape. */
export class StudioStore {
 #state=initial();#subscribers=new Set<(state:StoreState)=>void>();
 #records=new Map<string,{record:ObservationDto;bytes:number}>();#generations=new Map<string,GenerationDto>();
 #requests=new Map<string,{generation:string;first:string;last:string|null}|undefined>();#historicalHigh=0n;
 #cacheBytes=0;#maxRecords:number;#maxBytes:number;#notifying=false;
 constructor(limits={records:8192,bytes:32*1024*1024}) {
  if(!Number.isSafeInteger(limits.records)||limits.records<1||limits.records>8192||!Number.isSafeInteger(limits.bytes)||limits.bytes<1||limits.bytes>32*1024*1024)throw new Error('Invalid Store limits');
  this.#maxRecords=limits.records;this.#maxBytes=limits.bytes;
 }
 get snapshot():StoreState{return this.#state;}
 get subscriberCount():number{return this.#subscribers.size;}
 subscribe(subscriber:(state:StoreState)=>void):()=>void {
  if(this.#subscribers.has(subscriber))throw new Error('Duplicate subscriber');
  if(this.#subscribers.size>=32)throw new Error('Subscriber limit');
  this.#subscribers.add(subscriber);try{subscriber(this.#state);}catch(error){this.#subscribers.delete(subscriber);throw error;}let active=true;
  return()=>{if(active){active=false;this.#subscribers.delete(subscriber);}};
 }
 #set(patch:Partial<StoreState>):void {
  this.#state=frozen({...this.#state,...patch});
  if(this.#notifying)return;this.#notifying=true;
  try{for(const subscriber of this.#subscribers){try{subscriber(this.#state);}catch{/* A subscriber cannot block delivery accounting. */}}}finally{this.#notifying=false;}
 }
 error(value:unknown):void {
  let message=String(value);while(new TextEncoder().encode(message).length>4096)message=message.slice(0,Math.max(0,message.length-128));
  this.#set({errors:[...this.#state.errors.slice(-63),message]});
 }
 connection(connection:Connection):void{this.#set({connection});}
 pending(kind:string,active:boolean):void {
  const pending=this.#state.pending.filter(k=>k!==kind);if(active){if(pending.length>=20)throw new Error('Pending limit');pending.push(kind);}this.#set({pending});
 }
 invalidateArtifact(id:unknown):void {if(typeof id==='string'&&this.#state.artifact?.id===id)this.#set({artifact:null});}
 beginRequest(id:string,history?:{generation:string;first:string;last:string|null}):void{if(this.#requests.size>=16||this.#requests.has(id))throw new Error('Store request capacity');this.#requests.set(id,history);if(history)this.#historicalHigh=BigInt(id);}
 endRequest(id:string):void{this.#requests.delete(id);}
 invalidateRequests():void{this.#requests.clear();}
 #status(status:StatusDto,revision:bigint):void {
  if(status.session!==this.#state.session||revision<=this.#state.statusRevision||BigInt(status.generation)<BigInt(this.#state.status?.generation??'0'))return;
  const engineChanged=status.engine?.kind!==this.#state.status?.engine?.kind;
  this.#set({status,statusRevision:revision,live:this.#state.live?.generation===status.generation?this.#state.live:null,
   capabilities:engineChanged?null:this.#state.capabilities,connection:status.state.kind==='closed'?'closed':this.#state.connection});
 }
 #generation(g:GenerationDto,publish=true):void {
  if(g.session!==this.#state.session)return;const old=this.#generations.get(g.generation);
  if(old&&(old.loadedRevision!==g.loadedRevision||BigInt(old.committed)>BigInt(g.committed)||BigInt(old.evictedThrough)>BigInt(g.evictedThrough)))return;
  this.#generations.set(g.generation,frozen(g));
  while(this.#generations.size>128)this.#generations.delete(this.#generations.keys().next().value!);
  if(publish)this.#set({generations:[...this.#generations.values()]});
 }
 applySnapshot(s:Snapshot):void {
  if(s.status.session!==this.#state.session)return;
  this.#status(s.status,BigInt(s.statusRevision));
  if(BigInt(s.statusRevision)===this.#state.statusRevision)this.#set({capabilities:s.capabilities});
  if(BigInt(s.historyRevision)>=this.#state.historyRevision){
   for(const g of s.generations)this.#generation(g,false);
   this.#set({generations:[...this.#generations.values()],historyRevision:BigInt(s.historyRevision),producerOrder:BigInt(s.producerOrder),committedOrder:BigInt(s.committedOrder),expiredThrough:BigInt(s.expiredThrough)});
  }
  if(s.historyFault)this.error('History: '+s.historyFault);
 }
 connect(h:Hello):void {
  const same=this.#state.session===h.snapshot.status.session;
  if(!same){this.#records.clear();this.#generations.clear();this.#cacheBytes=0;this.#state=initial();}
  this.#requests.clear();this.#historicalHigh=0n;this.#set({session:h.snapshot.status.session,document:h.document,epoch:0n,connection:'connected',pending:[],cursor:null,coverage:null,historicalCursor:null,artifact:h.artifact?{id:h.artifact.artifact,revision:h.artifact.sourceRevision}:null,loadDispositions:h.loadDispositions,loadJournalExpired:h.loadJournalExpired});this.applySnapshot(h.snapshot);
 }
 #retain(records:readonly ObservationDto[]):void {
  let live=this.#state.live;
  for(const r of records){
   if(r.session!==this.#state.session)throw new Error('Wrong record session');
   const identity=key(r),old=this.#records.get(identity);
   if(old){if(JSON.stringify(old.record)!==JSON.stringify(r))throw new Error('Conflicting record identity');continue;}
   const size=bytes(r);if(size>this.#maxBytes)throw new Error('Record exceeds cache');
   while(this.#records.size>=this.#maxRecords||this.#cacheBytes+size>this.#maxBytes){const first=this.#records.keys().next().value!;this.#cacheBytes-=this.#records.get(first)!.bytes;this.#records.delete(first);}
   const record=frozen(r);this.#records.set(identity,{record,bytes:size});this.#cacheBytes+=size;
   if(record.generation===this.#state.status?.generation&&(!live||BigInt(record.sequence)>BigInt(live.sequence)))live=record;
  }
  this.#set({history:[...this.#records.values()].map(v=>v.record),cacheBytes:this.#cacheBytes,live:live&&this.#records.has(key(live))?live:null});
 }
 output(out:Output):void {
  if(out.kind==='assembled'&&this.#state.status?.state.kind!=='closed')this.#set({artifact:{id:out.value.artifact,revision:out.value.sourceRevision}});
  else if(out.kind==='worker'){
   if(out.value.artifactConsumed&&this.#state.artifact?.id===out.value.artifact)this.#set({artifact:null});
   if(out.value.error)this.error(out.value.error);
  }else if(out.kind==='history'){
   if(out.value.generation)this.#generation(out.value.generation);this.#retain(out.value.records);
  }else if(out.kind==='diagnostic')this.error(`${out.value.line}:${out.value.column} ${out.value.category}: ${out.value.message}`);
 }
 /** Old epoch frames are receipted by transport, without mutating the Store. */
 message(m:Message):boolean {
  if(m.session!==this.#state.session||m.receipt.document!==this.#state.document)return false;
  const p=m.payload;
  if(p.kind==='reply'){
   if(!this.#requests.has(p.value.requestId))return false;const query=this.#requests.get(p.value.requestId);this.#requests.delete(p.value.requestId);
   if(query&&BigInt(p.value.requestId)===this.#historicalHigh&&p.value.outcome.kind==='ok'&&p.value.outcome.value.kind==='history'){
    const out=p.value.outcome.value.value;this.#set({historicalCursor:{requestId:p.value.requestId,...query,next:out.nextCursor,historyRevision:BigInt(out.historyRevision),producerAsOf:out.producerAsOf,gaps:out.gaps}});
   }
   if(p.value.live)this.applySnapshot(p.value.live);else this.error('Authoritative History snapshot unavailable');if(p.value.outcome.kind==='ok')this.output(p.value.outcome.value);else this.error(p.value.outcome.value);return true;
  }
  if(BigInt(m.receipt.epoch)!==this.#state.epoch)return false;
  if(p.kind==='status'){this.#status(p.value.status,BigInt(p.value.statusRevision));if(p.value.error){this.error(p.value.error);this.connection('resyncRequired');}}
  else if(p.kind==='generation'){
   this.#status(p.value.producerAsOf,BigInt(p.value.statusRevision));this.#generation(p.value.generation);
   this.#set({cursor:{generation:p.value.generation.generation,next:p.value.first}});
  }else if(p.kind==='observations'){
   const v=p.value;this.#status(v.producerAsOf,BigInt(v.statusRevision));this.#generation(v.generation);
   let previous:bigint|null=null;
   for(const r of v.records){if(r.session!==m.session||r.generation!==v.generation.generation||(previous!==null&&BigInt(r.sequence)!==previous+1n))throw new Error('Incoherent record prefix');previous=BigInt(r.sequence);}
   this.#retain(v.records);
   const last=v.records.at(-1);if(last)this.#set({cursor:{generation:last.generation,next:(BigInt(last.sequence)+1n).toString() as DecimalString},coverage:{generation:last.generation,through:last.sequence}});
  }else if(p.kind==='streamGap'||p.kind==='streamError'){
   if(p.kind==='streamGap')this.#status(p.value.producerAsOf,BigInt(p.value.statusRevision));
   this.connection('resyncRequired');this.error(p.kind==='streamGap'?p.value.availability.kind:p.value.error);
  }return true;
 }
 control(c:Control):void {
  if(c.session!==this.#state.session||c.receipt.document!==this.#state.document)return;
  this.#status(c.current,BigInt(c.statusRevision));
  if(c.result.kind==='err'){this.error(c.result.value);return;}
  const r=c.result.value;
  if(r.kind==='subscribed'){
   if(BigInt(r.value.epoch)<=this.#state.epoch)return;
   this.#set({epoch:BigInt(r.value.epoch),connection:this.#state.status?.state.kind==='closed'?'closed':'connected'});this.applySnapshot(r.value.cutover);
  }else if(r.kind==='disposed')this.connection('disconnected');
  else if(r.kind==='recoveryScheduled')this.connection('recovering');
  else if(r.kind==='shutdown')this.connection(r.value.drained?'closed':'resyncRequired');
 }
 lookup(session:string,generation:string,sequence:string):ObservationDto|undefined{return this.#records.get(`${session}/${generation}/${sequence}`)?.record;}
}
