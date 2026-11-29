import workspace from '../design/assets/icons/nav-workspace.svg';
import circuit from '../design/assets/icons/nav-circuit.svg';
import pipeline from '../design/assets/icons/nav-pipeline.svg';
import machine from '../design/assets/icons/nav-machine.svg';
import performance from '../design/assets/icons/nav-performance.svg';
import settings from '../design/assets/icons/nav-settings.svg';

export const pages = [
  { id: 'workspace', label: 'Workspace', icon: workspace },
  { id: 'circuit', label: 'Circuit Studio', icon: circuit },
  { id: 'pipeline', label: 'Pipeline Studio', icon: pipeline },
  { id: 'machine', label: 'Machine State', icon: machine },
  { id: 'performance', label: 'Performance', icon: performance },
  { id: 'settings', label: 'Settings', icon: settings },
] as const;
export type Page = (typeof pages)[number]['id'];
