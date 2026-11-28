import * as monaco from 'monaco-editor';
import jsonWorkerUrl from 'monaco-editor/language/json/json.worker.js?worker&url';
import editorWorkerUrl from 'monaco-editor/editor/editor.worker.js?worker&url';
import type { FrameMessage } from './monaco-probe';
import './monaco-frame.css';

function start(event: MessageEvent) {
  if (event.source !== window.parent || event.origin !== window.location.origin ||
      event.data !== 'start-batch79-monaco' || event.ports.length !== 1) return;
  window.removeEventListener('message', start);
  void runFixture(event.ports[0]);
}

async function runFixture(port: MessagePort) {
  const workers = new Set<Worker>();
  const workerUrls = new Set<string>();
  const violations: string[] = [];
  let workerMessages = 0;
  let model: monaco.editor.ITextModel | undefined;
  let editor: monaco.editor.IStandaloneCodeEditor | undefined;
  const countMessage = () => { workerMessages += 1; };
  const recordViolation = (event: SecurityPolicyViolationEvent) => {
    violations.push(`${event.effectiveDirective} ${event.blockedURI}`);
  };
  document.addEventListener('securitypolicyviolation', recordViolation);
  const send = (message: FrameMessage) => port.postMessage(message);

  globalThis.MonacoEnvironment = {
    getWorker(_moduleId, label) {
      const url = new URL(label === 'json' ? jsonWorkerUrl : editorWorkerUrl, window.location.href);
      const worker = new Worker(url, { type: 'module', name: label });
      workers.add(worker);
      workerUrls.add(url.href);
      worker.addEventListener('message', countMessage);
      return worker;
    },
  };

  function dispose() {
    editor?.dispose();
    model?.dispose();
    let workersTerminated = 0;
    for (const worker of workers) {
      worker.removeEventListener('message', countMessage);
      worker.terminate();
      workersTerminated += 1;
    }
    const workersStarted = workers.size;
    workers.clear();
    document.removeEventListener('securitypolicyviolation', recordViolation);
    port.onmessage = null;
    return {
      workersStarted,
      workersTerminated,
      modelsRemaining: monaco.editor.getModels().length,
      listenersRemaining: workers.size,
    };
  }

  try {
    const host = document.getElementById('editor');
    if (!host) throw new Error('Missing Monaco fixture container');
    model = monaco.editor.createModel(
      '{"batch79TechnicalFixture": true}',
      'json',
      monaco.Uri.parse('inmemory://batch79/probe.json'),
    );
    editor = monaco.editor.create(host, {
      model,
      readOnly: true,
      theme: 'vs-dark',
      minimap: { enabled: false },
      automaticLayout: false,
      lineNumbers: 'off',
      scrollBeyondLastLine: false,
      ariaLabel: 'Batch 79 technical test JSON',
    });
    const getJsonWorker = await monaco.json.getWorker();
    const worker = await getJsonWorker(model.uri);
    const parsed = await worker.parseJSONDocument(model.uri.toString());
    port.onmessage = ({ data }) => {
      if (data !== 'dispose') return;
      send({ type: 'disposed', result: dispose() });
      port.close();
    };
    send({ type: 'ready', result: {
      parsedObject: parsed?.root?.type === 'object',
      workerMessages,
      workersStarted: workers.size,
      workerUrls: [...workerUrls],
      violations,
    } });
  } catch (error) {
    send({ type: 'error', message: String(error) });
    dispose();
    port.close();
  }
}

window.addEventListener('message', start);
