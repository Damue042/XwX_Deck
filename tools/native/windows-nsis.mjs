import { editionBuild } from './edition/build.mjs';
import { createHash } from 'node:crypto';
import { existsSync } from 'node:fs';
import { copyFile, mkdir, mkdtemp, readFile, rename, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { spawnSync } from 'node:child_process';
import { standardWindowsArtifact } from './windows-execution-level.mjs';
import { inspectWindowsSignature, isWindowsSigningConfigured, signWindowsBinary, uninstFinalizeCommand } from './windows-signing.mjs';

// NSIS distribution used by Tauri 2.11.4; verified against its published digest.
const TOOL_SHA256 = 'c7d27f780ddb6cffb4730138cd1591e841f4b7edb155856901cdf5f214394fa1';
const quote = value => String(value).replaceAll('$', '$$').replaceAll('"', '$\\"');
export async function windowsNsis(root) {
  if (process.env.XWX_NSIS_HOME) {
    const home = resolve(process.env.XWX_NSIS_HOME);
    if (!existsSync(join(home, 'makensis.exe'))) throw Error('XWX_NSIS_HOME must contain NSIS 3.11.');
    return home;
  }
  const archive = join(root, 'test-results/nsis-3.11.zip');
  const destination = join(root, 'test-results/nsis-toolchain');
  const home = join(destination, 'nsis-3.11');
  const readyStamp = join(home, '.xwx-nsis-ready');
  await mkdir(dirname(archive), { recursive: true });
  if (!existsSync(archive)) {
    const response = await fetch('https://github.com/tauri-apps/binary-releases/releases/download/nsis-3.11/nsis-3.11.zip', { signal: AbortSignal.timeout(120000) });
    if (!response.ok) throw Error(`NSIS download returned HTTP ${response.status}`);
    const bytes = Buffer.from(await response.arrayBuffer());
    if (createHash('sha256').update(bytes).digest('hex') !== TOOL_SHA256) throw Error('NSIS tool checksum mismatch');
    await writeFile(archive, bytes);
  }
  if (existsSync(join(home, 'makensis.exe'))) {
    const stamp = await readFile(readyStamp, 'utf8').catch(() => '');
    if (stamp.trim() === TOOL_SHA256) return home;
  }
  if (createHash('sha256').update(await readFile(archive)).digest('hex') !== TOOL_SHA256) throw Error('Cached NSIS tool checksum mismatch');
  if (!existsSync(join(home, 'makensis.exe'))) {
    const result = spawnSync('powershell.exe', ['-NoProfile', '-NonInteractive', '-Command', 'Expand-Archive -LiteralPath $env:XWX_NSIS_ARCHIVE -DestinationPath $env:XWX_NSIS_DESTINATION -Force'], { windowsHide: true, encoding: 'utf8', env: { ...process.env, XWX_NSIS_ARCHIVE: archive, XWX_NSIS_DESTINATION: destination } });
    if (result.error || result.status) throw Error(result.error?.message || result.stderr);
  }
  await standardWindowsArtifact(home);
  for (const exe of ['makensis.exe', 'Bin/makensis.exe']) await standardWindowsArtifact(join(home, exe));
  await writeFile(readyStamp, TOOL_SHA256 + '\n');
  return home;
}

const SKIN_DEF = 'LIBRARY XwXSetupSkin\nEXPORTS\nSkin=_Skin@16\nField=_Field@8\nFailure=_Failure@8\nChooseFolder=_ChooseFolder@16\nFolderOpenMilliseconds=_FolderOpenMilliseconds@0\nConfirmCloseRunning=_ConfirmCloseRunning@16\n';

async function resolveSetupSkinDll(root, work) {
  const skinSourcePath = join(root, 'tools/native/windows-setup-skin.cpp');
  const skinSource = await readFile(skinSourcePath);
  const skinCacheKey = createHash('sha256')
    .update('v1\0/LD /MT /O2 /std:c++17 /utf-8 /Brepro /experimental:deterministic\0')
    .update(skinSource)
    .update('\0')
    .update(SKIN_DEF)
    .digest('hex')
    .slice(0, 24);
  const cacheDir = join(root, 'test-results/setup-skin-cache');
  const cachedSkin = join(cacheDir, `XwXSetupSkin-${skinCacheKey}.dll`);
  const skin = join(work, 'XwXSetupSkin.dll');
  if (existsSync(cachedSkin)) {
    await copyFile(cachedSkin, skin);
    return skin;
  }
  // This small Win32 skin belongs to the NSIS installer, never the application runtime.
  const vswhere = join(process.env['ProgramFiles(x86)'] || 'C:/Program Files (x86)', 'Microsoft Visual Studio/Installer/vswhere.exe');
  const installation = spawnSync(vswhere, ['-latest', '-products', '*', '-requires', 'Microsoft.VisualStudio.Component.VC.Tools.x86.x64', '-property', 'installationPath'], { encoding: 'utf8', windowsHide: true });
  if (installation.status || !installation.stdout.trim()) throw Error('Windows Setup requires the MSVC x86 build tools.');
  const vcvars = join(installation.stdout.trim(), 'VC/Auxiliary/Build/vcvars32.bat');
  if (/[&|<>^%]/.test(vcvars)) throw Error('Unsupported MSVC tool path.');
  const configured = spawnSync('cmd.exe', ['/d', '/s', '/c', `""${vcvars}" >nul && set"`], { encoding: 'utf8', windowsHide: true, windowsVerbatimArguments: true });
  if (configured.status) throw Error('Cannot initialize the MSVC x86 compiler.');
  const compilerEnv = { ...process.env };
  for (const line of configured.stdout.split(/\r?\n/)) { const at = line.indexOf('='); if (at > 0) compilerEnv[line.slice(0, at)] = line.slice(at + 1); }
  await writeFile(join(work, 'skin.def'), SKIN_DEF);
  const compiled = spawnSync('cl.exe', ['/nologo', '/LD', '/MT', '/O2', '/std:c++17', '/utf-8', '/Brepro', '/experimental:deterministic', `/pathmap:${root}=/src`, skinSourcePath, `/Fo${join(work, 'skin.obj')}`, `/Fe${skin}`, '/link', `/DEF:${join(work, 'skin.def')}`, 'user32.lib', 'gdi32.lib', 'comctl32.lib', 'uxtheme.lib', 'gdiplus.lib', 'dwmapi.lib', 'ole32.lib', 'shell32.lib', 'uuid.lib', 'advapi32.lib'], { cwd: work, env: compilerEnv, encoding: 'utf8', windowsHide: true });
  await writeFile(join(work, 'skin-build.log'), (compiled.stdout || '') + (compiled.stderr || ''));
  if (compiled.error || compiled.status) throw Error(compiled.error?.message || compiled.stdout + compiled.stderr);
  await mkdir(cacheDir, { recursive: true });
  const tempCache = join(cacheDir, `.skin-${process.pid}-${Date.now()}.tmp`);
  await copyFile(skin, tempCache);
  await rename(tempCache, cachedSkin).catch(() => {});
  return skin;
}

/** Package only the existing Rust/Tauri app. NSIS is the Windows installation engine. */
export async function buildWindowsSetup({ root, binary, output, version, failureFixture = false, includeOptionalWorker = true, sign = false }) {
  if (process.platform !== 'win32') throw Error('Windows Setup requires a Windows host.');
  root = resolve(root); binary = resolve(binary); output = resolve(output);
  if (!/^\d+\.\d+\.\d+$/.test(version)) throw Error('Windows Setup requires a numeric version.');
  const shouldSign = sign === true || (sign === 'auto' && isWindowsSigningConfigured());
  const home = await windowsNsis(root);
  const work = await mkdtemp(join(tmpdir(), 'xwx-setup-build-'));
  await mkdir(work, { recursive: true }); await mkdir(dirname(output), { recursive: true });
  const skin = await resolveSetupSkinDll(root, work);
  if (shouldSign) {
    await signWindowsBinary(skin, { description: 'XwX Deck Setup UI', required: true });
  }
  let template = await readFile(join(root, 'tools/native/windows-setup.nsi'), 'utf8');
  // Local preview installers may carry the pinned optional iPhone worker.
  const worker = join(dirname(binary), 'xwx-device.exe');
  let optionalWorker = '';
  if (includeOptionalWorker && editionBuild.windowsWorkerCatalog && !failureFixture && existsSync(worker)) {
    const catalog = JSON.parse(await readFile(join(root, editionBuild.windowsWorkerCatalog), 'utf8'));
    const expected = catalog['windows-x64-worker'];
    const bytes = await readFile(worker);
    if (bytes.length !== expected?.size || createHash('sha256').update(bytes).digest('hex') !== expected.sha256)
      throw Error('Windows 设备工具与内置清单不一致');
    optionalWorker = [
      'SetOutPath "$LOCALAPPDATA\\XwX Deck\\tool-cache\\' + expected.sha256 + '"',
      'File /oname=xwx-device.exe "' + quote(worker) + '"',
      'IfErrors install_failed',
      'SetOutPath "$INSTDIR"',
    ].join('\n');
  }
  template = template.replace('@@OPTIONAL_WORKER@@', () => optionalWorker);
  const signingScript = join(import.meta.dirname, 'windows-signing.mjs');
  template = template.replace('@@UNINST_FINALIZE@@', () => shouldSign ? uninstFinalizeCommand(signingScript) : '');
  const binarySha256 = createHash('sha256').update(await readFile(binary)).digest('hex');
  const requestedCompressor = (process.env.XWX_NSIS_COMPRESSOR || '').trim().toLowerCase();
  const compressor = requestedCompressor === 'lzma' ? 'lzma' : requestedCompressor === 'bzip2' ? 'bzip2' : 'zlib';
  if (compressor === 'lzma') {
    template = template.replace('SetCompressor zlib', 'SetCompressor lzma');
  } else if (compressor === 'bzip2') {
    template = template.replace('SetCompressor zlib', 'SetCompressor bzip2');
  }
  for (const [key, value] of Object.entries({ OUTPUT: output, BINARY: binary, SKIN: skin, ICON: join(root, 'assets/icon.ico'), VERSION: version, BINARY_SHA256: binarySha256, FAILURE_FIXTURE: failureFixture === 'uninstall' ? '3' : failureFixture === 'registered' ? '2' : failureFixture ? '1' : '0' })) template = template.replaceAll(`@@${key}@@`, quote(value));
  const source = join(work, 'installer.nsi'); await writeFile(source, template);
  const result = spawnSync(join(home, 'makensis.exe'), ['/INPUTCHARSET', 'UTF8', '/V3', source], { windowsHide: true, encoding: 'utf8', maxBuffer: 4 * 1024 * 1024 });
  await writeFile(join(work, 'build.log'), (result.stdout || '') + (result.stderr || ''));
  if (result.error || result.status) throw Error(result.error?.message || (result.stdout || '') + (result.stderr || ''));
  if (shouldSign) {
    await signWindowsBinary(output, { description: 'XwX Deck Setup', required: true });
  }
  await standardWindowsArtifact(output);
  const sig = inspectWindowsSignature(output);
  const bytes = await readFile(output), sha256 = createHash('sha256').update(bytes).digest('hex');
  await writeFile(output + '.sha256', sha256 + '  ' + output.split(/[\\/]/).at(-1) + '\n');
  return { path: output, size: bytes.length, sha256, version, scope: 'per-user', installerType: 'nsis-v1', compressor, signature: sig.status, signerSubject: sig.signerSubject, timestamped: sig.timestamped, integrityLabel: 'medium', binarySha256, failureFixture };
}
