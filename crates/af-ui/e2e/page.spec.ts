import { test, expect, Page, APIRequestContext } from "@playwright/test";
import * as http from "node:http";
import { AddressInfo } from "node:net";

let consoleLines: string[] = [];

async function open(page: Page) {
  consoleLines = [];
  page.on("console", (m) => {
    if (m.type() === "error" || m.type() === "warning") consoleLines.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => consoleLines.push(`pageerror: ${e.message}`));
  await page.goto("/");
  await expect(page.locator("#version")).toHaveText(/^v\d+\.\d+\.\d+$/);
  await expect(page.locator("#area")).toBeVisible();
}

const status = async (r: APIRequestContext) => (await r.get("/api/status")).json();
const config = async (r: APIRequestContext) => (await r.get("/api/config")).json();

test.beforeEach(async ({ request }) => {
  expect((await request.put("/api/state", { data: '{"state":"off"}' })).status()).toBe(202);
});

test.afterEach(() => expect(consoleLines).toEqual([]));

test("shows the version and the machine of the service", async ({ page, request }) => {
  await open(page);
  const s = await status(request);
  await expect(page.locator("#version")).toHaveText(`v${s.version}`);
  await expect(page.locator("h1")).toHaveText(`Autofocus ${s.machine.name}`);
});

test("says who sees the camera", async ({ page, request }) => {
  await open(page);
  expect((await status(request)).on_air).toBe("preview");
  await expect(page.locator("#on-air")).toHaveText("Kamera je v náhľade");
});

test("says what goes on in the hall, as Companion and fohmixer tell it", async ({ page, baseURL }) => {
  // As those two answer. The service looks for them where playwright.config.ts says.
  const port = Number(new URL(baseURL!).port);
  let scene = "chvaly";
  const companion = http.createServer((q, a) => {
    a.statusCode = q.url === "/api/custom-variable/scena/value" ? 200 : 404;
    a.end(scene);
  });
  const hands = (open: number, sounding: number) =>
    [1, 2, 3].map((n) => ({ instance: "mbc", label: `Hand${n}`, open: n <= open, sounds: n <= sounding }));
  let speech = hands(0, 0);
  const hub = http.createServer((q, a) => {
    a.statusCode = q.headers.authorization === "Bearer e2e-key" ? 200 : 401;
    if (a.statusCode !== 200) return void a.end();
    const say = () => a.write(`data: ${JSON.stringify({ kind: "speech", speech })}\n\n`);
    say();
    const timer = setInterval(say, 200);
    q.on("close", () => clearInterval(timer));
  });
  const listens = (s: http.Server, at: number) =>
    new Promise<AddressInfo>((done) => s.listen(at, "127.0.0.1", () => done(s.address() as AddressInfo)));
  await open(page);
  await expect(page.locator("#hall")).toHaveCount(0);
  try {
    await Promise.all([listens(companion, port + 1), listens(hub, port + 2)]);
    const line = page.locator("#hall");
    await expect(line).toHaveText("Scéna chvaly · mikrofóny sú zatvorené", { timeout: 12_000 });
    scene = "kazen";
    speech = hands(2, 1);
    await expect(line).toHaveText("Scéna kazen · otvorené mikrofóny: 2, hovorí sa do: 1");
  } finally {
    for (const s of [companion, hub]) {
      s.close();
      s.closeAllConnections();
    }
  }
  // Nobody tells it any more, and nothing is wrong with autofocus.
  await expect(page.locator("#hall")).toHaveCount(0, { timeout: 12_000 });
  await expect(page.locator("#problem")).toHaveCount(0);
});

test("the switch starts and stops the lens", async ({ page, request }) => {
  await open(page);
  const toggle = page.getByRole("switch");
  await expect(toggle).toHaveAttribute("aria-checked", "false");
  await expect(page.locator("#activity")).toHaveText("Vypnuté, objektív sa nehýbe");

  await toggle.click();
  await expect(toggle).toHaveAttribute("aria-checked", "true");
  await expect(page.locator("#activity")).toHaveClass(/holding|searching/);
  expect((await status(request)).state).toBe("on");
  // The simulated subject walks, so the lens has to follow.
  await expect.poll(async () => (await status(request)).autofocus.moves, { timeout: 15_000 }).toBeGreaterThan(3);

  await toggle.click();
  await expect(page.locator("#activity")).toHaveText("Vypnuté, objektív sa nehýbe");
  const moves = (await status(request)).autofocus.moves;
  await page.waitForTimeout(1500);
  expect((await status(request)).autofocus.moves).toBe(moves);
});

test("says when the followed person is not known by the face yet", async ({ page, request }) => {
  await open(page);
  const line = page.locator("#unknown");
  await expect(line).toHaveCount(0);
  await page.getByRole("switch").click();
  await expect(line).toHaveText(
    "Tohto človeka si ešte nepamätám. Keď je otočený ku kamere, vyber ho znova tlačidlom HFR.",
    { timeout: 8_000 },
  );
  const s = await status(request);
  expect(s.hint).toContain("not known by the face");
  expect(s.health).not.toBe("bad");
  await expect(page.locator("#problem")).toHaveCount(0);
  // Known now, and the line goes by itself.
  await expect(line).toHaveCount(0, { timeout: 8_000 });
});

test("a dragged area is saved and stays after a reload", async ({ page, request }) => {
  await open(page);
  await page.locator("#centre").click();
  await expect(page.locator("#centre")).toBeEnabled();
  const before = (await config(request)).area;
  const box = (await page.locator("#area").boundingBox())!;
  const scale = 1920 / (await page.locator("#picture").boundingBox())!.width;
  const [x, y] = [box.x + box.width / 2, box.y + box.height / 2];
  await page.mouse.move(x, y);
  await page.mouse.down();
  await page.mouse.move(x - 60, y - 40, { steps: 5 });
  await page.mouse.up();
  await expect.poll(async () => (await config(request)).area.x).not.toBe(before.x);
  const after = (await config(request)).area;
  expect(Math.abs(before.x - after.x - 60 * scale)).toBeLessThan(4);
  expect(Math.abs(before.y - after.y - 40 * scale)).toBeLessThan(4);
  expect([after.width, after.height]).toEqual([before.width, before.height]);

  const style = await page.locator("#area").getAttribute("style");
  await page.reload();
  await expect(page.locator("#area")).toHaveAttribute("style", style!);
});

test("the size buttons change the saved area", async ({ page, request }) => {
  await open(page);
  await page.locator("#centre").click();
  await expect(page.locator("#smaller")).toBeEnabled();
  const before = (await config(request)).area;
  await page.locator("#smaller").click();
  await expect.poll(async () => (await config(request)).area.width).toBe(Math.round(before.width * 0.8));
  await expect(page.locator("#bigger")).toBeEnabled();
  await page.locator("#bigger").click();
  await expect.poll(async () => (await config(request)).area.width).toBe(before.width);
});

test("a change made elsewhere is shown and not overwritten", async ({ page, request }) => {
  await open(page);
  const read = await request.get("/api/config");
  const other = { ...(await read.json()), max_travel: 0.1 };
  const put = await request.put("/api/config", { data: other, headers: { "if-match": read.headers()["etag"] } });
  expect(put.ok()).toBeTruthy();
  await page.locator("#smaller").click();
  await expect(page.locator("#message")).toContainText("Neuložené");
  expect(await config(request)).toEqual(other);
  // The refused save is the browser's own console line, not the page's.
  consoleLines = consoleLines.filter((l) => !l.includes("412"));
});
