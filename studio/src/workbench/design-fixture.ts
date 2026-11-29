// The Figma sample is only imported by the explicitly selected design-fixture build.
export interface DesignFixture {
  source: readonly string[];
  instruction: string;
  registers: readonly string[];
  memory: readonly string[];
  metrics: readonly string[];
}
export const fixture: DesignFixture = {
  source: ['.text', 'main:', '  lw   $t0, 0($s0)', '  addu $t1, $t0, $t2', '  sw   $t1, 4($s0)',
    '  lw   $t3, 4($s0)', '  syscall', '', '.data', 'values:', '  .word 42, 0'],
  instruction: 'addu $t1, $t0, $t2',
  registers: ['00000000', '00000004', '00000000', '00000007', '00000000', '00000003', '00000000', '00000000'],
  memory: ['00 0D 1A 27 34 41 4E 5B 68 75 82 8F 9C A9 B6 C3',
    '13 20 2D 3A 47 54 61 6E 7B 88 95 A2 AF BC C9 D6',
    '26 33 40 4D 5A 67 74 81 8E 9B A8 B5 C2 CF DC E9'],
  metrics: ['8', '4', '2.00', '0.50', '75%'],
};
