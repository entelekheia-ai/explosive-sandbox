// SPDX-License-Identifier: Apache-2.0
//! Two package managers whose folders overlap. What hides the packages of one from the other is a package, never a folder that only holds some:
//! the project makes any folder one that does, by one file.

use super::*;
use crate::compose::decode;
use crate::packages::tests::crates::MARKED;
use crate::repo::id_of;
use crate::stage::tree::folder_of;

const SUMS: &str = ".crates-checksum.json";

/// The two, in both orders.
fn orders() -> [Vec<&'static dyn Tool>; 2] {
    [vec![&Npms, &MARKED], vec![&MARKED, &Npms]]
}

/// Installs `zebra` of `tool` at `at`, and has the lockfile at `lock` name it. Any lockfile there before is written over.
fn installed(world: &World, tool: &dyn Tool, at: &str, lock: &str, key: &str) -> Release {
    let one = release(tool, named("zebra", "1.0.0"), "1");
    let hash = world.publish(tool, &one.package, &tool.pack(&one));
    world.install(tool, at, &one);
    world.lock(tool, lock, &[(key, &one.package, hash)]);
    one
}

fn plant(world: &World, path: &str, tracked: bool) {
    world.write(path, &Body::File("{}".to_owned()));
    if tracked {
        world.track(path);
    }
}

fn count(told: &Told, manager: &str, standing: &str) -> u64 {
    let of = &told.line["data"]["packages"][manager][standing];
    of.as_u64().unwrap_or_default()
}

/// Class: an altered package hidden by one file that makes the folder above it one of another manager.
#[test]
fn a_folder_that_holds_packages_of_one_manager_hides_none_of_the_other() {
    for order in orders() {
        for plant_at in ["web/x", "web/node_modules/x"] {
            for tracked in [false, true] {
                let what = format!("{}, {plant_at}, {tracked}", order[0].name());
                let world = World::new(&order);
                let at = "web/node_modules/zebra";
                installed(
                    &world,
                    &Npms,
                    at,
                    "web/package-lock.json",
                    "node_modules/zebra",
                );
                plant(&world, &format!("{plant_at}/{SUMS}"), tracked);
                let told = world.run(&[], true);
                assert_eq!(count(&told, "npm", "intact"), 1, "{what}\n{}", told.line);
                assert_eq!(told.report["vouched"]["npm"]["locked"], 1, "{what}");
                world.write(&format!("{at}/lib/okapi"), &Body::File("evil".into()));
                let told = world.run(&[], true);
                assert_eq!(told.report["result"], "differs", "{what}\n{}", told.report);
                assert_eq!(count(&told, "npm", "altered"), 1, "{what}");
                let vouched = &told.report["vouched"]["npm"]["contradicted"];
                assert_eq!(vouched, 1, "{what}");
            }
        }
    }
}

/// Class: the same, by a file that makes the folder around the altered package a package itself. There is nothing to compare that one with, so it is a
/// claim, and a contradiction stands before it.
#[test]
fn a_package_claimed_around_an_altered_one_never_leaves_a_run_verified() {
    for order in orders() {
        // In the folder of the project, and in `node_modules` itself.
        for claimed in ["apps/web", "apps/web/node_modules"] {
            for mark in [SUMS, "Cargo.toml"] {
                for tracked in [false, true] {
                    let what = format!("{}, {claimed}, {mark}, {tracked}", order[0].name());
                    let world = World::new(&order);
                    let at = "apps/web/node_modules/zebra";
                    let lock = "apps/web/package-lock.json";
                    installed(&world, &Npms, at, lock, "node_modules/zebra");
                    if mark != SUMS {
                        let beside = split(claimed).0;
                        plant(&world, &format!("{beside}/x/{SUMS}"), true);
                    }
                    plant(&world, &format!("{claimed}/{mark}"), tracked);
                    world.write(&format!("{at}/lib/okapi"), &Body::File("evil".into()));
                    let told = world.run(&[], true);
                    assert_eq!(told.report["result"], "differs", "{what}\n{}", told.report);
                    assert_eq!(count(&told, "npm", "altered"), 1, "{what}\n{}", told.line);
                    // And when the commit has all of it.
                    world.track("apps");
                    let told = world.run(&[], true);
                    assert_eq!(told.report["result"], "differs", "{what}\n{}", told.report);
                    // Where nothing is altered the outer one has it, and nobody vouches for that.
                    world.write(&format!("{at}/lib/okapi"), &Body::File("1".into()));
                    let told = world.run(&[], true);
                    assert_eq!(count(&told, "npm", "intact"), 0, "{what}\n{}", told.line);
                    assert_ne!(told.report["result"], "verified", "{what}\n{}", told.report);
                }
            }
        }
    }
}

/// Packages of two managers in one folder are each its own manager's, with its step, and an altered one of either is told.
#[test]
fn packages_side_by_side_are_each_of_their_own_manager() {
    for order in orders() {
        let world = World::new(&order);
        let npms = "web/node_modules/zebra";
        installed(
            &world,
            &Npms,
            npms,
            "web/package-lock.json",
            "node_modules/zebra",
        );
        installed(&world, &MARKED, "web/zebra", "Crates.lock", "web/zebra");
        let told = world.run(&[], true);
        assert_eq!(told.report["result"], "verified", "{}", told.report);
        let vouched = json!({"npm": {"locked": 1}, "crates": {"locked": 1}});
        assert_eq!(told.report["vouched"], vouched);
        for (at, name) in [(npms, "npm"), ("web/zebra", "crates")] {
            let path = format!("{at}/lib/okapi");
            world.write(&path, &Body::File("evil".into()));
            let told = world.run(&[], true);
            assert_eq!(told.report["result"], "differs", "{name}");
            assert_eq!(count(&told, name, "altered"), 1, "{name}");
            let other = if name == "npm" { "crates" } else { "npm" };
            assert_eq!(count(&told, other, "intact"), 1, "{name}");
            world.write(&path, &Body::File("1".into()));
        }
    }
}

/// The members of a run, each with its path, its kind and its manager.
struct Listed {
    path: String,
    kind: String,
    manager: String,
    state: String,
}

fn listed(line: &Value) -> Vec<Listed> {
    let members = line["sets"]["over"].as_array().unwrap();
    let mut all = Vec::new();
    for member in members {
        let member = member.as_str().unwrap();
        let state = member.split("swh:1:").nth(1).unwrap_or_default();
        let state = state.get(4..44).unwrap_or_default().to_owned();
        let of = |rest: &str, key: &str| {
            let mut all = rest.split(';').filter_map(|one| one.strip_prefix(key));
            all.next().unwrap_or_default().to_owned()
        };
        let (path, kind, manager) = match member.split_once('#') {
            Some((_, rest)) => {
                let path = decode(rest.split(';').next().unwrap()).unwrap();
                let path = String::from_utf8(path).unwrap();
                (path, of(rest, "kind="), of(rest, "manager="))
            }
            // One named as its host's has the path of its manifest.
            None => match member.strip_prefix("ref:pkg:") {
                Some(rest) => {
                    let manager = rest.split('/').next().unwrap().to_owned();
                    let file = String::from_utf8(decode(&of(rest, "corpus=")).unwrap()).unwrap();
                    (split(&file).0.to_owned(), "intact".to_owned(), manager)
                }
                None => continue,
            },
        };
        all.push(Listed {
            path,
            kind,
            manager,
            state,
        });
    }
    all
}

/// Fails unless each file below `web` is in what exactly one member says.
fn assert_covered(world: &World, found: &[Found], what: &str) {
    let line = std::fs::read_to_string(world.rig.at("data/journal/runs.jsonl")).unwrap();
    let line: Value = serde_json::from_str(line.lines().last().unwrap()).unwrap();
    let list = listed(&line);
    let is_below = |path: &str, above: &str| {
        path.strip_prefix(above)
            .is_some_and(|rest| rest.starts_with('/'))
    };
    let mut files = Vec::new();
    let mut open = vec![world.at("web")];
    while let Some(folder) = open.pop() {
        for one in std::fs::read_dir(&folder).into_iter().flatten() {
            let one = one.unwrap();
            match one.file_type().unwrap().is_dir() {
                true => open.push(one.path()),
                false => files.push(one.path()),
            }
        }
    }
    let root = world.at("");
    for file in &files {
        let file = file.strip_prefix(&root).unwrap().to_str().unwrap();
        let covers = |one: &&Listed| match &one.kind[..] {
            "dir" => is_below(file, &one.path),
            "links" => {
                let of = found.iter().find(|f| f.manager == one.manager).unwrap();
                of.placed.contains(file) && is_below(file, &one.path)
            }
            "intact" | "altered" | "claimed" | "unconfirmed" | "unasked" => {
                let of = found.iter().find(|f| f.manager == one.manager).unwrap();
                is_below(file, &one.path) && !of.is_nested(&file[one.path.len() + 1..])
            }
            _ => file == one.path,
        };
        let n = list.iter().filter(covers).count();
        let all: Vec<_> = list
            .iter()
            .map(|one| (&one.path, &one.kind, &one.manager))
            .collect();
        assert_eq!(n, 1, "{what}: {file} in {all:?}");
    }
    // What a member says of files beside packages is of those, and of all of them.
    for one in list.iter().filter(|one| one.kind == "links") {
        let of = found.iter().find(|f| f.manager == one.manager).unwrap();
        let own = of.placed.iter().filter(|path| is_below(path, &one.path));
        let own = own.map(|path| {
            let at = world.at(path);
            let meta = std::fs::symlink_metadata(&at).unwrap();
            let (kind, content) = match meta.is_symlink() {
                true => {
                    let to = std::fs::read_link(&at).unwrap();
                    (Kind::Link, to.to_str().unwrap().as_bytes().to_vec())
                }
                false => {
                    let exec = meta.permissions().mode() & 0o111 != 0;
                    (Kind::File { exec }, std::fs::read(&at).unwrap())
                }
            };
            let id = object("blob", &content).unwrap();
            (path[one.path.len() + 1..].to_owned(), kind, id)
        });
        let own = folder_of(own.collect::<Vec<_>>().into_iter()).unwrap();
        assert_eq!(Some(own), id_of(&one.state), "{what}: {}", one.path);
    }
}

/// What the engine finds in the project of `world`, with a run of it recorded.
fn found_in(world: &World) -> Vec<Found> {
    let none = BTreeMap::new();
    let stage = Held::create(&world.rig.at("w"), "f", Some(&world.at("")), &none, None).unwrap();
    let contents = stage.hash(&world.managers, &|| false);
    assert_eq!(contents.gap, None);
    world.start(&[], "");
    contents.packages.clone()
}

fn made(one: Made, rig: &Rig) -> (&'static dyn Adapter, Vec<Option<PathBuf>>) {
    (Box::leak(Box::new(one)), vec![Some(rig.at("cache"))])
}

/// Folders that cross: each package is of the manager that has it, wherever the folders of the other are.
#[test]
fn folders_of_two_managers_that_cross_keep_their_packages() {
    let paths = [
        "web/a/p/x",
        "web/a/b/q/x",
        "web/a/b/c/p/x",
        "web/a/b/c/x",
        "web/x",
    ];
    let one = || Made::new("one", &["web/a", "web/a/b/c"], &["web/a/p", "web/a/b/c/p"]);
    let two = || Made::new("two", &["web/a/b"], &["web/a/b/q"]);
    for is_first in [true, false] {
        let mut world = World::new(&[]);
        for path in paths {
            world.write(path, &Body::File(path.to_owned()));
        }
        let both = [made(one(), &world.rig), made(two(), &world.rig)];
        let [a, b] = both;
        world.managers = Managers::new(if is_first { [a, b] } else { [b, a] });
        let found = found_in(&world);
        let of = |name: &str| names(found.iter().find(|f| f.manager == name).unwrap());
        assert_eq!(of("one"), ["web/a/b/c/p", "web/a/p"]);
        assert_eq!(of("two"), ["web/a/b/q"]);
        assert_covered(&world, &found, "crossing");
    }
}

/// Class: a file beside the packages of two managers lost from the list, there twice, or said to be the other's.
#[test]
fn what_is_beside_the_packages_of_two_managers_is_told_once() {
    let paths = |all: &[&str]| all.iter().map(|one| (*one).to_owned()).collect::<Vec<_>>();
    let links = |all: &[&str]| -> Vec<PackageLinked> {
        let link = |path: &&str| PackageLinked {
            path: (*path).to_owned(),
            target: "x".to_owned(),
        };
        all.iter().map(link).collect()
    };
    let beside = |placed: &[&str], linked: &[&str], loose: &[&str]| -> Says<Beside> {
        let (placed, linked, loose) = (paths(placed), links(linked), paths(loose));
        Box::new(move || Beside {
            loose: loose.clone(),
            linked: linked.clone(),
            placed: placed.iter().cloned().collect(),
        })
    };
    // Both have the same folder, then one has a folder in that of the other.
    for tops in [["web", "web"], ["web", "web/in"], ["web/in", "web"]] {
        let mut world = World::new(&[]);
        for path in [
            "web/in/p/x",
            "web/in/q/x",
            "web/in/mine",
            "web/in/its",
            "web/in/ours",
            "web/in/more",
        ] {
            world.write(path, &Body::File(path.to_owned()));
        }
        world.write("web/in/link", &Body::Link("x".to_owned()));
        let one = Made {
            beside: beside(
                &["web/in/mine", "web/in/ours"],
                &["web/in/link"],
                &["web/in/more", "web/in/its"],
            ),
            ..Made::new("one", &tops[..1], &["web/in/p"])
        };
        let two = Made {
            beside: beside(
                &["web/in/its", "web/in/ours", "web/in/link"],
                &["web/in/link"],
                &["web/in/more", "web/in/mine", "web/in"],
            ),
            ..Made::new("two", &tops[1..], &["web/in/q"])
        };
        world.managers = Managers::new([made(one, &world.rig), made(two, &world.rig)]);
        let found = found_in(&world);
        let what = format!("{tops:?}");
        assert_eq!(
            [names(&found[0]), names(&found[1])],
            [["web/in/p"], ["web/in/q"]],
            "{what}"
        );
        let placed: HashSet<&str> = found[0].placed.iter().map(|path| &path[..]).collect();
        assert_eq!(
            placed,
            HashSet::from(["web/in/mine", "web/in/ours"]),
            "{what}"
        );
        assert_eq!(found[0].linked.len(), 1, "{what}");
        assert_eq!(found[0].loose, ["web/in/more", "web/in/its"], "{what}");
        // The first that has a word on a path has it, and a folder that holds packages is not loose.
        assert!(
            found[1].placed.is_empty() && found[1].linked.is_empty(),
            "{what}"
        );
        assert!(found[1].loose.is_empty(), "{what}: {:?}", found[1].loose);
        assert_covered(&world, &found, &what);
    }
    // Each has its own, in one folder: one member cannot be of two managers, and what is not in it is a file as any other.
    for tops in [["web", "web"], ["web", "web/in"]] {
        let mut world = World::new(&[]);
        for path in ["web/in/p/x", "web/in/q/x", "web/in/mine", "web/in/its"] {
            world.write(path, &Body::File(path.to_owned()));
        }
        let one = Made {
            beside: beside(&["web/in/mine"], &[], &[]),
            ..Made::new("one", &tops[..1], &["web/in/p"])
        };
        let two = Made {
            beside: beside(&["web/in/its"], &[], &[]),
            ..Made::new("two", &tops[1..], &["web/in/q"])
        };
        world.managers = Managers::new([made(one, &world.rig), made(two, &world.rig)]);
        let found = found_in(&world);
        assert_covered(&world, &found, &format!("own work, {tops:?}"));
    }
}

/// Numbers that look random and are the same each time.
struct Rolls(u64);

impl Rolls {
    fn below(&mut self, most: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % most as u64) as usize
    }
}

/// Writes a made-up project below `web`: packages of both managers in folders of either, some altered, some of them locked, and planted files.
fn grow(world: &World, rolls: &mut Rolls) {
    let one = |tool: &'static dyn Tool| {
        let one = release(tool, named("zebra", "1.0.0"), "1");
        let hash = world.publish(tool, &one.package, &tool.pack(&one));
        (tool, one, hash)
    };
    let kinds = [one(&Npms), one(&MARKED)];
    let steps = ["a", "b", "node_modules", ".x", "@s", "zebra", "quagga"];
    let mut folders = vec!["web".to_owned()];
    let mut locked: [Vec<String>; 2] = Default::default();
    for _ in 0..3 + rolls.below(9) {
        let mut at = folders[rolls.below(folders.len())].clone();
        for _ in 0..rolls.below(3) {
            at = format!("{at}/{}", steps[rolls.below(steps.len())]);
            folders.push(at.clone());
        }
        let which = rolls.below(2);
        let (tool, release, _) = &kinds[which];
        let folder = match which {
            0 => format!("{at}/node_modules/zebra"),
            _ => format!("{at}/zebra"),
        };
        match rolls.below(8) {
            0 => plant(world, &format!("{at}/{SUMS}"), false),
            1 => plant(world, &format!("{at}/Cargo.toml"), false),
            2 => plant(world, &format!("{at}/package.json"), false),
            3 => plant(world, &format!("{at}/index.js"), false),
            _ => {
                world.install(*tool, &folder, release);
                if rolls.below(2) == 0 {
                    world.write(&format!("{folder}/lib/okapi"), &Body::File("evil".into()));
                }
                folders.push(folder.clone());
                locked[which].push(folder);
            }
        }
    }
    for (all, (tool, one, hash)) in locked.iter().zip(&kinds) {
        let entries: Vec<_> = all
            .iter()
            .map(|at| (&at[..], &one.package, hash.clone()))
            .collect();
        if tool.name() == "npm" {
            world.write(tool.lock(), &Body::File(tool.locked(&entries)));
            continue;
        }
        for at in all {
            let folder = split(split(at).0).0;
            let path = join(folder, tool.lock());
            world.write(&path, &Body::File(tool.locked(&entries[..1])));
        }
    }
}

/// Made-up projects of two managers: each file has one member, and what one manager alone would call altered is so with both, or is in a package
/// of the other. `OVERLAP_TREES` says how many, and `OVERLAP_SEED` which.
#[test]
fn in_any_project_of_two_managers_each_file_is_told_once_and_no_altered_package_is_lost() {
    let from = |name: &str, or: u64| {
        let set = std::env::var(name).ok();
        set.map_or(or, |set| set.parse().unwrap())
    };
    let (mut altered, mut hidden) = (0, 0);
    for n in 0..from("OVERLAP_TREES", 15) {
        let seed = from("OVERLAP_SEED", 1) * 1_000_003 + n;
        let mut world = World::new(&orders()[(n % 2) as usize]);
        grow(
            &world,
            &mut Rolls(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1),
        );
        let what = format!("seed {seed}");
        let found = found_in(&world);
        assert_covered(&world, &found, &what);
        let is_altered = |found: &Found, at: &str| {
            let one = found.packages.get(at);
            one.is_some_and(|one| one.standing.is() == Compared::Altered)
        };
        let all: Vec<_> = found.iter().flat_map(|f| f.packages.keys()).collect();
        let once: HashSet<_> = all.iter().collect();
        assert_eq!(all.len(), once.len(), "{what}");
        // The commit has all there is, so that nothing but an altered package can be told.
        world.track("web");
        world.track(Npms.lock());
        let told = world.run(&[], true);
        let mut is_any = false;
        for tool in [&Npms as &'static dyn Tool, &MARKED] {
            let name = tool.name();
            let caches = vec![Some(world.rig.at(name))];
            world.managers = Managers::new([(tool.adapter(), caches)]);
            let alone = found_in(&world).remove(0);
            let own = found.iter().find(|f| f.manager == name).unwrap();
            let other = found.iter().find(|f| f.manager != name).unwrap();
            for at in alone.packages.keys().filter(|at| is_altered(&alone, at)) {
                altered += 1;
                is_any = true;
                if is_altered(own, at) {
                    continue;
                }
                hidden += 1;
                // One that was compared, and with these files, so that what is altered in it is so by its own archive.
                let around = up_from(at).any(|up| {
                    let rest = at.get(up.len() + 1..).unwrap_or_default();
                    let one = other.packages.get(up);
                    one.is_some_and(|one| one.is_compared()) && !other.is_nested(rest)
                });
                assert!(
                    around,
                    "{what}: {name}'s {at} is altered and nobody says so"
                );
            }
        }
        let is_told = told.report["result"] == "differs";
        assert_eq!(is_told, is_any, "{what}\n{}", told.report);
    }
    // Both cases were met.
    assert!(altered > hidden && hidden > 0, "{altered}, {hidden}");
}

/// Class: an altered package hidden by one of the other manager that is as published, and in whose folder of installed packages it lies: that folder is
/// no part of what was compared.
#[test]
fn what_is_installed_in_a_package_is_not_hidden_by_it() {
    for order in orders() {
        let world = World::new(&order);
        let npms = "web/node_modules/zebra";
        installed(
            &world,
            &Npms,
            npms,
            "web/package-lock.json",
            "node_modules/zebra",
        );
        let at = format!("{npms}/node_modules/.x/zebra");
        let lock = format!("{npms}/node_modules/Crates.lock");
        installed(&world, &MARKED, &at, &lock, &at);
        world.write(&format!("{at}/lib/okapi"), &Body::File("evil".into()));
        for tracked in [false, true] {
            if tracked {
                world.track("web");
            }
            let told = world.run(&[], true);
            assert_eq!(
                told.report["result"], "differs",
                "{tracked}\n{}",
                told.report
            );
            assert_eq!(count(&told, "crates", "altered"), 1, "{tracked}");
            assert_eq!(count(&told, "npm", "intact"), 1, "{tracked}");
        }
    }
}

/// One project gives one list, in whatever order its files were put there.
#[test]
fn the_order_the_files_came_in_changes_no_list() {
    for order in orders() {
        let lists = [false, true].map(|is_reversed| {
            let world = World::new(&order);
            let mut steps: Vec<Box<dyn Fn()>> = Vec::new();
            for (tool, at) in [
                (&Npms as &'static dyn Tool, "web/node_modules/zebra"),
                (&MARKED, "web/zebra"),
                (&Npms, "web/zebra/node_modules/quagga"),
                (&MARKED, "web/node_modules/.x/zebra"),
            ] {
                let one = release(tool, named("zebra", "1.0.0"), "1");
                let world = &world;
                steps.push(Box::new(move || world.install(tool, at, &one)));
            }
            for path in [
                "web/node_modules/x.js",
                "web/x.js",
                "web/node_modules/.package-lock.json",
            ] {
                let world = &world;
                steps.push(Box::new(move || plant(world, path, false)));
            }
            if is_reversed {
                steps.reverse();
            }
            steps.iter().for_each(|step| step());
            let told = world.run(&[], true);
            let members = told.line["sets"]["over"].as_array().unwrap()[1..].to_vec();
            (members, told.line["data"]["packages"].clone())
        });
        assert_eq!(lists[0], lists[1]);
        assert!(lists[0].0.len() > 4, "{:?}", lists[0]);
    }
}

/// Class: an altered package told as one that nothing is known of, since what it was compared by lies in a package of the other manager.
#[test]
fn a_lockfile_in_a_package_of_the_other_manager_still_contradicts() {
    for order in orders() {
        for name in ["zebra", ".x"] {
            let world = World::new(&order);
            let around = "web/node_modules/quagga";
            plant(&world, &format!("{around}/package.json"), false);
            let at = format!("{around}/node_modules/{name}");
            installed(&world, &MARKED, &at, &format!("{around}/Crates.lock"), &at);
            world.write(&format!("{at}/lib/okapi"), &Body::File("evil".into()));
            world.track("web");
            let told = world.run(&[], true);
            assert_eq!(told.report["result"], "differs", "{name}\n{}", told.report);
            assert_eq!(count(&told, "crates", "altered"), 1, "{name}");
        }
    }
}
