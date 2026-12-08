import init, { RawEngine } from '../../wasm/idmlflow.js'
import { operationNames, type EngineResult, type WasmEngine } from '../generated/contracts.js'
import { isWireNumber, validArguments, validResult } from '../generated/validation.js'
import manifest from './asset-manifest.json' with { type: 'json' }
import { responseLimit, type NativeResponses } from './response.js'
import { byteViewLength } from './bytes.js'

export type { WasmEngine } from '../generated/contracts.js'

function invalid(message: string): EngineResult<never> {
  return { error: { code: 'invalid_contract', phase: 'bindings', severity: 'error', message, part: null, locator: null } }
}

function checkedValue(_key: string, value: unknown) {
  if (typeof value === 'number' && !isWireNumber(value)) {
    throw new TypeError('Number outside the JSON wire range')
  }
  if (value === undefined || ['bigint', 'function', 'symbol'].includes(typeof value)) {
    throw new TypeError('Expected a JSON wire value')
  }
  return value
}

function bind(raw: RawEngine, checkCapacity: () => void, current?: () => NativeResponses | undefined): WasmEngine {
  const methods = operationNames.map(method => {
    function invoke(...params: unknown[]) {
      const args = method === 'open' ? params.slice(1) : params
      if (!validArguments(method, args)) return invalid('Invalid arguments for ' + method)
      let json: string
      try {
        json = JSON.stringify(args, checkedValue)
      } catch {
        return invalid('Invalid JSON arguments for ' + method)
      }
      const meter = current?.()
      const limit = meter?.wireLimit ?? 0xffff_ffff
      let response: string
      if (method === 'open') {
        const bytes = params[0]
        if (byteViewLength(bytes) === undefined) return invalid('Expected IDML bytes')
        response = raw.open(bytes as Uint8Array, json, limit)
      } else {
        response = raw.call(method, json, limit)
      }
      checkCapacity()
      if (!response) { if (meter) meter.fail(); throw responseLimit() }
      const result: unknown = meter ? meter.parse(response, checkedValue) : JSON.parse(response, checkedValue)
      if (!validResult(method, result)) throw new Error('Invalid engine result for ' + method)
      return result
    }
    return [method, invoke]
  })
  return { ...Object.fromEntries(methods), free: () => raw.free() } as WasmEngine
}

// wasm-bindgen's web glue owns one module instance. Concurrent first calls must share
// its initialization, or one instance can replace another while native handles are live.
let initialization: ReturnType<typeof init> | undefined

/** Initialize from explicit, SHA-256 verified bytes. A session owns a distinct native engine. */
export async function loadIdmlWasm(bytes: Uint8Array, maxHeapBytes?: number, current?: () => NativeResponses | undefined): Promise<WasmEngine> {
  const asset = manifest.files['idmlflow_bg.wasm']
  if (byteViewLength(bytes) !== asset.bytes) {
    throw new Error('WASM byte length differs from the SHA-256 manifest')
  }
  // Copy before awaiting so mutations of the caller's buffer cannot change what gets compiled.
  const snapshot = new Uint8Array(bytes)
  const digest = new Uint8Array(await crypto.subtle.digest('SHA-256', snapshot))
  const sha256 = Array.from(digest, byte => byte.toString(16).padStart(2, '0')).join('')
  if (sha256 !== asset.sha256) throw new Error('WASM SHA-256 digest mismatch')
  initialization ??= init({ module_or_path: snapshot }).catch((error: unknown) => {
    initialization = undefined
    throw error
  })
  const { memory } = await initialization
  function checkCapacity() {
    if (maxHeapBytes !== undefined && (!Number.isSafeInteger(maxHeapBytes) || memory.buffer.byteLength > maxHeapBytes)) {
      throw { code:'limit_exceeded', phase:'bindings', severity:'error', message:'IDML WASM capacity exceeds profile', part:null, locator:null }
    }
  }
  checkCapacity()
  return bind(new RawEngine(), checkCapacity, current)
}
