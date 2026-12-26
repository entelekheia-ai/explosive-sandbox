// SPDX-License-Identifier: Apache-2.0
//! Whether npm signed the content an installed package had: its registry signs the name, the version and the hash of the
//! archive of each. The signature is taken from the user's cache, else asked of the registry, and the archive from the
//! cache. Neither is trusted: what counts is a signature by a key held here, and the archive it is over.

use std::collections::{BTreeMap, HashSet};
use std::io::{BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use p256::ecdsa::signature::Verifier;
use p256::ecdsa::{Signature, VerifyingKey};
use p256::pkcs8::DecodePublicKey;
use serde::de::{DeserializeSeed, IgnoredAny, MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};

use crate::packages::{Given, MAX_ARCHIVE, Published, SWAPS, checked, unpacked, url_of};
use crate::packages::{Hash, Package, REGISTRY, cached, came_as, is_name, is_version, sha512_of};
use crate::stage::tree::Id;

/// The keys of npm's registry, by their identifier, as <https://registry.npmjs.org/-/npm/v1/keys> had them on
/// 2026-12-23. They are asked of no one: who can change an answer could change the key with it. The first ended on
/// 2025-01-29 and signed all that is older; what is signed has no date, so the end of a key says nothing of an archive.
pub(crate) const KEYS: &[(&str, &str)] = &[
    (
        "SHA256:jl3bwswu80PjjokCgh0o2w5c2U4LhQAE57gj9cz1kzA",
        "MFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAE1Olb3zMAFFxXKHiIkQO5cJ3Yhl5i6UPp+IhuteBJbuHcA5UogKo0EWtlWwW6KSaKoTNEYL7JlCQiVnkhBktUgg==",
    ),
    (
        "SHA256:DhQ8wR5APBvFHLF/+Tc+AYvPOdTpcIDqOhxsBHRwC7U",
        "MFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAEY6Ya7W++7aUPzvMTrezH6Ycx3c+HOKYCcNGybJZSCJq/fd7Qa8uuAKtdIkUQtQiEKERhAmE5lMMJhP8OkDOa2g==",
    ),
];

/// The most packages asked about, and how long the asking and the reading of archives may each take.
const MAX_ASKED: usize = 10_000;
const ASKING: Duration = Duration::from_secs(60);
const READING: Duration = Duration::from_secs(60);
/// How much longer the reading may take when archives are fetched.
const FETCHING: Duration = Duration::from_secs(240);
/// The most bytes of the registry's word on one version, and on every version of a package as the cache has it.
const MAX_RECORD: u64 = 1 << 20;
const MAX_RECORDS: u64 = 64 << 20;
const MAX_THREADS: usize = 8;
/// The most signatures looked at for one version: npm gives one for each of its keys.
const MAX_SIGNATURES: usize = 8;
const MAX_AT_ONCE: usize = 32;
const CURL: &str = "/usr/bin/curl";

/// What is known of the content of a package.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Proof {
    /// It is that of the archive npm signed for this name and version.
    Signed,
    /// It is that, but for the one file it is known to take from another package as it is installed, which is signed too: that one's
    /// place among those asked about.
    SignedWith(usize),
    /// It is that of another archive, which the cache has in the place of the signed one.
    OtherInCache,
    /// It is not that of the signed archive.
    Other,
    Unproven(Unproven),
}

/// Why nothing is known: it speaks neither for the package nor against it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Unproven {
    /// The registry was not to be asked, and the cache has no signature.
    Offline,
    /// The registry gave no answer.
    Unreachable,
    /// It has no such version, or no signature for it.
    NoSignature,
    /// Signed with a key this version does not have.
    UnknownKey,
    /// The signature is not over this name, version and hash.
    BadSignature,
    /// The cache does not have the archive that is signed, nor was it fetched.
    NoArchive,
    /// There was no time left, or there were too many packages.
    OutOfTime,
}

impl Unproven {
    /// For a sentence, after how many.
    pub(crate) fn says(self) -> &'static str {
        match self {
            Unproven::Offline => "with no signature in npm's cache, and the registry was not asked",
            Unproven::Unreachable => "of which the registry could not be reached",
            Unproven::NoSignature => "the registry has no signature for",
            Unproven::UnknownKey => "signed with a key this version does not know",
            Unproven::BadSignature => "with a signature that does not hold",
            Unproven::NoArchive => "whose signed archive could not be had",
            Unproven::OutOfTime => "not looked at in the time there is",
        }
    }
}

/// The registry's word on one version of a package.
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct Record {
    name: String,
    version: String,
    dist: Dist,
}

#[derive(Debug, Clone, Deserialize)]
struct Dist {
    integrity: Option<String>,
    #[serde(default)]
    signatures: Vec<Signed>,
}

#[derive(Debug, Clone, Deserialize)]
struct Signed {
    keyid: String,
    sig: String,
}

/// Whether nobody waits for the answer any more: nothing more is asked or read then.
pub(crate) type Stop<'a> = &'a (dyn Fn() -> bool + Sync);

/// The answer of a registry about a version.
pub(crate) enum Answer {
    Record(Record),
    /// It has none.
    None,
    Unreachable,
}

/// A registry, as it is asked.
#[derive(Clone, Copy)]
pub(crate) struct Registry<'a> {
    /// Its word on each of some versions, in their order.
    pub ask: &'a dyn Fn(&[&Package]) -> Vec<Answer>,
    /// The bytes of the archive of one.
    pub fetch: &'a (dyn Fn(&Package) -> Option<Box<dyn Read>> + Sync),
}

/// The hash that is signed for `package`, by `dist`.
fn signed_hash(package: &Package, dist: &Dist, keys: &[(&str, &str)]) -> Result<Hash, Unproven> {
    let integrity = dist.integrity.as_deref().ok_or(Unproven::NoSignature)?;
    let mut why = Unproven::NoSignature;
    for signed in dist.signatures.iter().take(MAX_SIGNATURES) {
        let Some((_, key)) = keys.iter().find(|(id, _)| *id == signed.keyid) else {
            why = why.max(Unproven::UnknownKey);
            continue;
        };
        let holds = || {
            let key = VerifyingKey::from_public_key_der(&STANDARD.decode(key).ok()?).ok()?;
            let sig = Signature::from_der(&STANDARD.decode(&signed.sig).ok()?).ok()?;
            key.verify(format!("{package}:{integrity}").as_bytes(), &sig)
                .ok()
        };
        if holds().is_some() {
            return sha512_of(integrity).ok_or(Unproven::NoSignature);
        }
        why = Unproven::BadSignature;
    }
    Err(why)
}

/// The registry's word on `package` in npm's cache, which has it for all versions of a package at once.
fn in_cache(cache: &Path, package: &Package) -> Option<Dist> {
    let url = format!("{REGISTRY}/{}", package.name.replace('/', "%2f"));
    let file = cached(cache, &came_as(cache, &url)?, MAX_RECORDS)?;
    let mut json = serde_json::Deserializer::from_reader(BufReader::new(file));
    let mut dist = None;
    // One can hold thousands of versions, and none but this is kept.
    let version = At(
        "versions",
        At(&package.version, At("dist", Here(&mut dist))),
    );
    version.deserialize(&mut json).ok()?;
    dist
}

/// The value at a key of an object, by what reads it; the others are passed over.
struct At<'a, S>(&'a str, S);

/// Any value, kept.
struct Here<'a, T>(&'a mut Option<T>);

impl<'de, T: Deserialize<'de>> DeserializeSeed<'de> for Here<'_, T> {
    type Value = ();
    fn deserialize<D: Deserializer<'de>>(self, from: D) -> Result<(), D::Error> {
        *self.0 = Some(T::deserialize(from)?);
        Ok(())
    }
}

impl<'de, S: DeserializeSeed<'de>> DeserializeSeed<'de> for At<'_, S> {
    type Value = ();
    fn deserialize<D: Deserializer<'de>>(self, from: D) -> Result<(), D::Error> {
        from.deserialize_map(self)
    }
}

impl<'de, S: DeserializeSeed<'de>> Visitor<'de> for At<'_, S> {
    type Value = ();
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "an object with {:?}", self.0)
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        let mut seed = Some(self.1);
        while let Some(key) = map.next_key::<String>()? {
            match seed.take_if(|_| key == self.0) {
                Some(seed) => _ = map.next_value_seed(seed)?,
                None => _ = map.next_value::<IgnoredAny>()?,
            }
        }
        Ok(())
    }
}

/// What is known of each of `packages`, whose content has the hash beside it. Without a `registry` none is asked. It
/// is asked only for the signatures that hold by one of `keys` and the archives that the cache does not have, and nothing it gives is
/// kept or run.
pub(crate) fn prove(
    packages: &[(Package, Id)],
    cache: Option<&Path>,
    registry: Option<Registry>,
    keys: &[(&str, &str)],
    stop: Stop,
) -> Vec<Proof> {
    let cache = cache.map(|cache| cache.join("_cacache"));
    let cache = cache.as_deref();
    let end = Instant::now() + READING;
    let mut hashes: BTreeMap<(&str, &str), Result<Hash, Unproven>> = BTreeMap::new();
    let mut names: Vec<&Package> = packages.iter().map(|(package, _)| package).collect();
    names.sort_by_key(|p| (&p.name, &p.version));
    names.dedup();
    let from_cache = each(&names, |package| {
        if Instant::now() >= end || stop() {
            return None;
        }
        signed_hash(package, &in_cache(cache?, package)?, keys).ok()
    });
    let mut open = Vec::new();
    for (package, hash) in names.iter().zip(from_cache) {
        let key = (&package.name[..], &package.version[..]);
        match hash {
            Some(hash) => _ = hashes.insert(key, Ok(hash)),
            None if !is_name(&package.name) || !is_version(&package.version) => {
                hashes.insert(key, Err(Unproven::NoSignature));
            }
            None if registry.is_none() => _ = hashes.insert(key, Err(Unproven::Offline)),
            None if open.len() == MAX_ASKED => _ = hashes.insert(key, Err(Unproven::OutOfTime)),
            None => open.push(*package),
        }
    }
    if let Some(registry) = registry.filter(|_| !open.is_empty() && !stop()) {
        let mut answers = (registry.ask)(&open);
        // Once more for the few whose connection broke; when it is most of them, there is no network.
        let is_lost = |answer: &Answer| matches!(answer, Answer::Unreachable);
        let lost: Vec<_> = (0..answers.len())
            .filter(|n| is_lost(&answers[*n]))
            .collect();
        if !lost.is_empty() && lost.len() <= open.len() / 4 {
            let again: Vec<_> = lost.iter().map(|n| open[*n]).collect();
            for (n, answer) in lost.into_iter().zip((registry.ask)(&again)) {
                answers[n] = answer;
            }
        }
        for (package, answer) in open.iter().zip(answers) {
            let hash = match answer {
                Answer::Record(r) if r.name == package.name && r.version == package.version => {
                    signed_hash(package, &r.dist, keys)
                }
                Answer::Record(_) | Answer::None => Err(Unproven::NoSignature),
                Answer::Unreachable => Err(Unproven::Unreachable),
            };
            hashes.insert((&package.name, &package.version), hash);
        }
    }
    let end = Instant::now() + READING + registry.map_or(Duration::ZERO, |_| FETCHING);
    let late = || Instant::now() >= end || stop();
    // The content of an archive, once for each: the same package is often installed in many places.
    let content = |hash: &Hash| Some(unpacked(cache?, hash, &late)?.contents);
    let fetch = registry.map(|registry| registry.fetch);
    let original = |package: &Package, signed: &Hash| {
        let fetched = || {
            let fetch = fetch.filter(|_| !late())?;
            checked(fetch(package)?, signed, &late)
        };
        // Once more, since a connection can break.
        let cached = cache.and_then(|cache| unpacked(cache, signed, &late));
        cached.or_else(fetched).or_else(fetched)
    };
    let archives = each(&names, |package| {
        let key = (&package.name[..], &package.version[..]);
        let signed = hashes.get(&key).copied();
        let signed = signed.unwrap_or(Err(Unproven::Unreachable))?;
        if late() {
            return Err(Unproven::OutOfTime);
        }
        // The one npm was given under the address of this version, when it is another.
        let given = cache.and_then(|cache| came_as(cache, &url_of(package)));
        let other = given.filter(|given| *given != signed);
        let other = other.and_then(|other| content(&other));
        let found = original(package, &signed);
        // Kept only of the few that take a file of another, and of these.
        let (own, given) = match &package.name {
            name if name == SWAPS.0 => (true, None),
            name if name.starts_with(SWAPS.2) => (false, found.as_ref().and_then(|p| p.to_give())),
            _ => (false, None),
        };
        let contents = found.as_ref().map(|p| p.contents.clone());
        Ok(Archive {
            contents,
            other,
            whole: found.filter(|_| own),
            given,
        })
    });
    let archives: BTreeMap<_, _> = names
        .iter()
        .map(|p| (&p.name[..], &p.version[..]))
        .zip(archives)
        .collect();
    let of = |n: usize| {
        let (package, _) = &packages[n];
        &archives[&(&package.name[..], &package.version[..])]
    };
    let prove = |n: usize| {
        let (_, id) = &packages[n];
        let is_it = |ids: &Option<Vec<Id>>| ids.as_ref().is_some_and(|ids| ids.contains(id));
        match of(n) {
            Err(why) => Proof::Unproven(*why),
            Ok(one) if is_it(&one.contents) => Proof::Signed,
            Ok(one) if is_it(&one.other) => Proof::OtherInCache,
            Ok(one) if one.contents.is_some() => Proof::Other,
            Ok(_) if late() => Proof::Unproven(Unproven::OutOfTime),
            Ok(_) => Proof::Unproven(Unproven::NoArchive),
        }
    };
    let mut proofs: Vec<_> = (0..packages.len()).map(prove).collect();
    // Of each version of the one package, the hashes it has with the file of each that can give one, by the first place of that one.
    let mut swapped: BTreeMap<&str, Vec<(usize, Vec<Id>)>> = BTreeMap::new();
    let takes = |n: usize| packages[n].0.name == SWAPS.0 && proofs[n] == Proof::Other;
    for n in (0..packages.len())
        .filter(|n| takes(*n))
        .collect::<Vec<_>>()
    {
        let (package, id) = &packages[n];
        let gives = |m: &usize| {
            let (other, _) = &packages[*m];
            other.name.starts_with(SWAPS.2) && other.version == package.version
        };
        let all = swapped.entry(&package.version).or_insert_with(|| {
            let mut met = HashSet::new();
            let signed = |m: &usize| gives(m) && proofs[*m] == Proof::Signed;
            let givers = (0..packages.len()).filter(signed);
            let givers = givers.filter(|m| met.insert(&packages[*m].0.name));
            let with = |m: usize| {
                let whole = of(n).as_ref().ok()?.whole.as_ref()?;
                let given = of(m).as_ref().ok()?.given.as_ref()?;
                Some((m, whole.swapped(given)))
            };
            givers.filter_map(with).collect()
        });
        let unproven = |m: usize| match proofs[m] {
            // One the registry does not have gives nothing: any name can be put there.
            Proof::Unproven(Unproven::NoSignature | Unproven::BadSignature) => None,
            Proof::Unproven(why) => Some(why),
            _ => None,
        };
        proofs[n] = match all.iter().find(|(_, ids)| ids.contains(id)) {
            Some((m, _)) => Proof::SignedWith(*m),
            // Of one that could have given it nothing is known, and so nothing of this.
            None => (0..packages.len())
                .filter(gives)
                .find_map(unproven)
                .map_or(Proof::Other, Proof::Unproven),
        };
    }
    proofs
}

/// What is known of the archive of one version.
struct Archive {
    /// The hashes the content of the signed one can have; `None` when it could not be had.
    contents: Option<Vec<Id>>,
    /// Those of the one the cache has in its place.
    other: Option<Vec<Id>>,
    /// The archive, of the package that takes a file of another.
    whole: Option<Published>,
    /// The file, of one it can take it from.
    given: Option<Given>,
}

/// What `of` gives for each of `items`, in their order, over a few threads.
fn each<T: Sync, R: Send>(items: &[T], of: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let next = AtomicUsize::new(0);
    let done = Mutex::new(Vec::with_capacity(items.len()));
    std::thread::scope(|scope| {
        for _ in 0..MAX_THREADS.min(items.len()) {
            scope.spawn(|| {
                while let Some((n, item)) = {
                    let n = next.fetch_add(1, Ordering::Relaxed);
                    items.get(n).map(|item| (n, item))
                } {
                    let one = of(item);
                    done.lock()
                        .expect("no thread panics with it")
                        .push((n, one));
                }
            });
        }
    });
    let mut done = done.into_inner().expect("no thread panics with it");
    done.sort_by_key(|(n, _)| *n);
    done.into_iter().map(|(_, one)| one).collect()
}

/// Asks npm's public registry, and no other: the address is this program's, and no setting of the project or the user is
/// read, a proxy's included. What is sent is the name and the version of each package.
pub(crate) fn ask_registry(packages: &[&Package], stop: Stop) -> Vec<Answer> {
    let end = Instant::now() + ASKING;
    let size = packages.len().div_ceil(MAX_THREADS).max(1);
    let parts: Vec<_> = packages.chunks(size).collect();
    each(&parts, |part| ask_some(part, end, stop))
        .into_iter()
        .flatten()
        .collect()
}

/// Asks about each of `packages` in turn, a few with each `curl`, until `end`. One that outlives this process ends at its first
/// address without an answer.
fn ask_some(packages: &[&Package], end: Instant, stop: Stop) -> Vec<Answer> {
    let mut answers = Vec::with_capacity(packages.len());
    while answers.len() < packages.len() && Instant::now() < end && !stop() {
        let next = &packages[answers.len()..];
        let next = &next[..next.len().min(MAX_AT_ONCE)];
        let got = run_curl(&config(next), next.len(), end, stop).unwrap_or_default();
        // The one it stopped at is passed over.
        let none = got.is_empty();
        answers.extend(got.into_iter().take(next.len()));
        if none {
            answers.push(Answer::Unreachable);
        }
    }
    answers.resize_with(packages.len(), || Answer::Unreachable);
    answers
}

/// The addresses to ask, as `curl` reads them. Names and versions have none of its own characters: [`is_name`] and
/// [`is_version`] held.
fn config(packages: &[&Package]) -> String {
    let line = |package: &&Package| {
        let name = package.name.replace('/', "%2f");
        let version = package.version.replace('+', "%2b");
        format!("url = \"{REGISTRY}/{name}/{version}\"\n")
    };
    packages.iter().map(line).collect()
}

/// The archive of `package` from npm's public registry, as it comes: what is read is not known to be it.
pub(crate) fn fetch_from_registry(package: &Package) -> Option<Box<dyn Read>> {
    struct Coming(Child, ChildStdout);
    impl Read for Coming {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            self.1.read(buf)
        }
    }
    impl Drop for Coming {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let config = format!("url = \"{}\"\n", url_of(package).replace('+', "%2b"));
    let most = MAX_ARCHIVE.to_string();
    let args = ["--fail", "--max-time", "120", "--max-filesize", &most];
    let mut child = curl(&args, &config)?;
    let out = child.stdout.take()?;
    Some(Box::new(Coming(child, out)))
}

/// A `curl` that asks for the addresses of `config` over HTTPS alone, follows no redirect and reads no setting.
fn curl(args: &[&str], config: &str) -> Option<Child> {
    let mut child = Command::new(CURL)
        // First, or a file of the user's own is read.
        .arg("-q")
        .args(["--silent", "--fail-early", "--globoff", "--proto", "=https"])
        .args(["--noproxy", "*", "--connect-timeout", "10"])
        // One that stands still is given up.
        .args(["--speed-limit", "1000", "--speed-time", "10"])
        .args(args)
        .args(["--config", "-"])
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    // It reads all of it before it asks.
    let written = child.stdin.take()?.write_all(config.as_bytes());
    if written.is_err() {
        let _ = child.kill();
        let _ = child.wait();
        return None;
    }
    Some(child)
}

fn run_curl(config: &str, count: usize, end: Instant, stop: Stop) -> Option<Vec<Answer>> {
    // After each answer a line with its status, 000 for none: a body is JSON and has no line break of its own.
    let most = MAX_RECORD.to_string();
    let args = [
        "--max-time",
        "20",
        "--max-filesize",
        &most,
        "--write-out",
        "\n%{http_code}\n",
    ];
    let mut child = curl(&args, config)?;
    let out = child.stdout.take()?;
    let ended = AtomicBool::new(false);
    let mut text = Vec::new();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            while !ended.load(Ordering::Relaxed) && Instant::now() < end && !stop() {
                std::thread::sleep(Duration::from_millis(20));
            }
            let _ = child.kill();
            let _ = child.wait();
        });
        let most = MAX_RECORD * count as u64;
        let _ = out.take(most).read_to_end(&mut text);
        ended.store(true, Ordering::Relaxed);
    });
    Some(answers(&String::from_utf8_lossy(&text)))
}

/// The answers in what `curl` wrote, in the order asked.
fn answers(text: &str) -> Vec<Answer> {
    let mut body = String::new();
    let mut out = Vec::new();
    for line in text.lines() {
        if line.len() != 3 || !line.bytes().all(|b| b.is_ascii_digit()) {
            body.push_str(line);
            continue;
        }
        out.push(match (line, serde_json::from_str::<Record>(&body)) {
            ("200", Ok(record)) => Answer::Record(record),
            // Private and withdrawn versions are said not to be there.
            ("200" | "404", _) => Answer::None,
            _ => Answer::Unreachable,
        });
        body.clear();
    }
    out
}

#[cfg(test)]
pub(crate) mod tests;
