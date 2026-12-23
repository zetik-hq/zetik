/** Deterministic test helper of the image decoder (`@zetik/wasm-client/testing/decode`). */
import {
  ImageDecodeError,
  createImageDecodeClient,
  type DecodeWorkerLike,
  type DecodeWorkerResponse,
  type DecodedSymbol,
  type ImageDecodeClient,
} from "./decode.js";

/**
 * Creates the real decode client over a scripted worker.
 *
 * The size, type and latest-wins rules are therefore the ones of production. `respond`
 * stands for the WebAssembly decoder: it returns symbols, or throws to simulate a failure.
 */
export function createFakeImageDecodeClient(
  respond: (image: Blob) => DecodedSymbol[] | Promise<DecodedSymbol[]>,
): ImageDecodeClient {
  return createImageDecodeClient(() => {
    let terminated = false;
    let onMessage: (event: { data: DecodeWorkerResponse }) => void = () => undefined;

    const answer = async (image: Blob): Promise<void> => {
      let data: DecodeWorkerResponse;
      try {
        data = { ok: true, symbols: await respond(image) };
      } catch (error: unknown) {
        data = {
          ok: false,
          code: error instanceof ImageDecodeError ? error.code : "decoder_failed",
          message: String(error),
        };
      }
      if (!terminated) {
        onMessage({ data });
      }
    };

    const worker: DecodeWorkerLike = {
      postMessage: (image) => void answer(image),
      terminate: () => {
        terminated = true;
      },
      addEventListener: (type: string, listener: unknown) => {
        if (type === "message") {
          onMessage = listener as typeof onMessage;
        }
      },
    };
    return worker;
  });
}
