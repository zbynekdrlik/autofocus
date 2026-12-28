import { defineConfig } from "@playwright/test";
import * as os from "node:os";
import * as path from "node:path";

const port = Number(process.env.AF_PORT ?? 18795);
const program = path.resolve(__dirname, "../../../target/debug/examples/simulated");
const dir = path.join(os.tmpdir(), `autofocus-e2e-${port}`);

export default defineConfig({
  testDir: ".",
  testMatch: "*.spec.ts",
  // One service with one set of settings, so one test after another.
  workers: 1,
  fullyParallel: false,
  forbidOnly: true,
  retries: 0,
  reporter: [["list"]],
  use: { baseURL: `http://127.0.0.1:${port}` },
  webServer: {
    command: `rm -rf ${dir} && mkdir -p ${dir} && printf e2e-key > ${dir}/key && ${program} 127.0.0.1:${port} ${dir} http://127.0.0.1:${port + 1} http://127.0.0.1:${port + 2} ${dir}/key`,
    url: `http://127.0.0.1:${port}/api/status`,
    reuseExistingServer: false,
    timeout: 30_000,
    stdout: "pipe",
    stderr: "pipe",
  },
});
