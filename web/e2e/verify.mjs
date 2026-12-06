import { chromium } from 'playwright';

const BASE = (process.env.BASE_URL || 'http://localhost:4321').replace(/\/+$/, '');
const CLOUD_URL = process.env.CLOUD_URL ? process.env.CLOUD_URL.replace(/\/+$/, '') : '';
const FABRIC_URL = process.env.FABRIC_URL ? process.env.FABRIC_URL.replace(/\/+$/, '') : '';
const API_URL = process.env.API_URL ? process.env.API_URL.replace(/\/+$/, '') : '';
const API_QS = API_URL ? `?api=${encodeURIComponent(API_URL)}` : '';
const API_ORIGIN = API_URL || BASE;

const VIEWPORTS = [
  { name: 'phone-portrait', width: 390, height: 844, isMobile: true, hasTouch: true },
  { name: 'phone-landscape', width: 844, height: 390, isMobile: true, hasTouch: true },
  { name: 'tablet-narrow', width: 768, height: 1024, isMobile: true, hasTouch: true },
  { name: 'tablet', width: 820, height: 1180, isMobile: true, hasTouch: true },
  { name: 'laptop', width: 1280, height: 800, isMobile: false, hasTouch: false },
  { name: 'desktop', width: 1440, height: 900, isMobile: false, hasTouch: false },
];

const BANNED_MARKETING_RE =
  /silicon\.openie|joule som|joule corridor|tesilicon|intelligence,?\s+inc|\$380|\$685|\$22m|40[–-]180\s*mW|1\.9M displaced|open interface engineering|47\s*usc\s*302a|302a\(d\)|\b(all-path)\b/i;
const UNAUTH_ONLY_BANNED_RE =
  /\b(sm3|sm4|oscca|kpqc|haetae)\b|p_eq\s*>\s*2\.2|soc\s*<\s*25%/i;
const AMBIENT_RF_MYTH_RE =
  /harvesting the noise floor|unregulated frequencies|unused bands|rf energy harvesting|aem30940|350\s*f supercap/i;
const SECRET_SAUCE_RE =
  /\b(dhebh|dicg|ucb\s*n64|stage-0\s*gate|mol_0[1-8]|scholar\.askdavidc|block64|0\.461\s*bpw|exactbutterfly\w*|pythagorean|227\.6|kulisch|liquid\s+mill|liquid\s+silicon|waios|teios|tei-fabric|tei\s+studio|sel4|microkit|44\s+protection\s+domains|slsarena|wa2ism|\blcc\b|freivalds|hybnet|periodic\s+stack|258\s+primitives|gdsfactory|thrml|crosssim|debenedictis|aether-t|particle\s+tachyon|tachyon|arduino|portenta|openmv|nicla|adafruit|qualcomm|starlink|viasat|hubble\s+network|wiliot|myriota|ast\s+spacemobile|multitech|fdot|ncdot|gdot|scdot|srta|gadc|diu\s+gambit|sbir|suntrax|i-street|cactus\s+compute|liquid\s+ai|\blfm\b|prismml|bonsai|gemma\s*4|prompt\s+api|thinking\s+labs|inkling|ollama|vllm|mei|metheia|mei-voice)\b|metheia\.ai|x-mei-/i;
const NEGATIVE_POSTURING_RE = /\b(anti-pattern|antipattern|brittle|bloated|toy\s+lab|us\s+vs\.?\s+them)\b/i;

const GATED_URLS = CLOUD_URL
  ? [`${BASE}/`, `${BASE}/studio/${API_QS}`, `${BASE}/run/${API_QS}`, `${CLOUD_URL}/`]
  : [`${BASE}/studio/${API_QS}`, `${BASE}/cloud/${API_QS}`, `${BASE}/run/${API_QS}`];

const RESEARCH_URL = FABRIC_URL ? `${FABRIC_URL}/` : `${BASE}/${API_QS}`;
const TARGET_URLS = CLOUD_URL
  ? [...GATED_URLS, `${BASE}/about/${API_QS}`, ...(FABRIC_URL ? [`${FABRIC_URL}/`] : [])]
  : [...GATED_URLS, `${BASE}/${API_QS}`, `${BASE}/about/${API_QS}`];

const issues = [];
const browser = await chromium.launch({ headless: true });

// 1. Unauthenticated viewport sweep: 0 console/4xx errors, 0 overflow, #tei-auth-gate active, 0 password inputs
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
    const isGated = GATED_URLS.includes(url);
    const res = await page.evaluate(() => ({
      overflow: document.documentElement.scrollWidth > window.innerWidth + 2,
      text: document.body.innerText,
      passwordInputs: document.querySelectorAll('input[type="password"]').length,
      hasGate: Boolean(document.getElementById('tei-auth-gate') && !document.getElementById('tei-auth-gate').classList.contains('hidden')),
      mainHidden: Boolean(document.getElementById('tei-authed-main') && document.getElementById('tei-authed-main').classList.contains('hidden')),
    }));
    if (res.overflow) issues.push(`[${cur}] horizontal overflow`);
    if (res.passwordInputs > 0) issues.push(`[${cur}] password input found — must be passwordless only`);
    if (isGated && (!res.hasGate || !res.mainHidden)) {
      issues.push(`[${cur}] expected unauthenticated Console to show #tei-auth-gate and hide #tei-authed-main`);
    }
    if (!isGated && res.hasGate) {
      issues.push(`[${cur}] expected public research page not to show #tei-auth-gate`);
    }
    if (url === RESEARCH_URL && !res.text.includes('A research simulator for estimating energy per operation across compute substrates.')) {
      issues.push(`[${cur}] missing research simulator sentence on ${RESEARCH_URL}`);
    }
    const b = res.text.match(BANNED_MARKETING_RE);
    if (b) issues.push(`[${cur}] banned brand or unverified figure found: ${b[0]}`);
    const ua = res.text.match(UNAUTH_ONLY_BANNED_RE);
    if (ua) issues.push(`[${cur}] sign-in-only profile/threshold exposed while signed out: ${ua[0]}`);
    const m = res.text.match(AMBIENT_RF_MYTH_RE);
    if (m) issues.push(`[${cur}] ambient RF myth match: ${m[0]}`);
    const sec = res.text.match(SECRET_SAUCE_RE);
    if (sec) issues.push(`[${cur}] secret-sauce/internal/brand leak found: ${sec[0]}`);
    const neg = res.text.match(NEGATIVE_POSTURING_RE);
    if (neg) issues.push(`[${cur}] negative/posturing phrase found: ${neg[0]}`);
  }
  if (vp.name === 'desktop') {
    cur = `theme-toggle ${TARGET_URLS[0]}`;
    await page.goto(TARGET_URLS[0], { waitUntil: 'networkidle', timeout: 30000 });
    const t0 = await page.evaluate(() => ({ attr: document.documentElement.getAttribute('data-theme'), bg: getComputedStyle(document.body).backgroundColor }));
    if (t0.attr !== 'dark' || t0.bg !== 'rgb(10, 10, 15)') issues.push(`[${cur}] expected dark theme rgb(10, 10, 15), got ${JSON.stringify(t0)}`);
    await page.click('#theme-toggle');
    await page.waitForFunction(
      () => getComputedStyle(document.body).backgroundColor === 'rgb(250, 251, 252)',
      { timeout: 2500 }
    );
    const t1 = await page.evaluate(() => ({ attr: document.documentElement.getAttribute('data-theme'), bg: getComputedStyle(document.body).backgroundColor }));
    if (t1.attr !== 'light' || t1.bg !== 'rgb(250, 251, 252)') issues.push(`[${cur}] expected light theme rgb(250, 251, 252), got ${JSON.stringify(t1)}`);
    await page.click('#theme-toggle');
    await page.click('#theme-toggle');
    await page.waitForFunction(
      () => getComputedStyle(document.body).backgroundColor === 'rgb(10, 10, 15)',
      { timeout: 2500 }
    );
  }
  await ctx.close();
}

// 2. Verify public /api/models/catalog + /api/security/posture + security headers + unauthenticated backend rejects /api/fleet and /api/portals with 401
{
  const reqCtx = await browser.newContext();
  const secResp = await reqCtx.request.get(`${API_ORIGIN}/api/security/posture`);
  if (secResp.status() !== 200) {
    issues.push(`[backend-security] expected GET ${API_ORIGIN}/api/security/posture -> 200, got ${secResp.status()}`);
  } else {
    const hdrs = secResp.headers();
    if (!(hdrs['x-content-type-options'] || '').includes('nosniff') || !(hdrs['x-frame-options'] || '').includes('DENY')) {
      issues.push(`[backend-security] missing security headers on /api/security/posture: ${JSON.stringify(hdrs)}`);
    }
    const sJson = await secResp.json();
    if (!sJson?.pqc_kat_ok || !sJson?.mldsa65_ok || !sJson?.mlkem768_ok) {
      issues.push(`[backend-security] expected pqc_kat_ok=true, got ${JSON.stringify(sJson)}`);
    }
  }
  const catResp = await reqCtx.request.get(`${API_ORIGIN}/api/models/catalog`);
  if (catResp.status() !== 200) {
    issues.push(`[backend-public] expected GET ${API_ORIGIN}/api/models/catalog -> 200, got ${catResp.status()}`);
  } else {
    const catJson = await catResp.json();
    if (!catJson?.ok || catJson?.count !== 12 || (catJson?.models || []).length !== 12) {
      issues.push(`[backend-public] expected 12 models in /api/models/catalog, got ${JSON.stringify(catJson)}`);
    }
  }
  const modelsResp = await reqCtx.request.get(`${API_ORIGIN}/api/agent/models`);
  if (modelsResp.status() !== 200) {
    issues.push(`[backend-agent] expected GET /api/agent/models -> 200, got ${modelsResp.status()}`);
  } else {
    const mJson = await modelsResp.json();
    if (mJson?.product !== 'ThermoEdge Agent' || SECRET_SAUCE_RE.test(JSON.stringify(mJson))) {
      issues.push(`[backend-agent] /api/agent/models unexpected or leaked: ${JSON.stringify(mJson)}`);
    }
  }
  const gateResp = await reqCtx.request.post(`${API_ORIGIN}/api/agent/gate`, {
    data: { prompt: 'Generate a corridor.kdl manifest with Marker C3 Pro and Beacon C0 Nano' },
  });
  if (gateResp.status() !== 200) {
    issues.push(`[backend-agent] expected POST /api/agent/gate -> 200, got ${gateResp.status()}`);
  } else {
    const gJson = await gateResp.json();
    if (!gJson?.ok || !gJson?.gate?.selected_mode || gJson?.gate?.elapsed_us >= 10000) {
      issues.push(`[backend-agent] unexpected /api/agent/gate response: ${JSON.stringify(gJson)}`);
    }
  }
  const ssrfTurnResp = await reqCtx.request.post(`${API_ORIGIN}/api/agent/turn`, {
    data: { prompt: 'Test SSRF guard', cloud_base_url: 'http://127.0.0.1:8080/v1', cloud_api_key: 'sk-test' },
  });
  if (ssrfTurnResp.status() !== 400) {
    issues.push(`[backend-security] expected /api/agent/turn with loopback cloud_base_url -> 400, got ${ssrfTurnResp.status()}`);
  }
  const pqcTurnResp = await reqCtx.request.post(`${API_ORIGIN}/api/agent/turn`, {
    data: { prompt: 'Generate a PQC ML-DSA-65 signed bundle and CycloneDX SBOM', mode: 'auto' },
  });
  if (pqcTurnResp.status() !== 200) {
    issues.push(`[backend-agent] expected PQC/SBOM turn -> 200, got ${pqcTurnResp.status()}`);
  } else {
    const pJson = await pqcTurnResp.json();
    const pRaw = JSON.stringify(pJson);
    if (!String(pJson?.receipt?.pqc_algorithm || '').includes('ML-DSA-65') || String(pJson?.receipt?.pqc_sig_prefix_hex || '').length !== 48) {
      issues.push(`[backend-agent] missing ML-DSA-65 PQC attestation on receipt: ${JSON.stringify(pJson?.receipt)}`);
    }
    if (SECRET_SAUCE_RE.test(pRaw) || NEGATIVE_POSTURING_RE.test(pRaw)) {
      issues.push(`[backend-agent] PQC/SBOM turn leaked internal/negative token`);
    }
  }
  const oaiResp = await reqCtx.request.post(`${API_ORIGIN}/api/agent/v1/chat/completions`, {
    data: { model: 'thermo-agent-auto', messages: [{ role: 'user', content: 'Size scour_fmcw_radar across TE-Core C0-C4' }] },
  });
  if (oaiResp.status() !== 200) {
    issues.push(`[backend-agent] expected POST /api/agent/v1/chat/completions -> 200, got ${oaiResp.status()}`);
  } else {
    const oJson = await oaiResp.json();
    if (oJson?.object !== 'chat.completion' || (oJson?.x_thermoedge_receipt?.receipt_sha256 || '').length !== 64) {
      issues.push(`[backend-agent] invalid OpenAI drop-in response: ${JSON.stringify(oJson)}`);
    }
  }
  for (const ep of ['/api/fleet', '/api/portals']) {
    const r = await reqCtx.request.get(`${API_ORIGIN}${ep}`);
    if (r.status() !== 401) {
      issues.push(`[backend-gate] expected unauthenticated GET ${API_ORIGIN}${ep} -> 401, got ${r.status()}`);
    }
  }
  await reqCtx.close();
}

// 3. Passwordless Passkey Virtual Authenticator lifecycle -> /cloud/, /studio/, PORTALS (GitHub, Gmail, Dropbox, Custom), CLI PAT, Sign Out, Returning Passkey Sign-In
{
  const ctx = await browser.newContext({ viewport: { width: 1440, height: 900 } });
  const page = await ctx.newPage();
  const cdp = await ctx.newCDPSession(page);
  await cdp.send('WebAuthn.enable');
  await cdp.send('WebAuthn.addVirtualAuthenticator', {
    options: {
      protocol: 'ctap2',
      transport: 'internal',
      hasResidentKey: true,
      hasUserVerification: true,
      isUserVerified: true,
    },
  });

  const testEmail = `pk-${Date.now()}-${Math.floor(Math.random() * 1e6)}@thermoedge.ai`;
  const cloudTarget = CLOUD_URL ? `${CLOUD_URL}/` : `${BASE}/cloud/${API_QS}`;
  let cur = `functional-passkey ${cloudTarget}`;

  page.on('pageerror', (e) => issues.push(`[${cur}] pageerror: ${e.message}`));
  page.on('console', (m) => {
    if (m.type() === 'error') issues.push(`[${cur}] console.error: ${m.text()}`);
  });
  page.on('response', (r) => {
    if (r.status() >= 400) issues.push(`[${cur}] HTTP ${r.status()} ${r.url()}`);
  });

  await page.goto(cloudTarget, { waitUntil: 'networkidle', timeout: 30000 });
  await page.fill('#tei-auth-email', testEmail);
  await page.click('#tei-btn-passkey');

  await page.waitForFunction(
    () => window.__teiAuth && window.__teiAuth.authenticated === true &&
      document.getElementById('tei-authed-main') && !document.getElementById('tei-authed-main').classList.contains('hidden'),
    { timeout: 15000 }
  );
  await page.waitForFunction(
    () => window.__thermoCloudCorridor && window.__thermoCloudCorridor.ready === true,
    { timeout: 15000 }
  );
  const initial = await page.evaluate(() => window.__thermoCloudCorridor.lastRun);
  if (!initial?.ok || initial?.invariance?.h_proc !== 0 || !initial?.raid?.freivalds_p61_caught) {
    issues.push(`[${cur}] expected initial corridor-run PASS with h_proc=0 and freivalds_p61_caught=true`);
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

  // Studio tabs + Portals + Code save
  const studioTarget = `${BASE}/studio/${API_QS}`;
  cur = `functional-studio ${studioTarget}`;
  await page.goto(studioTarget, { waitUntil: 'networkidle', timeout: 30000 });
  await page.waitForFunction(
    () => window.__teiAuth?.authenticated === true && !document.getElementById('tei-authed-main')?.classList.contains('hidden'),
    { timeout: 15000 }
  );

  await page.click('[data-ws="code"]');
  await page.selectOption('#code-template-select', 'ice_fog_v2x');
  await page.waitForFunction(
    () => (window.__teiAppSource && window.__teiAppSource().includes('IMPEDANCE_ICE')),
    { timeout: 10000 }
  );
  await page.click('#btn-code-save-acct');
  await page.waitForFunction(
    () => (document.getElementById('code-state')?.textContent || '').includes('saved to account'),
    { timeout: 10000 }
  );

  // Verify ?ws=code&code= WaveLab handoff hydration
  const handoffUrl = `${BASE}/studio/?ws=code&code=${encodeURIComponent('// custom wavelab demod check\npub const TEST_OK: u32 = 915;\n')}${API_URL ? `&api=${encodeURIComponent(API_URL)}` : ''}`;
  await page.goto(handoffUrl, { waitUntil: 'networkidle', timeout: 30000 });
  await page.waitForFunction(
    () => (window.__teiAppSource && window.__teiAppSource().includes('TEST_OK: u32 = 915')),
    { timeout: 15000 }
  );
  await page.goto(studioTarget, { waitUntil: 'networkidle', timeout: 30000 });
  await page.waitForFunction(
    () => window.__teiAuth?.authenticated === true && !document.getElementById('tei-authed-main')?.classList.contains('hidden'),
    { timeout: 15000 }
  );

  // DATA dataset replay + p_eq <= 1.05 solar gate
  await page.click('[data-ws="data"]');
  await page.selectOption('#data-sample-preset', 'flood_radar');
  await page.click('#btn-data-load-sample');
  await page.waitForFunction(
    () => (document.getElementById('data-rollup')?.textContent || '').includes('cfar-dsp'),
    { timeout: 10000 }
  );
  await page.fill('#data-peq-input', '1.40');
  await page.waitForFunction(
    () => (document.getElementById('data-peq-badge')?.textContent || '').includes('CROP GATED'),
    { timeout: 10000 }
  );
  await page.fill('#data-peq-input', '0.94');

  // Connect GitHub, Gmail, Dropbox & Custom portal inside Studio PORTALS tab and sync
  await page.click('[data-ws="portals"]');
  await page.waitForFunction(
    () => (document.getElementById('ws-portal-quick-grid')?.children.length || 0) >= 6,
    { timeout: 10000 }
  );
  for (const [prov, target, secret] of [
    ['github', 'caltrans/corridors', 'ghp_test_token_1234'],
    ['gmail', testEmail, ''],
    ['dropbox', '/Apps/ThermoEdge/Hwy1', 'sl.dropbox_tok_9876'],
    ['custom', 'https://scada.coastal.gov/webhook', 'bearer_custom_5555'],
  ]) {
    await page.selectOption('#ws-portal-prov', prov);
    await page.fill('#ws-portal-target', target);
    await page.fill('#ws-portal-secret', secret);
    await page.click('#ws-portal-connect-form button[type="submit"]');
    await page.waitForFunction(
      (tgt) => (document.getElementById('ws-portals-active')?.textContent || '').includes(tgt),
      target,
      { timeout: 10000 }
    );
  }
  await page.click('[data-ws-sync-portal]');
  await page.waitForFunction(
    () => (document.getElementById('ws-portals-active')?.textContent || '').includes('sha256:'),
    { timeout: 10000 }
  );

  // AI tab: verify 12 models, joint compute+radio savings, and W0409 guard
  await page.click('[data-ws="ai"]');
  await page.waitForFunction(() => window.__studioAi?.lastEstimate?.tiers?.length === 5, { timeout: 15000 });
  const aiModelCount = await page.locator('#ai-preset option').count();
  if (aiModelCount !== 12) {
    issues.push(`[${cur}] expected 12 model options in #ai-preset, got ${aiModelCount}`);
  }
  await page.selectOption('#ai-preset', 'scour_fmcw_radar');
  await page.waitForFunction(
    () => window.__studioAi?.lastEstimate?.model_preset === 'scour_fmcw_radar' && window.__studioAi?.lastEstimate?.joint_savings_x > 10,
    { timeout: 10000 }
  );
  await page.selectOption('#ai-preset', 'adaptive_cfar_rf');
  await page.uncheck('#ai-cfar');
  await page.waitForFunction(
    () => (document.getElementById('ai-warnings')?.textContent || '').includes('W0409'),
    { timeout: 10000 }
  );
  const studioLeak = await page.evaluate(() => document.body.innerText);
  const sLeak = studioLeak.match(SECRET_SAUCE_RE);
  if (sLeak) issues.push(`[${cur}] secret-sauce/internal/brand leak in Studio tabs: ${sLeak[0]}`);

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

  // FLEET tab
  await page.click('[data-ws="fleet"]');
  await page.waitForFunction(
    () => {
      const t = document.getElementById('fleet-roster')?.textContent || '';
      return t.includes('S0_SURVIVE') && t.includes('Corridor Tag');
    },
    { timeout: 15000 }
  );

  // CLI PAT modal
  await page.click('#tei-nav-keys-btn');
  await page.fill('#tei-token-label', 'e2e-cli-key');
  await page.click('#tei-token-create-form button[type="submit"]');
  await page.waitForFunction(
    () => (document.getElementById('tei-token-new-val')?.textContent || '').startsWith('tei_pat_'),
    { timeout: 10000 }
  );
  const patVal = (await page.textContent('#tei-token-new-val') || '').trim();
  await page.click('#tei-tokens-close');

  // Verify live Cookie CSRF block (403) + SSRF private-IP block (400) using a separate request context
  {
    const cookies = await ctx.cookies();
    const sessCookie = cookies.find((c) => c.name === 'tei_session');
    const secReqCtx = await browser.newContext();
    if (sessCookie) {
      const csrfResp = await secReqCtx.request.post(`${API_ORIGIN}/api/portals`, {
        headers: {
          Cookie: `tei_session=${sessCookie.value}`,
          Origin: 'https://evil.example',
          'Sec-Fetch-Site': 'cross-site',
        },
        data: { provider: 'github', target: 'a/b' },
      });
      if (csrfResp.status() !== 403) {
        issues.push(`[${cur}] expected cross-site cookie CSRF check -> 403, got ${csrfResp.status()}`);
      }
    }
    const ssrfResp = await secReqCtx.request.post(`${API_ORIGIN}/api/portals`, {
      headers: { Authorization: `Bearer ${patVal}` },
      data: { provider: 'custom', target: 'https://169.254.169.254/latest/meta-data' },
    });
    if (ssrfResp.status() !== 400) {
      issues.push(`[${cur}] expected SSRF private-IP target -> 400, got ${ssrfResp.status()}`);
    }
    await secReqCtx.close();
  }

  // Studio header Agent drawer button opens #tei-agent-drawer cleanly with Voice/Video controls
  await page.click('#tei-nav-agent-btn');
  await page.waitForSelector('#tei-agent-drawer:not(.hidden)', { timeout: 5000 });
  const hasVoiceControls = await page.evaluate(() => Boolean(
    document.getElementById('tei-ag-call-btn') &&
    document.getElementById('tei-ag-mic-btn') &&
    document.getElementById('tei-ag-cam-btn') &&
    document.getElementById('tei-ag-screen-btn')
  ));
  if (!hasVoiceControls) issues.push(`[${cur}] missing multimodal voice/video controls inside #tei-agent-drawer`);
  await page.click('#tei-ag-close');

  // Sign Out -> re-locks gate -> Returning Passkey Sign-In (discoverable / empty email!) unlocks cleanly
  await page.click('#tei-nav-logout-btn');
  await page.waitForFunction(
    () => window.__teiAuth?.authenticated === false && !document.getElementById('tei-auth-gate')?.classList.contains('hidden'),
    { timeout: 10000 }
  );

  await page.fill('#tei-auth-email', '');
  await page.click('#tei-btn-passkey');
  await page.waitForFunction(
    () => window.__teiAuth?.authenticated === true && !document.getElementById('tei-authed-main')?.classList.contains('hidden'),
    { timeout: 15000 }
  );

  await ctx.close();
}

await browser.close();

if (issues.length) {
  console.error(`FAIL (${issues.length} issue(s)):\n` + issues.join('\n'));
  process.exit(1);
}
console.log(`tei-fabric-web e2e PASS across ${VIEWPORTS.length} viewports x ${TARGET_URLS.length} URLs + passwordless Passkey, Connected Portals, /cloud/, /studio/ & CLI PAT suites`);
