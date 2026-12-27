// Build a local site preview from the public renderer. All generated assets stay
// in test-results; font sources are shared with the packaged application.
import esbuild from 'esbuild';
import { spawnSync } from 'node:child_process';
import { readFile, writeFile, mkdir, cp, rm } from 'node:fs/promises';
import { resolve, sep } from 'node:path';
import { createRawTextPlugin } from '../build/raw-text-plugin.mjs';
import { validateRealExamples } from './real-example-contract.mjs';
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';

const root = resolve(import.meta.dirname, '../..');
const args = process.argv.slice(2);
const stableArg = args.find(arg => arg === '--stable-release' || arg.startsWith('--stable-release='));
assert.ok(args.every(arg => arg === '--static-downloads' || arg === stableArg), 'Unknown website build argument');
const staticDownloadsMode = args.includes('--static-downloads');
const stableReleaseMode = Boolean(stableArg);
assert.ok(!(staticDownloadsMode && stableReleaseMode), 'Choose either --static-downloads or --stable-release');
const output = resolve(process.env.XWX_SITE_OUTPUT_DIR ?? resolve(root, staticDownloadsMode ? 'test-results/site-static-downloads' : stableReleaseMode ? 'test-results/site-stable-release' : 'test-results/site-preview'));
assert.ok(output.startsWith(resolve(root, 'test-results') + sep), 'Site output must stay in test-results');
const staticDownloads = staticDownloadsMode
  ? (await import('../release/static-downloads.mjs')).validateStaticDownloads(JSON.parse(await readFile(resolve(root, 'web/site/static-downloads.json'), 'utf8')))
  : null;
let stableRelease = null;
if (stableReleaseMode) {
  const { verifyEnvelope } = await import('../release/update-signature.mjs');
  const releasePath = stableArg.includes('=')
    ? resolve(root, stableArg.slice('--stable-release='.length))
    : resolve(root, 'web/site/stable-release.json');
  const [envelope, trust] = await Promise.all([
    readFile(releasePath, 'utf8').then(JSON.parse),
    readFile(resolve(root, 'assets/update-trust.json'), 'utf8').then(JSON.parse),
  ]);
  const manifest = verifyEnvelope(envelope, trust);
  const files = manifest.files.map(file => ({
    ...file,
    target: file.platform === 'darwin' ? 'mac' : file.kind === 'portable' ? 'portable' : 'windows',
  }));
  stableRelease = {
    version: manifest.version,
    tag: manifest.tag,
    files,
    downloads: Object.fromEntries(files.map(file => [file.target, file.url])),
    checksumsUrl: `https://download.xwxdeck.com/releases/${manifest.tag}/checksums.txt`,
  };
}
const assetVersion = async name => createHash('sha256').update(await readFile(resolve(output, name))).digest('hex').slice(0, 12);
const examples = JSON.parse(await readFile(resolve(root, 'web/site/dashboard-examples.json'), 'utf8'));
validateRealExamples(examples);
const sampleTraces = examples.state.traces;
const sampleBytes = Buffer.byteLength(JSON.stringify(sampleTraces));
const period = rows => ({ tokens: rows.reduce((sum, t) => sum + t.usage.totalTokens, 0), costUsd: rows.reduce((sum, t) => sum + (t.costSnapshot?.knownCostUsd ?? 0), 0), costComplete: rows.every(t => t.costSnapshot?.costComplete === true), knownCostRequests: rows.filter(t => t.costSnapshot?.costComplete === true).length });
const dayStart = new Date(); dayStart.setHours(0, 0, 0, 0);
const weekStart = new Date(dayStart); weekStart.setDate(weekStart.getDate() - (weekStart.getDay() + 6) % 7);
const sampleStats = { total: period(sampleTraces), today: period(sampleTraces.filter(t => t.startedAtMs >= +dayStart)), week: period(sampleTraces.filter(t => t.startedAtMs >= +weekStart)), series: [] };
await rm(output, { recursive: true, force: true });
await mkdir(output, { recursive: true });
await esbuild.build({
  entryPoints: [resolve(root, 'web/site/app-entry.tsx')],
  outfile: resolve(output, 'app-preview.js'),
  bundle: true, platform: 'browser', target: ['safari15', 'chrome120'],
  format: 'iife', jsx: 'automatic', minify: true,
  alias: { '@': resolve(root, 'src/renderer') }, loader: { '.css': 'empty' },
  define: { 'process.env.NODE_ENV': '"production"' }, supported: { 'template-literal': false }, logLevel: 'warning',
  plugins: [{ name: 'website-demo-defaults', setup(build) {
    build.onLoad({ filter: /(?:ModelsPage\.tsx|previewApi\.ts|app-entry\.tsx)$/ }, async ({ path }) => {
      const sourcePath = path.replaceAll('\\', '/');
      let contents = await readFile(path, 'utf8');
      const replace = (from, to) => { assert.ok(contents.includes(from), `Website demo entry changed: ${from}`); contents = contents.replace(from, to); };
      if (sourcePath.endsWith('/ModelsPage.tsx')) replace("React.useState<DownloadClientId>('claude')", "React.useState<DownloadClientId>(new URLSearchParams(location.search).get('tour') === '1' ? 'claude' : 'codex')");
      if (sourcePath.endsWith('/previewApi.ts')) {
        if (contents.includes('showThroughput: true,')) replace('showThroughput: true,', 'showThroughput: false,');
        const start = contents.indexOf('  const previewTraceStats =');
        const end = contents.indexOf('  const hasUpdate =', start);
        assert.ok(start >= 0 && end > start, 'Website statistics entry changed');
        contents = contents.slice(0, start) + `  const previewTraceStats = (): ManagerTraceStats => (${JSON.stringify(sampleStats)});\n\n` + contents.slice(end);
      }
      if (sourcePath.endsWith('/site/app-entry.tsx')) replace('traceStorageBytes: 612 * 1024 ** 2, storageText: `612 MB / ${state.traceWarningGB ?? 1} GB`', `traceStorageBytes: ${sampleBytes}, sessions: ${examples.state.sessions.length}, traces: ${sampleTraces.length}, storageText: '${Math.round(sampleBytes / 1024 ** 2)} MB 脱敏示例'`);
      return { contents, loader: path.endsWith('tsx') ? 'tsx' : 'ts' };
    });
  } }],
});
const css = spawnSync(process.execPath, [resolve(root, 'tools/build/build-renderer-css.mjs'), '--minify'], { cwd: root, stdio: 'inherit' });
if (css.status !== 0) throw Error(`Renderer styles failed to build (${css.status ?? css.signal})`);
// Website resources resolve relative to the deployed directory, including project Pages.
const rendererCss = await readFile(resolve(root, 'dist/renderer/app.css'), 'utf8');
await writeFile(resolve(output, 'app.css'), rendererCss.replaceAll('url(/fonts/', 'url(./fonts/'));
await cp(resolve(root, 'web/site/index.html'), resolve(output, 'index.html'));
for (const name of ['site.css', 'fonts.css', 'language.js', 'demo-tour.js']) await cp(resolve(root, 'web/site', name), resolve(output, name));
for (const name of ['_redirects', '_headers']) {
  let routing = await readFile(resolve(root, 'web/site', name), 'utf8');
  if (staticDownloadsMode) {
    // Static downloads do not activate the future automatic update endpoint.
    if (name === '_redirects') routing = routing.split(/\r?\n/).filter(line => !/^\s*\/updates\/stable\/release\.json(?:\s|$)/.test(line)).join('\n');
    else routing = routing.replace(/^\/updates\/(?:\*|stable\/release\.json)\r?\n(?:[ \t]+[^\r\n]*(?:\r?\n|$))*/gm, '');
  }
  if (routing.trim()) await writeFile(resolve(output, name), routing);
}
await cp(resolve(root, 'assets/fonts'), resolve(output, 'fonts'), { recursive: true });
// The renderer emits content-addressed font files referenced by app.css.
await cp(resolve(root, 'dist/renderer/fonts'), resolve(output, 'fonts'), { recursive: true });
// Website-only display face; the packaged application keeps its own fonts.
await cp(resolve(root, 'web/site/fonts'), resolve(output, 'fonts'), { recursive: true });
await esbuild.build({
  entryPoints: [resolve(root, 'web/site/hero-field.tsx')], outfile: resolve(output, 'hero-field.js'),
  bundle: true, platform: 'browser', target: ['safari15', 'chrome120'], format: 'iife', jsx: 'automatic', minify: true,
  define: { 'process.env.NODE_ENV': '"production"' }, logLevel: 'warning',
  plugins: [{ name: 'website-field-no-native-bridge', setup(build) {
    build.onResolve({ filter: /^@\/bridge\/api$/ }, () => ({ path: 'website-platform', namespace: 'website-field' }));
    build.onLoad({ filter: /.*/, namespace: 'website-field' }, () => ({ contents: 'export const isDesktop = () => false;', loader: 'js' }));
  } }],
});
const previewIcon = (await readFile(resolve(output, 'index.html'), 'utf8')).match(/<link rel="icon"[^>]*>/)?.[0] ?? '';
await writeFile(resolve(output, 'app.html'), `<!doctype html>
<html lang="zh-CN" data-theme="day">
<head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><meta name="color-scheme" content="light"><title>XwX Deck 示例预览</title>
${previewIcon}<link rel="stylesheet" href="./app.css?v=${await assetVersion('app.css')}"></head>
<body><div id="root"></div><script src="./app-preview.js?v=${await assetVersion('app-preview.js')}"></script></body></html>
`);
// Curated real requests are reviewed and sanitized before entering the repo.
// This offline build never reads local logs, accounts or credentials.
const viewerModule = await esbuild.build({
  stdin: { contents: "export { renderTapViewerHtml } from './src/renderer/trace/viewerHtml';", resolveDir: root, loader: 'ts' },
  bundle: true, platform: 'node', format: 'esm', write: false, plugins: [createRawTextPlugin({ sharedFonts: true })], logLevel: 'silent'
});
const { renderTapViewerHtml } = await import('data:text/javascript;base64,' + Buffer.from(viewerModule.outputFiles[0].text).toString('base64'));
// Keep the original records intact. Ship only native-style row summaries in the
// initial HTML; the existing viewer loads a selected request on demand.
const detailVersion = createHash('sha256').update(JSON.stringify(sampleTraces)).digest('hex').slice(0, 12);
const detailBase = './request-details/' + detailVersion + '/';
await mkdir(resolve(output, detailBase), { recursive: true });
for (const trace of sampleTraces) {
  await writeFile(resolve(output, detailBase, trace.id + '.json'), JSON.stringify({ traces: [trace] }));
}
const summaryKeys = ['id', 'sessionId', 'physicalSessionId', 'turn', 'logicalTurn', 'mainOrdinal', 'startedAt', 'startedAtMs', 'completedAt', 'durationMs', 'source', 'client', 'provider', 'providerTransition', 'auxiliary', 'subagent', 'subagentInfo', 'compact', 'routedBy', 'usage', 'costSnapshot', 'error', 'clientFirstPrompt'];
const summaries = sampleTraces.map(trace => ({
  ...Object.fromEntries(summaryKeys.filter(key => key in trace).map(key => [key, trace[key]])),
  summaryOnly: true,
  request: Object.fromEntries(['model', 'apiType', 'method', 'path'].filter(key => key in trace.request).map(key => [key, trace.request[key]])),
  response: Object.fromEntries(['statusCode', 'statusMessage', 'protocolEnded', 'bodyEnded'].filter(key => key in trace.response).map(key => [key, trace.response[key]])),
}));
let viewer = renderTapViewerHtml({ mode: 'static', state: { ...examples.state, traces: summaries }, requestDetailBaseUrl: detailBase });
assert.ok(viewer.includes('let explicitRailMode;'), 'Viewer rail preference entry changed');
viewer = viewer.replace('let explicitRailMode;', "let explicitRailMode = 'mini';");
viewer = viewer.replace('<title>Trace 模型请求追踪</title>', '<title>XwX Deck 仪表盘：真实请求脱敏示例</title>');
const capturedDate = new Date(examples.provenance.capturedAt).toLocaleDateString('zh-CN', { timeZone: 'Asia/Shanghai' });
const capturedEnglishDate = new Date(examples.provenance.capturedAt).toLocaleDateString('en-US', { timeZone: 'Asia/Shanghai', year: 'numeric', month: 'short', day: 'numeric' });
viewer = viewer.replace('<div class="top-actions">', '<div class="top-actions"><span class="site-example-label" style="font-size:12px;color:var(--muted)">真实请求，已脱敏　采集于 '+capturedDate+'</span>');
// Website-only language bridge; real conversation contents retain their source language.
viewer = viewer.replace('</body>', `<script>
function applySiteLanguage(language) {
  if (language !== 'zh-CN' && language !== 'en') return;
  applyViewerPreferences({ language });
  document.title = language === 'en' ? 'XwX Deck dashboard: real requests, private information removed' : 'XwX Deck 仪表盘：真实请求脱敏示例';
  document.querySelector('.site-example-label').textContent = language === 'en'
    ? 'Real requests, private information removed · Captured ${capturedEnglishDate}'
    : '真实请求，已脱敏　采集于 ${capturedDate}';
}
applySiteLanguage(new URLSearchParams(location.search).get('lang'));
window.parent.postMessage({ deckViewerReady: true }, location.origin);
addEventListener('message', event => {
  if (event.source === window.parent && event.origin === location.origin) applySiteLanguage(event.data?.deckLanguage);
});
</script></body>`);
viewer = viewer.replace(/<style>[\s\S]*?<\/style>/, css => css.replaceAll('url(/fonts/', 'url(./fonts/'));
await writeFile(resolve(output, 'view.html'), viewer);
await writeFile(resolve(output, 'viewer.html'), viewer); // Keep existing preview links working.
// Keep cached entry documents from combining old demo scripts with a new site.
let indexHtml = await readFile(resolve(output, 'index.html'), 'utf8');
const activeDownloads = stableRelease ?? staticDownloads;
if (activeDownloads) {
  const notice = stableRelease
    ? { 'zh-CN': `当前稳定版 v${stableRelease.version}，已开启应用内自动更新。`, en: `Current stable release v${stableRelease.version} with automatic updates enabled.` }
    : { 'zh-CN': '提供手动下载，自动更新渠道尚未启用。', en: 'Manual downloads are available. Automatic updates are not enabled.' };
  const replaceOnce = (from, to) => {
    assert.equal(indexHtml.split(from).length, 2, `Website download entry changed: ${from}`);
    indexHtml = indexHtml.replace(from, to);
  };
  replaceOnce("const DOWNLOADS = { windows: '', portable: '', mac: '' };", 'const DOWNLOADS = ' + JSON.stringify(activeDownloads.downloads) + ';');
  replaceOnce('const DOWNLOAD_NOTICE = null;', 'const DOWNLOAD_NOTICE = ' + JSON.stringify(notice) + ';');
  for (const file of activeDownloads.files) {
    const pattern = new RegExp(`<a\\b[^>]*data-download="${file.target}"[^>]*>[\\s\\S]*?<\\/a>`, 'g');
    const choices = [...indexHtml.matchAll(pattern)];
    assert.equal(choices.length, 1, 'Expected exactly one download choice: ' + file.target);
    const original = choices[0][0];
    const linked = original.replace(/ aria-disabled="true"/, '').replace(/^(<a\b[^>]*)(>)/, `$1 href="${file.url}"$2`)
      .replace(/(<span\b[^>]*data-download-status)[^>]*>[\s\S]*?<\/span>/, `$1>${file.target === 'mac' ? 'DMG' : 'EXE'}</span>`);
    indexHtml = indexHtml.replace(original, linked);
  }
  replaceOnce('<span data-download-label data-i18n="releaseStatus">查看发布状态</span>', '<span data-download-label data-i18n="chooseDownload">选择下载版本</span>');
  replaceOnce('<p class="dl-msg" role="status" data-i18n="installersUnavailable">Windows 和 Apple Silicon Mac 安装包尚未发布。</p>', `<p class="dl-msg" role="status">${notice['zh-CN']}</p>`);
  replaceOnce('<p class="download-context" hidden></p>', `<p class="download-context" hidden></p>\n            <a class="download-context" data-static-checksums href="${activeDownloads.checksumsUrl}">SHA-256</a>`);
}
for (const name of ['fonts.css', 'site.css', 'hero-field.js', 'language.js', 'demo-tour.js']) {
  indexHtml = indexHtml.replaceAll('./' + name, './' + name + '?v=' + await assetVersion(name));
}
indexHtml = indexHtml.replace('app.html?trace-live=1', 'app.html?v=' + await assetVersion('app.html') + '&amp;trace-live=1');
indexHtml = indexHtml.replace("'view.html'", "'view.html?v=" + await assetVersion('view.html') + "'");
await writeFile(resolve(output, 'index.html'), indexHtml);
await writeFile(resolve(output, 'CNAME'), 'xwxdeck.com\n');
await writeFile(resolve(output, '.nojekyll'), '');
const bytes = (await readFile(resolve(output, 'app-preview.js'))).length + (await readFile(resolve(output, 'app.css'))).length;
console.log(`[site] ${output} (${Math.round(bytes / 1024)} KB of generated renderer/style assets; ${staticDownloadsMode ? 'static manual downloads, automatic updates inactive; ' : stableReleaseMode ? `stable release v${stableRelease.version}, automatic updates active; ` : ''}no deployment)`);
