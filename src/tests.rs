//! Behaviour of a small CRM-shaped topology:
//!
//! - `Account` (key space `account`): direct members a1, a2; its subclass
//!   `PremiumAccount` holds a3, so `Account` has a1, a2, a3.
//! - `Contact` (key space `contact`): c1, c2, c3.
//! - `contactsToAccounts` Contact → Account: c1→a1 (twice), c2→a1, c3→a3,
//!   c3→a9 (no such account).
//! - `parentAccount` Account → Account: a1→a2→a3→a1, a cycle.
//!
//! c1 and a1 are both id 0 in their own key spaces, so c1→a1 is the pair
//! (0, 0) — the edge a self-loop-removing CSR layout would silently drop.

use super::*;

const ACCOUNT: &str = "urn:c#Account";
const PREMIUM: &str = "urn:c#PremiumAccount";
const CONTACT: &str = "urn:c#Contact";
const CONTACTS: &str = "urn:c#contactsToAccounts";
const PARENT: &str = "urn:c#parentAccount";

fn crm() -> Topology {
    let mut b = TopologyBuilder::new("sha256:test", "2026-10-22T00:00:00Z").unwrap();
    b.add_class(ACCOUNT, "account", ["a1", "a2"]).unwrap();
    b.add_class(PREMIUM, "account", ["a3"]).unwrap();
    b.add_subclass(PREMIUM, ACCOUNT).unwrap();
    b.add_class(CONTACT, "contact", ["c1", "c2", "c3"]).unwrap();
    b.add_relationship(
        CONTACTS,
        CONTACT,
        ACCOUNT,
        [
            ("c1", "a1"),
            ("c1", "a1"),
            ("c2", "a1"),
            ("c3", "a3"),
            ("c3", "a9"),
        ],
    )
    .unwrap();
    b.add_relationship(
        PARENT,
        ACCOUNT,
        ACCOUNT,
        [("a1", "a2"), ("a2", "a3"), ("a3", "a1")],
    )
    .unwrap();
    b.build().unwrap()
}

fn keys(list: &[&str]) -> Vec<String> {
    list.iter().map(|k| k.to_string()).collect()
}

fn step(relationship: &str, direction: Direction, target: Option<&str>) -> Step {
    Step {
        relationship: relationship.into(),
        direction,
        target_class: target.map(Into::into),
        target_keys: None,
    }
}

fn landing_on(relationship: &str, direction: Direction, target: Option<&str>, on: &[&str]) -> Step {
    Step {
        target_keys: Some(keys(on)),
        ..step(relationship, direction, target)
    }
}

fn rows(list: &[&[&str]]) -> Vec<Vec<String>> {
    list.iter().map(|row| keys(row)).collect()
}

fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect()
}

#[test]
fn snapshot_carries_its_manifest_and_as_of() {
    let t = crm();
    assert_eq!(t.manifest_hash(), "sha256:test");
    assert_eq!(t.as_of(), "2026-10-22T00:00:00Z");
    assert_eq!(t.relationships(), vec![CONTACTS, PARENT]);
}

#[test]
fn superclass_members_include_subclass_members() {
    let t = crm();
    assert_eq!(t.class_size(ACCOUNT).unwrap(), 3);
    assert_eq!(t.class_size(PREMIUM).unwrap(), 1);
    // One id per entity: a3 is in both classes and counted once.
    assert_eq!(t.key_space_size("account").unwrap(), 3);
    assert!(t.key_space_size("nope").is_err());
}

#[test]
fn one_hop_out_keeps_the_cross_key_space_zero_zero_edge() {
    let t = crm();
    let got = t
        .expand(
            CONTACT,
            Some(&keys(&["c1", "c2"])),
            &[step(CONTACTS, Direction::Out, None)],
            100,
            None,
        )
        .unwrap();
    assert_eq!(got, rows(&[&["c1", "a1"], &["c2", "a1"]]));
}

#[test]
fn one_hop_in_walks_the_inverse() {
    let t = crm();
    let got = t
        .expand(
            ACCOUNT,
            Some(&keys(&["a1"])),
            &[step(CONTACTS, Direction::In, None)],
            100,
            None,
        )
        .unwrap();
    assert_eq!(got, rows(&[&["a1", "c1"], &["a1", "c2"]]));
}

#[test]
fn a_subclass_member_is_reached_through_a_superclass_range() {
    let t = crm();
    let got = t
        .expand(
            CONTACT,
            Some(&keys(&["c3"])),
            &[step(CONTACTS, Direction::Out, None)],
            100,
            None,
        )
        .unwrap();
    assert_eq!(got, rows(&[&["c3", "a3"]]));
}

#[test]
fn target_class_narrows_a_hop_to_a_subclass() {
    let t = crm();
    let got = t
        .expand(
            CONTACT,
            Some(&keys(&["c1", "c2", "c3"])),
            &[step(CONTACTS, Direction::Out, Some(PREMIUM))],
            100,
            None,
        )
        .unwrap();
    assert_eq!(got, rows(&[&["c3", "a3"]]));
}

#[test]
fn two_hops_return_one_row_per_path() {
    let t = crm();
    let got = t
        .expand(
            CONTACT,
            Some(&keys(&["c1", "c2", "c3"])),
            &[
                step(CONTACTS, Direction::Out, None),
                step(PARENT, Direction::Out, None),
            ],
            100,
            None,
        )
        .unwrap();
    // c1 and c2 both reach a1, so a1→a2 appears once for each: bag semantics.
    assert_eq!(
        got,
        rows(&[
            &["c1", "a1", "a2"],
            &["c2", "a1", "a2"],
            &["c3", "a3", "a1"]
        ])
    );
}

#[test]
fn dangling_and_repeated_pairs_are_dropped_and_counted() {
    let t = crm();
    let stats = t.relationship_stats(CONTACTS).unwrap();
    assert_eq!(stats.edges, 3);
    assert_eq!(stats.dangling_dropped, 1);
    assert_eq!(stats.duplicates_dropped, 1);
    assert!(stats.approx_bytes > 0);
}

#[test]
fn an_edge_to_a_sibling_class_member_dangles() {
    let mut b = TopologyBuilder::new("h", "t").unwrap();
    b.add_class(ACCOUNT, "account", ["a1"]).unwrap();
    b.add_class(PREMIUM, "account", ["a2"]).unwrap(); // not linked as a subclass
    b.add_class(CONTACT, "contact", ["c1"]).unwrap();
    b.add_relationship(CONTACTS, CONTACT, ACCOUNT, [("c1", "a2")])
        .unwrap();
    let t = b.build().unwrap();
    assert_eq!(t.relationship_stats(CONTACTS).unwrap().dangling_dropped, 1);
    assert_eq!(t.relationship_stats(CONTACTS).unwrap().edges, 0);
    let got = t
        .expand(
            CONTACT,
            Some(&keys(&["c1"])),
            &[step(CONTACTS, Direction::Out, None)],
            10,
            None,
        )
        .unwrap();
    assert!(got.is_empty());
}

#[test]
fn start_keys_that_are_not_members_match_nothing() {
    let t = crm();
    let got = t
        .expand(
            PREMIUM,
            Some(&keys(&["a1", "nope", "a3", "a3"])),
            &[],
            100,
            None,
        )
        .unwrap();
    assert_eq!(got, rows(&[&["a3"]]));
}

#[test]
fn no_start_keys_starts_from_every_member_of_the_class() {
    let t = crm();
    let got = t.expand(ACCOUNT, None, &[], 100, None).unwrap();
    assert_eq!(got, rows(&[&["a1"], &["a2"], &["a3"]]));
    let got = t.expand(PREMIUM, None, &[], 100, None).unwrap();
    assert_eq!(got, rows(&[&["a3"]]));
    let got = t
        .expand(
            CONTACT,
            None,
            &[step(CONTACTS, Direction::Out, None)],
            100,
            None,
        )
        .unwrap();
    assert_eq!(got, rows(&[&["c1", "a1"], &["c2", "a1"], &["c3", "a3"]]));
}

#[test]
fn an_empty_start_list_matches_nothing() {
    let t = crm();
    let got = t
        .expand(
            CONTACT,
            Some(&[]),
            &[step(CONTACTS, Direction::Out, None)],
            100,
            None,
        )
        .unwrap();
    assert!(got.is_empty());
}

#[test]
fn a_whole_class_start_over_the_limit_is_refused() {
    let t = crm();
    let err = t.expand(ACCOUNT, None, &[], 2, None).unwrap_err();
    assert_eq!(err, TopologyError::LimitExceeded { limit: 2 });
}

#[test]
fn target_keys_narrow_where_a_hop_lands() {
    let t = crm();
    let got = t
        .expand(
            CONTACT,
            None,
            &[landing_on(CONTACTS, Direction::Out, None, &["a3", "nope"])],
            100,
            None,
        )
        .unwrap();
    assert_eq!(got, rows(&[&["c3", "a3"]]));
    // A filter on a middle hop: only paths through a1 go on.
    let got = t
        .expand(
            CONTACT,
            None,
            &[
                landing_on(CONTACTS, Direction::Out, None, &["a1"]),
                step(PARENT, Direction::Out, None),
            ],
            100,
            None,
        )
        .unwrap();
    assert_eq!(got, rows(&[&["c1", "a1", "a2"], &["c2", "a1", "a2"]]));
}

#[test]
fn target_keys_and_target_class_both_apply() {
    let t = crm();
    let all = Some(&keys(&["c1", "c2", "c3"])[..]);
    let got = t
        .expand(
            CONTACT,
            all,
            &[landing_on(
                CONTACTS,
                Direction::Out,
                Some(PREMIUM),
                &["a1", "a3"],
            )],
            100,
            None,
        )
        .unwrap();
    assert_eq!(got, rows(&[&["c3", "a3"]]));
    let got = t
        .expand(
            CONTACT,
            all,
            &[landing_on(CONTACTS, Direction::Out, Some(PREMIUM), &["a1"])],
            100,
            None,
        )
        .unwrap();
    assert!(got.is_empty());
}

#[test]
fn target_keys_are_read_in_the_landing_key_space() {
    // c1 and a1 are both id 0; a contact key must not let a hop land on a1.
    let t = crm();
    let got = t
        .expand(
            CONTACT,
            None,
            &[landing_on(CONTACTS, Direction::Out, None, &["c1"])],
            100,
            None,
        )
        .unwrap();
    assert!(got.is_empty());
}

#[test]
fn plus_path_follows_the_cycle_back_to_the_start() {
    let t = crm();
    let got = t
        .reachable(
            ACCOUNT,
            Some(&keys(&["a1"])),
            PARENT,
            Direction::Out,
            1,
            None,
            None,
            100,
            None,
        )
        .unwrap();
    assert_eq!(got, pairs(&[("a1", "a2"), ("a1", "a3"), ("a1", "a1")]));
}

#[test]
fn star_path_includes_the_start_once() {
    let t = crm();
    let got = t
        .reachable(
            ACCOUNT,
            Some(&keys(&["a1"])),
            PARENT,
            Direction::Out,
            0,
            None,
            None,
            100,
            None,
        )
        .unwrap();
    assert_eq!(got, pairs(&[("a1", "a1"), ("a1", "a2"), ("a1", "a3")]));
}

#[test]
fn inverse_plus_path_with_a_target_class() {
    let t = crm();
    let got = t
        .reachable(
            ACCOUNT,
            Some(&keys(&["a1"])),
            PARENT,
            Direction::In,
            1,
            Some(PREMIUM),
            None,
            100,
            None,
        )
        .unwrap();
    assert_eq!(got, pairs(&[("a1", "a3")]));
}

#[test]
fn reachable_from_every_member_of_the_class() {
    let t = crm();
    let got = t
        .reachable(
            PREMIUM,
            None,
            PARENT,
            Direction::Out,
            1,
            None,
            None,
            100,
            None,
        )
        .unwrap();
    assert_eq!(got, pairs(&[("a3", "a1"), ("a3", "a2"), ("a3", "a3")]));
}

#[test]
fn target_keys_narrow_the_ends_of_a_path_not_its_route() {
    let t = crm();
    let a1 = Some(&keys(&["a1"])[..]);
    // a3 is reached through a2, which is not an end the caller asked for.
    let got = t
        .reachable(
            ACCOUNT,
            a1,
            PARENT,
            Direction::Out,
            1,
            None,
            Some(&keys(&["a3"])),
            100,
            None,
        )
        .unwrap();
    assert_eq!(got, pairs(&[("a1", "a3")]));
    let got = t
        .reachable(ACCOUNT, a1, PARENT, Direction::Out, 0, None, a1, 100, None)
        .unwrap();
    assert_eq!(got, pairs(&[("a1", "a1")]));
    let got = t
        .reachable(
            ACCOUNT,
            a1,
            PARENT,
            Direction::Out,
            1,
            Some(PREMIUM),
            Some(&keys(&["a1", "a3"])),
            100,
            None,
        )
        .unwrap();
    assert_eq!(got, pairs(&[("a1", "a3")]));
}

#[test]
fn a_path_over_a_relationship_between_two_key_spaces_is_refused() {
    let t = crm();
    let err = t
        .reachable(
            CONTACT,
            Some(&keys(&["c1"])),
            CONTACTS,
            Direction::Out,
            1,
            None,
            None,
            100,
            None,
        )
        .unwrap_err();
    assert!(matches!(err, TopologyError::NotTransitive { .. }));
}

#[test]
fn a_hop_from_the_wrong_key_space_is_refused() {
    let t = crm();
    let err = t
        .expand(
            ACCOUNT,
            Some(&keys(&["a1"])),
            &[step(CONTACTS, Direction::Out, None)],
            100,
            None,
        )
        .unwrap_err();
    assert!(matches!(err, TopologyError::StepKeySpace { step: 0, .. }));
}

#[test]
fn a_target_class_in_another_key_space_is_refused() {
    let t = crm();
    let err = t
        .expand(
            CONTACT,
            Some(&keys(&["c1"])),
            &[step(CONTACTS, Direction::Out, Some(CONTACT))],
            100,
            None,
        )
        .unwrap_err();
    assert!(matches!(err, TopologyError::InvalidArgument(_)));
}

#[test]
fn more_rows_than_the_limit_is_refused_not_truncated() {
    let t = crm();
    let err = t
        .expand(
            CONTACT,
            Some(&keys(&["c1", "c2", "c3"])),
            &[step(CONTACTS, Direction::Out, None)],
            2,
            None,
        )
        .unwrap_err();
    assert_eq!(err, TopologyError::LimitExceeded { limit: 2 });
    let err = t
        .reachable(
            ACCOUNT,
            Some(&keys(&["a1"])),
            PARENT,
            Direction::Out,
            1,
            None,
            None,
            2,
            None,
        )
        .unwrap_err();
    assert_eq!(err, TopologyError::LimitExceeded { limit: 2 });
}

#[test]
fn unknown_names_are_refused_by_name() {
    let t = crm();
    assert_eq!(
        t.class_size("urn:c#Nope").unwrap_err(),
        TopologyError::UnknownClass("urn:c#Nope".into())
    );
    let err = t
        .expand(
            CONTACT,
            Some(&keys(&["c1"])),
            &[step("urn:c#nope", Direction::Out, None)],
            10,
            None,
        )
        .unwrap_err();
    assert_eq!(err, TopologyError::UnknownRelationship("urn:c#nope".into()));
}

#[test]
fn a_subclass_cycle_is_refused() {
    let mut b = TopologyBuilder::new("h", "t").unwrap();
    b.add_class(ACCOUNT, "account", ["a1"]).unwrap();
    b.add_class(PREMIUM, "account", ["a2"]).unwrap();
    b.add_subclass(PREMIUM, ACCOUNT).unwrap();
    b.add_subclass(ACCOUNT, PREMIUM).unwrap();
    assert!(matches!(
        b.build().unwrap_err(),
        TopologyError::SubclassCycle(_)
    ));
}

#[test]
fn a_cycle_is_named_by_a_class_on_it_the_same_every_time() {
    // c0 is above the cycle c1 → c2 → c1 and c3 below it: neither is on it.
    for _ in 0..20 {
        let mut b = TopologyBuilder::new("h", "t").unwrap();
        for iri in ["c0", "c1", "c2", "c3"] {
            b.add_class(iri, "s", []).unwrap();
        }
        for (sub, sup) in [("c1", "c0"), ("c1", "c2"), ("c2", "c1"), ("c3", "c1")] {
            b.add_subclass(sub, sup).unwrap();
        }
        assert_eq!(
            b.build().unwrap_err(),
            TopologyError::SubclassCycle("c1".into())
        );
    }
}

#[test]
fn a_deep_subclass_chain_builds() {
    // Deep enough that a call per level would overflow the stack.
    let depth = 100_000;
    let mut b = TopologyBuilder::new("h", "t").unwrap();
    b.add_class("c0", "s", ["k"]).unwrap();
    for i in 1..depth {
        b.add_class(&format!("c{i}"), "s", []).unwrap();
        b.add_subclass(&format!("c{}", i - 1), &format!("c{i}"))
            .unwrap();
    }
    let t = b.build().unwrap();
    assert_eq!(t.class_size(&format!("c{}", depth - 1)).unwrap(), 1);
}

#[test]
fn stacked_subclass_diamonds_build() {
    // Each diamond doubles the paths to the top: 2^64 here, so a visit per
    // path would never end.
    let diamonds = 64;
    let mut b = TopologyBuilder::new("h", "t").unwrap();
    b.add_class("top0", "s", ["k0"]).unwrap();
    for i in 1..=diamonds {
        let (below, above) = (format!("top{}", i - 1), format!("top{i}"));
        b.add_class(&above, "s", [format!("k{i}").as_str()])
            .unwrap();
        for side in ["left", "right"] {
            let side = format!("{side}{i}");
            b.add_class(&side, "s", []).unwrap();
            b.add_subclass(&below, &side).unwrap();
            b.add_subclass(&side, &above).unwrap();
        }
    }
    let t = b.build().unwrap();
    assert_eq!(t.class_size("top0").unwrap(), 1);
    assert_eq!(t.class_size("left1").unwrap(), 1);
    assert_eq!(t.class_size("top64").unwrap(), 65);
}

#[test]
fn more_edges_than_a_csr_can_count_are_refused() {
    // The check alone: a graph that size needs tens of gigabytes to build.
    let most = u64::from(u32::MAX);
    assert_eq!(crate::builder::check_edge_count(most), Ok(()));
    assert!(matches!(
        crate::builder::check_edge_count(most + 1),
        Err(TopologyError::InvalidArgument(_))
    ));
}

#[test]
fn a_refused_class_leaves_none_of_its_keys_behind() {
    let mut b = TopologyBuilder::new("h", "t").unwrap();
    assert!(b.add_class(ACCOUNT, "account", ["a1", "a2", ""]).is_err());
    assert!(b.add_class(CONTACT, "contact", ["c1", ""]).is_err());
    b.add_class(ACCOUNT, "account", ["a3"]).unwrap();
    let t = b.build().unwrap();
    assert_eq!(t.key_space_size("account").unwrap(), 1);
    assert!(t.key_space_size("contact").is_err());
}

#[test]
fn a_subclass_in_another_key_space_is_refused() {
    let mut b = TopologyBuilder::new("h", "t").unwrap();
    b.add_class(ACCOUNT, "account", ["a1"]).unwrap();
    b.add_class(CONTACT, "contact", ["c1"]).unwrap();
    assert!(matches!(
        b.add_subclass(CONTACT, ACCOUNT).unwrap_err(),
        TopologyError::SubclassKeySpace { .. }
    ));
}

#[test]
fn duplicate_and_empty_names_are_refused() {
    let mut b = TopologyBuilder::new("h", "t").unwrap();
    b.add_class(ACCOUNT, "account", ["a1"]).unwrap();
    assert_eq!(
        b.add_class(ACCOUNT, "account", ["a2"]).unwrap_err(),
        TopologyError::DuplicateClass(ACCOUNT.into())
    );
    assert!(b.add_class("", "account", ["a2"]).is_err());
    assert!(b.add_class(PREMIUM, "account", [""]).is_err());
    assert!(TopologyBuilder::new("", "t").is_err());
    b.add_relationship(PARENT, ACCOUNT, ACCOUNT, []).unwrap();
    assert_eq!(
        b.add_relationship(PARENT, ACCOUNT, ACCOUNT, [])
            .unwrap_err(),
        TopologyError::DuplicateRelationship(PARENT.into())
    );
}

#[test]
fn a_relationship_with_no_edges_walks_to_nothing() {
    let mut b = TopologyBuilder::new("h", "t").unwrap();
    b.add_class(ACCOUNT, "account", ["a1"]).unwrap();
    b.add_relationship(PARENT, ACCOUNT, ACCOUNT, []).unwrap();
    let t = b.build().unwrap();
    assert!(t
        .expand(
            ACCOUNT,
            Some(&keys(&["a1"])),
            &[step(PARENT, Direction::Out, None)],
            10,
            None
        )
        .unwrap()
        .is_empty());
    assert_eq!(
        t.reachable(
            ACCOUNT,
            Some(&keys(&["a1"])),
            PARENT,
            Direction::Out,
            0,
            None,
            None,
            10,
            None
        )
        .unwrap(),
        pairs(&[("a1", "a1")])
    );
}

#[test]
fn direction_parses_only_out_and_in() {
    assert_eq!(Direction::parse("out").unwrap(), Direction::Out);
    assert_eq!(Direction::parse("in").unwrap(), Direction::In);
    assert!(Direction::parse("both").is_err());
}

#[test]
fn a_relationship_added_in_batches_builds_as_if_added_at_once() {
    let mut batched = TopologyBuilder::new("h", "t").unwrap();
    let mut whole = TopologyBuilder::new("h", "t").unwrap();
    for b in [&mut batched, &mut whole] {
        b.add_class(ACCOUNT, "account", ["a1", "a2", "a3"]).unwrap();
    }
    batched
        .add_relationship(PARENT, ACCOUNT, ACCOUNT, [("a1", "a2")])
        .unwrap();
    // A pair repeated across batches, and one that dangles.
    batched
        .extend_relationship(PARENT, [("a1", "a2"), ("a2", "a3"), ("a3", "gone")])
        .unwrap();
    whole
        .add_relationship(
            PARENT,
            ACCOUNT,
            ACCOUNT,
            [("a1", "a2"), ("a1", "a2"), ("a2", "a3"), ("a3", "gone")],
        )
        .unwrap();
    let (batched, whole) = (batched.build().unwrap(), whole.build().unwrap());
    assert_eq!(
        batched.relationship_stats(PARENT).unwrap(),
        whole.relationship_stats(PARENT).unwrap()
    );
    let walk = |t: &Topology| {
        t.expand(
            ACCOUNT,
            None,
            &[step(PARENT, Direction::Out, None)],
            10,
            None,
        )
        .unwrap()
    };
    assert_eq!(walk(&batched), walk(&whole));
}

#[test]
fn extending_a_relationship_never_registered_is_refused() {
    let mut b = TopologyBuilder::new("h", "t").unwrap();
    b.add_class(ACCOUNT, "account", ["a1"]).unwrap();
    assert_eq!(
        b.extend_relationship(PARENT, [("a1", "a1")]).unwrap_err(),
        TopologyError::UnknownRelationship(PARENT.into())
    );
}

/// A walk to run both ways: start class, start keys, steps.
type WalkCase<'a> = (&'a str, Option<Vec<String>>, Vec<Step>);

#[test]
fn expand_columns_is_expand_transposed() {
    let t = crm();
    let walks: Vec<WalkCase> = vec![
        (CONTACT, None, vec![step(CONTACTS, Direction::Out, None)]),
        (
            CONTACT,
            None,
            vec![
                step(CONTACTS, Direction::Out, None),
                step(PARENT, Direction::Out, None),
            ],
        ),
        (
            ACCOUNT,
            Some(keys(&["a1", "a2"])),
            vec![step(CONTACTS, Direction::In, None)],
        ),
        // No path: as many columns as positions, each empty.
        (
            CONTACT,
            Some(keys(&[])),
            vec![step(CONTACTS, Direction::Out, None)],
        ),
    ];
    for (class, start, steps) in walks {
        let rows = t
            .expand(class, start.as_deref(), &steps, 100, None)
            .unwrap();
        let columns = t
            .expand_columns(class, start.as_deref(), &steps, 100, None)
            .unwrap();
        assert_eq!(columns.len(), steps.len() + 1);
        let transposed: Vec<Vec<String>> = (0..columns[0].len())
            .map(|row| columns.iter().map(|c| c[row].to_owned()).collect())
            .collect();
        assert_eq!(transposed, rows);
    }
}

#[test]
fn expand_columns_refuses_over_the_limit() {
    let t = crm();
    let steps = [step(CONTACTS, Direction::Out, None)];
    assert_eq!(
        t.expand_columns(CONTACT, None, &steps, 1, None)
            .unwrap_err(),
        TopologyError::LimitExceeded { limit: 1 }
    );
}

#[test]
fn a_three_hop_walk_rebuilds_each_path_from_its_start() {
    // Up the parent cycle twice, then out to contacts: a1 fans out to c1, c2.
    let t = crm();
    let steps = [
        step(PARENT, Direction::In, None),
        step(PARENT, Direction::In, None),
        step(CONTACTS, Direction::In, None),
    ];
    let start = keys(&["a1", "a2", "a3"]);
    let expected = rows(&[
        &["a2", "a1", "a3", "c3"],
        &["a3", "a2", "a1", "c1"],
        &["a3", "a2", "a1", "c2"],
    ]);
    assert_eq!(
        t.expand(ACCOUNT, Some(&start), &steps, 10, None).unwrap(),
        expected
    );
    let columns = t
        .expand_columns(ACCOUNT, Some(&start), &steps, 10, None)
        .unwrap();
    assert_eq!(columns[3], ["c3", "c1", "c2"]);
}

#[test]
fn reachable_refuses_more_starts_than_the_limit_however_few_pairs() {
    // A chain a1 -> a2 -> a3: narrowed to a3, three starts give two pairs.
    let mut b = TopologyBuilder::new("h", "t").unwrap();
    b.add_class(ACCOUNT, "account", ["a1", "a2", "a3"]).unwrap();
    b.add_relationship(PARENT, ACCOUNT, ACCOUNT, [("a1", "a2"), ("a2", "a3")])
        .unwrap();
    let t = b.build().unwrap();
    let to_a3 = keys(&["a3"]);
    let reach = |limit| {
        t.reachable(
            ACCOUNT,
            None,
            PARENT,
            Direction::Out,
            1,
            None,
            Some(&to_a3),
            limit,
            None,
        )
    };
    assert_eq!(
        reach(2).unwrap_err(),
        TopologyError::LimitExceeded { limit: 2 }
    );
    assert_eq!(reach(3).unwrap(), pairs(&[("a1", "a3"), ("a2", "a3")]));
}

#[test]
fn classes_and_subclass_links_come_before_the_first_relationship() {
    let mut b = TopologyBuilder::new("h", "t").unwrap();
    b.add_class(ACCOUNT, "account", ["a1"]).unwrap();
    b.add_class(PREMIUM, "account", ["a2"]).unwrap();
    b.add_relationship(PARENT, ACCOUNT, ACCOUNT, [("a1", "a1")])
        .unwrap();
    assert!(matches!(
        b.add_class(CONTACT, "contact", ["c1"]).unwrap_err(),
        TopologyError::InvalidArgument(_)
    ));
    assert!(matches!(
        b.add_subclass(PREMIUM, ACCOUNT).unwrap_err(),
        TopologyError::InvalidArgument(_)
    ));
}

#[test]
fn pairs_streamed_past_compaction_count_as_if_added_at_once() {
    // More distinct pairs than one compaction holds, streamed twice in
    // batches, with a pair to a sibling class's member repeated in each.
    let accounts: Vec<String> = (0..1100).map(|i| format!("a{i}")).collect();
    let mut all: Vec<(&str, &str)> = Vec::new();
    for s in &accounts {
        for o in &accounts[..1000] {
            all.push((s, o));
        }
    }
    assert!(all.len() > crate::builder::COMPACT_AT);
    let sibling = ("a0", "p0");
    let build = |batches: &[&[(&str, &str)]]| {
        let mut b = TopologyBuilder::new("h", "t").unwrap();
        b.add_class(ACCOUNT, "account", accounts.iter().map(String::as_str))
            .unwrap();
        b.add_class(PREMIUM, "account", ["p0"]).unwrap();
        b.add_relationship(PARENT, ACCOUNT, ACCOUNT, []).unwrap();
        for batch in batches {
            b.extend_relationship(PARENT, batch.iter().copied())
                .unwrap();
        }
        b.build()
            .unwrap()
            .relationship_stats(PARENT)
            .unwrap()
            .clone()
    };
    let mut once = all.clone();
    once.extend(all.iter().copied());
    once.push(sibling);
    once.push(sibling);
    let whole = build(&[&once]);
    let mut batches: Vec<&[(&str, &str)]> = all.chunks(100_000).collect();
    batches.extend(all.chunks(100_000));
    let repeat = [sibling];
    batches.push(&repeat);
    batches.push(&repeat);
    let streamed = build(&batches);
    assert_eq!(streamed, whole);
    assert_eq!(
        (
            whole.edges,
            whole.duplicates_dropped,
            whole.dangling_dropped
        ),
        (all.len() as u64, all.len() as u64, 2)
    );
}

#[test]
fn a_malformed_walk_is_refused_for_what_is_wrong_not_for_its_size() {
    let t = crm();
    let nope = [step("urn:c#nope", Direction::Out, None)];
    assert_eq!(
        t.expand(CONTACT, None, &nope, 1, None).unwrap_err(),
        TopologyError::UnknownRelationship("urn:c#nope".into())
    );
    assert!(matches!(
        t.reachable(
            CONTACT,
            None,
            PARENT,
            Direction::Out,
            1,
            None,
            None,
            1,
            None
        )
        .unwrap_err(),
        TopologyError::StepKeySpace { .. }
    ));
}

#[test]
fn a_subclass_cycle_is_refused_at_the_first_relationship() {
    let mut b = TopologyBuilder::new("h", "t").unwrap();
    b.add_class(ACCOUNT, "account", ["a1"]).unwrap();
    b.add_class(PREMIUM, "account", ["a2"]).unwrap();
    b.add_subclass(PREMIUM, ACCOUNT).unwrap();
    b.add_subclass(ACCOUNT, PREMIUM).unwrap();
    assert!(matches!(
        b.add_relationship(PARENT, ACCOUNT, ACCOUNT, [])
            .unwrap_err(),
        TopologyError::SubclassCycle(_)
    ));
}

#[test]
fn max_visits_counts_every_neighbour_a_hop_reads() {
    // Hop 1 reads c1, c2 and c3's one neighbour each (3); hop 2 reads the one
    // parent of a1, a1 again (bag: two paths), and a3 (3). Six in all.
    let t = crm();
    let steps = [
        step(CONTACTS, Direction::Out, None),
        step(PARENT, Direction::Out, None),
    ];
    let unbounded = t.expand(CONTACT, None, &steps, 100, None).unwrap();
    assert_eq!(
        t.expand(CONTACT, None, &steps, 100, Some(6)).unwrap(),
        unbounded
    );
    assert_eq!(
        t.expand(CONTACT, None, &steps, 100, Some(5)).unwrap_err(),
        TopologyError::VisitsExceeded { max_visits: 5 }
    );
    assert_eq!(
        t.expand_columns(CONTACT, None, &steps, 100, Some(6))
            .unwrap()
            .len(),
        3
    );
    assert_eq!(
        t.expand_columns(CONTACT, None, &steps, 100, Some(5))
            .unwrap_err(),
        TopologyError::VisitsExceeded { max_visits: 5 }
    );
}

#[test]
fn max_visits_counts_neighbours_read_whether_or_not_they_land() {
    // Three neighbours read, one lands: the budget is for reading, not rows.
    let t = crm();
    let steps = [landing_on(CONTACTS, Direction::Out, None, &["a3"])];
    assert_eq!(
        t.expand(CONTACT, None, &steps, 100, Some(3)).unwrap(),
        rows(&[&["c3", "a3"]])
    );
    assert_eq!(
        t.expand(CONTACT, None, &steps, 100, Some(2)).unwrap_err(),
        TopologyError::VisitsExceeded { max_visits: 2 }
    );
}

#[test]
fn a_walk_with_no_hops_makes_no_visits() {
    let t = crm();
    assert_eq!(
        t.expand(ACCOUNT, None, &[], 100, Some(0)).unwrap(),
        rows(&[&["a1"], &["a2"], &["a3"]])
    );
    let steps = [step(CONTACTS, Direction::Out, None)];
    assert!(t
        .expand(CONTACT, Some(&[]), &steps, 100, Some(0))
        .unwrap()
        .is_empty());
}

#[test]
fn max_visits_counts_every_node_a_search_visits() {
    // `+` from a1 round the cycle a1 -> a2 -> a3 -> a1 visits a1 to begin,
    // then a2, a3 and a1 again, reached for the first time: four. `*` has
    // already visited a1, so it visits three.
    let t = crm();
    let a1 = keys(&["a1"]);
    let reach = |min_hops, max_visits| {
        t.reachable(
            ACCOUNT,
            Some(&a1),
            PARENT,
            Direction::Out,
            min_hops,
            None,
            None,
            100,
            max_visits,
        )
    };
    assert_eq!(reach(1, Some(4)).unwrap(), reach(1, None).unwrap());
    assert_eq!(
        reach(1, Some(3)).unwrap_err(),
        TopologyError::VisitsExceeded { max_visits: 3 }
    );
    assert_eq!(reach(0, Some(3)).unwrap(), reach(0, None).unwrap());
    assert_eq!(
        reach(0, Some(2)).unwrap_err(),
        TopologyError::VisitsExceeded { max_visits: 2 }
    );
}

#[test]
fn max_visits_counts_across_all_starts_however_few_pairs_land() {
    // A chain a1 -> a2 -> a3 narrowed to a3: the searches from a1, a2 and a3
    // visit 3, 2 and 1 nodes for two pairs.
    let mut b = TopologyBuilder::new("h", "t").unwrap();
    b.add_class(ACCOUNT, "account", ["a1", "a2", "a3"]).unwrap();
    b.add_relationship(PARENT, ACCOUNT, ACCOUNT, [("a1", "a2"), ("a2", "a3")])
        .unwrap();
    let t = b.build().unwrap();
    let to_a3 = keys(&["a3"]);
    let reach = |max_visits| {
        t.reachable(
            ACCOUNT,
            None,
            PARENT,
            Direction::Out,
            1,
            None,
            Some(&to_a3),
            100,
            max_visits,
        )
    };
    assert_eq!(
        reach(Some(6)).unwrap(),
        pairs(&[("a1", "a3"), ("a2", "a3")])
    );
    assert_eq!(
        reach(Some(5)).unwrap_err(),
        TopologyError::VisitsExceeded { max_visits: 5 }
    );
}

#[test]
fn a_malformed_walk_is_refused_for_what_is_wrong_not_for_its_budget() {
    let t = crm();
    let nope = [step("urn:c#nope", Direction::Out, None)];
    assert_eq!(
        t.expand(CONTACT, None, &nope, 100, Some(0)).unwrap_err(),
        TopologyError::UnknownRelationship("urn:c#nope".into())
    );
    assert!(matches!(
        t.reachable(
            ACCOUNT,
            Some(&keys(&["a1"])),
            PARENT,
            Direction::Out,
            2,
            None,
            None,
            100,
            Some(0)
        )
        .unwrap_err(),
        TopologyError::InvalidArgument(_)
    ));
}

// Analytics (src/analytics.rs): PageRank and weakly connected components.

/// One class of accounts, keys in the order given (so `keys[i]` is id i), and
/// `parentAccount` over them.
fn accounts(keys: &[String], edges: &[(usize, usize)]) -> Topology {
    let mut b = TopologyBuilder::new("h", "t").unwrap();
    b.add_class(ACCOUNT, "account", keys.iter().map(String::as_str))
        .unwrap();
    b.add_relationship(
        PARENT,
        ACCOUNT,
        ACCOUNT,
        edges
            .iter()
            .map(|&(s, o)| (keys[s].as_str(), keys[o].as_str())),
    )
    .unwrap();
    b.build().unwrap()
}

fn numbered(n: usize) -> Vec<String> {
    (0..n).map(|i| format!("a{i}")).collect()
}

/// The usual PageRank (networkx's) by power iteration in f64, run to
/// convergence, written plainly: `(1 - d)/N` plus `d` times each in-neighbour's
/// score over its out-degree, plus `d/N` times the score of the nodes with no
/// out-edge, which they share with every node.
fn reference_page_rank(n: usize, edges: &[(usize, usize)], damping: f64) -> Vec<f64> {
    let mut edges = edges.to_vec();
    edges.sort_unstable();
    edges.dedup();
    let mut out = vec![0usize; n];
    for &(u, _) in &edges {
        out[u] += 1;
    }
    let mut x = vec![1.0 / n as f64; n];
    for _ in 0..2000 {
        let dangling: f64 = (0..n).filter(|&u| out[u] == 0).map(|u| x[u]).sum();
        let mut next = vec![(1.0 - damping) / n as f64 + damping * dangling / n as f64; n];
        for &(u, v) in &edges {
            next[v] += damping * x[u] / out[u] as f64;
        }
        x = next;
    }
    x
}

fn converged() -> PageRankParams {
    PageRankParams {
        max_iterations: 500,
        tolerance: 0.0,
        ..PageRankParams::default()
    }
}

fn scores(rank: &PageRank<'_>) -> Vec<f64> {
    rank.ranks.iter().map(|&(_, s)| s).collect()
}

fn assert_close(got: &[f64], want: &[f64], tolerance: f64) {
    assert_eq!(got.len(), want.len());
    for (i, (g, w)) in got.iter().zip(want).enumerate() {
        assert!(
            (g - w).abs() <= tolerance * w.abs().max(1e-12),
            "node {i}: {g} against {w}"
        );
    }
}

#[test]
fn page_rank_on_a_cycle_is_uniform() {
    let t = crm();
    let rank = t
        .page_rank(ACCOUNT, &[(PARENT, Direction::Out)], converged(), 10)
        .unwrap();
    let keys: Vec<&str> = rank.ranks.iter().map(|&(k, _)| k).collect();
    assert_eq!(keys, ["a1", "a2", "a3"]);
    assert_close(&scores(&rank), &[1.0 / 3.0; 3], 1e-5);
}

#[test]
fn page_rank_matches_the_reference_where_every_node_has_an_out_edge() {
    // A self-loop on a1 included: it is an edge like any other.
    let keys = numbered(5);
    let edges = [
        (0, 1),
        (0, 2),
        (1, 1),
        (1, 2),
        (2, 0),
        (3, 2),
        (3, 4),
        (4, 3),
    ];
    let t = accounts(&keys, &edges);
    let rank = t
        .page_rank(ACCOUNT, &[(PARENT, Direction::Out)], converged(), 10)
        .unwrap();
    let want = reference_page_rank(5, &edges, 0.85);
    assert_close(&scores(&rank), &want, 1e-4);
    // No node leaks rank, so the scores sum to 1.
    assert!((scores(&rank).iter().sum::<f64>() - 1.0).abs() < 1e-4);
}

#[test]
fn page_rank_shares_the_rank_of_a_node_with_no_out_edge() {
    // a0 -> a1, and a1 shares its rank with both: x0 = 0.075 + 0.425 x1 and
    // x0 + x1 = 1, so x0 = 0.5 / 1.425 (networkx gives the same).
    let t = accounts(&numbered(2), &[(0, 1)]);
    let x0 = 0.5 / 1.425;
    let rank = t
        .page_rank(ACCOUNT, &[(PARENT, Direction::Out)], converged(), 10)
        .unwrap();
    assert_close(&scores(&rank), &[x0, 1.0 - x0], 1e-12);
    assert_close(
        &scores(&rank),
        &reference_page_rank(2, &[(0, 1)], 0.85),
        1e-12,
    );
    // `In` turns the edge round.
    let rank = t
        .page_rank(ACCOUNT, &[(PARENT, Direction::In)], converged(), 10)
        .unwrap();
    assert_close(&scores(&rank), &[1.0 - x0, x0], 1e-12);
}

#[test]
fn page_rank_matches_the_reference_with_nodes_that_have_no_out_edge() {
    // a2, a4 and a5 have no out-edge; a5 no edge at all.
    let keys = numbered(6);
    let edges = [(0, 1), (0, 2), (1, 2), (3, 0), (3, 4), (1, 3)];
    let t = accounts(&keys, &edges);
    let rank = t
        .page_rank(ACCOUNT, &[(PARENT, Direction::Out)], converged(), 10)
        .unwrap();
    assert_close(&scores(&rank), &reference_page_rank(6, &edges, 0.85), 1e-12);
    assert!((scores(&rank).iter().sum::<f64>() - 1.0).abs() < 1e-12);
}

#[test]
fn page_rank_counts_members_no_edge_touches() {
    // a0 <-> a1, and a2 alone: N is 3, and a2 shares its rank with all
    // three, so x2 = 0.05 + 0.85 x2 / 3 and a0, a1 split the rest.
    let t = accounts(&numbered(3), &[(0, 1), (1, 0)]);
    let rank = t
        .page_rank(ACCOUNT, &[(PARENT, Direction::Out)], converged(), 10)
        .unwrap();
    let x2 = 0.05 / (1.0 - 0.85 / 3.0);
    let x0 = (1.0 - x2) / 2.0;
    assert_close(&scores(&rank), &[x0, x0, x2], 1e-12);
}

#[test]
fn a_self_loop_is_kept() {
    // One member with a self-loop: x = 0.15 + 0.85 x, so x = 1.
    let t = accounts(&numbered(1), &[(0, 0)]);
    let rank = t
        .page_rank(ACCOUNT, &[(PARENT, Direction::Out)], converged(), 10)
        .unwrap();
    assert_close(&scores(&rank), &[1.0], 1e-4);
    assert_eq!(
        t.connected_components(ACCOUNT, &[PARENT], 10).unwrap(),
        [["a0"]]
    );
}

#[test]
fn page_rank_runs_over_the_subgraph_a_class_induces() {
    // PremiumAccount is a3 alone: a3 -> a1 leaves it, so a3 has no edge and,
    // the only node, keeps all the rank.
    let t = crm();
    let rank = t
        .page_rank(PREMIUM, &[(PARENT, Direction::Out)], converged(), 10)
        .unwrap();
    assert_eq!(rank.ranks.len(), 1);
    assert_eq!(rank.ranks[0].0, "a3");
    assert_close(&scores(&rank), &[1.0], 1e-12);
    assert_eq!(
        t.connected_components(PREMIUM, &[PARENT], 10).unwrap(),
        [["a3"]]
    );
}

#[test]
fn a_pair_held_by_two_relationships_is_one_edge() {
    const MERGED: &str = "urn:c#mergedInto";
    let keys = numbered(3);
    let mut b = TopologyBuilder::new("h", "t").unwrap();
    b.add_class(ACCOUNT, "account", keys.iter().map(String::as_str))
        .unwrap();
    b.add_relationship(PARENT, ACCOUNT, ACCOUNT, [("a0", "a1"), ("a1", "a2")])
        .unwrap();
    b.add_relationship(MERGED, ACCOUNT, ACCOUNT, [("a0", "a1"), ("a2", "a0")])
        .unwrap();
    let t = b.build().unwrap();
    let both = t
        .page_rank(
            ACCOUNT,
            &[(PARENT, Direction::Out), (MERGED, Direction::Out)],
            converged(),
            10,
        )
        .unwrap();
    let union = accounts(&keys, &[(0, 1), (1, 2), (2, 0)]);
    let once = union
        .page_rank(ACCOUNT, &[(PARENT, Direction::Out)], converged(), 10)
        .unwrap();
    assert_eq!(scores(&both), scores(&once));
}

#[test]
fn a_relationship_between_two_key_spaces_is_refused() {
    // c1 and a1 are both id 0: one graph over both would make them one node.
    let t = crm();
    let err = t
        .page_rank(
            CONTACT,
            &[(CONTACTS, Direction::Out)],
            PageRankParams::default(),
            10,
        )
        .unwrap_err();
    assert!(matches!(err, TopologyError::NotWithinKeySpace { .. }));
    let err = t
        .connected_components(ACCOUNT, &[PARENT, CONTACTS], 10)
        .unwrap_err();
    assert!(matches!(err, TopologyError::NotWithinKeySpace { .. }));
    // A same-key-space relationship over a class in another key space.
    let err = t.connected_components(CONTACT, &[PARENT], 10).unwrap_err();
    assert!(matches!(err, TopologyError::NotWithinKeySpace { .. }));
}

#[test]
fn analytics_refuse_more_members_than_the_limit() {
    let t = crm();
    let out = [(PARENT, Direction::Out)];
    assert_eq!(
        t.page_rank(ACCOUNT, &out, PageRankParams::default(), 2)
            .unwrap_err(),
        TopologyError::LimitExceeded { limit: 2 }
    );
    assert_eq!(
        t.connected_components(ACCOUNT, &[PARENT], 2).unwrap_err(),
        TopologyError::LimitExceeded { limit: 2 }
    );
    assert_eq!(
        t.page_rank(ACCOUNT, &out, PageRankParams::default(), 3)
            .unwrap()
            .ranks
            .len(),
        3
    );
    assert_eq!(
        t.connected_components(ACCOUNT, &[PARENT], 3).unwrap().len(),
        1
    );
}

#[test]
fn a_malformed_analytic_is_refused_for_what_is_wrong() {
    let t = crm();
    let out = [(PARENT, Direction::Out)];
    let bad = |params: PageRankParams| t.page_rank(ACCOUNT, &out, params, 0).unwrap_err();
    for params in [
        PageRankParams {
            damping: 1.0,
            ..PageRankParams::default()
        },
        PageRankParams {
            damping: -0.1,
            ..PageRankParams::default()
        },
        PageRankParams {
            max_iterations: 0,
            ..PageRankParams::default()
        },
        PageRankParams {
            tolerance: f64::NAN,
            ..PageRankParams::default()
        },
        PageRankParams {
            tolerance: -1.0,
            ..PageRankParams::default()
        },
    ] {
        assert!(matches!(bad(params), TopologyError::InvalidArgument(_)));
    }
    assert!(matches!(
        t.page_rank(ACCOUNT, &[], PageRankParams::default(), 0)
            .unwrap_err(),
        TopologyError::InvalidArgument(_)
    ));
    assert_eq!(
        t.connected_components(ACCOUNT, &["urn:c#nope"], 0)
            .unwrap_err(),
        TopologyError::UnknownRelationship("urn:c#nope".into())
    );
    assert_eq!(
        t.connected_components("urn:c#Nope", &[PARENT], 0)
            .unwrap_err(),
        TopologyError::UnknownClass("urn:c#Nope".into())
    );
}

#[test]
fn analytics_over_an_empty_class_or_no_edges() {
    let mut b = TopologyBuilder::new("h", "t").unwrap();
    b.add_class(ACCOUNT, "account", ["a1", "a2"]).unwrap();
    b.add_class(PREMIUM, "account", Vec::<&str>::new()).unwrap();
    b.add_relationship(PARENT, ACCOUNT, ACCOUNT, []).unwrap();
    let t = b.build().unwrap();
    let out = [(PARENT, Direction::Out)];
    let empty = t
        .page_rank(PREMIUM, &out, PageRankParams::default(), 0)
        .unwrap();
    assert!(empty.ranks.is_empty());
    assert!(t
        .connected_components(PREMIUM, &[PARENT], 0)
        .unwrap()
        .is_empty());
    // No edges: every member is its own component, and every rank is shared
    // with every member, so each is 1/N.
    let rank = t.page_rank(ACCOUNT, &out, converged(), 10).unwrap();
    assert_close(&scores(&rank), &[0.5, 0.5], 1e-12);
    assert_eq!(
        t.connected_components(ACCOUNT, &[PARENT], 10).unwrap(),
        [["a1"], ["a2"]]
    );
}

#[test]
fn page_rank_reports_how_it_stopped() {
    let t = accounts(&numbered(2), &[(0, 1)]);
    let out = [(PARENT, Direction::Out)];
    let one = PageRankParams {
        max_iterations: 1,
        ..PageRankParams::default()
    };
    let rank = t.page_rank(ACCOUNT, &out, one, 10).unwrap();
    assert_eq!(rank.iterations, 1);
    assert!(rank.error > one.tolerance);
    let rank = t
        .page_rank(ACCOUNT, &out, PageRankParams::default(), 10)
        .unwrap();
    assert!(rank.iterations < PageRankParams::default().max_iterations);
    assert!(rank.error < PageRankParams::default().tolerance);
}

#[test]
fn connected_components_ignore_direction_and_come_in_member_order() {
    // a0 -> a1 -> a2 -> a0; a4 -> a3 (followed either way); a5 alone; a6 -> a6.
    let t = accounts(&numbered(7), &[(0, 1), (1, 2), (2, 0), (4, 3), (6, 6)]);
    assert_eq!(
        t.connected_components(ACCOUNT, &[PARENT], 7).unwrap(),
        vec![
            vec!["a0", "a1", "a2"],
            vec!["a3", "a4"],
            vec!["a5"],
            vec!["a6"],
        ]
    );
}

/// Deterministic pseudo-random edges, without a dependency.
fn scattered_edges(n: usize, count: usize, mut seed: u64) -> Vec<(usize, usize)> {
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % n as u64) as usize
    };
    (0..count).map(|_| (next(), next())).collect()
}

#[test]
fn connected_components_match_a_union_find_over_many_chunks() {
    // More nodes than one of the algorithm's chunks, and sparse enough for
    // many components: checks its sampling and linking against plain
    // union-find.
    let n = 40_000;
    let edges = scattered_edges(n, 25_000, 0x9E37_79B9_7F4A_7C15);
    let keys = numbered(n);
    let t = accounts(&keys, &edges);
    let mut parent: Vec<usize> = (0..n).collect();
    fn find(parent: &mut [usize], mut x: usize) -> usize {
        while parent[x] != x {
            parent[x] = parent[parent[x]];
            x = parent[x];
        }
        x
    }
    for &(u, v) in &edges {
        let (ru, rv) = (find(&mut parent, u), find(&mut parent, v));
        parent[ru.max(rv)] = ru.min(rv);
    }
    let mut want: Vec<Vec<&str>> = Vec::new();
    let mut number = vec![usize::MAX; n];
    for (i, key) in keys.iter().enumerate() {
        let root = find(&mut parent, i);
        if number[root] == usize::MAX {
            number[root] = want.len();
            want.push(Vec::new());
        }
        want[number[root]].push(key);
    }
    let got = t.connected_components(ACCOUNT, &[PARENT], n).unwrap();
    assert!(got.len() > 1000);
    assert_eq!(got, want);
}

#[test]
fn page_rank_over_many_nodes_repeats_exactly_and_matches_the_reference() {
    // Large enough that a parallel implementation would split the work. The
    // scores must be the same bit for bit on every run, and so the same order when sorted by score. Scattered edges
    // alone leave many nodes with no out-edge, whose rank is shared.
    let n = 20_000;
    let mut edges: Vec<(usize, usize)> = (0..n / 2).map(|i| (i, (i + 1) % n)).collect();
    edges.extend(scattered_edges(n, 40_000, 42));
    let keys = numbered(n);
    let t = accounts(&keys, &edges);
    let params = PageRankParams {
        max_iterations: 100,
        ..converged()
    };
    let out = [(PARENT, Direction::Out)];
    let first = t.page_rank(ACCOUNT, &out, params, n).unwrap();
    let again = t.page_rank(ACCOUNT, &out, params, n).unwrap();
    fn order<'a>(r: &PageRank<'a>) -> Vec<&'a str> {
        r.ranks.iter().map(|&(k, _)| k).collect()
    }
    assert_eq!(
        order(&first),
        keys.iter().map(String::as_str).collect::<Vec<_>>()
    );
    assert_eq!(order(&first), order(&again));
    let bits =
        |r: &PageRank<'_>| -> Vec<u64> { r.ranks.iter().map(|&(_, s)| s.to_bits()).collect() };
    assert_eq!(bits(&first), bits(&again));
    let want = reference_page_rank(n, &edges, 0.85);
    assert!(
        edges
            .iter()
            .map(|&(u, _)| u)
            .collect::<std::collections::HashSet<_>>()
            .len()
            < n
    );
    assert_close(&scores(&first), &want, 1e-9);
    assert!((scores(&first).iter().sum::<f64>() - 1.0).abs() < 1e-9);
}

// Shortest paths (src/analytics.rs).

fn reached_rows<'a>(reached: &[Reached<'a>]) -> Vec<(&'a str, u32, Option<&'a str>)> {
    reached
        .iter()
        .map(|r| (r.key, r.distance, r.parent))
        .collect()
}

#[test]
fn shortest_paths_count_hops_and_take_the_lowest_id_predecessor() {
    // a0 -> a2 and a0 -> a1 both reach a3; a3 -> a4; a5 is not reached.
    let t = accounts(
        &numbered(6),
        &[(0, 2), (0, 1), (2, 3), (1, 3), (3, 4), (4, 0)],
    );
    let out = [(PARENT, Direction::Out)];
    let got = t.shortest_paths(ACCOUNT, &out, "a0", 10).unwrap();
    assert_eq!(
        reached_rows(&got),
        [
            ("a0", 0, None),
            ("a1", 1, Some("a0")),
            ("a2", 1, Some("a0")),
            ("a3", 2, Some("a1")),
            ("a4", 3, Some("a3")),
        ]
    );
    // `In` follows the edges backwards: a4's predecessors are a3, then a1 and
    // a2 (a1 the lower), then a0.
    let back = t
        .shortest_paths(ACCOUNT, &[(PARENT, Direction::In)], "a4", 10)
        .unwrap();
    assert_eq!(
        reached_rows(&back),
        [
            ("a0", 3, Some("a1")),
            ("a1", 2, Some("a3")),
            ("a2", 2, Some("a3")),
            ("a3", 1, Some("a4")),
            ("a4", 0, None),
        ]
    );
}

#[test]
fn shortest_paths_match_a_breadth_first_search() {
    let n = 5_000;
    let edges = scattered_edges(n, 12_000, 7);
    let t = accounts(&numbered(n), &edges);
    let mut out: Vec<Vec<usize>> = vec![Vec::new(); n];
    for &(u, v) in &edges {
        out[u].push(v);
    }
    let source = edges[0].0;
    let mut want = vec![u32::MAX; n];
    want[source] = 0;
    let mut queue = std::collections::VecDeque::from([source]);
    while let Some(u) = queue.pop_front() {
        for &v in &out[u] {
            if want[v] == u32::MAX {
                want[v] = want[u] + 1;
                queue.push_back(v);
            }
        }
    }
    let reached = t
        .shortest_paths(
            ACCOUNT,
            &[(PARENT, Direction::Out)],
            &format!("a{source}"),
            n,
        )
        .unwrap();
    let index = |key: &str| key[1..].parse::<usize>().unwrap();
    let got: Vec<(usize, u32)> = reached.iter().map(|r| (index(r.key), r.distance)).collect();
    let expected: Vec<(usize, u32)> = (0..n)
        .filter(|&v| want[v] != u32::MAX)
        .map(|v| (v, want[v]))
        .collect();
    assert!(expected.len() > 100);
    assert_eq!(got, expected);
    // Each predecessor is the lowest-id node one hop closer with an edge here.
    for r in &reached {
        let v = index(r.key);
        let lowest =
            (0..n).find(|&u| want[u] != u32::MAX && want[u] + 1 == want[v] && out[u].contains(&v));
        assert_eq!(r.parent.map(index), lowest, "predecessor of {}", r.key);
    }
}

#[test]
fn shortest_paths_stay_within_the_class_and_its_limit() {
    let t = crm();
    let out = [(PARENT, Direction::Out)];
    // a1 -> a2 -> a3 -> a1 over all accounts.
    assert_eq!(
        reached_rows(&t.shortest_paths(ACCOUNT, &out, "a1", 3).unwrap()),
        [
            ("a1", 0, None),
            ("a2", 1, Some("a1")),
            ("a3", 2, Some("a2"))
        ]
    );
    // PremiumAccount is a3 alone: a3 -> a1 leaves it.
    assert_eq!(
        reached_rows(&t.shortest_paths(PREMIUM, &out, "a3", 3).unwrap()),
        [("a3", 0, None)]
    );
    // A third member reached is one more than a limit of 2: refused.
    assert!(matches!(
        t.shortest_paths(ACCOUNT, &out, "a1", 2),
        Err(TopologyError::LimitExceeded { limit: 2 })
    ));
    assert!(matches!(
        t.shortest_paths(ACCOUNT, &out, "a1", 0),
        Err(TopologyError::LimitExceeded { limit: 0 })
    ));
    // A source outside the class, or unknown, reaches nothing.
    assert!(t.shortest_paths(PREMIUM, &out, "a1", 3).unwrap().is_empty());
    assert!(t.shortest_paths(ACCOUNT, &out, "zz", 3).unwrap().is_empty());
    // Between two key spaces is refused, as for every analytic.
    assert!(matches!(
        t.shortest_paths(CONTACT, &[(CONTACTS, Direction::Out)], "c1", 3),
        Err(TopologyError::NotWithinKeySpace { .. })
    ));
}

#[test]
fn shortest_paths_over_two_relationships_use_both() {
    const MERGED: &str = "urn:c#mergedInto";
    let keys = numbered(4);
    let mut b = TopologyBuilder::new("h", "t").unwrap();
    b.add_class(ACCOUNT, "account", keys.iter().map(String::as_str))
        .unwrap();
    b.add_relationship(PARENT, ACCOUNT, ACCOUNT, [("a0", "a1"), ("a1", "a2")])
        .unwrap();
    b.add_relationship(MERGED, ACCOUNT, ACCOUNT, [("a0", "a2"), ("a3", "a0")])
        .unwrap();
    let t = b.build().unwrap();
    let both = [(PARENT, Direction::Out), (MERGED, Direction::Out)];
    assert_eq!(
        reached_rows(&t.shortest_paths(ACCOUNT, &both, "a0", 4).unwrap()),
        [
            ("a0", 0, None),
            ("a1", 1, Some("a0")),
            ("a2", 1, Some("a0"))
        ]
    );
    let mixed = [(PARENT, Direction::Out), (MERGED, Direction::In)];
    assert_eq!(
        reached_rows(&t.shortest_paths(ACCOUNT, &mixed, "a0", 4).unwrap()),
        [
            ("a0", 0, None),
            ("a1", 1, Some("a0")),
            ("a2", 2, Some("a1")),
            ("a3", 1, Some("a0")),
        ]
    );
}

/// The path to `target` that following `shortest_paths`' parents back gives.
fn path_by_parents<'a>(reached: &[Reached<'a>], target: &str) -> Option<Vec<&'a str>> {
    let row = |key: &str| reached.iter().find(|r| r.key == key);
    let mut at = row(target)?;
    let mut path = vec![at.key];
    while let Some(parent) = at.parent {
        path.push(parent);
        at = row(parent).unwrap();
    }
    path.reverse();
    Some(path)
}

#[test]
fn a_shortest_path_is_the_one_shortest_paths_gives() {
    // Every pair of many small graphs, from sparse (no path) to dense (many
    // equal paths), over two relationships followed the same and opposite ways.
    const MERGED: &str = "urn:c#mergedInto";
    let n = 24;
    let keys = numbered(n);
    let (mut joined, mut apart) = (0, 0);
    for seed in 1..=40u64 {
        let count = 10 + (seed as usize * 7) % 70;
        let mut b = TopologyBuilder::new("h", "t").unwrap();
        b.add_class(ACCOUNT, "account", keys.iter().map(String::as_str))
            .unwrap();
        // Every third member is also a premium account, which a path over the
        // premium accounts must stay within.
        b.add_class(
            PREMIUM,
            "account",
            keys.iter().step_by(3).map(String::as_str),
        )
        .unwrap();
        b.add_subclass(PREMIUM, ACCOUNT).unwrap();
        for (iri, seed) in [(PARENT, seed), (MERGED, seed + 1000)] {
            let edges = scattered_edges(n, count, seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
            b.add_relationship(
                iri,
                ACCOUNT,
                ACCOUNT,
                edges
                    .iter()
                    .map(|&(s, o)| (keys[s].as_str(), keys[o].as_str())),
            )
            .unwrap();
        }
        let t = b.build().unwrap();
        for over in [
            vec![(PARENT, Direction::Out)],
            vec![(PARENT, Direction::In)],
            vec![(PARENT, Direction::Out), (MERGED, Direction::Out)],
            vec![(PARENT, Direction::Out), (MERGED, Direction::In)],
        ] {
            for class in [ACCOUNT, PREMIUM] {
                for source in &keys {
                    let reached = t.shortest_paths(class, &over, source, n).unwrap();
                    for target in &keys {
                        let got = t.shortest_path(class, &over, source, target, None).unwrap();
                        let want = path_by_parents(&reached, target);
                        assert_eq!(got, want, "{source} to {target}, {class}, seed {seed}");
                        match got {
                            Some(path) if path.len() > 3 => joined += 1,
                            Some(_) => {}
                            None => apart += 1,
                        }
                    }
                }
            }
        }
    }
    assert!(joined > 1000 && apart > 1000);
}

#[test]
fn a_shortest_path_has_an_answer_for_every_kind_of_end() {
    let t = crm();
    let out = [(PARENT, Direction::Out)];
    let path = |class, source, target| t.shortest_path(class, &out, source, target, None);
    // a1 -> a2 -> a3 -> a1 over all accounts.
    assert_eq!(
        path(ACCOUNT, "a1", "a3").unwrap(),
        Some(vec!["a1", "a2", "a3"])
    );
    // No hops: the member is the whole path, on a cycle or not.
    assert_eq!(path(ACCOUNT, "a1", "a1").unwrap(), Some(vec!["a1"]));
    // An end outside the class, or unknown, has no path.
    assert_eq!(path(PREMIUM, "a3", "a1").unwrap(), None);
    assert_eq!(path(PREMIUM, "a1", "a3").unwrap(), None);
    assert_eq!(path(ACCOUNT, "zz", "a1").unwrap(), None);
    assert_eq!(path(ACCOUNT, "zz", "zz").unwrap(), None);
    // Refused as for every analytic.
    assert!(matches!(
        t.shortest_path(CONTACT, &[(CONTACTS, Direction::Out)], "c1", "c2", None),
        Err(TopologyError::NotWithinKeySpace { .. })
    ));
    assert!(matches!(
        t.shortest_path(ACCOUNT, &[], "a1", "a2", None),
        Err(TopologyError::InvalidArgument(_))
    ));
    assert!(matches!(
        t.shortest_path(ACCOUNT, &[("urn:c#none", Direction::Out)], "a1", "a2", None),
        Err(TopologyError::UnknownRelationship(_))
    ));
}

#[test]
fn a_shortest_path_reads_from_the_easier_end_and_keeps_its_budget() {
    // A tree: member i's parent is (i - 1) / 10, so a0 has 100,000 members
    // below it and every member has one parent.
    let n = 100_000;
    let edges: Vec<(usize, usize)> = (1..n).map(|i| (i, (i - 1) / 10)).collect();
    let t = accounts(&numbered(n), &edges);
    let (top, leaf) = ("a0", format!("a{}", n - 1));
    for (direction, source, target) in [
        (Direction::In, top, leaf.as_str()),
        (Direction::Out, leaf.as_str(), top),
    ] {
        let path =
            |budget| t.shortest_path(ACCOUNT, &[(PARENT, direction)], source, target, budget);
        let found = path(None).unwrap().unwrap();
        assert_eq!((found[0], found[found.len() - 1]), (source, target));
        assert_eq!(found.len(), 6);
        // Five hops up, each read at most twice.
        assert_eq!(path(Some(10)).unwrap(), Some(found));
        assert!(matches!(
            path(Some(4)),
            Err(TopologyError::VisitsExceeded { max_visits: 4 })
        ));
    }
    // No path, and little read to know it: nothing is above a0.
    assert_eq!(
        t.shortest_path(ACCOUNT, &[(PARENT, Direction::Out)], top, &leaf, Some(0))
            .unwrap(),
        None
    );
}
