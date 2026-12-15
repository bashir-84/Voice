import { defineConfig } from '@playwright/test';
const port = Number(process.env.VC_TEST_PORT || 25173);
const baseURL = `http://127.0.0.1:${port}`;
export default defineConfig({
  testDir: './tests', testMatch: '**/*.spec.ts',
  use: {baseURL, headless: true, channel: process.env.VC_TEST_BROWSER || undefined},
  webServer: {command: `npm run dev -- --host 127.0.0.1 --port ${port}`, url: baseURL, reuseExistingServer: false},
  reporter: 'list',
});
