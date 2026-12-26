// SPDX-License-Identifier: Apache-2.0
//! Whether a package's host vouches for the content it had when it was installed: a host can sign the name, the version and the hash of the archive of
//! each. The signature is taken from the user's cache, else asked of the host, and the archive from the cache, else from the host. Neither is
//! trusted: what counts is a signature by a key held here, and the archive it is over. Which host that is, and how its answers
//! are read, an adapter says; it gives no [`Proof`], whose field is private to this module.

use std::collections::{BTreeMap, HashSet};
use std::io::{Read, Write};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use p256::ecdsa::signature::Verifier;
use p256::ecdsa::{Signature, VerifyingKey};
use p256::pkcs8::DecodePublicKey;
use serde::Serialize;

use crate::packages::address::Url;
use crate::packages::archive::MAX_ARCHIVE;
use crate::packages::compare::{Given, Published};
use crate::packages::{Hash, Host, Manager, Managers, Package, Word};
use crate::stage::tree::Id;

/// The most packages asked about, and how long the asking and the reading of archives may each take.
const MAX_ASKED: usize = 10_000;
const ASKING: Duration = Duration::from_secs(60);
const READING: Duration = Duration::from_secs(60);
/// How much longer the reading may take when archives are fetched.
const FETCHING: Duration = Duration::from_secs(240);
/// The most bytes of a host's word on one version.
const MAX_RECORD: u64 = 1 << 20;
const MAX_THREADS: usize = 8;
/// The most signatures looked at for one version: a host gives one for each of its keys.
const MAX_SIGNATURES: usize = 8;
const MAX_AT_ONCE: usize = 32;
const CURL: &str = "/usr/bin/curl";

/// What is known of the content of a package, for who reads it. Only a [`Proof`] says it of one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Proved {
    /// It is that of the archive its host signed for this name and version.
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

/// What was found out of a package.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Proof(Proved);

impl Proof {
    /// What it says.
    pub(crate) fn is(self) -> Proved {
        self.0
    }
}

/// Why nothing is known: it speaks neither for the package nor against it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Unproven {
    /// Nobody can be asked: its package manager has no host here.
    NoHost,
    /// Its host may not be asked about it, or it has no name that can be.
    Unasked,
    /// The registry was not to be asked, and the cache has no signature. One that it has and that does not hold is told as that, here and for the
    /// others that nobody answered about.
    Offline,
    /// The registry gave no answer.
    Unreachable,
    /// It has no such version, or no signature for it, or refuses to say.
    NoSignature,
    /// Signed with a key this version does not have.
    UnknownKey,
    /// The signature is not over this name, version and hash.
    BadSignature,
    /// A signed hash is known, and the cache does not have the archive, nor was it fetched.
    NoArchive,
    /// There was no time left to ask, or there were too many packages.
    OutOfTime,
    /// There was no time left to read what is at hand: the cache, which can have a signature, or the archive that is signed.
    NotRead,
    /// It is not as the signed archive, by the one file it can take from another package, and of that one nothing is known.
    NoGiver,
}

impl Unproven {
    /// Whether the lockfile can still vouch for a package its host said this of: only when nobody was asked, or nobody answered. A host that has
    /// no word on it, or one that cannot be judged here, was asked; and where a signed hash is known, the package was not found to be that one.
    pub(crate) fn leaves_lockfile(self) -> bool {
        match self {
            Unproven::NoHost
            | Unproven::Unasked
            | Unproven::Offline
            | Unproven::OutOfTime
            | Unproven::Unreachable => true,
            Unproven::NoSignature
            | Unproven::UnknownKey
            | Unproven::BadSignature
            | Unproven::NoArchive
            | Unproven::NotRead
            | Unproven::NoGiver => false,
        }
    }

    /// For a sentence, after how many, of a package of `manager`.
    pub(crate) fn says(self, manager: &str) -> String {
        match self {
            Unproven::NoHost => "which no host can be asked about",
            Unproven::Unasked => "as its archive has it, which no host may be asked about",
            Unproven::Offline => {
                return format!(
                    "with no signature in {manager}'s cache, and the registry was not asked"
                );
            }
            Unproven::Unreachable => "of which the registry could not be reached",
            Unproven::NoSignature => "the registry has no signature for",
            Unproven::UnknownKey => "signed with a key this version does not know",
            Unproven::BadSignature => "with a signature that does not hold",
            Unproven::NoArchive => "whose signed archive could not be had",
            Unproven::OutOfTime => "not asked about in the time there is",
            Unproven::NotRead => "not looked at in the time there is",
            Unproven::NoGiver => {
                "with a file that can be another package's, of which nothing is known"
            }
        }
        .to_owned()
    }
}

/// Whether nobody waits for the answer any more: nothing more is asked or read then.
pub(crate) type Stop<'a> = &'a (dyn Fn() -> bool + Sync);

/// The answer of a host about a version.
pub(crate) enum Answer {
    Text(String),
    /// It has none, or refuses to say.
    None,
    Unreachable,
}

/// The network, as hosts are asked over it.
#[derive(Clone, Copy)]
pub(crate) struct Network<'a> {
    /// The answers at some addresses, in their order.
    pub ask: &'a dyn Fn(&[Url]) -> Vec<Answer>,
    /// The bytes at one.
    pub fetch: &'a (dyn Fn(&Url) -> Option<Box<dyn Read>> + Sync),
}

/// A package whose content has the hash `id`, of the manager with the name `manager`.
#[derive(Debug, Clone)]
pub(crate) struct Asked {
    pub manager: &'static str,
    pub package: Package,
    pub id: Id,
    /// Whether its host may be asked about it, for its word and for the archive. When not, what the caches have of that host still speaks for it
    /// and against it, and no name is told.
    pub may_ask: bool,
    /// Whether the project's lockfile has it at the address its host has it at. Then what the host said of it, asked with leave for another folder, speaks
    /// against this one too, and never for it.
    pub at_host: bool,
}

impl Asked {
    /// One package can be in two places, and may be asked about for one of them alone.
    fn key(&self) -> (&str, &str, &str, bool) {
        self.key_as(self.may_ask)
    }

    /// The key of the same package in a folder where it may be asked about, or in one where it may not.
    fn key_as(&self, may_ask: bool) -> (&str, &str, &str, bool) {
        let Package { name, version } = &self.package;
        (self.manager, name, version, may_ask)
    }
}

/// The hash that `word` says the archive of `package` has, when `host` signed this package with that hash by one of its keys.
fn signed_hash(host: &dyn Host, package: &Package, word: &Word) -> Result<Hash, Unproven> {
    let signed = word.signed.as_ref().ok_or(Unproven::NoSignature)?;
    let message = match &word.reference {
        Ok(hash) => host.message(package, hash),
        Err(text) => text.clone(),
    };
    let mut why = Unproven::NoSignature;
    for (id, sig) in signed.signatures.iter().take(MAX_SIGNATURES) {
        let Some((_, key)) = host.keys().iter().find(|(known, _)| known == id) else {
            why = why.max(Unproven::UnknownKey);
            continue;
        };
        let holds = || {
            let key = VerifyingKey::from_public_key_der(&STANDARD.decode(key).ok()?).ok()?;
            let sig = Signature::from_der(&STANDARD.decode(sig).ok()?).ok()?;
            key.verify(message.as_bytes(), &sig).ok()
        };
        if holds().is_some() {
            return word.reference.clone().map_err(|_| Unproven::NoSignature);
        }
        why = Unproven::BadSignature;
    }
    Err(why)
}

/// What is known of each of `packages`. Without a `network` no host is asked. One is
/// asked only about the packages of its own manager, for the signatures that hold by one of its keys and the archives that the cache does not
/// have, and nothing it gives is kept or run. Nothing at all is asked about one that says so ([`Asked::may_ask`]); what is known of the same package from
/// another folder is held against it when its address is its host's too ([`Asked::at_host`]).
pub(crate) fn prove(
    packages: &[Asked],
    managers: &Managers,
    network: Option<Network>,
    stop: Stop,
) -> Vec<Proof> {
    let end = Instant::now() + READING;
    let mut hashes: BTreeMap<_, Result<Hash, Unproven>> = BTreeMap::new();
    let mut names: Vec<&Asked> = packages.iter().collect();
    names.sort_by_key(|one| one.key());
    names.dedup_by_key(|one| one.key());
    // Whether the cache was looked at, and the hash that is signed there or why the signature is none. A word that nobody signed says nothing.
    let from_cache = each(&names, |one| {
        let Ok((manager, host)) = host_of(managers, one) else {
            return (true, None);
        };
        if Instant::now() >= end || stop() {
            return (false, None);
        }
        let word = host.cached_word(&manager.files(), &one.package);
        let is_signed = |word: &Word| {
            let signed = word.signed.as_ref();
            signed.is_some_and(|signed| !signed.signatures.is_empty())
        };
        let word = word.filter(is_signed);
        let hash = word.map(|word| signed_hash(host, &one.package, &word));
        (true, hash)
    });
    // By their manager, as the names are.
    let mut open: Vec<(&Asked, &dyn Host, Url)> = Vec::new();
    for (one, (_, hash)) in names.iter().zip(&from_cache) {
        let hash = hash.and_then(Result::ok);
        let at = || {
            one.may_ask.then_some(()).ok_or(Unproven::Unasked)?;
            let (_, host) = host_of(managers, one)?;
            let url = host.word_at(&one.package).url();
            Ok((*one, host, url.ok_or(Unproven::Unasked)?))
        };
        let why = match (hash, at()) {
            (Some(hash), _) => Ok(hash),
            (None, Err(why)) => Err(why),
            (None, _) if network.is_none() => Err(Unproven::Offline),
            (None, _) if open.len() == MAX_ASKED => Err(Unproven::OutOfTime),
            (None, Ok(one)) => {
                open.push(one);
                continue;
            }
        };
        hashes.insert(one.key(), why);
    }
    // The first manager can take all the time there is to ask, and ask again. What is left then is not asked about.
    let asking = Instant::now() + 2 * ASKING;
    for open in open.chunk_by(|(a, ..), (b, ..)| a.manager == b.manager) {
        let Some(network) = network.filter(|_| !stop()) else {
            break;
        };
        if Instant::now() >= asking {
            let late = open
                .iter()
                .map(|(one, ..)| (one.key(), Err(Unproven::OutOfTime)));
            hashes.extend(late);
            continue;
        }
        let urls: Vec<_> = open.iter().map(|(.., url)| url.clone()).collect();
        let mut answers = (network.ask)(&urls);
        // Once more for the few whose connection broke; when it is most of them, there is no network.
        let is_lost = |answer: &Answer| matches!(answer, Answer::Unreachable);
        let lost: Vec<_> = (0..answers.len())
            .filter(|n| is_lost(&answers[*n]))
            .collect();
        if !lost.is_empty() && lost.len() <= open.len() / 4 {
            let again: Vec<_> = lost.iter().map(|n| urls[*n].clone()).collect();
            for (n, answer) in lost.into_iter().zip((network.ask)(&again)) {
                answers[n] = answer;
            }
        }
        for ((one, host, _), answer) in open.iter().zip(answers) {
            let hash = match answer {
                Answer::Text(text) => match host.word(&one.package, &text) {
                    Some(word) => signed_hash(*host, &one.package, &word),
                    None => Err(Unproven::NoSignature),
                },
                Answer::None => Err(Unproven::NoSignature),
                Answer::Unreachable => Err(Unproven::Unreachable),
            };
            hashes.insert(one.key(), hash);
        }
    }
    // A signature against a package can be in a cache that nobody looked at, so nothing else stands in for the host's word then.
    for (one, (is_read, _)) in names.iter().zip(&from_cache) {
        let hash = hashes.entry(one.key());
        let hash = hash.or_insert(Err(Unproven::Unreachable));
        if !is_read && hash.is_err_and(Unproven::leaves_lockfile) {
            *hash = Err(Unproven::NotRead);
        }
    }
    let end = Instant::now() + READING + network.map_or(Duration::ZERO, |_| FETCHING);
    let late = || Instant::now() >= end || stop();
    let fetch = network.map(|network| network.fetch);
    // The content of an archive, once for each: the same package is often installed in many places.
    let cached = |manager: &Manager, host: &dyn Host, hash: &Hash| {
        let file = manager.cached(&host.cached_archive(hash)?, MAX_ARCHIVE)?;
        Published::read(manager.adapter(), file, hash, &late)
    };
    let archives = each(&names, |one| {
        let signed = hashes.get(&one.key()).copied();
        let signed = signed.unwrap_or(Err(Unproven::Unreachable))?;
        if late() {
            return Err(Unproven::NotRead);
        }
        let (manager, host) = host_of(managers, one)?;
        // The one the cache was given under the address of this version, when it is another.
        let given = host.cached_as(&manager.files(), &one.package);
        let other = given.filter(|given| *given != signed);
        let other =
            other.and_then(|other| Some(cached(manager, host, &other)?.contents().to_vec()));
        let fetched = || {
            let fetch = fetch.filter(|_| one.may_ask && !late())?;
            let archive = fetch(&host.archive_at(&one.package).url()?)?;
            Published::read(manager.adapter(), archive, &signed, &late)
        };
        // Once more, since a connection can break.
        let found = cached(manager, host, &signed)
            .or_else(fetched)
            .or_else(fetched);
        // Kept only of the few that take a file of another, and of these.
        let swap = manager.adapter().swap();
        let is_own = swap.is_some_and(|swap| one.package.name == swap.name);
        let from = swap.filter(|swap| !is_own && one.package.name.starts_with(swap.from));
        let given = from.and_then(|swap| found.as_ref()?.to_give(swap));
        Ok(Known {
            contents: found.as_ref().map(|p| p.contents().to_vec()),
            other,
            whole: found.filter(|_| is_own),
            given,
        })
    });
    let archives: BTreeMap<_, _> = names.iter().map(|one| one.key()).zip(archives).collect();
    let own = |n: usize| &archives[&packages[n].key()];
    // What was found out with leave, for another folder, of a package whose signed archive is not known here.
    let lent = |n: usize| {
        let one = &packages[n];
        let is_known = own(n).as_ref().is_ok_and(|one| one.contents.is_some());
        let is_open = one.at_host && !one.may_ask && !is_known;
        let of_other = || archives.get(&one.key_as(true));
        is_open.then(of_other).flatten().filter(|of| of.is_ok())
    };
    let of = |n: usize| lent(n).unwrap_or_else(|| own(n));
    let judge = |n: usize, known: &Result<Known, Unproven>| {
        let is_it = |ids: &Option<Vec<Id>>| {
            ids.as_ref()
                .is_some_and(|ids| ids.contains(&packages[n].id))
        };
        match known {
            Err(why) => Proved::Unproven(*why),
            Ok(one) if is_it(&one.contents) => Proved::Signed,
            Ok(one) if is_it(&one.other) => Proved::OtherInCache,
            Ok(one) if one.contents.is_some() => Proved::Other,
            Ok(_) if late() => Proved::Unproven(Unproven::NotRead),
            Ok(_) => Proved::Unproven(Unproven::NoArchive),
        }
    };
    let mut proofs: Vec<_> = (0..packages.len()).map(|n| judge(n, of(n))).collect();
    // Of each version of a package that takes a file, the hashes it has with the file of each that can give one, by the first place of that
    // one.
    let mut swapped: BTreeMap<_, Vec<(usize, Vec<Id>)>> = BTreeMap::new();
    for n in 0..packages.len() {
        let one = &packages[n];
        let swap = managers.get(one.manager).and_then(|m| m.adapter().swap());
        let swap = swap.filter(|swap| one.package.name == swap.name && proofs[n] == Proved::Other);
        let Some(swap) = swap else {
            continue;
        };
        let gives = |m: &usize| {
            let other = &packages[*m];
            other.manager == one.manager
                && other.package.name.starts_with(swap.from)
                && other.package.version == one.package.version
        };
        let all = swapped.entry(one.key()).or_insert_with(|| {
            let mut met = HashSet::new();
            let signed = |m: &usize| gives(m) && proofs[*m] == Proved::Signed;
            let givers = (0..packages.len()).filter(signed);
            let givers = givers.filter(|m| met.insert(&packages[*m].package.name));
            let with = |m: usize| {
                let whole = of(n).as_ref().ok()?.whole.as_ref()?;
                let given = of(m).as_ref().ok()?.given.as_ref()?;
                Some((m, whole.swapped(swap, given)))
            };
            givers.filter_map(with).collect()
        });
        let unproven = |m: usize| match proofs[m] {
            // One the host does not have gives nothing: any name can be put there.
            Proved::Unproven(
                Unproven::NoSignature
                | Unproven::BadSignature
                | Unproven::Unasked
                | Unproven::NoHost,
            ) => None,
            // What is signed of this one is known, whatever is not known of the other.
            Proved::Unproven(why) if why.leaves_lockfile() => Some(Unproven::NoGiver),
            Proved::Unproven(why) => Some(why),
            _ => None,
        };
        proofs[n] = match all.iter().find(|(_, ids)| ids.contains(&one.id)) {
            Some((m, _)) => Proved::SignedWith(*m),
            // Of one that could have given it nothing is known, and so nothing of this.
            None => (0..packages.len())
                .filter(gives)
                .find_map(unproven)
                .map_or(Proved::Other, Proved::Unproven),
        };
    }
    // It speaks against this one, and lends it no step: nobody was asked about this folder.
    for (n, proof) in proofs.iter_mut().enumerate() {
        let is_good = matches!(proof, Proved::Signed | Proved::SignedWith(_));
        if is_good && lent(n).is_some() {
            *proof = judge(n, own(n));
        }
    }
    // Where no host answered, what the cache has against a package is the last that is known of its host's word.
    let cached: BTreeMap<_, _> = {
        let names = names.iter().zip(&from_cache);
        let against = names.filter_map(|(one, (_, hash))| Some((one.key(), hash.as_ref()?.err()?)));
        against.collect()
    };
    let proofs = packages.iter().zip(proofs);
    let proof = |(one, proof): (&Asked, Proved)| match proof {
        Proved::Unproven(why) if why.leaves_lockfile() => {
            Proof(Proved::Unproven(*cached.get(&one.key()).unwrap_or(&why)))
        }
        proof => Proof(proof),
    };
    proofs.map(proof).collect()
}

/// The manager of `one` and who can be asked about it. Fails when nobody can, or when it has no name that can be asked about.
fn host_of<'a>(
    managers: &'a Managers,
    one: &Asked,
) -> Result<(&'a Manager, &'a dyn Host), Unproven> {
    let manager = managers.get(one.manager).ok_or(Unproven::NoHost)?;
    let adapter = manager.adapter();
    let host = adapter.host().ok_or(Unproven::NoHost)?;
    match adapter.is_package(&one.package) {
        true => Ok((manager, host)),
        false => Err(Unproven::Unasked),
    }
}

/// What is known of the archive of one version.
struct Known {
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

/// Asks for each of `urls`: the hosts are this program's, and no setting of the project or the user is
/// read, a proxy's included. What is sent is the address, which has the name and the version of a package.
pub(crate) fn ask_hosts(urls: &[Url], stop: Stop) -> Vec<Answer> {
    let end = Instant::now() + ASKING;
    let size = urls.len().div_ceil(MAX_THREADS).max(1);
    let parts: Vec<_> = urls.chunks(size).collect();
    each(&parts, |part| ask_some(part, end, stop))
        .into_iter()
        .flatten()
        .collect()
}

/// Asks for each of `urls` in turn, a few with each `curl`, until `end`. One that outlives this process ends at its first
/// address without an answer.
fn ask_some(urls: &[Url], end: Instant, stop: Stop) -> Vec<Answer> {
    let mut answers = Vec::with_capacity(urls.len());
    while answers.len() < urls.len() && Instant::now() < end && !stop() {
        let next = &urls[answers.len()..];
        let next = &next[..next.len().min(MAX_AT_ONCE)];
        let got = run_curl(&config(next), next.len(), end, stop).unwrap_or_default();
        // The one it stopped at is passed over.
        let none = got.is_empty();
        answers.extend(got.into_iter().take(next.len()));
        if none {
            answers.push(Answer::Unreachable);
        }
    }
    answers.resize_with(urls.len(), || Answer::Unreachable);
    answers
}

/// The addresses to ask, as `curl` reads them. They have none of its own characters: a [`Url`] is plain.
fn config(urls: &[Url]) -> String {
    let line = |url: &Url| format!("url = \"{}\"\n", url.as_str());
    urls.iter().map(line).collect()
}

/// What is at `url`, as it comes: what is read is not known to be what was asked for.
pub(crate) fn fetch_from_host(url: &Url) -> Option<Box<dyn Read>> {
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
    let most = MAX_ARCHIVE.to_string();
    let args = ["--fail", "--max-time", "120", "--max-filesize", &most];
    let mut child = curl(&args, &config(std::slice::from_ref(url)))?;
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
    // After each answer a line with its status, 000 for none. An answer must have no line of three digits alone, which would be read as one:
    // npm's is JSON in one line.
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
            body.push('\n');
            continue;
        }
        let body = std::mem::take(&mut body);
        out.push(match line {
            "200" => Answer::Text(body),
            // Private and withdrawn versions are said not to be there. A refusal is an answer too, but for the two that ask to come again.
            "408" | "429" => Answer::Unreachable,
            _ if line.starts_with('4') => Answer::None,
            _ => Answer::Unreachable,
        });
    }
    out
}

#[cfg(test)]
pub(crate) mod tests;
