import { defineConfig } from '@playwright/test'

export default defineConfig({
  testDir: 'tests/browser',
  timeout: 120_000,
  workers: 1,
  projects: [{ name: 'chromium', use: { browserName: 'chromium' } }, { name: 'webkit', use: { browserName: 'webkit' } }],
  use: { baseURL: 'http://127.0.0.1:4179' },
  webServer: { command: 'pnpm exec vite --host 127.0.0.1 --port 4179 --strictPort', port: 4179 },
})
