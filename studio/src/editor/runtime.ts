// Shared production Monaco instance; local workers are owned by AssemblyEditor.
import * as monaco from 'monaco-editor/editor/editor.api.js';
monaco.languages.register({id:'mips'});
export {monaco};
