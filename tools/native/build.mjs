import {editionBuild,assertEditionArtifact} from './edition/build.mjs';
import { cp, mkdir, writeFile, readFile, lstat, readdir, mkdtemp, realpath, rm } from 'node:fs/promises';
import { existsSync } from 'node:fs';
import { resolve, join } from 'node:path';
import { spawn, spawnSync } from 'node:child_process';
import {createHash} from 'node:crypto';
import { tmpdir } from 'node:os';
import { sourceFingerprint, directoryFingerprint } from './source-fingerprint.mjs';
import { rustToolchain } from './toolchain.mjs';
import { buildMacDmg } from './macos-dmg.mjs';
import { renderLicenseDocument } from './license-document.mjs';
import { checkNativeArtifactSize } from './artifact-size.mjs';
import { appleReleaseConfig, appleTool, signMac, notarizeMac, notarizeApp } from './macos-signing.mjs';
import { buildWindowsSetup } from './windows-nsis.mjs';
import { standardWindowsArtifact } from './windows-execution-level.mjs';
import { inspectWindowsSignature, isWindowsSigningConfigured, signWindowsBinary } from './windows-signing.mjs';

const pilot = import.meta.dirname;
const requiredPlatform = process.argv.find(a => a.startsWith('--require-platform='))?.split('=')[1];
if (requiredPlatform && process.platform !== requiredPlatform) throw Error(`Build requires a native ${requiredPlatform} host.`);
const requiredArch = process.argv.find(a=>a.startsWith("--require-arch="))?.split("=")[1];
if (requiredArch && process.arch !== requiredArch) throw new Error(`Build requires a native ${requiredArch} host.`);
const isolated = process.argv.includes('--pilot');
const acceptance = process.argv.includes('--acceptance');
const productionCandidate = process.argv.includes('--production-candidate');
const skipTests = process.argv.includes('--skip-tests');
const signed = process.argv.includes('--signed');
const updateValidation = process.argv.includes('--update-validation');
if(productionCandidate && (!['darwin','win32'].includes(process.platform)||(process.platform==='darwin'&&!signed)||isolated||acceptance||updateValidation||skipTests))throw Error('Production candidates require native Windows or signed macOS builds with production features and all build checks.');
if(updateValidation && !(isolated && signed && process.platform==='darwin'))throw Error('Update validation requires --pilot --signed on macOS');
const automaticMacUpdate = editionBuild.automaticMacUpdate || updateValidation;
if (signed && !['darwin', 'win32'].includes(process.platform)) throw Error('--signed requires macOS or Windows.');
if (isolated && acceptance) throw Error('隔离验证和正常安装验收是不同的构建模式，不能同时启用。');
const readiness=JSON.parse(await readFile(resolve(pilot,'../../src-native/migration-status.json'),'utf8'));
if (!isolated && !acceptance && !productionCandidate && !readiness.productionReady) throw new Error('XwXDeck 原生迁移尚未完整验收。正式构建被阻止；用户人工验收使用 build:native:acceptance，自动化隔离验证使用 build:native:isolated。缺口：'+readiness.blockers.join('；'));
const productName = isolated ? 'XwXDeck Rust Validation' : 'XwX Deck';
const appId = isolated ? 'app.xwxdeck.validation' : 'app.xwxdeck.desktop';
const root = resolve(pilot, '../..');
if (process.platform === 'darwin' && !isolated) await editionBuild.checkDeviceDownloads?.(root);
const initialSource = await sourceFingerprint(root);
const initialGit = spawnSync('git', ['rev-parse', 'HEAD'], { cwd: root, encoding: 'utf8' });
if (initialGit.status !== 0) throw Error('无法确定原生构建来源提交。');
if (acceptance || productionCandidate) {
  const status = spawnSync('git', ['status', '--porcelain=v1'], { cwd: root, encoding: 'utf8' });
  if (status.status !== 0 || status.stdout.trim()) throw Error('正常安装验收包必须从干净提交构建，请先保存当前修改。');
}
const buildMode = isolated ? 'isolated' : acceptance ? 'manual-acceptance' : productionCandidate ? 'production-candidate' : 'production';
const scope = isolated ? 'Isolated validation candidate; production gate remains closed.' : acceptance
  ? 'User-requested installable manual acceptance candidate; normal application identity and data; real-environment acceptance remains pending.'
  : productionCandidate ? 'Production-feature candidate; platform trust is recorded separately; readiness remains unchanged; launch only with an isolated root until all release gates pass.'
  : 'Native release candidate after migration acceptance.';
const packageJson=JSON.parse(await readFile(resolve(root,'package.json'),'utf8'));
const version=updateValidation?process.argv.find(a=>a.startsWith('--validation-version='))?.slice(21):packageJson.version;
if(!version || !/^\d+\.\d+\.\d+$/.test(version))throw Error('Explicit validation version required');
const { cargo, env } = rustToolchain(root);
env.XWX_NATIVE_PILOT = isolated ? '1' : '0';
// rustToolchain supplies the default; keep an explicit isolated build cache.
const windowConfig = JSON.parse(await readFile(resolve(root, process.platform === 'darwin' ? 'src-native/tauri.macos.conf.json' : 'src-native/tauri.conf.json'), 'utf8')).app.windows;
env.TAURI_CONFIG = JSON.stringify({ productName, version, identifier: appId, app: { windows: windowConfig.map(window => ({ ...window, decorations: process.platform === 'darwin' })) } });
function run(command, args) {
  const result = spawnSync(command, args, { cwd: root, env, stdio: 'inherit' });
  if (result.error) throw result.error;
  if (result.status) process.exit(result.status);
}
function runAsync(command, args, capture = false, extraEnv = null) {
  return new Promise((resolveRun, rejectRun) => {
    const child = spawn(command, args, {
      cwd: root,
      env: extraEnv ? { ...env, ...extraEnv } : env,
      stdio: capture ? ['ignore', 'pipe', 'pipe'] : 'inherit',
      windowsHide: true,
    });
    let stdout = '';
    let stderr = '';
    if (capture) {
      child.stdout.on('data', chunk => { stdout += chunk.toString('utf8'); });
      child.stderr.on('data', chunk => { stderr += chunk.toString('utf8'); });
    }
    child.on('error', rejectRun);
    child.on('close', status => resolveRun({ status, stdout, stderr }));
  });
}

async function collectLicenseData() {
  const [metadataRun, baseLicenseTexts, fontLicenseTexts, editMenuSource] = await Promise.all([
    runAsync(cargo, ['metadata', '--locked', '--format-version', '1', '--filter-platform', process.platform === 'win32' ? 'x86_64-pc-windows-msvc' : process.arch === 'arm64' ? 'aarch64-apple-darwin' : 'x86_64-apple-darwin', '--manifest-path', resolve(root, 'src-native/Cargo.toml')], true),
    Promise.all(['LICENSE', 'NOTICE', editionBuild.noticesFile, 'docs/licenses/nsis.txt', 'docs/licenses/magpie-MIT.txt', 'docs/licenses/magpie-community-MIT.txt'].map(async name => ({ label: name, text: await readFile(resolve(root, name), 'utf8') }))),
    Promise.all(['katagami-OFL.txt', 'paper-mono-OFL.txt', 'notosanssc-OFL.txt', 'urbanist-OFL.txt'].map(async name => ({ label: name, text: await readFile(resolve(root, 'assets/fonts', name), 'utf8') }))),
    readFile(resolve(root, 'src/shared/edit-context-menu.browser.js'), 'utf8'),
  ]);
  if (metadataRun.status) throw new Error(metadataRun.stderr);
  const metadata = JSON.parse(metadataRun.stdout);
  const resolved = new Set(metadata.resolve.nodes.map(n => n.id));
  const licenseTexts = [...baseLicenseTexts, ...fontLicenseTexts];
  const notices = ['Katagami Round, Paper Mono, Noto Sans SC, and Urbanist — SIL Open Font License 1.1'];
  const thirdPartyPkgs = metadata.packages.filter(p => resolved.has(p.id) && p.source);
  const cargoLicenseEntries = await Promise.all(thirdPartyPkgs.map(async pkg => {
    const notice = `${pkg.name} ${pkg.version} — ${pkg.license ?? 'see license file'} — ${pkg.repository ?? ''}`;
    const directory = resolve(pkg.manifest_path, '..');
    const names = (await readdir(directory)).filter(n => /^(LICENSE|LICENCE|COPYING|NOTICE)([._-]|$)/i.test(n));
    const texts = [];
    for (const name of names) {
      const source = join(directory, name);
      if ((await lstat(source)).isFile()) texts.push({ label: `${pkg.name} ${pkg.version} / ${name}`, text: await readFile(source, 'utf8') });
    }
    return { notice, texts };
  }));
  for (const item of cargoLicenseEntries) {
    notices.push(item.notice);
    licenseTexts.push(...item.texts);
  }
  const frontendPackages = new Set();
  const pending = ['react', 'react-dom', 'lucide-react', '@base-ui/react', 'clsx', 'tailwind-merge', 'class-variance-authority', 'tailwindcss'];
  while (pending.length) {
    const name = pending.pop();
    if (frontendPackages.has(name)) continue;
    frontendPackages.add(name);
    const directory = resolve(root, 'node_modules', name);
    if (!existsSync(join(directory, 'package.json'))) continue;
    const pkg = JSON.parse(await readFile(join(directory, 'package.json'), 'utf8'));
    notices.push(`${pkg.name} ${pkg.version} — ${typeof pkg.license === 'string' ? pkg.license : JSON.stringify(pkg.license ?? 'see license file')}`);
    pending.push(...Object.keys(pkg.dependencies ?? {}));
    for (const fileName of (await readdir(directory)).filter(n => /^(LICENSE|LICENCE|COPYING|NOTICE|OFL)([._-]|$)/i.test(n))) {
      const file = join(directory, fileName);
      if ((await lstat(file)).isFile()) licenseTexts.push({ label: `${pkg.name} ${pkg.version} / ${fileName}`, text: await readFile(file, 'utf8') });
    }
  }
  return { notices, licenseTexts, editMenuSource };
}

const [, { notices, licenseTexts, editMenuSource }] = await Promise.all([
  (async () => {
    const prep = await runAsync(process.execPath, [resolve(pilot, 'prepare.mjs')]);
    if (prep.status) process.exit(prep.status);
    if (!skipTests) {
      const fonts = await runAsync(process.execPath, [resolve(pilot, 'shared-fonts-test.mjs')]);
      if (fonts.status) process.exit(fonts.status);
    }
  })(),
  collectLicenseData(),
]);
const licensesPath = resolve(root, 'test-results/native-frontend/licenses.html');
const licensesContent = renderLicenseDocument(notices, licenseTexts).replace('</body>', '<script>' + editMenuSource + '</script></body>');
const existingLicenses = await readFile(licensesPath, 'utf8').catch(error => error.code === 'ENOENT' ? null : Promise.reject(error));
if (existingLicenses !== licensesContent) await writeFile(licensesPath, licensesContent);
const [embeddedFrontendSha256, embeddedAssetsSha256] = await Promise.all([
  directoryFingerprint(resolve(root, 'test-results/native-frontend')),
  directoryFingerprint(resolve(root, 'test-results/native-assets')),
]);
const cargoRequestedFeatures=updateValidation?['update-validation']:acceptance?['manual-acceptance']:[];
const cargoFeatureArgs=cargoRequestedFeatures.length?['--features',cargoRequestedFeatures.join(',')]:[];
const useFastProfile=isolated && !signed && !process.argv.includes('--strict-size');
const cargoProfileDir=useFastProfile?'release-fast':'release';
const cargoProfileArgs=useFastProfile?['--profile','release-fast']:['--release'];
run(cargo, ['build', '--locked', ...cargoProfileArgs, '--bin', editionBuild.nativeBinary, ...cargoFeatureArgs, '--manifest-path', resolve(root, 'src-native/Cargo.toml')]);
if (signed && automaticMacUpdate) run(cargo, ['build', '--locked', ...cargoProfileArgs, '--bin', editionBuild.helperBinary, ...cargoFeatureArgs, '--manifest-path', resolve(root, 'src-native/Cargo.toml')]);
await assertEditionArtifact(resolve(env.CARGO_TARGET_DIR,cargoProfileDir,editionBuild.nativeBinary+(process.platform==='win32'?'.exe':'')),root);
const [postFrontendSha256, postAssetsSha256] = await Promise.all([
  directoryFingerprint(resolve(root, 'test-results/native-frontend')),
  directoryFingerprint(resolve(root, 'test-results/native-assets')),
]);
if (embeddedFrontendSha256 !== postFrontendSha256 || embeddedAssetsSha256 !== postAssetsSha256) throw Error('原生编译期间嵌入资源发生变化，未登记候选；请重新构建。');
if (process.platform !== 'darwin') {
  if (process.platform === 'win32') {
    const signWindows = !isolated && (signed || (process.env.XWX_WIN_AUTO_SIGN === '1' && isWindowsSigningConfigured()));
    if (signed && !isWindowsSigningConfigured()) {
      throw Error('Windows --signed build requires configured Authenticode signing (Azure Trusted Signing, PFX, Certificate Store thumbprint, or XWX_WIN_SIGN_COMMAND).');
    }
    const destination = resolve(root, isolated ? 'test-results/native-package' : 'release', 'XwX Deck.exe');
    await mkdir(resolve(destination, '..'), { recursive:true });
    await cp(resolve(env.CARGO_TARGET_DIR, cargoProfileDir+'/'+editionBuild.nativeBinary+'.exe'), destination);
    if (signWindows) {
      await signWindowsBinary(destination, { description: 'XwX Deck', required: true });
    }
    await standardWindowsArtifact(destination);
    const installer = isolated ? null : await buildWindowsSetup({ root, binary: destination, output: resolve(root,'release/XwX Deck Setup.exe'), version, sign: signWindows });
    const [finalSource, bytes] = await Promise.all([
      sourceFingerprint(root),
      readFile(destination),
    ]);
    const signatureInfo = inspectWindowsSignature(destination);
    const commit = spawnSync('git', ['rev-parse', 'HEAD'], { cwd: root, encoding: 'utf8' });
    if (commit.status !== 0 || initialSource.sha256 !== finalSource.sha256 || initialGit.stdout.trim() !== commit.stdout.trim()) {
      throw Error('源码在原生构建期间发生变化，未登记 Windows 候选；请重新构建。');
    }
    const branch = spawnSync('git', ['branch', '--show-current'], { cwd: root, encoding: 'utf8' });
    const status = spawnSync('git', ['status', '--porcelain=v1'], { cwd: root, encoding: 'utf8' });
    if (branch.status !== 0 || status.status !== 0) throw Error('无法核对 Windows 候选来源。');
    const pe = bytes.readUInt32LE(0x3c);
    if (bytes.toString('ascii', pe, pe + 4) !== 'PE\0\0' || bytes.readUInt16LE(pe + 4) !== 0x8664) throw Error('Windows 候选不是原生 x64 PE。');
    const report = {
      platform: process.platform, arch: process.arch,
      version, branch: branch.stdout.trim(), commit: commit.stdout.trim(), dirty: Boolean(status.stdout.trim()), worktree: status.stdout.trim(),
      buildTime: new Date().toISOString(), sourceFingerprint: finalSource.sha256, sourceFileCount: finalSource.fileCount,
      embeddedFrontendSha256, embeddedAssetsSha256,
      candidate: { binary: destination, binaryBytes: bytes.length, binarySha256: createHash('sha256').update(bytes).digest('hex'), architecture: 'x86_64', bundleId: appId,
        signature: signatureInfo.status, signerSubject: signatureInfo.signerSubject, timestamped: signatureInfo.timestamped, integrityLabel: 'medium', externalRuntime: 'Microsoft Edge WebView2 (system installed)' },
      installer, signed: signatureInfo.status === 'Valid' ? 'authenticode' : 'unsigned', sizeBudget: useFastProfile ? { skippedForIsolatedFastProfile: true, bytes: bytes.length } : checkNativeArtifactSize({exeBytes:bytes.length}), buildMode, cargoProfile: cargoProfileDir, validationOnly:updateValidation, candidateOnly:productionCandidate, cargoRequestedFeatures, cargoDefaultFeatures:true, testsSkipped: skipTests, productionReady: readiness.productionReady, installed: false, published: false, scope
    };
    await writeFile(resolve(destination, '..', 'native-build-report.json'), JSON.stringify(report, null, 2) + '\n');
    await writeFile(destination + '.sha256', report.candidate.binarySha256 + '  XwX Deck.exe\n');
    console.log(`Native portable executable: ${destination}`);
  } else console.log('Rust binary compiled.');
  process.exit(0);
}
const output = resolve(root, process.argv.find(a => a.startsWith('--output-directory='))?.slice('--output-directory='.length) ?? ( isolated ? 'test-results/rust-pilot-package' : editionBuild.macOutput));
const app = resolve(output, `${productName}.app`);
await rm(app,{recursive:true,force:true});
await mkdir(resolve(app, 'Contents/MacOS'), { recursive: true });
await mkdir(resolve(app, 'Contents/Resources'), { recursive: true });
await cp(resolve(env.CARGO_TARGET_DIR, cargoProfileDir+'/'+editionBuild.nativeBinary), resolve(app, 'Contents/MacOS/'+editionBuild.nativeBinary));
run('/usr/bin/lipo', [resolve(app, 'Contents/MacOS/'+editionBuild.nativeBinary), '-verify_arch', process.arch === 'arm64' ? 'arm64' : 'x86_64']);
await cp(resolve(root, 'assets/icon.icns'), resolve(app, 'Contents/Resources/icon.icns'));
await writeFile(resolve(app, 'Contents/Info.plist'), `<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleExecutable</key><string>${editionBuild.nativeBinary}</string>
<key>CFBundleIdentifier</key><string>${appId}</string>
<key>CFBundleName</key><string>${productName}</string>
<key>CFBundleDisplayName</key><string>${productName}</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>${version}</string>
<key>CFBundleVersion</key><string>${version}</string>
<key>CFBundleIconFile</key><string>icon.icns</string>
<key>LSMinimumSystemVersion</key><string>12.0</string>
<key>NSHighResolutionCapable</key><true/>
<key>NSAppTransportSecurity</key><dict><key>NSAllowsLocalNetworking</key><true/></dict>
</dict></plist>`);
await writeFile(resolve(app,'Contents/Resources/RUST_DEPENDENCIES.txt'),notices.sort().join('\n')+'\n');
for (const [source,name] of [['LICENSE','LICENSE'],['NOTICE','NOTICE'],[editionBuild.noticesFile,'THIRD_PARTY_NOTICES.md']]) await cp(resolve(root,source),resolve(app,'Contents/Resources',name));
let apple = null, notarization = null;
if (signed) {
  apple = await appleReleaseConfig(root);
  // Sign outside the bundle so the detached updater has no external Info.plist seal.
  if(automaticMacUpdate){
  const helperDirectory = await mkdtemp(join(await realpath(tmpdir()), 'xwx-update-helper-signing-'));
  try {
    const helper = join(helperDirectory, 'update-helper');
    await cp(resolve(env.CARGO_TARGET_DIR, cargoProfileDir+'/'+editionBuild.helperBinary), helper);
    await signMac(helper, apple, true, appId + '.update-helper');
    checkNativeArtifactSize({ helperBytes: (await lstat(helper)).size });
    await mkdir(resolve(app, 'Contents/Helpers'), { recursive: true });
    await cp(helper, resolve(app, 'Contents/Helpers/update-helper'));
  } finally { await rm(helperDirectory, {recursive:true, force:true}); }
  }
  // Fail the resource budget before submitting an oversized bundle to Apple.
  checkNativeArtifactSize({ appBytes: await size(app) });
  await signMac(app, apple, true);
  notarization = { app: await notarizeApp(app, apple, resolve(output, 'app-notarization.json')) };
} else run('/usr/bin/codesign', ['--force', '--deep', '--sign', '-', '--timestamp=none', app]);
run('/usr/bin/codesign', ['--verify', '--deep', '--strict', app]);
const dmg = resolve(output, isolated ? `XwX-Deck-Rust-Pilot-${process.arch}.dmg` : editionBuild.macArtifact(process.arch));
const { compression, layout: dmgLayout } = await buildMacDmg({ root, app, dmg, productName, config: packageJson.nativePackaging.dmg });
if (!useFastProfile) checkNativeArtifactSize({ appBytes: await size(app), dmgBytes: await size(dmg) });
if (signed) {
  await signMac(dmg, apple);
  notarization.dmg = await notarizeMac(dmg, apple, resolve(output, 'dmg-notarization.json'));
  await appleTool('/usr/bin/xcrun', ['stapler', 'staple', dmg]);
  await appleTool('/usr/bin/xcrun', ['stapler', 'validate', dmg]);
  await appleTool('/usr/sbin/spctl', ['--assess', '--type', 'open', '--context', 'context:primary-signature', '--verbose=2', dmg]);
}
run('/usr/bin/hdiutil', ['verify', dmg]);
async function size(path) {
  const info = await lstat(path);
  if (info.isSymbolicLink()) return 0;
  if (!info.isDirectory()) return info.size;
  let bytes = 0;
  for (const name of await readdir(path)) bytes += await size(join(path, name));
  return bytes;
}
async function sha256(path){return createHash('sha256').update(await readFile(path)).digest('hex');}
function inspect(command,args){const result=spawnSync(command,args,{cwd:root,encoding:'utf8'});return {code:result.status,output:(result.stdout+'\n'+result.stderr).trim()};}
async function inventory(path){const entries=[];for(const name of await readdir(path)){const child=join(path,name),info=await lstat(child);if(info.isSymbolicLink())continue;if(info.isDirectory())entries.push(...await inventory(child));else entries.push(child);}return entries;}
const binary=resolve(app,'Contents/MacOS/'+editionBuild.nativeBinary);const files=(await inventory(app)).sort();
const appManifest=await Promise.all(files.map(async path=>({path:path.slice(app.length+1),bytes:(await lstat(path)).size,sha256:await sha256(path)})));
const appSha256=createHash('sha256').update(JSON.stringify(appManifest)).digest('hex');
let baseline=null;
const baselineDmg=resolve(root,editionBuild.macOutput,editionBuild.macArtifact(process.arch));
if(existsSync(baselineDmg)){
  const mount=await mkdtemp(join(await realpath(tmpdir()),'xwxdeck-baseline-mount-'));
  let attached=false;
  try{
    const result=inspect('/usr/bin/hdiutil',['attach','-readonly','-nobrowse','-mountpoint',mount,baselineDmg]);
    if(result.code!==0)throw Error(result.output);attached=true;
    const oldApp=(await readdir(mount)).find(name=>name.endsWith('.app'));if(!oldApp)throw Error('旧 DMG 没有应用目录');
    const directory=join(mount,oldApp),plist=join(directory,'Contents/Info.plist');
    const executable=inspect('/usr/libexec/PlistBuddy',['-c','Print :CFBundleExecutable',plist]).output;
    const oldBinary=join(directory,'Contents/MacOS',executable);
    baseline={dmg:baselineDmg,version:inspect('/usr/libexec/PlistBuddy',['-c','Print :CFBundleShortVersionString',plist]).output,
      binaryBytes:await size(oldBinary),appBytes:await size(directory),dmgBytes:await size(baselineDmg),dmgSha256:await sha256(baselineDmg),architecture:inspect('/usr/bin/lipo',['-archs',oldBinary]).output};
  }catch(error){baseline={dmg:baselineDmg,inspectionError:String(error)};}
  finally{if(attached){const result=inspect('/usr/bin/hdiutil',['detach',mount]);if(result.code!==0)throw Error('旧 DMG 卸载失败：'+result.output);}await rm(mount,{recursive:true});}
}
const git=inspect('git',['rev-parse','HEAD']);const branch=inspect('git',['branch','--show-current']);const worktree=inspect('git',['status','--porcelain=v1']);
const finalSource = await sourceFingerprint(root);
if (initialSource.sha256 !== finalSource.sha256 || initialGit.stdout.trim() !== git.output) throw Error('源码在原生构建期间发生变化，未登记候选。请保留最新改动并重新构建。');
const measurements={platform:process.platform,arch:process.arch,version,branch:branch.output,commit:git.output,worktree:worktree.output,dirty:Boolean(worktree.output),buildTime:new Date().toISOString(),
  sourceFingerprint:finalSource.sha256,sourceFileCount:finalSource.fileCount,
  embeddedFrontendSha256,embeddedAssetsSha256,
  candidate:{app,dmg,binary,appSha256,appManifest,binaryBytes:await size(binary),appBytes:await size(app),dmgBytes:await size(dmg),...(signed && automaticMacUpdate ? {helperBytes:await size(resolve(app,'Contents/Helpers/update-helper'))}:{}),binarySha256:await sha256(binary),dmgSha256:await sha256(dmg),
    architecture:inspect('/usr/bin/lipo',['-archs',binary]).output,bundleId:appId,
    containsNode:files.some(path=>/\/(node|node.exe|libnode[^/]*)$/i.test(path)),containsChromium:files.some(path=>/Electron Framework|Chromium|\.asar$|\.pak$/i.test(path)),
    linkedLibraries:inspect('/usr/bin/otool',['-L',binary]).output,
    signature:inspect('/usr/bin/codesign',['-dv','--verbose=4',app]).output,signatureVerified:inspect('/usr/bin/codesign',['--verify','--deep','--strict',app]).code===0},
  baseline,buildMode,scope,
  validationOnly:updateValidation,candidateOnly:productionCandidate,cargoRequestedFeatures,cargoDefaultFeatures:true,productionReady:readiness.productionReady,compression,dmgLayout,signed:signed?'developer-id':'adhoc',notarized:Boolean(notarization),notarization,
  automaticUpdate:signed && automaticMacUpdate?{format:'signed-notarized-dmg',teamId:apple.teamId,replacement:'atomic-bundle-swap'}:null,installed:false,published:false
};
measurements.sizeBudget = useFastProfile ? { skippedForIsolatedFastProfile: true, appBytes: measurements.candidate.appBytes, dmgBytes: measurements.candidate.dmgBytes } : checkNativeArtifactSize(measurements.candidate);
if(measurements.candidate.containsNode||measurements.candidate.containsChromium)throw Error('原生交付包含禁止的运行时');
await writeFile(dmg + '.sha256', measurements.candidate.dmgSha256 + '  ' + dmg.split('/').at(-1) + '\n');
await writeFile(resolve(output,'native-build-report.json'),JSON.stringify(measurements,null,2)+'\n');
console.log(JSON.stringify(measurements, null, 2));
