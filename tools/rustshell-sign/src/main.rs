// RustShell: modified from WinRust (https://github.com/Lemxy/WinRust). Changes: see CHANGES.md. Copyright (c) 2026 lijinjie2022 for these changes.
//! Signs RustShell release manifests for the auto-updater (src/update).
//!   rustshell-sign keygen <public key out>   new key pair; the private key goes to %USERPROFILE%\.rustshell\update-signing.key
//!   rustshell-sign sign <file> <signature out>
//! The private key never goes into the repository. Lose it and installed copies can no longer be updated automatically
//! (they would need a new installer with a new public key): keep a backup somewhere offline.
use ed25519_dalek::{Signer, SigningKey};
use std::{env, fs, path::PathBuf, process::exit};

/// %USERPROFILE%\.rustshell\update-signing.key; a key still at the pre-rename `.winrust` path is used as it is, so an
/// existing backup keeps signing without a move.
fn key_path() -> PathBuf {
    for v in ["RUSTSHELL_SIGNING_KEY", "WINRUST_SIGNING_KEY"] {
        if let Some(p) = env::var_os(v) {
            return PathBuf::from(p);
        }
    }
    let home = PathBuf::from(env::var_os("USERPROFILE").unwrap_or_default());
    let new = home.join(r".rustshell\update-signing.key");
    let old = home.join(r".winrust\update-signing.key");
    if !new.is_file() && old.is_file() {
        return old;
    }
    new
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn fail(m: &str) -> ! {
    eprintln!("rustshell-sign: {m}");
    exit(1)
}

fn load() -> SigningKey {
    let p = key_path();
    let s = fs::read_to_string(&p).unwrap_or_else(|e| fail(&format!("{}: {e}", p.display())));
    let b: Vec<u8> = (0..64).step_by(2).filter_map(|i| s.trim().get(i..i + 2).and_then(|h| u8::from_str_radix(h, 16).ok())).collect();
    SigningKey::from_bytes(&b.try_into().unwrap_or_else(|_| fail("the key file is damaged")))
}

fn main() {
    let a: Vec<String> = env::args().skip(1).collect();
    match a.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["keygen", out] => {
            let p = key_path();
            if p.exists() {
                fail(&format!("{} already exists: refusing to replace a key that installed copies trust", p.display()));
            }
            let mut seed = [0u8; 32];
            getrandom::getrandom(&mut seed).unwrap_or_else(|e| fail(&e.to_string()));
            let k = SigningKey::from_bytes(&seed);
            fs::create_dir_all(p.parent().unwrap()).unwrap_or_else(|e| fail(&e.to_string()));
            fs::write(&p, hex(&seed)).unwrap_or_else(|e| fail(&e.to_string()));
            fs::write(out, hex(k.verifying_key().as_bytes()) + "\n").unwrap_or_else(|e| fail(&e.to_string()));
            println!("private key: {} (back it up offline)\npublic key: {out}", p.display());
        }
        ["sign", file, out] => {
            let data = fs::read(file).unwrap_or_else(|e| fail(&format!("{file}: {e}")));
            fs::write(out, hex(&load().sign(&data).to_bytes()) + "\n").unwrap_or_else(|e| fail(&e.to_string()));
        }
        _ => fail("usage: rustshell-sign keygen <public key out> | sign <file> <signature out>"),
    }
}
