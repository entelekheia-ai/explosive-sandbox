// SPDX-License-Identifier: Apache-2.0
//! Whether a package's host vouches for the content it had when it was installed: a host can sign the name, the version and the hash of the archive of
//! each. The signature is taken from the user's cache, else asked of the host, and the archive from the cache, else from the host. Neither is
//! trusted: what counts is a signature by a key held here, and the archive it is over. Of a host that signs nothing what counts is the hash it
//! says, asked now over HTTPS, and never what a cache has of it. A host can name a commit in the place of an archive: that one is read in a repository of the
//! user's caches, and never fetched. Which host that is, and how its answers
//! are read, an adapter says; it gives no [`Proof`], whose fields are private to this module.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::{Read, Write};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use p256::ecdsa::signature::Verifier;
use p256::ecdsa::{Signature, VerifyingKey};
use p256::pkcs8::DecodePublicKey;
use serde::Serialize;

use crate::packages::address::Url;
use crate::packages::archive::MAX_ARCHIVE;
use crate::packages::compare::{Given, OfCommit, Published};
use crate::packages::{Hash, Host, Manager, Managers, Package, Word};
use crate::repo::{NoCommit, Repos};
use crate::stage::tree::Id;

/// The most packages asked about, and how long the asking and the reading of archives may each take.
const MAX_ASKED: usize = 10_000;
const ASKING: Duration = Duration::from_secs(60);
const READING: Duration = Duration::from_secs(60);
/// How much longer the reading may take when archives are fetched.
const FETCHING: Duration = Duration::from_secs(240);
/// The most bytes of one answer. The largest index of a crate had 4.5 MB in 2026.
const MAX_RECORD: u64 = 16 << 20;
/// The most bytes of all the answers of one [`ask_hosts`], which are held until the last has come: some 3,000 of the size that the index of a crate
/// mostly has. What is over it is not read, no more is asked for, and what was not read is
/// [`Answer::NoRoom`].
/// While they are told apart they are there twice, and what is asked once more has a bound of its own, with the first answers still there. So a hostile
/// host can take up 768 MiB, and no more.
const MAX_HELD: u64 = 256 << 20;
const MAX_THREADS: usize = 8;
/// The most runs of `curl` at once. One host has at most eight of them, and each does little but wait.
const MAX_RUNS: usize = 32;
/// The most signatures looked at for one version: a host gives one for each of its keys.
const MAX_SIGNATURES: usize = 8;
const MAX_AT_ONCE: usize = 32;
const CURL: &str = "/usr/bin/curl";
/// How `curl` ends when an answer is over `--max-filesize`.
const TOO_LARGE: &str = "63";

/// What is known of the content of a package, for who reads it. Only a [`Proof`] says it of one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Proved {
    /// It is that of the archive its host signed for this name and version.
    Signed,
    /// It is that, but for the one file it is known to take from another package as it is installed, which is signed too: that one's
    /// place among those asked about.
    SignedWith(usize),
    /// Its host signs nothing. It is that of the archive the host said, asked now, that it has for this name and version.
    Published,
    /// It is that, but for the one file, as in [`Proved::SignedWith`].
    PublishedWith(usize),
    /// It is that of another archive, which the cache has in the place of the one its host signed, or has.
    OtherInCache,
    /// It is not that of the archive its host signed, or has.
    Other,
    Unproven(Unproven),
}

/// What was found out of a package.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Proof {
    is: Proved,
    is_withdrawn: bool,
}

impl Proof {
    /// What it says.
    pub(crate) fn is(self) -> Proved {
        self.is
    }

    /// Whether the host, asked now, said that it has withdrawn the version. It is told of any answer, and changes none.
    pub(crate) fn is_withdrawn(self) -> bool {
        self.is_withdrawn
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
    /// The registry was not to be asked, and the cache has no signature that could stand in for its answer. One that it has and that does not hold is told as that, here and for the
    /// others that nobody answered about.
    Offline,
    /// The registry gave no answer.
    Unreachable,
    /// It has no such version, or no signature for it, or refuses to say.
    NoSignature,
    /// Its host signs nothing, and answered with no word on this version: it has none such, or two, or said nothing, or refused.
    NoVersion,
    /// Signed with a key this version does not have.
    UnknownKey,
    /// The signature is not over this name, version and hash.
    BadSignature,
    /// The hash that its host signed, or has, is known, and the cache does not have the archive, nor was it fetched. So is one of a kind that is not
    /// read here, by a host that signs nothing, and a commit that no repository of the caches has, which is never fetched.
    NoArchive,
    /// Its host answered, and with more than is read ([`Answer::TooLarge`]). A project can choose how much is said of its packages, so this is not as no
    /// answer.
    TooLarge,
    /// The answers about others took all the room there is ([`Answer::NoRoom`]). A project can choose how much is said of its packages, so this is not as
    /// no answer either.
    NoRoom,
    /// There was no time left to ask, or there were too many packages.
    OutOfTime,
    /// There was no time left to read what is at hand: the cache, which can have a signature, the answer of the host, or the archive it names.
    NotRead,
    /// The commit has a submodule, and names only the commit of that one: what is in it cannot be compared.
    Submodule,
    /// It is not as the archive of its host, by the one file it can take from another package, and of that one nothing is known.
    NoGiver,
}

impl Unproven {
    /// Whether the lockfile can still vouch for a package its host said this of: only when nobody was asked, or nobody answered. A host that has
    /// no word on it, or one that cannot be judged here, was asked; and where the hash of its archive is known, the package was not found to be that one.
    pub(crate) fn leaves_lockfile(self) -> bool {
        match self {
            Unproven::NoHost
            | Unproven::Unasked
            | Unproven::Offline
            | Unproven::OutOfTime
            | Unproven::Unreachable => true,
            Unproven::NoSignature
            | Unproven::NoVersion
            | Unproven::UnknownKey
            | Unproven::BadSignature
            | Unproven::NoArchive
            | Unproven::TooLarge
            | Unproven::NoRoom
            | Unproven::NotRead
            | Unproven::Submodule
            | Unproven::NoGiver => false,
        }
    }

    /// For a sentence, after how many, of a package of `manager`. `is_unsigned` is of a host that signs nothing.
    pub(crate) fn says(self, manager: &str, is_unsigned: bool) -> String {
        match self {
            Unproven::NoHost => "which no host can be asked about",
            Unproven::Unasked => "as its archive has it, which no host may be asked about",
            Unproven::Offline if is_unsigned => "which the registry was not asked about",
            Unproven::Offline => {
                return format!(
                    "with no signature in {manager}'s cache, and the registry was not asked"
                );
            }
            Unproven::Unreachable => "of which the registry could not be reached",
            Unproven::NoSignature => "the registry has no signature for",
            Unproven::NoVersion => "of which the registry names no archive",
            Unproven::UnknownKey => "signed with a key this version does not know",
            Unproven::BadSignature => "with a signature that does not hold",
            Unproven::NoArchive if is_unsigned => "whose published archive could not be had",
            Unproven::NoArchive => "whose signed archive could not be had",
            Unproven::TooLarge => "of which the registry's answer is too large to be read",
            Unproven::NoRoom => {
                "with no answer of the registry read, since those about others took all the room there is"
            }
            Unproven::OutOfTime => "not asked about in the time there is",
            Unproven::NotRead => "not looked at in the time there is",
            Unproven::Submodule => "with a submodule, whose files its commit does not name",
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
    /// What came of one that broke off.
    Cut(String),
    /// One that was not read: it is over the bound.
    TooLarge,
    /// None was read, since there was no room left beside the others. Whether it was asked for is not known.
    NoRoom,
    /// It has none, or refuses to say.
    None,
    /// It asks who is asking, and nobody says so here. A host of git answers this of a repository that is private and of one that is not there, so it says
    /// nothing of any version; of a registry it is as [`Answer::None`].
    WhoAsks,
    /// It was asked, and none came.
    Unreachable,
    /// It was not asked in the time there is.
    OutOfTime,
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

/// Whether `host` signs what it has: only then a word of it counts by its signature, wherever it is from.
fn signs(host: &dyn Host) -> bool {
    !host.keys().is_empty()
}

/// The hash that the archive of `package` has by what `host` says now. Of a host that signs nothing its word is enough.
fn hash_now(host: &dyn Host, package: &Package, word: Option<&Word>) -> Result<Hash, Unproven> {
    match word {
        Some(word) if signs(host) => signed_hash(host, package, word),
        Some(word) => word.reference.clone().map_err(|_| Unproven::NoArchive),
        None if signs(host) => Err(Unproven::NoSignature),
        None => Err(Unproven::NoVersion),
    }
}

/// What is known of each of `packages`. Without a `network` no host is asked. One is
/// asked only about the packages of its own manager, for the signatures that hold by one of its keys, or for what it has when it signs nothing, and
/// for the archives that the cache does not have. An address is asked once, however many of the packages it is about, and nothing it
/// gives is kept or run. Nothing at all is asked about one that says so ([`Asked::may_ask`]); what is known of the same package from another folder is held against it when its address is its host's too ([`Asked::at_host`]).
pub(crate) fn prove(
    packages: &[Asked],
    managers: &Managers,
    network: Option<Network>,
    stop: Stop,
) -> Vec<Proof> {
    let end = Instant::now() + READING;
    // What a cache is asked before its repositories are read for the commits themselves.
    let first = Repos::until(end);
    let mut hashes: BTreeMap<_, Result<Hash, Unproven>> = BTreeMap::new();
    let mut names: Vec<&Asked> = packages.iter().collect();
    names.sort_by_key(|one| one.key());
    names.dedup_by_key(|one| one.key());
    // Whether the cache was looked at, and the hash that is signed there or why the signature is none. A word that nobody signed says nothing.
    let from_cache = each(&names, |one| {
        let Ok((manager, host)) = host_of(managers, one) else {
            return (true, None);
        };
        // Whatever a cache has of it, nothing says that it is the host's.
        if !signs(host) {
            return (true, None);
        }
        if Instant::now() >= end || stop() {
            return (false, None);
        }
        let word = host.cached_word(&manager.files(&first), &one.package);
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
            let (manager, host) = host_of(managers, one)?;
            let url = host.word_at(&manager.files(&first), &one.package).url();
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
    // The last that is asked has come by then. One answer can be read for each of many versions.
    let reading = asking + 2 * ASKING;
    let mut withdrawn = BTreeSet::new();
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
        // Each address once, with the packages it is about.
        let mut urls: Vec<Url> = Vec::new();
        let mut about: Vec<Vec<(&Asked, &dyn Host)>> = Vec::new();
        let mut places = HashMap::new();
        for (one, host, url) in open {
            let place = *places.entry(url.as_str()).or_insert(urls.len());
            if place == urls.len() {
                urls.push(url.clone());
                about.push(Vec::new());
            }
            about[place].push((*one, *host));
        }
        let is_signed = open.iter().any(|(_, host, _)| signs(*host));
        let ask = |urls: &[Url]| -> Vec<Answer> {
            let answers = (network.ask)(urls).into_iter();
            // What came of an answer cannot show what is not in it, where no signature is over what is.
            let whole = answers.map(|answer| match answer {
                Answer::Cut(_) if !is_signed => Answer::Unreachable,
                answer => answer,
            });
            whole.collect()
        };
        let mut answers = ask(&urls);
        // Once more for the few whose connection broke, or that there was no time for; when it is most of them, there is no network.
        let is_lost = |answer: &Answer| matches!(answer, Answer::Unreachable | Answer::OutOfTime);
        let lost: Vec<_> = (0..answers.len())
            .filter(|n| is_lost(&answers[*n]))
            .collect();
        if !lost.is_empty() && lost.len() <= urls.len() / 4 {
            let again: Vec<_> = lost.iter().map(|n| urls[*n].clone()).collect();
            for (n, answer) in lost.into_iter().zip(ask(&again)) {
                answers[n] = answer;
            }
        }
        for (about, answer) in about.into_iter().zip(answers) {
            for (one, host) in about {
                let hash = match &answer {
                    Answer::Unreachable => Err(Unproven::Unreachable),
                    Answer::OutOfTime => Err(Unproven::OutOfTime),
                    Answer::TooLarge => Err(Unproven::TooLarge),
                    Answer::NoRoom => Err(Unproven::NoRoom),
                    Answer::WhoAsks if names_commits(managers, one) => Err(Unproven::Unreachable),
                    Answer::None | Answer::WhoAsks => hash_now(host, &one.package, None),
                    Answer::Text(_) | Answer::Cut(_) if Instant::now() >= reading || stop() => {
                        Err(Unproven::NotRead)
                    }
                    Answer::Text(text) | Answer::Cut(text) => {
                        let word = host.word(&one.package, text);
                        if word.as_ref().is_some_and(|word| word.withdrawn) {
                            withdrawn.insert(one.key());
                        }
                        hash_now(host, &one.package, word.as_ref())
                    }
                };
                hashes.insert(one.key(), hash);
            }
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
    let repos = Repos::until(end);
    let fetch = network.map(|network| network.fetch);
    // The content of an archive, once for each: the same package is often installed in many places.
    let cached = |manager: &Manager, host: &dyn Host, package: &Package, hash: &Hash| {
        let files = manager.files(&repos);
        let at = host.cached_archive(&files, package, hash)?;
        let file = files.cached(&at, MAX_ARCHIVE)?;
        Published::read(manager.adapter(), file, hash, &late)
    };
    let of_commit = |manager: &Manager, host: &dyn Host, package: &Package, hash: &Hash| {
        let Hash::Commit(name) = hash else {
            return Err(NoCommit::NoSuchCommit);
        };
        let files = manager.files(&repos);
        let at = host.cached_archive(&files, package, hash);
        OfCommit::read(&files, &at.ok_or(NoCommit::NoRepository)?, *name, &late)
    };
    let archives = each(&names, |one| {
        // The hash that is signed, or that a host with no keys has.
        let wanted = hashes.get(&one.key()).copied();
        let wanted = wanted.unwrap_or(Err(Unproven::Unreachable))?;
        if late() {
            return Err(Unproven::NotRead);
        }
        let (manager, host) = host_of(managers, one)?;
        // The one the cache was given under the address of this version, when it is another.
        let given = host.cached_as(&manager.files(&repos), &one.package);
        let other = given.filter(|given| *given != wanted);
        if matches!(wanted, Hash::Commit(_)) {
            let now = match of_commit(manager, host, &one.package, &wanted) {
                // It can be there, and be what the package is.
                Err(NoCommit::OutOfTime) => return Err(Unproven::NotRead),
                now => now.ok(),
            };
            let other = other.and_then(|other| of_commit(manager, host, &one.package, &other).ok());
            let contents = now.as_ref().and_then(OfCommit::contents);
            // One that the host names is another than that, whatever is in it; but where it has a submodule, a package can be as both.
            let is_open = now.as_ref().filter(|_| contents.is_none());
            let other = other.filter(|other| !is_open.is_some_and(|now| now.can_be(other)));
            let why = match is_open {
                Some(_) => Unproven::Submodule,
                None => Unproven::NoArchive,
            };
            let other = other.and_then(|other| other.contents());
            return Ok(Known {
                contents,
                why,
                other,
                whole: None,
                given: None,
            });
        }
        let other =
            other.and_then(|other| Some(cached(manager, host, &one.package, &other)?.contents()));
        let fetched = || {
            let fetch = fetch.filter(|_| one.may_ask && !late())?;
            let archive = fetch(&host.archive_at(&one.package).url()?)?;
            Published::read(manager.adapter(), archive, &wanted, &late)
        };
        // Once more, since a connection can break.
        let found = cached(manager, host, &one.package, &wanted)
            .or_else(fetched)
            .or_else(fetched);
        // Kept only of the few that take a file of another, and of these.
        let swap = manager.adapter().swap();
        let is_own = swap.is_some_and(|swap| one.package.name == swap.name);
        let from = swap.filter(|swap| !is_own && one.package.name.starts_with(swap.from));
        let given = from.and_then(|swap| found.as_ref()?.to_give(swap));
        Ok(Known {
            contents: found.as_ref().map(Published::contents),
            why: Unproven::NoArchive,
            other,
            whole: found.filter(|_| is_own),
            given,
        })
    });
    let archives: BTreeMap<_, _> = names.iter().map(|one| one.key()).zip(archives).collect();
    let own = |n: usize| &archives[&packages[n].key()];
    // What was found out with leave, for another folder, of a package whose archive is not known here.
    let lent = |n: usize| {
        let one = &packages[n];
        let is_known = own(n).as_ref().is_ok_and(|one| one.contents.is_some());
        let is_open = one.at_host && !one.may_ask && !is_known;
        let of_other = || archives.get(&one.key_as(true));
        is_open.then(of_other).flatten().filter(|of| of.is_ok())
    };
    let of = |n: usize| lent(n).unwrap_or_else(|| own(n));
    let is_signed = |n: usize| host_of(managers, &packages[n]).is_ok_and(|(_, host)| signs(host));
    let judge = |n: usize, known: &Result<Known, Unproven>| {
        let is_it = |ids: &Option<Vec<Id>>| {
            ids.as_ref()
                .is_some_and(|ids| ids.contains(&packages[n].id))
        };
        match known {
            Err(why) => Proved::Unproven(*why),
            Ok(one) if is_it(&one.contents) => match is_signed(n) {
                true => Proved::Signed,
                false => Proved::Published,
            },
            Ok(one) if is_it(&one.other) => Proved::OtherInCache,
            Ok(one) if one.contents.is_some() => Proved::Other,
            Ok(_) if late() => Proved::Unproven(Unproven::NotRead),
            Ok(one) => Proved::Unproven(one.why),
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
            let is_whole =
                |m: &usize| gives(m) && matches!(proofs[*m], Proved::Signed | Proved::Published);
            let givers = (0..packages.len()).filter(is_whole);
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
                | Unproven::NoVersion
                | Unproven::BadSignature
                | Unproven::Unasked
                | Unproven::NoHost,
            ) => None,
            // What its host has of this one is known, whatever is not known of the other.
            Proved::Unproven(why) if why.leaves_lockfile() => Some(Unproven::NoGiver),
            Proved::Unproven(why) => Some(why),
            _ => None,
        };
        proofs[n] = match all.iter().find(|(_, ids)| ids.contains(&one.id)) {
            Some((m, _)) if is_signed(n) => Proved::SignedWith(*m),
            Some((m, _)) => Proved::PublishedWith(*m),
            // Of one that could have given it nothing is known, and so nothing of this.
            None => (0..packages.len())
                .filter(gives)
                .find_map(unproven)
                .map_or(Proved::Other, Proved::Unproven),
        };
    }
    // It speaks against this one, and lends it no step: nobody was asked about this folder.
    for (n, proof) in proofs.iter_mut().enumerate() {
        let is_good = matches!(
            proof,
            Proved::Signed | Proved::SignedWith(_) | Proved::Published | Proved::PublishedWith(_)
        );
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
    let or_cached = |(one, proof): (&Asked, Proved)| match proof {
        Proved::Unproven(why) if why.leaves_lockfile() => {
            Proved::Unproven(*cached.get(&one.key()).unwrap_or(&why))
        }
        proof => proof,
    };
    let proofs = proofs.map(or_cached);
    let proof = |(n, is): (usize, Proved)| {
        let is_against = matches!(is, Proved::Other | Proved::OtherInCache);
        // Where it was asked for another folder, it is told with what speaks against this one.
        let of_other =
            || is_against && lent(n).is_some() && withdrawn.contains(&packages[n].key_as(true));
        Proof {
            is,
            is_withdrawn: withdrawn.contains(&packages[n].key()) || of_other(),
        }
    };
    proofs.enumerate().map(proof).collect()
}

/// Whether the packages of its manager are folders of commits.
fn names_commits(managers: &Managers, one: &Asked) -> bool {
    let manager = managers.get(one.manager);
    manager.is_some_and(|manager| manager.adapter().locks_commits())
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
    /// The hashes the content of the one its host has can have; `None` when it could not be had.
    contents: Option<Vec<Id>>,
    /// Why they are not known, where they are not.
    why: Unproven,
    /// Those of the one the cache has in its place.
    other: Option<Vec<Id>>,
    /// The archive, of the package that takes a file of another.
    whole: Option<Published>,
    /// The file, of one it can take it from.
    given: Option<Given>,
}

/// What `of` gives for each of `items`, in their order, over a few threads.
fn each<T: Sync, R: Send>(items: &[T], of: impl Fn(&T) -> R + Sync) -> Vec<R> {
    each_over(MAX_THREADS, items, of)
}

/// [`each`], over at most so many `threads`.
fn each_over<T: Sync, R: Send>(threads: usize, items: &[T], of: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let next = AtomicUsize::new(0);
    let done = Mutex::new(Vec::with_capacity(items.len()));
    std::thread::scope(|scope| {
        for _ in 0..threads.min(items.len()) {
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
    let run = |urls: &[Url], end, room: &Room| run_curl(&config(urls), end, stop, room);
    ask_all(urls, Instant::now() + ASKING, stop, &run)
}

/// Asks for some addresses in turn until a time: the answers of the first of them, and whether it went on to the next one after these. `None` when nothing could
/// be started.
type Run<'a> = &'a (dyn Fn(&[Url], Instant, &Room) -> Option<(Vec<Answer>, bool)> + Sync);

/// Asks for each of `urls` until `end`, over a few `run`s at once. None has the addresses of two hosts, so one that is slow takes no other's time while there are
/// not more parts than [`MAX_RUNS`].
fn ask_all(urls: &[Url], end: Instant, stop: Stop, run: Run) -> Vec<Answer> {
    let host = |url: &Url| url.as_str().split('/').nth(2).map(str::to_owned);
    let size = urls.len().div_ceil(MAX_THREADS).max(1);
    let hosts = urls.chunk_by(|a, b| host(a) == host(b));
    let parts: Vec<_> = hosts.flat_map(|of_one| of_one.chunks(size)).collect();
    let room = Room::new(MAX_HELD);
    each_over(MAX_RUNS, &parts, |part| {
        ask_some(part, end, stop, &room, run)
    })
    .into_iter()
    .flatten()
    .collect()
}

/// Asks for each of `urls` in turn, a few with each `run`, until `end`. One that outlives this process ends at its first
/// address without an answer. The bytes of all answers are taken off `room`, and nothing more is asked when there was not enough.
fn ask_some(urls: &[Url], end: Instant, stop: Stop, room: &Room, run: Run) -> Vec<Answer> {
    let mut answers = Vec::with_capacity(urls.len());
    while answers.len() < urls.len() && !room.is_over() && Instant::now() < end && !stop() {
        let next = &urls[answers.len()..];
        let next = &next[..next.len().min(MAX_AT_ONCE)];
        let (got, went_on) = run(next, end, room).unwrap_or_default();
        // The one it stopped at was asked, and is passed over.
        let is_cut = got.len() < next.len() && went_on && Instant::now() >= end;
        let is_passed = got.is_empty() || is_cut;
        answers.extend(got.into_iter().take(next.len()));
        if is_passed {
            answers.push(room.or(Answer::Unreachable));
        }
    }
    answers.resize_with(urls.len(), || room.or(Answer::OutOfTime));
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

/// The bytes that may still be read of answers.
struct Room {
    left: AtomicU64,
    /// Whether there was none left for one that came: nothing more is read or asked then.
    is_over: AtomicBool,
}

impl Room {
    fn new(most: u64) -> Room {
        Room {
            left: AtomicU64::new(most),
            is_over: AtomicBool::new(false),
        }
    }

    fn is_over(&self) -> bool {
        self.is_over.load(Ordering::Relaxed)
    }

    /// What is said of an address of which nothing was read: `why`, unless there was no room.
    fn or(&self, why: Answer) -> Answer {
        match self.is_over() {
            true => Answer::NoRoom,
            false => why,
        }
    }
}

/// All that `out` gives, while there is `room`, which others read by too.
fn read_some(mut out: impl Read, room: &Room) -> Vec<u8> {
    let left = &room.left;
    const STEP: u64 = 64 << 10;
    let mut text = Vec::new();
    loop {
        let take = |left: u64| Some(left.saturating_sub(STEP));
        let had = left.fetch_update(Ordering::Relaxed, Ordering::Relaxed, take);
        let most = had.unwrap_or_default().min(STEP);
        if most == 0 {
            // Others can give some back, and what was not read here stays unread.
            room.is_over.store(true, Ordering::Relaxed);
            return text;
        }
        let before = text.len();
        let _ = out.by_ref().take(most).read_to_end(&mut text);
        let got = (text.len() - before) as u64;
        left.fetch_add(most - got, Ordering::Relaxed);
        if got < most {
            return text;
        }
    }
}

/// What the lines begin with that one run of `curl` writes between answers: another each time, since no host may know it. `None` when the system
/// gives no random bytes, and then nothing is asked.
fn mark() -> Option<String> {
    let mut random = [0; 16];
    let mut from = std::fs::File::open("/dev/urandom").ok()?;
    from.read_exact(&mut random).ok()?;
    Some(random.iter().map(|b| format!("{b:02x}")).collect())
}

/// What `curl` is told to write after each answer: a line with its status, 000 for none, and with what became of the transfer, 0 when it is whole.
fn between(mark: &str) -> String {
    format!("\n{mark} %{{http_code}} %{{exitcode}}\n")
}

/// A [`Run`] over the addresses of `config`, which ends when it is to `stop` too.
fn run_curl(config: &str, end: Instant, stop: Stop, room: &Room) -> Option<(Vec<Answer>, bool)> {
    let mark = mark()?;
    let most = MAX_RECORD.to_string();
    let between = between(&mark);
    let args = [
        "--max-time",
        "20",
        "--max-filesize",
        &most,
        "--write-out",
        &between,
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
        text = read_some(out, room);
        ended.store(true, Ordering::Relaxed);
    });
    Some(answers(&text, &mark))
}

/// The answers in what `curl` wrote, in the order asked, and whether it went on after the last of them: it ends by itself at one that fails. Only a whole line
/// that starts with `mark` ends one.
fn answers(text: &[u8], mark: &str) -> (Vec<Answer>, bool) {
    let (mut start, mut at) = (0, 0);
    let mut goes_on = true;
    let mut out = Vec::new();
    for line in text.split_inclusive(|b| *b == b'\n') {
        let before = at;
        at += line.len();
        let Some(said) = line
            .strip_prefix(mark.as_bytes())
            .and_then(|line| line.strip_suffix(b"\n"))
        else {
            continue;
        };
        // The end of the line before the mark is not the host's.
        let body = &text[start..before];
        let body = body.strip_suffix(b"\n").unwrap_or(body);
        start = at;
        let said = String::from_utf8_lossy(said);
        let (status, exit) = said.trim().split_once(' ').unwrap_or_default();
        goes_on = exit == "0";
        out.push(match status {
            // By `curl` itself, or by one that does not look at what comes.
            "200" if exit == TOO_LARGE || body.len() as u64 > MAX_RECORD => Answer::TooLarge,
            "200" if exit == "0" => Answer::Text(plain_text(body)),
            "200" => Answer::Cut(plain_text(body)),
            // Private and withdrawn versions are said not to be there. A refusal is an answer too, but for the two that ask to come again.
            "408" | "429" => Answer::Unreachable,
            "401" => Answer::WhoAsks,
            _ if status.starts_with('4') => Answer::None,
            _ => Answer::Unreachable,
        });
    }
    (out, goes_on)
}

/// `bytes` as a text that is as long as they are, since an answer can say how long its parts are: each byte that is of no UTF-8 is a question mark.
fn plain_text(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len());
    for chunk in bytes.utf8_chunks() {
        text.push_str(chunk.valid());
        text.extend(chunk.invalid().iter().map(|_| '?'));
    }
    text
}

#[cfg(test)]
pub(crate) mod tests;
