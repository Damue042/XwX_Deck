import esbuild from 'esbuild';
import fs from 'node:fs/promises';
import path from 'node:path';
import { spawn } from 'node:child_process';

const development = process.argv.includes('--development') || process.env.NODE_ENV === 'development';

// A clean output directory is part of the build contract. The packaged app
// includes dist/**/*, so stale renderer files would otherwise silently ship.
await fs.rm('dist', { recursive: true, force: true });
await fs.mkdir('dist/renderer', { recursive: true });

const runCss = () => new Promise((resolveRun, rejectRun) => {
  const cssArgs = ['tools/build/build-renderer-css.mjs', ...(!development ? ['--minify'] : [])];
  const child = spawn(process.execPath, cssArgs, { stdio: 'inherit', windowsHide: true });
  child.on('error', rejectRun);
  child.on('close', code => {
    if (code !== 0) rejectRun(new Error(`renderer-css exited with status ${code}`));
    else resolveRun();
  });
});

// Run JS bundle, Tailwind v4 CSS compilation, edition bootstrap, and static host docs in parallel.
await Promise.all([
  esbuild.build({
    entryPoints: { app: 'src/renderer/main.tsx' },
    bundle: true,
    platform: 'browser',
    target: ['safari15', 'chrome120'],
    format: 'esm',
    splitting: true,
    outdir: 'dist/renderer',
    jsx: 'automatic',
    alias: { '@': path.resolve('src/renderer') },
    loader: { '.css': 'empty' },
    minify: !development,
    sourcemap: development,
    sourcesContent: false,
    logLevel: 'info'
  }),
  runCss(),
  (async () => {
    const edition = await esbuild.build({ stdin: { contents: "export {storageKeys} from './src/shared/edition.ts'", resolveDir: process.cwd() }, bundle: true, platform: 'node', format: 'esm', write: false });
    const { storageKeys } = await import('data:text/javascript;base64,' + Buffer.from(edition.outputFiles[0].text).toString('base64'));
    await fs.writeFile('dist/renderer/edition-bootstrap.js', 'window.__XWX_EDITION_STORAGE__=' + JSON.stringify(storageKeys) + ';');
  })(),
  (async () => {
    const indexHtml = await fs.readFile('src/renderer/index.html', 'utf8');
    const trayHtml = indexHtml
      .replace('<html lang="zh-CN"', '<html data-surface="tray" lang="zh-CN"')
      .replace('<title>XwX Deck</title>', '<title>XwX Deck 托盘菜单</title>');
    const recoveryHtml = indexHtml
      .replace('<html lang="zh-CN"', '<html data-surface="recovery" lang="zh-CN"')
      .replace('<title>XwX Deck</title>', '<title>XwX Deck 无法启动</title>');
    const deviceFloatHtml = indexHtml
      .replace('<html lang="zh-CN"', '<html data-surface="device-float" lang="zh-CN"')
      .replace('<title>XwX Deck</title>', '<title>XwX Deck 真机悬浮窗</title>');
    await Promise.all([
      fs.copyFile('src/renderer/index.html', 'dist/renderer/index.html'),
      fs.writeFile('dist/renderer/tray.html', trayHtml),
      fs.writeFile('dist/renderer/recovery.html', recoveryHtml),
      fs.writeFile('dist/renderer/device-float.html', deviceFloatHtml),
      fs.copyFile('assets/icon-runtime.png', 'dist/renderer/icon-runtime.png'),
    ]);
  })(),
]);
console.log('[renderer] copied index.html and window icon');
console.log('[native] React frontend compiled; backend is Rust.');
