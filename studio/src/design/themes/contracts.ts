import { themeToken, type ThemeName, type TokenId } from '../generated/tokens';

type ColorRoles<K extends string> = Readonly<Record<K, string>>;
export type Stage = 'if' | 'id' | 'ex' | 'mem' | 'wb';
export type Signal = 'operandA' | 'operandB' | 'result' | 'control' | 'forwarding' | 'wait' | 'exception';
export type Provenance = 'observed' | 'conceptual' | 'unavailable';

export interface StudioTheme {
  name: ThemeName;
  text: string;
  surface: string;
  focus: string;
  stage: ColorRoles<Stage>;
  signal: ColorRoles<Signal>;
  provenance: Readonly<Record<Provenance, { color: string; pattern: string }>>;
}

export interface ThemeAdapters {
  monaco(theme: StudioTheme): void;
  pixi(theme: StudioTheme): void;
  svg(theme: StudioTheme): void;
  canvas(theme: StudioTheme): void;
}

export function studioTheme(name: ThemeName): StudioTheme {
  const value = (id: TokenId) => String(themeToken(name, id));
  const origin = (key: Provenance) => ({
    color: value('provenance.' + key + '.color' as TokenId),
    pattern: value('provenance.' + key + '.pattern' as TokenId),
  });
  return {
    name, text: value('semantic.primary'), surface: value('material.opaqueSurface'), focus: value('semantic.focus'),
    stage: { if: value('stage.if'), id: value('stage.id'), ex: value('stage.ex'),
      mem: value('stage.mem'), wb: value('stage.wb') },
    signal: { operandA: value('signal.operandA'), operandB: value('signal.operandB'), result: value('signal.result'),
      control: value('signal.control'), forwarding: value('signal.forwarding'), wait: value('signal.wait'),
      exception: value('signal.exception') },
    provenance: { observed: origin('observed'), conceptual: origin('conceptual'), unavailable: origin('unavailable') },
  };
}
