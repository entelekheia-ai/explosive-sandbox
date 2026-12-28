// SPDX-License-Identifier: Apache-2.0
//! `Package.resolved`, and what SwiftPM knows of its own folder, `workspace-state.json`. The project writes both, so of each no more is held than what is needed:
//! a value that is no pin is let go as it is read.

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::marker::PhantomData;

use serde::de::value::MapAccessDeserializer;
use serde::de::{MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer};

use super::host::Repository;
use crate::packages::cargo::is_version;
use crate::repo::id_of;
use crate::stage::tree::{Id, split};

/// The kind of a package that is a clone of an address.
const REMOTE: &str = "remoteSourceControl";

/// A package that the lockfile has at an address, with its commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Pin {
    /// The host and the path of the address, without `.git`.
    pub name: String,
    pub address: String,
    pub commit: Id,
    pub version: Option<String>,
    pub branch: Option<String>,
}

/// The pins of a lockfile, by the last step of their address in lowercase: a disk can take two folders that differ by case for one, and SwiftPM takes no lockfile
/// with two such. `None` where there are two, or one that names no package.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Pins(HashMap<String, Option<Pin>>);

impl Pins {
    /// Of a lockfile of the version 1, 2 or 3. `None` for any other, and for one that SwiftPM would not read.
    pub(super) fn read(text: &str) -> Option<Pins> {
        #[derive(Deserialize)]
        struct File {
            version: u64,
            pins: Option<Kept<Latest>>,
            object: Option<Map<Object>>,
        }
        #[derive(Deserialize)]
        struct Object {
            pins: Kept<First>,
        }
        let Map(file) = serde_json::from_str::<Map<File>>(text).ok()?;
        match file.version {
            1 => Some(file.object?.0.pins.0),
            2 | 3 => Some(file.pins?.0),
            _ => None,
        }
    }

    /// The package whose clone is in the folder with this name, by the letter.
    pub(super) fn get(&self, folder: &str) -> Option<&Pin> {
        let pin = self.0.get(&folder.to_lowercase())?.as_ref()?;
        (split(&pin.name).1 == folder).then_some(pin)
    }

    /// Whether there is any pin for the folder with this name, one that names no package too.
    pub(super) fn has(&self, folder: &str) -> bool {
        self.0.contains_key(&folder.to_lowercase())
    }

    fn add(&mut self, address: &str, pin: Option<Pin>) {
        let last = address.strip_suffix('/').unwrap_or(address);
        // `git@host:name` has no slash.
        let last = last.rsplit(['/', ':']).next().unwrap_or(last);
        let base = last.strip_suffix(".git").unwrap_or(last).to_lowercase();
        match self.0.entry(base) {
            Entry::Vacant(free) => drop(free.insert(pin)),
            Entry::Occupied(mut taken) => drop(taken.insert(None)),
        }
    }
}

/// A pin as one of the versions writes it.
trait Written {
    fn add_to(self, pins: &mut Pins);
}

/// Of the versions 2 and 3.
#[derive(Deserialize)]
struct Latest {
    identity: String,
    kind: String,
    location: String,
    state: Map<State>,
}

/// Of the version 1.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct First {
    #[serde(rename = "repositoryURL")]
    repository_url: String,
    state: Map<State>,
}

#[derive(Deserialize)]
struct State {
    revision: Option<String>,
    branch: Option<String>,
    version: Option<String>,
}

impl Written for Latest {
    fn add_to(self, pins: &mut Pins) {
        let pin = pin_of(&self.location, &self.state.0).filter(|pin| {
            self.kind == REMOTE && self.identity.eq_ignore_ascii_case(split(&pin.name).1)
        });
        pins.add(&self.location, pin);
    }
}

impl Written for First {
    fn add_to(self, pins: &mut Pins) {
        pins.add(
            &self.repository_url,
            pin_of(&self.repository_url, &self.state.0),
        );
    }
}

fn pin_of(address: &str, state: &State) -> Option<Pin> {
    let is_known = match (&state.version, &state.branch) {
        (Some(version), None) => is_version(version),
        (None, _) => true,
        (Some(_), Some(_)) => false,
    };
    is_known.then_some(())?;
    Some(Pin {
        name: Repository::at(address)?.name.to_owned(),
        address: address.to_owned(),
        commit: id_of(state.revision.as_deref()?)?,
        version: state.version.clone(),
        branch: state.branch.clone(),
    })
}

/// What JSON has as an object. By itself a struct can be read of a list too, its fields by their place, and SwiftPM writes and reads none so.
struct Map<T>(T);

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Map<T> {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Map<T>, D::Error> {
        struct Fields<T>(PhantomData<T>);
        impl<'de, T: Deserialize<'de>> Visitor<'de> for Fields<T> {
            type Value = T;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("an object")
            }
            fn visit_map<A: MapAccess<'de>>(self, all: A) -> Result<T, A::Error> {
                T::deserialize(MapAccessDeserializer::new(all))
            }
        }
        from.deserialize_map(Fields(PhantomData)).map(Map)
    }
}

/// The pins of a list, whose elements are let go one by one.
struct Kept<T>(Pins, PhantomData<T>);

impl<'de, T: Written + Deserialize<'de>> Deserialize<'de> for Kept<T> {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Kept<T>, D::Error> {
        struct Each<T>(PhantomData<T>);
        impl<'de, T: Written + Deserialize<'de>> Visitor<'de> for Each<T> {
            type Value = Pins;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a list of pins")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut all: A) -> Result<Pins, A::Error> {
                let mut pins = Pins::default();
                while let Some(Map(one)) = all.next_element::<Map<T>>()? {
                    one.add_to(&mut pins);
                }
                Ok(pins)
            }
        }
        let pins = from.deserialize_seq(Each(PhantomData::<T>))?;
        Ok(Kept(pins, PhantomData))
    }
}

/// Whether `text`, what SwiftPM knows of its folder, says no more than `pins`: each package one of these, with the same address, commit and version or branch, in the
/// folder of that address, each once, and nothing edited, downloaded or compiled before. Each object is one, and no list of its values; every key is known, or it says more. The versions 5 to 7, which
/// differ only in what else than packages there can be.
pub(super) fn is_state(text: &str, pins: &Pins) -> bool {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct File {
        version: u64,
        object: Map<Object>,
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Object {
        dependencies: Vec<Map<Dependency>>,
        #[expect(dead_code, reason = "it is only there to be empty")]
        artifacts: [(); 0],
        #[serde(default, deserialize_with = "some")]
        prebuilts: Option<[(); 0]>,
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields, rename_all = "camelCase")]
    struct Dependency {
        /// What an edited package was made from; null for any other.
        #[expect(dead_code, reason = "it is only there to be null")]
        based_on: (),
        package_ref: Map<Reference>,
        state: Map<Checkout>,
        subpath: String,
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Reference {
        identity: String,
        kind: String,
        location: String,
        name: String,
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields, rename_all = "camelCase")]
    struct Checkout {
        name: String,
        checkout_state: Map<Commit>,
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Commit {
        revision: String,
        branch: Option<String>,
        version: Option<String>,
    }
    /// Where it is there, it is a list.
    fn some<'de, D: Deserializer<'de>>(from: D) -> Result<Option<[(); 0]>, D::Error> {
        Deserialize::deserialize(from).map(Some)
    }
    let Ok(Map(file)) = serde_json::from_str::<Map<File>>(text) else {
        return false;
    };
    let (version, Map(object)) = (file.version, file.object);
    let is_known = match version {
        5 | 6 => object.prebuilts.is_none(),
        7 => object.prebuilts.is_some(),
        _ => false,
    };
    let mut met = std::collections::HashSet::new();
    let is_pinned = |one: &Dependency| {
        let (package, state) = (&one.package_ref.0, &one.state.0);
        let commit = &state.checkout_state.0;
        let is_it = |pin: &Pin| {
            package.location == pin.address
                && id_of(&commit.revision) == Some(pin.commit)
                && (&commit.version, &commit.branch) == (&pin.version, &pin.branch)
        };
        let is_named = |name: &str| name.eq_ignore_ascii_case(&one.subpath);
        package.kind == REMOTE
            && state.name == "sourceControlCheckout"
            && is_named(&package.identity)
            && is_named(&package.name)
            && pins.get(&one.subpath).is_some_and(is_it)
    };
    is_known && { object.dependencies.iter() }
        .all(|Map(one)| is_pinned(one) && met.insert(&one.subpath[..]))
}
