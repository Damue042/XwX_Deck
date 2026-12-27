use std::{
    env, fs,
    io::Write,
    path::{Path, PathBuf},
    thread,
};

fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let bit_len = (data.len() as u64) * 8;
    let mut padded = Vec::with_capacity(data.len() + 72);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while (padded.len() % 64) != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in padded.as_chunks::<64>().0 {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (slot, delta) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *slot = slot.wrapping_add(delta);
        }
    }
    let mut out = String::with_capacity(64);
    for word in h {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{word:08x}");
    }
    out
}

fn write_if_changed(path: &Path, content: &[u8]) {
    if let Ok(existing) = fs::read(path) {
        if existing == content {
            return;
        }
    }
    fs::write(path, content).expect("cannot write generated build artifact");
}

fn compress_cached_zst(
    output: &Path,
    filename: &str,
    raw: &[u8],
    level: i32,
    include_checksum: bool,
) -> usize {
    let zst_path = output.join(format!("{filename}.zst"));
    let stamp_path = output.join(format!("{filename}.zst.stamp"));
    let stamp = format!(
        "v1:{level}:{}:{}:{}",
        u8::from(include_checksum),
        raw.len(),
        sha256_hex(raw)
    );
    if let (Ok(saved_stamp), Ok(meta)) = (fs::read_to_string(&stamp_path), fs::metadata(&zst_path))
    {
        if saved_stamp == stamp && meta.is_file() && meta.len() > 0 {
            return meta.len() as usize;
        }
    }
    let compressed = if include_checksum {
        let mut encoder =
            zstd::stream::Encoder::new(Vec::new(), level).expect("cannot create asset encoder");
        encoder
            .include_checksum(true)
            .expect("cannot enable asset checksum");
        encoder
            .write_all(raw)
            .expect("cannot compress embedded resource");
        encoder.finish().expect("cannot finish embedded resource")
    } else {
        zstd::stream::encode_all(raw, level).expect("cannot compress smoke script")
    };
    assert_eq!(
        zstd::stream::decode_all(compressed.as_slice()).expect("cannot verify compressed resource"),
        raw,
        "embedded resource {filename} must round trip byte for byte"
    );
    let len = compressed.len();
    fs::write(&zst_path, &compressed).expect("cannot write compressed embedded resource");
    fs::write(&stamp_path, stamp.as_bytes()).expect("cannot write compressed resource cache stamp");
    len
}

fn compress_embedded_assets() {
    let root =
        PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("missing manifest directory"));
    let output = PathBuf::from(env::var_os("OUT_DIR").expect("missing build output directory"));
    let resources = [
        ("models_dev_capabilities", "models-dev-capabilities.json"),
        ("viewer", "viewer.html"),
        ("prices", "prices.json"),
        ("setup_websites", "setup-websites.json"),
        ("official_models", "official-models.json"),
        ("clients", "clients.json"),
    ];
    let loaded: Vec<(&str, &str, Vec<u8>)> = resources
        .into_iter()
        .map(|(id, filename)| {
            let source = root.join("../test-results/native-assets").join(filename);
            println!("cargo:rerun-if-changed={}", source.display());
            let text = fs::read_to_string(&source).unwrap_or_else(|error| {
                panic!(
                    "cannot read embedded resource {}: {error}",
                    source.display()
                )
            });
            assert!(
                text.len() <= 16 * 1024 * 1024,
                "embedded resource {filename} exceeds 16 MiB"
            );
            (id, filename, text.into_bytes())
        })
        .collect();

    let results: Vec<(&str, &str, usize, usize)> = thread::scope(|scope| {
        let handles: Vec<_> = loaded
            .iter()
            .map(|(id, filename, bytes)| {
                let output = &output;
                scope.spawn(move || {
                    let compressed_len = compress_cached_zst(output, filename, bytes, 19, true);
                    (*id, *filename, bytes.len(), compressed_len)
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|handle| handle.join().expect("asset compression worker panicked"))
            .collect()
    });

    let mut manifest = String::from("// Generated lossless embedded resources.\n");
    for (id, filename, raw_len, compressed_len) in results {
        manifest.push_str(&format!(
            "// {filename}: {raw_len} original bytes, {compressed_len} compressed bytes.\nstatic {}: EmbeddedText = EmbeddedText::new(include_bytes!(concat!(env!(\"OUT_DIR\"), \"/{filename}.zst\")), {raw_len});\npub(crate) fn {id}() -> Result<&'static str, String> {{ {}.text() }}\n",
            id.to_ascii_uppercase(),
            id.to_ascii_uppercase()
        ));
    }
    write_if_changed(&output.join("embedded-assets.rs"), manifest.as_bytes());
}

// Browser smoke scripts are test fixtures, not runtime assets. Every build keeps
// them so the same checks run against the shipped binary, but compressed.
fn compress_smoke_scripts() {
    let root =
        PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("missing manifest directory"));
    let output = PathBuf::from(env::var_os("OUT_DIR").expect("missing build output directory"));
    let manifest_file = root.join("../test-results/native-assets/smoke-manifest.txt");
    let mut scripts = Vec::new();
    if let Ok(list) = fs::read_to_string(&manifest_file) {
        // Watch only the generated smoke manifest and each individual *-smoke.js file,
        // never the entire tools/native directory (otherwise editing any build/test script
        // invalidates build.rs and forces recompiling the entire Rust library).
        println!("cargo:rerun-if-changed={}", manifest_file.display());
        for line in list.lines().filter(|l| !l.trim().is_empty()) {
            if let Some((name, rel_path)) = line.split_once('\t') {
                let source = root.join("..").join(rel_path);
                println!("cargo:rerun-if-changed={}", source.display());
                scripts.push((name.to_owned(), source));
            }
        }
    } else {
        for directory in ["tools/native", "tools/native/edition"] {
            let path = root.join("..").join(directory);
            println!("cargo:rerun-if-changed={}", path.display());
            for entry in fs::read_dir(&path)
                .expect("missing smoke script directory")
                .flatten()
            {
                let source = entry.path();
                let name = source
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or_default()
                    .to_owned();
                if name.ends_with("-smoke.js") {
                    println!("cargo:rerun-if-changed={}", source.display());
                    scripts.push((name, source));
                }
            }
        }
    }
    scripts.sort();
    let loaded: Vec<(String, Vec<u8>)> = scripts
        .into_iter()
        .map(|(name, source)| {
            let text = fs::read_to_string(&source).expect("cannot read smoke script");
            (name, text.into_bytes())
        })
        .collect();

    let results: Vec<(&str, usize)> = thread::scope(|scope| {
        let handles: Vec<_> = loaded
            .iter()
            .map(|(name, bytes)| {
                let output = &output;
                scope.spawn(move || {
                    let _ = compress_cached_zst(output, name, bytes, 19, false);
                    (name.as_str(), bytes.len())
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|handle| handle.join().expect("smoke compression worker panicked"))
            .collect()
    });

    let mut manifest = String::from("static SMOKE: &[(&str, &[u8], usize)] = &[\n");
    for (name, raw_len) in results {
        manifest.push_str(&format!(
            "({name:?}, include_bytes!(concat!(env!(\"OUT_DIR\"), \"/{name}.zst\")), {raw_len}),\n"
        ));
    }
    manifest.push_str("];\n");
    write_if_changed(&output.join("embedded-smoke.rs"), manifest.as_bytes());
}

fn embed_shared_fonts() {
    let directory = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap())
        .join("../test-results/native-assets/fonts");
    println!("cargo:rerun-if-changed={}", directory.display());
    let mut files = fs::read_dir(&directory)
        .expect("missing prepared offline fonts")
        .map(|entry| entry.unwrap().path())
        .collect::<Vec<_>>();
    files.sort();
    assert!(!files.is_empty(), "offline fonts must not be empty");
    let mut manifest = String::from("static FONTS: &[(&str, &[u8])] = &[\n");
    for path in files {
        let name = path.file_name().unwrap().to_str().unwrap();
        assert!(
            name.len() == 70
                && name.ends_with(".woff2")
                && name[..64].bytes().all(|c| c.is_ascii_hexdigit()),
            "invalid font resource name"
        );
        assert!(
            fs::read(&path).unwrap().starts_with(b"wOF2"),
            "invalid WOFF2 resource"
        );
        println!("cargo:rerun-if-changed={}", path.display());
        manifest.push_str(&format!(
            "({name:?}, include_bytes!({:?})),\n",
            path.to_str().unwrap()
        ));
    }
    manifest.push_str("];\n");
    write_if_changed(
        &PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("embedded-fonts.rs"),
        manifest.as_bytes(),
    );
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    // tauri_build always emits `cargo:rerun-if-changed=capabilities`; if that
    // directory is absent, Cargo treats the build script as permanently stale
    // and recompiles the entire Rust library on every single build.
    if let Some(manifest_dir) = env::var_os("CARGO_MANIFEST_DIR") {
        let _ = fs::create_dir_all(PathBuf::from(manifest_dir).join("capabilities"));
    }
    compress_embedded_assets();
    compress_smoke_scripts();
    embed_shared_fonts();
    println!("cargo:rerun-if-changed=src/webcrypto_store.m");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        cc::Build::new()
            .file("src/webcrypto_store.m")
            .flag("-fobjc-arc")
            .compile("deck_webcrypto_store");
        println!("cargo:rustc-link-lib=framework=Security");
        println!("cargo:rustc-link-lib=framework=LocalAuthentication");
        println!("cargo:rustc-link-lib=framework=UserNotifications");
    }
    tauri_build::build()
}
