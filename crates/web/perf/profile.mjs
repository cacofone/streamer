// Profiles the page on a throttled phone while a station plays and prints the functions that use the most CPU.
// A fake speaker cannot report a playing state, so the page gets a stream of events that say "playing" 10 times a
// a second with a moving buffer: the real server state, changed. Starts streamer-web itself (release build).   node profile.mjs [--seconds N] [--slow N] [--device NAME]
// With --device the named speaker really plays the first station, and the CPU of streamer-web is shown beside the page's.
import { spawn, spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import puppeteer from "puppeteer-core";

const args = process.argv.slice(2);
const option = (name, fallback) => (args.includes(name) ? Number(args[args.indexOf(name) + 1]) : fallback);
const seconds = option("--seconds", 30);
const slow = option("--slow", 4);
const device = args.includes("--device") ? args[args.indexOf("--device") + 1] : null;
const root = fileURLToPath(new URL("../../..", import.meta.url));
const wait = (ms) => new Promise((done) => setTimeout(done, ms));

const build = spawnSync("cargo", ["build", "--release", "-p", "cacofone-streamer-web"], { cwd: root, stdio: "inherit" });
if (build.status !== 0) process.exit(build.status ?? 1);
const run = (name, flags) => spawn(join(root, "target", "release", name), flags, { cwd: root, stdio: "ignore" });
const config = join(mkdtempSync(join(tmpdir(), "profile-")), "config.toml");
const web = run("streamer-web", ["--listen", "127.0.0.1:18080", "--config", config, ...(device ? ["-d", device] : [])]);
const browser = await puppeteer.launch({ executablePath: "/usr/bin/google-chrome", headless: true, args: ["--no-sandbox"] });
try {
  await wait(3000);
  const page = await browser.newPage();
  await page.setViewport({ width: 390, height: 844, isMobile: true, hasTouch: true });
  if (!device) await page.evaluateOnNewDocument(() => {
    window.EventSource = class {
      constructor() {
        let tick = 0;
        fetch("/api/state").then((r) => r.json()).then((base) => {
          const speaker = { ...(base.renderers[0] ?? {}), name: "Speaker", active: true, playback: "relay" };
          setInterval(() => {
            const fullness = 40 + (tick++ % 50);
            const now = { ...base.now, phase: "state", state: "playing", title: "Example Radio", fullness, buffer: 100, volume: 30, pause_action: "pause", track: { headline: `Artist ${Math.floor(tick / 100)}`, details: "Song" } };
            this.onmessage?.({ data: JSON.stringify({ ...base, now, renderers: [speaker], playing_url: base.playing_url ?? "x" }) });
          }, 100);
        });
      }
      close() {}
    };
  });
  await page.goto("http://127.0.0.1:18080/");
  const cdp = await page.createCDPSession();
  await cdp.send("Emulation.setCPUThrottlingRate", { rate: slow });
  await page.waitForSelector(".module_station_card__play");
  if (device) {
    await page.evaluate(() => fetch("/api/play/0", { method: "POST", headers: { "x-streamer": "1" } }));
    await wait(20000);
  } else await wait(5000);
  await cdp.send("Profiler.enable");
  await cdp.send("Profiler.setSamplingInterval", { interval: 200 });
  await cdp.send("Profiler.start");
  const used = () => readFileSync(`/proc/${web.pid}/stat`, "utf8").split(") ")[1].split(" ").slice(11, 13).reduce((a, b) => a + Number(b), 0);
  const before = used();
  await wait(seconds * 1000);
  console.log(`streamer-web: ${(((used() - before) / 100 / seconds) * 100).toFixed(1)} % of one core`);
  const { profile } = await cdp.send("Profiler.stop");
  const state = await page.evaluate(() => document.getElementById("deck_player__title")?.textContent);
  const self = new Map();
  const byId = new Map(profile.nodes.map((n) => [n.id, n]));
  profile.samples.forEach((id, i) => {
    const f = byId.get(id).callFrame;
    const name = `${f.functionName || "(anonymous)"} ${f.url.split("/").pop()}:${f.lineNumber + 1}`;
    self.set(name, (self.get(name) ?? 0) + (profile.timeDeltas[i] ?? 0));
  });
  const total = profile.endTime - profile.startTime;
  console.log(`player: ${state}; ${seconds} s at ${slow}x slower CPU, phone size`);
  const idle = ["(idle)", "(program)", "(garbage collector)"];
  const busy = [...self].filter(([n]) => !idle.some((i) => n.startsWith(i))).sort((a, b) => b[1] - a[1]);
  for (const [n, t] of busy.slice(0, 10)) console.log(`${((t / 1000) / seconds).toFixed(1).padStart(7)} ms/s  ${n}`);
  for (const i of idle) console.log(`${(((self.get(`${i} :1`) ?? [...self].filter(([n]) => n.startsWith(i)).reduce((s, [, t]) => s + t, 0)) / total) * 100).toFixed(0).padStart(6)} %     ${i}`);
} finally {
  if (device) await fetch("http://127.0.0.1:18080/api/stop", { method: "POST", headers: { "x-streamer": "1" } }).catch(() => {});
  await browser.close();
  web.kill();
}
