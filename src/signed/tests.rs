// SPDX-License-Identifier: Apache-2.0
//! Signatures, one of npm's own and others of a registry made here. None of these tests uses the network.

use p256::ecdsa::SigningKey;
use p256::ecdsa::signature::Signer;
use p256::pkcs8::EncodePublicKey;
use std::path::Path;

use super::Proved as Proof;
use super::*;
use crate::compose::tests::Rig;
use crate::packages::address::Address;
use crate::packages::cache::Files;
use crate::packages::npm::signatures::{
    Dist, REGISTRY, Record, Signature as Signed, came_as, url_of,
};
use crate::packages::npm::tests::{archive, content_of, integrity, managers};
use crate::packages::npm::{NPM, Npm};
use crate::packages::tests::Made;
use crate::packages::{Adapter, Place, npm::signatures::sha512_of};

/// What the registry said of `react@19.0.0` on 2026-12-23.
const REACT: &str = r#"{"name": "react", "version": "19.0.0", "dist": {"integrity": "sha512-V8AVnmPIICiWpGfm6GLzCR/W5FXLchHop40W4nXBmdlEceh16rCN8O8LNWm5bh5XUX91fh7KpA+W0TgMKmgTpQ==", "signatures": [{"sig": "MEUCIQD6MgQp7aoIJifs55bSi1ltm8adajf82MUSHQnuhdKnoAIgBon/T6FHtXQHG33bRopiZQcqVdQwZW1+KDGJhWKlF/U=", "keyid": "SHA256:jl3bwswu80PjjokCgh0o2w5c2U4LhQAE57gj9cz1kzA"}]}}"#;

const KEY: &str = "SHA256:test";

type Ask<'a> = &'a dyn Fn(&[&Package]) -> Vec<Answer>;
type Fetch<'a> = &'a (dyn Fn(&Package) -> Option<Box<dyn Read>> + Sync);

/// A registry, by the packages it is asked about.
#[derive(Clone, Copy)]
struct Registry<'a> {
    ask: Ask<'a>,
    fetch: Fetch<'a>,
}

/// A registry that is asked and gives no archive.
fn only(ask: Ask) -> Registry {
    Registry {
        ask,
        fetch: &|_| None,
    }
}

/// The path of an address of npm's registry, which every one that is asked has to be.
fn path(url: &Url) -> String {
    let path = url.as_str().strip_prefix(REGISTRY).unwrap();
    path[1..].replace("%2f", "/").replace("%2b", "+")
}

/// The package that `url` asks about.
fn asked(url: &Url) -> Package {
    let path = path(url);
    let (name, version) = path.rsplit_once('/').unwrap();
    package(name, version)
}

/// The package whose archive is at `url`.
fn archived(url: &Url) -> Package {
    let path = path(url);
    let (name, file) = path.split_once("/-/").unwrap();
    let base = format!("{}-", name.rsplit('/').next().unwrap());
    let version = file.strip_prefix(&base).unwrap().strip_suffix(".tgz");
    package(name, version.unwrap())
}

/// What is known of packages of npm's, with the cache at `cache` and a registry that signs with the key made here.
fn prove(
    packages: &[(Package, Id)],
    cache: Option<&Path>,
    registry: Option<Registry>,
    stop: Stop,
) -> Vec<Proof> {
    let one = |(package, id): &(Package, Id)| Asked {
        manager: "npm",
        package: package.clone(),
        id: *id,
        may_ask: true,
        at_host: false,
    };
    let packages: Vec<_> = packages.iter().map(one).collect();
    prove_all(&packages, cache, registry, stop)
}

/// The same, of packages that may not all be asked about.
fn prove_all(
    packages: &[Asked],
    cache: Option<&Path>,
    registry: Option<Registry>,
    stop: Stop,
) -> Vec<Proof> {
    let all = managers(cache, None);
    let of = |network| {
        let proofs = super::prove(packages, &all, network, stop);
        proofs.into_iter().map(super::Proof::is).collect()
    };
    let Some(Registry { ask, fetch }) = registry else {
        return of(None);
    };
    of(Some(Network {
        ask: &|urls| {
            let packages: Vec<_> = urls.iter().map(asked).collect();
            ask(&packages.iter().collect::<Vec<_>>())
        },
        fetch: &|url| fetch(&archived(url)),
    }))
}

fn signed_hash(package: &Package, dist: &Dist, host: &dyn Host) -> Result<Hash, Unproven> {
    super::signed_hash(host, package, &dist.clone().word(package))
}

fn signer() -> SigningKey {
    SigningKey::from_slice(&[7; 32]).unwrap()
}

/// The keys of the registry made here.
pub(crate) fn keys() -> &'static [(&'static str, &'static str)] {
    let der = signer().verifying_key().to_public_key_der().unwrap();
    let key = STANDARD.encode(der.as_bytes());
    Box::leak(Box::new([(KEY, &*key.leak())]))
}

fn record_of(package: &Package, integrity: &str) -> Record {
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

/// The registry's answer about `package`, whose archive has this hash.
fn record(package: &Package, integrity: &str) -> Answer {
    let Record {
        name,
        version,
        dist,
    } = record_of(package, integrity);
    let signed = &dist.signatures[0];
    let answer = serde_json::json!({"name": name, "version": version, "dist": {
        "integrity": dist.integrity, "signatures": [{"keyid": signed.keyid, "sig": signed.sig}],
    }});
    Answer::Text(answer.to_string())
}

/// A registry that signed what the cache at `npm` has for each version.
pub(crate) fn honest(npm: &Path) -> impl Fn(&[Url]) -> Vec<Answer> {
    let managers = managers(Some(npm), None);
    move |urls| {
        let files = managers.get("npm").unwrap().files();
        let answer = |p: Package| match came_as(&files, &url_of(&p)) {
            Some(Hash::Sha512(hash)) => record(&p, &format!("sha512-{}", STANDARD.encode(hash))),
            _ => Answer::None,
        };
        urls.iter().map(asked).map(answer).collect()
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
    let content = content_of(&bytes);
    (bytes, content)
}

#[test]
fn the_signature_npm_gave_holds_for_that_name_version_and_hash_alone() {
    let record: Record = serde_json::from_str(REACT).unwrap();
    let react = package("react", "19.0.0");
    let integrity = record.dist.integrity.clone().unwrap();
    assert_eq!(
        signed_hash(&react, &record.dist, NPM.host().unwrap()),
        Ok(sha512_of(&integrity).unwrap())
    );
    for other in [package("react", "19.0.1"), package("reactt", "19.0.0")] {
        assert_eq!(
            signed_hash(&other, &record.dist, NPM.host().unwrap()),
            Err(Unproven::BadSignature)
        );
    }
    let spoilt = |spoil: fn(&mut Dist)| {
        let mut dist = record.dist.clone();
        spoil(&mut dist);
        signed_hash(&react, &dist, NPM.host().unwrap()).unwrap_err()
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

/// The registry signs the hash as it writes it. That text is made again from the hash that was read of it, and one that is not read proves
/// nothing, but a signature over it that does not hold is told all the same.
#[test]
fn the_text_npm_signed_is_that_of_the_hash_and_of_no_other_way_to_write_it() {
    let a = package("a", "1.0.0");
    let whole = integrity(b"x");
    let npm = NPM.host().unwrap();
    let made = Npm::signed_by(keys());
    let text = npm.message(&a, &sha512_of(&whole).unwrap());
    assert_eq!(text, format!("a@1.0.0:{whole}"));
    // The last letter before the padding has four bits that say nothing, and here they are not zero.
    let last = whole.trim_end_matches('=').len() - 1;
    let next = char::from(whole.as_bytes()[last] + 1);
    let loose = format!("{}{next}==", &whole[..last]);
    let all = [
        "sha1-9H3xFfzKDJlYLxxH3uCCvpPbC+w=".to_owned(),
        format!("{whole} {}", integrity(b"y")),
        format!(" {whole}"),
        whole.trim_end_matches('=').to_owned(),
        loose,
        String::new(),
    ];
    for integrity in all {
        let mut dist = record_of(&a, &integrity).dist;
        let says = |dist: &Dist| signed_hash(&a, dist, made.host().unwrap());
        assert_eq!(says(&dist), Err(Unproven::NoSignature), "{integrity:?}");
        dist.signatures[0].sig = record_of(&a, "other").dist.signatures[0].sig.clone();
        assert_eq!(says(&dist), Err(Unproven::BadSignature), "{integrity:?}");
    }
}

#[test]
fn a_content_is_proved_by_the_signed_archive_and_by_nothing_else() {
    let rig = Rig::bare();
    let npm = crate::packages::npm::tests::Npm::new(&rig);
    let (good, content) = packed("good");
    let (bad, bad_content) = packed("bad");
    let a = package("a", "1.0.0");
    let cache = rig.at("npm");
    let signs_good = |asked: &[&Package]| -> Vec<Answer> {
        let answer = |p: &&Package| record(p, &integrity(&good));
        asked.iter().map(answer).collect()
    };
    let one = |id: Id, ask: Option<Ask>| {
        prove(&[(a.clone(), id)], Some(&cache), ask.map(only), &|| false)[0]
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
    let other = |_: &[&Package]| vec![record(&package("a", "2.0.0"), &integrity(&good))];
    assert_eq!(one(content, Some(&other)), unproven(Unproven::NoSignature));
}

/// Class: an archive from the network that is not the signed one.
#[test]
fn an_archive_that_is_fetched_counts_only_with_the_signed_hash() {
    let (good, content) = packed("good");
    let (bad, bad_content) = packed("bad");
    let a = package("a", "1.0.0");
    let ask = |asked: &[&Package]| -> Vec<Answer> {
        let answer = |p: &&Package| record(p, &integrity(&good));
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
        prove(&[(a.clone(), id)], None, Some(registry), &|| false)[0]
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
    let npm = crate::packages::npm::tests::Npm::new(&rig);
    let (good, content) = packed("good");
    let scoped = package("@s/a", "1.0.0");
    npm.cache(&url_of(&scoped), &good);
    let word = record_of(&scoped, &integrity(&good));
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
    let proofs = || prove(&twice, Some(&cache), Some(only(&ask)), &|| false);
    assert_eq!(proofs(), [Proof::Signed; 2]);
    assert_eq!(*asked.lock().unwrap(), 0);
    // Nobody answers, so what the cache has against it stays.
    npm.cache(&address, all("eA==").as_bytes());
    assert_eq!(proofs(), [Proof::Unproven(Unproven::BadSignature); 2]);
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
        let proof = prove(&[(one, [0; 20])], None, Some(only(&ask)), &|| false);
        assert_eq!(proof, [Proof::Unproven(Unproven::Unasked)]);
    }
    let at = NPM.host().unwrap().word_at(&package("@s/a", "1.0.0+b"));
    let config = config(&[at.url().unwrap()]);
    assert_eq!(
        config,
        "url = \"https://registry.npmjs.org/@s%2fa/1.0.0%2bb\"\n"
    );
}

/// Class: a refusal told as silence, for which the lockfile stands.
#[test]
fn a_host_that_refuses_has_answered() {
    let of = |status: &str| {
        let mut all = answers(&format!("{{}}\n{status}\n"));
        assert_eq!(all.len(), 1, "{status}");
        match all.remove(0) {
            Answer::Text(_) => "text",
            Answer::None => "none",
            Answer::Unreachable => "unreachable",
        }
    };
    for no in [
        "400", "401", "402", "403", "404", "405", "406", "407", "409", "410", "418", "422", "451",
        "499",
    ] {
        assert_eq!(of(no), "none", "{no}");
    }
    // What can be another the next time says nothing of the package, nor does what leads elsewhere.
    for silent in [
        "000", "100", "204", "206", "301", "302", "304", "408", "429", "500", "502", "503", "504",
        "599", "600", "999",
    ] {
        assert_eq!(of(silent), "unreachable", "{silent}");
    }
    assert_eq!(of("200"), "text");
}

/// Class: what the cache has of a host's word against a package, told as if nothing was there.
#[test]
fn a_cached_word_that_does_not_hold_stays_until_the_host_answers() {
    let rig = Rig::bare();
    let npm = crate::packages::npm::tests::Npm::new(&rig);
    let (good, content) = packed("good");
    let a = package("a", "1.0.0");
    npm.cache(&url_of(&a), &good);
    let cache = rig.at("npm");
    let keep = |integrity: &str, signatures: serde_json::Value| {
        let all = serde_json::json!({"versions": {"1.0.0": {"dist": {
            "integrity": integrity, "signatures": signatures,
        }}}});
        npm.cache(&format!("{REGISTRY}/a"), all.to_string().as_bytes());
    };
    let own = record_of(&a, &integrity(&good)).dist.signatures.remove(0);
    let one = |keyid: &str, sig: &str| serde_json::json!([{"keyid": keyid, "sig": sig}]);
    let of = |may_ask: bool, registry: Option<Registry>| {
        let one = Asked {
            manager: "npm",
            package: a.clone(),
            id: content,
            may_ask,
            at_host: false,
        };
        prove_all(&[one], Some(&cache), registry, &|| false)[0]
    };
    let silent = |asked: &[&Package]| asked.iter().map(|_| Answer::Unreachable).collect();
    let answers = |asked: &[&Package]| -> Vec<Answer> {
        let answer = |p: &&Package| record(p, &integrity(&good));
        asked.iter().map(answer).collect()
    };
    let no = |asked: &[&Package]| asked.iter().map(|_| Answer::None).collect();
    let nobody = |_: &[&Package]| -> Vec<Answer> { panic!("asked") };
    let (whole, sha1) = (integrity(&good), "sha1-9H3xFfzKDJlYLxxH3uCCvpPbC+w=");
    let of_sha1 = record_of(&a, sha1).dist.signatures.remove(0).sig;
    for (hash, signatures, why) in [
        (&whole[..], one(KEY, "eA=="), Some(Unproven::BadSignature)),
        (
            &integrity(b"other"),
            one(KEY, &own.sig),
            Some(Unproven::BadSignature),
        ),
        (
            &whole,
            one("SHA256:new", &own.sig),
            Some(Unproven::UnknownKey),
        ),
        // What it signed is of a kind that is not read.
        (sha1, one(KEY, &of_sha1), Some(Unproven::NoSignature)),
        // With no signature it says nothing.
        (&whole, serde_json::json!([]), None),
    ] {
        keep(hash, signatures);
        let stays = |other| Proof::Unproven(why.unwrap_or(other));
        let what = format!("{why:?}");
        assert_eq!(of(true, None), stays(Unproven::Offline), "{what}");
        assert_eq!(
            of(true, Some(only(&silent))),
            stays(Unproven::Unreachable),
            "{what}"
        );
        assert_eq!(of(false, None), stays(Unproven::Unasked), "{what}");
        assert_eq!(
            of(false, Some(only(&nobody))),
            stays(Unproven::Unasked),
            "{what}"
        );
        // The host's own answer is newer.
        assert_eq!(of(true, Some(only(&answers))), Proof::Signed, "{what}");
        let none = Proof::Unproven(Unproven::NoSignature);
        assert_eq!(of(true, Some(only(&no))), none, "{what}");
    }
}

/// Class: the name of a package told to a host that may not be asked about it, also when another place of it may be; and what is known against one
/// that nobody is asked about, not told.
#[test]
fn a_package_nobody_may_be_asked_about_is_proved_by_the_caches_alone() {
    let rig = Rig::bare();
    let npm = crate::packages::npm::tests::Npm::new(&rig);
    let ((good, content), (_, evil)) = (packed("good"), packed("evil"));
    let a = package("a", "1.0.0");
    let cache = rig.at("npm");
    let asked = Mutex::new(0);
    let ask = |all: &[&Package]| -> Vec<Answer> {
        *asked.lock().unwrap() += all.len();
        all.iter().map(|p| record(p, &integrity(&good))).collect()
    };
    let fetch = |_: &Package| -> Option<Box<dyn Read>> {
        *asked.lock().unwrap() += 1;
        Some(Box::new(std::io::Cursor::new(good.clone())))
    };
    let of = |all: &[(Id, bool)], is_offline: bool| {
        let one = |(id, may_ask): &(Id, bool)| Asked {
            manager: "npm",
            package: a.clone(),
            id: *id,
            may_ask: *may_ask,
            at_host: false,
        };
        let all: Vec<_> = all.iter().map(one).collect();
        let registry = Registry {
            ask: &ask,
            fetch: &fetch,
        };
        let registry = (!is_offline).then_some(registry);
        let proofs = prove_all(&all, Some(&cache), registry, &|| false);
        (proofs, std::mem::take(&mut *asked.lock().unwrap()))
    };
    let unproven = Proof::Unproven;
    for is_offline in [true, false] {
        let one = |id| of(&[(id, false)], is_offline);
        assert_eq!(one(content), (vec![unproven(Unproven::Unasked)], 0));
    }
    // One of two places may be asked about, and what is said of that one is not of the other.
    let two = [(content, false), (content, true)];
    let proofs = vec![unproven(Unproven::Unasked), Proof::Signed];
    assert_eq!(of(&two, false), (proofs, 2));
    // The signed word is in the cache, and then the archive too.
    let dist = record_of(&a, &integrity(&good)).dist;
    let all = serde_json::json!({"versions": {"1.0.0": {"dist": {
        "integrity": dist.integrity,
        "signatures": [{"keyid": dist.signatures[0].keyid, "sig": dist.signatures[0].sig}],
    }}}});
    npm.cache(&format!("{REGISTRY}/a"), all.to_string().as_bytes());
    for is_offline in [true, false] {
        for id in [content, evil] {
            let none = vec![unproven(Unproven::NoArchive)];
            assert_eq!(of(&[(id, false)], is_offline), (none, 0));
        }
    }
    npm.cache("https://elsewhere.example/a", &good);
    for is_offline in [true, false] {
        for (id, want) in [(content, Proof::Signed), (evil, Proof::Other)] {
            assert_eq!(of(&[(id, false)], is_offline), (vec![want], 0));
        }
    }
}

/// Class: a known contradiction lost, because the package that it is about may not be asked about in this folder. And the other way round: a step
/// lent by what was said of another folder.
#[test]
fn what_is_said_of_one_folder_speaks_against_another_at_the_same_address_and_never_for_it() {
    let ((good, content), (evil_bytes, evil)) = (packed("good"), packed("evil"));
    let (a, b) = (package("a", "1.0.0"), package("b", "1.0.0"));
    let one = |package: &Package, id: Id, may_ask: bool, at_host: bool| Asked {
        manager: "npm",
        package: package.clone(),
        id,
        may_ask,
        at_host,
    };
    let asked = one(&a, content, true, false);
    let names = Mutex::new(Vec::new());
    let signs = |all: &[&Package]| -> Vec<Answer> {
        names
            .lock()
            .unwrap()
            .extend(all.iter().map(ToString::to_string));
        all.iter().map(|p| record(p, &integrity(&good))).collect()
    };
    let no = |all: &[&Package]| -> Vec<Answer> { all.iter().map(|_| Answer::None).collect() };
    let gives = |_: &Package| -> Option<Box<dyn Read>> {
        Some(Box::new(std::io::Cursor::new(good.clone())))
    };
    let none = |_: &Package| -> Option<Box<dyn Read>> { None };
    let other = |_: &Package| -> Option<Box<dyn Read>> {
        Some(Box::new(std::io::Cursor::new(evil_bytes.clone())))
    };
    let of = |last: Asked, ask: Ask, fetch: Fetch| {
        let all = [asked.clone(), last];
        let proofs = prove_all(&all, None, Some(Registry { ask, fetch }), &|| false);
        proofs[1]
    };
    let unasked = Proof::Unproven(Unproven::Unasked);
    assert_eq!(of(one(&a, evil, false, true), &signs, &gives), Proof::Other);
    // It is that one, and nobody said so of this folder.
    assert_eq!(of(one(&a, content, false, true), &signs, &gives), unasked);
    // From another address it is another package.
    assert_eq!(of(one(&a, evil, false, false), &signs, &gives), unasked);
    // Of another name or version nothing was said.
    assert_eq!(of(one(&b, evil, false, true), &signs, &gives), unasked);
    let later = package("a", "1.0.1");
    assert_eq!(of(one(&later, evil, false, true), &signs, &gives), unasked);
    // Nothing was signed.
    assert_eq!(of(one(&a, evil, false, true), &no, &gives), unasked);
    // A signed hash is known, and nothing was compared with it: as with a word in the cache.
    let no_archive = Proof::Unproven(Unproven::NoArchive);
    for fetch in [&none as Fetch, &other] {
        assert_eq!(of(one(&a, evil, false, true), &signs, fetch), no_archive);
    }
    // No other name was told.
    let names = names.into_inner().unwrap();
    assert!(names.iter().all(|name| name == "a@1.0.0"), "{names:?}");
    // By itself it is not asked about, whatever its address is.
    let alone = [one(&a, evil, false, true)];
    let nobody = |_: &[&Package]| -> Vec<Answer> { panic!("asked") };
    let registry = Registry {
        ask: &nobody,
        fetch: &none,
    };
    assert_eq!(
        prove_all(&alone, None, Some(registry), &|| false),
        [unasked]
    );
}

/// The same, when the signed word is in the cache and its archive is not: it is fetched for the folder that may be asked about alone.
#[test]
fn an_archive_fetched_for_one_folder_speaks_against_another_at_the_same_address() {
    let rig = Rig::bare();
    let npm = crate::packages::npm::tests::Npm::new(&rig);
    let ((good, content), (_, evil)) = (packed("good"), packed("evil"));
    let a = package("a", "1.0.0");
    let dist = record_of(&a, &integrity(&good)).dist;
    let all = serde_json::json!({"versions": {"1.0.0": {"dist": {
        "integrity": dist.integrity,
        "signatures": [{"keyid": dist.signatures[0].keyid, "sig": dist.signatures[0].sig}],
    }}}});
    npm.cache(&format!("{REGISTRY}/a"), all.to_string().as_bytes());
    let fetched = Mutex::new(0);
    let fetch = |_: &Package| -> Option<Box<dyn Read>> {
        *fetched.lock().unwrap() += 1;
        Some(Box::new(std::io::Cursor::new(good.clone())))
    };
    let nobody = |_: &[&Package]| -> Vec<Answer> { panic!("asked") };
    let no_archive = Proof::Unproven(Unproven::NoArchive);
    for (id, at_host, want) in [
        (evil, true, Proof::Other),
        // It is that one, and nobody was asked for it for this folder.
        (content, true, no_archive),
        (evil, false, no_archive),
    ] {
        let one = |id, may_ask, at_host| Asked {
            manager: "npm",
            package: a.clone(),
            id,
            may_ask,
            at_host,
        };
        let both = [one(content, true, false), one(id, false, at_host)];
        let registry = Registry {
            ask: &nobody,
            fetch: &fetch,
        };
        let proofs = prove_all(&both, Some(&rig.at("npm")), Some(registry), &|| false);
        assert_eq!(proofs, [Proof::Signed, want], "{at_host}");
        assert_eq!(std::mem::take(&mut *fetched.lock().unwrap()), 1);
    }
}

#[test]
fn each_answer_is_of_the_one_asked_in_its_place() {
    let text =
        format!("{REACT}\n200\n\"version not found\"\n404\n\n000\nnot json\n200\n{{}}\n503\n");
    let answers = answers(&text);
    let kinds: Vec<_> = answers
        .iter()
        .map(|a| match a {
            // What is no answer about it says as much as none.
            Answer::Text(text) => {
                let word = NPM.host().unwrap().word(&package("react", "19.0.0"), text);
                word.map_or("none", |_| "react")
            }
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
    let npm = crate::packages::npm::tests::Npm::new(&rig);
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
        (
            "notes/.DS_Store",
            crate::packages::npm::tests::FINDER,
            0o644,
        ),
    ];
    let by_pnpm: &[(&str, &str, u32)] = &[
        ("cmd.js", "#!/usr/bin/env node\r\nx", 0o644),
        (".gitignore", "x", 0o644),
        ("any", "x", 0o755),
        ("notes/.DS_Store", "text", 0o644),
    ];
    let ask = |asked: &[&Package]| -> Vec<Answer> {
        let answer = |p: &&Package| record(p, &integrity(&bytes));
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
        let answer = |p: &&Package| record(p, &integrity(&of(p).unwrap()));
        asked.iter().map(answer).collect()
    };
    let fetch =
        |p: &Package| -> Option<Box<dyn Read>> { Some(Box::new(std::io::Cursor::new(of(p)?))) };
    let registry = Registry {
        ask: &ask,
        fetch: &fetch,
    };
    let installed = |text: &[u8]| {
        content_of(&archive(&[
            ("package/package.json", r, 0o644, manifest),
            ("package/bin/esbuild", r, 0o755, text),
        ]))
    };
    let judge = |text: &[u8], beside: &[(Package, Id)]| {
        let mut packages = vec![(package("esbuild", "1.0.0"), installed(text))];
        packages.extend(beside.iter().cloned());
        prove(&packages, None, Some(registry), &|| false)[0]
    };
    let content = |n: usize| (all[n].0.clone(), content_of(&all[n].1));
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
            let answer = |p: &&Package| record(p, &integrity(&of(p).unwrap()));
            asked.iter().map(answer).collect()
        };
        let fetch =
            |p: &Package| -> Option<Box<dyn Read>> { Some(Box::new(std::io::Cursor::new(of(p)?))) };
        let registry = Registry {
            ask: &ask,
            fetch: &fetch,
        };
        prove(&packages, None, Some(registry), &|| false)[0]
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
    let proof = prove(&packages, None, Some(registry_lost), &|| false)[0];
    assert_eq!(proof, Proof::Unproven(Unproven::NoArchive));
    // One that the registry does not have is no excuse.
    let known = |asked: &[&Package]| -> Vec<Answer> {
        let answer = |p: &&Package| match of(p) {
            Some(archive) => record(p, &integrity(&archive)),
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
    let proofs = prove(&packages, None, Some(registry_known), &|| false);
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
        let answer = |p: &&Package| record(p, &integrity(&good));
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
    let proofs = prove(&packages, None, Some(registry), &|| false);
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
    prove(&packages, None, Some(registry), &|| true);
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
        let answer = |p: &&Package| record(p, &integrity(&good));
        asked.iter().map(answer).collect()
    };
    let registry = Registry {
        ask: &ask,
        fetch: &fetch,
    };
    prove(&packages[..1], None, Some(registry), &|| {
        stopped.load(Ordering::Relaxed)
    });
    assert_eq!(fetched.load(Ordering::Relaxed), 1);
}

/// Class: the name of a package told to a host that is not its own.
#[test]
fn each_host_is_asked_about_its_own_packages_alone() {
    /// One that signs nothing, at the host it has for a name.
    struct Other(&'static str);
    impl Host for Other {
        fn keys(&self) -> &[(&str, &str)] {
            &[]
        }
        fn word_at(&self, package: &Package) -> Address {
            Address {
                host: self.0.to_owned(),
                path: format!("/{}", package.name),
            }
        }
        fn archive_at(&self, package: &Package) -> Address {
            self.word_at(package)
        }
        fn message(&self, package: &Package, _: &Hash) -> String {
            package.to_string()
        }
        fn word(&self, _: &Package, _: &str) -> Option<Word> {
            Some(Word {
                reference: Ok(Hash::Sha256([0; 32])),
                signed: None,
                withdrawn: false,
            })
        }
        fn cached_word(&self, _: &Files, package: &Package) -> Option<Word> {
            self.word(package, "")
        }
        fn cached_archive(&self, _: &Hash) -> Option<Place> {
            None
        }
        fn cached_as(&self, _: &Files, _: &Package) -> Option<Hash> {
            None
        }
    }
    let made = |name, host| -> (&'static dyn Adapter, _) {
        let mut made = Made::new(name, &[], &[]);
        made.host = host;
        (Box::leak(Box::new(made)), vec![])
    };
    let all = Managers::new([
        (&NPM as &dyn Adapter, vec![None, None]),
        made("other", Some(&Other("other.example"))),
        made("hostile", Some(&Other("u@evil.example:80"))),
        made("mute", None),
    ]);
    let one = |manager| Asked {
        manager,
        package: package("a", "1.0.0"),
        id: [0; 20],
        may_ask: true,
        at_host: false,
    };
    let packages = ["other", "npm", "hostile", "mute", "unknown", "npm"].map(one);
    let asked = Mutex::new(Vec::new());
    let ask = |urls: &[Url]| {
        let urls: Vec<_> = urls.iter().map(|url| url.as_str().to_owned()).collect();
        let answers = urls.iter().map(|_| Answer::Text(String::new())).collect();
        asked.lock().unwrap().push(urls);
        answers
    };
    let network = Network {
        ask: &ask,
        fetch: &|_| panic!("nothing is signed"),
    };
    let proofs = super::prove(&packages, &all, Some(network), &|| false);
    // A word with no signature gives nothing, wherever it is from. Where nobody was asked, nobody is said to have had none.
    use Unproven::{NoHost, NoSignature, Unasked};
    let want = [
        NoSignature,
        NoSignature,
        Unasked,
        NoHost,
        NoHost,
        NoSignature,
    ];
    for (proof, want) in proofs.into_iter().zip(want) {
        assert_eq!(proof.is(), Proof::Unproven(want));
    }
    let asked = asked.into_inner().unwrap();
    let want = [
        ["https://registry.npmjs.org/a/1.0.0"],
        ["https://other.example/a"],
    ];
    assert_eq!(asked, want);
}

/// A host that has for a package the archive with the hash that `of` gives, and signs the text that it gives.
struct Signs<F>(F);

impl<F: Fn(&Package) -> (Hash, String) + Sync> Host for Signs<F> {
    fn keys(&self) -> &[(&str, &str)] {
        keys()
    }
    fn word_at(&self, package: &Package) -> Address {
        Address {
            host: "made.example".to_owned(),
            path: format!("/{}", package.name),
        }
    }
    fn archive_at(&self, package: &Package) -> Address {
        self.word_at(package)
    }
    fn message(&self, package: &Package, hash: &Hash) -> String {
        NPM.host().unwrap().message(package, hash)
    }
    fn word(&self, package: &Package, _: &str) -> Option<Word> {
        let (hash, signs) = self.0(package);
        let sig: Signature = signer().sign(signs.as_bytes());
        Some(Word {
            reference: Ok(hash),
            signed: Some(crate::packages::Signed {
                signatures: vec![(KEY.to_owned(), STANDARD.encode(sig.to_der()))],
            }),
            withdrawn: false,
        })
    }
    fn cached_word(&self, _: &Files, _: &Package) -> Option<Word> {
        None
    }
    fn cached_archive(&self, _: &Hash) -> Option<Place> {
        None
    }
    fn cached_as(&self, _: &Files, _: &Package) -> Option<Hash> {
        None
    }
}

/// Class: a signature that holds, over something else than the package and the archive it is given for.
#[test]
fn a_signature_over_another_text_or_hash_proves_nothing() {
    let bytes = archive(&[("a/x", tar::EntryType::Regular, 0o644, b"1")]);
    let hash = sha512_of(&integrity(&bytes)).unwrap();
    let judge = |signs: String| {
        let mut made = Made::new("made", &[], &[]);
        made.host = Some(Box::leak(Box::new(Signs(move |_: &Package| {
            (hash, signs.clone())
        }))));
        let made: &'static dyn Adapter = Box::leak(Box::new(made));
        let read = Published::read(made, &bytes[..], &hash, &|| false).unwrap();
        let one = Asked {
            manager: "made",
            package: package("a", "1.0.0"),
            id: read.contents()[0],
            may_ask: true,
            at_host: false,
        };
        let network = Network {
            ask: &|urls| urls.iter().map(|_| Answer::Text(String::new())).collect(),
            fetch: &|_| Some(Box::new(std::io::Cursor::new(bytes.clone()))),
        };
        let all = Managers::new([(made, vec![])]);
        super::prove(&[one], &all, Some(network), &|| false)[0].is()
    };
    let good = format!("a@1.0.0:{}", integrity(&bytes));
    assert_eq!(judge(good), Proof::Signed);
    for other in [
        String::new(),
        "something else entirely".to_owned(),
        format!("a@1.0.0:{}", integrity(b"another")),
        format!("a@2.0.0:{}", integrity(&bytes)),
        format!("b@1.0.0:{}", integrity(&bytes)),
        integrity(&bytes),
    ] {
        let proof = judge(other.clone());
        assert_eq!(proof, Proof::Unproven(Unproven::BadSignature), "{other:?}");
    }
}

/// Class: a file excused by a package of another manager, whose names are not this one's.
#[test]
fn a_file_is_taken_only_from_a_package_of_the_same_manager() {
    use crate::packages::Swap;
    const SWAP: Swap = Swap {
        name: "a",
        path: "x",
        from: "a-",
    };
    let of = |text: &[u8]| archive(&[("a/x", tar::EntryType::Regular, 0o644, text)]);
    let all = [("a", of(b"1")), ("a-b", of(b"2"))];
    let [takes, gives] = all.clone().map(|(_, bytes)| bytes);
    let hash = |bytes: &[u8]| sha512_of(&integrity(bytes)).unwrap();
    let hashes = [hash(&takes), hash(&gives)];
    let made = |name| -> &'static dyn Adapter {
        let mut made = Made::new(name, &[], &[]);
        made.swap = Some(&SWAP);
        made.host = Some(Box::leak(Box::new(Signs(move |package: &Package| {
            let hash = hashes[usize::from(package.name == "a-b")];
            (hash, NPM.host().unwrap().message(package, &hash))
        }))));
        Box::leak(Box::new(made))
    };
    let managers = Managers::new([(made("one"), vec![]), (made("two"), vec![])]);
    let read = |bytes: &[u8]| {
        let adapter = managers.get("one").unwrap().adapter();
        Published::read(adapter, bytes, &hash(bytes), &|| false).unwrap()
    };
    let given = read(&gives).to_give(&SWAP).unwrap();
    let installed = read(&takes).swapped(&SWAP, &given)[0];
    let network = Network {
        ask: &|urls| urls.iter().map(|_| Answer::Text(String::new())).collect(),
        fetch: &|url| {
            let is = |(name, _): &&(&str, Vec<u8>)| url.as_str().ends_with(&format!("/{name}"));
            let (_, bytes) = all.iter().find(is)?;
            Some(Box::new(std::io::Cursor::new(bytes.clone())))
        },
    };
    let judge = |manager| {
        let one = |manager, name, id| Asked {
            manager,
            package: package(name, "1.0.0"),
            id,
            may_ask: true,
            at_host: false,
        };
        let packages = [
            one("one", "a", installed),
            one(manager, "a-b", read(&gives).contents()[0]),
        ];
        let proofs = super::prove(&packages, &managers, Some(network), &|| false);
        [proofs[0].is(), proofs[1].is()]
    };
    assert_eq!(judge("one"), [Proof::SignedWith(1), Proof::Signed]);
    assert_eq!(judge("two"), [Proof::Other, Proof::Signed]);
}

/// Class: a package that its host was asked about, or that a signature is known for, saved by the lockfile the project wrote.
#[test]
fn a_lockfile_vouches_only_where_nobody_was_asked_or_nobody_answered() {
    use Unproven::*;
    for (why, leaves) in [
        (NoHost, true),
        (Unasked, true),
        (Offline, true),
        (OutOfTime, true),
        (Unreachable, true),
        (NoSignature, false),
        (UnknownKey, false),
        (BadSignature, false),
        (NoArchive, false),
        (NotRead, false),
        (NoGiver, false),
    ] {
        assert_eq!(why.leaves_lockfile(), leaves, "{why:?}");
    }
}

/// Class: no time to ask told as no time to read, and the other way round. Only of the first is no signature known.
#[test]
fn what_there_was_no_time_for_is_told_apart() {
    let rig = Rig::bare();
    let (good, content) = packed("good");
    let signs = |asked: &[&Package]| -> Vec<Answer> {
        let answer = |p: &&Package| record(p, &integrity(&good));
        asked.iter().map(answer).collect()
    };
    // The archive that is signed was not read.
    let stopped = AtomicBool::new(false);
    let fetch = |_: &Package| -> Option<Box<dyn Read>> {
        stopped.store(true, Ordering::Relaxed);
        None
    };
    let registry = Registry {
        ask: &signs,
        fetch: &fetch,
    };
    let one = [(package("a", "1.0.0"), content)];
    let stop = || stopped.load(Ordering::Relaxed);
    let proof = prove(&one, None, Some(registry), &stop);
    assert_eq!(proof, [Proof::Unproven(Unproven::NotRead)]);
    // Nor was the cache looked at, which can have a signature against it.
    let proof = prove(&one, Some(&rig.at("npm")), None, &|| true);
    assert_eq!(proof, [Proof::Unproven(Unproven::NotRead)]);
    // One more than are asked about.
    let many: Vec<_> = (0..=MAX_ASKED)
        .map(|n| (package("a", &format!("1.0.{n:05}")), content))
        .collect();
    let none = |asked: &[&Package]| asked.iter().map(|_| Answer::None).collect();
    let proofs = prove(&many, None, Some(only(&none)), &|| false);
    assert_eq!(proofs[0], Proof::Unproven(Unproven::NoSignature));
    assert_eq!(proofs[MAX_ASKED], Proof::Unproven(Unproven::OutOfTime));
}

/// Class: a package that is not the signed one, excused by nothing being known of another. What is signed of it is known.
#[test]
fn a_package_that_only_an_unknown_one_could_explain_is_not_one_nobody_was_asked_about() {
    let rig = Rig::bare();
    let npm = crate::packages::npm::tests::Npm::new(&rig);
    let r = tar::EntryType::Regular;
    let of = |text: &[u8]| archive(&[("package/bin/esbuild", r, 0o755, text)]);
    let (signed, evil) = (of(b"script"), of(b"evil"));
    let esbuild = package("esbuild", "1.0.0");
    let giver = package("@esbuild/x", "1.0.0");
    npm.cache(&url_of(&esbuild), &signed);
    let word = record_of(&esbuild, &integrity(&signed));
    let sig = &word.dist.signatures[0];
    let word = serde_json::json!({"versions": {"1.0.0": {"dist": {
        "integrity": word.dist.integrity, "signatures": [{"keyid": sig.keyid, "sig": sig.sig}],
    }}}});
    npm.cache(&format!("{REGISTRY}/esbuild"), word.to_string().as_bytes());
    let silent = |asked: &[&Package]| asked.iter().map(|_| Answer::Unreachable).collect();
    let packages = [(esbuild, content_of(&evil)), (giver, [0; 20])];
    for (registry, of_giver) in [
        (None, Unproven::Offline),
        (Some(only(&silent)), Unproven::Unreachable),
    ] {
        let proofs = prove(&packages, Some(&rig.at("npm")), registry, &|| false);
        let want = [Unproven::NoGiver, of_giver].map(Proof::Unproven);
        assert_eq!(proofs, want);
    }
    assert_eq!(
        prove(&packages[..1], Some(&rig.at("npm")), None, &|| false),
        [Proof::Other]
    );
}
