import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { chmodSync, existsSync, mkdirSync, writeFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { homedir } from 'node:os';

const sysrootCache = new Map();

function resolveWindowsRustLld(rustc, env) {
  if (process.platform !== 'win32' || env.XWX_NATIVE_LINKER === 'msvc') return null;
  let sysroot = sysrootCache.get(rustc);
  if (sysroot === undefined) {
    const probe = spawnSync(rustc, ['--print', 'sysroot'], { env, encoding: 'utf8', windowsHide: true });
    sysroot = probe.status === 0 ? probe.stdout.trim() : '';
    sysrootCache.set(rustc, sysroot);
  }
  if (!sysroot) return null;
  const targetTriple = process.arch === 'arm64' ? 'aarch64-pc-windows-msvc' : 'x86_64-pc-windows-msvc';
  const candidate = resolve(sysroot, 'lib/rustlib', targetTriple, 'bin/rust-lld.exe');
  return existsSync(candidate) ? candidate : null;
}

/** Use an explicitly configured/bundled toolchain, otherwise the caller's PATH. */
export function rustToolchain(root, overrides = {}) {
  const env = { ...process.env, ...overrides };
  const tools = env.XWX_DECK_RUST_TOOLCHAIN || resolve(root, 'test-results/rust-toolchain');
  const executable = process.platform === 'win32' ? 'cargo.exe' : 'cargo';
  const bundledCargo = resolve(tools, 'cargo/bin', executable);
  if (existsSync(bundledCargo) && !env.RUSTUP_HOME && !env.CARGO_HOME) {
    env.RUSTUP_HOME = resolve(tools, 'rustup');
    env.CARGO_HOME = resolve(tools, 'cargo');
  }
  const configuredCargo = env.CARGO_HOME && resolve(env.CARGO_HOME, 'bin', executable);
  const cargo = configuredCargo && existsSync(configuredCargo) ? configuredCargo : executable;
  const configuredRustc = env.CARGO_HOME && resolve(env.CARGO_HOME, 'bin', process.platform === 'win32' ? 'rustc.exe' : 'rustc');
  const rustc = configuredRustc && existsSync(configuredRustc) ? configuredRustc : 'rustc';
  env.CARGO_TARGET_DIR ||= resolve(root, 'test-results/native-target');
  if (process.platform === 'win32') {
    // MSVC also creates temporary link files. Keep them in the build tree so
    // a restricted or occupied user TEMP does not break native verification.
    env.TEMP = env.TMP = resolve(env.CARGO_TARGET_DIR, 'tmp');
    mkdirSync(env.TEMP, { recursive: true });
    // Omit unused bundled SQLite extensions (FTS3/FTS5/RTREE/DBSTAT/STAT4/JSON/SOUNDEX/EXPLAIN/loadable extensions).
    env.LIBSQLITE3_FLAGS ||= '-USQLITE_ENABLE_FTS3 -USQLITE_ENABLE_FTS3_PARENTHESIS -USQLITE_ENABLE_FTS5 -USQLITE_ENABLE_RTREE -USQLITE_ENABLE_DBSTAT_VTAB -USQLITE_ENABLE_STAT4 -USQLITE_ENABLE_JSON1 -USQLITE_SOUNDEX -USQLITE_ENABLE_LOAD_EXTENSION -DSQLITE_OMIT_LOAD_EXTENSION -DSQLITE_OMIT_DEPRECATED -DSQLITE_OMIT_JSON -DSQLITE_OMIT_EXPLAIN -DSQLITE_OMIT_TCL_VARIABLE';
  }
  if (env.RUSTC_WRAPPER?.toLowerCase().includes('sccache')) {
    env.SCCACHE_BASEDIRS ||= resolve(root);
  }
  const linkerEnvKey = process.arch === 'arm64'
    ? 'CARGO_TARGET_AARCH64_PC_WINDOWS_MSVC_LINKER'
    : 'CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER';
  if (process.platform === 'win32' && !env[linkerEnvKey]) {
    const rustLld = resolveWindowsRustLld(rustc, env);
    if (rustLld) env[linkerEnvKey] = rustLld;
  }
  const prefixMaps = [
    [homedir(), '/user'],
    [resolve(root), '/src'],
    [env.CARGO_HOME || resolve(homedir(), '.cargo'), '/cargo'],
    [env.RUSTUP_HOME || resolve(homedir(), '.rustup'), '/rustup'],
  ];
  const flags = env.CARGO_ENCODED_RUSTFLAGS !== undefined
    ? env.CARGO_ENCODED_RUSTFLAGS.split('\u001f').filter(Boolean)
    : (env.RUSTFLAGS ?? '').split(/\s+/u).filter(Boolean);
  for (const [from, to] of prefixMaps) {
    flags.push(`--remap-path-prefix=${from}=${to}`);
  }
  env.CARGO_ENCODED_RUSTFLAGS = flags.join('\u001f');
  if (process.platform === 'darwin' && !env.CC) {
    // Wrap clang outside the workspace and home directory so vendored C crates
    // (such as openssl-src, zstd-sys, ring) and Objective-C files never embed
    // host paths via __FILE__, DWARF metadata, or OpenSSL prefix macros.
    const wrapperKey = createHash('sha256').update(JSON.stringify(prefixMaps)).digest('hex').slice(0, 16);
    const headerPath = `/tmp/xwx-sanitize-${wrapperKey}.h`;
    const wrapperPath = `/tmp/xwx-cc-${wrapperKey}.sh`;
    const headerContent = [
      '#ifdef ENGINESDIR',
      '#undef ENGINESDIR',
      '#define ENGINESDIR "/usr/local/lib/engines-3"',
      '#endif',
      '#ifdef MODULESDIR',
      '#undef MODULESDIR',
      '#define MODULESDIR "/usr/local/lib/ossl-modules"',
      '#endif',
      '#ifdef OPENSSLDIR',
      '#undef OPENSSLDIR',
      '#define OPENSSLDIR "/usr/local/ssl"',
      '#endif',
      '',
    ].join('\n');
    const shQuote = value => `'${String(value).replaceAll("'", "'\\''")}'`;
    const mapArgs = prefixMaps.map(([from, to]) => `-ffile-prefix-map=${shQuote(`${from}=${to}`)}`).join(' ');
    const wrapperContent = [
      '#!/bin/sh',
      'compiling=0',
      'assembly=0',
      'for arg in "$@"; do',
      '  case "$arg" in',
      '    -c) compiling=1 ;;',
      '    *.s|*.S) assembly=1 ;;',
      '  esac',
      'done',
      'if [ "$compiling" = "1" ]; then',
      `  if [ "$assembly" = "1" ]; then exec /usr/bin/clang ${mapArgs} "$@"; fi`,
      `  exec /usr/bin/clang ${mapArgs} -include ${shQuote(headerPath)} "$@"`,
      'fi',
      'exec /usr/bin/clang "$@"',
      '',
    ].join('\n');
    writeFileSync(headerPath, headerContent, { mode: 0o644 });
    writeFileSync(wrapperPath, wrapperContent, { mode: 0o755 });
    chmodSync(wrapperPath, 0o755);
    env.CC = wrapperPath;
  }
  return { cargo, rustc, env };
}
