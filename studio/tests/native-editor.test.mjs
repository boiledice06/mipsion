import assert from 'node:assert/strict';
import {mkdir,readFile,writeFile} from 'node:fs/promises';
import path from 'node:path';
import {test} from 'node:test';
import {openWebView2} from './webview2.mjs';
import {openWebDriver,until} from './webdriver.mjs';

const artifacts=path.resolve(process.env.MIPSION_PROBE_ARTIFACTS??'editor-artifacts');
test('Batch 85 packaged Monaco edit, assemble, load, execution and navigation', {timeout:180000}, async()=>{
 assert.ok(process.env.MIPSION_PROBE_BINARY);assert.ok(process.env.MIPSION_PROBE_NETWORK_MODE);
 await mkdir(artifacts,{recursive:true});
 const manifest=JSON.parse(await readFile('dist/.vite/manifest.json','utf8'));
 const browser=process.platform==='win32'?await openWebView2(path.resolve(process.env.MIPSION_PROBE_BINARY),artifacts,until):await openWebDriver(path.resolve(process.env.MIPSION_PROBE_BINARY),artifacts);
 const execute=(script,args=[])=>browser.execute(script,args);
 async function action(script){await execute(`window.qaDone=false;window.qaError=null;Promise.resolve().then(async()=>{${script}}).then(v=>{window.qaValue=v??null;window.qaDone=true;},e=>{window.qaError=String(e?.stack??e);window.qaDone=true;});`);await until(()=>execute('return window.qaDone;'),Boolean,30000);assert.equal(await execute('return window.qaError;'),null);return execute('return window.qaValue;');}
 const button=name=>execute(`const b=[...document.querySelectorAll('.execution-commands button')].find(b=>b.textContent.trim()===arguments[0]);if(!b||b.disabled)throw new Error('Disabled '+arguments[0]);b.click();`,[name]);
 const idle=()=>until(()=>execute('return window.qaStudio.store.snapshot.pending.length===0;'),Boolean,15000);
 const editorState=()=>execute(`const m=qaMonaco.editor.getModels()[0],e=qaMonaco.editor.getEditors()[0];return {text:m.getValue(undefined,true),version:m.getAlternativeVersionId(),selection:e.getSelection(),models:qaMonaco.editor.getModels().length,worker:document.querySelector('.assembly-editor').dataset.worker,status:qaStudio.store.snapshot.status,notice:document.querySelector('.assembly-editor').textContent,markers:qaMonaco.editor.getModelMarkers({owner:'assembler'}),decorations:m.getAllDecorations().filter(d=>d.options.className==='loaded-instruction').length};`);
 try {
  await action(`window.qaStudio=(await import('/${manifest['src/ipc/client.ts'].file}')).studio;await qaStudio.start();window.qaMonaco=(await import('/${manifest['src/editor/runtime.ts'].file}')).monaco;`);
  await until(()=>execute(`return document.querySelector('.assembly-editor')?.dataset.worker;`),v=>v==='ready',15000);
  const initial=await editorState();assert.equal(initial.status.engine,null);assert.equal(initial.models,1);
  const source='\uFEFF# 한😀 Unicode and CRLF\r\n.text\r\nmain: li $t0, 0x12345678 # pseudo\r\nloop: addiu $t1,$t1,1\r\nb loop\r\nnop\r\n';
  await execute(`const m=qaMonaco.editor.getModels()[0];m.pushEditOperations([],[{range:m.getFullModelRange(),text:arguments[0]}],()=>null);qaMonaco.editor.getEditors()[0].setSelection(new qaMonaco.Selection(4,2,4,6));`,[source]);
  const edited=await editorState();assert.match(edited.text,/12345678/);assert.equal(edited.status.engine,null);
  await execute(`document.querySelector('.activity-item:nth-child(2) button').click();`);
  await execute(`document.querySelector('.activity-item:nth-child(1) button').click();`);
  const returned=await editorState();assert.equal(returned.text,edited.text);assert.equal(returned.version,edited.version);assert.deepEqual(returned.selection,edited.selection);assert.equal(returned.models,1);
  await execute(`qaMonaco.editor.getModels()[0].undo();`);assert.doesNotMatch((await editorState()).text,/12345678/);
  await execute(`qaMonaco.editor.getModels()[0].redo();`);assert.equal((await editorState()).text,edited.text);
  await button('Assemble');await idle();assert.equal((await editorState()).status.engine,null);
  await button('Load');await idle();const loaded=await editorState();assert.equal(loaded.status.state.kind,'ready');assert.equal(loaded.status.engine.kind,'functional');
  await button('Instruction Step');await idle();await until(editorState,s=>s.decorations===1,10000);
  const mapped=await editorState();assert.match(mapped.notice,/expansion 1\/2/);
  await writeFile(path.join(artifacts,'loaded-source-mapping.png'),Buffer.from(await browser.screenshot(),'base64'));
  await button('Instruction Step');await idle();await until(editorState,s=>/expansion 2\/2/.test(s.notice),10000);
  const identity=mapped.status.loadedRevision;
  await execute(`const m=qaMonaco.editor.getModels()[0];m.pushEditOperations([],[{range:m.getFullModelRange(),text:'invalid_opcode $t0'}],()=>null);`);
  assert.equal((await editorState()).decorations,0);await button('Assemble');await idle();
  const failed=await editorState();assert.equal(failed.status.loadedRevision,identity);assert.equal(failed.markers.length,1);
  await button('Run');await idle();
  // A finite UI Run may reach its budget before automation's next round trip.
  // Fence that run, then test the Pause button against a pending long request.
  await action(`return qaStudio.priority({kind:'pause'});`);
  if(await execute(`return qaStudio.store.snapshot.connection==='resyncRequired';`)) {
    await execute(`[...document.querySelectorAll('button')].find(b=>b.textContent.trim()==='Recover connection').click();`);
    await until(()=>execute(`return qaStudio.store.snapshot.connection;`),v=>v==='connected',10000);
  }
  await action(`return qaStudio.call({kind:'run',value:{boundaries:'100000000'}});`);
  await until(editorState,s=>s.status.state.kind==='running',10000);await button('Pause');await idle();
  assert.equal((await editorState()).status.stop.kind,'userPause');
  if(await execute(`return qaStudio.store.snapshot.connection==='resyncRequired';`)) {
    await execute(`[...document.querySelectorAll('button')].find(b=>b.textContent.trim()==='Recover connection').click();`);
    await until(()=>execute(`return qaStudio.store.snapshot.connection;`),v=>v==='connected',10000);
  }
  await button('Reset');await idle();assert.notEqual((await editorState()).status.state.kind,'running');
  for(const name of ['glass-dark','solid-dark','high-contrast']){
   await execute(`document.querySelector('.activity-item:nth-child(6) button').click();`);
   await until(()=>execute(`return [...document.querySelectorAll('button')].some(b=>b.textContent.trim()==='Appearance');`),Boolean,5000);
   await execute(`[...document.querySelectorAll('button')].find(b=>b.textContent.trim()==='Appearance').click();`);
   await until(()=>execute(`return Boolean(document.querySelector('select[aria-label=Theme]'));`),Boolean,5000);
   await execute(`const select=document.querySelector('select');select.value=arguments[0];select.dispatchEvent(new Event('change',{bubbles:true}));`,[name]);
   await execute(`document.querySelector('.activity-item:nth-child(1) button').click();`);
   await writeFile(path.join(artifacts,name+'.png'),Buffer.from(await browser.screenshot(),'base64'));
  }
  await writeFile(path.join(artifacts,'results.json'),JSON.stringify({runtime:browser.info,networkMode:process.env.MIPSION_PROBE_NETWORK_MODE,initial,edited,returned,loaded,mapped,failed,final:await editorState()},null,2));
  await browser.gracefulClose();
 } catch(error) {await writeFile(path.join(artifacts,'failure.json'),JSON.stringify({error:String(error),state:await editorState().catch(()=>null),buttons:await execute(`return [...document.querySelectorAll('.execution-commands button')].map(b=>[b.textContent,b.disabled]);`),store:await execute(`return {artifact:qaStudio.store.snapshot.artifact,errors:qaStudio.store.snapshot.errors,pending:qaStudio.store.snapshot.pending};`)},null,2));await writeFile(path.join(artifacts,'failure.png'),Buffer.from(await browser.screenshot(),'base64'));throw error;} finally {await browser.close();}
});
