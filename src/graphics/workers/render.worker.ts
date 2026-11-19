/// <reference lib="webworker" />
/**
 * Hosts the graphics engine on a worker thread, drawing to an OffscreenCanvas transferred from the
 * page. The UI thread then does no rendering work at all, so streaming text and typing stay
 * smooth even when the GPU path is busy.
 */
import { GraphicsEngine } from "../engine/engine";
import type { FromWorker, ToWorker } from "../protocol";

declare const self: DedicatedWorkerGlobalScope;

const post = (message: FromWorker) => self.postMessage(message);

const engine = new GraphicsEngine({
  metrics: (metrics) => post({ t: "metrics", metrics }),
  failed: (message) => post({ t: "failed", message }),
});

self.onmessage = (event: MessageEvent<ToWorker>) => {
  const msg = event.data;
  switch (msg.t) {
    case "init":
      engine
        .init(
          msg.canvas,
          { width: msg.width, height: msg.height },
          msg.config,
          msg.fxCanvas,
          msg.glyphCanvas,
        )
        .then(({ adapter }) => post({ t: "ready", adapter }))
        .catch((error: unknown) =>
          post({ t: "failed", message: error instanceof Error ? error.message : String(error) }),
        );
      break;
    case "resize":
      engine.resize(msg.width, msg.height);
      break;
    case "visual":
      engine.setVisual(msg.state);
      break;
    case "activity":
      engine.setActivity(msg.activity);
      break;
    case "pointer":
      engine.setPointer(msg.pointer);
      break;
    case "regions":
      engine.setRegions(msg.regions, msg.dpr);
      break;
    case "calm":
      engine.setCalm(msg.rect);
      break;
    case "config":
      engine.setConfig(msg.config);
      break;
    case "suspend":
      engine.suspend();
      break;
    case "resume":
      engine.resume();
      break;
    case "destroy":
      engine.destroy();
      self.close();
      break;
  }
};
