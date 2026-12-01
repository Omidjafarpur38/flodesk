//! Release tooling for the flow-release/1 contract: keygen, build-manifest, verify, site-metadata.
//! Private keys come from a PEM file or `RELEASE_ED25519_PRIVATE_KEY_PEM_<PRODUCT>_<CHANNEL>`, never argv.
use ed25519_dalek::SigningKey;
use flowdesk_update::contract::*;
use semver::Version;
use sha2::{Digest, Sha256};
use std::{collections::HashMap, fs, path::PathBuf, process::exit};

fn die(m: &str) -> ! {
    eprintln!("{m}");
    exit(1)
}

struct Args(HashMap<String, Vec<String>>);
impl Args {
    fn parse(a: &[String]) -> Self {
        let mut m: HashMap<String, Vec<String>> = HashMap::new();
        for pair in a.chunks(2) {
            let k = pair[0].strip_prefix("--").unwrap_or_else(|| die("expected --flag"));
            m.entry(k.to_owned()).or_default().push(pair.get(1).cloned().unwrap_or_else(|| die("missing value")));
        }
        Args(m)
    }
    fn opt(&self, k: &str) -> Option<&str> {
        self.0.get(k).and_then(|v| v.first()).map(String::as_str)
    }
    fn one(&self, k: &str) -> &str {
        self.opt(k).unwrap_or_else(|| die(&format!("--{k} required")))
    }
    fn all(&self, k: &str) -> &[String] {
        self.0.get(k).map(Vec::as_slice).unwrap_or(&[])
    }
}

fn read(p: &str) -> Vec<u8> {
    fs::read(p).unwrap_or_else(|e| die(&format!("{p}: {e}")))
}
fn text(p: &str) -> String {
    fs::read_to_string(p).unwrap_or_else(|e| die(&format!("{p}: {e}")))
}
fn sha256_hex(b: &[u8]) -> String {
    hex::encode(Sha256::digest(b))
}
fn channel(a: &Args) -> Channel {
    Channel::parse(a.one("channel")).unwrap_or_else(|| die("channel must be stable|beta"))
}

fn load_key(a: &Args, product: &str, ch: Channel) -> SigningKey {
    let pem = match a.opt("key-file") {
        Some(p) => text(p),
        None => std::env::var(format!("RELEASE_ED25519_PRIVATE_KEY_PEM_{}_{}", product.to_uppercase(), ch.as_str().to_uppercase()))
            .unwrap_or_else(|_| die("--key-file or RELEASE_ED25519_PRIVATE_KEY_PEM_<PRODUCT>_<CHANNEL> required")),
    };
    private_from_pem(&pem).unwrap_or_else(|| die("unreadable Ed25519 PKCS#8 private key"))
}

/// Runs the full contract check (manifest + optional artifact + optional detached signature).
fn verify(a: &Args) -> (VerifiedRelease, [u8; 32]) {
    let pk = public_from_pem(&text(a.one("pubkey"))).unwrap_or_else(|| die("bad public key PEM"));
    if let Some(fp) = a.opt("expect-fingerprint") {
        if fp != fingerprint(&pk) {
            die("KEY_FINGERPRINT_MISMATCH: public key is not the one you pinned");
        }
    }
    let (product, ch) = (a.one("product"), channel(a));
    let mut anchors = Anchors::default();
    anchors.add(product, ch, pk);
    let installed = Version::parse(a.opt("installed").unwrap_or("0.0.0")).unwrap_or_else(|_| die("bad --installed"));
    let host = a.opt("host-version").map(|h| Version::parse(h).unwrap_or_else(|_| die("bad --host-version")));
    let name = a.opt("artifact-name").map(str::to_owned).or_else(|| a.opt("file").and_then(|f| PathBuf::from(f).file_name().map(|n| n.to_string_lossy().into_owned()))).unwrap_or_else(|| die("--artifact-name or --file required"));
    let approval = a.opt("allow-downgrade-by").map(|by| DowngradeApproval { approved_by: by.into(), reason: a.opt("downgrade-reason").unwrap_or("").into() });
    let policy = Policy { product, channel: ch, arch: a.opt("arch"), installed: &installed, host_version: host.as_ref(), manifest_url: a.opt("manifest-url").unwrap_or("https://invalid.example/manifest.json"), artifact_name: &name, artifact_base_url: a.opt("artifact-base-url").unwrap_or("https://invalid.example/"), max_size: 4 << 30, downgrade: approval.as_ref(), require_artifact_signature: a.opt("artifact-sig").is_some() };
    let rel = verify_manifest(&anchors, &policy, &Default::default(), &read(a.one("manifest")), &text(a.one("sig"))).unwrap_or_else(|c| die(&format!("{c}")));
    if let Some(f) = a.opt("file") {
        let bytes = read(f);
        verify_artifact_bytes(&rel, &bytes).unwrap_or_else(|c| die(&format!("{c}")));
        if let Some(s) = a.opt("artifact-sig") {
            verify_artifact_signature(&anchors, product, ch, &bytes, &text(s)).unwrap_or_else(|c| die(&format!("{c}")));
        }
    }
    (rel, pk)
}

fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let Some(cmd) = argv.first() else { die("usage: flodesk-release <keygen|build-manifest|verify|site-metadata> --flag value ...") };
    let a = Args::parse(&argv[1..]);
    match cmd.as_str() {
        "keygen" => {
            let dir = PathBuf::from(a.one("out-dir"));
            let name = a.one("name");
            fs::create_dir_all(&dir).unwrap_or_else(|e| die(&e.to_string()));
            let (kp, pp) = (dir.join(format!("{name}.private.pem")), dir.join(format!("{name}.public.pem")));
            if kp.exists() || pp.exists() {
                die("refusing to overwrite an existing key");
            }
            let mut seed = [0u8; 32];
            getrandom::getrandom(&mut seed).unwrap_or_else(|e| die(&e.to_string()));
            fs::write(&kp, private_pem(&seed)).unwrap_or_else(|e| die(&e.to_string()));
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(&kp, fs::Permissions::from_mode(0o600));
            }
            let pk = SigningKey::from_bytes(&seed).verifying_key().to_bytes();
            fs::write(&pp, public_pem(&pk)).unwrap_or_else(|e| die(&e.to_string()));
            println!("fingerprint_sha256={}", fingerprint(&pk));
        }
        "build-manifest" => {
            let (product, ch) = (a.one("product"), channel(&a));
            let key = load_key(&a, product, ch);
            let out = PathBuf::from(a.one("out-dir"));
            fs::create_dir_all(&out).unwrap_or_else(|e| die(&e.to_string()));
            let mut arts = vec![];
            for path in a.all("artifact") {
                let bytes = read(path);
                let name = PathBuf::from(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| die("file name"));
                arts.push(serde_json::json!({"name": name, "sha256": sha256_hex(&bytes), "size": bytes.len()}));
                fs::write(out.join(format!("{name}.sig")), format!("{}\n", sign_b64(&key, &bytes))).unwrap_or_else(|e| die(&e.to_string()));
            }
            let v = serde_json::json!({"arch": a.one("arch"), "artifacts": arts, "channel": ch.as_str(),
                "keyId": fingerprint(&key.verifying_key().to_bytes()), "minHostVersion": a.opt("min-host"),
                "product": product, "publishedAt": a.one("published-at"), "revokedVersions": a.all("revoked"),
                "schema": 1, "version": a.one("version")});
            let bytes = canonical_bytes(&v);
            fs::write(out.join("manifest.json"), &bytes).unwrap_or_else(|e| die(&e.to_string()));
            fs::write(out.join("manifest.json.sig"), format!("{}\n", sign_b64(&key, &bytes))).unwrap_or_else(|e| die(&e.to_string()));
            println!("manifest_sha256={}", sha256_hex(&bytes));
        }
        "verify" => {
            let (rel, pk) = verify(&a);
            println!("OK product={} channel={} version={} arch={} key_fingerprint_sha256={}", rel.product, rel.channel.as_str(), rel.version, rel.arch, fingerprint(&pk));
            println!("NOTE: Ed25519/SHA-256 only; this is NOT Windows Authenticode code signing.");
        }
        "site-metadata" => {
            let (rel, pk) = verify(&a);
            // Website download-entry fields. `approval` is the owner's and is left unset.
            let v = serde_json::json!({
                "id": a.opt("id").map(str::to_owned).unwrap_or_else(|| format!("{}-win-x64", rel.product)), "product": rel.product, "version": rel.version.to_string(),
                "channel": rel.channel.as_str(), "arch": rel.arch, "filename": rel.artifact_name, "url": flowdesk_update::download::site_path(&rel.artifact_name),
                "sizeBytes": rel.size, "sha256": rel.sha256, "manifestUrl": a.one("manifest-url"), "signatureUrl": a.one("signature-url"),
                "keyFingerprint": fingerprint(&pk), "authenticode": "none", "approval": null, "publishedAt": rel.published_at,
                "source": {"url": a.one("source-url"), "noticesUrl": a.one("notices-url"), "license": "AGPL-3.0"}});
            println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
        }
        _ => die("unknown command"),
    }
}
