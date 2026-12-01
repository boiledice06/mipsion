<script lang="ts">
  import { onMount } from 'svelte';
  import { monaco } from './runtime';
  import editorWorkerUrl from 'monaco-editor/editor/editor.worker.js?worker&url';
  import mirrorWorkerUrl from '../probe/monaco-mirror-worker.ts?worker&url';
  import { studioTheme } from '../design/themes/contracts';
  import type { ThemeName } from '../design/generated/tokens';
  import { monacoColumn, type AssemblyDocument } from './document';
  let { document: doc, theme, visible=true }: {document:AssemblyDocument;theme:ThemeName;visible?:boolean}=$props();
  let host: HTMLDivElement;
  let editor = $state.raw<monaco.editor.IStandaloneCodeEditor>();
  const initialState=()=>doc.snapshot;
  let editorState=$state(initialState());
  let provenance=$state('Source mapping unavailable');
  let workerState=$state('starting');
  let model: monaco.editor.ITextModel | undefined;
  let decorations: monaco.editor.IEditorDecorationsCollection | undefined;
  const column=(line:number,byte:number)=>monacoColumn(doc.snapshot.source,line,byte)+(line===1 && model?.getLineContent(1).startsWith('\uFEFF')?1:0);
  function applyTheme(name:ThemeName) {
    const t=studioTheme(name), color=(s:string)=>s.replace('#','');
    monaco.editor.defineTheme('mipsion-'+name,{base:name==='high-contrast'?'hc-black':'vs-dark',inherit:true,
      rules:[{token:'keyword',foreground:color(t.stage.ex)},{token:'type',foreground:color(t.signal.operandA)},{token:'variable',foreground:color(t.signal.operandB)},{token:'comment',foreground:color(t.provenance.unavailable.color)},{token:'number',foreground:color(t.stage.wb)},{token:'tag',foreground:color(t.signal.result)}],
      colors:{'editor.background':t.surface,'editor.foreground':t.text,'editorCursor.foreground':t.focus,'editorLineNumber.foreground':t.provenance.unavailable.color,'editorError.foreground':t.signal.exception,'editor.selectionBackground':t.focus+'40','editor.lineHighlightBorder':t.focus}});
    monaco.editor.setTheme('mipsion-'+name);
  }
  $effect(()=>{const name=theme;if(editor)applyTheme(name);});
  $effect(()=>{if(visible && editor)requestAnimationFrame(()=>editor?.layout());});
  onMount(()=>{
    let disposed=false, syncing=false, mappingBusy=false, requested='';
    const workers=new Set<Worker>(), previous=globalThis.MonacoEnvironment;
    const worker=(url:string,name:string)=>{const w=new Worker(new URL(url,window.location.href),{type:'module',name});workers.add(w);w.addEventListener('error',()=>{if(!disposed)workerState='failed';});return w;};
    globalThis.MonacoEnvironment={getWorker:(_,label)=>worker(editorWorkerUrl,label)};
    const syntax=monaco.languages.setMonarchTokensProvider('mips',{tokenizer:{root:[[/#.*/, 'comment'],[/"([^"\\]|\\.)*"/, 'string'],[/[a-zA-Z_.$][\w.$]*(?=\s*:)/,'tag'],[/\.[a-zA-Z][\w.]*/,'type'],[/\$[a-zA-Z0-9]+/,'variable'],[/\b(?:0x[\da-fA-F]+|\d+)\b/,'number'],[/\b[a-zA-Z][\w.]*\b/,'keyword']]}});
    const config=monaco.languages.setLanguageConfiguration('mips',{comments:{lineComment:'#'},brackets:[['(',')']],autoClosingPairs:[{open:'(',close:')'},{open:'"',close:'"'}]});
    model=monaco.editor.createModel(doc.snapshot.source,'mips',monaco.Uri.parse('inmemory://mipsion/workspace.s'));
    editor=monaco.editor.create(host,{model,ariaLabel:'MIPS assembly source',automaticLayout:true,minimap:{enabled:false},fontFamily:'JetBrains Mono, monospace',fontSize:13,scrollBeyondLastLine:false,tabSize:4,detectIndentation:false});
    applyTheme(theme); decorations=editor.createDecorationsCollection();
    const mirror=monaco.editor.createWebWorker<{readModel(uri:string):string|null}>({worker:worker(mirrorWorkerUrl,'mipsion-source-mirror')});
    void mirror.withSyncedResources([model.uri]).then(p=>p.readModel(model!.uri.toString())).then(text=>{if(!disposed)workerState=text===doc.snapshot.source?'ready':'mismatch';}).catch(()=>{if(!disposed)workerState='failed';});
    const change=model.onDidChangeContent(()=>{if(syncing)return;const value=model!.getValue(undefined,true);if(!doc.edit(value)){syncing=true;editor!.trigger('limit','undo',null);syncing=false;}decorations?.clear();});
    const unsubscribe=doc.subscribe(s=>{
      editorState=s;
      if(model && model.getValue(undefined,true)!==s.source){syncing=true;model.setEOL(s.source.includes('\r\n')?monaco.editor.EndOfLineSequence.CRLF:monaco.editor.EndOfLineSequence.LF);model.pushEditOperations([],[{range:model.getFullModelRange(),text:s.source}],()=>null);syncing=false;const canonical=model.getValue(undefined,true);if(canonical!==s.source)doc.edit(canonical);}
      monaco.editor.setModelMarkers(model!,'assembler',s.diagnostic?[{severity:monaco.MarkerSeverity.Error,message:s.diagnostic.message,startLineNumber:Math.max(1,s.diagnostic.line),startColumn:column(s.diagnostic.line,s.diagnostic.column),endLineNumber:Math.max(1,s.diagnostic.line),endColumn:column(s.diagnostic.line,s.diagnostic.column)+1}]:[]);
      decorations?.clear(); provenance='Loaded source unavailable until revision and instruction mapping are verified'; requested='';
    });
    const sessionUnsubscribe=doc.client.store.subscribe(s=>{
      if(!doc.hasLoadedSource){decorations?.clear();provenance='Loaded source unavailable or edited revision differs';return;}
      const live=s.live;
      if(!live || live.generation!==s.status?.generation || !s.status?.engine){decorations?.clear();provenance='Source mapping unavailable';return;}
      const body=live.body;
      const instruction=body.kind==='functional' ? (body.value.instruction===null?null:{pc:body.value.pc,word:body.value.instruction}) : (()=>{const i=body.value.executed?.instruction;return i?.word.kind==='ok'?{pc:i.physicalAddress??i.pc,word:i.word.value}:null;})();
      if(!instruction){decorations?.clear();provenance='No mapped instruction in this observation';return;}
      const key=[s.session,s.status.loadedRevision,live.generation,live.sequence,doc.snapshot.revision].join('/');
      if(mappingBusy || key===requested)return;
      decorations?.clear();provenance='Source mapping pending';mappingBusy=true;requested=key;
      const generation=live.generation, revision=s.status.loadedRevision, sourceRevision=doc.snapshot.revision;
      void doc.client.call({kind:'sourceMapping',value:{loadedRevision:revision,address:instruction.pc,word:instruction.word}}).then(out=>{
        const current=doc.client.store.snapshot;
        if(disposed || out.kind!=='sourceMapping' || current.status?.generation!==generation || current.status.loadedRevision!==revision || doc.snapshot.revision!==sourceRevision || current.live?.sequence!==live.sequence)return;
        const m=out.value;
        if(m.status.loadedRevision!==revision || !m.span || !doc.matchesLoaded(m.source,m.assembled)){decorations?.clear();provenance='Loaded source unavailable or edited revision differs';return;}
        const [line,column,endLine,endColumn]=m.span;
        decorations?.set([{range:new monaco.Range(line,monacoColumn(doc.snapshot.source,line,column)+(line===1 && model?.getLineContent(1).startsWith('\uFEFF')?1:0),endLine,monacoColumn(doc.snapshot.source,endLine,endColumn)+(endLine===1 && model?.getLineContent(1).startsWith('\uFEFF')?1:0)),options:{className:'loaded-instruction',isWholeLine:false,hoverMessage:{value:'Loaded instruction · expansion '+(m.expansionIndex+1)+'/'+m.expansionCount}}}]);
        provenance='Loaded instruction · expansion '+(m.expansionIndex+1)+'/'+m.expansionCount;
      }).catch(()=>{if(!disposed){decorations?.clear();provenance='Source mapping unavailable';}}).finally(()=>{mappingBusy=false;});
    });
    return()=>{disposed=true;sessionUnsubscribe();unsubscribe();change.dispose();decorations?.clear();editor?.dispose();editor=undefined;model?.dispose();model=undefined;mirror.dispose();config.dispose();syntax.dispose();for(const w of workers)w.terminate();workers.clear();globalThis.MonacoEnvironment=previous;};
  });
</script>

<div class="assembly-editor" data-worker={workerState}>
  <p class="caption" aria-live="polite">Source r{editorState.revision} · Assembled {editorState.assembled?'r'+editorState.assembled:'—'} · Loaded {editorState.loaded?'r'+editorState.loaded:'—'}</p>
  <div class="editor-host" bind:this={host}></div>
  <p class="caption" role="status">{editorState.notice}</p>
  <p class="caption" data-provenance>{provenance}</p>
</div>
<style>
  .assembly-editor{display:flex;flex-direction:column;min-height:300px;height:100%;gap:8px}
  .editor-host{flex:1;min-height:240px;width:100%}
  p{margin:0;overflow-wrap:anywhere}
  :global(.loaded-instruction){outline:1px solid var(--semantic-focus);background:color-mix(in srgb, var(--semantic-focus) 20%, transparent)}
</style>
