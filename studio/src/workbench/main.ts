import { mount } from 'svelte';
import WorkbenchShell from './WorkbenchShell.svelte';
import '../design/generated/tokens.css';
import './workbench.css';

const target = document.getElementById('app');
if (!target) throw new Error('Workbench mount point is missing');
mount(WorkbenchShell, { target });
