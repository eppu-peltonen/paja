//! Tests of the repositories Paja knows: checkouts, renames and removals.

use serde_json::json;

use super::*;
use crate::forge::fake::{FakeForge, REPO};
use crate::jono::{list_all, replay_repo, Status};

const R: &str = "acme/app";

/// A home and a checkout folder (it holds `.git`) beside it.
fn home_and_checkout() -> (tempfile::TempDir, Home, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let home = Home::at(dir.path().join("home")).unwrap();
    let top = std::path::absolute(dir.path().join("checkout")).unwrap();
    std::fs::create_dir_all(top.join(".git")).unwrap();
    (dir, home, top)
}

fn append(home: &Home, kind: &str, data: serde_json::Value) {
    let lock = home.lock().unwrap();
    home.events().append(&lock, kind, data).unwrap();
}

fn imported(home: &Home, repo: &str, number: u64) {
    append(
        home,
        crate::jono::EV_IMPORTED,
        json!({ "repo": repo, "number": number, "title": "t", "body": "", "url": "u" }),
    );
}

#[test]
fn a_repository_renamed_in_the_same_folder_carries_its_items_over_once() {
    let (_dir, home, top) = home_and_checkout();
    record_checkout(&home, "acme/old", &top).unwrap();
    imported(&home, "acme/old", 4);
    append(
        &home,
        crate::jono::EV_STATUS,
        json!({ "repo": "acme/old", "number": 4, "status": "escalated", "note": "why" }),
    );
    let forge = FakeForge::default();
    forge
        .0
        .borrow_mut()
        .names
        .insert("acme/old".into(), REPO.into());

    let renamed = record_renames(&home, &forge, REPO, &top).unwrap();
    assert_eq!(
        renamed,
        [Renamed {
            from: "acme/old".into(),
            to: REPO.into()
        }]
    );
    let events = home.events().read_all().unwrap();
    let items = replay_repo(&events, REPO).unwrap();
    assert_eq!(items[&4].status, Status::Escalated);
    // No list names the old name.
    let listed: Vec<String> = list_all(&home, REPO)
        .unwrap()
        .into_iter()
        .map(|i| i.repo)
        .collect();
    assert_eq!(listed, [REPO]);
    assert_eq!(known_checkouts(&home, REPO).unwrap(), vec![top.clone()]);
    // Recorded once: the old name reads as the new one now, so nothing is asked again.
    assert!(record_renames(&home, &forge, REPO, &top)
        .unwrap()
        .is_empty());
}

#[test]
fn a_run_that_started_before_the_rename_still_sets_its_items_status() {
    let (_dir, home, top) = home_and_checkout();
    record_checkout(&home, "acme/old", &top).unwrap();
    imported(&home, "acme/old", 4);
    crate::jono::set_status(&home, "acme/old", 4, Status::Active, None).unwrap();
    append(&home, EV_RENAMED, json!({ "from": "acme/old", "to": REPO }));
    // The run still knows its item as acme/old.
    let set = crate::jono::set_status(&home, "acme/old", 4, Status::Escalated, Some("?"));
    set.unwrap();
    let events = home.events().read_all().unwrap();
    assert_eq!(
        replay_repo(&events, REPO).unwrap()[&4].status,
        Status::Escalated
    );
    let listed: Vec<String> = list_all(&home, REPO)
        .unwrap()
        .into_iter()
        .map(|i| i.repo)
        .collect();
    assert_eq!(listed, [REPO]);
}

#[test]
fn a_runs_events_read_by_the_old_name_until_a_new_repository_takes_it() {
    let (_dir, home, _top) = home_and_checkout();
    imported(&home, "acme/old", 4);
    append(
        &home,
        "run.round",
        json!({ "repo": "acme/old", "number": 4, "round": 1 }),
    );
    append(&home, EV_RENAMED, json!({ "from": "acme/old", "to": REPO }));
    let late = json!({ "repo": "acme/old", "number": 4, "status": "escalated", "note": "?" });
    append(&home, crate::jono::EV_STATUS, late);
    let events = home.events().read_all().unwrap();
    let seqs = |repo: &str| -> Vec<u64> {
        crate::jono::item_events(&events, repo, 4)
            .map(|e| e.seq)
            .collect()
    };
    assert_eq!(seqs("acme/old"), [1, 2, 4]);
    assert_eq!(seqs(REPO), seqs("acme/old"));
    let status = crate::jono::status_seq(&events, "acme/old", 4);
    assert_eq!(status, Some(4));
    assert_eq!(crate::jono::status_seq(&events, REPO, 4), status);

    // A new repository synced under the old name: the name is its own from then on.
    imported(&home, "acme/old", 4);
    let events = home.events().read_all().unwrap();
    let old: Vec<u64> = crate::jono::item_events(&events, "acme/old", 4)
        .map(|e| e.seq)
        .collect();
    assert_eq!(old, [5]);
    assert_eq!(crate::jono::status_seq(&events, "acme/old", 4), None);
}

/// The case this came from: a repository renamed on GitHub, synced under its new name in the
/// same folder before Paja knew, and the rename found by a later sync.
#[test]
fn a_rename_found_after_the_new_name_already_synced_merges_both_into_it() {
    let (old, new) = ("owner/ambient-weather", "owner/weather-station");
    let (_dir, home, top) = home_and_checkout();
    record_checkout(&home, old, &top).unwrap();
    imported(&home, old, 7);
    let model = json!({ "repo": old, "role": "build", "model": "opus", "effort": null });
    append(&home, "settings.model", model);
    record_checkout(&home, new, &top).unwrap();
    append(&home, "triage.ran", json!({ "repo": new }));
    let forge = FakeForge::default();
    forge.0.borrow_mut().names.insert(old.into(), new.into());

    assert_eq!(record_renames(&home, &forge, new, &top).unwrap().len(), 1);
    let listed: Vec<String> = list_all(&home, new)
        .unwrap()
        .into_iter()
        .map(|i| i.repo)
        .collect();
    assert_eq!(listed, [new]);
    let events = home.events().read_all().unwrap();
    let models: Vec<&str> = events
        .iter()
        .filter(|e| e.kind == "settings.model")
        .filter_map(|e| e.data["repo"].as_str())
        .collect();
    assert_eq!(models, [new]);
    let named: BTreeSet<String> = checkouts(&events).map(|c| c.repo).collect();
    assert_eq!(named, BTreeSet::from([new.to_string()]));
    assert_eq!(known_checkouts(&home, new).unwrap(), vec![top.clone()]);
    assert!(record_renames(&home, &forge, new, &top).unwrap().is_empty());
}

#[test]
fn a_rename_of_letter_case_only_is_recorded() {
    let (_dir, home, top) = home_and_checkout();
    record_checkout(&home, "Acme/App", &top).unwrap();
    imported(&home, "Acme/App", 1);
    let forge = FakeForge::default();
    forge
        .0
        .borrow_mut()
        .names
        .insert("Acme/App".into(), REPO.into());
    let renamed = record_renames(&home, &forge, REPO, &top).unwrap();
    assert_eq!(renamed.len(), 1);
    let events = home.events().read_all().unwrap();
    assert_eq!(replay_repo(&events, REPO).unwrap().len(), 1);
}

#[test]
fn a_parked_items_environment_named_after_the_old_name_is_found_after_a_rename() {
    let (dir, home, top) = home_and_checkout();
    record_checkout(&home, "acme/old", &top).unwrap();
    imported(&home, "acme/old", 5);
    let status = json!({ "repo": "acme/old", "number": 5, "status": "escalated", "note": "?" });
    append(&home, crate::jono::EV_STATUS, status);
    append(
        &home,
        crate::jono::EV_CLOSED,
        json!({ "repo": "acme/old", "number": 5 }),
    );
    let old_env = env_name("acme/old", 5);
    let env = json!({
        "name": old_env, "repo": top, "path": dir.path().join("gone-tree"),
        "branch": format!("paja/{old_env}"), "base_commit": "0", "port_base": 41000,
        "port_count": 10, "created_ms": 0,
    });
    append(&home, crate::ahjo::EV_CREATED, env);
    append(&home, EV_RENAMED, json!({ "from": "acme/old", "to": REPO }));
    let forge = FakeForge::default();
    forge.put(5, "", &[]);
    forge.close(5);
    // The checkout is no git repository here, so it is kept, which shows the sync found it.
    let (freed, kept) = crate::jono::free_closed(&home, &forge, REPO, &top);
    assert!(freed.is_empty(), "{freed:?}");
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert_eq!(kept[0].env, old_env);
}

#[test]
fn another_repository_once_in_the_folder_or_one_the_forge_cant_name_is_not_merged() {
    let (dir, home, top) = home_and_checkout();
    record_checkout(&home, "acme/other", &top).unwrap();
    record_checkout(&home, "acme/gone", &top).unwrap();
    let elsewhere = dir.path().join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    record_checkout(&home, "acme/far", &elsewhere).unwrap();
    let forge = FakeForge::default();
    {
        let mut state = forge.0.borrow_mut();
        state.names.insert("acme/other".into(), "acme/other".into());
        // A rename the folder doesn't tie to this checkout is not looked for.
        state.names.insert("acme/far".into(), REPO.into());
    }
    // `acme/gone` is unknown to the forge: an error, which renames nothing.
    assert!(record_renames(&home, &forge, REPO, &top)
        .unwrap()
        .is_empty());
    forge.fail("current_name");
    assert!(record_renames(&home, &forge, REPO, &top)
        .unwrap()
        .is_empty());
    let events = home.events().read_all().unwrap();
    assert!(!events.iter().any(|e| e.kind == EV_RENAMED));
}

#[test]
fn a_removed_repository_leaves_the_lists_until_a_sync_names_it_again() {
    let (_dir, home, top) = home_and_checkout();
    record_checkout(&home, R, &top).unwrap();
    imported(&home, R, 1);
    imported(&home, "acme/lib", 2);

    let err = remove(&home, "acme/nothing").unwrap_err();
    assert!(
        format!("{err:#}").contains("knows no repository acme/nothing"),
        "{err:#}"
    );

    assert_eq!(remove(&home, "Acme/App").unwrap().repo, R);
    let events = home.events().read_all().unwrap();
    assert_eq!(removed(&events), BTreeSet::from([R.to_string()]));
    let listed: Vec<String> = list_all(&home, R)
        .unwrap()
        .into_iter()
        .map(|i| i.repo)
        .collect();
    assert_eq!(listed, ["acme/lib"]);
    // Removed again: nothing more is written.
    remove(&home, R).unwrap();
    let count = |home: &Home| {
        let events = home.events().read_all().unwrap();
        events.iter().filter(|e| e.kind == EV_REMOVED).count()
    };
    assert_eq!(count(&home), 1);

    // A sync in its checkout records the checkout again, which brings it back.
    record_checkout(&home, R, &top).unwrap();
    assert!(removed(&home.events().read_all().unwrap()).is_empty());
    assert_eq!(list_all(&home, R).unwrap().len(), 2);
}

#[test]
fn a_checkout_top_folds_parents_and_finds_the_nearest_git() {
    let dir = tempfile::tempdir().unwrap();
    let root = std::path::absolute(dir.path()).unwrap();
    let repo = root.join("repo");
    std::fs::create_dir_all(repo.join(".git")).unwrap();
    std::fs::create_dir_all(repo.join("src")).unwrap();
    // A `..` part is folded away, so the top is spelled as an environment records it.
    let roundabout = repo.join("src").join("..").join(".").join("src");
    assert_eq!(checkout_top(&roundabout).unwrap(), repo);
    // A linked worktree's `.git` is a file.
    let linked = root.join("linked");
    std::fs::create_dir_all(linked.join("deep")).unwrap();
    std::fs::write(linked.join(".git"), "gitdir: elsewhere\n").unwrap();
    assert_eq!(checkout_top(&linked.join("deep")).unwrap(), linked);
    // No `.git` above it: the path itself. A temporary directory that is itself inside
    // some checkout finds that one instead, and the fallback isn't exercised then.
    let bare = root.join("bare").join("x");
    std::fs::create_dir_all(&bare).unwrap();
    let above = root
        .ancestors()
        .find(|dir| dir.join(".git").exists())
        .map_or_else(|| bare.clone(), Path::to_path_buf);
    assert_eq!(checkout_top(&bare.join("..").join("x")).unwrap(), above);
}

#[test]
fn fold_parents_takes_away_the_part_before_each_dot_dot() {
    let path = |parts: &[&str]| parts.iter().collect::<std::path::PathBuf>();
    let top = std::path::absolute("/").unwrap();
    assert_eq!(
        fold_parents(&top.join(path(&["a", "b", "..", "c"]))),
        top.join(path(&["a", "c"]))
    );
    assert_eq!(fold_parents(&top.join(path(&["..", "a"]))), top.join("a"));
    assert_eq!(
        fold_parents(&top.join(path(&["a", ".", "b"]))),
        top.join(path(&["a", "b"]))
    );
}

#[cfg(unix)]
#[test]
fn a_checkout_path_that_is_not_utf8_is_not_recorded() {
    use std::os::unix::ffi::OsStrExt;
    let dir = tempfile::tempdir().unwrap();
    let home = Home::at(dir.path().join("home")).unwrap();
    let odd = dir.path().join(std::ffi::OsStr::from_bytes(b"app\xff"));
    record_checkout(&home, R, &odd).unwrap();
    assert!(home.events().read_all().unwrap().is_empty());
}

#[test]
fn known_checkout_is_the_newest_existing_one_of_that_repository() {
    let dir = tempfile::tempdir().unwrap();
    let home = Home::at(dir.path().join("home")).unwrap();
    let (old, new, gone, other) = ("old", "new", "gone", "other");
    for name in [old, new, other] {
        std::fs::create_dir_all(dir.path().join(name)).unwrap();
    }
    let lock = home.lock().unwrap();
    let log = home.events();
    let env = |repo: &str, number: u64, path: &str| {
        json!({
            "name": env_name(repo, number),
            "repo": dir.path().join(path),
            "path": dir.path().join("env"),
            "branch": "b",
            "base_commit": "0",
            "port_base": 41000,
            "port_count": 10,
            "created_ms": 0,
        })
    };
    log.append(&lock, crate::ahjo::EV_CREATED, env(R, 1, old))
        .unwrap();
    log.append(&lock, crate::ahjo::EV_CREATED, env(R, 12, new))
        .unwrap();
    log.append(&lock, crate::ahjo::EV_CREATED, env(R, 2, gone))
        .unwrap();
    log.append(
        &lock,
        crate::ahjo::EV_CREATED,
        env("acme/application", 3, other),
    )
    .unwrap();
    drop(lock);
    // The newest of R's whose folder still exists; another repository's never counts.
    assert_eq!(
        known_checkout(&home, R).unwrap(),
        Some(dir.path().join(new))
    );
    assert_eq!(known_checkout(&home, "acme/none").unwrap(), None);
    // Every one still there, newest first, each once.
    let lock = home.lock().unwrap();
    log.append(&lock, crate::ahjo::EV_CREATED, env(R, 1, old))
        .unwrap();
    drop(lock);
    assert_eq!(
        known_checkouts(&home, R).unwrap(),
        vec![dir.path().join(old), dir.path().join(new)]
    );
}

/// A checkout reached through a symlink is the same checkout: recorded once, named once.
#[cfg(unix)]
#[test]
fn a_checkout_spelled_through_a_symlink_is_recorded_and_named_once() {
    let dir = tempfile::tempdir().unwrap();
    let home = Home::at(dir.path().join("home")).unwrap();
    let real = dir.path().join("real");
    std::fs::create_dir_all(&real).unwrap();
    let link = dir.path().join("link");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    record_checkout(&home, R, &real).unwrap();
    record_checkout(&home, R, &link).unwrap();
    let recorded = |home: &Home| {
        home.events()
            .read_all()
            .unwrap()
            .into_iter()
            .filter(|e| e.kind == EV_CHECKOUT)
            .count()
    };
    assert_eq!(recorded(&home), 1);
    // Both spellings in the log, as an older Paja recorded them: named once, the newest.
    let lock = home.lock().unwrap();
    home.events()
        .append(&lock, EV_CHECKOUT, json!({ "repo": R, "path": link }))
        .unwrap();
    drop(lock);
    assert_eq!(known_checkouts(&home, R).unwrap(), vec![link]);
}

/// On Windows a checkout spelled in other letter case is the same checkout.
#[cfg(windows)]
#[test]
fn a_checkout_spelled_in_other_letter_case_is_recorded_and_named_once() {
    let dir = tempfile::tempdir().unwrap();
    let home = Home::at(dir.path().join("home")).unwrap();
    let real = std::path::absolute(dir.path()).unwrap().join("Real");
    std::fs::create_dir_all(&real).unwrap();
    let other = std::path::PathBuf::from(real.to_str().unwrap().to_uppercase());
    assert_ne!(other, real);
    record_checkout(&home, R, &real).unwrap();
    record_checkout(&home, R, &other).unwrap();
    let recorded = home
        .events()
        .read_all()
        .unwrap()
        .into_iter()
        .filter(|e| e.kind == EV_CHECKOUT)
        .count();
    assert_eq!(recorded, 1);
    assert_eq!(known_checkouts(&home, R).unwrap(), vec![real]);
}

#[test]
fn a_synced_checkout_counts_and_the_newest_existing_one_wins() {
    let dir = tempfile::tempdir().unwrap();
    let home = Home::at(dir.path().join("home")).unwrap();
    for name in ["env-repo", "synced", "other"] {
        std::fs::create_dir_all(dir.path().join(name)).unwrap();
    }
    let lock = home.lock().unwrap();
    let log = home.events();
    let env = json!({
        "name": env_name(R, 1), "repo": dir.path().join("env-repo"),
        "path": dir.path().join("env"), "branch": "b", "base_commit": "0",
        "port_base": 41000, "port_count": 10, "created_ms": 0,
    });
    log.append(&lock, crate::ahjo::EV_CREATED, env).unwrap();
    let checkout = |repo: &str, path: &str| json!({ "repo": repo, "path": dir.path().join(path) });
    log.append(&lock, EV_CHECKOUT, checkout(R, "synced"))
        .unwrap();
    log.append(&lock, EV_CHECKOUT, checkout("acme/lib", "other"))
        .unwrap();
    drop(lock);
    // A sync newer than the environment wins; another repository's never counts.
    assert_eq!(
        known_checkout(&home, R).unwrap(),
        Some(dir.path().join("synced"))
    );
    assert_eq!(
        known_checkout(&home, "acme/lib").unwrap(),
        Some(dir.path().join("other"))
    );
    // Once its folder is gone, the older environment's repository is next.
    std::fs::remove_dir(dir.path().join("synced")).unwrap();
    assert_eq!(
        known_checkout(&home, R).unwrap(),
        Some(dir.path().join("env-repo"))
    );
}

#[test]
fn a_checkout_is_found_whatever_the_case_of_the_repository_name() {
    let dir = tempfile::tempdir().unwrap();
    let home = Home::at(dir.path().join("home")).unwrap();
    std::fs::create_dir_all(dir.path().join("synced")).unwrap();
    let lock = home.lock().unwrap();
    home.events()
        .append(
            &lock,
            EV_CHECKOUT,
            json!({ "repo": R, "path": dir.path().join("synced") }),
        )
        .unwrap();
    drop(lock);
    assert_eq!(
        known_checkouts(&home, "Acme/App").unwrap(),
        vec![dir.path().join("synced")]
    );
}
