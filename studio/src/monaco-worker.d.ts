declare module 'monaco-editor/editor/editor.worker.start.js' {
  export function start<T extends object>(
    create: (context: import('monaco-editor').worker.IWorkerContext) => T,
  ): T;
}
