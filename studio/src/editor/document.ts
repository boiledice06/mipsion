import type { Action, Output } from '../ipc/protocol';
import type { StoreState } from '../ipc/store';

export const SOURCE_LIMIT = 256 * 1024;
export type Diagnostic = { line: number; column: number; message: string };
export type EditorState = Readonly<{
  source: string; revision: string; assembled: string | null; loaded: string | null;
  busy: boolean; diagnostic: Diagnostic | null; notice: string;
}>;
type Build = { artifact: string; revision: string; source: string; bytes: number };
export interface EditorClient {
  call(action: Action): Promise<Output>;
  store: { snapshot: StoreState; subscribe(fn: (s: StoreState) => void): () => void };
}
/** A single editor document. Build results never own or mutate the loaded machine. */
export class AssemblyDocument {
  #state: EditorState = {source:'# MIPS32 assembly\n.text\nmain:\n    addiu $t0, $zero, 1\n    nop\n',revision:'1',assembled:null,loaded:null,busy:false,diagnostic:null,notice:'Edit source, then Assemble and Load.'};
  #listeners = new Set<(s: EditorState) => void>();
  #build: Build | null = null;
  #loaded: Build | null = null;
  #disposed = false;
  #unsubscribe: () => void;
  constructor(readonly client: EditorClient) {
    this.#unsubscribe = client.store.subscribe(s => {
      if(this.#build && s.artifact?.id !== this.#build.artifact) this.#build = null;
    });
  }
  get snapshot() { return this.#state; }
  subscribe(fn: (s: EditorState) => void) { this.#listeners.add(fn); fn(this.#state); return () => {this.#listeners.delete(fn);}; }
  #set(patch: Partial<EditorState>) {
    if(this.#disposed) return;
    this.#state = Object.freeze({...this.#state,...patch});
    for(const fn of this.#listeners) fn(this.#state);
  }
  edit(source: string): boolean {
    if(new TextEncoder().encode(source).length > SOURCE_LIMIT) {this.#set({notice:'Source exceeds 256 KiB. Change rejected.'}); return false;}
    if(source === this.#state.source) return true;
    const next = BigInt(this.#state.revision)+1n;
    if(next > 18446744073709551615n) return false;
    this.#set({source,revision:next.toString(),diagnostic:null,notice:'Source changed. Assemble before Load.'});
    return true;
  }
  get canLoad() {const b=this.#build;return Boolean(b && b.revision===this.#state.revision && this.client.store.snapshot.artifact?.id===b.artifact && !this.#state.busy);}
  async assemble() {
    if(this.#state.busy || this.#disposed) return;
    const {source,revision}=this.#state, document=this.client.store.snapshot.document;
    this.#set({busy:true,diagnostic:null,notice:'Assembling…'});
    try {
      const out=await this.client.call({kind:'assemble',value:{source,base:0,sourceRevision:revision}});
      if(this.#disposed || revision!==this.#state.revision || document!==this.client.store.snapshot.document) return;
      if(out.kind==='assembled' && out.value.sourceRevision===revision) {
        this.#build={source,revision,artifact:out.value.artifact,bytes:out.value.imageBytes};
        this.#set({assembled:revision,notice:'Assembly succeeded. Load explicitly to replace the machine.'});
      } else if(out.kind==='diagnostic') {
        this.#build=null;
        this.#set({assembled:null,diagnostic:out.value,notice:'Assembly failed. Loaded machine preserved.'});
      } else throw new Error('Unexpected assembly result');
    } catch(e) {if(revision===this.#state.revision)this.#set({notice:String(e),diagnostic:null});}
    finally {this.#set({busy:false});}
  }
  async load() {
    if(!this.canLoad || !this.#build) return;
    const b=this.#build, document=this.client.store.snapshot.document;
    this.#set({busy:true,notice:'Loading…'});
    try {
      const out=await this.client.call({kind:'load',value:{artifact:b.artifact,sourceRevision:b.revision,memorySize:Math.max(1024*1024,Math.ceil(b.bytes/4)*4),entry:0,engine:{kind:'functional'}}});
      if(this.#disposed || document!==this.client.store.snapshot.document) return;
      if(out.kind!=='worker') throw new Error('Unexpected Load result');
      if(out.value.artifactConsumed) this.#build=null;
      if(out.value.error) {this.#set({notice:'Load rejected: '+out.value.error+'. Previous machine preserved.'});return;}
      if(!out.value.status || !out.value.artifactConsumed || out.value.artifact!==b.artifact) throw new Error('Unconfirmed Load result');
      this.#loaded=b;
      this.#set({loaded:b.revision,notice:'Program loaded. Use Run or Step.'});
    } catch(e) {
      // Delivery may have reached admission. Never replay a single-use artifact.
      this.#build=null;
      this.#set({notice:'Load delivery unconfirmed. Assemble again before another Load. '+String(e)});
    } finally {this.#set({busy:false});}
  }
  get hasLoadedSource() {return Boolean(this.#loaded && this.#state.revision===this.#loaded.revision && this.#state.source===this.#loaded.source);}
  matchesLoaded(source: string | null, assembled: string | null) {
    return Boolean(this.#loaded && source===this.#loaded.revision && assembled===this.#loaded.artifact && this.#state.revision===source && this.#state.source===this.#loaded.source);
  }
  dispose() {this.#disposed=true;this.#unsubscribe();this.#listeners.clear();this.#build=null;this.#loaded=null;}
}

/** Core locations use BOM-stripped UTF-8 byte columns; Monaco uses UTF-16. */
export function monacoColumn(source: string, line: number, byteColumn: number): number {
  const text=(source.startsWith('\uFEFF')?source.slice(1):source).split('\n')[Math.max(0,line-1)]?.replace(/\r$/, '') ?? '';
  const target=Math.max(0,byteColumn-1); let bytes=0, units=0;
  for(const char of text) {const width=new TextEncoder().encode(char).length;if(bytes+width>target)break;bytes+=width;units+=char.length;}
  return units+1;
}
