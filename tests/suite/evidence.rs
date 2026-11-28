use anvil::harness::{article_claims, verify_claims};

const LOG: &str = concat!(
    "{\"spec_digest\":\"aaaa\",\"passed\":13,\"total\":20,\"median_tok_s\":10.0,\"qualityPerSec\":6.5,\"verdict\":\"Adopt\"}\n",
    "{\"spec_digest\":\"bbbb\",\"passed\":10,\"total\":20,\"median_tok_s\":10.0,\"qualityPerSec\":5.0,\"verdict\":\"Reject\"}\n"
);
const ADR: &str = "### ADR-004: claims cite measurements\n- **Status**: Accepted\n";

#[test]
fn generated_claims_verify_against_their_log_and_adr() {
    let md = article_claims(LOG).unwrap();
    let audit = verify_claims(&md, LOG, ADR).expect("all claims resolve");
    assert_eq!(audit.rows, 2);
    assert_eq!(audit.digests, vec!["aaaa", "bbbb"]);
}

#[test]
fn a_digest_missing_from_the_log_is_rejected() {
    let md = article_claims(LOG).unwrap().replace("aaaa", "zzzz");
    let err = verify_claims(&md, LOG, ADR).expect_err("unmeasured digest must fail");
    assert!(err.contains("zzzz"), "error must name the bad digest: {err}");
}

#[test]
fn a_claim_without_a_real_adr_is_rejected() {
    let md = article_claims(LOG).unwrap();
    let err = verify_claims(&md, LOG, "### ADR-001: unrelated decision\n")
        .expect_err("missing ADR must fail");
    assert!(err.contains("ADR-004"), "error must name the missing ADR: {err}");
}

#[test]
fn a_cited_line_that_points_at_the_wrong_entry_is_rejected() {
    let md = article_claims(LOG).unwrap().replace("line 2", "line 99");
    assert!(verify_claims(&md, LOG, ADR).is_err());
}
