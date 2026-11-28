import { Channel, invoke } from '@tauri-apps/api/core';

type NativeStatus = {
  technicalFixture: boolean;
  nopBytes: number[];
  os: string;
  architecture: string;
  tauriVersion: string;
  webviewVersion: string;
  productionAssets: boolean;
};

type FixtureMessage = { sequence: number; fixtureId: string };

export async function checkIpc() {
  const native = await invoke<NativeStatus>('probe_status');
  if (!native.technicalFixture || native.nopBytes.join() !== '0,0,0,0') {
    throw new Error('Rust command returned an unexpected Core fixture');
  }

  const messages: FixtureMessage[] = [];
  let finish: () => void = () => {};
  const completed = new Promise<void>((resolve) => { finish = resolve; });
  const channel = new Channel<FixtureMessage>((message) => {
    messages.push(message);
    if (messages.length === 3) finish();
  });
  let timer: number | undefined;
  try {
    await Promise.race([
      (async () => {
        await invoke('probe_channel', { channel });
        await completed;
      })(),
      new Promise<never>((_, reject) => {
        timer = window.setTimeout(() => reject(new Error('Tauri channel timed out')), 5_000);
      }),
    ]);
    if (messages.length !== 3 || messages.some((value, index) =>
      value.sequence !== index || value.fixtureId !== '9007199254740993'
    )) {
      throw new Error('Tauri channel order, count, or precision mismatch');
    }
    return { native, messages };
  } finally {
    window.clearTimeout(timer);
    channel.onmessage = () => {};
  }
}

const blockedUrl = 'https://batch79-network-probe.invalid/';

export async function checkProductionCsp() {
  let blocked = false;
  const record = (event: SecurityPolicyViolationEvent) => {
    if (event.effectiveDirective === 'connect-src' &&
        event.blockedURI.startsWith('https://batch79-network-probe.invalid')) blocked = true;
  };
  document.addEventListener('securitypolicyviolation', record);
  try {
    await fetch(blockedUrl, { signal: AbortSignal.timeout(2_000) }).catch(() => undefined);
    for (let i = 0; !blocked && i < 10; i += 1) {
      await new Promise<void>((resolve) => window.setTimeout(resolve, 20));
    }
    return blocked;
  } finally {
    document.removeEventListener('securitypolicyviolation', record);
  }
}

export function isIntentionalCspViolation(event: SecurityPolicyViolationEvent) {
  return event.effectiveDirective === 'connect-src' &&
    event.blockedURI.startsWith('https://batch79-network-probe.invalid');
}
