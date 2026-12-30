// SPDX-License-Identifier: Apache-2.0
//! What a project does so that an altered crate is not told, with all of it in its commit: then the run would be `verified`, every file being the
//! commit's. The commit's lockfile has the crate as it was published.

use super::*;
use crate::packages::tests::cargos::CACHE;

/// A folder that another registry has in cargo's cache.
const OTHERS: &str = "registry/cache/a.example-0123456789abcdef";
const FILE: &str = "zebra-1.0.0.crate";

/// An altered `zebra`.
struct Altered {
    world: World,
    good: Release,
    hash: String,
    at: String,
}

impl Altered {
    /// In the folder `base`.
    fn new(base: &str) -> Altered {
        // The made-up `crates` has every `vendor` for its own.
        let world = World::new(&[&Npms, &CARGOS]);
        let good = release(&CARGOS, named("zebra", "1.0.0"), "1");
        let hash = world.publish(&CARGOS, &good.package, &CARGOS.pack(&good));
        let at = join(base, "zebra");
        world.lock(&CARGOS, "Cargo.lock", &[(&at, &good.package, hash.clone())]);
        world.install(&CARGOS, &at, &good);
        world.write(&format!("{at}/lib/okapi"), &Body::File("evil".into()));
        Altered {
            world,
            good,
            hash,
            at,
        }
    }

    /// Writes the lockfile with its own entry, and with those of `more` before it.
    fn locks(&self, more: &str) {
        let own = CARGOS.locked(&[(&self.at, &self.good.package, self.hash.clone())]);
        let text = own.replacen("[[package]]", &format!("{more}[[package]]"), 1);
        self.world.write("Cargo.lock", &Body::File(text));
    }

    fn rename(&self, from: &str, to: &str) {
        let at = |name: &str| self.world.at(name);
        // By another name, since a disk that ignores case has the two for one.
        std::fs::rename(at(from), at("renamed")).unwrap();
        std::fs::rename(at("renamed"), at(to)).unwrap();
    }

    /// Has it at `vendor/{folder}`, with a manifest that cargo reads and that is not read here.
    fn disguise(&self, folder: &str) {
        self.rename(&self.at, &format!("vendor/{folder}"));
        let text = "[package]\nname = \"zebra\" # x\nversion = \"1.0.0\"\n";
        let path = format!("vendor/{folder}/Cargo.toml");
        self.world.write(&path, &Body::File(text.into()));
    }

    fn home(&self) -> PathBuf {
        self.world.rig.at("cargo")
    }

    /// The answer of a run with all of it in the commit.
    fn told(&self, offline: bool) -> Told {
        self.world.track(".");
        self.world.run(&[], offline)
    }
}

/// An entry of a lockfile, with what `rest` has.
fn entry(name: &str, version: &str, rest: &str) -> String {
    format!("[[package]]\nname = \"{name}\"\nversion = \"{version}\"\n{rest}\n")
}

fn from(source: &str, sum: &str) -> String {
    format!("source = \"registry+{source}\"\nchecksum = \"{sum}\"\n")
}

const INDEX: &str = "https://github.com/rust-lang/crates.io-index";

/// A crate `quagga` around the folder of crates, in `wrap/heron`, that the cache has an archive for by its name.
fn wrapped(source: &str) -> Altered {
    let one = Altered::new("wrap/heron/deps");
    let outer = release(&CARGOS, named("quagga", "2.0.0"), "1");
    let bytes = CARGOS.pack(&outer);
    one.world.publish(&CARGOS, &outer.package, &bytes);
    one.world.install(&CARGOS, "wrap/heron", &outer);
    one.locks(&entry("quagga", "2.0.0", &from(source, &"1".repeat(64))));
    one
}

type Make = fn() -> Altered;

/// Class: an altered crate that the commit's lockfile has, made one that nothing is known of, or none.
#[test]
fn an_altered_crate_that_the_lockfile_has_is_told_whatever_is_around_it() {
    let cases: &[(&str, Make)] = &[
        ("as it is", || Altered::new("vendor")),
        ("in a crate whose archive has another hash", || {
            wrapped(INDEX)
        }),
        ("in a crate of another registry", || {
            wrapped("https://a.example/index")
        }),
        ("a manifest that is not read", || {
            let one = Altered::new("vendor");
            one.disguise("zz");
            one
        }),
        ("and the folder of a crate that has no archive here", || {
            let one = Altered::new("vendor");
            one.disguise("quagga");
            one.locks(&entry("quagga", "2.0.0", &from(INDEX, &"1".repeat(64))));
            one
        }),
        ("and that of a crate of the project", || {
            let one = Altered::new("vendor");
            one.disguise("quagga");
            one.locks(&entry("quagga", "2.0.0", ""));
            one
        }),
        ("and another entry with the same hash", || {
            let one = Altered::new("vendor");
            one.disguise("zz");
            one.locks(&entry("aa", "1.0.0", &from(INDEX, &one.hash)));
            one
        }),
        ("a list in another case", || {
            let one = Altered::new("vendor");
            let to = "vendor/zebra/.Cargo-Checksum.json";
            one.rename("vendor/zebra/.cargo-checksum.json", to);
            one
        }),
        ("and a manifest in another case", || {
            let one = Altered::new("vendor");
            let to = "vendor/zebra/.CARGO-checksum.json";
            one.rename("vendor/zebra/.cargo-checksum.json", to);
            one.rename("vendor/zebra/Cargo.toml", "vendor/zebra/cargo.toml");
            one
        }),
        (
            "a list in another case, and nothing else that names it",
            || {
                let one = Altered::new("vendor");
                one.disguise("zz");
                one.rename(
                    "vendor/zz/.cargo-checksum.json",
                    "vendor/zz/.Cargo-Checksum.json",
                );
                one
            },
        ),
        (
            "the archive of the protocol of git, and another of its name",
            || {
                let one = Altered::new("vendor");
                let git = one
                    .home()
                    .join("registry/cache/github.com-1ecc6299db9ec823");
                std::fs::create_dir_all(&git).unwrap();
                std::fs::rename(one.home().join(CACHE).join(FILE), git.join(FILE)).unwrap();
                put(&one.world.rig, "cargo", &format!("{OTHERS}/{FILE}"), b"x");
                one
            },
        ),
        (
            "another of its name in a folder with crates.io's host",
            || {
                let one = Altered::new("vendor");
                let folder = "registry/cache/index.crates.io-0000000000000000";
                put(&one.world.rig, "cargo", &format!("{folder}/{FILE}"), b"x");
                one
            },
        ),
        (
            "a crate of a private registry, and crates.io's of its name",
            || {
                let one = Altered::new("vendor");
                let own = one.home().join(CACHE).join(FILE);
                let bytes = std::fs::read(&own).unwrap();
                put(&one.world.rig, "cargo", &format!("{OTHERS}/{FILE}"), &bytes);
                std::fs::write(own, b"another archive").unwrap();
                let text = std::fs::read_to_string(one.world.at("Cargo.lock")).unwrap();
                let text = text.replace(INDEX, "https://a.example/index");
                one.world.write("Cargo.lock", &Body::File(text));
                one
            },
        ),
        ("a crate of the project with its name and version", || {
            let one = Altered::new("vendor");
            one.locks(&entry("zebra", "1.0.0", ""));
            one
        }),
        ("and one from a repository", || {
            let one = Altered::new("vendor");
            let git = "source = \"git+https://a.example/zebra#1\"\n";
            let more = [entry("zebra", "1.0.0", ""), entry("zebra", "1.0.0", git)];
            one.locks(&more.concat());
            one
        }),
    ];
    let mut untold = Vec::new();
    for (what, make) in cases {
        for offline in [true, false] {
            let told = make().told(offline);
            let why = json!([{"why": "packages-altered", "manager": "cargo", "count": 1}]);
            if told.report["result"] != "differs" || told.report["reasons"] != why {
                untold.push(format!("{what}, {offline}: {}", told.report["summary"]));
            }
        }
    }
    assert!(untold.is_empty(), "{untold:#?}");
}

/// **Three limits**, each with the answer as it is. The commit itself makes the crate none that its lockfile governs as it is read here, and then it is files of
/// the commit like any other: the run is `verified` by those, as it says, though cargo would build the crate. `docs/reference/verify.md` names them.
#[test]
fn a_crate_that_the_commit_makes_none_of_its_lockfiles_is_files_of_the_commit() {
    let cases: [(&str, Make); 3] = [
        // Limit: the project's own folder is not taken for one of crates.
        ("right in the project's folder", || Altered::new("")),
        // Limit: the nearest lockfile governs. Cargo goes by the one beside the manifest of the workspace it builds.
        ("a nearer lockfile that names nothing", || {
            let one = Altered::new("sub/vendor");
            one.world
                .write("sub/Cargo.lock", &Body::File(String::new()));
            one
        }),
        // Limit: a lockfile in a form that cargo reads and does not write names nothing.
        ("a lockfile with CRLF", || {
            let one = Altered::new("vendor");
            let text = std::fs::read_to_string(one.world.at("Cargo.lock")).unwrap();
            let text = text.replace('\n', "\r\n");
            one.world.write("Cargo.lock", &Body::File(text));
            one
        }),
    ];
    for (what, make) in cases {
        for offline in [true, false] {
            let one = make();
            let told = one.told(offline);
            let summary = told.report["summary"].as_str().unwrap();
            assert_eq!(told.report["result"], "verified", "{what}\n{summary}");
            assert_eq!(told.report["vouched"], json!({}), "{what}");
            let first = "verified: every file is the commit's. ";
            assert!(summary.starts_with(first), "{what}\n{summary}");
            // It is so by the commit alone.
            one.world
                .write(&format!("{}/lib/okapi", one.at), &Body::File("more".into()));
            let told = one.world.run(&[], offline);
            assert_eq!(told.report["result"], "differs", "{what}");
        }
    }
}
