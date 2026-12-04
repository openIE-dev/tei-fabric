import { chromium } from 'playwright';

const BASE = (process.env.BASE_URL || 'http://127.0.0.1:4321').replace(/\/+$/, '');
const CLOUD_URL = process.env.CLOUD_URL ? process.env.CLOUD_URL.replace(/\/+$/, '') : '';
const API_URL = process.env.API_URL ? process.env.API_URL.replace(/\/+$/, '') : '';
const API_QS = API_URL ? `?api=${encodeURIComponent(API_URL)}` : '';

const VIEWPORTS = [
  { name: 'phone-portrait', width: 390, height: 844, isMobile: true, hasTouch: true },
  { name: 'phone-landscape', width: 844, height: 390, isMobile: true, hasTouch: true },
  { name: 'tablet-narrow', width: 768, height: 1024, isMobile: true, hasTouch: true },
  { name: 'tablet', width: 820, height: 1180, isMobile: true, hasTouch: true },
  { name: 'laptop', width: 1280, height: 800, isMobile: false, hasTouch: false },
  { name: 'desktop', width: 1440, height: 900, isMobile: false, hasTouch: false },
];

const BANNED_MARKETING_RE =
  /silicon\.openie|joule som|joule corridor|tesilicon|intelligence corp|\$380|\$685|\$22m|40[–-]180\s*mW|1\.9M displaced|open interface engineering/i;
const AMBIENT_RF_MYTH_RE =
  /harvesting the noise floor|unregulated frequencies|unused bands|rf energy harvesting|aem30940|350\s*f supercap/i;

const TARGET_URLS = CLOUD_URL
  ? [
      `${BASE}/`,
      `${BASE}/studio/${API_QS}`,
      `${BASE}/run/${API_QS}`,
      `${BASE}/about/`,
      `${CLOUD_URL}/`,
    ]
  : [
      `${BASE}/studio/${API_QS}`,
      `${BASE}/cloud/${API_QS}`,
      `${BASE}/run/${API_QS}`,
      `${BASE}/about/`,
    ];

const issues = [];
const browser = await chromium.launch({ headless: true });

for (const vp of VIEWPORTS) {
  const ctx = await browser.newContext({
    viewport: { width: vp.width, height: vp.height },
    isMobile: vp.isMobile,
    hasTouch: vp.hasTouch,
  });
  const page = await ctx.newPage();
  let cur = '';
  page.on('pageerror', (e) => issues.push(`[${cur}] pageerror: ${e.message}`));
  page.on('console', (m) => {
    if (m.type() === 'error') issues.push(`[${cur}] console.error: ${m.text()}`);
  });
  page.on('response', (r) => {
    if (r.status() >= 400) issues.push(`[${cur}] HTTP ${r.status()} ${r.url()}`);
  });

  for (const url of TARGET_URLS) {
    cur = `${vp.name} ${url}`;
    await page.goto(url, { waitUntil: 'networkidle', timeout: 30000 });
    const res = await page.evaluate(() => ({
      overflow: document.documentElement.scrollWidth > window.innerWidth + 2,
      text: document.body.innerText,
    }));
    if (res.overflow) issues.push(`[${cur}] horizontal overflow`);
    const b = res.text.match(BANNED_MARKETING_RE);
    if (b) issues.push(`[${cur}] banned marketing/brand match: ${b[0]}`);
    const m = res.text.match(AMBIENT_RF_MYTH_RE);
    if (m) issues.push(`[${cur}] ambient RF myth match: ${m[0]}`);
  }
  await ctx.close();
}

// Functional checks on /cloud/ (or CLOUD_URL)
{
  const ctx = await browser.newContext({ viewport: { width: 1440, height: 900 } });
  const page = await ctx.newPage();
  const cloudTarget = CLOUD_URL ? `${CLOUD_URL}/` : `${BASE}/cloud/${API_QS}`;
  const cur = `functional ${cloudTarget}`;
  page.on('pageerror', (e) => issues.push(`[${cur}] pageerror: ${e.message}`));
  page.on('console', (m) => {
    if (m.type() === 'error') issues.push(`[${cur}] console.error: ${m.text()}`);
  });
  page.on('response', (r) => {
    if (r.status() >= 400) issues.push(`[${cur}] HTTP ${r.status()} ${r.url()}`);
  });

  await page.goto(cloudTarget, { waitUntil: 'networkidle', timeout: 30000 });
  await page.waitForFunction(
    () => window.__thermoCloudCorridor && window.__thermoCloudCorridor.ready === true,
    { timeout: 15000 }
  );
  const initial = await page.evaluate(() => window.__thermoCloudCorridor.lastRun);
  if (!initial?.ok || initial?.invariance?.h_proc !== 0 || !initial?.raid?.freivalds_p61_caught) {
    issues.push(`[${cur}] expected initial corridor-run PASS with h_proc=0 and freivalds_p61_caught=true`);
  }
  if (!Array.isArray(initial?.nodes) || initial.nodes.length < 4 || !initial?.corridor_kdl?.includes('corridor ')) {
    issues.push(`[${cur}] expected >= 4 nodes and corridor.kdl output`);
  }

  // Test E0406 (<960 MHz scan guard)
  await page.check('#cr-scan-sub960');
  await page.click('#corridor-run-btn');
  await page.waitForFunction(
    () => (document.getElementById('corridor-diag')?.textContent || '').includes('E0406'),
    { timeout: 10000 }
  );

  // Test E0407 (Ambient RF DC power guard)
  await page.uncheck('#cr-scan-sub960');
  await page.check('#cr-rf-power');
  await page.click('#corridor-run-btn');
  await page.waitForFunction(
    () => (document.getElementById('corridor-diag')?.textContent || '').includes('E0407'),
    { timeout: 10000 }
  );

  await ctx.close();
}

// Functional checks on /studio/ (AI estimator, Invariance lab, Fleet twin)
{
  const ctx = await browser.newContext({ viewport: { width: 1440, height: 900 } });
  const page = await ctx.newPage();
  const studioTarget = `${BASE}/studio/${API_QS}`;
  const cur = `functional ${studioTarget}`;
  page.on('pageerror', (e) => issues.push(`[${cur}] pageerror: ${e.message}`));
  page.on('console', (m) => {
    if (m.type() === 'error') issues.push(`[${cur}] console.error: ${m.text()}`);
  });
  page.on('response', (r) => {
    if (r.status() >= 400) issues.push(`[${cur}] HTTP ${r.status()} ${r.url()}`);
  });

  await page.goto(studioTarget, { waitUntil: 'networkidle', timeout: 30000 });

  // AI tab
  await page.click('[data-ws="ai"]');
  await page.waitForFunction(
    () => window.__studioAi?.lastEstimate?.tiers?.length === 5,
    { timeout: 15000 }
  );
  await page.selectOption('#ai-preset', 'hybnet_cfar_rf');
  await page.uncheck('#ai-cfar');
  await page.waitForFunction(
    () => (document.getElementById('ai-warnings')?.textContent || '').includes('W0409'),
    { timeout: 10000 }
  );

  // INVARIANCE tab
  await page.click('[data-ws="invariance"]');
  await page.waitForFunction(() => window.__studioInvariance?.ready === true, { timeout: 15000 });
  await page.selectOption('#st-inv-profile', 'cn-guomi');
  await page.waitForFunction(
    () =>
      window.__studioInvariance?.lastReport?.invariance?.crypto_wire_byte === 3 &&
      window.__studioInvariance?.lastReport?.invariance?.h_proc === 0,
    { timeout: 10000 }
  );
  await page.check('#st-inv-tamper');
  await page.waitForFunction(
    () => window.__studioInvariance?.lastReport?.invariance?.h_proc === 1,
    { timeout: 10000 }
  );

  // FLEET tab ([rev-battery] + H_proc=0 corridor twin fallback when 127.0.0.1:9655 absent)
  await page.click('[data-ws="fleet"]');
  await page.waitForFunction(
    () => {
      const t = document.getElementById('fleet-roster')?.textContent || '';
      return t.includes('S0_SURVIVE') && t.includes('Corridor Tag');
    },
    { timeout: 15000 }
  );

  await ctx.close();
}

await browser.close();

if (issues.length) {
  console.error(`FAIL (${issues.length} issue(s)):\n` + issues.join('\n'));
  process.exit(1);
}
console.log(`tei-fabric-web e2e PASS across ${VIEWPORTS.length} viewports x ${TARGET_URLS.length} URLs + /cloud/ & /studio/ functional suites`);
