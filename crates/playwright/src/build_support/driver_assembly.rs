// Driver assembly: download the `playwright-core` npm tarball plus a pinned
// Node.js binary and lay them out exactly like the discontinued prebuilt zip
// (`<dir>/node[.exe]` + `<dir>/package/cli.js`), so the runtime launch path
// is unchanged (see ADR 0006).
//
// `include!`d by `build.rs` and the cli binary — the two places that acquire
// a driver. Effectful (ureq / sha2 / zip / flate2 / tar); the pure mapping
// and the pinned digests live in `driver_urls.rs`, included below, and are
// unit-tested from the lib suite.

include!("driver_urls.rs");

#[cfg(not(any(feature = "aws-lc", feature = "ring")))]
compile_error!("enable either the `aws-lc` or `ring` feature to select a TLS crypto backend");

/// Builds the crypto provider used by the driver's HTTP client.
///
/// `aws-lc` wins when both features are present so `--all-features` and
/// dependency feature unification remain usable. Consumers that need to keep
/// `ring` out of their dependency graph must disable default features before
/// enabling `aws-lc`.
#[cfg(feature = "aws-lc")]
fn tls_crypto_provider() -> rustls::crypto::CryptoProvider {
    rustls::crypto::aws_lc_rs::default_provider()
}

// rustls deprecates it for having no post-quantum key exchange. It stays the
// default because aws-lc has a heavier native build.
#[allow(deprecated)]
#[cfg(all(not(feature = "aws-lc"), feature = "ring"))]
fn tls_crypto_provider() -> rustls::crypto::CryptoProvider {
    rustls::crypto::ring::default_provider()
}

/// Downloads and assembles the driver into `driver_dir` for a Playwright
/// `platform` identifier (e.g. `mac-arm64`).
///
/// Assembles into a sibling temp directory and renames into place, so an
/// interrupted run can't leave a half-populated `driver_dir` that a later
/// check mistakes for a complete driver, and a concurrent run that finishes
/// first wins cleanly. Errors name the URL or archive entry that failed, so
/// an upstream move is a one-line diagnosis.
#[allow(dead_code)]
fn assemble_driver(
    driver_dir: &std::path::Path,
    driver_version: &str,
    platform: &str,
) -> Result<(), AssemblyError> {
    use std::io;

    let triple = node_triple(platform).ok_or_else(|| {
        io::Error::other(format!("unsupported driver platform: {platform}"))
    })?;
    let npm_digest = npm_core_digest(driver_version).ok_or_else(|| {
        AssemblyError::Pin(format!(
            "no pinned digest for playwright-core {driver_version}; update \
             NPM_CORE_INTEGRITY in driver_urls.rs"
        ))
    })?;
    let node_digest = node_archive_digest(NODE_VERSION, triple).ok_or_else(|| {
        AssemblyError::Pin(format!(
            "no pinned digest for the Node {NODE_VERSION} {triple} archive; update \
             NODE_ARCHIVE_SHA256 in driver_urls.rs"
        ))
    })?;

    let parent = driver_dir
        .parent()
        .ok_or_else(|| io::Error::other("driver dir has no parent"))?;
    std::fs::create_dir_all(parent)?;

    // Temp dir next to the target so the final rename stays on one filesystem.
    let tmp = parent.join(format!(
        ".{}.partial-{}",
        driver_dir
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("driver"),
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp)?;

    let result = (|| -> Result<(), AssemblyError> {
        let npm_url = npm_core_url(driver_version);
        let tgz = http_get(&npm_url)?;
        verify_digest(&npm_url, &tgz, npm_digest)?;
        extract_npm_package(&tgz, &tmp)?;

        let node_url = node_archive_url(NODE_VERSION, triple);
        let archive = http_get(&node_url)?;
        verify_digest(&node_url, &archive, node_digest)?;
        extract_node_binary(&archive, NODE_VERSION, triple, &tmp)?;

        // The layout contract the runtime launch path depends on.
        for required in [
            tmp.join(node_exe_name(platform)),
            tmp.join("package").join("cli.js"),
        ] {
            if !required.exists() {
                return Err(io::Error::other(format!(
                    "assembled driver is missing {}",
                    required.display()
                ))
                .into());
            }
        }
        Ok(())
    })();

    if let Err(e) = result {
        let _ = std::fs::remove_dir_all(&tmp);
        return Err(e);
    }

    // A concurrent run may have completed first; its result is equally good.
    // Checked before the rename, and again if the rename fails, because the
    // other run can land between the two: renaming onto a populated
    // directory fails (ENOTEMPTY, or ERROR_ALREADY_EXISTS on Windows) and
    // must not be reported as a broken download when a whole driver now
    // sits at the destination.
    if driver_complete(driver_dir, platform) {
        let _ = std::fs::remove_dir_all(&tmp);
        return Ok(());
    }
    match std::fs::rename(&tmp, driver_dir) {
        Ok(()) => Ok(()),
        Err(_) if driver_complete(driver_dir, platform) => {
            let _ = std::fs::remove_dir_all(&tmp);
            Ok(())
        }
        Err(e) => Err(e.into()),
    }
}

/// Whether `driver_dir` holds the two files the runtime launches with.
#[allow(dead_code)]
fn driver_complete(driver_dir: &std::path::Path, platform: &str) -> bool {
    driver_dir.join(node_exe_name(platform)).exists()
        && driver_dir.join("package").join("cli.js").exists()
}

/// GET `url` fully into memory (driver artifacts are tens of MB; ureq's
/// default 10 MB body cap is lifted). Errors carry the URL.
#[allow(dead_code)]
fn http_get(url: &str) -> std::io::Result<Vec<u8>> {
    use std::io;
    use std::sync::Arc;

    let agent: ureq::Agent = ureq::Agent::config_builder()
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .provider(ureq::tls::TlsProvider::Rustls)
                .unversioned_rustls_crypto_provider(Arc::new(tls_crypto_provider()))
                .build(),
        )
        .build()
        .into();

    let mut response = agent
        .get(url)
        .call()
        .map_err(|e| io::Error::other(format!("download of {url} failed: {e}")))?;
    let status = response.status().as_u16();
    if !(200..300).contains(&status) {
        return Err(io::Error::other(format!(
            "download of {url} failed with status {status}"
        )));
    }
    response
        .body_mut()
        .with_config()
        .limit(u64::MAX)
        .read_to_vec()
        .map_err(|e| io::Error::other(format!("reading {url} failed: {e}")))
}

/// Fails unless `bytes` hash to `expected`, so nothing is unpacked from a
/// download that differs from what its publisher released. The comparison
/// is `check_digest`'s, in `driver_urls.rs`, where cargo-mutants reaches it.
#[allow(dead_code)]
fn verify_digest(url: &str, bytes: &[u8], expected: PinnedDigest) -> Result<(), AssemblyError> {
    use base64::Engine as _;
    use sha2::Digest as _;

    let (expected, actual) = match expected {
        PinnedDigest::Sha512Integrity(sri) => (
            sri,
            format!(
                "sha512-{}",
                base64::engine::general_purpose::STANDARD.encode(sha2::Sha512::digest(bytes))
            ),
        ),
        PinnedDigest::Sha256Hex(hex) => (
            hex,
            sha2::Sha256::digest(bytes)
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect(),
        ),
    };
    check_digest(url, expected, &actual)
}

/// Extracts the npm tarball's `package/` subtree into `dest/package/`.
#[allow(dead_code)]
fn extract_npm_package(tgz: &[u8], dest: &std::path::Path) -> std::io::Result<()> {
    use std::io;

    let gz = flate2::read::GzDecoder::new(tgz);
    let mut archive = tar::Archive::new(gz);
    let mut entries = 0usize;
    for entry in archive.entries()? {
        let mut entry = entry?;
        if entry.path()?.starts_with("package") {
            // unpack_in guards against path traversal outside `dest`.
            entry.unpack_in(dest)?;
            entries += 1;
        }
    }
    if entries == 0 {
        return Err(io::Error::other(
            "npm tarball contained no package/ entries",
        ));
    }
    Ok(())
}

/// Extracts the `node` executable (plus Node's LICENSE) out of the Node dist
/// archive into `dest/node[.exe]`, matching the old bundle layout.
#[allow(dead_code)]
fn extract_node_binary(
    archive_bytes: &[u8],
    node_version: &str,
    triple: &str,
    dest: &std::path::Path,
) -> std::io::Result<()> {
    use std::io;
    use std::io::Read;

    let exe_inner = node_archive_exe_path(node_version, triple);
    let license_inner = format!("node-v{node_version}-{triple}/LICENSE");

    let mut found_exe = false;
    if triple.starts_with("win-") {
        let cursor = io::Cursor::new(archive_bytes.to_vec());
        let mut archive = zip::ZipArchive::new(cursor)
            .map_err(|e| io::Error::other(format!("Node archive is not a valid zip: {e}")))?;
        for i in 0..archive.len() {
            let mut file = archive
                .by_index(i)
                .map_err(|e| io::Error::other(format!("zip read failed: {e}")))?;
            let name = file
                .name()
                .map_err(|e| io::Error::other(format!("zip entry name unreadable: {e}")))?
                .into_owned();
            let out = if name == exe_inner {
                found_exe = true;
                dest.join("node.exe")
            } else if name == license_inner {
                dest.join("LICENSE")
            } else {
                continue;
            };
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes)?;
            std::fs::write(&out, bytes)?;
        }
    } else {
        let gz = flate2::read::GzDecoder::new(archive_bytes);
        let mut archive = tar::Archive::new(gz);
        for entry in archive.entries()? {
            let mut entry = entry?;
            let path = entry.path()?.to_path_buf();
            let out = if path == std::path::Path::new(&exe_inner) {
                found_exe = true;
                dest.join("node")
            } else if path == std::path::Path::new(&license_inner) {
                dest.join("LICENSE")
            } else {
                continue;
            };
            entry.unpack(&out)?;
            #[cfg(unix)]
            if out.ends_with("node") {
                use std::os::unix::fs::PermissionsExt;
                let mut perms = std::fs::metadata(&out)?.permissions();
                perms.set_mode(0o755);
                std::fs::set_permissions(&out, perms)?;
            }
        }
    }

    if !found_exe {
        return Err(io::Error::other(format!(
            "Node archive did not contain {exe_inner}"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod driver_assembly_tests {
    use super::*;

    const ABC_SHA256: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    const ABC_SHA512: &str =
        "sha512-3a81oZNherrMQXNJriBBMRLm+k6JqX6iCp7u5ktV05ohkpkqJ0/BqDa6PCOj/uu9RU1EI2Q86A4qmslPpUyknw==";

    #[test]
    fn a_download_matching_its_pin_is_accepted() {
        verify_digest("https://x/a", b"abc", PinnedDigest::Sha256Hex(ABC_SHA256)).unwrap();
        verify_digest("https://x/a", b"abc", PinnedDigest::Sha512Integrity(ABC_SHA512)).unwrap();
    }

    #[test]
    fn a_download_that_differs_from_its_pin_is_refused() {
        for (pin, expected, actual) in [
            (
                PinnedDigest::Sha256Hex(ABC_SHA256),
                ABC_SHA256,
                "a52d159f262b2c6ddb724a61840befc36eb30c88877a4030b65cbe86298449c9",
            ),
            (
                PinnedDigest::Sha512Integrity(ABC_SHA512),
                ABC_SHA512,
                "sha512-GphAwnpc8i2rBgzdioPaKw+8sa61LU+dOJS2OQg+IFpas/avrushuOmbXg/pPar6q+7ydNpdbq3MnbNuW29kxA==",
            ),
        ] {
            let err = verify_digest("https://x/a.tgz", b"abd", pin).unwrap_err();
            assert!(matches!(err, AssemblyError::Pin(_)), "{err:?}");
            let err = err.to_string();
            assert!(err.contains(expected), "{err}");
            assert!(err.contains(actual), "{err}");
        }
    }

    #[test]
    fn a_driver_version_without_a_pin_is_a_pin_failure() {
        let dir = std::path::Path::new("/nonexistent/playwright-driver");
        let err = assemble_driver(dir, "0.0.0", "mac-arm64").unwrap_err();
        assert!(matches!(err, AssemblyError::Pin(_)), "{err:?}");
        assert!(err.to_string().contains("NPM_CORE_INTEGRITY"), "{err}");
    }

    #[test]
    fn an_unsupported_platform_is_not_a_pin_failure() {
        let dir = std::path::Path::new("/nonexistent/playwright-driver");
        let err = assemble_driver(dir, env!("PLAYWRIGHT_DRIVER_VERSION"), "solaris").unwrap_err();
        assert!(matches!(err, AssemblyError::Other(_)), "{err:?}");
        assert!(err.to_string().contains("solaris"), "{err}");
    }
}
