import assert from 'node:assert/strict';
import { createHash, generateKeyPairSync } from 'node:crypto';
import { spawnSync } from 'node:child_process';
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { signManifest } from '../release/update-signature.mjs';

const root = resolve(import.meta.dirname, '../..');
const temp = await mkdtemp(join(tmpdir(), 'xwx-site-stable-test-'));
const output = resolve(root, 'test-results/site-stable-test-' + process.pid);
try {
  const { privateKey, publicKey } = generateKeyPairSync('ed25519');
  const rawPub = publicKey.export({ format: 'der', type: 'spki' }).subarray(-32).toString('base64');
  const sha = value => createHash('sha256').update(value).digest('hex');
  const version = '1.1.0';
  const tag = `v${version}`;
  const files = [
    ['XwX-Deck-windows-x64-setup.exe', 'windows', 'x64', 'installer'],
    ['XwX-Deck-windows-x64.exe', 'windows', 'x64', 'portable'],
    ['XwX-Deck-mac-arm64.dmg', 'darwin', 'arm64', 'disk-image'],
  ].map(([name, platform, arch, kind]) => {
    const bytes = Buffer.from(`synthetic-${name}`);
    return {
      platform, arch, kind, name,
      url: `https://download.xwxdeck.com/releases/${tag}/${name}`,
      size: bytes.length,
      sha256: sha(bytes),
    };
  });
  const manifest = { schemaVersion: 1, channel: 'release', releaseSeries: 'native-v1', version, tag, files };
  const unsignedPath = join(temp, 'unsigned.json');
  await writeFile(unsignedPath, JSON.stringify(manifest, null, 2));

  // Unsigned manifest must be rejected by --stable-release.
  const rejected = spawnSync(process.execPath, [resolve(root, 'tools/site/build-app-preview.mjs'), `--stable-release=${unsignedPath}`], {
    cwd: root,
    encoding: 'utf8',
    env: { ...process.env, XWX_SITE_OUTPUT_DIR: output },
  });
  assert.notEqual(rejected.status, 0, 'unsigned manifest must be rejected');

  // Verify signature mismatch against production trust file is rejected too.
  const foreignEnvelope = signManifest(manifest, privateKey, 'fixture-key');
  const foreignPath = join(temp, 'foreign-signed.json');
  await writeFile(foreignPath, JSON.stringify(foreignEnvelope, null, 2));
  const untrusted = spawnSync(process.execPath, [resolve(root, 'tools/site/build-app-preview.mjs'), `--stable-release=${foreignPath}`], {
    cwd: root,
    encoding: 'utf8',
    env: { ...process.env, XWX_SITE_OUTPUT_DIR: output },
  });
  assert.notEqual(untrusted.status, 0, 'untrusted key must be rejected');
  assert.ok(rawPub.length > 0);

  // Also verify build-app-preview keeps _redirects and _headers untouched in non-static mode.
  const previewOut = resolve(root, 'test-results/site-stable-preview-check-' + process.pid);
  try {
    const preview = spawnSync(process.execPath, [resolve(root, 'tools/site/build-app-preview.mjs')], {
      cwd: root,
      encoding: 'utf8',
      env: { ...process.env, XWX_SITE_OUTPUT_DIR: previewOut },
    });
    assert.equal(preview.status, 0, preview.stderr);
    const redirects = await readFile(join(previewOut, '_redirects'), 'utf8');
    const headers = await readFile(join(previewOut, '_headers'), 'utf8');
    assert.match(redirects, /^\/updates\/stable\/release\.json\s+https:\/\/download\.xwxdeck\.com\/updates\/stable\/release\.json\s+302/m);
    assert.match(headers, /^\/updates\/\*/m);
  } finally {
    await rm(previewOut, { recursive: true, force: true });
  }

  console.log('PASS stable-release site builder rejects unsigned/untrusted manifests and preserves update routing');
} finally {
  await rm(temp, { recursive: true, force: true });
  await rm(output, { recursive: true, force: true });
}
