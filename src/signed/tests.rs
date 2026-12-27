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
/// The mark of a run of `curl`.
const MARK: &str = "00112233445566778899aabbccddeeff";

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
        let files = managers
            .get("npm")
            .unwrap()
            .files(crate::packages::tests::repos());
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
    let at = NPM.host().unwrap().word_at(
        &crate::packages::tests::files(&[]),
        &package("@s/a", "1.0.0+b"),
    );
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
        let mut all = answers(format!("{{}}\n{MARK} {status} 0\n").as_bytes(), MARK).0;
        assert_eq!(all.len(), 1, "{status}");
        match all.remove(0) {
            Answer::Text(_) => "text",
            Answer::Cut(_) => "cut",
            Answer::TooLarge => "too large",
            Answer::NoRoom => "no room",
            Answer::OutOfTime => "not asked",
            Answer::None => "none",
            Answer::WhoAsks => "who asks",
            Answer::Unreachable => "unreachable",
        }
    };
    for no in [
        "400", "402", "403", "404", "405", "406", "407", "409", "410", "418", "422", "451", "499",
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
    assert_eq!(of("401"), "who asks");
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
    let all = [
        (REACT, "200 0"),
        ("\"version not found\"", "404 0"),
        ("", "000 7"),
        ("not json", "200 0"),
        ("{}", "503 0"),
    ];
    let text = all.map(|(body, status)| format!("{body}\n{MARK} {status}\n"));
    let answers = answers(text.concat().as_bytes(), MARK).0;
    let kinds: Vec<_> = answers
        .iter()
        .map(|a| match a {
            // What is no answer about it says as much as none.
            Answer::Text(text) | Answer::Cut(text) => {
                let word = NPM.host().unwrap().word(&package("react", "19.0.0"), text);
                word.map_or("none", |_| "react")
            }
            Answer::None | Answer::WhoAsks => "none",
            Answer::Unreachable | Answer::TooLarge | Answer::NoRoom => "unreachable",
            Answer::OutOfTime => panic!("it was asked"),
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
        fn word_at(&self, _: &Files, package: &Package) -> Address {
            Address {
                host: self.0.to_owned(),
                path: format!("/{}", package.name),
                query: None,
            }
        }
        fn archive_at(&self, package: &Package) -> Address {
            self.word_at(&crate::packages::tests::files(&[]), package)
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
        fn cached_archive(&self, _: &Files, _: &Package, _: &Hash) -> Option<Place> {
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
    let fetched = Mutex::new(Vec::new());
    let network = Network {
        ask: &ask,
        fetch: &|url| {
            fetched.lock().unwrap().push(url.as_str().to_owned());
            None
        },
    };
    let proofs = super::prove(&packages, &all, Some(network), &|| false);
    // A word with no signature gives nothing where the host signs. Where nobody was asked, nobody is said to have had none.
    use Unproven::{NoArchive, NoHost, NoSignature, Unasked};
    let want = [NoArchive, NoSignature, Unasked, NoHost, NoHost, NoSignature];
    for (proof, want) in proofs.into_iter().zip(want) {
        assert_eq!(proof.is(), Proof::Unproven(want));
    }
    let asked = asked.into_inner().unwrap();
    let want = [
        ["https://registry.npmjs.org/a/1.0.0"],
        ["https://other.example/a"],
    ];
    assert_eq!(asked, want);
    // The archive is looked for twice, and at the one host whose word names one.
    let fetched = fetched.into_inner().unwrap();
    assert_eq!(fetched, ["https://other.example/a"; 2]);
}

/// A host that has for a package the archive with the hash that `of` gives, and signs the text that it gives.
struct Signs<F>(F);

impl<F: Fn(&Package) -> (Hash, String) + Sync> Host for Signs<F> {
    fn keys(&self) -> &[(&str, &str)] {
        keys()
    }
    fn word_at(&self, _: &Files, package: &Package) -> Address {
        Address {
            host: "made.example".to_owned(),
            path: format!("/{}", package.name),
            query: None,
        }
    }
    fn archive_at(&self, package: &Package) -> Address {
        self.word_at(&crate::packages::tests::files(&[]), package)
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
    fn cached_archive(&self, _: &Files, _: &Package, _: &Hash) -> Option<Place> {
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
        (NoVersion, false),
        (UnknownKey, false),
        (BadSignature, false),
        (NoArchive, false),
        (TooLarge, false),
        (NoRoom, false),
        (NotRead, false),
        (Submodule, false),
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

/// A host that signs nothing. What it answers about a package has a line for each version, with its hash, and `withdrawn` after that.
#[derive(Default)]
pub(crate) struct Index {
    /// Its word as the cache has it.
    pub(crate) cached: Option<Word>,
    /// The archive the cache has for each package.
    pub(crate) given: Option<Hash>,
    /// Where its cache has the archive of a package, when that is not by the hash.
    pub(crate) place: Option<fn(&Package) -> Place>,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub(crate) fn sha256(bytes: &[u8]) -> Hash {
    use sha2::Digest;
    Hash::Sha256(sha2::Sha256::digest(bytes).into())
}

/// The line of a version whose archive has the hash `hash`.
pub(crate) fn line(version: &str, hash: &Hash) -> String {
    match hash {
        Hash::Sha256(hash) => format!("{version} sha256 {}\n", hex(hash)),
        Hash::Sha512(hash) => format!("{version} sha512 {}\n", hex(hash)),
        Hash::Commit(name) => format!("{version} commit {}\n", hex(name)),
    }
}

impl Host for Index {
    fn keys(&self) -> &[(&str, &str)] {
        &[]
    }
    fn word_at(&self, _: &Files, package: &Package) -> Address {
        Address {
            host: "index.example".to_owned(),
            path: format!("/{}", package.name),
            query: None,
        }
    }
    fn archive_at(&self, package: &Package) -> Address {
        Address {
            host: "static.example".to_owned(),
            path: format!("/{}/{}", package.name, package.version),
            query: None,
        }
    }
    fn message(&self, _: &Package, _: &Hash) -> String {
        panic!("it signs nothing")
    }
    fn word(&self, package: &Package, answer: &str) -> Option<Word> {
        let own = |line: &&str| line.split(' ').next() == Some(&package.version);
        let mut own = answer.lines().filter(own);
        let (Some(line), None) = (own.next(), own.next()) else {
            return None;
        };
        let words: Vec<_> = line.split(' ').collect();
        let digit = |n: usize| u8::from_str_radix(words[2].get(2 * n..2 * n + 2)?, 16).ok();
        let bytes = |many| (0..many).map(digit).collect::<Option<Vec<u8>>>();
        let hash = match words[1] {
            "sha256" => bytes(32).map(|all| Hash::Sha256(all.try_into().unwrap())),
            "sha512" => bytes(64).map(|all| Hash::Sha512(all.try_into().unwrap())),
            "commit" => bytes(20).map(|all| Hash::Commit(all.try_into().unwrap())),
            _ => None,
        };
        Some(Word {
            reference: hash.ok_or_else(|| line.to_owned()),
            signed: None,
            withdrawn: words.get(3) == Some(&"withdrawn"),
        })
    }
    fn cached_word(&self, _: &Files, _: &Package) -> Option<Word> {
        self.cached.clone()
    }
    fn cached_archive(&self, _: &Files, package: &Package, hash: &Hash) -> Option<Place> {
        if let Some(place) = self.place {
            return Some(place(package));
        }
        match hash {
            Hash::Sha256(hash) => Some(Place::Cache(0, hex(hash))),
            Hash::Commit(_) => Some(Place::Cache(0, "repository".to_owned())),
            Hash::Sha512(_) => None,
        }
    }
    fn cached_as(&self, _: &Files, _: &Package) -> Option<Hash> {
        self.given
    }
}

type AskUrls<'a> = &'a dyn Fn(&[Url]) -> Vec<Answer>;
type FetchUrl<'a> = &'a (dyn Fn(&Url) -> Option<Box<dyn Read>> + Sync);

/// The packages of a manager whose host signs nothing, and its cache.
pub(crate) struct Plain {
    rig: Rig,
    pub(crate) managers: Managers,
}

const NOBODY: AskUrls = &|_| panic!("asked");
const NO_FETCH: FetchUrl = &|url| panic!("fetched {}", url.as_str());

impl Plain {
    pub(crate) fn new(host: Index) -> Plain {
        Plain::with(host, None)
    }

    fn with(host: Index, swap: Option<&'static crate::packages::Swap>) -> Plain {
        let rig = Rig::bare();
        std::fs::create_dir(rig.at("cache")).unwrap();
        let mut made = Made::new("plain", &[], &[]);
        made.host = Some(Box::leak(Box::new(host)));
        made.swap = swap;
        let made: &'static dyn Adapter = Box::leak(Box::new(made));
        let managers = Managers::new([(made, vec![Some(rig.at("cache"))])]);
        Plain { rig, managers }
    }

    pub(crate) fn cache(&self) -> std::path::PathBuf {
        self.rig.at("cache")
    }

    /// Leaves `bytes` in the cache by their hash.
    pub(crate) fn keep(&self, bytes: &[u8]) {
        let Hash::Sha256(hash) = sha256(bytes) else {
            unreachable!()
        };
        std::fs::write(self.rig.at("cache").join(hex(&hash)), bytes).unwrap();
    }

    fn read(&self, bytes: &[u8]) -> Published {
        let adapter = self.managers.get("plain").unwrap().adapter();
        Published::read(adapter, bytes, &sha256(bytes), &|| false).unwrap()
    }

    /// What a package has that came of this archive.
    pub(crate) fn id(&self, bytes: &[u8]) -> Id {
        self.read(bytes).contents()[0]
    }

    fn all(&self, packages: &[Asked], network: Option<(AskUrls, FetchUrl)>) -> Vec<super::Proof> {
        let network = network.map(|(ask, fetch)| Network { ask, fetch });
        super::prove(packages, &self.managers, network, &|| false)
    }

    /// What is known of `a@1.0.0` with the hash `id`, that may be asked about.
    fn one(&self, id: Id, network: Option<(AskUrls, FetchUrl)>) -> Proof {
        self.all(&[plain("a", "1.0.0", id)], network)[0].is()
    }
}

fn plain(name: &str, version: &str, id: Id) -> Asked {
    Asked {
        manager: "plain",
        package: package(name, version),
        id,
        may_ask: true,
        at_host: false,
    }
}

/// An archive of one file.
pub(crate) fn file(text: &str) -> Vec<u8> {
    let regular = tar::EntryType::Regular;
    archive(&[("a/x", regular, 0o644, text.as_bytes())])
}

/// Every address is answered with this text.
pub(crate) fn says(text: &str) -> impl Fn(&[Url]) -> Vec<Answer> + use<> {
    let text = text.to_owned();
    move |urls| urls.iter().map(|_| Answer::Text(text.clone())).collect()
}

pub(crate) fn gives(bytes: &[u8]) -> impl Fn(&Url) -> Option<Box<dyn Read>> + Sync + use<> {
    let bytes = bytes.to_vec();
    move |_| Some(Box::new(std::io::Cursor::new(bytes.clone())))
}

/// The word of a host that signs nothing, asked now, is a step, and the archive with its hash is what a package is compared with.
#[test]
fn a_package_is_published_by_what_a_host_with_no_keys_says_now() {
    let (good, evil) = (file("good"), file("evil"));
    let of_good = says(&line("1.0.0", &sha256(&good)));
    let unproven = Proof::Unproven;

    // Nothing is fetched when the cache has it.
    let world = Plain::new(Index::default());
    world.keep(&good);
    world.keep(&evil);
    let (is_good, is_evil) = (world.id(&good), world.id(&evil));
    let cached = |id| world.one(id, Some((&of_good, NO_FETCH)));
    assert_eq!(cached(is_good), Proof::Published);
    assert_eq!(cached(is_evil), Proof::Other);

    let world = Plain::new(Index::default());
    let fetched = |id, bytes: &[u8]| world.one(id, Some((&of_good, &gives(bytes))));
    assert_eq!(fetched(is_good, &good), Proof::Published);
    assert_eq!(fetched(is_evil, &good), Proof::Other);
    // The archive is not the one the host names, or is not had.
    for id in [is_good, is_evil] {
        assert_eq!(fetched(id, &evil), unproven(Unproven::NoArchive));
        let none = world.one(id, Some((&of_good, &|_| None)));
        assert_eq!(none, unproven(Unproven::NoArchive));
    }
}

/// The archive that the cache was given for a package and that is what ran, when the host says another.
#[test]
fn an_archive_the_cache_has_in_the_place_of_the_published_one_is_told() {
    let (good, evil) = (file("good"), file("evil"));
    let world = Plain::new(Index {
        given: Some(sha256(&evil)),
        ..Index::default()
    });
    world.keep(&evil);
    let of_good = says(&line("1.0.0", &sha256(&good)));
    for fetch in [&gives(&good) as FetchUrl, &|_| None] {
        let proof = world.one(world.id(&evil), Some((&of_good, fetch)));
        assert_eq!(proof, Proof::OtherInCache);
    }
}

/// A host that names a commit: that one is read in the cache, and nothing is fetched whatever comes of it. The commit has no archive of that name, and an
/// archive no commit.
#[test]
fn a_commit_that_a_host_names_is_read_in_the_cache_or_not_at_all() {
    let commit = |rig: &Rig| {
        let head = crate::compose::tests::git(&rig.at("p"), &["rev-parse", "HEAD"]);
        crate::repo::id_of(&head).unwrap()
    };
    let rig = Rig::new(&[("x", "1")]);
    let old = commit(&rig);
    let git = crate::compose::tests::git;
    let id = |rig: &Rig| {
        let tree = git(&rig.at("p"), &["rev-parse", "HEAD^{tree}"]);
        crate::repo::id_of(&tree).unwrap()
    };
    let is_old = id(&rig);
    rig.write(&[("x", "2")]);
    rig.commit();
    let (new, is_new) = (commit(&rig), id(&rig));
    let name = |id: Id| line("1.0.0", &Hash::Commit(id));
    let world = |given: Option<Hash>, has_new: bool| {
        let world = Plain::new(Index {
            given,
            ..Index::default()
        });
        let to = world.cache().join("repository");
        git(
            &rig.at("p"),
            &["clone", "-q", "--bare", ".", to.to_str().unwrap()],
        );
        if !has_new {
            git(&to, &["update-ref", "refs/heads/main", &hex(&old)]);
            git(&to, &["prune", "--expire=now"]);
            let objects = to.join("objects/pack");
            assert_eq!(std::fs::read_dir(objects).unwrap().count(), 0);
        }
        world
    };
    let of =
        |world: &Plain, id: Id, named: Id| world.one(id, Some((&says(&name(named)), NO_FETCH)));
    let no_archive = Proof::Unproven(Unproven::NoArchive);
    let both = world(None, true);
    assert_eq!(of(&both, is_new, new), Proof::Published);
    assert_eq!(of(&both, is_old, new), Proof::Other);
    assert_eq!(of(&both, is_old, [1; 20]), no_archive);
    // By the one the cache has under the version.
    let both = world(Some(Hash::Commit(old)), true);
    assert_eq!(of(&both, is_old, new), Proof::OtherInCache);
    assert_eq!(of(&both, is_new, new), Proof::Published);
    let one = world(Some(Hash::Commit(old)), false);
    assert_eq!(of(&one, is_old, new), Proof::OtherInCache);
    assert_eq!(of(&one, is_new, new), no_archive);
    assert_eq!(of(&one, is_old, old), Proof::Published);
    // Of one that is not another nothing is known, and of an archive neither.
    let one = world(Some(Hash::Commit(new)), false);
    assert_eq!(of(&one, is_old, new), no_archive);
    let one = world(Some(sha256(b"x")), false);
    assert_eq!(of(&one, is_old, new), no_archive);
    // Nobody is asked, so nobody speaks.
    assert_eq!(one.one(is_old, None), Proof::Unproven(Unproven::Offline));
    // The hash of an archive is fetched and never looked for among commits.
    let good = file("good");
    let of_good = says(&line("1.0.0", &sha256(&good)));
    let given = world(Some(Hash::Commit(old)), true);
    let proof = given.one(is_old, Some((&of_good, &gives(&good))));
    assert_eq!(proof, Proof::Other);
}

/// Class: a host that has answered, and whose answer names no archive, passed over for the lockfile. And one that did not answer, told as if it
/// had.
#[test]
fn an_answer_of_a_host_with_no_keys_that_names_no_archive_is_told_by_what_it_is() {
    let good = file("good");
    let world = Plain::new(Index::default());
    world.keep(&good);
    let id = world.id(&good);
    let own = line("1.0.0", &sha256(&good));
    let other = line("1.0.0", &sha256(b"other"));
    let sha512 = line("1.0.0", &sha512_of(&integrity(&good)).unwrap());
    let long = "1.0.0 md5 00112233445566778899aabbccddeeff\n".to_owned();
    for (what, text, want) in [
        ("nothing", String::new(), Unproven::NoVersion),
        (
            "another version",
            own.replace("1.0.0", "1.0.1"),
            Unproven::NoVersion,
        ),
        ("no text of its", "<html>".to_owned(), Unproven::NoVersion),
        ("two hashes", format!("{own}{other}"), Unproven::NoVersion),
        ("one line twice", format!("{own}{own}"), Unproven::NoVersion),
        // The archive that the cache has by another kind of hash is not the one that is named.
        ("another kind", sha512, Unproven::NoArchive),
        ("a kind that is not read", long, Unproven::NoArchive),
    ] {
        let proof = world.one(id, Some((&says(&text), &|_| None)));
        assert_eq!(proof, Proof::Unproven(want), "{what}");
    }
    let each = |answer: fn(String) -> Answer| {
        let ask = |urls: &[Url]| urls.iter().map(|_| answer(own.clone())).collect::<Vec<_>>();
        world.one(id, Some((&ask, NO_FETCH)))
    };
    let unproven = Proof::Unproven;
    assert_eq!(each(|_| Answer::None), unproven(Unproven::NoVersion));
    assert_eq!(
        each(|_| Answer::Unreachable),
        unproven(Unproven::Unreachable)
    );
    // What broke off can lack the version, or the line that says otherwise.
    assert_eq!(each(Answer::Cut), unproven(Unproven::Unreachable));
    assert_eq!(
        each(|_| Answer::Cut(String::new())),
        unproven(Unproven::Unreachable)
    );
    assert_eq!(world.one(id, None), unproven(Unproven::Offline));
}

/// Class: an answer that broke off, told another way than before of a host that signs.
#[test]
fn an_answer_that_broke_off_says_of_a_host_with_keys_what_it_holds() {
    let (good, content) = packed("good");
    let a = package("a", "1.0.0");
    let Answer::Text(whole) = record(&a, &integrity(&good)) else {
        unreachable!()
    };
    let of = |text: &str| {
        let ask = |asked: &[&Package]| {
            let cut = |_| Answer::Cut(text.to_owned());
            asked.iter().map(cut).collect::<Vec<_>>()
        };
        let fetch = |_: &Package| -> Option<Box<dyn Read>> {
            Some(Box::new(std::io::Cursor::new(good.clone())))
        };
        let registry = Registry {
            ask: &ask,
            fetch: &fetch,
        };
        prove(&[(a.clone(), content)], None, Some(registry), &|| false)[0]
    };
    assert_eq!(of(&whole), Proof::Signed);
    let none = Proof::Unproven(Unproven::NoSignature);
    assert_eq!(of(&whole[..whole.len() - 1]), none);
}

/// Class: a word that the cache has of a host with no keys, taken for the host's. A project's settings can have led the package manager through a
/// proxy, so it counts for nothing, whatever an adapter gives.
#[test]
fn a_cached_word_of_a_host_with_no_keys_speaks_neither_for_a_package_nor_against_it() {
    let good = file("good");
    let signatures = |all: &[&str]| {
        let one = |key: &&str| ((*key).to_owned(), "eA==".to_owned());
        let signatures = all.iter().map(one).collect();
        Some(crate::packages::Signed { signatures })
    };
    let silent =
        |urls: &[Url]| -> Vec<Answer> { urls.iter().map(|_| Answer::Unreachable).collect() };
    for reference in [
        Ok(sha256(&good)),
        Ok(sha256(b"other")),
        Err("of another kind".to_owned()),
    ] {
        for signed in [None, signatures(&[]), signatures(&[KEY])] {
            let what = format!("{reference:?}, {signed:?}");
            let world = Plain::new(Index {
                cached: Some(Word {
                    reference: reference.clone(),
                    signed,
                    withdrawn: true,
                }),
                ..Index::default()
            });
            world.keep(&good);
            let id = world.id(&good);
            let of = |may_ask: bool, network| {
                let one = Asked {
                    may_ask,
                    ..plain("a", "1.0.0", id)
                };
                let proof = world.all(&[one], network)[0];
                assert!(!proof.is_withdrawn() || proof.is() == Proof::Published);
                proof.is()
            };
            let unproven = Proof::Unproven;
            assert_eq!(of(true, None), unproven(Unproven::Offline), "{what}");
            let lost = of(true, Some((&silent, NO_FETCH)));
            assert_eq!(lost, unproven(Unproven::Unreachable), "{what}");
            let unasked = of(false, Some((NOBODY, NO_FETCH)));
            assert_eq!(unasked, unproven(Unproven::Unasked), "{what}");
            // It is asked, whatever the cache has.
            let nothing = says("");
            let none = of(true, Some((&nothing, NO_FETCH)));
            assert_eq!(none, unproven(Unproven::NoVersion), "{what}");
            let own = says(&line("1.0.0", &sha256(&good)));
            let published = of(true, Some((&own, NO_FETCH)));
            assert_eq!(published, Proof::Published, "{what}");
        }
    }
}

/// Class: a lockfile that is not believed for want of a look at a cache that has nothing to say.
#[test]
fn no_time_to_look_at_a_cache_says_nothing_where_no_word_in_it_counts() {
    let world = Plain::new(Index::default());
    let one = [plain("a", "1.0.0", [0; 20])];
    let proof = super::prove(&one, &world.managers, None, &|| true)[0].is();
    assert_eq!(proof, Proof::Unproven(Unproven::Offline));
}

/// Class: a step of the one manager given to a package of the other.
#[test]
fn of_two_managers_the_one_that_signs_is_asked_for_a_signature_alone() {
    let good = file("good");
    let hash = sha256(&good);
    let world = Plain::new(Index::default());
    let mut signs = Made::new("signs", &[], &[]);
    signs.host = Some(Box::leak(Box::new(Signs(move |package: &Package| {
        let text = NPM.host().unwrap().message(package, &hash);
        let signs = package.name == "a";
        (hash, if signs { text } else { String::new() })
    }))));
    let signs: &'static dyn Adapter = Box::leak(Box::new(signs));
    let plain_adapter = world.managers.get("plain").unwrap().adapter();
    let all = Managers::new([(plain_adapter, vec![]), (signs, vec![])]);
    let id = world.id(&good);
    let of = |manager, name| Asked {
        manager,
        ..plain(name, "1.0.0", id)
    };
    let packages = [of("signs", "a"), of("plain", "a"), of("signs", "ab")];
    let ask = says(&line("1.0.0", &hash));
    let network = Network {
        ask: &ask,
        fetch: &gives(&good),
    };
    let proofs = super::prove(&packages, &all, Some(network), &|| false);
    let proofs: Vec<_> = proofs.into_iter().map(super::Proof::is).collect();
    let bad = Proof::Unproven(Unproven::BadSignature);
    assert_eq!(proofs, [Proof::Signed, Proof::Published, bad]);
}

/// Class: the step of a folder that was asked about, lent to one that may not be; and what is known against that one, not told.
#[test]
fn what_a_host_with_no_keys_says_of_one_folder_speaks_against_another_and_never_for_it() {
    let (good, evil) = (file("good"), file("evil"));
    let world = Plain::new(Index::default());
    let (is_good, is_evil) = (world.id(&good), world.id(&evil));
    let withdrawn = format!("{} withdrawn", line("1.0.0", &sha256(&good)).trim_end());
    let of = |id, at_host| {
        let last = Asked {
            may_ask: false,
            at_host,
            ..plain("a", "1.0.0", id)
        };
        let both = [plain("a", "1.0.0", is_good), last];
        let proofs = world.all(&both, Some((&says(&withdrawn), &gives(&good))));
        assert_eq!(proofs[0].is(), Proof::Published);
        assert!(proofs[0].is_withdrawn());
        (proofs[1].is(), proofs[1].is_withdrawn())
    };
    let unasked = (Proof::Unproven(Unproven::Unasked), false);
    assert_eq!(of(is_evil, true), (Proof::Other, true));
    assert_eq!(of(is_good, true), unasked);
    assert_eq!(of(is_evil, false), unasked);
}

/// Class: a version its host has withdrawn, told as any other, or as one that was never published.
#[test]
fn a_withdrawn_version_keeps_its_answer_and_is_told() {
    let (good, evil) = (file("good"), file("evil"));
    let world = Plain::new(Index::default());
    let (is_good, is_evil) = (world.id(&good), world.id(&evil));
    let own = line("1.0.0", &sha256(&good));
    let withdrawn = format!("{} withdrawn\n", own.trim_end());
    let no_archive = Proof::Unproven(Unproven::NoArchive);
    for (text, is_withdrawn) in [(&own, false), (&withdrawn, true)] {
        for (id, fetch, want) in [
            (is_good, &gives(&good) as FetchUrl, Proof::Published),
            (is_evil, &gives(&good), Proof::Other),
            (is_good, &|_| None, no_archive),
        ] {
            let proof = world.all(&[plain("a", "1.0.0", id)], Some((&says(text), fetch)))[0];
            assert_eq!((proof.is(), proof.is_withdrawn()), (want, is_withdrawn));
        }
    }
    // It is of the one version alone, and nobody says it who was not asked.
    let later = line("2.0.0", &sha256(&good));
    let both = [plain("a", "1.0.0", is_good), plain("a", "2.0.0", is_good)];
    let ask = says(&format!("{withdrawn}{later}"));
    let proofs = world.all(&both, Some((&ask, &gives(&good))));
    let told: Vec<_> = proofs.iter().map(|one| one.is_withdrawn()).collect();
    assert_eq!(told, [true, false]);
    assert!(!world.all(&both, None).iter().any(|one| one.is_withdrawn()));
}

/// Class: one large answer asked for again for each version of a package.
#[test]
fn one_address_is_asked_once_for_all_the_versions_it_is_about() {
    let good = file("good");
    let world = Plain::new(Index::default());
    world.keep(&good);
    let id = world.id(&good);
    let versions = ["1.0.0", "1.0.1", "2.0.0", "3.0.0"];
    let mut packages: Vec<_> = versions.map(|one| plain("a", one, id)).into();
    packages.insert(2, plain("ab", "1.0.0", id));
    let own = |version: &&str| line(version, &sha256(&good));
    // The last has no line.
    let text: String = versions[..3].iter().map(own).collect();
    let asked = Mutex::new(Vec::new());
    let ask = |urls: &[Url]| -> Vec<Answer> {
        let urls = urls.iter().map(|url| url.as_str().to_owned());
        asked.lock().unwrap().push(urls.clone().collect::<Vec<_>>());
        let answer = |url: String| match url.ends_with("/ab") {
            true => Answer::None,
            false => Answer::Text(text.clone()),
        };
        urls.map(answer).collect()
    };
    let proofs = world.all(&packages, Some((&ask, NO_FETCH)));
    let proofs: Vec<_> = proofs.into_iter().map(super::Proof::is).collect();
    let none = Proof::Unproven(Unproven::NoVersion);
    let published = Proof::Published;
    assert_eq!(proofs, [published, published, none, published, none]);
    let want = [["https://index.example/a", "https://index.example/ab"]];
    assert_eq!(asked.into_inner().unwrap(), want);
}

/// Class: a comparison that goes on over the versions of one large answer when nobody waits for it.
#[test]
fn an_answer_is_read_for_no_more_versions_when_it_was_stopped() {
    struct Slow(&'static AtomicUsize);
    impl Host for Slow {
        fn keys(&self) -> &[(&str, &str)] {
            &[]
        }
        fn word_at(&self, _: &Files, package: &Package) -> Address {
            Index::default().word_at(&crate::packages::tests::files(&[]), package)
        }
        fn archive_at(&self, package: &Package) -> Address {
            Index::default().archive_at(package)
        }
        fn message(&self, _: &Package, _: &Hash) -> String {
            String::new()
        }
        fn word(&self, _: &Package, _: &str) -> Option<Word> {
            self.0.fetch_add(1, Ordering::Relaxed);
            None
        }
        fn cached_word(&self, _: &Files, _: &Package) -> Option<Word> {
            None
        }
        fn cached_archive(&self, _: &Files, _: &Package, _: &Hash) -> Option<Place> {
            None
        }
        fn cached_as(&self, _: &Files, _: &Package) -> Option<Hash> {
            None
        }
    }
    static READ: AtomicUsize = AtomicUsize::new(0);
    let mut made = Made::new("plain", &[], &[]);
    made.host = Some(Box::leak(Box::new(Slow(&READ))));
    let made: &'static dyn Adapter = Box::leak(Box::new(made));
    let managers = Managers::new([(made, vec![])]);
    let packages: Vec<_> = (0..20)
        .map(|n| plain("a", &format!("1.0.{n:02}"), [0; 20]))
        .collect();
    let ask = says("");
    let network = Network {
        ask: &ask,
        fetch: NO_FETCH,
    };
    let stop = || READ.load(Ordering::Relaxed) >= 3;
    let proofs = super::prove(&packages, &managers, Some(network), &stop);
    assert_eq!(READ.load(Ordering::Relaxed), 3);
    assert_eq!(proofs[19].is(), Proof::Unproven(Unproven::NotRead));
}

/// Class: a package called signed whose host signs nothing, for a file it has from another; and one excused by a package that somebody made up.
#[test]
fn a_file_taken_from_another_published_package_is_told_and_an_invented_one_excuses_nothing() {
    use crate::packages::Swap;
    const SWAP: Swap = Swap {
        name: "a",
        path: "x",
        from: "a-",
    };
    let world = Plain::with(Index::default(), Some(&SWAP));
    let (takes, gives_it, evil) = (file("1"), file("2"), file("3"));
    let given = world.read(&gives_it).to_give(&SWAP).unwrap();
    let installed = world.read(&takes).swapped(&SWAP, &given)[0];
    for bytes in [&takes, &gives_it] {
        world.keep(bytes);
    }
    let ask = |urls: &[Url]| -> Vec<Answer> {
        let answer = |url: &Url| match url.as_str() {
            "https://index.example/a" => Answer::Text(line("1.0.0", &sha256(&takes))),
            "https://index.example/a-b" => Answer::Text(line("1.0.0", &sha256(&gives_it))),
            _ => Answer::None,
        };
        urls.iter().map(answer).collect()
    };
    let of = |id, giver: &str, giver_id| {
        let both = [plain("a", "1.0.0", id), plain(giver, "1.0.0", giver_id)];
        let proofs = world.all(&both, Some((&ask, NO_FETCH)));
        [proofs[0].is(), proofs[1].is()]
    };
    let is_giver = world.id(&gives_it);
    let with = [Proof::PublishedWith(1), Proof::Published];
    assert_eq!(of(installed, "a-b", is_giver), with);
    let is_evil = world.id(&evil);
    let none = Proof::Unproven(Unproven::NoVersion);
    assert_eq!(of(is_evil, "a-invented", is_giver), [Proof::Other, none]);
}

/// Class: an answer that ends where the host says it does, and so begins another. The line between two has a mark that no host can know.
#[test]
fn no_text_of_a_host_is_taken_for_the_end_of_its_answer() {
    let other = MARK.replace('0', "1");
    let hostile = format!(
        "x\n200\n404\n200 0\n{other} 404 0\n {MARK} 404 0\nx{MARK} 404 0\n%{{http_code}}\n\n000"
    );
    let text = format!("{hostile}\n{MARK} 200 0\n\n{MARK} 404 0\nlast\n{MARK} 200 0\n");
    let all = answers(text.as_bytes(), MARK).0;
    let [Answer::Text(first), Answer::None, Answer::Text(last)] = &all[..] else {
        panic!("{} answers", all.len())
    };
    assert_eq!((first.trim_end(), last.trim_end()), (&hostile[..], "last"));
    // Of the last one the end did not come, or not all of its line.
    for cut in [
        "",
        "\n",
        &format!("\n{MARK} 200"),
        &format!("\n{MARK} 200 0"),
    ] {
        let text = format!("one\n{MARK} 200 0\ntwo{cut}");
        assert_eq!(answers(text.as_bytes(), MARK).0.len(), 1, "{cut:?}");
    }
    // Each run has another, of 128 bits.
    let marks: HashSet<_> = (0..50).map(|_| mark().unwrap()).collect();
    assert_eq!(marks.len(), 50);
    let is_hex = |mark: &String| mark.len() == 32 && mark.bytes().all(|b| b.is_ascii_hexdigit());
    assert!(marks.iter().all(is_hex), "{marks:?}");
}

/// Class: an answer that says how long its parts are, cut or with a byte more. It has a NUL, digits alone on a line, bytes of no text and no line end.
#[test]
fn an_answer_with_lengths_is_handed_on_as_it_came() {
    let one = |body: &[u8], status: &str| {
        let text = [body, format!("\n{MARK} {status}\n").as_bytes()].concat();
        match answers(&text, MARK).0.remove(0) {
            Answer::Text(text) | Answer::Cut(text) => text,
            _ => panic!("no text"),
        }
    };
    let own =
        "001e# service=git-upload-pack\n000000a0 HEAD\0multi_ack agent=x\n200\n0000\n200 0\n0000";
    for body in [own, "", "\n", "0000", "x\n", "\n\n", "\0"] {
        assert_eq!(one(body.as_bytes(), "200 0"), body, "{body:?}");
        assert_eq!(one(body.as_bytes(), "200 28"), body, "{body:?}");
    }
    // The next one starts where this one ends.
    let two = format!("{own}\n{MARK} 200 0\n{own}\n{MARK} 200 0\n");
    let two = answers(two.as_bytes(), MARK).0;
    assert!(
        two.iter()
            .all(|one| matches!(one, Answer::Text(text) if text == own))
    );
    assert_eq!(two.len(), 2);
    // A name that is no UTF-8 has as many characters as it had bytes.
    let bad = one(b"000bab\xe2\x82\xff\n0000", "200 0");
    assert_eq!(bad, "000bab???\n0000");
}

/// Class: an answer that broke off, or that is over the bound, read as the whole of what the host has.
#[test]
fn an_answer_is_whole_only_when_curl_says_so_and_it_is_within_the_bound() {
    let of = |body: &[u8], status: &str| {
        let text = [body, format!("\n{MARK} {status}\n").as_bytes()].concat();
        match answers(&text, MARK).0.remove(0) {
            Answer::Text(text) => ("text", text.trim_end().len()),
            Answer::Cut(_) => ("cut", 0),
            Answer::TooLarge => ("too large", 0),
            Answer::NoRoom => ("no room", 0),
            Answer::None | Answer::WhoAsks => ("none", 0),
            Answer::Unreachable => ("unreachable", 0),
            Answer::OutOfTime => ("not asked", 0),
        }
    };
    // As large as the largest index of a crate there is.
    let large = vec![b'x'; 4_600_000];
    assert_eq!(of(&large, "200 0"), ("text", large.len()));
    // Too slow, or ended by the other side.
    for exit in ["28", "18", "56", "92"] {
        assert_eq!(of(b"x", &format!("200 {exit}")).0, "cut", "{exit}");
    }
    let most = vec![b'x'; 16 << 20];
    assert_eq!(of(&most, "200 0").0, "text");
    assert_eq!(of(&[&most[..], b"x"].concat(), "200 0").0, "too large");
    // `curl` says so of one whose length it is told, and of any other as it comes.
    assert_eq!(of(b"", "200 63").0, "too large");
    assert_eq!(of(b"x", "200 63").0, "too large");
    assert_eq!(of(b"x", "404 63").0, "none");
}

/// Class: gigabytes held of what a host sends without an end.
#[test]
fn all_that_is_read_at_once_is_within_one_bound() {
    let room = Room::new(3 << 20);
    let read = each(&[(); 6], |()| {
        read_some(std::io::repeat(b'x').take(8 << 20), &room).len() as u64
    });
    assert_eq!(read.iter().sum::<u64>(), 3 << 20, "{read:?}");
    assert_eq!(room.left.load(Ordering::Relaxed), 0);
    assert!(room.is_over());
    // What is not used is there for the others.
    let room = Room::new(1 << 20);
    for _ in 0..10 {
        assert_eq!(read_some(&[b'x'; 100][..], &room).len(), 100);
    }
    assert_eq!(room.left.load(Ordering::Relaxed), (1 << 20) - 1000);
    assert!(!room.is_over());
    assert_eq!((MAX_HELD, MAX_RECORD), (256 << 20, 16 << 20));
}

/// Class: what is no text growing as it is read as one.
#[test]
fn bytes_that_are_no_text_take_no_more_room() {
    let text = [b"\"a\xff\xfe".to_vec(), vec![0xff; 1000], b"\"".to_vec()].concat();
    let read = plain_text(&text);
    assert!(read.len() <= text.len(), "{}", read.len());
    assert!(read.starts_with("\"a??") && read.ends_with('"'));
    assert_eq!(plain_text("\"é\"".as_bytes()), "\"é\"");
}

/// What `curl` itself writes is what is read, with one answer for each address. Nothing listens at this one, of this machine.
#[test]
fn what_curl_writes_after_an_answer_is_read_as_its_end() {
    let end = Instant::now() + Duration::from_secs(20);
    let room = Room::new(MAX_HELD);
    let config = "url = \"https://127.0.0.1:1/a\"\n";
    let (all, went_on) = run_curl(config, end, &|| false, &room).unwrap();
    assert!(matches!(all[..], [Answer::Unreachable]), "{}", all.len());
    assert!(!went_on, "it ends at one that fails");
    assert!(room.left.load(Ordering::Relaxed) < MAX_HELD);
    // Without what became of the transfer no answer would be whole.
    let mut child = curl(&["--write-out", &between(MARK)], config).unwrap();
    let mut text = String::new();
    child
        .stdout
        .take()
        .unwrap()
        .read_to_string(&mut text)
        .unwrap();
    child.wait().unwrap();
    assert_eq!(text, format!("\n{MARK} 000 7\n"));
    // One that came and had no room, though others have given some back since: nothing more is asked, and each has its place. Nobody says that the host
    // gave no answer.
    let urls = [plain("a", "1.0.0", [0; 20]), plain("ab", "1.0.0", [0; 20])];
    let urls = urls.map(|one| {
        Index::default()
            .word_at(&crate::packages::tests::files(&[]), &one.package)
            .url()
            .unwrap()
    });
    let over = Room::new(9);
    over.is_over.store(true, Ordering::Relaxed);
    let run: Run = &|_, _, _| panic!("a run was started");
    let all = ask_some(&urls, end, &|| false, &over, run);
    assert!(matches!(all[..], [Answer::NoRoom, Answer::NoRoom]));
    // With no time none is asked, and nobody says that a host gave no answer.
    let all = ask_some(&urls, Instant::now(), &|| false, &Room::new(9), run);
    assert!(matches!(all[..], [Answer::OutOfTime, Answer::OutOfTime]));
}

/// The addresses of these hosts, each with so many, in the order in which the names of packages are asked about.
fn urls_of(hosts: &[(&str, usize)]) -> Vec<Url> {
    let of = |(host, count): &(&str, usize)| {
        let host = format!("{host}.example");
        let at = |n: usize| Address {
            host: host.clone(),
            path: format!("/{n:03}"),
            query: None,
        };
        (0..*count)
            .map(|n| at(n).url().unwrap())
            .collect::<Vec<_>>()
    };
    hosts.iter().flat_map(of).collect()
}

/// Class: a host said to have given no answer that nobody asked. It is what was asked that has an answer or none.
#[test]
fn an_address_that_was_not_asked_is_told_as_that() {
    let text = || Answer::Text(String::new());
    let kinds = |all: Vec<Answer>| -> String {
        let of = |one: &Answer| match one {
            Answer::Text(_) => 't',
            Answer::Unreachable => 'u',
            Answer::OutOfTime => 'o',
            _ => '?',
        };
        all.iter().map(of).collect()
    };
    let urls = urls_of(&[("a", 5)]);
    for (count, went_on, want) in [
        // The time was out while the third was asked, after the second had failed, and at the first.
        (2, true, "ttuoo"),
        (2, false, "ttooo"),
        (0, true, "uoooo"),
        (5, true, "ttttt"),
    ] {
        let end = Instant::now() + Duration::from_millis(500);
        let run = |_: &[Url], end: Instant, _: &Room| {
            std::thread::sleep(end.saturating_duration_since(Instant::now()));
            Some(((0..count).map(|_| text()).collect(), went_on))
        };
        let all = ask_some(&urls, end, &|| false, &Room::new(9), &run);
        assert_eq!(kinds(all), want, "{count} {went_on}");
    }
    // One that could not be asked at all is passed over, and so is one that ended with no word before its time.
    let end = Instant::now() + Duration::from_secs(20);
    assert_eq!(
        kinds(ask_some(
            &urls,
            end,
            &|| false,
            &Room::new(9),
            &|_, _, _| None
        )),
        "uuuuu"
    );
    // By what `curl` writes: it goes on after one that is whole, whatever its status, and ends at one that is not.
    for (last, want) in [
        ("200 0", true),
        ("503 0", true),
        ("000 28", false),
        ("200 63", false),
    ] {
        let text = format!("x\n{MARK} 200 0\n\n{MARK} {last}\n");
        assert_eq!(answers(text.as_bytes(), MARK).1, want, "{last}");
    }
    assert!(answers(b"x", MARK).1);
}

/// Class: the time of one host taken by another. Each is asked apart, however many addresses the slow ones have.
#[test]
fn a_host_that_stands_still_takes_only_its_own_time() {
    for hosts in [
        &[("a", 3), ("good", 29)][..],
        &[("a", 28), ("good", 4)],
        &["a", "b", "c", "d", "e", "f", "f2", "f3", "f4", "good"].map(|host| (host, 6)),
        &[("a", 1), ("b", 40), ("good", 2), ("h", 1), ("i", 9)],
    ] {
        let urls = urls_of(hosts);
        let asked = Mutex::new(Vec::new());
        let run = |urls: &[Url], end: Instant, _: &Room| {
            let mut all = Vec::new();
            for url in urls {
                asked.lock().unwrap().push(url.as_str().to_owned());
                if !url.as_str().starts_with("https://good.") {
                    let own = Instant::now() + Duration::from_millis(800);
                    std::thread::sleep(own.min(end).saturating_duration_since(Instant::now()));
                    all.push(Answer::Unreachable);
                    return Some((all, false));
                }
                all.push(Answer::Text(url.as_str().to_owned()));
            }
            Some((all, true))
        };
        let end = Instant::now() + Duration::from_millis(2000);
        let all = ask_all(&urls, end, &|| false, &run);
        assert_eq!(all.len(), urls.len());
        let asked = asked.into_inner().unwrap();
        for (url, answer) in urls.iter().zip(&all) {
            let is_asked = asked.iter().any(|one| one == url.as_str());
            let is_good = url.as_str().starts_with("https://good.");
            let is_right = match answer {
                Answer::Text(text) => is_good && text == url.as_str(),
                Answer::Unreachable => !is_good && is_asked,
                Answer::OutOfTime => !is_good && !is_asked,
                _ => false,
            };
            assert!(is_right, "{hosts:?}: {} asked {is_asked}", url.as_str());
        }
    }
    // The addresses of one host alone are parted as they are for a registry, over no more than eight runs.
    let urls = urls_of(&[("a", 100)]);
    let parts = Mutex::new(Vec::new());
    let run = |urls: &[Url], _: Instant, _: &Room| {
        parts.lock().unwrap().push(urls.len());
        Some((urls.iter().map(|_| Answer::None).collect(), true))
    };
    ask_all(
        &urls,
        Instant::now() + Duration::from_secs(20),
        &|| false,
        &run,
    );
    let mut parts = parts.into_inner().unwrap();
    parts.sort_unstable();
    assert_eq!(parts, [9, 13, 13, 13, 13, 13, 13, 13]);
}

/// Class: the few addresses that broke, not asked again for the many packages that others are about.
#[test]
fn an_address_whose_connection_broke_is_asked_once_more() {
    let good = file("good");
    let world = Plain::new(Index::default());
    world.keep(&good);
    let id = world.id(&good);
    let names = ["a", "ab", "ac", "ad"];
    let packages = names.map(|name| plain(name, "1.0.0", id));
    let own = line("1.0.0", &sha256(&good));
    for broken in [
        (|| Answer::Unreachable) as fn() -> Answer,
        || Answer::Cut(String::new()),
        || Answer::OutOfTime,
    ] {
        let asked = Mutex::new(Vec::new());
        let ask = |urls: &[Url]| -> Vec<Answer> {
            let mut asked = asked.lock().unwrap();
            asked.push(urls.len());
            let answer = |url: &Url| match url.as_str().ends_with("/ac") && asked.len() == 1 {
                true => broken(),
                false => Answer::Text(own.clone()),
            };
            urls.iter().map(answer).collect()
        };
        let proofs = world.all(&packages, Some((&ask, NO_FETCH)));
        assert!(proofs.iter().all(|one| one.is() == Proof::Published));
        assert_eq!(*asked.lock().unwrap(), [4, 1]);
    }
}

/// Class: an archive in the cache fetched again, or another taken for it, where the cache is kept by name and version.
#[test]
fn an_archive_kept_by_name_is_the_one_only_with_the_hash_that_the_host_says() {
    let (good, evil) = (file("good"), file("evil"));
    let of_good = says(&line("1.0.0", &sha256(&good)));
    let world = Plain::new(Index {
        place: Some(|p| Place::Cache(0, format!("{}-{}.crate", p.name, p.version))),
        ..Index::default()
    });
    let keep = |bytes: &[u8]| std::fs::write(world.cache().join("a-1.0.0.crate"), bytes).unwrap();
    let (is_good, is_evil) = (world.id(&good), world.id(&evil));
    keep(&good);
    let cached = |id| world.one(id, Some((&of_good, NO_FETCH)));
    assert_eq!(cached(is_good), Proof::Published);
    assert_eq!(cached(is_evil), Proof::Other);
    // Another is there under that name.
    keep(&evil);
    let fetched = gives(&good);
    let none: FetchUrl = &|_| None;
    let no_archive = Proof::Unproven(Unproven::NoArchive);
    for (id, fetch, want) in [
        (is_good, &fetched as FetchUrl, Proof::Published),
        (is_evil, &fetched, Proof::Other),
        (is_good, none, no_archive),
        (is_evil, none, no_archive),
    ] {
        assert_eq!(world.one(id, Some((&of_good, fetch))), want);
    }
}

/// Class: a file that is not in the cache read as the archive, by a place that an adapter gives.
#[test]
fn a_place_that_is_none_of_the_cache_has_no_archive() {
    let good = file("good");
    let of_good = says(&line("1.0.0", &sha256(&good)));
    for place in [
        (|_| Place::Cache(0, "../out".to_owned())) as fn(&Package) -> Place,
        |_| Place::Cache(1, "out".to_owned()),
        |_| Place::Stage("out".to_owned()),
        |_| Place::Cache(0, "none".to_owned()),
    ] {
        let world = Plain::new(Index {
            place: Some(place),
            ..Index::default()
        });
        std::fs::write(world.rig.at("out"), &good).unwrap();
        let proof = world.one(world.id(&good), Some((&of_good, &|_| None)));
        assert_eq!(proof, Proof::Unproven(Unproven::NoArchive));
    }
}

/// Class: a contradiction hidden by a project that has its packages' host say more than is read. The host answered, whether it signs or not.
#[test]
fn an_answer_too_large_to_be_read_is_not_as_no_answer() {
    let good = file("good");
    let world = Plain::new(Index::default());
    world.keep(&good);
    let ask = |urls: &[Url]| -> Vec<Answer> { urls.iter().map(|_| Answer::TooLarge).collect() };
    let too_large = Proof::Unproven(Unproven::TooLarge);
    assert_eq!(
        world.one(world.id(&good), Some((&ask, NO_FETCH))),
        too_large
    );
    let ask = |urls: &[Url]| -> Vec<Answer> { urls.iter().map(|_| Answer::NoRoom).collect() };
    assert_eq!(
        world.one(world.id(&good), Some((&ask, NO_FETCH))),
        Proof::Unproven(Unproven::NoRoom)
    );
    let (_, content) = packed("good");
    let ask = |all: &[&Package]| -> Vec<Answer> { all.iter().map(|_| Answer::TooLarge).collect() };
    let one = [(package("a", "1.0.0"), content)];
    assert_eq!(prove(&one, None, Some(only(&ask)), &|| false), [too_large]);
}
