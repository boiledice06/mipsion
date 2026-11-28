export type MonacoResult = {
  mirroredModel: boolean;
  workerMessages: number;
  workersStarted: number;
  workerUrls: string[];
  violations: string[];
};

export type MonacoCleanup = {
  workersStarted: number;
  workersTerminated: number;
  modelsRemaining: number;
  listenersRemaining: number;
};

export type FrameMessage =
  | { type: 'ready'; result: MonacoResult }
  | { type: 'disposed'; result: MonacoCleanup }
  | { type: 'error'; message: string };

export async function mountMonaco(host: HTMLElement) {
  const frame = document.createElement('iframe');
  frame.title = '기술 시험용 Monaco 편집기';
  frame.src = new URL('./monaco.html', document.baseURI).href;

  const channel = new MessageChannel();
  function waitFor<T extends 'ready' | 'disposed'>(type: T) {
    return new Promise<Extract<FrameMessage, { type: T }>>((resolve, reject) => {
      const timer = window.setTimeout(() => {
        channel.port1.onmessage = null;
        reject(new Error(`Monaco frame timed out waiting for ${type}`));
      }, 15_000);
      channel.port1.onmessage = ({ data }: MessageEvent<FrameMessage>) => {
        if (data.type !== type && data.type !== 'error') return;
        window.clearTimeout(timer);
        channel.port1.onmessage = null;
        if (data.type === 'error') reject(new Error(data.message));
        else resolve(data as Extract<FrameMessage, { type: T }>);
      };
    });
  }

  const origin = window.location.origin;
  const start = () => frame.contentWindow?.postMessage(
    'start-batch79-monaco',
    origin === 'null' ? '*' : origin,
    [channel.port2],
  );
  frame.addEventListener('load', start, { once: true });
  try {
    const ready = waitFor('ready');
    host.replaceChildren(frame);
    const { result } = await ready;
    return {
      result,
      async dispose() {
        try {
          const disposed = waitFor('disposed');
          channel.port1.postMessage('dispose');
          return (await disposed).result;
        } finally {
          channel.port1.close();
          frame.remove();
        }
      },
    };
  } catch (error) {
    frame.removeEventListener('load', start);
    channel.port1.close();
    frame.remove();
    throw error;
  }
}
