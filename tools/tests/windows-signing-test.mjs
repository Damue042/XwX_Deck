import assert from 'node:assert/strict';
import { mkdtemp, writeFile, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import {
  isWindowsSigningConfigured,
  resolveWindowsSigningConfig,
  uninstFinalizeCommand,
} from '../native/windows-signing.mjs';

const emptyEnv = {};
assert.equal(isWindowsSigningConfigured(emptyEnv), false);
assert.equal(resolveWindowsSigningConfig(emptyEnv), null);

const tempDir = await mkdtemp(join(tmpdir(), 'xwx-win-sign-test-'));
try {
  const fakePfx = join(tempDir, 'cert.pfx');
  const fakeDlib = join(tempDir, 'Azure.CodeSigning.Dlib.dll');
  const fakeMeta = join(tempDir, 'metadata.json');
  await writeFile(fakePfx, 'fixture');
  await writeFile(fakeDlib, 'fixture');
  await writeFile(fakeMeta, '{}');

  const azureEnv = {
    XWX_WIN_SIGN_AZURE_METADATA: fakeMeta,
    XWX_WIN_SIGN_AZURE_DLIB: fakeDlib,
  };
  assert.equal(isWindowsSigningConfigured(azureEnv), true);
  assert.equal(resolveWindowsSigningConfig(azureEnv).mode, 'azure-trusted-signing');
  assert.equal(resolveWindowsSigningConfig(azureEnv).timestampUrl, 'http://timestamp.acs.microsoft.com');

  const pfxEnv = {
    XWX_WIN_SIGN_PFX_PATH: fakePfx,
    XWX_WIN_SIGN_PFX_PASSWORD: 'test-password',
  };
  assert.equal(isWindowsSigningConfigured(pfxEnv), true);
  assert.equal(resolveWindowsSigningConfig(pfxEnv).mode, 'pfx');
  assert.equal(resolveWindowsSigningConfig(pfxEnv).timestampUrl, 'http://timestamp.digicert.com');

  const storeEnv = {
    XWX_WIN_SIGN_THUMBPRINT: 'a1b2c3d4e5f6a1b2c3d4e5f6a1b2c3d4e5f6a1b2',
  };
  assert.equal(resolveWindowsSigningConfig(storeEnv).mode, 'store');
  assert.throws(
    () => resolveWindowsSigningConfig({ XWX_WIN_SIGN_THUMBPRINT: 'not-a-thumbprint' }),
    /hex thumbprint/
  );

  const cmdEnv = { XWX_WIN_SIGN_COMMAND: 'custom-signer --file {file}' };
  assert.equal(resolveWindowsSigningConfig(cmdEnv).mode, 'command');

  const finalize = uninstFinalizeCommand(join(tempDir, 'windows-signing.mjs'));
  assert.match(finalize, /^!uninstfinalize '/);
  assert.match(finalize, /--sign "%1"/);

  console.log('PASS Windows Authenticode signing configuration, validation and !uninstfinalize hook');
} finally {
  await rm(tempDir, { recursive: true, force: true });
}
