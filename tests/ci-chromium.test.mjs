import assert from 'node:assert/strict'
import test from 'node:test'
import Reporter from '../scripts/ci-chromium.mjs'

const titles = [
  'abort_terminates_pandoc_worker',
  'writer metadata and repeated native images survive actual per-format readback',
  'blocked synchronous WASM leaves the host heartbeat live across cancellation',
]
function outcome(tests, status = 'passed') {
  const reporter = new Reporter()
  for (const [title, result = 'passed', project = 'chromium'] of tests) {
    reporter.onTestEnd({ title, expectedStatus: 'passed', parent: {project: () => ({name: project})} }, {status: result})
  }
  return reporter.onEnd({status}).status
}

test('all three selected Chromium journeys must execute once and pass', () => {
  const valid = titles.map(title => [title])
  assert.equal(outcome(valid), 'passed')
  assert.equal(outcome(valid, 'failed'), 'failed')
})

test('incomplete Chromium results fail with a diagnostic', t => {
  const diagnostic = t.mock.method(console, 'error', () => {})
  const firstTwo = titles.slice(0, 2).map(title => [title])
  for (const last of [[], [[titles[2], 'skipped']], [[titles[2], 'failed']], [[titles[2], 'passed', 'webkit']],
                      [[titles[1]]], [[titles[2]], [titles[2]]]]) {
    const attempts = [...firstTwo, ...last]
    assert.equal(outcome(attempts), 'failed')
    assert.equal(diagnostic.mock.callCount(), 1)
    assert.deepEqual(diagnostic.mock.calls[0].arguments, [
      'Incomplete critical Chromium results:',
      attempts.map(([title, result = 'passed', project = 'chromium']) => [title, project, 'passed', result]),
    ])
    diagnostic.mock.resetCalls()
  }
})
