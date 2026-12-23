// SPDX-License-Identifier: Apache-2.0
//! Signatures, one of npm's own and others of a registry made here. None of these tests uses the network.

use p256::ecdsa::SigningKey;
use p256::ecdsa::signature::Signer;
use p256::pkcs8::EncodePublicKey;

use super::*;
use crate::compose::tests::Rig;
use crate::packages::tests::{archive, integrity};

/// What the registry said of `react@19.0.0` on 2026-12-23.
const REACT: &str = r#"{"name": "react", "version": "19.0.0", "dist": {"integrity": "sha512-V8AVnmPIICiWpGfm6GLzCR/W5FXLchHop40W4nXBmdlEceh16rCN8O8LNWm5bh5XUX91fh7KpA+W0TgMKmgTpQ==", "signatures": [{"sig": "MEUCIQD6MgQp7aoIJifs55bSi1ltm8adajf82MUSHQnuhdKnoAIgBon/T6FHtXQHG33bRopiZQcqVdQwZW1+KDGJhWKlF/U=", "keyid": "SHA256:jl3bwswu80PjjokCgh0o2w5c2U4LhQAE57gj9cz1kzA"}]}}"#;

const KEY: &str = "SHA256:test";

type Ask<'a> = &'a dyn Fn(&[&Package]) -> Vec<Answer>;

/// A registry that is asked and gives no archive.
fn only(ask: Ask) -> Registry {
    Registry {
        ask,
        fetch: &|_| None,
    }
}

fn signer() -> SigningKey {
    SigningKey::from_slice(&[7; 32]).unwrap()
}

/// The keys of the registry made here.
pub(crate) fn keys() -> Vec<(&'static str, &'static str)> {
    static KEYS: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let key = KEYS.get_or_init(|| {
        let der = signer().verifying_key().to_public_key_der().unwrap();
        STANDARD.encode(der.as_bytes())
    });
    vec![(KEY, key)]
}

fn record(package: &Package, integrity: &str) -> Record {
    let sig: Signature = signer().sign(format!("{package}:{integrity}").as_bytes());
    Record {
        name: package.name.clone(),
        version: package.version.clone(),
        dist: Dist {
            integrity: Some(integrity.to_owned()),
            signatures: vec![Signed {
                keyid: KEY.to_owned(),
                sig: STANDARD.encode(sig.to_der()),
            }],
        },
    }
}

/// A registry that signed what the cache at `npm` has for each version.
pub(crate) fn honest(npm: &Path) -> impl Fn(&[&Package]) -> Vec<Answer> {
    let cache = npm.join("_cacache");
    move |packages| {
        let answer = |p: &&Package| match came_as(&cache, &url_of(p)) {
            Some(hash) => Answer::Record(record(p, &format!("sha512-{}", STANDARD.encode(hash)))),
            None => Answer::None,
        };
        packages.iter().map(answer).collect()
    }
}

fn package(name: &str, version: &str) -> Package {
    Package {
        name: name.to_owned(),
        version: version.to_owned(),
    }
}

/// The archive of a package whose only file is `text`, and its content's hash.
fn packed(text: &str) -> (Vec<u8>, Id) {
    let bytes = archive(&[(
        "package/index.js",
        tar::EntryType::Regular,
        0o644,
        text.as_bytes(),
    )]);
    let content = crate::packages::content_of(&bytes);
    (bytes, content)
}

#[test]
fn the_signature_npm_gave_holds_for_that_name_version_and_hash_alone() {
    let record: Record = serde_json::from_str(REACT).unwrap();
    let react = package("react", "19.0.0");
    let integrity = record.dist.integrity.clone().unwrap();
    assert_eq!(
        signed_hash(&react, &record.dist, KEYS),
        Ok(sha512_of(&integrity).unwrap())
    );
    for other in [package("react", "19.0.1"), package("reactt", "19.0.0")] {
        assert_eq!(
            signed_hash(&other, &record.dist, KEYS),
            Err(Unproven::BadSignature)
        );
    }
    let spoilt = |spoil: fn(&mut Dist)| {
        let mut dist = record.dist.clone();
        spoil(&mut dist);
        signed_hash(&react, &dist, KEYS).unwrap_err()
    };
    let swap = |dist: &mut Dist| dist.integrity = Some(super::tests::integrity(b"x"));
    assert_eq!(spoilt(swap), Unproven::BadSignature);
    assert_eq!(spoilt(|d| d.signatures.clear()), Unproven::NoSignature);
    assert_eq!(spoilt(|d| d.integrity = None), Unproven::NoSignature);
    assert_eq!(
        spoilt(|d| d.signatures[0].keyid = "SHA256:new".into()),
        Unproven::UnknownKey
    );
    assert_eq!(
        spoilt(|d| d.signatures[0].sig = "eA==".into()),
        Unproven::BadSignature
    );
}

#[test]
fn a_content_is_proved_by_the_signed_archive_and_by_nothing_else() {
    let rig = Rig::bare();
    let npm = crate::packages::tests::Npm::new(&rig);
    let (good, content) = packed("good");
    let (bad, bad_content) = packed("bad");
    let a = package("a", "1.0.0");
    let keys = keys();
    let cache = rig.at("npm");
    let signs_good = |asked: &[&Package]| -> Vec<Answer> {
        let answer = |p: &&Package| Answer::Record(record(p, &integrity(&good)));
        asked.iter().map(answer).collect()
    };
    let one = |id: Id, ask: Option<Ask>| {
        prove(
            &[(a.clone(), id)],
            Some(&cache),
            ask.map(only),
            &keys,
            &|| false,
        )[0]
    };
    let unproven = Proof::Unproven;
    assert_eq!(
        one(content, Some(&signs_good)),
        unproven(Unproven::NoArchive)
    );
    // The cache was given another archive for this address, and what ran came of it.
    npm.cache(&url_of(&a), &bad);
    assert_eq!(one(bad_content, Some(&signs_good)), Proof::OtherInCache);
    assert_eq!(
        one(content, Some(&signs_good)),
        unproven(Unproven::NoArchive)
    );
    npm.cache(&url_of(&a), &good);
    assert_eq!(one(content, Some(&signs_good)), Proof::Signed);
    assert_eq!(one(bad_content, Some(&signs_good)), Proof::Other);
    assert_eq!(one(content, None), unproven(Unproven::Offline));
    let silent = |asked: &[&Package]| asked.iter().map(|_| Answer::Unreachable).collect();
    assert_eq!(one(content, Some(&silent)), unproven(Unproven::Unreachable));
    let none = |asked: &[&Package]| asked.iter().map(|_| Answer::None).collect();
    assert_eq!(one(content, Some(&none)), unproven(Unproven::NoSignature));
    // An answer about another version, whose signature holds for that one.
    let other = |_: &[&Package]| {
        vec![Answer::Record(record(
            &package("a", "2.0.0"),
            &integrity(&good),
        ))]
    };
    assert_eq!(one(content, Some(&other)), unproven(Unproven::NoSignature));
}

/// Class: an archive from the network that is not the signed one.
#[test]
fn an_archive_that_is_fetched_counts_only_with_the_signed_hash() {
    let (good, content) = packed("good");
    let (bad, bad_content) = packed("bad");
    let a = package("a", "1.0.0");
    let ask = |asked: &[&Package]| -> Vec<Answer> {
        let answer = |p: &&Package| Answer::Record(record(p, &integrity(&good)));
        asked.iter().map(answer).collect()
    };
    let one = |id: Id, given: &[u8]| {
        let given = given.to_vec();
        let fetch = move |_: &Package| -> Option<Box<dyn Read>> {
            Some(Box::new(std::io::Cursor::new(given.clone())))
        };
        let registry = Registry {
            ask: &ask,
            fetch: &fetch,
        };
        prove(&[(a.clone(), id)], None, Some(registry), &keys(), &|| false)[0]
    };
    assert_eq!(one(content, &good), Proof::Signed);
    assert_eq!(one(bad_content, &good), Proof::Other);
    let none = Proof::Unproven(Unproven::NoArchive);
    assert_eq!(one(bad_content, &bad), none);
    assert_eq!(one(content, &good[..good.len() - 1]), none);
    assert_eq!(one(content, &[&good[..], b"x"].concat()), none);
}

#[test]
fn a_signature_in_the_cache_is_used_and_no_one_is_asked() {
    let rig = Rig::bare();
    let npm = crate::packages::tests::Npm::new(&rig);
    let (good, content) = packed("good");
    let scoped = package("@s/a", "1.0.0");
    npm.cache(&url_of(&scoped), &good);
    let word = record(&scoped, &integrity(&good));
    let signed = &word.dist.signatures[0];
    let all = |sig: &str| {
        serde_json::json!({"versions": {"1.0.0": {"dist": {
            "integrity": word.dist.integrity, "signatures": [{"keyid": signed.keyid, "sig": sig}],
        }}, "0.0.1": "hostile"}})
        .to_string()
    };
    let address = format!("{REGISTRY}/@s%2fa");
    npm.cache(&address, all(&signed.sig).as_bytes());
    let asked = Mutex::new(0);
    let ask = |of: &[&Package]| {
        *asked.lock().unwrap() += of.len();
        of.iter().map(|_| Answer::Unreachable).collect::<Vec<_>>()
    };
    let cache = rig.at("npm");
    // Installed twice, it is asked about once.
    let twice = [(scoped.clone(), content), (scoped.clone(), content)];
    let proofs = || prove(&twice, Some(&cache), Some(only(&ask)), &keys(), &|| false);
    assert_eq!(proofs(), [Proof::Signed; 2]);
    assert_eq!(*asked.lock().unwrap(), 0);
    npm.cache(&address, all("eA==").as_bytes());
    assert_eq!(proofs(), [Proof::Unproven(Unproven::Unreachable); 2]);
    assert_eq!(*asked.lock().unwrap(), 1);
}

#[test]
fn no_name_that_is_none_is_asked_about() {
    let ask = |_: &[&Package]| -> Vec<Answer> { panic!("asked") };
    let hostile = [
        package("a\"\nurl = \"file:///etc/passwd", "1.0.0"),
        package("../x", "1.0.0"),
        package("a", "1.0.0\"\noutput = \"x"),
        package("a", "../../b"),
    ];
    for one in hostile {
        let proof = prove(&[(one, [0; 20])], None, Some(only(&ask)), KEYS, &|| false);
        assert_eq!(proof, [Proof::Unproven(Unproven::NoSignature)]);
    }
    let config = config(&[&package("@s/a", "1.0.0+b")]);
    assert_eq!(
        config,
        "url = \"https://registry.npmjs.org/@s%2fa/1.0.0%2bb\"\n"
    );
}

#[test]
fn each_answer_is_of_the_one_asked_in_its_place() {
    let text =
        format!("{REACT}\n200\n\"version not found\"\n404\n\n000\nnot json\n200\n{{}}\n503\n");
    let answers = answers(&text);
    let kinds: Vec<_> = answers
        .iter()
        .map(|a| match a {
            Answer::Record(r) => &r.name[..],
            Answer::None => "none",
            Answer::Unreachable => "unreachable",
        })
        .collect();
    assert_eq!(
        kinds,
        ["react", "none", "unreachable", "none", "unreachable"]
    );
}

/// Class: a package nobody touched that is called another than the signed one.
#[test]
fn what_an_archive_holds_is_the_same_however_npm_lays_it_out() {
    use tar::EntryType::{Directory, Regular};
    let (r, d) = (Regular, Directory);
    let manifest = br#"{"name":"a","version":"1.0.0","bin":"cmd.js"}"#;
    let bytes = archive(&[
        ("package/package.json", r, 0o644, manifest),
        ("package/cmd.js", r, 0o644, b"#!/usr/bin/env node\r\nx"),
        ("package/.gitignore", r, 0o644, b"x"),
        ("package/./any", r, 0o611, b"x"),
        ("package/empty", d, 0o755, b""),
        ("package/notes/.DS_Store", r, 0o644, b"text"),
        ("package/test/node_modules/util/index.js", r, 0o644, b"x"),
        ("package/test/node_modules/foo.js", r, 0o644, b"x"),
    ]);
    let rig = Rig::bare();
    let npm = crate::packages::tests::Npm::new(&rig);
    npm.cache(&url_of(&package("a", "1.0.0")), &bytes);
    let installed: &[(&str, &str, u32)] = &[
        (
            "package.json",
            std::str::from_utf8(manifest).unwrap(),
            0o644,
        ),
        ("test/node_modules/util/index.js", "x", 0o644),
        ("test/node_modules/foo.js", "x", 0o644),
    ];
    let by_npm: &[(&str, &str, u32)] = &[
        ("cmd.js", "#!/usr/bin/env node\nx", 0o755),
        (".npmignore", "x", 0o644),
        ("any", "x", 0o644),
        ("notes/.DS_Store", crate::packages::tests::FINDER, 0o644),
    ];
    let by_pnpm: &[(&str, &str, u32)] = &[
        ("cmd.js", "#!/usr/bin/env node\r\nx", 0o644),
        (".gitignore", "x", 0o644),
        ("any", "x", 0o755),
        ("notes/.DS_Store", "text", 0o644),
    ];
    let ask = |asked: &[&Package]| -> Vec<Answer> {
        let answer = |p: &&Package| Answer::Record(record(p, &integrity(&bytes)));
        asked.iter().map(answer).collect()
    };
    for (n, files) in [by_npm, by_pnpm].into_iter().enumerate() {
        let at = format!("node_modules/a{n}");
        for (path, content, mode) in installed.iter().chain(files) {
            let path = format!("{at}/{path}");
            rig.write(&[(&path, content)]);
            let mode = std::os::unix::fs::PermissionsExt::from_mode(*mode);
            std::fs::set_permissions(rig.at("p").join(path), mode).unwrap();
        }
        // What is installed in it since is not its own.
        rig.write(&[(&format!("{at}/node_modules/b/index.js"), "x")]);
        let id = rig.package(&at);
        let of = |id| {
            prove(
                &[(package("a", "1.0.0"), id)],
                Some(&rig.at("npm")),
                Some(only(&ask)),
                &keys(),
                &|| false,
            )
        };
        assert_eq!(of(id), [Proof::Signed], "{at}");
        rig.write(&[(&format!("{at}/test/node_modules/evil.js"), "x")]);
        assert_eq!(of(rig.package(&at)), [Proof::Other], "{at}");
    }
}

/// `esbuild` puts the program of its package for the machine in the place of a file of its own as it is installed.
#[test]
fn a_file_taken_from_another_signed_package_is_told_and_any_other_is_a_difference() {
    let r = tar::EntryType::Regular;
    let manifest = br#"{"name":"esbuild","bin":"bin/esbuild"}"#;
    let esbuild = archive(&[
        ("package/package.json", r, 0o644, manifest),
        ("package/bin/esbuild", r, 0o755, b"script"),
    ]);
    let native = |text: &[u8]| {
        archive(&[
            ("package/package.json", r, 0o644, b"{}"),
            ("package/bin/esbuild", r, 0o755, text),
        ])
    };
    // What each version of each package is, as the registry has it.
    let all = [
        (package("esbuild", "1.0.0"), esbuild),
        (package("@esbuild/x", "1.0.0"), native(b"native")),
        (package("@esbuild/x", "2.0.0"), native(b"older")),
        (package("other", "1.0.0"), native(b"another")),
    ];
    let of = |p: &Package| {
        all.iter()
            .find(|(package, _)| package == p)
            .map(|(_, a)| a.clone())
    };
    let ask = |asked: &[&Package]| -> Vec<Answer> {
        let answer = |p: &&Package| Answer::Record(record(p, &integrity(&of(p).unwrap())));
        asked.iter().map(answer).collect()
    };
    let fetch =
        |p: &Package| -> Option<Box<dyn Read>> { Some(Box::new(std::io::Cursor::new(of(p)?))) };
    let registry = Registry {
        ask: &ask,
        fetch: &fetch,
    };
    let installed = |text: &[u8]| {
        crate::packages::content_of(&archive(&[
            ("package/package.json", r, 0o644, manifest),
            ("package/bin/esbuild", r, 0o755, text),
        ]))
    };
    let judge = |text: &[u8], beside: &[(Package, Id)]| {
        let mut packages = vec![(package("esbuild", "1.0.0"), installed(text))];
        packages.extend(beside.iter().cloned());
        prove(&packages, None, Some(registry), &keys(), &|| false)[0]
    };
    let content = |n: usize| (all[n].0.clone(), crate::packages::content_of(&all[n].1));
    let beside = [content(3), content(2), content(1)];
    assert_eq!(judge(b"script", &[]), Proof::Signed);
    assert_eq!(judge(b"native", &beside), Proof::SignedWith(3));
    assert_eq!(judge(b"evil", &beside), Proof::Other);
    // Of another version, of a package that is not one of its own, or of one that is not there or not as signed.
    assert_eq!(judge(b"older", &beside), Proof::Other);
    assert_eq!(judge(b"another", &beside), Proof::Other);
    assert_eq!(judge(b"native", &beside[..2]), Proof::Other);
    // Only the one package takes a file.
    let other = |name: &str| {
        let packages = [(package(name, "1.0.0"), installed(b"native")), content(1)];
        let of = |p: &Package| {
            if p.name == name {
                of(&package("esbuild", "1.0.0"))
            } else {
                of(p)
            }
        };
        let ask = |asked: &[&Package]| -> Vec<Answer> {
            let answer = |p: &&Package| Answer::Record(record(p, &integrity(&of(p).unwrap())));
            asked.iter().map(answer).collect()
        };
        let fetch =
            |p: &Package| -> Option<Box<dyn Read>> { Some(Box::new(std::io::Cursor::new(of(p)?))) };
        let registry = Registry {
            ask: &ask,
            fetch: &fetch,
        };
        prove(&packages, None, Some(registry), &keys(), &|| false)[0]
    };
    assert_eq!(other("esbuild"), Proof::SignedWith(1));
    assert_eq!(other("esbuilt"), Proof::Other);
    // One whose archive cannot be had could have given it.
    let lost = |p: &Package| -> Option<Box<dyn Read>> {
        Some(Box::new(std::io::Cursor::new(
            of(p).filter(|_| p.name == "esbuild")?,
        )))
    };
    let registry_lost = Registry {
        ask: &ask,
        fetch: &lost,
    };
    let packages = [
        (package("esbuild", "1.0.0"), installed(b"native")),
        content(1),
    ];
    let proof = prove(&packages, None, Some(registry_lost), &keys(), &|| false)[0];
    assert_eq!(proof, Proof::Unproven(Unproven::NoArchive));
    // One that the registry does not have is no excuse.
    let known = |asked: &[&Package]| -> Vec<Answer> {
        let answer = |p: &&Package| match of(p) {
            Some(archive) => Answer::Record(record(p, &integrity(&archive))),
            None => Answer::None,
        };
        asked.iter().map(answer).collect()
    };
    let registry_known = Registry {
        ask: &known,
        fetch: &fetch,
    };
    let packages = [
        (package("esbuild", "1.0.0"), installed(b"evil")),
        (package("@esbuild/invented", "1.0.0"), [0; 20]),
    ];
    let proofs = prove(&packages, None, Some(registry_known), &keys(), &|| false);
    assert_eq!(
        proofs,
        [Proof::Other, Proof::Unproven(Unproven::NoSignature)]
    );
    let changed = (package("@esbuild/x", "1.0.0"), [0; 20]);
    assert_eq!(judge(b"native", &[changed]), Proof::Other);
}

/// Class: a comparison that goes on when nobody waits for it, and one that reads an archive again for each place it is in.
#[test]
fn each_archive_is_fetched_once_and_nothing_when_it_was_stopped() {
    let (good, content) = packed("good");
    let ask = |asked: &[&Package]| -> Vec<Answer> {
        let answer = |p: &&Package| Answer::Record(record(p, &integrity(&good)));
        asked.iter().map(answer).collect()
    };
    let fetched = AtomicUsize::new(0);
    let fetch = |_: &Package| -> Option<Box<dyn Read>> {
        fetched.fetch_add(1, Ordering::Relaxed);
        Some(Box::new(std::io::Cursor::new(good.clone())))
    };
    let registry = Registry {
        ask: &ask,
        fetch: &fetch,
    };
    // Twenty tampered, and as many that could have given the file.
    let one = |name: &str, id: Id| (package(name, "1.0.0"), id);
    let mut packages = vec![one("esbuild", [0; 20]); 20];
    packages.extend(vec![one("@esbuild/x", content); 20]);
    let proofs = prove(&packages, None, Some(registry), &keys(), &|| false);
    assert_eq!((proofs[0], proofs[20]), (Proof::Other, Proof::Signed));
    assert_eq!(fetched.swap(0, Ordering::Relaxed), 2);
    let asked = AtomicBool::new(false);
    let ask = |_: &[&Package]| -> Vec<Answer> {
        asked.store(true, Ordering::Relaxed);
        Vec::new()
    };
    let registry = Registry {
        ask: &ask,
        fetch: &fetch,
    };
    prove(&packages, None, Some(registry), &keys(), &|| true);
    assert!(!asked.load(Ordering::Relaxed) && fetched.load(Ordering::Relaxed) == 0);
    // Stopped while one is fetched, it is not fetched again.
    let stopped = AtomicBool::new(false);
    let fetched = AtomicUsize::new(0);
    let fetch = |_: &Package| -> Option<Box<dyn Read>> {
        fetched.fetch_add(1, Ordering::Relaxed);
        stopped.store(true, Ordering::Relaxed);
        None
    };
    let ask = |asked: &[&Package]| -> Vec<Answer> {
        let answer = |p: &&Package| Answer::Record(record(p, &integrity(&good)));
        asked.iter().map(answer).collect()
    };
    let registry = Registry {
        ask: &ask,
        fetch: &fetch,
    };
    prove(&packages[..1], None, Some(registry), &keys(), &|| {
        stopped.load(Ordering::Relaxed)
    });
    assert_eq!(fetched.load(Ordering::Relaxed), 1);
}
