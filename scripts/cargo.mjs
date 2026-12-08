import { spawn, spawnSync } from 'node:child_process'
import { readFileSync } from 'node:fs'
import { constants } from 'node:os'
import { fileURLToPath } from 'node:url'

const cwd = fileURLToPath(new URL('../rust/', import.meta.url))
export async function runCargo(args) {
  const config = readFileSync(new URL('../rust/rust-toolchain.toml', import.meta.url), 'utf8')
  const channel = /^channel\s*=\s*"([\d.]+)"$/m.exec(config)?.[1]
  const active = spawnSync('rustup', ['show', 'active-toolchain'], { cwd, encoding: 'utf8' })
  if (!channel || active.status !== 0 || !active.stdout.startsWith(`${channel}-`) || args[0]?.startsWith('+')) {
    throw new Error(`Cargo requires the pinned toolchain ${channel} in ${cwd}. ${active.stderr ?? ''}`)
  }
  const env = { ...process.env, IDMLFLOW_PACKAGE_ROOT: fileURLToPath(new URL('../', import.meta.url)),
    IDMLFLOW_NODE: process.execPath, ...(args[0] === 'run' && args.includes('idmlflow-cli') ? { IDMLFLOW_INVOCATION_DIR: process.cwd() } : {}) }
  const child = spawn('cargo', args, { cwd, stdio: 'inherit', env })
  const listeners = ['SIGINT', 'SIGTERM', 'SIGHUP'].map(signal => {
    const forward = () => child.kill(signal)
    process.on(signal, forward)
    return [signal, forward]
  })
  try {
    return await new Promise((resolve, reject) => {
      child.once('error', reject)
      child.once('exit', (code, signal) => resolve(code ?? 128 + constants.signals[signal]))
    })
  } finally {
    for (const [signal, forward] of listeners) process.off(signal, forward)
  }
}

if (import.meta.main) process.exitCode = await runCargo(process.argv.slice(2))
