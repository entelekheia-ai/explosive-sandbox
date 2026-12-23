// SPDX-License-Identifier: Apache-2.0
//! What pnpm writes: its lockfile, the scripts it makes of commands, and the settings that lead it, or npm, to another registry.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

use crate::packages::REGISTRY;

/// The lockfile. As npm's, the nearest one above a package's outermost `node_modules` speaks for it.
pub(crate) const LOCK: &str = "pnpm-lock.yaml";
/// The file of a workspace, which can name registries.
pub(crate) const WORKSPACE: &str = "pnpm-workspace.yaml";

/// The packages of the lockfile `text`, as `name@version`, that came from the registry pnpm goes to for their name: it writes no
/// address for these, whichever registry that is. `None` for a lockfile of another version than those read.
///
/// Only the form pnpm writes is read, line by line. What is read otherwise loses a package its proof, and gives none.
pub(crate) fn locked(text: &str) -> Option<HashSet<String>> {
    let version = text.lines().next()?.strip_prefix("lockfileVersion: ")?;
    if !matches!(version.trim_matches('\''), "9.0" | "6.0" | "6.1") {
        return None;
    }
    let mut found = HashSet::new();
    let mut key = None;
    for line in text.lines().skip_while(|line| *line != "packages:").skip(1) {
        if line.is_empty() {
            continue;
        }
        let Some(line) = line.strip_prefix("  ") else {
            break;
        };
        match line.strip_prefix("  ") {
            None => {
                let name = line.strip_suffix(':').map(|name| name.trim_matches('\''));
                // Version 6 starts it with a slash, and says after it what its peers are.
                let name = name.map(|name| name.strip_prefix('/').unwrap_or(name));
                key = name.and_then(|name| name.split('(').next());
            }
            Some(line) => {
                let hash = line
                    .strip_prefix("resolution: {integrity: sha512-")
                    .and_then(|rest| rest.strip_suffix('}'));
                let is_hash = |hash: &str| {
                    hash.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"+/=".contains(&b))
                };
                if let (Some(key), true) = (key, hash.is_some_and(is_hash)) {
                    found.insert(key.to_owned());
                }
            }
        }
    }
    Some(found)
}

/// The names of which a registry of the user's or the project's own speaks, by the settings of npm and pnpm. These could be
/// private, and are not to be told to the public one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Elsewhere {
    all: bool,
    scopes: HashSet<String>,
}

impl Elsewhere {
    pub(crate) fn has(&self, name: &str) -> bool {
        let scope = name.split_once('/').map(|(scope, _)| scope);
        self.all || scope.is_some_and(|scope| self.scopes.contains(&scope.to_ascii_lowercase()))
    }

    /// Takes in the setting `key`, a registry's or any other. Of a value only whether it is the public registry is looked at.
    fn set(&mut self, key: &str, value: &str) {
        let blank = |c: char| c.is_whitespace() || matches!(c, '\u{feff}' | '"' | '\'');
        let key = key
            .trim_matches(blank)
            .to_ascii_lowercase()
            .replace('_', "-");
        if value.trim_matches(blank).trim_end_matches('/') == REGISTRY {
            return;
        }
        match key.strip_suffix(":registry") {
            Some(scope) if scope.starts_with('@') => _ = self.scopes.insert(scope.to_owned()),
            Some(_) => self.all = true,
            None if key == "registry" => self.all = true,
            // Made of a variable or of an escape, it could be any.
            None => self.all |= key.contains(['$', '\\']),
        }
    }

    /// Takes in the text of a file in the form of `.npmrc`.
    pub(crate) fn npmrc(&mut self, text: &str) {
        for line in text.split(['\n', '\r']) {
            if let Some((key, value)) = line.split_once('=') {
                self.set(key, value);
            }
        }
    }

    /// Takes in a file of pnpm's in YAML: one that speaks of a registry at all is taken to speak of every name.
    pub(crate) fn yaml(&mut self, text: &str) {
        self.all |= text.to_ascii_lowercase().contains("registr");
    }

    /// Takes in that a file that could speak of registries was not read.
    pub(crate) fn unread(&mut self) {
        self.all = true;
    }

    /// The settings of this user and this process.
    pub(crate) fn of_user() -> Elsewhere {
        let home = std::env::home_dir().unwrap_or_default();
        let set = ["NPM_CONFIG_USERCONFIG", "npm_config_userconfig"];
        let own = set.iter().find_map(std::env::var_os).map(PathBuf::from);
        let config = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from);
        let pnpm = config.map_or(home.join("Library/Preferences/pnpm"), |dir| {
            dir.join("pnpm")
        });
        let ini = [
            own.unwrap_or(home.join(".npmrc")),
            pnpm.join("rc"),
            "/usr/local/etc/npmrc".into(),
            "/opt/homebrew/etc/npmrc".into(),
        ];
        Elsewhere::of(&ini, &pnpm.join("config.yaml"), std::env::vars_os())
    }

    fn of(
        ini: &[PathBuf],
        yaml: &Path,
        variables: impl Iterator<Item = (std::ffi::OsString, std::ffi::OsString)>,
    ) -> Elsewhere {
        let mut found = Elsewhere::default();
        let mut read = |path: &Path, take: fn(&mut Elsewhere, &str)| match std::fs::read(path) {
            Ok(text) => take(&mut found, &String::from_utf8_lossy(&text)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => found.unread(),
        };
        ini.iter().for_each(|path| read(path, Elsewhere::npmrc));
        read(yaml, Elsewhere::yaml);
        for (key, value) in variables {
            let key = key.to_string_lossy().to_ascii_lowercase();
            let name = key
                .strip_prefix("npm_config_")
                .or(key.strip_prefix("pnpm_config_"));
            if let Some(name) = name {
                found.set(name, &value.to_string_lossy());
            }
        }
        found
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
    let plain =
        |text: &str| !text.contains(['"', '$', '`', '\\']) && !text.contains(char::is_control);
    let mut roots = path.split(':').map(|folder| {
        let (root, _) = folder.split_once("/node_modules/.pnpm/")?;
        let is_one = folder.starts_with('/') && folder.ends_with("/node_modules");
        (is_one && !folder.split('/').any(|step| step == "..")).then_some(root)
    });
    let root = roots.next()??;
    if !plain(path) || !roots.all(|other| other == Some(root)) {
        return None;
    }
    let (_, target) = rest.split_once("\"$basedir/node\"  \"$basedir/")?;
    let (target, _) = target.split_once('"')?;
    let whole = format!(
        "if [ -x \"$basedir/node\" ]; then\n  exec \"$basedir/node\"  \"$basedir/{target}\" \"$@\"\nelse\n  exec node  \"$basedir/{target}\" \"$@\"\nfi\n"
    );
    (plain(target) && rest == whole).then_some(target)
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
pub(crate) type Locks = BTreeMap<String, HashSet<String>>;

#[cfg(test)]
mod tests;
