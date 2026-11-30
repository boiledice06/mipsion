import { build } from 'vite';
import { spawn } from 'node:child_process';
await build({configFile:false,build:{lib:{entry:'src/ipc/index.ts',formats:['es'],fileName:'ipc'},outDir:'.ipc-test',emptyOutDir:false,minify:false}});
const child=spawn(process.execPath,['--test','tests/ipc.test.mjs'],{stdio:'inherit'});
process.exitCode=await new Promise(resolve=>child.on('exit',resolve));
