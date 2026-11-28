import { start } from 'monaco-editor/editor/editor.worker.start.js';

start((context) => ({
  readModel(uri: string) {
    return context.getMirrorModels().find((model) => model.uri.toString() === uri)?.getValue() ?? null;
  },
}));
