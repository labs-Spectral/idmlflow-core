import assert from 'node:assert/strict'
import test from 'node:test'
import Reporter from '../scripts/ci-chromium.mjs'

const titles = [
  'abort_terminates_pandoc_worker',
  'writer metadata and repeated native images survive actual per-format readback',
  'blocked synchronous WASM leaves the host heartbeat live across cancellation',
  'composed writers chapter',
]
function outcome(tests, status = 'passed') {
  const reporter = new Reporter()
  for (const [title, result = 'passed', project = 'chromium'] of tests) {
    reporter.onTestEnd({ title, expectedStatus: 'passed', parent: {project: () => ({name: project})} }, {status: result})
  }
  return reporter.onEnd({status}).status
}

test('all selected Chromium journeys must execute once and pass', () => {
  const valid = titles.map(title => [title])
  assert.equal(outcome(valid), 'passed')
  assert.equal(outcome(valid, 'failed'), 'failed')
})

test('incomplete Chromium results fail with a diagnostic', t => {
  const diagnostic = t.mock.method(console, 'error', () => {})
  const prefix = titles.slice(0, -1).map(title => [title])
  const last = titles.at(-1)
  for (const ending of [[], [[last, 'skipped']], [[last, 'failed']], [[last, 'passed', 'webkit']],
                        [[titles[1]]], [[last], [last]]]) {
    const attempts = [...prefix, ...ending]
    assert.equal(outcome(attempts), 'failed')
    assert.equal(diagnostic.mock.callCount(), 1)
    assert.deepEqual(diagnostic.mock.calls[0].arguments, [
      'Incomplete critical Chromium results:',
      attempts.map(([title, result = 'passed', project = 'chromium']) => [title, project, 'passed', result]),
    ])
    diagnostic.mock.resetCalls()
  }
})
