const required = [
  'abort_terminates_pandoc_worker',
  'composed writers chapter',
  'writer metadata and repeated native images survive actual per-format readback',
  'blocked synchronous WASM leaves the host heartbeat live across cancellation',
]

export default class CriticalChromiumReporter {
  results = []

  onTestEnd(test, result) {
    this.results.push([test.title, test.parent.project()?.name, test.expectedStatus, result.status])
  }

  onEnd(run) {
    const complete = this.results.length === required.length && required.every(title =>
      this.results.some(([name, project, expected, actual]) =>
        name === title && project === 'chromium' && expected === 'passed' && actual === 'passed'))
    if (!complete) console.error('Incomplete critical Chromium results:', this.results)
    return { status: complete ? run.status : 'failed' }
  }
}
