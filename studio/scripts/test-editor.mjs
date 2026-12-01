import { build } from 'vite';
import { spawn } from 'node:child_process';
await build({configFile:false,build:{lib:{entry:'src/editor/document.ts',formats:['es'],fileName:'document'},outDir:'.editor-test',emptyOutDir:false,minify:false}});
const child=spawn(process.execPath,['--test','tests/editor.test.mjs'],{stdio:'inherit'});
process.exitCode=await new Promise(resolve=>child.on('exit',resolve));
