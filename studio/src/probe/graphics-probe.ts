import 'pixi.js/unsafe-eval';
import { Application, Graphics, WebGLRenderer } from 'pixi.js';

type Acceleration = 'software reported' | 'hardware reported' | 'unclassified';

export type RenderResult = {
  mode: 'webgl2' | 'svg';
  reason: string;
  acceleration?: Acceleration;
  renderer?: string;
  glVersion?: string;
  pixel?: number[];
  contextLoss?: 'observed' | 'unavailable';
};

function rendererInfo(gl: WebGL2RenderingContext) {
  const info = gl.getExtension('WEBGL_debug_renderer_info');
  const renderer = String(gl.getParameter(info?.UNMASKED_RENDERER_WEBGL ?? gl.RENDERER));
  const reportsDevice = info !== null && /\b(nvidia|geforce|radeon|amd|intel|adreno|mali)\b/i.test(renderer);
  const acceleration: Acceleration = /swiftshader|llvmpipe|softpipe|lavapipe|software|warp|basic render/i.test(renderer)
    ? 'software reported'
    : reportsDevice
      ? 'hardware reported'
      : 'unclassified';
  return { renderer, acceleration, glVersion: String(gl.getParameter(gl.VERSION)) };
}

export async function mountGraphics(host: HTMLElement, forceFallback: boolean, testContextLoss: boolean) {
  let result: RenderResult = { mode: 'svg', reason: 'WebGL2 context unavailable' };
  let app: Application | undefined;
  let listener: ((event: Event) => void) | undefined;
  let contextLossTimeout: number | undefined;
  let canvas: HTMLCanvasElement | undefined;
  let renderDestroyed = false;

  function dispose() {
    if (listener && canvas) {
      canvas.removeEventListener('webglcontextlost', listener);
      listener = undefined;
    }
    if (contextLossTimeout !== undefined) window.clearTimeout(contextLossTimeout);
    if (app) {
      app.destroy({ removeView: true }, { children: true });
      app = undefined;
      renderDestroyed = true;
    }
    canvas?.remove();
    canvas = undefined;
    return { canvasesRemaining: host.childElementCount, rendererDestroyed: renderDestroyed };
  }

  if (forceFallback) {
    result.reason = 'Technical fixture forced WebGL2 unavailable';
    return { result, dispose };
  }

  canvas = document.createElement('canvas');
  canvas.setAttribute('aria-label', 'Technical test WebGL2 canvas');
  const gl = canvas.getContext('webgl2', { preserveDrawingBuffer: true, antialias: false });
  if (!gl) {
    canvas = undefined;
    return { result, dispose };
  }
  const activeCanvas = canvas;
  const loseContext = gl.getExtension('WEBGL_lose_context');
  const candidate = new Application();
  try {
    await candidate.init({
      canvas: activeCanvas,
      context: gl,
      preference: 'webgl',
      preferWebGLVersion: 2,
      width: 96,
      height: 48,
      resolution: 1,
      autoStart: false,
      sharedTicker: false,
      antialias: false,
      backgroundColor: 0x132737,
      preserveDrawingBuffer: true,
    });
    app = candidate;
    if (!(app.renderer instanceof WebGLRenderer) || app.renderer.gl !== gl) {
      throw new Error('Pixi did not use the requested WebGL2 context');
    }
    const shape = new Graphics().rect(16, 8, 32, 32).fill(0x68dfbb);
    app.stage.addChild(shape);
    host.append(activeCanvas);
    app.render();
    const rgba = new Uint8Array(4);
    gl.readPixels(24, 24, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, rgba);
    const pixel = Array.from(rgba);
    if ([104, 223, 187, 255].some((value, index) => Math.abs(value - pixel[index]) > 1)) {
      throw new Error(`Unexpected Pixi fixture pixel ${pixel.join(',')}`);
    }
    result = { mode: 'webgl2', reason: 'Pixi draw verified', ...rendererInfo(gl), pixel };
    if (testContextLoss) {
      if (!loseContext) {
        result.contextLoss = 'unavailable';
      } else {
        await new Promise<void>((resolve, reject) => {
          listener = (event) => {
            event.preventDefault();
            resolve();
          };
          activeCanvas.addEventListener('webglcontextlost', listener, { once: true });
          contextLossTimeout = window.setTimeout(() => reject(new Error('No context-loss event')), 2_000);
          loseContext.loseContext();
        });
        result = { ...result, mode: 'svg', reason: 'Observed WebGL2 context loss', contextLoss: 'observed' };
        dispose();
      }
    }
  } catch (error) {
    dispose();
    if (!gl.isContextLost()) loseContext?.loseContext();
    result = { ...result, mode: 'svg', reason: String(error) };
  }
  return { result, dispose };
}

export function drawCanvas(canvas: HTMLCanvasElement, width: number) {
  canvas.width = width;
  canvas.height = 48;
  const context = canvas.getContext('2d');
  if (!context) throw new Error('Canvas 2D context unavailable');
  context.fillStyle = '#203a5c';
  context.fillRect(0, 0, canvas.width, canvas.height);
  context.fillStyle = '#f6c987';
  context.fillRect(16, 8, 32, 32);
  const pixel = Array.from(context.getImageData(24, 24, 1, 1).data);
  if (pixel.join() !== '246,201,135,255') throw new Error(`Unexpected Canvas 2D pixel ${pixel.join(',')}`);
  return pixel;
}
