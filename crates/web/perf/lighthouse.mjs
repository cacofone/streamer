// Measures the page with Lighthouse on a phone: builds streamer-web, starts it on a free port with its own empty
// configuration, runs Lighthouse several times and checks the median of each category.
//   node lighthouse.mjs [--release] [--runs N] [--url URL]     (--url measures a server that already runs)
import { spawn, spawnSync } from "node:child_process";
import { mkdtempSync } from "node:fs";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

// the lowest median that passes: the speed of one run varies by a point or so
const LIMITS = { performance: 95, accessibility: 100, "best-practices": 100, seo: 100 };
const METRICS = ["first-contentful-paint", "largest-contentful-paint", "total-blocking-time", "cumulative-layout-shift"];

const args = process.argv.slice(2);
const option = (name) => (args.includes(name) ? args[args.indexOf(name) + 1] : undefined);
const release = args.includes("--release");
const runs = Number(option("--runs") ?? 5);
const root = fileURLToPath(new URL("../../..", import.meta.url));
const median = (values) => [...values].sort((a, b) => a - b)[Math.floor(values.length / 2)];

async function freePort() {
  const probe = createServer();
  await new Promise((done) => probe.listen(0, "127.0.0.1", done));
  const { port } = probe.address();
  await new Promise((done) => probe.close(done));
  return port;
}

async function startServer() {
  const build = spawnSync("cargo", ["build", "-p", "cacofone-streamer-web", "--bin", "streamer-web", ...(release ? ["--release"] : [])], { cwd: root, stdio: "inherit" });
  if (build.status !== 0) process.exit(build.status ?? 1);
  const port = await freePort();
  const config = join(mkdtempSync(join(tmpdir(), "lighthouse-")), "config.toml");
  const binary = join(root, "target", release ? "release" : "debug", "streamer-web");
  const server = spawn(binary, ["--listen", `127.0.0.1:${port}`, "--config", config], { cwd: root, stdio: "ignore" });
  const url = `http://localhost:${port}/`;
  for (let tries = 0; tries < 100; tries++) {
    if (await fetch(url).then((r) => r.ok, () => false)) return { server, url };
    await new Promise((done) => setTimeout(done, 200));
  }
  server.kill();
  throw new Error("the server did not start");
}

function measure(url) {
  const cli = fileURLToPath(new URL("node_modules/lighthouse/cli/index.js", import.meta.url));
  const flags = [url, "--output=json", "--output-path=stdout", "--quiet", "--chrome-flags=--headless=new"];
  const run = spawnSync(process.execPath, [cli, ...flags], { encoding: "utf8", maxBuffer: 1 << 28 });
  if (run.status !== 0) throw new Error(`lighthouse failed:\n${run.stderr}`);
  return JSON.parse(run.stdout);
}

const started = option("--url") ? { url: option("--url") } : await startServer();
let failed = false;
try {
  const results = Array.from({ length: runs }, () => measure(started.url));
  console.log(`${started.url}: median of ${runs} runs (${release ? "release" : "debug"} build, phone)`);
  for (const [name, limit] of Object.entries(LIMITS)) {
    const score = median(results.map((r) => Math.round(r.categories[name].score * 100)));
    failed ||= score < limit;
    console.log(`  ${score < limit ? "FAIL" : "ok  "} ${name.padEnd(15)} ${String(score).padStart(3)}  (at least ${limit})`);
  }
  for (const id of METRICS) {
    console.log(`       ${id.padEnd(26)} ${median(results.map((r) => r.audits[id].numericValue)).toFixed(id.startsWith("cumulative") ? 3 : 0)}`);
  }
} finally {
  started.server?.kill();
}
process.exit(failed ? 1 : 0);
