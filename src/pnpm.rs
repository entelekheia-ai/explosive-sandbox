// SPDX-License-Identifier: Apache-2.0
//! What pnpm writes: its lockfile, the scripts it makes of commands, and the registries it installed from.

use std::collections::{BTreeMap, HashSet};

use crate::packages::REGISTRY;

/// The lockfile. As npm's, the nearest one above a package's outermost `node_modules` speaks for it.
pub(crate) const LOCK: &str = "pnpm-lock.yaml";
/// What pnpm keeps of an installation, in the `node_modules` it is in.
pub(crate) const MODULES_FILE: &str = ".modules.yaml";

/// What a lockfile says.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Lock {
    /// The packages, as `name@version`, that came from the registry pnpm goes to for their name: it writes no address for
    /// these, whichever registry that is.
    pub packages: HashSet<String>,
    /// The names a package is installed under that are not its own, each with the package.
    pub aliases: HashSet<(String, String)>,
}

/// Reads the lockfile `text`; `None` for one of another version than those known.
///
/// Only the form pnpm writes is read, line by line. What is read otherwise loses a package its proof, and gives none.
pub(crate) fn locked(text: &str) -> Option<Lock> {
    let version = text.lines().next()?.strip_prefix("lockfileVersion: ")?;
    if !matches!(plain(version), "9.0" | "6.0" | "6.1") {
        return None;
    }
    let mut lock = Lock::default();
    let (mut section, mut of) = ("", "");
    for line in text.lines().filter(|line| !line.is_empty()) {
        let inner = line.trim_start();
        let Some((key, value)) = inner
            .split_once(": ")
            .or(inner.strip_suffix(':').map(|k| (k, "")))
        else {
            continue;
        };
        let (key, value) = (plain(key), plain(value));
        if inner.len() == line.len() {
            section = key;
        } else if value.is_empty() {
            of = key;
        } else if section == "packages" {
            let hash = value.strip_prefix("{integrity: sha512-");
            let hash = hash.and_then(|rest| rest.strip_suffix('}'));
            let is_hash = |b: u8| b.is_ascii_alphanumeric() || b"+/=".contains(&b);
            if key == "resolution" && hash.is_some_and(|hash| hash.bytes().all(is_hash)) {
                lock.packages.insert(package(of).to_owned());
            }
        } else {
            // Another package than one of the name has the name before the version.
            let to = package(value);
            if key != "specifier" && to.rfind('@').is_some_and(|at| at > 0) {
                let name = if key == "version" { of } else { key };
                lock.aliases.insert((name.to_owned(), to.to_owned()));
            }
        }
    }
    Some(lock)
}

/// A word without the quotes it can have.
fn plain(word: &str) -> &str {
    word.trim().trim_matches(['\'', '"'])
}

/// A package without what the lockfile says of its peers. Version 6 starts it with a slash.
fn package(text: &str) -> &str {
    let text = text.strip_prefix('/').unwrap_or(text);
    text.split('(').next().unwrap_or(text)
}

/// The registries pnpm installed from.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Registries {
    /// Whether the one for each scope is the public one, the one for all other names under `default`.
    public: BTreeMap<String, bool>,
}

impl Registries {
    /// Reads what pnpm keeps of an installation. One that says nothing of a registry speaks for no name.
    pub(crate) fn read(text: &str) -> Registries {
        let mut public = BTreeMap::new();
        let depth = |line: &str| line.len() - line.trim_start().len();
        let is_start = |line: &&str| {
            matches!(
                line.trim().trim_end_matches('{').trim(),
                "registries:" | "\"registries\":"
            )
        };
        let mut lines = text.lines().skip_while(|line| !is_start(line));
        let start = lines.next().map_or(0, depth);
        for line in lines.take_while(|line| depth(line) > start) {
            if let Some((scope, address)) = line.split_once(": ") {
                let address = plain(address.trim().trim_end_matches(','));
                let is_public = address.trim_end_matches('/') == REGISTRY;
                public.insert(plain(scope).to_ascii_lowercase(), is_public);
            }
        }
        Registries { public }
    }

    /// Whether the package `name` came from the public registry. Any other could be private, and is not to be told to it.
    pub(crate) fn has_public(&self, name: &str) -> bool {
        let scope = name
            .split_once('/')
            .map(|(scope, _)| scope.to_ascii_lowercase());
        let own = scope.and_then(|scope| self.public.get(&scope));
        *own.or_else(|| self.public.get("default")).unwrap_or(&false)
    }
}

/// What the script `text`, which pnpm makes for a command, runs, from the folder it is in; `None` for one that is not, to the last
/// character, as pnpm writes it. Its words are the project's: the folders where Node looks for more, all of them in one
/// `node_modules`, and the file it runs.
pub(crate) fn runs(text: &str) -> Option<&str> {
    let (start, rest) = text.split_once("if [ -z \"$NODE_PATH\" ]; then\n  export NODE_PATH=\"")?;
    if start != SHIM_START {
        return None;
    }
    let (path, rest) = rest.split_once("\"\nelse\n  export NODE_PATH=\"")?;
    let rest = rest
        .strip_prefix(path)?
        .strip_prefix(":$NODE_PATH\"\nfi\n")?;
    let is_plain =
        |text: &str| !text.contains(['"', '$', '`', '\\']) && !text.contains(char::is_control);
    let mut roots = path.split(':').map(|folder| {
        let (root, _) = folder.split_once("/node_modules/.pnpm/")?;
        let is_one = folder.starts_with('/') && folder.ends_with("/node_modules");
        (is_one && !folder.split('/').any(|step| step == "..")).then_some(root)
    });
    let root = roots.next()??;
    if !is_plain(path) || !roots.all(|other| other == Some(root)) {
        return None;
    }
    // One for a script of Node's, and one for a program, as `esbuild` has once it is installed.
    let (_, after) = rest
        .split_once("\"$basedir/node\"  \"$basedir/")
        .unwrap_or_default();
    let after = Some(after).filter(|after| !after.is_empty());
    let (target, _) = after
        .or_else(|| rest.strip_prefix("\"$basedir/"))?
        .split_once('"')?;
    let by_node = format!(
        "if [ -x \"$basedir/node\" ]; then\n  exec \"$basedir/node\"  \"$basedir/{target}\" \"$@\"\nelse\n  exec node  \"$basedir/{target}\" \"$@\"\nfi\n"
    );
    let by_itself = format!("\"$basedir/{target}\"   \"$@\"\nexit $?\n");
    (is_plain(target) && (rest == by_node || rest == by_itself)).then_some(target)
}

const SHIM_START: &str = r#"#!/bin/sh
basedir=$(dirname "$(echo "$0" | sed -e 's,\\,/,g')")

case `uname` in
    *CYGWIN*|*MINGW*|*MSYS*)
        if command -v cygpath > /dev/null 2>&1; then
            basedir=`cygpath -w "$basedir"`
        fi
    ;;
esac

"#;

/// The lockfiles of a stage, by their folder.
pub(crate) type Locks = BTreeMap<String, Lock>;

#[cfg(test)]
mod tests;
