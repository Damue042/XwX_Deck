// Windows Authenticode code-signing helper for XwX Deck executables, installer DLL,
// uninstaller (!uninstfinalize), and final NSIS Setup package.
// Supports Azure Trusted Signing, PKCS#12/PFX, Windows Certificate Store thumbprint,
// and custom command hooks without ever storing or logging secrets.
import { spawnSync } from 'node:child_process';
import { existsSync, readdirSync } from 'node:fs';
import { mkdtemp, rm, writeFile } from 'node:fs/promises';
import { homedir, tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';

const DEFAULT_TIMESTAMP_URL = 'http://timestamp.digicert.com';
const AZURE_TIMESTAMP_URL = 'http://timestamp.acs.microsoft.com';
const PRODUCT_URL = 'https://xwxdeck.com';

function compareVersionsDesc(a, b) {
  const pa = a.split('.').map(part => Number.parseInt(part, 10) || 0);
  const pb = b.split('.').map(part => Number.parseInt(part, 10) || 0);
  const len = Math.max(pa.length, pb.length);
  for (let i = 0; i < len; i++) {
    const diff = (pb[i] ?? 0) - (pa[i] ?? 0);
    if (diff !== 0) return diff;
  }
  return 0;
}

export function findSignTool(env = process.env) {
  if (process.platform !== 'win32') return null;
  const explicit = env.XWX_SIGNTOOL_PATH?.trim();
  if (explicit) {
    if (!existsSync(explicit)) throw Error(`XWX_SIGNTOOL_PATH does not exist: ${explicit}`);
    return resolve(explicit);
  }
  const where = spawnSync('where.exe', ['signtool.exe'], { encoding: 'utf8', windowsHide: true });
  if (where.status === 0) {
    const first = where.stdout.split(/\r?\n/).map(line => line.trim()).find(line => line && existsSync(line));
    if (first) return resolve(first);
  }
  const kitRoot = join(env['ProgramFiles(x86)'] || 'C:/Program Files (x86)', 'Windows Kits/10/bin');
  if (existsSync(kitRoot)) {
    const versions = readdirSync(kitRoot, { withFileTypes: true })
      .filter(entry => entry.isDirectory() && /^\d+\.\d+\.\d+\.\d+$/.test(entry.name))
      .map(entry => entry.name)
      .sort(compareVersionsDesc);
    for (const version of versions) {
      for (const arch of ['x64', 'x86']) {
        const candidate = join(kitRoot, version, arch, 'signtool.exe');
        if (existsSync(candidate)) return resolve(candidate);
      }
    }
  }
  return null;
}

function findAzureCodeSigningDlib(env = process.env) {
  const explicit = (env.XWX_WIN_SIGN_AZURE_DLIB || env.AZURE_TRUSTED_SIGNING_DLIB || '').trim();
  if (explicit) {
    if (!existsSync(explicit)) throw Error(`Azure Trusted Signing dlib does not exist: ${explicit}`);
    return resolve(explicit);
  }
  const nugetRoot = join(homedir(), '.nuget/packages/microsoft.trusted.signing.client');
  if (existsSync(nugetRoot)) {
    const versions = readdirSync(nugetRoot, { withFileTypes: true })
      .filter(entry => entry.isDirectory())
      .map(entry => entry.name)
      .sort(compareVersionsDesc);
    for (const version of versions) {
      for (const arch of ['x64', 'x86']) {
        const candidate = join(nugetRoot, version, 'bin', arch, 'Azure.CodeSigning.Dlib.dll');
        if (existsSync(candidate)) return resolve(candidate);
      }
    }
  }
  return null;
}

export function resolveWindowsSigningConfig(env = process.env) {
  const customCommand = env.XWX_WIN_SIGN_COMMAND?.trim();
  if (customCommand) {
    return { mode: 'command', command: customCommand };
  }
  const azureMetadata = (env.XWX_WIN_SIGN_AZURE_METADATA || env.AZURE_TRUSTED_SIGNING_METADATA || '').trim();
  if (azureMetadata) {
    if (!existsSync(azureMetadata)) throw Error(`Azure Trusted Signing metadata file does not exist: ${azureMetadata}`);
    const dlib = findAzureCodeSigningDlib(env);
    if (!dlib) throw Error('Azure Trusted Signing requires XWX_WIN_SIGN_AZURE_DLIB pointing to Azure.CodeSigning.Dlib.dll.');
    return {
      mode: 'azure-trusted-signing',
      metadata: resolve(azureMetadata),
      dlib,
      timestampUrl: (env.XWX_WIN_TIMESTAMP_URL || AZURE_TIMESTAMP_URL).trim(),
    };
  }
  const pfxPath = env.XWX_WIN_SIGN_PFX_PATH?.trim();
  const pfxBase64 = env.XWX_WIN_SIGN_PFX_BASE64?.trim();
  if (pfxPath || pfxBase64) {
    if (pfxPath && !existsSync(pfxPath)) throw Error(`Windows signing PFX file does not exist: ${pfxPath}`);
    return {
      mode: 'pfx',
      pfxPath: pfxPath ? resolve(pfxPath) : null,
      pfxBase64: pfxBase64 || null,
      password: env.XWX_WIN_SIGN_PFX_PASSWORD ?? '',
      timestampUrl: (env.XWX_WIN_TIMESTAMP_URL || DEFAULT_TIMESTAMP_URL).trim(),
    };
  }
  const thumbprint = env.XWX_WIN_SIGN_THUMBPRINT?.trim();
  if (thumbprint) {
    const cleaned = thumbprint.replace(/\s+/g, '');
    if (!/^[a-fA-F0-9]{40}$|^[a-fA-F0-9]{64}$/.test(cleaned)) {
      throw Error('XWX_WIN_SIGN_THUMBPRINT must be a 40-character SHA-1 or 64-character SHA-256 hex thumbprint.');
    }
    return {
      mode: 'store',
      thumbprint: cleaned,
      store: (env.XWX_WIN_SIGN_STORE || 'My').trim(),
      machineStore: env.XWX_WIN_SIGN_MACHINE_STORE === '1',
      csp: env.XWX_WIN_SIGN_CSP?.trim() || '',
      keyContainer: env.XWX_WIN_SIGN_KEY_CONTAINER?.trim() || '',
      timestampUrl: (env.XWX_WIN_TIMESTAMP_URL || DEFAULT_TIMESTAMP_URL).trim(),
    };
  }
  return null;
}

export function isWindowsSigningConfigured(env = process.env) {
  return Boolean(
    env.XWX_WIN_SIGN_COMMAND?.trim()
    || env.XWX_WIN_SIGN_AZURE_METADATA?.trim()
    || env.AZURE_TRUSTED_SIGNING_METADATA?.trim()
    || env.XWX_WIN_SIGN_PFX_PATH?.trim()
    || env.XWX_WIN_SIGN_PFX_BASE64?.trim()
    || env.XWX_WIN_SIGN_THUMBPRINT?.trim()
  );
}

export function inspectWindowsSignature(filePath) {
  if (process.platform !== 'win32') return { status: 'Unsupported', signerSubject: null, timestamped: false };
  const resolved = resolve(filePath);
  const script = String.raw`[Console]::OutputEncoding=New-Object System.Text.UTF8Encoding($false); Import-Module (Join-Path $PSHOME 'Modules/Microsoft.PowerShell.Security/Microsoft.PowerShell.Security.psd1') -ErrorAction Stop; $s=Get-AuthenticodeSignature -LiteralPath $env:XWX_SIGN_TARGET; @{status=$s.Status.ToString();signerSubject=$(if($s.SignerCertificate){$s.SignerCertificate.Subject}else{$null});timestamped=$([bool]$s.TimeStamperCertificate)}|ConvertTo-Json -Compress`;
  const result = spawnSync('powershell.exe', ['-NoProfile', '-NonInteractive', '-Command', script], {
    encoding: 'utf8',
    windowsHide: true,
    env: { ...process.env, XWX_SIGN_TARGET: resolved },
  });
  if (result.error || result.status !== 0) {
    throw Error(`Unable to inspect Windows Authenticode signature for ${resolved}: ${result.error?.message || result.stderr || result.stdout}`);
  }
  return JSON.parse(result.stdout.trim());
}

export function uninstFinalizeCommand(scriptPath) {
  const nodeBin = process.execPath.replaceAll('"', '$\\"');
  const script = resolve(scriptPath).replaceAll('"', '$\\"');
  return `!uninstfinalize '"${nodeBin}" "${script}" --sign "%1" --description "XwX Deck Uninstaller"'`;
}

function appendTimestampArgs(args, timestampUrl) {
  if (!timestampUrl || timestampUrl.toLowerCase() === 'none') return;
  args.push('/tr', timestampUrl, '/td', 'SHA256');
}

export async function signWindowsBinary(filePath, { description = 'XwX Deck', env = process.env, required = false } = {}) {
  if (process.platform !== 'win32') throw Error('Windows Authenticode signing requires Windows.');
  const target = resolve(filePath);
  if (!existsSync(target)) throw Error(`Cannot sign missing Windows binary: ${target}`);
  const config = resolveWindowsSigningConfig(env);
  if (!config) {
    if (required) {
      throw Error(
        'Windows Authenticode signing was requested, but no signing backend is configured. '
        + 'Set Azure Trusted Signing (XWX_WIN_SIGN_AZURE_METADATA + XWX_WIN_SIGN_AZURE_DLIB), '
        + 'PFX (XWX_WIN_SIGN_PFX_PATH or XWX_WIN_SIGN_PFX_BASE64 + XWX_WIN_SIGN_PFX_PASSWORD), '
        + 'certificate store thumbprint (XWX_WIN_SIGN_THUMBPRINT), or XWX_WIN_SIGN_COMMAND.'
      );
    }
    return { signed: false, mode: 'unsigned', ...inspectWindowsSignature(target) };
  }

  if (config.mode === 'command') {
    const command = config.command.includes('{file}')
      ? config.command.replaceAll('{file}', `"${target}"`)
      : `${config.command} "${target}"`;
    const run = spawnSync('cmd.exe', ['/d', '/s', '/c', command], {
      encoding: 'utf8',
      windowsHide: true,
      env: { ...env, XWX_SIGN_TARGET: target, XWX_SIGN_DESCRIPTION: description },
    });
    if (run.error || run.status !== 0) {
      throw Error(`Custom Windows signing command failed for ${target}: ${run.error?.message || run.stderr || run.stdout}`);
    }
  } else {
    const signtool = findSignTool(env);
    if (!signtool) throw Error('Windows signing requires signtool.exe from Windows 10/11 SDK or XWX_SIGNTOOL_PATH.');
    let tempDir = null;
    try {
      const args = ['sign', '/fd', 'SHA256'];
      if (config.mode === 'azure-trusted-signing') {
        args.push('/v', '/dlib', config.dlib, '/dmdf', config.metadata);
        appendTimestampArgs(args, config.timestampUrl);
      } else if (config.mode === 'pfx') {
        let pfxFile = config.pfxPath;
        if (!pfxFile && config.pfxBase64) {
          tempDir = await mkdtemp(join(tmpdir(), 'xwx-win-sign-'));
          pfxFile = join(tempDir, 'cert.pfx');
          await writeFile(pfxFile, Buffer.from(config.pfxBase64, 'base64'), { mode: 0o600 });
        }
        args.push('/f', pfxFile);
        if (config.password) args.push('/p', config.password);
        args.push('/d', description, '/du', PRODUCT_URL);
        appendTimestampArgs(args, config.timestampUrl);
      } else if (config.mode === 'store') {
        args.push('/sha1', config.thumbprint, '/s', config.store);
        if (config.machineStore) args.push('/sm');
        if (config.csp) args.push('/csp', config.csp);
        if (config.keyContainer) args.push('/kc', config.keyContainer);
        args.push('/d', description, '/du', PRODUCT_URL);
        appendTimestampArgs(args, config.timestampUrl);
      }
      args.push(target);
      const run = spawnSync(signtool, args, { encoding: 'utf8', windowsHide: true, env });
      if (run.error || run.status !== 0) {
        const sanitizedError = (run.error?.message || run.stderr || run.stdout || `exit ${run.status}`)
          .replace(config.password || '\0', '***');
        throw Error(`signtool failed for ${target}: ${sanitizedError}`);
      }
    } finally {
      if (tempDir) await rm(tempDir, { recursive: true, force: true });
    }
  }

  const inspection = inspectWindowsSignature(target);
  const allowUntrustedTestCert = env.XWX_WIN_ALLOW_UNTRUSTED_TEST_CERT === '1';
  if (inspection.status !== 'Valid' && !(allowUntrustedTestCert && inspection.signerSubject)) {
    throw Error(`Signed Windows binary failed Authenticode verification (${inspection.status}): ${target}`);
  }
  return { signed: true, mode: config.mode, ...inspection };
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  const args = process.argv.slice(2);
  const signIdx = args.indexOf('--sign');
  if (signIdx < 0 || !args[signIdx + 1]) {
    console.error('Usage: node tools/native/windows-signing.mjs --sign <file> [--description <text>]');
    process.exit(2);
  }
  const target = args[signIdx + 1];
  const descIdx = args.indexOf('--description');
  const description = descIdx >= 0 && args[descIdx + 1] ? args[descIdx + 1] : 'XwX Deck';
  const result = await signWindowsBinary(target, { description, required: true });
  console.log(JSON.stringify(result));
}
