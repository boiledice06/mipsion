import definitions from './observations-schema.json';
import type { AvailabilityDto, CapabilitiesDto, DecimalString, GapDto, GenerationDto, IdentityDto, InspectionDto, MetricsDto, ObservationDto, StatusDto } from './observations-generated';
export * from './observations-generated';
export type Receipt = Readonly<{token:DecimalString;document:DecimalString;epoch:DecimalString;sequence:DecimalString;bytes:number}>;
export type Snapshot = Readonly<{statusRevision:DecimalString;status:StatusDto;capabilities:CapabilitiesDto|null;historyRevision:DecimalString;committedOrder:DecimalString;producerOrder:DecimalString;expiredThrough:DecimalString;bounds:readonly [IdentityDto,IdentityDto]|null;generations:readonly GenerationDto[];historyFault:string|null}>;
export type Result<T> = {readonly kind:'ok';readonly value:T}|{readonly kind:'err';readonly value:string};
export type Output = {readonly kind:'snapshot'|'cancelled'}|{readonly kind:'capabilities';readonly value:{status:StatusDto;capabilities:CapabilitiesDto|null}}
 |{readonly kind:'assembled';readonly value:{artifact:DecimalString;sourceRevision:DecimalString;imageBytes:number;invalidatedArtifact:DecimalString|null}}
 |{readonly kind:'worker';readonly value:{commandId:DecimalString;status:StatusDto|null;error:string|null;artifactConsumed:boolean;artifact:DecimalString|null;inspection:InspectionDto|null}}
 |{readonly kind:'history';readonly value:{generation:GenerationDto|null;records:readonly ObservationDto[];gaps:readonly GapDto[];nextCursor:DecimalString|null;historyRevision:DecimalString;producerAsOf:StatusDto}}
 |{readonly kind:'bounds';readonly value:Snapshot['bounds']}
 |{readonly kind:'generation';readonly value:{availability:AvailabilityDto;generation:GenerationDto|null}}
 |{readonly kind:'metrics';readonly value:{delivery:Readonly<Record<string,number|string>>;history:MetricsDto}}
 |{readonly kind:'sourceMapping';readonly value:{status:StatusDto;source:DecimalString|null;assembled:DecimalString|null;span:readonly number[]|null;expansionIndex:number;expansionCount:number}}
 |{readonly kind:'diagnostic';readonly value:{line:number;column:number;category:string;message:string;messageTruncated:boolean}};
export type Payload = {readonly kind:'reply';readonly value:{requestId:DecimalString;live:Snapshot|null;outcome:Result<Output>}}
 |{readonly kind:'observations';readonly value:{statusRevision:DecimalString;producerAsOf:StatusDto;historyRevision:DecimalString;generation:GenerationDto;records:readonly ObservationDto[]}}
 |{readonly kind:'generation';readonly value:{first:DecimalString;statusRevision:DecimalString;producerAsOf:StatusDto;historyRevision:DecimalString;generation:GenerationDto}}
 |{readonly kind:'streamGap';readonly value:{availability:AvailabilityDto;requested:IdentityDto;statusRevision:DecimalString;producerAsOf:StatusDto}}
 |{readonly kind:'streamError';readonly value:{error:string;requested:IdentityDto}}
 |{readonly kind:'status';readonly value:{error:string|null;statusRevision:DecimalString;status:StatusDto}};
export type Message = Readonly<{schemaVersion:1;session:DecimalString;receipt:Receipt;payload:Payload}>;
export type ControlResult = {readonly kind:'ack';readonly value:{released:number}}|{readonly kind:'paused'|'disposed'|'recoveryScheduled'|'historyRecovered'}
 |{readonly kind:'subscribed';readonly value:{epoch:DecimalString;cutover:Snapshot}}
 |{readonly kind:'shutdown';readonly value:{drained:boolean;pending:number;queued:number;markers:number;fault:string|null;workerError:string|null}};
export type Control = Readonly<{schemaVersion:1;session:DecimalString;receipt:Receipt;statusRevision:DecimalString;current:StatusDto;stopped:StatusDto|null;result:Result<ControlResult>;delivery:Readonly<Record<string,number|string>>}>;
export type LoadDisposition=Readonly<{document:DecimalString;requestId:DecimalString;artifact:DecimalString;consumed:boolean}>;
export type Hello = Readonly<{schemaVersion:1;document:DecimalString;snapshot:Snapshot;limits:{batchRecords:number;batchBytes:number;frames:number;replies:number;sourceBytes:number;cacheBytes:number;cacheRecords:number};receipt:Receipt;artifact:{artifact:DecimalString;sourceRevision:DecimalString}|null;loadDispositions:readonly LoadDisposition[];loadJournalExpired:boolean}>;
export type Failure = Readonly<{schemaVersion:1;session:DecimalString;receipt:Receipt;error:string;artifactConsumed:false}>;
export type Cache = {capacity:number;lineSize:number;ways:number};
export type Engine = {kind:'functional'}|{kind:'pipeline';value:{forwarding:boolean;caches:{instruction:Cache;data:Cache;missLatency:number}|null}};
export type Action = {kind:'snapshot'|'capabilities'|'cycleStep'|'reset'|'bounds'|'cancelAssembly'|'metrics'}
 |{kind:'sourceMapping';value:{loadedRevision:string;address:number;word:number}}
 |{kind:'assemble';value:{source:string;base:number;sourceRevision:string}}
 |{kind:'load';value:{artifact:string;sourceRevision:string;memorySize:number;entry:number;engine:Engine}}
 |{kind:'run';value:{boundaries:string}}|{kind:'instructionStep';value:{budget:string}}
 |{kind:'setBreakpoints';value:{addresses:readonly number[]}}|{kind:'inspect';value:{address:number;length:number}}
 |{kind:'history';value:{generation:string;first:string;last:string|null;limit:number}}|{kind:'generation';value:{generation:string}};
export type Priority = {kind:'pause'|'shutdown'|'dispose'|'recoverHistory'|'recoverView'|'close'}|{kind:'subscribe'|'resync';value:{generation:string;first:string}};

type Schema = {type:string;[key:string]:unknown};
const ref=(name:string):Schema=>({type:'ref',name});
const obj=(fields:Record<string,Schema>):Schema=>({type:'object',fields});
const integer:Schema={type:'integer',max:4294967295}, decimal:Schema={type:'decimal'}, boolean:Schema={type:'boolean'};
const string=(max=4096):Schema=>({type:'string',max});
const optional=(item:Schema):Schema=>({type:'optional',item});
const array=(item:Schema,max:number):Schema=>({type:'array',item,max});
const variant=(variants:Record<string,Schema|null>):Schema=>({type:'variant',variants});
const constant=(value:unknown):Schema=>({type:'constant',value});
const errors=['busy','closed','staleSession','staleDocument','staleGeneration','staleArtifact','duplicateRequest','requestExpired','invalidSchema','invalidValue','resourceLimit','allocation','counterExhausted','invalidAck','outOfOrderAck','singleRecordTooLarge','recoveryRequired','recoveryUnverified','cancelled','backendFailure','incompleteDrain','noProgram'];
const error:Schema={type:'choice',values:errors};
const result=(ok:Schema):Schema=>variant({ok,err:error});
const bounds=optional({type:'tuple',items:[ref('IdentityDto'),ref('IdentityDto')]});
const receipt=obj({token:decimal,document:decimal,epoch:decimal,sequence:decimal,bytes:integer});
const snapshot=obj({capabilities:optional(ref('CapabilitiesDto')),statusRevision:decimal,status:ref('StatusDto'),historyRevision:decimal,committedOrder:decimal,producerOrder:decimal,expiredThrough:decimal,bounds,generations:array(ref('GenerationDto'),128),historyFault:optional(string())});
const generation=ref('GenerationDto'),status=ref('StatusDto');
const metrics=obj({...Object.fromEntries(['frames','replies','controls','retired','quarantined','reservedBytes','highWaterBytes','highWaterFrames','highWaterReplies','publishing'].map(k=>[k,integer])),...Object.fromEntries(['acknowledgedDocument','acknowledgedEpoch','acknowledgedGeneration','acknowledgedSequence'].map(k=>[k,decimal]))});
const output=variant({sourceMapping:obj({status,source:optional(decimal),assembled:optional(decimal),span:optional({type:'tuple',items:[integer,integer,integer,integer]}),expansionIndex:integer,expansionCount:integer}),snapshot:null,capabilities:obj({status:ref('StatusDto'),capabilities:optional(ref('CapabilitiesDto'))}),assembled:obj({artifact:decimal,sourceRevision:decimal,imageBytes:integer,invalidatedArtifact:optional(decimal)}),worker:obj({commandId:decimal,status:optional(status),error:optional(string()),artifactConsumed:boolean,artifact:optional(decimal),inspection:optional(ref('InspectionDto'))}),history:obj({generation:optional(generation),records:array(ref('ObservationDto'),64),gaps:array(ref('GapDto'),8),nextCursor:optional(decimal),historyRevision:decimal,producerAsOf:status}),bounds,generation:obj({availability:ref('AvailabilityDto'),generation:optional(generation)}),cancelled:null,metrics:obj({delivery:metrics,history:ref('MetricsDto')}),diagnostic:obj({line:integer,column:integer,category:string(256),message:string(),messageTruncated:boolean})});
const payload=variant({reply:obj({requestId:decimal,live:optional(snapshot),outcome:result(output)}),observations:obj({statusRevision:decimal,producerAsOf:status,historyRevision:decimal,generation,records:array(ref('ObservationDto'),64)}),generation:obj({first:decimal,statusRevision:decimal,producerAsOf:status,historyRevision:decimal,generation}),streamGap:obj({availability:ref('AvailabilityDto'),requested:ref('IdentityDto'),statusRevision:decimal,producerAsOf:status}),streamError:obj({error,requested:ref('IdentityDto')}),status:obj({error:optional(error),statusRevision:decimal,status})});
const controlResult=variant({ack:obj({released:integer}),paused:null,disposed:null,recoveryScheduled:null,historyRecovered:null,subscribed:obj({epoch:decimal,cutover:snapshot}),shutdown:obj({drained:boolean,pending:integer,queued:integer,markers:integer,fault:optional(string()),workerError:optional(string())})});
const cache=obj({capacity:integer,lineSize:integer,ways:integer});
const engine=variant({functional:null,pipeline:obj({forwarding:boolean,caches:optional(obj({instruction:cache,data:cache,missLatency:integer}))})});
const action=variant({sourceMapping:obj({loadedRevision:decimal,address:integer,word:integer}),snapshot:null,capabilities:null,cycleStep:null,reset:null,bounds:null,cancelAssembly:null,metrics:null,assemble:obj({source:string(256*1024),base:integer,sourceRevision:decimal}),load:obj({artifact:decimal,sourceRevision:decimal,memorySize:integer,entry:integer,engine}),run:obj({boundaries:decimal}),instructionStep:obj({budget:decimal}),setBreakpoints:obj({addresses:array(integer,256)}),inspect:obj({address:integer,length:integer}),history:obj({generation:decimal,first:decimal,last:optional(decimal),limit:integer}),generation:obj({generation:decimal})});
const priority=variant({pause:null,shutdown:null,dispose:null,recoverHistory:null,recoverView:null,close:null,subscribe:obj({generation:decimal,first:decimal}),resync:obj({generation:decimal,first:decimal})});
const common={schemaVersion:constant(1),session:decimal,document:decimal,requestId:decimal};
const schemas:Record<string,Schema>={...definitions,receipt,snapshot,output,
 failure:obj({schemaVersion:constant(1),session:decimal,receipt,error,artifactConsumed:constant(false)}),
 message:obj({schemaVersion:constant(1),session:decimal,receipt,payload}),
 control:obj({schemaVersion:constant(1),session:decimal,receipt,statusRevision:decimal,current:status,stopped:optional(status),result:result(controlResult),delivery:metrics}),
 hello:obj({schemaVersion:constant(1),document:decimal,snapshot,limits:obj({batchRecords:constant(64),batchBytes:constant(262144),frames:constant(4),replies:constant(16),sourceBytes:constant(262144),cacheBytes:constant(33554432),cacheRecords:constant(8192)}),receipt,artifact:optional(obj({artifact:decimal,sourceRevision:decimal})),loadDispositions:array(obj({document:decimal,requestId:decimal,artifact:decimal,consumed:boolean}),16),loadJournalExpired:boolean}),
 request:obj({...common,expectedGeneration:decimal,action}),priority:obj({...common,action:priority}),
 ack:obj({schemaVersion:constant(1),session:decimal,document:decimal,previous:optional(receipt),receipts:array(receipt,20)})};
const encoder=new TextEncoder();
export const bytes=(value:unknown)=>encoder.encode(JSON.stringify(value)).length;
export function decimalString(value:string):DecimalString {
 if (!/^(0|[1-9][0-9]{0,19})$/.test(value)||BigInt(value)>18446744073709551615n) throw new Error('Invalid u64');
 return value as DecimalString;
}
export function validate<T>(name:string,value:unknown,limit=262144):T {
 let nodes=0;
 const visit=(s:Schema,v:unknown,depth:number):void=>{
  if (++nodes>131072||depth>48) throw new Error('Schema resource limit');
  const fail=()=>{throw new Error('Invalid '+name+' '+s.type);};
  switch(s.type) {
   case 'ref':return visit(schemas[s.name as string]??fail(),v,depth+1);
   case 'constant':if(v!==s.value) fail();return;
   case 'choice':if(!(s.values as unknown[]).includes(v)) fail();return;
   case 'decimal':if(typeof v!=='string') fail();decimalString(v as string);return;
   case 'integer':if(typeof v!=='number'||!Number.isSafeInteger(v)||v<0||v>(s.max as number)) fail();return;
   case 'boolean':if(typeof v!=='boolean') fail();return;
   case 'string':if(typeof v!=='string'||v.length>(s.max as number)||encoder.encode(v).length>(s.max as number)) fail();return;
   case 'optional':if(v!==null) visit(s.item as Schema,v,depth+1);return;
   case 'array':if(!Array.isArray(v)||(s.length!==undefined?v.length!==s.length:v.length>(s.max as number))) fail();for(const x of v as unknown[])visit(s.item as Schema,x,depth+1);return;
   case 'tuple':if(!Array.isArray(v)||v.length!==(s.items as Schema[]).length)fail();(s.items as Schema[]).forEach((item,i)=>visit(item,(v as unknown[])[i],depth+1));return;
   case 'object':{
    if(!v||typeof v!=='object'||Array.isArray(v)||Object.getPrototypeOf(v)!==Object.prototype)fail();
    const fields=s.fields as Record<string,Schema>,o=v as Record<string,unknown>;
    if(Object.keys(o).length!==Object.keys(fields).length||Object.keys(o).some(k=>!Object.hasOwn(fields,k)))fail();
    for(const [k,item] of Object.entries(fields)){if(!Object.hasOwn(o,k))fail();visit(item,o[k],depth+1);}return;
   }
   case 'variant':{
    if(!v||typeof v!=='object'||Array.isArray(v))fail();const o=v as Record<string,unknown>,variants=s.variants as Record<string,Schema|null>;
    if(typeof o.kind!=='string'||!Object.hasOwn(variants,o.kind))fail();const inner=variants[o.kind as string];
    if(Object.keys(o).length!==(inner===null?1:2)||Object.keys(o).some(k=>k!=='kind'&&k!=='value'))fail();
    if(inner!==null)visit(inner,o.value,depth+1);return;
   }
   default:fail();
  }
 };
 const schema=schemas[name];if(!schema)throw new Error('Unknown schema');visit(schema,value,0);
 if(bytes(value)>limit)throw new Error('JSON resource limit');return value as T;
}
export function readMessage(value:unknown):Message {
 const m=validate<Message>('message',value);if(bytes(m)!==m.receipt.bytes)throw new Error('Receipt byte mismatch');
 if(m.payload.kind==='observations'){
  const p=m.payload.value;if(p.generation.session!==m.session||BigInt(p.generation.generation)>BigInt(p.producerAsOf.generation))throw new Error('Incoherent generation watermark');
  for(const r of p.records)if(r.session!==m.session||r.generation!==p.generation.generation||r.body.kind!==p.generation.engine.kind)throw new Error('Incoherent observation identity or engine');
 }
 return m;
}
export function readControl(value:unknown):Control {const c=validate<Control>('control',value,8192);if(bytes(c)!==c.receipt.bytes)throw new Error('Control receipt mismatch');return c;}
export function readHello(value:unknown):Hello {const h=validate<Hello>('hello',value,8192);if(bytes(h)!==h.receipt.bytes)throw new Error('Hello receipt mismatch');return h;}
export function readFailure(value:unknown):Failure {const f=validate<Failure>('failure',value,8192);if(bytes(f)!==f.receipt.bytes)throw new Error('Failure receipt mismatch');return f;}
