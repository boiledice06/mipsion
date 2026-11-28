import * as monaco from 'monaco-editor/editor/editor.api.js';
import editorWorkerUrl from 'monaco-editor/editor/editor.worker.js?worker&url';
import mirrorWorkerUrl from './monaco-mirror-worker.ts?worker&url';

export async function mountMonaco(host: HTMLElement) {
  const fixture = '{"batch79TechnicalFixture": true}';
  const surface = document.createElement('div');
  surface.className = 'editor-surface';
  host.replaceChildren(surface);

  const workers = new Set<Worker>();
  const workerUrls = new Set<string>();
  const violations: string[] = [];
  let workerMessages = 0;
  let model: monaco.editor.ITextModel | undefined;
  let editor: monaco.editor.IStandaloneCodeEditor | undefined;
  let mirror: monaco.editor.MonacoWebWorker<{ readModel(uri: string): string | null }> | undefined;
  let rejectWorker: (error: Error) => void = () => {};
  let timer: number | undefined;

  const previousEnvironment = globalThis.MonacoEnvironment;
  const workerFailure = new Promise<never>((_, reject) => { rejectWorker = reject; });
  const countMessage = () => { workerMessages += 1; };
  const reportWorkerError = (event: ErrorEvent) => {
    rejectWorker(new Error(`Monaco worker failed to load or run: ${event.message || 'worker error'}`));
  };
  const recordViolation = (event: SecurityPolicyViolationEvent) => {
    violations.push(`${event.effectiveDirective} ${event.blockedURI}`);
  };

  function newWorker(source: string, name: string) {
    const url = new URL(source, window.location.href);
    const worker = new Worker(url, { type: 'module', name });
    workers.add(worker);
    workerUrls.add(url.href);
    worker.addEventListener('message', countMessage);
    worker.addEventListener('error', reportWorkerError);
    return worker;
  }

  function dispose() {
    const previousMessages = workerMessages;
    editor?.dispose();
    model?.dispose();
    mirror?.dispose();
    const workersStarted = workers.size;
    for (const worker of workers) {
      worker.removeEventListener('message', countMessage);
      worker.removeEventListener('error', reportWorkerError);
      worker.dispatchEvent(new MessageEvent('message'));
      worker.terminate();
    }
    workers.clear();
    document.removeEventListener('securitypolicyviolation', recordViolation);
    globalThis.MonacoEnvironment = previousEnvironment;
    window.clearTimeout(timer);
    surface.remove();
    return {
      workersStarted,
      workersTerminated: workersStarted - workers.size,
      modelsRemaining: monaco.editor.getModels().length,
      listenersRemaining: workerMessages - previousMessages,
    };
  }

  try {
    document.addEventListener('securitypolicyviolation', recordViolation);
    globalThis.MonacoEnvironment = { getWorker: (_moduleId, label) => newWorker(editorWorkerUrl, label) };
    const actualModel = monaco.editor.createModel(fixture, 'plaintext', monaco.Uri.parse('inmemory://batch79/probe.json'));
    model = actualModel;
    editor = monaco.editor.create(surface, {
      model,
      readOnly: true,
      theme: 'vs-dark',
      minimap: { enabled: false },
      automaticLayout: false,
      lineNumbers: 'off',
      scrollBeyondLastLine: false,
      ariaLabel: 'Batch 79 technical test JSON',
    });
    const activeMirror = monaco.editor.createWebWorker<{ readModel(uri: string): string | null }>({
      worker: newWorker(mirrorWorkerUrl, 'batch79-mirror'),
    });
    mirror = activeMirror;

    const result = await Promise.race([
      activeMirror.withSyncedResources([actualModel.uri]).then((proxy) => proxy.readModel(actualModel.uri.toString())),
      workerFailure,
      new Promise<never>((_, reject) => {
        timer = window.setTimeout(() => reject(new Error('Monaco model sync timed out')), 8_000);
      }),
    ]);
    return {
      result: {
        mirroredModel: result === fixture,
        workerMessages,
        workersStarted: workers.size,
        workerUrls: [...workerUrls],
        violations,
      },
      dispose,
    };
  } catch (error) {
    dispose();
    throw error;
  } finally {
    window.clearTimeout(timer);
  }
}
