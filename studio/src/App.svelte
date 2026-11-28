<script lang="ts">
  import { onMount } from 'svelte';
  import { drawCanvas, mountGraphics, type RenderResult } from './graphics-probe';
  import { mountMonaco } from './monaco-probe';
  import { checkIpc, checkProductionCsp, isIntentionalCspViolation } from './probe-ipc';
  import assetUrl from './probe-asset.svg?url';

  type CleanupResult = {
    monaco: Awaited<ReturnType<Awaited<ReturnType<typeof mountMonaco>>['dispose']>>;
    graphics: ReturnType<Awaited<ReturnType<typeof mountGraphics>>['dispose']>;
    framesRemaining: number;
    canceledFrameRan: boolean;
    listenerFiredAfterRemoval: boolean;
  };

  let editorHost: HTMLDivElement;
  let graphicsHost: HTMLDivElement;
  let canvas: HTMLCanvasElement;
  let svgShape: SVGRectElement;
  let glass: HTMLElement;
  let localAsset: HTMLImageElement;

  let phase = $state('idle');
  let failure = $state('');
  let details = $state<Record<string, unknown> | null>(null);
  let renderer = $state<RenderResult | null>(null);
  let opaque = $state(false);
  let disposeActive: (() => Promise<CleanupResult>) | undefined;
  const violations: string[] = [];

  onMount(() => {
    const record = (event: SecurityPolicyViolationEvent) => {
      if (!isIntentionalCspViolation(event)) violations.push(`${event.effectiveDirective} ${event.blockedURI}`);
    };
    document.addEventListener('securitypolicyviolation', record);
    return () => {
      document.removeEventListener('securitypolicyviolation', record);
      void disposeActive?.().catch(() => {});
    };
  });

  async function mountFixtures(forceFallback: boolean, testContextLoss: boolean) {
    const monaco = await mountMonaco(editorHost);
    try {
      const graphics = await mountGraphics(graphicsHost, forceFallback, testContextLoss);
      const listeners = new AbortController();
      let pendingFrame: number | null = null;
      let listenerFiredAfterRemoval = false;
      let canceledFrameRan = false;
      let removing = false;
      const auditListener = () => { if (removing) listenerFiredAfterRemoval = true; };
      window.addEventListener('batch79-probe-cleanup', auditListener, { signal: listeners.signal });
      return {
        monaco: monaco.result,
        graphics: graphics.result,
        async dispose(): Promise<CleanupResult> {
          removing = true;
          listeners.abort();
          window.dispatchEvent(new Event('batch79-probe-cleanup'));
          pendingFrame = window.requestAnimationFrame(() => {
            pendingFrame = null;
            canceledFrameRan = true;
          });
          window.cancelAnimationFrame(pendingFrame);
          pendingFrame = null;
          let graphicsResult: CleanupResult['graphics'];
          let monacoResult: CleanupResult['monaco'];
          try {
            graphicsResult = graphics.dispose();
          } finally {
            monacoResult = await monaco.dispose();
          }
          await new Promise<void>((resolve) => window.requestAnimationFrame(() => resolve()));
          return {
            monaco: monacoResult,
            graphics: graphicsResult,
            framesRemaining: pendingFrame === null ? 0 : 1,
            canceledFrameRan,
            listenerFiredAfterRemoval,
          };
        },
      };
    } catch (error) {
      await monaco.dispose();
      throw error;
    }
  }

  function assertCleanup(value: CleanupResult) {
    if (value.monaco.workersStarted === 0 ||
        value.monaco.workersTerminated !== value.monaco.workersStarted ||
        value.monaco.modelsRemaining !== 0 ||
        value.monaco.listenersRemaining !== 0 ||
        value.graphics.canvasesRemaining !== 0 ||
        value.framesRemaining !== 0 || value.canceledFrameRan || value.listenerFiredAfterRemoval) {
      throw new Error('Technical fixture cleanup contract failed');
    }
  }

  async function run(forceFallback: boolean) {
    if (phase === 'running') return;
    phase = 'running';
    failure = '';
    details = null;
    renderer = null;
    opaque = forceFallback;
    try {
      if (disposeActive) {
        assertCleanup(await disposeActive());
        disposeActive = undefined;
      }
      const ipc = await checkIpc();
      if (!ipc.native.productionAssets) throw new Error('Run the production Tauri probe binary');
      const cspBlocked = await checkProductionCsp();
      if (!cspBlocked) throw new Error('Expected connect-src restriction was not observed');
      await localAsset.decode();
      const svgBounds = svgShape.getBBox();
      if (svgBounds.width !== 32 || svgBounds.height !== 32) throw new Error('Unexpected SVG geometry');
      const canvasPixels = [drawCanvas(canvas, 96), drawCanvas(canvas, 120)];
      const repetitions = [];
      for (let index = 0; index < 3; index += 1) {
        const fixture = await mountFixtures(forceFallback, !forceFallback && index === 1);
        disposeActive = fixture.dispose;
        if (!fixture.monaco.mirroredModel || fixture.monaco.workerMessages < 1 ||
            fixture.monaco.workersStarted < 1 || fixture.monaco.violations.length !== 0) {
          throw new Error(`Monaco worker or CSP fixture failed: ${JSON.stringify(fixture.monaco)}`);
        }
        const result = await fixture.dispose();
        disposeActive = undefined;
        assertCleanup(result);
        if (fixture.graphics.pixel && !result.graphics.rendererDestroyed) {
          throw new Error('A created Pixi renderer was not destroyed');
        }
        repetitions.push({ monaco: fixture.monaco, graphics: fixture.graphics, cleanup: result });
      }
      const active = await mountFixtures(forceFallback, false);
      disposeActive = active.dispose;
      renderer = active.graphics;
      details = {
        technicalFixture: true,
        ipc,
        asset: { url: localAsset.currentSrc, width: localAsset.naturalWidth },
        svg: { width: svgBounds.width, height: svgBounds.height },
        canvasPixels,
        glass: {
          supported: CSS.supports('backdrop-filter', 'blur(6px)') ||
            CSS.supports('-webkit-backdrop-filter', 'blur(6px)'),
          computedFilter: getComputedStyle(glass).getPropertyValue('backdrop-filter') ||
            getComputedStyle(glass).getPropertyValue('-webkit-backdrop-filter'),
          background: getComputedStyle(glass).backgroundColor,
          forcedOpaque: forceFallback,
        },
        cspBlocked,
        unexpectedCspViolations: [...violations, ...active.monaco.violations],
        repetitions,
        active: { monaco: active.monaco, graphics: active.graphics },
        resourceUrls: performance.getEntriesByType('resource').map(({ name }) => name),
        userAgent: navigator.userAgent,
        documentUrl: window.location.href,
      };
      if (violations.length > 0 || active.monaco.violations.length > 0) {
        throw new Error('Unexpected CSP violation');
      }
      phase = 'ready';
    } catch (error) {
      failure = String(error);
      if (disposeActive) {
        await disposeActive().catch(() => {});
        disposeActive = undefined;
      }
      phase = 'failed';
    }
  }

  async function cleanup() {
    if (phase !== 'ready' || !disposeActive) return;
    phase = 'running';
    try {
      const result = await disposeActive();
      assertCleanup(result);
      details = { ...details, finalCleanup: result };
      phase = 'cleaned';
    } catch (error) {
      failure = String(error);
      phase = 'failed';
    } finally {
      disposeActive = undefined;
      renderer = null;
    }
  }
</script>

<header>
  <h1>MIPSion Batch 79 기술 시험</h1>
  <p>이 화면의 제어와 데이터는 호환성 측정용 고정 시험 자료입니다.</p>
</header>
<div class="actions">
  <button data-testid="run" onclick={() => run(false)} disabled={phase === 'running'}>기술 시험 실행</button>
  <button data-testid="fallback" onclick={() => run(true)} disabled={phase === 'running'}>SVG 및 불투명 대체 시험</button>
  <button data-testid="cleanup" onclick={cleanup} disabled={phase !== 'ready'}>시험 자원 정리</button>
  <output aria-live="polite" data-testid="phase">{phase}</output>
</div>
{#if failure}<p role="alert" data-testid="failure">{failure}</p>{/if}

<div class="samples">
  <section>
    <h2>Monaco worker 시험</h2>
    <div class="editor" bind:this={editorHost}></div>
  </section>
  <section>
    <h2>WebGL2 시험</h2>
    <div class="render-surface" bind:this={graphicsHost}></div>
    {#if renderer}<p data-testid="renderer">{renderer.mode} · {renderer.reason}</p>{/if}
  </section>
  <section>
    <h2>Native SVG 시험</h2>
    <svg viewBox="0 0 96 48" width="96" height="48" role="img" aria-label="기술 시험용 SVG 도형">
      <rect width="96" height="48" rx="6" fill="#132737" />
      <rect bind:this={svgShape} x="16" y="8" width="32" height="32" fill="#68dfbb" stroke="#fff" />
    </svg>
  </section>
  <section>
    <h2>Canvas 2D 시험</h2>
    <canvas bind:this={canvas} width="96" height="48" aria-label="기술 시험용 Canvas 2D 도형"></canvas>
  </section>
  <section class="material">
    <h2>CSS 합성 시험</h2>
    <div class="swatch" class:opaque bind:this={glass}>기술 시험 표면</div>
  </section>
  <section>
    <h2>로컬 자산 시험</h2>
    <img bind:this={localAsset} src={assetUrl} width="32" height="32" alt="기술 시험 표식" />
  </section>
</div>
{#if details}
  <details>
    <summary>기술 시험 결과</summary>
    <pre data-testid="result">{JSON.stringify(details, null, 2)}</pre>
  </details>
{/if}
