import assert from 'node:assert/strict';
import { test } from 'node:test';
import { AssemblyDocument, monacoColumn, SOURCE_LIMIT } from '../.editor-test/document.js';
function fixture() {
 let resolve, reject, calls=[]; const subscribers=new Set();
 const client={store:{snapshot:{document:'1',artifact:null},subscribe(fn){subscribers.add(fn);fn(this.snapshot);return()=>subscribers.delete(fn);}},call(action){calls.push(action);return new Promise((a,b)=>{resolve=a;reject=b;});}};
 const doc=new AssemblyDocument(client);
 const publish=patch=>{Object.assign(client.store.snapshot,patch);for(const fn of subscribers)fn(client.store.snapshot);};
 const build=async()=>{const p=doc.assemble();publish({artifact:{id:'42'}});resolve({kind:'assembled',value:{artifact:'42',sourceRevision:doc.snapshot.revision,imageBytes:16}});await p;};
 return {doc,client,calls,publish,build,resolve:v=>resolve(v),reject:e=>reject(e),subscribers};
}
test('UTF-8 to UTF-16 handles BOM, CRLF, Korean and supplementary Unicode',()=>{
 assert.equal(monacoColumn('\uFEFF#한😀x\r\n한😀x',1,9),5);
 assert.equal(monacoColumn('\uFEFF#한😀x\r\n한😀x',2,8),4);
 assert.equal(monacoColumn('한😀x',1,5),2); // clamp inside a UTF-8 scalar
 assert.equal(monacoColumn('nop',1,99),4);
});
test('source limit counts UTF-8 bytes and preserves rejected source',()=>{
 const {doc}=fixture();assert.ok(doc.edit('x'.repeat(SOURCE_LIMIT)));const rev=doc.snapshot.revision;
 assert.equal(doc.edit('한'.repeat(100000)),false);assert.equal(doc.snapshot.revision,rev);
 doc.dispose();
});
test('editing during assembly rejects late success and late diagnostic',async()=>{
 const f=fixture();let p=f.doc.assemble();f.doc.edit('nop');f.resolve({kind:'assembled',value:{artifact:'42',sourceRevision:'1',imageBytes:4}});await p;
 assert.equal(f.doc.canLoad,false);assert.equal(f.doc.snapshot.assembled,null);
 p=f.doc.assemble();f.doc.edit('nop\nnop');f.resolve({kind:'diagnostic',value:{line:1,column:1,message:'old'}});await p;
 assert.equal(f.doc.snapshot.diagnostic,null);f.doc.dispose();
});
test('assembly and Load are distinct; success consumes artifact exactly once',async()=>{
 const f=fixture();await f.build();assert.equal(f.calls.length,1);assert.equal(f.calls[0].kind,'assemble');assert.ok(f.doc.canLoad);assert.equal(f.doc.snapshot.loaded,null);
 const p=f.doc.load();f.publish({artifact:null});f.resolve({kind:'worker',value:{status:{loadedRevision:'1'},artifactConsumed:true,artifact:'42',error:null}});await p;
 assert.equal(f.doc.snapshot.loaded,'1');assert.equal(f.doc.canLoad,false);await f.doc.load();assert.equal(f.calls.length,2);
 assert.ok(f.doc.matchesLoaded('1','42'));f.doc.edit('nop');assert.equal(f.doc.matchesLoaded('1','42'),false);f.doc.dispose();
});
test('rejected unconsumed Load remains retryable; consumed rejection preserves prior loaded revision',async()=>{
 const f=fixture();await f.build();let p=f.doc.load();f.resolve({kind:'worker',value:{status:null,artifactConsumed:false,artifact:'42',error:'Busy'}});await p;assert.ok(f.doc.canLoad);
 p=f.doc.load();f.resolve({kind:'worker',value:{status:null,artifactConsumed:true,artifact:'42',error:'InvalidConfiguration'}});await p;assert.equal(f.doc.canLoad,false);assert.equal(f.doc.snapshot.loaded,null);f.doc.dispose();
});
test('unknown Load delivery never replays artifact',async()=>{
 const f=fixture();await f.build();const p=f.doc.load();f.reject(new Error('lost delivery'));await p;
 assert.equal(f.doc.canLoad,false);assert.match(f.doc.snapshot.notice,/unconfirmed/);await f.doc.load();assert.equal(f.calls.length,2);f.doc.dispose();
});
test('document replacement and disposal reject outstanding results and remove subscriptions',async()=>{
 const f=fixture();const p=f.doc.assemble();f.publish({document:'2'});f.resolve({kind:'diagnostic',value:{line:1,column:1,message:'old document'}});await p;assert.equal(f.doc.snapshot.diagnostic,null);
 const q=f.doc.assemble();const before=f.doc.snapshot;f.doc.dispose();f.resolve({kind:'diagnostic',value:{line:1,column:1,message:'disposed'}});await q;assert.equal(f.subscribers.size,0);assert.equal(f.doc.snapshot,before);
});
