import assert from 'node:assert/strict';
import { mkdtemp, realpath, mkdir, readFile, writeFile, rm, readdir, symlink, lstat, unlink } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { startNativeRpc } from './rpc-test-session.mjs';
import { parse } from 'smol-toml';

const fixture = await mkdtemp(join(await realpath(tmpdir()), 'xwxdeck-settings-write-'));
const root = join(fixture, 'data'), path = join(root, 'settings.json');
let app;
const initial = { nativeMigrationVersion: 1, theme: 'day', connections: [], selected: { codex: null, claude: null }, traceWarningGB: 1, traceAutoCleanup: true, externalPreference: 'keep' };
try {
  await mkdir(root);
  app = startNativeRpc(root, [], 15000, { XWX_DECK_TEST_SECURE_STORE: '' }); await app.rpc('getState'); await app.stop();
  await writeFile(path, JSON.stringify(initial));
  app = startNativeRpc(root, [], 15000, { XWX_DECK_TEST_SECURE_STORE: '' }); await app.rpc('getState');
  await app.rpc('setTheme', 'night'); await app.rpc('setLanguage', 'zh-CN');
  assert.equal((await app.rpc('getState')).theme, 'night');
  const ownBytes = await readFile(path);
  const external = JSON.stringify({ ...initial, traceWarningGB: 7, traceAutoCleanup: false, externalPreference: 'newer' });
  await writeFile(path, external);
  const client = join(root, 'codex/config.toml');
  await writeFile(client, '# external client sentinel\nmodel = "keep"\n');
  for (const [method, args] of [
    ['setTheme', ['day']], ['setLanguage', ['en']],
    ['setTraceStoragePolicy', [{ limitGB: 2, autoCleanup: true }]],
    ['saveProvider', [{ displayName: 'Draft retained', baseUrl: 'http://127.0.0.1:9/v1', bearerToken: 'synthetic-only', adapter: 'responses' }]],
    ['updateCodexConfig', [{ officialModel: 'different-model' }]],
  ]) {
    await app.rpc(method, ...args);
    assert.equal(JSON.parse(await readFile(path, 'utf8')).externalPreference, 'newer', `${method} preserves unrelated external fields`);
  }
  await app.rpc('setTheme', 'day');
  assert.equal((await app.rpc('getState')).theme, 'day');
  assert.match(await readFile(client, 'utf8'), /different-model/);
  await writeFile(path, ownBytes);
  await app.rpc('setTheme', 'day');
  await writeFile(path, external);
  await app.stop(); app = startNativeRpc(root, [], 15000, { XWX_DECK_TEST_SECURE_STORE: '' });
  assert.equal((await app.rpc('getState')).traceWarningGB, 7);
  await app.rpc('setTheme', 'night'); await app.stop();
  app = startNativeRpc(root, [], 15000, { XWX_DECK_TEST_SECURE_STORE: '' });
  assert.equal((await app.rpc('getState')).traceWarningGB, 7);
  assert.equal((await app.rpc('getState')).traceAutoCleanup, false);
  assert.equal((await app.rpc('getState')).theme, 'night');
  await app.rpc('saveProvider', { id: 'stop-conflict', displayName: 'Stop conflict', baseUrl: 'http://127.0.0.1:9/v1', bearerToken: 'synthetic-only', adapter: 'responses', codexModel: 'synthetic-model' });
  await app.rpc('switchClientProvider', { client: 'codex', providerId: 'stop-conflict' });
  const direct = await readFile(client, 'utf8');
  const running = await app.rpc('toggleTracing', true);
  const activeBytes = await readFile(path);
  await writeFile(path, external);
  await app.rpc('toggleTracing', false);
  assert.equal((await app.rpc('getState')).tracingEnabled, false, 'settings conflicts cannot prevent a safety stop');
  assert.deepEqual(parse(await readFile(client, 'utf8')), parse(direct), 'stop reapplies the requested direct fields despite an external settings edit');
  assert.match(await readFile(client, 'utf8'), /external client sentinel/);
  assert.equal(JSON.parse(await readFile(path, 'utf8')).externalPreference, 'newer');
  await assert.rejects(fetch(running.localBaseUrl + '/v1/responses'), /fetch failed/);
  await writeFile(path, activeBytes);
  await app.rpc('toggleTracing', true); await app.rpc('toggleTracing', false);
  assert.equal((await app.rpc('getState')).tracingEnabled, false, 'a conflict does not leave the toggle locked');
  await app.rpc('setTraceStoragePolicy', { limitGB: 2048, autoCleanup: false });
  await app.stop(); app = startNativeRpc(root, [], 15000, { XWX_DECK_TEST_SECURE_STORE: '' });
  assert.equal((await app.rpc('getState')).traceWarningGB, 2048, 'an explicit capacity above 1 TB survives save and restart');
  assert.equal((await app.rpc('getState')).traceAutoCleanup, false);
  await app.stop();
  // Explicit repair uses the current broken document, backs it up, and does not
  // turn an ordinary conflict into a destructive repair.
  await writeFile(path, '{broken-synthetic'); app = startNativeRpc(root, [], 15000, { XWX_DECK_TEST_SECURE_STORE: '' });
  await app.rpc('setTheme', 'night');
  assert.equal((await app.rpc('getState')).lastError, null);
  assert.ok((await readdir(root)).some(name => name.startsWith('client-repair-')));
  await app.stop(); await writeFile(path, '{broken-synthetic-again'); app = startNativeRpc(root, [], 15000, { XWX_DECK_TEST_SECURE_STORE: '' });
  const repair = await app.rpc('repairUnreadableSettings');
  assert.ok(repair.backupPath);
  await app.rpc('setTheme', 'night');
  assert.equal((await app.rpc('getState')).theme, 'night');
  console.log('PASS explicit commands override relevant conflicts, preserve unrelated settings and complete Trace stop; broken writable settings are backed up and reconstructed');
  let history = await app.rpc('getBackupHistory');
  assert.ok(history.some(row => row.path === repair.backupPath && !row.canRestore && row.restoreState === 'invalid-backup'));
  assert.ok(!history.some(row => /desktop-ledger|desktop-recovery|claude-desktop-sync-state/.test(row.path)));
  const archive = join(root, 'backups/settings-backup-history.json');
  await writeFile(archive, JSON.stringify({ ...initial, theme: 'day', externalPreference: 'restored' }));
  history = await app.rpc('getBackupHistory');
  const saved = history.find(row => row.path === archive);
  assert.equal(saved.canRestore, true);
  assert.equal(saved.restoreState, 'ready');
  const clientArchive = join(root, 'backups/desktop-migration-history.json');
  await writeFile(clientArchive, '{}');
  assert.equal((await app.rpc('getBackupHistory')).find(row => row.path === clientArchive).restoreState, 'unsupported');
  await app.rpc('setTheme', 'day');
  // Target drift does not veto an explicit restore; pre-restore backup preserves the newer target.
  let current = (await app.rpc('getBackupHistory')).find(row => row.id === saved.id);
  await writeFile(archive, JSON.stringify({ ...initial, theme: 'day', externalPreference: 'latest backup' }));
  await assert.rejects(app.rpc('restoreBackup', current), /已变化/);
  await app.rpc('setTheme', 'night');
  current = (await app.rpc('getBackupHistory')).find(row => row.id === saved.id);
  const restore = await app.rpc('restoreBackup', current);
  assert.equal(restore.restored, true);
  const previous = (await app.rpc('getBackupHistory')).find(row => row.path === restore.backupPath);
  assert.equal(previous.sourceDigest, current.targetDigest, 'the backup preserves decoded content even when encrypted for a different document path');
  assert.equal((await app.rpc('getState')).theme, 'day');
  const reverted = await app.rpc('restoreBackup', previous);
  assert.equal(reverted.restored, true);
  assert.equal((await app.rpc('getState')).theme, 'night');
  assert.ok((await readdir(join(root, 'backups'))).some(name => name.startsWith('settings-before-restore-')));
  // Restoring a backup while Trace is active transparently pauses and resumes Trace
  // without forcing the user to manually toggle Trace off first.
  await app.rpc('saveProvider', { id: 'backup-guard', displayName: 'Backup guard fixture', baseUrl: 'http://127.0.0.1:9/v1', bearerToken: 'synthetic-only', adapter: 'responses', codexModel: 'synthetic-model' });
  await app.rpc('switchClientProvider', { client: 'codex', providerId: 'backup-guard' });
  await app.rpc('toggleTracing', true);
  const runningHistory = await app.rpc('getBackupHistory');
  const liveCandidate = runningHistory.find(row => row.id === saved.id);
  assert.equal(liveCandidate.canRestore, true);
  assert.equal(liveCandidate.restoreState, 'ready');
  assert.equal(runningHistory.find(row => row.path === clientArchive).restoreState, 'unsupported');
  assert.equal(runningHistory.find(row => row.path === repair.backupPath).restoreState, 'invalid-backup');
  const liveRestore = await app.rpc('restoreBackup', liveCandidate);
  assert.equal(liveRestore.restored, true);
  assert.equal((await app.rpc('getState')).theme, 'day');
  assert.equal((await app.rpc('getState')).tracingEnabled, true);
  await app.rpc('toggleTracing', false);
  await assert.rejects(app.rpc('restoreBackup', { ...current, id: '../../settings.json' }), /已不存在/);
  const clientBefore = await readFile(client);
  await writeFile(join(root, 'backups/config-backup-link.toml'), 'model = "backup-fixture"\n');
  const linked = (await app.rpc('getBackupHistory')).find(row => row.path.endsWith('config-backup-link.toml'));
  await unlink(client);
  try {
    await symlink(join(root, 'missing-link-target'), client, process.platform === 'win32' ? 'junction' : 'file');
    assert.equal((await app.rpc('getBackupHistory')).find(row => row.id === linked.id).restoreState, 'unsafe-target');
    await assert.rejects(app.rpc('restoreBackup', linked), /链接/);
    assert.ok((await lstat(client)).isSymbolicLink(), 'a dangling link cannot be silently replaced during restore');
  } finally { await unlink(client).catch(() => undefined); await writeFile(client, clientBefore); }
  console.log('PASS backup history, malformed archives, unified storage, pre-restore preservation, live Trace restore and symlink guard');
} finally { await app?.stop(); await rm(fixture, { recursive: true, force: true }); }
