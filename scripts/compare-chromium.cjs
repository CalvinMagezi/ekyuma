#!/usr/bin/env node
// Runs every case in conformance/compare/ in Chromium and writes what happened to
// <case>.chromium.txt. The Rust test `compare` runs the same cases in Ekyuma and holds its answers
// against these files, so the comparison is checked on every change without a browser installed.
//
//   node scripts/compare-chromium.cjs             write the files
//   node scripts/compare-chromium.cjs --check     fail if a file is out of date
//   node scripts/compare-chromium.cjs events      one case
//
// Needs Playwright with its Chromium: npm install playwright && npx playwright install chromium

'use strict';
const fs = require('node:fs');
const http = require('node:http');
const path = require('node:path');
const { chromium } = require('playwright');

const dir = path.join(__dirname, '..', 'conformance', 'compare');
const args = process.argv.slice(2);
const check = args.includes('--check');
const only = args.filter((a) => !a.startsWith('--'));

const serve = () => new Promise((resolve) => {
  const server = http.createServer((req, res) => {
    const name = path.basename(new URL(req.url, 'http://x').pathname);
    const file = path.join(dir, name);
    if (!name.endsWith('.html') || !fs.existsSync(file)) { res.writeHead(404); res.end(); return; }
    res.writeHead(200, { 'content-type': 'text/html; charset=utf-8' });
    res.end(fs.readFileSync(file));
  });
  server.listen(0, '127.0.0.1', () => resolve(server));
});

// One step, as one line. `refused` is a control that is there and cannot be used; `absent` is one a
// person could not find.
async function run(page, step) {
  if ('see' in step) {
    const n = await page.getByText(step.see).filter({ visible: true }).count();
    return `see "${step.see}": ${n ? 'yes' : 'no'}`;
  }
  const verb = ['click', 'fill', 'select', 'check', 'press'].find((v) => v in step);
  const [role, name] = step[verb];
  const said = `${verb} ${role} "${name}"`;
  const found = page.getByRole(role, { name, exact: true });
  const count = await found.count();
  if (count === 0) return `${said}: absent`;
  if (count > 1) return `${said}: ambiguous`;
  const limit = { timeout: 700 };
  try {
    if (verb === 'click') await found.click(limit);
    else if (verb === 'fill') await found.fill(step.text, limit);
    else if (verb === 'select') await found.selectOption({ label: step.option }, limit);
    else if (verb === 'check') await found.setChecked(step.checked, limit);
    else await found.press(step.key, limit);
    return `${said}: done`;
  } catch {
    return `${said}: refused`;
  }
}

(async () => {
  const server = await serve();
  const browser = await chromium.launch();
  let stale = 0;
  const cases = fs.readdirSync(dir).filter((f) => f.endsWith('.html')).map((f) => f.slice(0, -5)).sort();
  for (const name of cases) {
    if (only.length && !only.includes(name)) continue;
    const steps = JSON.parse(fs.readFileSync(path.join(dir, `${name}.steps.json`), 'utf8'));
    const context = await browser.newContext({ viewport: { width: 1280, height: 800 }, locale: 'en-US', timezoneId: 'UTC' });
    const page = await context.newPage();
    const lines = [];
    page.on('console', (m) => { if (m.type() === 'log') lines.push(`log ${m.text()}`); });
    page.on('pageerror', () => lines.push('uncaught error'));
    await page.goto(`http://127.0.0.1:${server.address().port}/${name}.html`);
    await page.waitForTimeout(200);
    for (const step of steps) {
      const at = lines.length;
      const said = await run(page, step);
      await page.waitForTimeout(200);
      lines.splice(at, 0, `> ${said}`);
    }
    await context.close();
    const out = lines.join('\n') + '\n';
    const file = path.join(dir, `${name}.chromium.txt`);
    if (!check) fs.writeFileSync(file, out);
    else if (!fs.existsSync(file) || fs.readFileSync(file, 'utf8') !== out) { console.error(`${name}: out of date`); stale += 1; }
    console.log(`${name}: ${lines.length} lines`);
  }
  await browser.close();
  server.close();
  process.exit(stale ? 1 : 0);
})();
