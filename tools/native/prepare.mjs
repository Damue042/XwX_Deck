import { mkdir, readdir, readFile, writeFile, mkdtemp, rm } from 'node:fs/promises';
import { dirname, relative, resolve } from 'node:path';
import esbuild from 'esbuild';
import { expandProtocolTable, mergeOfficialModels } from '../build/official-models.mjs';

const pilot = import.meta.dirname;
const root = resolve(pilot, '../..');
const frontend = resolve(root, 'test-results/native-frontend');
const assets = resolve(root, 'test-results/native-assets');
const distRenderer = resolve(root, 'dist/renderer');

// Preserve file mtimes when content is byte-identical so Cargo build.rs and
// tauri-codegen do not re-compress unchanged assets and fonts on every build.
async function writeIfChanged(filePath, content) {
  const next = Buffer.isBuffer(content) ? content : Buffer.from(content, 'utf8');
  const existing = await readFile(filePath).catch(error => (error.code === 'ENOENT' ? null : Promise.reject(error)));
  if (existing && existing.equals(next)) return false;
  await mkdir(dirname(filePath), { recursive: true });
  await writeFile(filePath, next);
  return true;
}

async function syncFiles(targetDir, desiredFiles, { preserve = new Set() } = {}) {
  await mkdir(targetDir, { recursive: true });
  const existingPaths = new Set();
  async function scan(dir) {
    for (const entry of await readdir(dir, { withFileTypes: true })) {
      const full = resolve(dir, entry.name);
      if (entry.isDirectory()) {
        await scan(full);
      } else {
        existingPaths.add(relative(targetDir, full).replaceAll('\\', '/'));
      }
    }
  }
  await scan(targetDir);
  const removals = [];
  for (const rel of existingPaths) {
    if (!desiredFiles.has(rel) && !preserve.has(rel)) {
      removals.push(rm(resolve(targetDir, rel), { force: true }));
    }
  }
  await Promise.all(removals);
  await Promise.all(
    [...desiredFiles.entries()].map(([rel, bytes]) => writeIfChanged(resolve(targetDir, rel), bytes)),
  );
  async function pruneEmpty(dir) {
    const entries = await readdir(dir, { withFileTypes: true });
    for (const entry of entries) {
      if (entry.isDirectory()) await pruneEmpty(resolve(dir, entry.name));
    }
    if (dir !== targetDir && (await readdir(dir)).length === 0) {
      await rm(dir, { recursive: true, force: true });
    }
  }
  await pruneEmpty(targetDir);
}

const fontOrigin = process.platform === 'win32'
  ? 'http://xwx-font.localhost' : 'xwx-font://localhost';

const { createRawTextPlugin } = await import('../../tools/build/raw-text-plugin.mjs');
const { tmpdir } = await import('node:os');
const { pathToFileURL } = await import('node:url');

async function prepareFrontendAndFonts() {
  const [appBundle, bridgeBundle, distEntries, fontEntries] = await Promise.all([
    esbuild.build({
      entryPoints: { app: resolve(root, 'src/renderer/main.tsx') },
      bundle: true,
      platform: 'browser',
      target: ['safari15', 'chrome120'],
      format: 'esm',
      splitting: true,
      outdir: frontend,
      write: false,
      jsx: 'automatic',
      alias: { '@': resolve(root, 'src/renderer') },
      loader: { '.css': 'empty' },
      minify: true,
      sourcesContent: false,
      logLevel: 'warning',
      plugins: [{
        name: 'strip-browser-preview-api',
        setup(build) {
          build.onResolve({ filter: /^\.\/previewApi$/ }, args =>
            args.importer.replaceAll('\\', '/').endsWith('/src/renderer/bridge/api.ts')
              ? { path: 'preview-api-stub', namespace: 'native-strip' }
              : undefined,
          );
          build.onLoad({ filter: /.*/, namespace: 'native-strip' }, () => ({
            contents: "export function createPreviewApi(){throw new Error('Preview API is unavailable in desktop builds.');}",
            loader: 'js',
          }));
        },
      }],
    }),
    esbuild.build({
      entryPoints: [resolve(pilot, 'bridge.ts')],
      outfile: resolve(frontend, 'pilot-bridge.js'),
      write: false,
      define: { __NATIVE_ARCH__: JSON.stringify(process.arch) },
      bundle: true,
      platform: 'browser',
      format: 'iife',
      target: ['safari15', 'chrome120'],
      minify: true,
    }),
    readdir(distRenderer, { withFileTypes: true }),
    readdir(resolve(distRenderer, 'fonts'), { withFileTypes: true }),
  ]);

  const frontendFiles = new Map();
  const staticReads = [];
  for (const entry of distEntries) {
    if (entry.isDirectory()) continue;
    const name = entry.name;
    if ((name.endsWith('.js') || name.endsWith('.js.map')) && name !== 'edition-bootstrap.js') continue;
    staticReads.push(
      readFile(resolve(distRenderer, name)).then(bytes => {
        if (name === 'app.css') {
          frontendFiles.set(name, Buffer.from(bytes.toString('utf8').replaceAll('/fonts/', fontOrigin + '/fonts/'), 'utf8'));
        } else if (name === 'index.html') {
          frontendFiles.set(name, Buffer.from(bytes.toString('utf8').replace('<script type="module"', '<script src="./pilot-bridge.js"></script>\n    <script type="module"'), 'utf8'));
        } else {
          frontendFiles.set(name, bytes);
        }
      }),
    );
  }
  const fontFiles = new Map();
  const fontReads = fontEntries
    .filter(entry => entry.isFile())
    .map(entry => readFile(resolve(distRenderer, 'fonts', entry.name)).then(bytes => fontFiles.set(entry.name, bytes)));

  await Promise.all([...staticReads, ...fontReads]);

  for (const output of appBundle.outputFiles) {
    frontendFiles.set(relative(frontend, output.path).replaceAll('\\', '/'), Buffer.from(output.contents));
  }
  frontendFiles.set('pilot-bridge.js', Buffer.from(bridgeBundle.outputFiles[0].contents));

  await Promise.all([
    // Preserve licenses.html if already generated by build.mjs so build.mjs can update it via writeIfChanged.
    syncFiles(frontend, frontendFiles, { preserve: new Set(['licenses.html']) }),
    syncFiles(resolve(assets, 'fonts'), fontFiles),
  ]);
  console.log('Prepared the production renderer, shared native fonts and a separate Rust bridge.');
}

async function prepareNativeAssets() {
  // Render-only TypeScript runs during compilation; the shipped backend is Rust.
  const temporary = await mkdtemp(resolve(tmpdir(), 'xwx-native-assets-'));
  const moduleFile = resolve(temporary, 'render.mjs');
  await mkdir(assets, { recursive: true });
  try {
    const [, capabilitiesBytes, pricingText, protocolText] = await Promise.all([
      esbuild.build({ entryPoints: [resolve(root, 'tools/build/native-assets.ts')], outfile: moduleFile, bundle: true, platform: 'node', format: 'esm', plugins: [createRawTextPlugin({ sharedFonts: true })] }),
      readFile(resolve(root, 'assets/models-dev-capabilities.json')),
      readFile(resolve(root, 'assets/models-dev-pricing.json'), 'utf8'),
      readFile(resolve(root, 'assets/model-protocols.json'), 'utf8'),
    ]);
    const { normalizeCache, setCatalogPriceRules, renderTapViewerHtml, getPriceRules, OFFICIAL_MODEL_REGISTRY, setupWebsitesFor, CLIENT_DOWNLOADS, supportsModelManagement } = await import(pathToFileURL(moduleFile).href);
    // Never read normal user data during a build. Embed the checked repository
    // catalog so native offline pricing is the same as the retained backend.
    const priceCache = normalizeCache(JSON.parse(pricingText));
    if (!priceCache) throw Error('Bundled model prices are missing or invalid.');
    setCatalogPriceRules(priceCache.rules);
    let viewer = renderTapViewerHtml({ state: { active: false, rootPath: '', sessions: [], traces: [] }, mode: 'live' });
    const themeInit = '\napplyViewerTheme(state.theme);\n';
    const themeProperty = '__XWX_NATIVE_VIEWER_THEME__';
    const themeMarker = '<!--xwx-native-viewer-theme-->';
    if (viewer.split(themeInit).length !== 2 || viewer.includes(themeProperty) || viewer.includes(themeMarker)) {
      throw Error('Native Viewer must contain exactly one original theme bootstrap.');
    }
    viewer = viewer.replace(themeInit, `\nstate.theme=window.${themeProperty}??state.theme;applyViewerTheme(state.theme);\n`);
    const blocks = [...viewer.matchAll(/<(script|style)\b([^>]*)>([\s\S]*?)<\/\1>/gi)];
    const transformedBlocks = await Promise.all(
      blocks.map(async block => {
        if (block[1] === 'script' && /application\/json/.test(block[2])) return null;
        const transformed = await esbuild.transform(block[3], {
          loader: block[1] === 'script' ? 'js' : 'css',
          minify: true,
          legalComments: 'inline',
          target: ['safari15', 'chrome120'],
        });
        return `<${block[1]}${block[2]}>${transformed.code}</${block[1]}>`;
      }),
    );
    for (let index = blocks.length - 1; index >= 0; index--) {
      const replacement = transformedBlocks[index];
      if (replacement === null) continue;
      const block = blocks[index];
      viewer = viewer.slice(0, block.index) + replacement + viewer.slice(block.index + block[0].length);
    }
    if (viewer.split('</head>').length !== 2 || viewer.split(`window.${themeProperty}`).length !== 2) {
      throw Error('Minified native Viewer lost its unique theme bootstrap or document head.');
    }
    viewer = viewer.replace('</head>', `${themeMarker}</head>`);
    if (viewer.split(themeMarker).length !== 2 || viewer.indexOf(themeMarker) > viewer.indexOf(`window.${themeProperty}`)) {
      throw Error('Native Viewer theme must be injected exactly once before its bootstrap.');
    }
    const protocolTable = JSON.parse(protocolText);
    const modelsDev = JSON.parse(capabilitiesBytes.toString('utf8'));
    const smokeFiles = [];
    for (const dir of ['tools/native', 'tools/native/edition']) {
      const entries = await readdir(resolve(root, dir), { withFileTypes: true }).catch(() => []);
      for (const entry of entries) {
        if (entry.isFile() && entry.name.endsWith('-smoke.js')) {
          smokeFiles.push({ name: entry.name, path: `${dir}/${entry.name}` });
        }
      }
    }
    smokeFiles.sort((a, b) => a.name.localeCompare(b.name) || a.path.localeCompare(b.path));
    await Promise.all([
      // Ensure src-native/capabilities exists before Cargo invokes build.rs so
      // tauri_build's `cargo:rerun-if-changed=capabilities` never stays stale.
      mkdir(resolve(root, 'src-native/capabilities'), { recursive: true }),
      writeIfChanged(resolve(assets, 'models-dev-capabilities.json'), capabilitiesBytes),
      writeIfChanged(resolve(assets, 'viewer.html'), viewer),
      writeIfChanged(resolve(assets, 'clients.json'), JSON.stringify(CLIENT_DOWNLOADS.map(client => ({ ...client, modelManagement: supportsModelManagement(client.id) })))),
      writeIfChanged(resolve(assets, 'prices.json'), JSON.stringify(getPriceRules())),
      writeIfChanged(resolve(assets, 'official-models.json'), JSON.stringify(mergeOfficialModels(OFFICIAL_MODEL_REGISTRY, expandProtocolTable(protocolTable, modelsDev.catalog)))),
      writeIfChanged(resolve(assets, 'setup-websites.json'), JSON.stringify(Object.fromEntries(['darwin', 'win32', 'linux'].map(platform => [platform, Object.fromEntries(['arm64', 'x64'].map(arch => [arch, setupWebsitesFor(platform, arch)]))])))),
      writeIfChanged(resolve(assets, 'smoke-manifest.txt'), smokeFiles.map(item => `${item.name}\t${item.path}`).join('\n') + '\n'),
      // Retired capability tables must not remain in the embedded resource set.
      ...['builtin-models.json', 'probed-models.json'].map(retired => rm(resolve(assets, retired), { force: true })),
    ]);
  } finally { await rm(temporary, { recursive: true, force: true }); }
}

await Promise.all([prepareFrontendAndFonts(), prepareNativeAssets()]);
