// SPDX-License-Identifier: Apache-2.0

use serde_json::{Value, json};

use super::host::{Repository, commit_of, origin};
use super::resolved::{Pins, is_state};
use super::*;
use crate::stage::tree::object;

/// What SwiftPM 6.4.4 writes in its folder for every project.
pub(crate) const FILES: [(&str, &str); 2] = FIXED;

/// The folder in SwiftPM's cache of the repository with this name.
pub(crate) fn repository(name: &str) -> Option<String> {
    Some(Repository::named(name)?.folder())
}

/// The settings of a repository in SwiftPM's cache, as version 6.4.4 leaves them.
pub(crate) fn config(address: &str) -> String {
    format!(
        "[core]\n\trepositoryformatversion = 0\n\tfilemode = true\n\tbare = true\n\tignorecase = true\n\tprecomposeunicode = true\n\
         \tsymlinks = true\n\tfsmonitor = false\n\tlongpaths = true\n[remote \"origin\"]\n\turl = {address}\n\ttagOpt = --no-tags\n\
         \tfetch = +refs/*:refs/*\n\tmirror = true\n"
    )
}

/// What SwiftPM 6.4.4 knows of its folder with clones of these addresses at these commits, each of the same version.
pub(crate) fn state(all: &[(&str, &str)], version: &str) -> String {
    let one = |(address, commit): &(&str, &str)| {
        let base = split(address).1;
        let base = base.strip_suffix(".git").unwrap_or(base);
        json!({
            "basedOn": null,
            "packageRef": {
                "identity": base.to_lowercase(), "kind": "remoteSourceControl",
                "location": address, "name": base,
            },
            "state": {
                "checkoutState": {"revision": commit, "version": version},
                "name": "sourceControlCheckout",
            },
            "subpath": base,
        })
    };
    let all: Vec<_> = all.iter().map(one).collect();
    let state = json!({
        "object": {"artifacts": [], "dependencies": all, "prebuilts": []}, "version": 7,
    });
    format!("{state:#}")
}

const ONES: &str = "1111111111111111111111111111111111111111";
const TWOS: &str = "2222222222222222222222222222222222222222";
const EXTRAS: &str = "https://github.com/pointfreeco/swift-concurrency-extras";

/// By the hashes that git gave the files of SwiftPM 6.4.4: a fixture made of our own words would have their mistakes.
#[test]
fn what_swift_writes_for_every_project_is_known_to_the_byte() {
    let own = FIXED.map(|(_, text)| object("blob", text.as_bytes()).map(|id| hex(&id)).unwrap());
    let want = [
        "b7ab0d883e974d20c05898291a6218954e18e5ef",
        "c337257139e569398ce8bf081a54dbc7d1e0267d",
    ];
    assert_eq!(own, want);
}

/// `Package.resolved` as SwiftPM 6.4.4 wrote it.
const WRITTEN: &str = r#"{
  "originHash" : "x",
  "pins" : [
    {
      "identity" : "swift-concurrency-extras",
      "kind" : "remoteSourceControl",
      "location" : "https://github.com/pointfreeco/swift-concurrency-extras",
      "state" : {
        "revision" : "8a4260f7373493435bd21194585c95b72bfdd401",
        "version" : "1.4.3"
      }
    }
  ],
  "version" : 3
}
"#;

fn pins(text: &str) -> Pins {
    Pins::read(text).expect("it is read")
}

#[test]
fn a_lockfile_of_each_version_is_read() {
    let check = |text: &str| {
        let pins = pins(text);
        let pin = pins.get("swift-concurrency-extras").expect("it is there");
        assert_eq!(pin.address, EXTRAS);
        let package = pin.package();
        assert_eq!(
            package.name,
            "github.com/pointfreeco/swift-concurrency-extras"
        );
        assert_eq!(package.version, "1.4.3");
        assert_eq!(hex(&pin.commit), "8a4260f7373493435bd21194585c95b72bfdd401");
    };
    check(WRITTEN);
    check(&WRITTEN.replace("\"version\" : 3", "\"version\" : 2"));
    let first = json!({"object": {"pins": [{
        "package": "Extras", "repositoryURL": EXTRAS,
        "state": {"branch": null, "revision": "8a4260f7373493435bd21194585c95b72bfdd401", "version": "1.4.3"},
    }]}, "version": 1});
    check(&first.to_string());
}

/// Class: a lockfile that one reader takes for one thing and SwiftPM for another.
#[test]
fn a_lockfile_that_swift_would_not_read_or_that_says_two_things_names_nothing() {
    let twice = |key: &str| WRITTEN.replacen(key, &format!("{key} : 1, {key}"), 1);
    for text in [
        String::new(),
        WRITTEN.replace("\"version\" : 3", "\"version\" : 4"),
        WRITTEN.replace("\"version\" : 3", "\"version\" : 1"),
        WRITTEN.replace("\"version\" : 3", "\"versions\" : 3"),
        WRITTEN.replace("\"pins\"", "\"pin\""),
        twice("\"revision\""),
        twice("\"location\""),
        twice("\"pins\""),
        WRITTEN.replacen("\"pins\"", "\"p\\u0069ns\" : [], \"pins\"", 1),
        WRITTEN.replace("\"identity\"", "\"name\""),
        format!("{WRITTEN}x"),
    ] {
        assert_eq!(Pins::read(&text), None, "{text}");
    }
    // It is read, and has no package of this name.
    for (from, to) in [
        ("remoteSourceControl", "localSourceControl"),
        ("remoteSourceControl", "registry"),
        ("8a4260f7373493435bd21194585c95b72bfdd401", "8a4260f"),
        (
            "8a4260f7373493435bd21194585c95b72bfdd401",
            "8A4260F7373493435BD21194585C95B72BFDD401",
        ),
        ("\"1.4.3\"", "\"1.4\""),
        ("\"1.4.3\"", "\"../1\""),
        ("\"1.4.3\"", "\"1.4.3\", \"branch\" : \"main\""),
        ("\"identity\" : \"swift-", "\"identity\" : \"other-"),
        ("https:", "http:"),
        ("github.com/", "github.com:443/"),
        ("extras\"", "extras.git.git\""),
    ] {
        let text = WRITTEN.replacen(from, to, if from == "extras\"" { 2 } else { 1 });
        assert_ne!(text, WRITTEN);
        assert_eq!(pins(&text).get("swift-concurrency-extras"), None, "{to}");
    }
}

/// The folders that SwiftPM 6.4.4 made on a Mac for these addresses.
#[test]
fn a_repository_is_looked_for_where_swift_keeps_it() {
    for (address, folder) in [
        (EXTRAS, "swift-concurrency-extras-f87c839b"),
        (
            "https://github.com/swiftlang/swift-syntax.git",
            "swift-syntax-e1f983d3",
        ),
        (
            "https://github.com/swiftlang/swift-syntax",
            "swift-syntax-e1f983d3",
        ),
        (
            "https://github.com/mattt/EventSource.git",
            "EventSource-24732f58",
        ),
        (
            "https://github.com/23122K/swift-loggable.git",
            "swift-loggable-fe0cf858",
        ),
        ("https://github.com/ibireme/yyjson.git", "yyjson-04ab5379"),
    ] {
        let one = Repository::at(address).unwrap();
        assert_eq!(one.folder(), format!("repositories/{folder}"));
    }
    for address in [
        "https://github.com",
        "https://github.com/",
        "https://github.com/.git",
        "https://github.com/a/..",
        "https://github.com/a/b.GIT",
        "https://github.com/a/b?x",
        "https://github.com/a/b#x",
        "HTTPS://github.com/a/b",
        "https://github.com/a/b\"\n",
        "https://github.com/a b",
    ] {
        assert_eq!(Repository::at(address), None, "{address}");
    }
}

/// Class: the settings of a repository read otherwise than git reads them.
#[test]
fn the_address_of_a_repository_is_the_one_that_git_would_use() {
    let good = config(EXTRAS);
    assert_eq!(origin(&good), Some(EXTRAS));
    let url = format!("\turl = {EXTRAS}\n");
    for text in [
        String::new(),
        good.replace(&url, ""),
        good.replace(&url, &url.repeat(2)),
        good.replace(&url, &format!("{url}\tURL = x\n")),
        good.replace(&url, &format!("\turl = \"{EXTRAS}\"\n")),
        good.replace(&url, &format!("{url}\tvcs = x\n")),
        good.replace(&url, &format!("{url}\tProxy = x\n")),
        good.replace(&url, &format!("\turl = {EXTRAS} # x\n")),
        good.replace(&url, &format!("\turl = {EXTRAS}\\\n")),
        good.replace(&url, &format!("url = {EXTRAS}\n")),
        good.replace(&url, &format!("  url = {EXTRAS}\n")),
        good.clone() + "[remote \"origin\"]\n",
        good.clone() + "[remote \"origin\"]\n\turl = x\n",
        good.clone() + "[Remote \"origin\"]\n\turl = x\n",
        good.clone() + "[remote \"other\"]\n",
        good.clone() + "[include]\n\tpath = x\n",
        good.clone() + "[includeIf \"x\"]\n\tpath = x\n",
        good.clone() + "[URL \"x\"]\n\tinsteadOf = y\n",
        good.clone() + "[core] x = y\n",
        good.clone() + "[core]\n",
        good.clone() + "[extensions]\n\tx = y\n",
        good.clone() + "[http]\n\tproxy = x\n",
        good.clone() + "[x][remote \"origin\"]\n\turl = x\n",
        good.clone() + "[x][url \"x\"]\n\tinsteadOf = y\n",
        good.clone() + "[x][include]\n\tpath = x\n",
        good.clone() + "[x] [include]\n\tpath = x\n",
        good.clone() + "[core \"]\"][include]\n\tpath = x\n",
        good.clone() + "[CORE]\n\tx = y\n",
        good.replace("[core]", "[core \"\"]"),
        good.replace("[core]", "[core][remote \"origin\"]"),
        good.replace("[core]", "[core] "),
        good.replace("[core]", "[ core]"),
        good.replace("[remote \"origin\"]", "[core][remote \"origin\"]"),
        good.replace("[remote \"origin\"]", "[remote  \"origin\"]"),
        good.replace("[remote \"origin\"]", "[remote.origin]"),
        good.clone() + "\n",
        good.clone() + "# x\n",
    ] {
        assert_eq!(origin(&text), None, "{text}");
    }
}

/// Class: what SwiftPM knows of its folder let through when it says more than the lockfile.
#[test]
fn a_state_is_swifts_own_only_when_it_says_what_the_lockfile_says() {
    let pins = pins(WRITTEN);
    let commit = "8a4260f7373493435bd21194585c95b72bfdd401";
    let good = state(&[(EXTRAS, commit)], "1.4.3");
    assert!(is_state(&good, &pins));
    assert!(is_state(&state(&[], ""), &pins), "less is no more");
    let with = |path: &str, value: Value| {
        let mut state: Value = serde_json::from_str(&good).unwrap();
        *state.pointer_mut(path).unwrap() = value;
        state.to_string()
    };
    let without = |path: &str, key: &str| {
        let mut state: Value = serde_json::from_str(&good).unwrap();
        let map = state.pointer_mut(path).unwrap().as_object_mut().unwrap();
        map.remove(key).unwrap();
        state.to_string()
    };
    let one = "/object/dependencies/0";
    let at = |rest: &str| format!("{one}{rest}");
    // The versions before have the same but for what was compiled.
    for version in [5, 6] {
        let mut old: Value = serde_json::from_str(&without("/object", "prebuilts")).unwrap();
        old["version"] = json!(version);
        assert!(is_state(&old.to_string(), &pins), "{version}");
        assert!(!is_state(&with("/version", json!(version)), &pins));
    }
    let mut twice: Value = serde_json::from_str(&good).unwrap();
    let again = twice["object"]["dependencies"][0].clone();
    twice["object"]["dependencies"]
        .as_array_mut()
        .unwrap()
        .push(again);
    let more = |path: &str| {
        let mut state: Value = serde_json::from_str(&good).unwrap();
        let map = state.pointer_mut(path).unwrap().as_object_mut().unwrap();
        map.insert("more".to_owned(), json!(null));
        state.to_string()
    };
    let mut all = vec![
        String::new(),
        twice.to_string(),
        with("/version", json!(4)),
        with("/version", json!(8)),
        with("/object/artifacts", json!([{}])),
        with("/object/artifacts", json!([null])),
        with("/object/artifacts", json!(null)),
        with("/object/prebuilts", json!([{}])),
        with("/object/prebuilts", json!(null)),
        without("/object", "prebuilts"),
        without("/object", "artifacts"),
        with(&at("/basedOn"), json!({})),
        without(one, "basedOn"),
        with(&at("/subpath"), json!("other")),
        with(&at("/subpath"), json!("../swift-concurrency-extras")),
        with(&at("/subpath"), json!("Swift-Concurrency-Extras")),
        with(&at("/packageRef/identity"), json!("other")),
        with(&at("/packageRef/kind"), json!("localSourceControl")),
        with(&at("/packageRef/location"), json!(format!("{EXTRAS}.git"))),
        with(&at("/packageRef/name"), json!("Other")),
        with(&at("/state/name"), json!("edited")),
        with(&at("/state/checkoutState/revision"), json!(ONES)),
        with(&at("/state/checkoutState/version"), json!("1.4.4")),
        with(&at("/state/checkoutState/version"), json!(null)),
        good.replace("\"version\": 7", "\"version\": 7, \"version\": 7"),
    ];
    all.extend(
        [
            "",
            "/object",
            one,
            &at("/packageRef"),
            &at("/state"),
            &at("/state/checkoutState"),
        ]
        .map(more),
    );
    for text in all {
        assert!(!is_state(&text, &pins), "{text}");
    }
}

/// Class: a file in a form that SwiftPM does not write, let through as its own or read as its lockfile: a list of the values in the place of an object.
#[test]
fn an_object_is_no_list_of_its_values() {
    let commit = "8a4260f7373493435bd21194585c95b72bfdd401";
    let good: Value = serde_json::from_str(&state(&[(EXTRAS, commit)], "1.4.3")).unwrap();
    let written: Value = serde_json::from_str(WRITTEN).unwrap();
    let first = json!({"version": 1, "object": {"pins": [{
        "repositoryURL": EXTRAS, "state": {"revision": commit, "version": "1.4.3"},
    }]}});
    // The same with the object at `path` as a list of its `keys`, in the order in which it is read.
    let as_list = |all: &Value, path: &str, keys: &[&str]| {
        let mut all = all.clone();
        let object = all.pointer_mut(path).unwrap();
        *object = keys.iter().map(|key| object[key].clone()).collect();
        all.to_string()
    };
    let own = pins(WRITTEN);
    assert!(is_state(&good.to_string(), &own));
    let one = "/object/dependencies/0";
    for (path, keys) in [
        ("", &["version", "object"][..]),
        ("/object", &["dependencies", "artifacts", "prebuilts"]),
        (one, &["basedOn", "packageRef", "state", "subpath"]),
        (
            &format!("{one}/packageRef"),
            &["identity", "kind", "location", "name"],
        ),
        (&format!("{one}/state"), &["name", "checkoutState"]),
        (
            &format!("{one}/state/checkoutState"),
            &["revision", "branch", "version"],
        ),
    ] {
        let text = as_list(&good, path, keys);
        assert!(!is_state(&text, &own), "{text}");
    }
    let state = &["revision", "branch", "version"][..];
    for (all, path, keys) in [
        (&written, "", &["version", "pins", "object"][..]),
        (
            &written,
            "/pins/0",
            &["identity", "kind", "location", "state"],
        ),
        (&written, "/pins/0/state", state),
        (&first, "", &["version", "pins", "object"]),
        (&first, "/object", &["pins"]),
        (&first, "/object/pins/0", &["repositoryURL", "state"]),
        (&first, "/object/pins/0/state", state),
    ] {
        assert!(Pins::read(&all.to_string()).is_some());
        let text = as_list(all, path, keys);
        assert_eq!(Pins::read(&text), None, "{text}");
    }
}

/// What a host of git's answers about a repository with `all`.
fn said(all: &[(&str, &str)]) -> String {
    let line = |text: String| format!("{:04x}{text}", text.len() + 4);
    let mut out = line("# service=git-upload-pack\n".to_owned()) + "0000";
    for (n, (name, id)) in all.iter().enumerate() {
        let more = if n == 0 {
            "\0multi_ack agent=git/2"
        } else {
            ""
        };
        out += &line(format!("{id} {name}{more}\n"));
    }
    out + "0000"
}

/// Class: another tag than the one that SwiftPM takes, and one of two that it is not known between.
#[test]
fn a_version_is_the_tag_that_swift_takes_for_it() {
    let head = ("HEAD", "3333333333333333333333333333333333333333");
    let of = |tags: &[(&str, &str)], version: &str| {
        let tags: Vec<_> = { tags.iter() }
            .map(|(tag, id)| (format!("refs/tags/{tag}"), *id))
            .collect();
        let tags = tags.iter().map(|(tag, id)| (&tag[..], *id));
        let all: Vec<_> = [head].into_iter().chain(tags).collect();
        commit_of(&said(&all), version).map(|id| hex(&id))
    };
    let ones = Some(ONES.to_owned());
    for (tags, version) in [
        (&[("1.2.0", ONES)][..], "1.2.0"),
        (&[("v1.2.0", ONES)], "1.2.0"),
        (&[("1.2", ONES)], "1.2.0"),
        (&[("v1.2", ONES)], "1.2.0"),
        // The one with most numbers, and then the one without a letter, in any order.
        (&[("v1.2.0", TWOS), ("1.2.0", ONES)], "1.2.0"),
        (&[("1.2", TWOS), ("v1.2.0", ONES)], "1.2.0"),
        (&[("v1.2", TWOS), ("1.2", ONES)], "1.2.0"),
        (&[("1.2.0-beta.1", ONES), ("1.2.0", TWOS)], "1.2.0-beta.1"),
        (&[("1.2-beta.1", ONES)], "1.2.0-beta.1"),
        (&[("1.2.0+x", ONES), ("1.2.1+x", TWOS)], "1.2.0+x"),
        // The commit that an annotated tag is of.
        (&[("1.2.0", TWOS), ("1.2.0^{}", ONES)], "1.2.0"),
        // A tag for a version of Swift that is of another version of the package.
        (&[("1.2.0", ONES), ("1.2.1@swift-5", TWOS)], "1.2.0"),
    ] {
        assert_eq!(of(tags, version), ones, "{tags:?}");
    }
    for (tags, version) in [
        (&[][..], "1.2.0"),
        (&[("1.2.1", ONES)], "1.2.0"),
        (&[("1.2", ONES)], "1.2.1"),
        (&[("V1.2.0", ONES)], "1.2.0"),
        (&[("release-1.2.0", ONES)], "1.2.0"),
        (&[("1.2.0", ONES), ("1.2.0", ONES)], "1.2.0"),
        (
            &[("1.2.0", ONES), ("1.2.0^{}", ONES), ("1.2.0^{}", TWOS)],
            "1.2.0",
        ),
        (&[("1.2.0^{}", ONES)], "1.2.0"),
        (&[("1.2.0", ONES), ("1.2.0@swift-5", TWOS)], "1.2.0"),
        (&[("1.2.0", ONES), ("v1.2@swift-5.9", TWOS)], "1.2.0"),
        (&[(ONES, ONES)], ONES),
        // To SwiftPM what follows a plus makes no other version, and it takes either.
        (&[("1.2.0", ONES), ("1.2.0+x", TWOS)], "1.2.0"),
        (&[("1.2.0", ONES), ("v1.2+x", TWOS)], "1.2.0"),
        (&[("1.2.0+x", ONES), ("1.2.0", TWOS)], "1.2.0+x"),
        (&[("1.2.0+x", ONES), ("1.2.0+y", TWOS)], "1.2.0+x"),
        (&[("1.2.0+x", ONES), ("1.2.0@swift-5", TWOS)], "1.2.0+x"),
    ] {
        assert_eq!(of(tags, version), None, "{tags:?}");
    }
}

/// Class: an answer that is cut, or is of something else, read as far as it goes.
#[test]
fn an_answer_is_read_to_its_last_byte_or_not_at_all() {
    let tag = ("refs/tags/1.0.0", ONES);
    let good = said(&[tag, ("refs/tags/2.0.0", TWOS)]);
    assert!(commit_of(&good, "1.0.0").is_some());
    for end in 0..good.len() {
        assert_eq!(commit_of(&good[..end], "1.0.0"), None, "{end}");
    }
    let body = good
        .strip_prefix("001e# service=git-upload-pack\n0000")
        .unwrap();
    for text in [
        good.clone() + "\n",
        good.clone() + "0000",
        body.to_owned(),
        good.replacen("001e", "001E", 1),
        good.replacen("001e", "+01e", 1),
        good.replacen("001e", "0001", 1),
        good.replacen("upload", "receiv", 1),
        good.replacen('\0', " ", 1),
        good.replace(TWOS, &format!("{}\0", &TWOS[1..])),
        good.replace(TWOS, &format!("{}A", &TWOS[1..])),
        good.replacen(ONES, &format!("{}\n", &ONES[1..]), 1),
        // SHA-256, with its lengths right.
        said(&[("refs/tags/1.0.0", &"1".repeat(64))]),
        said(&[tag, ("", "")]),
        said(&[]),
        "<html>".to_owned(),
    ] {
        assert_eq!(commit_of(&text, "1.0.0"), None, "{text}");
    }
}
