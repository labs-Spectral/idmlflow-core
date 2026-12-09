// Measure the upstream instance created from the bounded, verified image module.
const compile = WebAssembly.compile
const Instance = WebAssembly.Instance
let compiled, memory
function restore() {
  WebAssembly.compile = compile
  WebAssembly.Instance = Instance
}
WebAssembly.compile = async function (bytes) {
  try { compiled = await compile.call(this, bytes); return compiled }
  catch (error) { restore(); throw error }
}
WebAssembly.Instance = new Proxy(Instance, {
  construct(target, args, receiver) {
    if (!compiled || args[0] !== compiled) return Reflect.construct(target, args, receiver)
    try {
      const instance = Reflect.construct(target, args, receiver)
      const memories = Object.values(instance.exports).filter(value => value instanceof WebAssembly.Memory)
      if (memories.length !== 1) throw Error('Expected one codec memory')
      memory = memories[0]
      return instance
    } finally { restore() }
  },
})
const post = self.postMessage.bind(self)
self.postMessage = (message, transfers) => {
  restore()
  return post({ ...message, measuredHeap: memory?.buffer.byteLength }, transfers)
}
