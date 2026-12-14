import { PandocError } from '../pandoc/error.js'
import type { RuntimeAccounting, RuntimeAllowance, RuntimeLease } from '../runtime-accounting.js'
import { sha256 } from '../sha256.js'
import { fixedByteView } from '../wasm/bytes.js'
import { imageMagickAsset, verifyImageWasm } from './asset.js'
import { imageLimits } from './limits.js'
import type { ImageWorker, ImageWorkerReply, ImageWorkerRequest } from './protocol.js'
import { inspectPsd, psdScratchBytes } from './psd.js'
import { inspectTiff } from './tiff.js'
import { ImageConversionRefusal, type ImageConversionConfig, type ImageConversionPort } from './types.js'

function exchange(worker: ImageWorker, request: ImageWorkerRequest, signal: AbortSignal, recoverable: boolean) {
  const transfers = [request.bytes.buffer]
  if (request.wasm) transfers.push(request.wasm.buffer)
  return new Promise<Extract<ImageWorkerReply, { ok: true }>>((resolve, reject) => {
    const cleanup = () => {
      worker.removeEventListener('message', receive)
      worker.removeEventListener('error', failed)
      worker.removeEventListener('messageerror', failed)
      signal.removeEventListener('abort', aborted)
    }
    const receive = (event: Event) => {
      const { data } = event as MessageEvent<ImageWorkerReply>
      cleanup()
      if (data?.id !== request.id) reject(new Error('Invalid image Worker response'))
      else if (data.ok === true) resolve(data)
      else if (data.ok === false && typeof data.message === 'string') {
        if (data.refusal === 'profile' || data.refusal === 'budget' || (recoverable && data.refusal === 'decode'))
          reject(new ImageConversionRefusal(data.refusal, data.message))
        else reject(new Error(data.message || 'Image Worker refused the conversion'))
      } else reject(new Error('Invalid image Worker response'))
    }
    const failed = (event: Event) => {
      event.preventDefault()
      cleanup()
      reject(new Error('Image Worker failed'))
    }
    const aborted = () => {
      cleanup()
      reject(signal.reason)
    }
    worker.addEventListener('message', receive)
    worker.addEventListener('error', failed)
    worker.addEventListener('messageerror', failed)
    signal.addEventListener('abort', aborted, { once: true })
    try {
      signal.throwIfAborted()
      worker.postMessage(request, transfers)
    } catch (error) {
      cleanup()
      reject(error)
    }
  })
}

type Generation = { worker: ImageWorker; accounting?: RuntimeAccounting; persistent?: RuntimeLease }

export function createImageConversionPort(config: ImageConversionConfig, createWorker: () => ImageWorker): ImageConversionPort {
  if (typeof config?.loadWasm !== 'function') throw new Error('Expected an ImageMagick WASM asset loader')
  const loadWasm = config.loadWasm
  const limits = imageLimits(config.limits)
  const wasmBytes = imageMagickAsset.wasm.bytes
  let generation: Generation | undefined
  let retiring: Promise<void> | undefined
  let active: { settled: Promise<void>; cancel(): void } | undefined
  let closing: Promise<void> | undefined
  let nextId = 0

  function retire(): Promise<void> | undefined {
    if (retiring || !generation) return retiring
    const owned = generation
    generation = undefined
    retiring = Promise.resolve().then(() => owned.worker.terminate()).then(() => {
      owned.persistent?.release()
      retiring = undefined
    })
    // An unconfirmed termination keeps its reservation and prevents another generation.
    void retiring.catch(() => {})
    return retiring
  }

  return {
    limits: Object.freeze(limits),
    async convert(input, signal, context) {
      if (closing) throw new Error('Image conversion port is disposed')
      if (active) throw new Error('Image conversion port has an active conversion')
      const controller = new AbortController()
      let observed: AbortSignal | undefined
      let timeout: ReturnType<typeof setTimeout> | undefined
      let settled!: () => void
      const admission = new Promise<void>(resolve => { settled = resolve })
      let returned: RuntimeLease | undefined
      let rejectCancellation!: (reason: unknown) => void
      const cancellation = new Promise<never>((_, reject) => { rejectCancellation = reject })
      function stop(reason: Error) {
        if (controller.signal.aborted) return
        controller.abort(reason)
        retire()
        // Recoverable media refusals await Worker retirement before another conversion.
        if (!(reason instanceof ImageConversionRefusal)) rejectCancellation(reason)
      }
      const cancelled = () => stop(new DOMException('Image conversion cancelled', 'AbortError'))
      // Caller accessors and accounting can call convert or dispose during admission.
      active = { settled: admission, cancel: cancelled }

      async function run() {
        let sourceLease: RuntimeLease | undefined
        let initialization: RuntimeLease | undefined
        let output: RuntimeAllowance | undefined
        let inWorker = false
        let recoverable = false
        try {
          observed = AbortSignal.any([signal])
          observed.addEventListener('abort', cancelled, { once: true })
          if (observed.aborted) cancelled()
          controller.signal.throwIfAborted()
          const { bytes: source, sourceByteLength, sourceSha256, recipe, psdComposite, colorTransform,
            width: psdWidth, height: psdHeight } = input
          const isPsd = recipe === 'psd-to-png-v1'
          recoverable = isPsd || colorTransform === 'cmyk-to-srgb-v1'
          timeout = setTimeout(() => stop(recoverable && inWorker
            ? new ImageConversionRefusal('timeout', 'Image conversion timed out')
            : new DOMException('Image conversion timed out', 'TimeoutError')), limits.timeoutMs)
          const view = fixedByteView(source)
          if (!view?.byteLength || view.byteLength !== sourceByteLength) throw new Error('Invalid image source length')
          if (view.byteLength > limits.maxInputBytes)
            throw new ImageConversionRefusal('budget', 'Image source exceeds the image input limit')
          if ((!isPsd && recipe !== 'tiff-to-png-v1') || typeof sourceSha256 !== 'string' || !/^[a-f0-9]{64}$/.test(sourceSha256))
            throw new Error('Invalid image recipe or source SHA-256')
          controller.signal.throwIfAborted()
          const accounting = context?.accounting
          controller.signal.throwIfAborted()
          sourceLease = accounting?.reserve({ 'Image snapshot and digest': 2 * view.byteLength, 'Image Worker controls': 8192 })
          controller.signal.throwIfAborted()
          const snapshot = new Uint8Array(view)
          let psd: ImageWorkerRequest['psd']
          let expectedWidth: number, expectedHeight: number
          if (isPsd) {
            if (!psdComposite || typeof psdWidth !== 'number' || typeof psdHeight !== 'number')
              throw new Error('PSD conversion requires a prepared composite descriptor and dimensions')
            if (await sha256(snapshot) !== sourceSha256) throw new Error('PSD source SHA-256 differs from the conversion request')
            const { layerSectionOffset, compositeOffset, alpha, layerCount, mode, whiteMatte } = psdComposite
            const composite = { layerSectionOffset, compositeOffset, alpha, layerCount, mode, whiteMatte }
            const metadata = inspectPsd(snapshot, composite, psdWidth, psdHeight, limits)
            sourceLease?.grow('PSD composite view and inflate chunks', psdScratchBytes(metadata))
            expectedWidth = psdWidth
            expectedHeight = psdHeight
            psd = { composite, width: psdWidth, height: psdHeight }
          } else {
            const { width, height, orientation, cmyk } = inspectTiff(snapshot, limits)
            recoverable ||= cmyk
            if (await sha256(snapshot) !== sourceSha256) throw new Error('TIFF source SHA-256 differs from the conversion request')
            expectedWidth = orientation >= 5 ? height : width
            expectedHeight = orientation >= 5 ? width : height
          }
          controller.signal.throwIfAborted()

          if (generation && generation.accounting !== accounting) await retire()
          if (retiring) await retiring
          controller.signal.throwIfAborted()
          let wasm: Uint8Array<ArrayBuffer> | undefined
          if (!generation) {
            initialization = accounting?.reserve({ 'ImageMagick supplier, verification and bounded compilation': 3 * wasmBytes })
            controller.signal.throwIfAborted()
            const supplied = fixedByteView(await loadWasm.call(config, controller.signal))
            controller.signal.throwIfAborted()
            if (supplied?.byteLength !== wasmBytes) throw new Error('ImageMagick WASM length differs from the pinned asset')
            wasm = new Uint8Array(supplied)
            await verifyImageWasm(wasm)
            controller.signal.throwIfAborted()
            const persistent = accounting?.reserve({
              'ImageMagick linear memory cap': limits.maxHeapBytes,
              'ImageMagick compiled program': wasmBytes,
            })
            try {
              controller.signal.throwIfAborted()
              generation = { worker: createWorker(), accounting, persistent }
            } catch (error) {
              persistent?.release()
              throw error
            }
          }

          controller.signal.throwIfAborted()
          const worker = generation.worker
          const resultCapacity = 2 * limits.maxOutputBytes + limits.maxProfileBytes
          output = accounting?.offer('Image Worker PNG, hash and profile', resultCapacity)
          controller.signal.throwIfAborted()
          inWorker = true
          const result = await exchange(worker, { id: ++nextId, bytes: snapshot, wasm, limits, psd }, controller.signal, recoverable)
          inWorker = false
          if (result.width !== expectedWidth || result.height !== expectedHeight || !(result.bytes instanceof Uint8Array) ||
              !(result.bytes.buffer instanceof ArrayBuffer) || result.bytes.byteOffset !== 0 ||
              result.bytes.byteLength !== result.bytes.buffer.byteLength ||
              !result.bytes.length || result.bytes.length > limits.maxOutputBytes)
            throw new Error('Invalid image Worker output')
          const outputSha256 = await sha256(result.bytes)
          controller.signal.throwIfAborted()
          const outputByteLength = result.bytes.length
          if (output) {
            returned = output.finish(resultCapacity, outputByteLength)
            output = undefined
            controller.signal.throwIfAborted()
            context!.retain(returned)
            controller.signal.throwIfAborted()
          }
          return {
            bytes: result.bytes, width: result.width, height: result.height, sourceSha256, outputSha256, outputByteLength,
            recipe, converter: 'imagemagick-wasm' as const, converterVersion: '0.0.46' as const,
            assetSha256: imageMagickAsset.wasm.sha256,
          }
        } catch (error) {
          await retire()
          inWorker = false
          if (recoverable && error instanceof PandocError && error.diagnostic.code === 'limit_exceeded')
            throw new ImageConversionRefusal('budget', error.message)
          throw error
        } finally {
          if (!inWorker) {
            output?.release()
            initialization?.release()
            sourceLease?.release()
          }
        }
      }

      function finish() {
        clearTimeout(timeout)
        observed?.removeEventListener('abort', cancelled)
        active = undefined
        settled()
      }
      const work = run().then(result => {
        try {
          controller.signal.throwIfAborted()
          return result
        } catch (error) {
          returned?.release()
          throw error
        } finally {
          finish()
        }
      }, error => {
        try {
          returned?.release()
          throw error
        } finally {
          finish()
        }
      })
      return Promise.race([work, cancellation])
    },
    dispose() {
      if (!closing) {
        const operation = active
        closing = (async () => {
          await operation?.settled
          await retire()
        })()
        operation?.cancel()
      }
      return closing
    },
  }
}
