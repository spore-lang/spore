#![cfg(unix)]

mod support;

fn build() -> impl Fn(&[&str], i32, &str) {
    let dir = tempfile::tempdir().unwrap();
    support::build(dir.path(), "semver", &[]);
    move |args, status, text| {
        let output = support::app(dir.path(), "semver")
            .args(args)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(status), "{args:?}: {output:?}");
        assert_eq!(output.stdout, format!("{text}\n").as_bytes(), "{args:?}");
        assert!(output.stderr.is_empty(), "{output:?}");
    }
}

#[test]
fn strict_semver_rejects_empty_identifiers_and_noncanonical_numbers() {
    let semver = build();
    for valid in ["0.0.0", "1.0.0-0.001a.-+001", "1.2.3--", "42.1.3+build.01"] {
        semver(&["validate", valid], 0, "valid");
    }
    for invalid in [
        "",
        "v1.0.0",
        " 1.2.3",
        "1.0.0\n",
        "1.2",
        "1..3",
        "1.2.3.4",
        "01.2.3",
        "1.02.3",
        "1.2.03",
        "1.2.3-",
        "1.2.3-alpha..1",
        "1.2.3-1.01",
        "1.2.3+",
        "1.2.3+a.b.",
        "1.2.3+x+y",
        "1.2.3+α",
        "1.0.0-a_b",
    ] {
        semver(&["validate", invalid], 1, "invalid");
    }
    semver(&["compare", "1.2.3", "invalid"], 1, "invalid");
    semver(
        &["compare", "1.2.3"],
        2,
        "usage: semver validate VERSION | compare LEFT RIGHT",
    );
}

#[test]
fn every_pair_in_the_precedence_chain_has_the_expected_order() {
    let semver = build();
    let chain = [
        "1.0.0-9",
        "1.0.0-A",
        "1.0.0-alpha",
        "1.0.0-alpha.1",
        "1.0.0-alpha.beta",
        "1.0.0-beta",
        "1.0.0-beta.2",
        "1.0.0-beta.11",
        "1.0.0-rc.1",
        "1.0.0",
        "1.0.1-0",
        "2.0.0",
        "10.0.0",
    ];
    for (i, left) in chain.iter().enumerate() {
        for (j, right) in chain.iter().enumerate() {
            let expected = match i.cmp(&j) {
                std::cmp::Ordering::Less => "less",
                std::cmp::Ordering::Equal => "equal",
                std::cmp::Ordering::Greater => "greater",
            };
            semver(&["compare", left, right], 0, expected);
        }
    }
    semver(&["compare", "1.0.0-rc.2+x.1", "1.0.0-rc.2+00"], 0, "equal");
    let big = "9".repeat(300);
    semver(
        &["compare", &format!("{big}.0.0"), &format!("1{big}.0.0")],
        0,
        "less",
    );
    semver(
        &[
            "compare",
            &format!("1.0.0-{big}1"),
            &format!("1.0.0-{big}0"),
        ],
        0,
        "greater",
    );
}
