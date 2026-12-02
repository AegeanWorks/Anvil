use anvil::itemgen::generate;

const FAMILIES: [&str; 11] = [
    "reasoning", "recall", "context", "comprehension", "coding", "code-long",
    "bugfix", "bugfix-long", "bugfix-repo", "public-code", "code-repo",
];

#[test]
fn every_category_generates_thirty_fresh_items() {
    for family in FAMILIES {
        let items = generate(family, 42, 30);
        assert_eq!(items.len(), 30, "family {family}");
        assert!(items.iter().all(|i| i.category == family), "category label {family}");
        assert!(items.iter().all(|i| matches!(i.family.as_str(),
            "coding" | "comprehension" | "recall" | "reasoning")), "valid rollup family");
        let mut ids: Vec<&str> = items.iter().map(|i| i.id.as_str()).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), 30, "unique ids {family}");
        assert!(items.iter().all(|i| !i.prompt.is_empty() && !i.checks.is_empty()));
    }
}

#[test]
fn every_seed_produces_items_without_arithmetic_overflow() {
    for seed in 0..200 {
        let items = generate("reasoning", seed, 30);
        assert_eq!(items.len(), 30, "seed {seed}");
    }
}

#[test]
fn fresh_items_are_seed_dependent_and_deterministic() {
    let a = generate("reasoning", 42, 10);
    let b = generate("reasoning", 42, 10);
    let c = generate("reasoning", 43, 10);
    assert_eq!(a, b, "same seed must reproduce exactly");
    assert_ne!(a, c, "different seeds must produce different items");
    assert!(generate("unknown", 42, 10).is_empty());
}
/// Regression: byte-identical generated output across seeds/counts/families.
/// Each expected value is the FNV-1a-64 fingerprint of `format!("{:?}", generate(..))`,
/// which covers every id, family, category, prompt, check and their order.
/// All values were captured from the pre-HashSet implementation and must never drift.
#[test]
fn generated_output_is_byte_identical_to_baseline() {
    // (family, seed, count, expected fingerprint)
    const BASELINE: &[(&str, u64, usize, u64)] = &[
		("reasoning", 0, 30, 0x24724611223c0b87),
		("reasoning", 0, 60, 0x0ba31d326b968e02),
		("reasoning", 0, 120, 0x50247b79842e225c),
		("reasoning", 1, 30, 0xb6ab73abfafb5b68),
		("reasoning", 1, 60, 0xdc9e631dcd5521d7),
		("reasoning", 1, 120, 0x73df42050e1be819),
		("reasoning", 42, 30, 0x85689c3a4566dd14),
		("reasoning", 42, 60, 0xb9c4c04637dce8ac),
		("reasoning", 42, 120, 0xcb3e1aef448cd6cc),
		("reasoning", 1908871907820483098, 30, 0x3468d9451a706d2a),
		("reasoning", 1908871907820483098, 60, 0x7e2511ca6f98e285),
		("reasoning", 1908871907820483098, 120, 0x469db9dc089b1cea),
		("recall", 0, 30, 0xb931c8e0be9483d0),
		("recall", 0, 60, 0x7955afa8b8c5351f),
		("recall", 0, 120, 0xfafeb2bcf4b78d6d),
		("recall", 1, 30, 0x9be2e9d4a34f7f3a),
		("recall", 1, 60, 0xead3d8300f6230f8),
		("recall", 1, 120, 0xfc42be168bdc6192),
		("recall", 42, 30, 0xb4d5c98e25c2a567),
		("recall", 42, 60, 0xd23851330e74536f),
		("recall", 42, 120, 0x16e8c30651c47366),
		("recall", 1908871907820483098, 30, 0x87c1f06ec52fc18a),
		("recall", 1908871907820483098, 60, 0x28deb19ddbac531d),
		("recall", 1908871907820483098, 120, 0xfd5a8080a9a0056e),
		("context", 0, 30, 0x4d4911ecfeb3bf38),
		("context", 0, 60, 0xe46655abc124c95f),
		("context", 0, 120, 0xedc9379a34550367),
		("context", 1, 30, 0x83b3ba5db42223c2),
		("context", 1, 60, 0x2b801b8236d1d7d4),
		("context", 1, 120, 0x811d6f8b4ab7ed88),
		("context", 42, 30, 0x89bb2f2ca737aed9),
		("context", 42, 60, 0x3ce2d8bfbfd3db35),
		("context", 42, 120, 0x57a30d61ea5dc46c),
		("context", 1908871907820483098, 30, 0x7b2fcf2b2394c4a4),
		("context", 1908871907820483098, 60, 0xd47da58a68c6fa37),
		("context", 1908871907820483098, 120, 0x45f831d106d04e66),
		("comprehension", 0, 30, 0x8282ca697f998ccb),
		("comprehension", 0, 60, 0x58a20e8515a949f7),
		("comprehension", 0, 120, 0xce805b06ff1c3ab2),
		("comprehension", 1, 30, 0x1ce42d496e76eb21),
		("comprehension", 1, 60, 0xa366dc9f5491f2ea),
		("comprehension", 1, 120, 0x9095315dcec00237),
		("comprehension", 42, 30, 0x79bce65f4cf62d2c),
		("comprehension", 42, 60, 0x89c156f2de18b34a),
		("comprehension", 42, 120, 0x016f9ba8a83be620),
		("comprehension", 1908871907820483098, 30, 0x4c867e055833f575),
		("comprehension", 1908871907820483098, 60, 0xf278b4eebe85bc1e),
		("comprehension", 1908871907820483098, 120, 0x4fc8e8ed96180fed),
		("coding", 0, 30, 0x10d38cb580dce377),
		("coding", 0, 60, 0x993e4b0cd623256d),
		("coding", 0, 120, 0x302547edefbe4454),
		("coding", 1, 30, 0x13a2861d47de9a33),
		("coding", 1, 60, 0xc2bd542cbaa0e830),
		("coding", 1, 120, 0xbc3e77297a27da38),
		("coding", 42, 30, 0xe2d40af6155f7ee0),
		("coding", 42, 60, 0x24ca8989eb5d2b67),
		("coding", 42, 120, 0xb49c08e4e3449373),
		("coding", 1908871907820483098, 30, 0x814eb232af28458b),
		("coding", 1908871907820483098, 60, 0xf547979026fbe422),
		("coding", 1908871907820483098, 120, 0xf3a52841c68c2faa),
		("code-long", 0, 30, 0x88dc9cd62e7a0c07),
		("code-long", 0, 60, 0x54e90cbc1d90d756),
		("code-long", 0, 120, 0x3725e98131445c2a),
		("code-long", 1, 30, 0xad65381a54ca0fe6),
		("code-long", 1, 60, 0x5a1a8c22f158697c),
		("code-long", 1, 120, 0xb64f5c66984dbc5f),
		("code-long", 42, 30, 0x92a381a0e0734ebb),
		("code-long", 42, 60, 0xa2f3e1af788cac56),
		("code-long", 42, 120, 0x9cb29b44a9066bfd),
		("code-long", 1908871907820483098, 30, 0xfe7d07b86c84ab2f),
		("code-long", 1908871907820483098, 60, 0x721724f8e8bc6d03),
		("code-long", 1908871907820483098, 120, 0x8825e55fcecf346f),
		("bugfix", 0, 30, 0x8577f16a55151f32),
		("bugfix", 0, 60, 0x133d98bfc5999d94),
		("bugfix", 0, 120, 0x573a9f1406df83a3),
		("bugfix", 1, 30, 0xf5ac1eb22c09e545),
		("bugfix", 1, 60, 0xdd8858330ceeb62e),
		("bugfix", 1, 120, 0x3d072e439acc9e35),
		("bugfix", 42, 30, 0x85b9f17d78f01263),
		("bugfix", 42, 60, 0x6011e536fcbcdc03),
		("bugfix", 42, 120, 0x0fadff9c2c260b49),
		("bugfix", 1908871907820483098, 30, 0xcf761c4f1721ca1a),
		("bugfix", 1908871907820483098, 60, 0x40c0bab02a2547dd),
		("bugfix", 1908871907820483098, 120, 0x4519698229ba3e46),
		("bugfix-long", 0, 30, 0x2dc73c62c2a640f4),
		("bugfix-long", 0, 60, 0x5b0946a7c96a44f7),
		("bugfix-long", 0, 120, 0xade3706583a5a4a5),
		("bugfix-long", 1, 30, 0x6e2922449cd42278),
		("bugfix-long", 1, 60, 0x6d6e6459cf87d56e),
		("bugfix-long", 1, 120, 0x84c060f4df241d96),
		("bugfix-long", 42, 30, 0xbe0ba450e2074a04),
		("bugfix-long", 42, 60, 0x50ed09056c13dd27),
		("bugfix-long", 42, 120, 0x7a74c5826e0d5db0),
		("bugfix-long", 1908871907820483098, 30, 0x529f547ffd72bcb6),
		("bugfix-long", 1908871907820483098, 60, 0x94e79c3c4e90fcac),
		("bugfix-long", 1908871907820483098, 120, 0x5e8ff4770adbb6ad),
		("bugfix-repo", 0, 30, 0x0478aefa43a33e8c),
		("bugfix-repo", 0, 60, 0xd88289027373c345),
		("bugfix-repo", 0, 120, 0xf9630e667762858a),
		("bugfix-repo", 1, 30, 0xf6c465bbcba9b0e0),
		("bugfix-repo", 1, 60, 0xa871e67fdead43ec),
		("bugfix-repo", 1, 120, 0x5fb1ad96914ee646),
		("bugfix-repo", 42, 30, 0x9d98121a1d5d95a9),
		("bugfix-repo", 42, 60, 0xfadfd8ec20bfffb8),
		("bugfix-repo", 42, 120, 0x9b3f67de9c3e77a6),
		("bugfix-repo", 1908871907820483098, 30, 0xa111763a7938821c),
		("bugfix-repo", 1908871907820483098, 60, 0x4a3a661900112566),
		("bugfix-repo", 1908871907820483098, 120, 0xac08bd0877a132fd),
		("public-code", 0, 30, 0x743ff3086c6dfa49),
		("public-code", 0, 60, 0x427f8c5e1906d28f),
		("public-code", 0, 120, 0xaafe581e04e39c82),
		("public-code", 1, 30, 0x0ca37f085d776c83),
		("public-code", 1, 60, 0x2a2c3d77c5dfcd13),
		("public-code", 1, 120, 0x52e580301f9f088e),
		("public-code", 42, 30, 0xe5163fdc30fd6a30),
		("public-code", 42, 60, 0x69e3e3fb2644a989),
		("public-code", 42, 120, 0x269bb40c6ce2074d),
		("public-code", 1908871907820483098, 30, 0xc6ed9c133abc8592),
		("public-code", 1908871907820483098, 60, 0xa320a11797a9379c),
		("public-code", 1908871907820483098, 120, 0x6e2c3785c07768ad),
		("code-repo", 0, 30, 0x71bac5bde4e261b0),
		("code-repo", 0, 60, 0x30e77e6986f3d7d9),
		("code-repo", 0, 120, 0x938d688084adbdc2),
		("code-repo", 1, 30, 0x655d60c8209efa1c),
		("code-repo", 1, 60, 0x785e110643e869e8),
		("code-repo", 1, 120, 0xb8e853f03178478e),
		("code-repo", 42, 30, 0x4ef687c55590f3d1),
		("code-repo", 42, 60, 0xdd6cdf9e0c5a72e0),
		("code-repo", 42, 120, 0x07f974af4448ca1a),
		("code-repo", 1908871907820483098, 30, 0xb355f4625fe3011c),
		("code-repo", 1908871907820483098, 60, 0xcbdda74b46b772de),
		("code-repo", 1908871907820483098, 120, 0xd65a317ba2cce7b1),
    ];
    for &(family, seed, count, expected) in BASELINE {
        let items = generate(family, seed, count);
        assert_eq!(items.len(), count, "length drift: {family} seed={seed} count={count}");
        let mut fp = 0xcbf29ce484222325u64;
        for b in format!("{:?}", items).as_bytes() {
            fp ^= *b as u64;
            fp = fp.wrapping_mul(0x100000001b3);
        }
        assert_eq!(fp, expected,
            "fingerprint drift: {family} seed={seed} count={count}: got {fp:016x}, expected {expected:016x}");
    }
}

/// Full-exact pins (not just a fingerprint) for a few small cases, captured
/// before the seen-set change. Any byte difference in ids, families,
/// categories, prompts, checks or order fails these directly.
#[test]
fn generated_output_exact_small_cases() {
    const EXACT: &[(&str, u64, &str)] = &[
		("reasoning", 42, r##"[ExamItem { id: "reasoning-42-0", family: "reasoning", category: "reasoning", prompt: "What is 3 * 5? Reply with only the number.", checks: [Obj([("number", Int(15))])] }, ExamItem { id: "reasoning-42-1", family: "reasoning", category: "reasoning", prompt: "A box has 11 balls. 12 more are added, then 3 are removed. How many remain? Reply with only the number.", checks: [Obj([("number", Int(20))])] }]"##),
		("recall", 1, r##"[ExamItem { id: "recall-1-0", family: "recall", category: "recall", prompt: "Remember these two words: juniper and basil. Question: which word came second? Reply with only the word.", checks: [Obj([("containsNormalized", Str("basil"))])] }, ExamItem { id: "recall-1-1", family: "recall", category: "recall", prompt: "Remember these two words: maple and garnet. Question: which word came second? Reply with only the word.", checks: [Obj([("containsNormalized", Str("garnet"))])] }]"##),
		("bugfix", 1908871907820483098, r##"[ExamItem { id: "bugfix-1908871907820483098-0", family: "coding", category: "bugfix", prompt: "function head(list){ return list[9]; }\nFix it so it returns the first item. Reply with code only.", checks: [Obj([("containsNormalized", Str("list[0]"))])] }, ExamItem { id: "bugfix-1908871907820483098-1", family: "coding", category: "bugfix", prompt: "function front(rows){ return rows[7]; }\nFix it so it returns the first item. Reply with code only.", checks: [Obj([("containsNormalized", Str("rows[0]"))])] }]"##),
		("coding", 0, r##"[ExamItem { id: "coding-0-0", family: "coding", category: "coding", prompt: "Write a JavaScript function named maxOf0_0 that returns the larger of a and b. Reply with code only.", checks: [Obj([("jsTests", Obj([("entry", Str("maxOf0_0")), ("cases", Arr([Obj([("args", Arr([Int(2), Int(3)])), ("expect", Int(3))])]))]))])] }, ExamItem { id: "coding-0-1", family: "coding", category: "coding", prompt: "Write a JavaScript function named maxOf1_0 that returns the larger of a and b. Reply with code only.", checks: [Obj([("jsTests", Obj([("entry", Str("maxOf1_0")), ("cases", Arr([Obj([("args", Arr([Int(5), Int(7)])), ("expect", Int(7))])]))]))])] }]"##),
    ];
    for &(family, seed, expected) in EXACT {
        let got = format!("{:?}", generate(family, seed, 2));
        assert_eq!(got, expected, "exact-output drift: {family} seed={seed}");
    }
}
