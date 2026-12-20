//! `horadric release`: the signing half of the updater. `keygen` makes the
//! key once and `sign` turns a release build folder into a signed
//! `latest.json` beside its binaries. See "The updater" in docs/PLAN.md.
//!
//! The key never leaves this machine. Losing it strands every install, since
//! they only trust the public half built into them, so `keygen` refuses to
//! overwrite one.

use std::path::{Path, PathBuf};

use horadric_core::node_update::TARBALL;
use horadric_core::release::{self, File, Manifest};
use horadric_ui::update::{self, PrivateKey};

/// The binaries a release carries, the same pair `reload` copies.
const FILES: [&str; 2] = ["horadric.exe", "horadricw.exe"];

const MANIFEST: &str = "latest.json";

const USAGE: &str = "\
usage: horadric release keygen                   Make the signing key and print its public half
       horadric release sign DIR [--notes TEXT]  Write a signed DIR\\latest.json
       horadric release add-linux DIR TARBALL    Sign the Linux node's archive into DIR\\latest.json";

pub fn run(args: &[String]) -> Result<(), String> {
    match args.first().map(String::as_str) {
        Some("keygen") if args.len() == 1 => keygen(&key_path()?),
        Some("sign") => {
            let (dir, notes) = sign_args(&args[1..])?;
            sign(&key_path()?, &dir, &notes)
        }
        Some("add-linux") if args.len() == 3 => {
            add_linux(&key_path()?, Path::new(&args[1]), Path::new(&args[2]))
        }
        _ => Err(USAGE.into()),
    }
}

fn key_path() -> Result<PathBuf, String> {
    let home = std::env::var_os("USERPROFILE").ok_or("USERPROFILE is not set")?;
    Ok(Path::new(&home).join(".horadric").join("updater.key"))
}

fn keygen(path: &Path) -> Result<(), String> {
    if path.exists() {
        return Err(format!(
            "{} exists already. Every install trusts the key in it, so it is never replaced",
            path.display()
        ));
    }
    let key = update::generate()?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    std::fs::write(path, release::base64_encode(&key.0) + "\n")
        .map_err(|e| format!("{}: {e}", path.display()))?;
    println!("Wrote the private key to {}", path.display());
    println!("Back it up now. Without it no install can be updated again.");
    println!();
    println!("Public key, for the source:");
    println!("{}", release::base64_encode(&key.public()));
    Ok(())
}

fn sign_args(args: &[String]) -> Result<(PathBuf, String), String> {
    let mut dir = None;
    let mut notes = String::new();
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--notes" => notes = rest.next().ok_or("--notes needs the text")?.clone(),
            _ if dir.is_none() && !arg.starts_with("--") => dir = Some(PathBuf::from(arg)),
            _ => return Err(format!("unexpected `{arg}`\n\n{USAGE}")),
        }
    }
    Ok((dir.ok_or(USAGE)?, notes))
}

fn load_key(key_path: &Path) -> Result<PrivateKey, String> {
    let text = std::fs::read_to_string(key_path).map_err(|e| {
        format!(
            "{}: {e} (make one with `horadric release keygen`)",
            key_path.display()
        )
    })?;
    let raw = release::base64_decode(&text)
        .ok_or_else(|| format!("{} is not a key", key_path.display()))?;
    PrivateKey::from_bytes(&raw)
}

/// Signs a manifest of `files` at this build's version and writes it to
/// `out`.
fn write_signed(key: &PrivateKey, files: Vec<File>, notes: &str, out: &Path) -> Result<(), String> {
    // The version is this build's, the signer being the release build it
    // signs, so the manifest can not claim a version the binaries are not.
    let manifest = Manifest {
        version: env!("CARGO_PKG_VERSION").to_string(),
        notes: notes.to_string(),
        files,
    };
    let json = update::sign_manifest(key, &manifest)?;
    // A key that does not match its own public half would sign releases no
    // install accepts; better to hear it here than after publishing.
    update::verify_manifest(&key.public(), &json)?;
    std::fs::write(out, json).map_err(|e| format!("{}: {e}", out.display()))?;
    println!("Signed {} {}", out.display(), manifest.version);
    Ok(())
}

fn sign(key_path: &Path, dir: &Path, notes: &str) -> Result<(), String> {
    let key = load_key(key_path)?;
    let mut files = Vec::new();
    for name in FILES {
        let path = dir.join(name);
        let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        files.push(File {
            name: name.to_string(),
            sha256: release::hex(&update::sha256(&bytes)?),
        });
    }
    files.extend(runtime(dir)?);
    write_signed(&key, files, notes, &dir.join(MANIFEST))
}

/// Adds the Linux node's archive to the signed `DIR\latest.json` and signs
/// it again, keeping its notes. CI builds the archive from the tag after
/// this machine signed the Windows files, so it comes in second; a node
/// only takes a release whose manifest names it.
fn add_linux(key_path: &Path, dir: &Path, tarball: &Path) -> Result<(), String> {
    let key = load_key(key_path)?;
    let out = dir.join(MANIFEST);
    let text = std::fs::read_to_string(&out).map_err(|e| {
        format!(
            "{}: {e} (sign the Windows files first with `horadric release sign`)",
            out.display()
        )
    })?;
    let manifest = update::verify_manifest(&key.public(), &text)
        .map_err(|e| format!("{}: {e}", out.display()))?;
    // The archive is named by the manifest's version only through the tag
    // it came from, so a manifest of another build would vouch for an
    // archive nobody checked against it.
    if manifest.version != env!("CARGO_PKG_VERSION") {
        return Err(format!(
            "{} is {}, this build is {}",
            out.display(),
            manifest.version,
            env!("CARGO_PKG_VERSION")
        ));
    }
    let bytes = std::fs::read(tarball).map_err(|e| format!("{}: {e}", tarball.display()))?;
    if !bytes.starts_with(&[0x1f, 0x8b]) {
        return Err(format!("{} is not a gzip archive", tarball.display()));
    }
    let mut files: Vec<File> = manifest
        .files
        .into_iter()
        .filter(|f| f.name != TARBALL)
        .collect();
    files.push(File {
        name: TARBALL.to_string(),
        sha256: release::hex(&update::sha256(&bytes)?),
    });
    write_signed(&key, files, &manifest.notes, &out)
}

/// Parakeet's runtime, which installs take only from a release that
/// carries it. Required here though optional to the updater: a release
/// signed without it would leave every install on Whisper until the next
/// one, and that is easier to miss than to fix before signing.
fn runtime(dir: &Path) -> Result<Vec<File>, String> {
    let mut files = Vec::new();
    for extra in release::EXTRAS {
        let path = dir.join(extra.name);
        let bytes = std::fs::read(&path).map_err(|e| {
            format!(
                "{}: {e}. Put it there with `tools\\onnxruntime\\fetch.ps1 -To {}`",
                path.display(),
                dir.display()
            )
        })?;
        let got = release::hex(&update::sha256(&bytes)?);
        if got != extra.sha256 {
            return Err(format!(
                "{} has SHA-256 {got}, not the pinned {}",
                path.display(),
                extra.sha256
            ));
        }
        files.push(File {
            name: extra.name.to_string(),
            sha256: got,
        });
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(line: &str) -> Vec<String> {
        line.split_whitespace().map(String::from).collect()
    }

    #[test]
    fn sign_takes_a_folder_and_notes() {
        assert_eq!(
            sign_args(&args("target/release")).unwrap(),
            (PathBuf::from("target/release"), String::new())
        );
        let mut with_notes = args("--notes");
        with_notes.push("Two words".into());
        with_notes.push("dir".into());
        assert_eq!(
            sign_args(&with_notes).unwrap(),
            (PathBuf::from("dir"), "Two words".into())
        );
        assert!(sign_args(&[]).is_err());
        assert!(sign_args(&args("a b")).is_err());
        assert!(sign_args(&args("a --notes")).is_err());
        assert!(sign_args(&args("a --force")).is_err());
    }

    #[test]
    fn sign_writes_a_manifest_the_public_key_accepts() {
        let dir = std::env::temp_dir().join(format!("horadric-release-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("horadric.exe"), b"one").unwrap();
        std::fs::write(dir.join("horadricw.exe"), b"two").unwrap();
        let key = update::generate().unwrap();
        let key_path = dir.join("test.key");
        std::fs::write(&key_path, release::base64_encode(&key.0)).unwrap();

        // The pinned DLLs are 36 MB, too much for a test, so a stand in
        // for each shows only that a wrong one is refused.
        assert!(
            sign(&key_path, &dir, "Notes").is_err(),
            "signed without the runtime"
        );
        for extra in release::EXTRAS {
            std::fs::write(dir.join(extra.name), b"not it").unwrap();
        }
        let e = sign(&key_path, &dir, "Notes").unwrap_err();
        assert!(e.contains("not the pinned"), "{e}");
        assert!(!dir.join(MANIFEST).exists());

        let mut files = Vec::new();
        for name in FILES {
            let bytes = std::fs::read(dir.join(name)).unwrap();
            files.push(File {
                name: name.to_string(),
                sha256: release::hex(&update::sha256(&bytes).unwrap()),
            });
        }
        write_signed(&key, files, "Notes", &dir.join(MANIFEST)).unwrap();
        let text = std::fs::read_to_string(dir.join(MANIFEST)).unwrap();
        let manifest = update::verify_manifest(&key.public(), &text).unwrap();
        assert_eq!(manifest.version, env!("CARGO_PKG_VERSION"));
        assert_eq!(manifest.notes, "Notes");
        assert_eq!(
            manifest.file("horadricw.exe").unwrap().sha256,
            release::hex(&update::sha256(b"two").unwrap())
        );
        assert!(keygen(&key_path).is_err(), "keygen replaced a key");

        let tarball = dir.join(TARBALL);
        std::fs::write(&tarball, b"not gzip").unwrap();
        assert!(add_linux(&key_path, &dir, &tarball).is_err());
        let gz = [0x1f, 0x8b, 8, 0, 1, 2];
        std::fs::write(&tarball, gz).unwrap();
        // Twice: the second replaces the first rather than listing it twice.
        add_linux(&key_path, &dir, &tarball).unwrap();
        add_linux(&key_path, &dir, &tarball).unwrap();
        let text = std::fs::read_to_string(dir.join(MANIFEST)).unwrap();
        let manifest = update::verify_manifest(&key.public(), &text).unwrap();
        assert_eq!(manifest.notes, "Notes");
        assert!(manifest.file("horadric.exe").is_some());
        assert_eq!(
            manifest.file(TARBALL).unwrap().sha256,
            release::hex(&update::sha256(&gz).unwrap())
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
